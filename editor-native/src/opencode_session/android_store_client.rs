//! 生产 Android 存储连接：唯一槽线程持有 SQLite、AttachAuthority 和回调接收端。

use super::{
    Result,
    android_client::{
        AndroidBinderHost, BinderTransport, nonce, read_callback_pipe, request_id,
    },
    android_image_store::{AndroidImageStore, CommittedHead, MAX_IMAGE},
    android_journal::{AndroidCreateJournal, identity},
    android_store_binder::{AttachAuthority, AttachIdentity},
    android_store_binder::{InitPreparation, Operation, ReadPreparation, Request},
    android_store_callback::{CallbackInvocation, CallbackOperation, CallbackQueue, CallbackReply},
    android_wire as wire,
};
use crate::core_host::CoreHost;
use jni::{objects::JObject, refs::Global};
use serde_json::json;
use std::{path::Path, sync::{Arc, mpsc}, time::{Duration, Instant}};

const SHORT_TIME: Duration = Duration::from_secs(2);
const CALL_TIME: Duration = Duration::from_secs(15);
// 外层 Binder 与反向回调可能先后到达；短周期只做结果检查，不改变绝对截止。
const EXCHANGE_POLL: Duration = Duration::from_millis(10);

/// 一个对象对应一条已完成 attach、prepare 和 health 的受管存储连接。
pub struct AndroidStoreSession {
    transport: Arc<BinderTransport>,
    authority: AttachAuthority,
    store: AndroidImageStore,
    _journal: AndroidCreateJournal,
    _callback: Global<JObject<'static>>,
    queue: CallbackQueue,
    pub epoch: wire::VerifiedEpoch,
    pub identity: String,
}

/// 必须在拥有 CoreHost 的存储槽线程调用。所有外部等待均移到独立传输线程，
/// 当前线程只处理反向回调和唯一 SQLite 租约。
pub fn connect_store(
    host: &AndroidBinderHost,
    core: &CoreHost,
    private_root: &Path,
    scope: &wire::HandshakeScope,
) -> Result<AndroidStoreSession> {
    let installation = host.read_installation()?;
    let store = AndroidImageStore::open(
        core,
        private_root,
        &installation.installed,
        scope,
        &installation.technical.migrations_hash,
    )?;
    let journal = AndroidCreateJournal::open(core, private_root, &installation.installed, scope)?;
    let identity = identity(&installation.installed, scope)?;
    let transport = Arc::new(host.connect_store_transport(&installation.installed, &installation.runtime_filename)?);
    let handshake_id = request_id();
    let handshake_nonce = nonce()?;
    let handshake = wire::handshake_request(
        &handshake_id,
        scope,
        &handshake_nonce,
        &installation.installed.binding,
    )?;
    let handshake_deadline = Instant::now() + SHORT_TIME;
    let reply = transport.call(0, &handshake, handshake_deadline)?;
    if reply.fd.is_some() {
        return Err(wire::INVALID_REQUEST.into());
    }
    let epoch = wire::check_handshake_reply(
        &reply.envelope,
        &handshake_id,
        &installation.installed.binding,
        &handshake_nonce,
    )?;
    transport.check_current(handshake_deadline)?;

    let origin = host.host_origin()?;
    let queue = CallbackQueue::register()?;
    let callback = host.store_callback(queue.id())?;
    let attach_deadline = Instant::now() + SHORT_TIME;
    let (authority, attach) = AttachAuthority::new(AttachIdentity {
        request_id: request_id(),
        epoch: epoch.run_epoch.clone(),
        handshake_id,
        binding_hash: store.binding_hash().to_owned(),
        challenge: nonce()?,
        closure_hash: installation.technical.closure_hash.clone(),
        migrations_hash: installation.technical.migrations_hash.clone(),
    }, origin, attach_deadline)?;
    queue.arm(attach_deadline)?;
    let attached = exchange(
        &transport,
        &queue,
        attach_deadline,
        |transport| transport.attach(&attach, &callback, attach_deadline),
        |call| match call.operation() {
            CallbackOperation::Confirm => CallbackReply::new(
                authority.confirm(call.origin(), call.request())?,
                None,
            ),
            _ => Err(wire::INVALID_REQUEST.into()),
        },
    )?;
    authority.finish_attach(&attached)?;

    let prepare_deadline = Instant::now() + CALL_TIME;
    authority.set_deadline(prepare_deadline)?;
    queue.arm(prepare_deadline)?;
    let prepare_id = request_id();
    let head = match store.committed_head()? {
        None => {
            let (mut prepare, request) = InitPreparation::start(
                &authority, &store, &prepare_id, prepare_deadline,
            )?;
            let response = exchange(
                &transport,
                &queue,
                prepare_deadline,
                |transport| transport.prepare_store(&request, prepare_deadline),
                |call| initialize_callback(&mut prepare, &transport, call),
            )?;
            prepare.finish(&response)?
        }
        Some(_) => {
            let (mut prepare, request) = ReadPreparation::start(
                &authority, &store, &prepare_id, prepare_deadline,
            )?;
            let response = exchange(
                &transport,
                &queue,
                prepare_deadline,
                |transport| transport.prepare_store(&request, prepare_deadline),
                |call| read_callback(&mut prepare, call),
            )?;
            prepare.finish(&response)?
        }
    };
    if head.generation == 0 || head.image_hash.is_empty() {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    let mut session = AndroidStoreSession {
        transport,
        authority,
        store,
        _journal: journal,
        _callback: callback,
        queue,
        epoch,
        identity,
    };
    session.health()?;
    Ok(session)
}

impl AndroidStoreSession {
    pub fn head(&self) -> Result<Option<CommittedHead>> {
        self.store.committed_head()
    }

    pub fn identity(&self) -> &str { &self.identity }

    pub fn health(&mut self) -> Result<()> {
        let request = wire::health_request(&request_id(), &self.epoch.run_epoch)?;
        let deadline = Instant::now() + SHORT_TIME;
        self.authority.set_deadline(deadline)?;
        let reply = self.transport.call(1, &request, deadline)?;
        let bound = wire::read_request(&request)?;
        if reply.fd.is_some()
            || !matches!(wire::check_reply(&reply.envelope, &bound)?, wire::ReplyOutcome::Health)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.transport.check_current(deadline)?;
        self.authority.still_attached()
    }
}

impl Drop for AndroidStoreSession {
    fn drop(&mut self) {
        self.authority.revoke();
        self.queue.revoke();
        self.transport.close();
    }
}

fn exchange<T, F, H>(
    transport: &Arc<BinderTransport>,
    queue: &CallbackQueue,
    deadline: Instant,
    operation: F,
    mut handler: H,
) -> Result<T>
where
    T: Send,
    F: FnOnce(&BinderTransport) -> Result<T> + Send,
    H: FnMut(&mut CallbackInvocation) -> Result<CallbackReply>,
{
    let outcome = std::thread::scope(|scope| {
        let (done, result) = mpsc::channel();
        let worker = Arc::clone(transport);
        scope.spawn(move || {
            let _ = done.send(operation(&worker));
        });
        let mut outcome = None;
        while outcome.is_none() {
            if let Ok(value) = result.try_recv() {
                outcome = Some(value);
                break;
            }
            let slice = Instant::now() + EXCHANGE_POLL;
            match queue.recv_timeout(slice) {
                Ok(mut call) => {
                    let reply = handler(&mut call);
                    let failure = reply.as_ref().err().cloned();
                    if failure.is_some() {
                        queue.revoke();
                        transport.close();
                    }
                    call.reply(reply);
                    if let Some(code) = failure {
                        outcome = Some(Err(code));
                    }
                },
                Err(error) if error == wire::TIMEOUT => {
                    if let Ok(value) = result.try_recv() {
                        outcome = Some(value);
                    } else if Instant::now() >= deadline {
                        outcome = Some(Err(wire::TIMEOUT.into()));
                    }
                }
                Err(error) => {
                    queue.revoke();
                    transport.close();
                    outcome = Some(Err(error));
                }
            }
        }
        outcome.take().unwrap_or_else(|| Err(wire::UNAVAILABLE.into()))
    });
    queue.disarm();
    if outcome.is_err() {
        transport.close();
    }
    outcome
}

fn initialize_callback(
    prepare: &mut InitPreparation<'_>,
    transport: &Arc<BinderTransport>,
    call: &mut CallbackInvocation,
) -> Result<CallbackReply> {
    match call.operation() {
        CallbackOperation::Checkout => CallbackReply::new(
            prepare.checkout(call.origin(), call.request())?,
            None,
        ),
        CallbackOperation::Publish => {
            let request = Request::parse(Operation::Publish, call.request())?;
            let bytes = request.params()["candidateBytes"].as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .filter(|value| (512..=MAX_IMAGE).contains(value))
                .ok_or(wire::INVALID_REQUEST)?;
            let fd = call.take_candidate().ok_or(wire::INVALID_REQUEST)?;
            let image = read_callback_pipe(fd, bytes, call.deadline())?;
            if image.len() != bytes {
                return Err(wire::INVALID_REQUEST.into());
            }
            let response = prepare.publish(
                call.origin(), call.request(), &image,
                |request, image, deadline| verify_on_thread(transport, request, image, deadline),
            )?;
            CallbackReply::new(response, None)
        }
        CallbackOperation::Release => CallbackReply::new(
            prepare.release(call.origin(), call.request())?,
            None,
        ),
        CallbackOperation::Confirm => Err(wire::INVALID_REQUEST.into()),
    }
}

fn read_callback(prepare: &mut ReadPreparation<'_>, call: &mut CallbackInvocation) -> Result<CallbackReply> {
    match call.operation() {
        CallbackOperation::Checkout => {
            let snapshot = prepare.checkout(call.origin(), call.request())?;
            CallbackReply::new(snapshot.envelope, Some(snapshot.image))
        }
        CallbackOperation::Release => CallbackReply::new(
            prepare.release(call.origin(), call.request())?,
            None,
        ),
        _ => Err(wire::INVALID_REQUEST.into()),
    }
}

fn verify_on_thread(
    transport: &Arc<BinderTransport>,
    request: &[u8],
    image: &[u8],
    deadline: Instant,
) -> Result<Vec<u8>> {
    std::thread::scope(|scope| {
        let (done, result) = mpsc::channel();
        let worker = Arc::clone(transport);
        scope.spawn(move || {
            let _ = done.send(worker.verify_image_bytes(request, image, deadline));
        });
        let wait = deadline.checked_duration_since(Instant::now())
            .filter(|value| !value.is_zero())
            .ok_or(wire::TIMEOUT)?;
        match result.recv_timeout(wait) {
            Ok(value) => value,
            Err(_) => Err(wire::TIMEOUT.into()),
        }
    })
}

// 只输出非敏感的代次诊断，不暴露数据库、回调句柄或 Binder。
pub fn describe(session: &AndroidStoreSession) -> serde_json::Value {
    json!({
        "identityHash": crate::job_store::digest(session.identity.as_bytes()),
        "head": session.head().ok().map(|head| head.map(|value| json!({
            "generation": value.generation,
            "imageHash": value.image_hash,
        }))),
    })
}
