//! 生产 Android 存储连接：唯一槽线程持有 SQLite、AttachAuthority 和回调接收端。

use super::{
    Result,
    android_client::{
        AndroidBinderHost, BinderTransport, nonce, read_callback_pipe, request_id,
    },
    android_image_store::{AndroidImageStore, CommittedHead, MAX_IMAGE},
    android_journal::{AndroidCreateJournal, Dispatch, identity},
    android_store_operations::{CreateOperation, ReadOperation, ReadTask},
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
    journal: AndroidCreateJournal,
    _callback: Global<JObject<'static>>,
    queue: CallbackQueue,
    turn_installation: Result<()>,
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
    connect_mode(host, core, private_root, scope, true)
}

/// 已有会话的读取和任务对账不允许重新初始化数据库。
pub(crate) fn connect_existing(
    host: &AndroidBinderHost,
    core: &CoreHost,
    private_root: &Path,
    scope: &wire::HandshakeScope,
) -> Result<AndroidStoreSession> {
    connect_mode(host, core, private_root, scope, false)
}

fn connect_mode(
    host: &AndroidBinderHost,
    core: &CoreHost,
    private_root: &Path,
    scope: &wire::HandshakeScope,
    initialize: bool,
) -> Result<AndroidStoreSession> {
    let installation = host.read_installation()?;
    let journal = if initialize {
        AndroidCreateJournal::open(core, private_root, &installation.installed, scope)?
    } else {
        AndroidCreateJournal::open_existing(core, private_root, &installation.installed, scope)?
    };
    // 只要有过创建意图，缺失映像就意味着存储损坏。拒绝用新的空映像覆盖历史。
    let can_initialize = initialize && !journal.has_creates()?;
    let open_store = if can_initialize {
        AndroidImageStore::open
    } else if initialize {
        AndroidImageStore::upgrade_existing
    } else {
        AndroidImageStore::open_existing
    };
    let store = open_store(core, private_root, &installation.installed, scope,
        &installation.technical.migrations_hash)?;
    if !can_initialize && store.committed_head()?.is_none() {
        return Err(wire::UNAVAILABLE.into());
    }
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
        None if !can_initialize => return Err(wire::UNAVAILABLE.into()),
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
                |call| prepare_read_callback(&mut prepare, call),
            )?;
            prepare.finish(&response)?
        }
    };
    if head.generation == 0 || head.image_hash.is_empty() {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    let mut session = AndroidStoreSession {
        // 旧代安装继续提供五方法。模型通路在绑定第二个 Binder 之前必须独立验真。
        turn_installation: host.check_turn_installation(&installation),
        transport,
        authority,
        store,
        journal,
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

    /// 首次持久插入才创建；Known 也必须回原号核对，不能把缓存上游 ID 直接当成功。
    pub fn create_or_recover(
        &mut self,
        original_request_id: &str,
        local_session_id: &str,
    ) -> Result<wire::CreateStatusOutcome> {
        use wire::CreateStatusOutcome::Known;
        self.journal.check_binding(&self.identity)?;
        let request = wire::create_session_request(
            original_request_id,
            &self.epoch.run_epoch,
            local_session_id,
        )?;
        let deadline = Instant::now() + CALL_TIME;
        self.authority.set_deadline(deadline)?;
        self.queue.arm(deadline)?;
        let dispatch = self.journal.begin(original_request_id, local_session_id)
            .map_err(|error| format!("create-journal:{error}"))?;
        match dispatch {
            Dispatch::First => {
                let mut operation = CreateOperation::start(
                    &self.authority,
                    &self.store,
                    original_request_id,
                    local_session_id,
                    deadline,
                ).map_err(|error| format!("create-operation-start:{error}"))?;
                let reply = exchange(
                    &self.transport,
                    &self.queue,
                    deadline,
                    |transport| transport.call(2, &request, deadline),
                    |call| create_callback(&mut operation, &self.transport, call),
                ).map_err(|error| format!("create-exchange:{error}"))?;
                if reply.fd.is_some() {
                    return Err(wire::INVALID_REQUEST.into());
                }
                let bound = wire::read_request(&request)?;
                let outcome = wire::check_reply(&reply.envelope, &bound)?;
                if let wire::ReplyOutcome::Error { code } = outcome {
                    return Err(format!("create-service-error:{}", code.code()));
                }
                match outcome {
                    wire::ReplyOutcome::Created { upstream_session_id } => {
                        let published = operation.finish().map_err(|error| format!("create-finish:{error}"))?;
                        let receipt = published.create_receipt.ok_or(wire::UNAVAILABLE)?;
                        if receipt.local_session_id != local_session_id
                            || receipt.upstream_session_id != upstream_session_id
                        {
                            return Err(wire::IDENTITY_MISMATCH.into());
                        }
                        self.journal.confirm(original_request_id, local_session_id, &upstream_session_id)
                            .map_err(|error| format!("create-confirm:{error}"))?;
                        Ok(Known { upstream_session_id })
                    }
                    _ => {
                        drop(operation);
                        self.reconcile_create(original_request_id, local_session_id)
                    },
                }
            }
            Dispatch::Reconcile => self.reconcile_create(original_request_id, local_session_id),
            Dispatch::Known(_) => {
                let status = self.query_create_status(original_request_id, local_session_id)?;
                if let Known { upstream_session_id } = &status {
                    self.validate_known(original_request_id, local_session_id, upstream_session_id)?;
                }
                Ok(status)
            }
        }
    }

    pub(crate) fn reconcile_create(
        &mut self,
        original_request_id: &str,
        local_session_id: &str,
    ) -> Result<wire::CreateStatusOutcome> {
        use wire::CreateStatusOutcome::Known;
        let status = self.query_create_status(original_request_id, local_session_id)?;
        if let Known { upstream_session_id } = &status {
            self.journal.confirm(original_request_id, local_session_id, upstream_session_id)?;
        }
        Ok(status)
    }

    fn validate_known(
        &mut self,
        original_request_id: &str,
        local_session_id: &str,
        upstream_session_id: &str,
    ) -> Result<()> {
        let journal_upstream = self.journal.upstream(local_session_id)?;
        let original_hash = self.store.create_request_hash(original_request_id, local_session_id)?;
        let published = self.store.published(original_request_id, &original_hash)?
            .ok_or(wire::CONFLICT)?;
        let receipt = published.create_receipt.as_ref().ok_or(wire::CONFLICT)?;
        if journal_upstream != upstream_session_id
            || receipt.local_session_id != local_session_id
            || receipt.upstream_session_id != upstream_session_id
            || receipt.original_request_hash != original_hash
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let head = self.store.committed_head()?.ok_or(wire::UNAVAILABLE)?;
        if published.generation > head.generation {
            return Err(wire::CONFLICT.into());
        }
        if published.generation == head.generation && published.image_hash != head.image_hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        self.journal.confirm(original_request_id, local_session_id, upstream_session_id)
    }

    pub fn create_status(
        &mut self,
        original_request_id: &str,
        local_session_id: &str,
    ) -> Result<wire::CreateStatusOutcome> {
        self.query_create_status(original_request_id, local_session_id)
    }

    fn query_create_status(
        &mut self,
        original_request_id: &str,
        local_session_id: &str,
    ) -> Result<wire::CreateStatusOutcome> {
        use wire::CreateStatusOutcome::Known;
        let outer_request_id = request_id();
        let request = wire::get_create_status_request(
            &outer_request_id,
            &self.epoch.run_epoch,
            local_session_id,
            original_request_id,
        )?;
        let deadline = Instant::now() + CALL_TIME;
        self.authority.set_deadline(deadline)?;
        self.queue.arm(deadline)?;
        let mut operation = ReadOperation::start(
            &self.authority,
            &self.store,
            &outer_request_id,
            ReadTask::Status {
                local_session_id: local_session_id.into(),
                target_request_id: original_request_id.into(),
            },
            deadline,
        )?;
        let reply = exchange(
            &self.transport,
            &self.queue,
            deadline,
            |transport| transport.call(4, &request, deadline),
            |call| business_read_callback(&mut operation, call),
        )?;
        if reply.fd.is_some() {
            return Err(wire::INVALID_REQUEST.into());
        }
        let bound = wire::read_request(&request)?;
        let outcome = wire::check_reply(&reply.envelope, &bound)?;
        if let wire::ReplyOutcome::Error { code } = outcome {
            return Err(code.code().into());
        }
        let wire::ReplyOutcome::CreateStatus(state) = outcome else {
            return Err(wire::INVALID_REQUEST.into());
        };
        let observation = operation.finish()?.observation.ok_or(wire::INVALID_REQUEST)?;
        let status = match &state {
            Known { .. } => "known",
            wire::CreateStatusOutcome::NeedsConfirmation => "needs_confirmation",
        };
        if observation["targetRequestId"] != original_request_id
            || observation["localSessionId"] != local_session_id
            || observation["status"] != status
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        if let Known { upstream_session_id } = &state {
            let original_hash = self.store.create_request_hash(original_request_id, local_session_id)?;
            if observation["upstreamSessionId"] != *upstream_session_id
                || observation["originalRequestHash"] != original_hash
            {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
        }
        Ok(state)
    }

    pub fn read_messages(
        &mut self,
        local_session_id: &str,
        limit: u16,
    ) -> Result<Vec<super::ProjectedMessage>> {
        project_page(&self.read_message_page(local_session_id, limit)?)
    }

    /// 只在同一份已核原始页上确认本轮，再返回整页纯文本。旧轮次不在最近 100 条时
    /// 返回未找到，禁止按尾条位置、相同提问或投影后的数组下标猜测关联。
    pub(crate) fn read_published_turn(
        &mut self,
        local: &str,
        user_id: &str,
        assistant_id: &str,
        user_text: &str,
        result_hash: &str,
    ) -> Result<Vec<super::ProjectedMessage>> {
        self.turn_installation.clone()?;
        if user_id == assistant_id {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let page = self.read_message_page(local, 100)?;
        let user = published_message_text(&page, user_id, "user", None)?;
        let assistant = published_message_text(&page, assistant_id, "assistant", Some(user_id))?;
        let result = super::android_store_binder::encode(&json!({"proposalJson": assistant}))?;
        if user != user_text || crate::job_store::digest(&result) != result_hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        // 仅返回上面已核对正文、父链与摘要的两条消息。普通历史查询仍投影整页。
        super::message_projection::project_turn(&page, super::android_turn_broker_wire::MAX_PIPE_BYTES,
            user_id, assistant_id).map_err(|error|format!("read-project:{error}"))
    }

    /// 回读只接受 journal 已核对的上游映射。内联和管道共用 wire 的归属、
    /// 消息与段落 ID 唯一性校验，未投影的原始页只在本模块内使用。
    fn read_message_page(
        &mut self,
        local_session_id: &str,
        limit: u16,
    ) -> Result<Vec<serde_json::Value>> {
        self.journal.check_binding(&self.identity)?;
        let known_upstream = self.journal.upstream(local_session_id)?;
        let outer_request_id = request_id();
        let request = wire::read_session_request(
            &outer_request_id,
            &self.epoch.run_epoch,
            local_session_id,
            &known_upstream,
            limit,
        )?;
        let deadline = Instant::now() + CALL_TIME;
        self.authority.set_deadline(deadline)?;
        self.queue.arm(deadline)?;
        let mut operation = ReadOperation::start(
            &self.authority,
            &self.store,
            &outer_request_id,
            ReadTask::Messages {
                local_session_id: local_session_id.into(),
                upstream_session_id: known_upstream.clone(),
                limit,
            },
            deadline,
        )?;
        let reply = exchange(
            &self.transport,
            &self.queue,
            deadline,
            |transport| transport.call(3, &request, deadline),
            |call| business_read_callback(&mut operation, call),
        ).map_err(|error| format!("read-exchange:{error}"))?;
        let bound = wire::read_request(&request)?;
        let outcome = wire::check_reply(&reply.envelope, &bound)?;
        if let wire::ReplyOutcome::Error { code } = outcome {
            return Err(format!("read-service-error:{}", code.code()));
        }
        let result = operation.finish().map_err(|error| format!("read-finish:{error}"))?;
        if result.observation.is_some() {
            return Err(wire::INVALID_REQUEST.into());
        }
        let wire::ReplyOutcome::Read { upstream_session_id, page } = outcome else {
            return Err(wire::INVALID_REQUEST.into());
        };
        if upstream_session_id != known_upstream {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let messages = match (page, reply.fd) {
            (wire::ReadOutcome::Inline { messages }, None) => messages,
            (wire::ReadOutcome::Pipe { bytes, sha256 }, Some(fd)) => {
                let data = self.transport.read_pipe(fd, bytes, deadline)?;
                wire::validate_pipe_messages(&data, bytes, &sha256, limit, &known_upstream)?
            }
            _ => return Err(wire::INVALID_REQUEST.into()),
        };
        Ok(messages)
    }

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

fn project_page(messages: &[serde_json::Value]) -> Result<Vec<super::ProjectedMessage>> {
    super::message_projection::project_bounded(messages, super::android_turn_broker_wire::MAX_PIPE_BYTES)
        .map_err(|error| format!("read-project:{error}"))
}

fn published_message_text<'a>(
    page: &'a [serde_json::Value],
    id: &str,
    role: &str,
    parent: Option<&str>,
) -> Result<&'a str> {
    let message = page.iter()
        .find(|message| message["info"]["id"].as_str() == Some(id))
        .ok_or(wire::NOT_FOUND)?;
    let info = &message["info"];
    let parent_matches = match parent {
        Some(user_id) => info["parentID"].as_str() == Some(user_id),
        None => info.get("parentID").is_none(),
    };
    if info["role"].as_str() != Some(role) || !parent_matches {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    // 当前 worker 为本轮两条消息各写一段原文。多段拼接会凭空插入换行，
    // 合成段也不会进入页面，二者都不能作为本轮正文的凭据。
    let [part] = message["parts"].as_array().ok_or(wire::INVALID_REQUEST)?.as_slice() else {
        return Err(wire::INVALID_REQUEST.into());
    };
    if part["type"] != "text" || part.get("synthetic").is_some_and(|flag| flag.as_bool() != Some(false)) {
        return Err(wire::INVALID_REQUEST.into());
    }
    part["text"].as_str()
        .filter(|text| !text.trim().is_empty() && !text.contains('\0'))
        .ok_or_else(|| wire::INVALID_REQUEST.into())
}

impl Drop for AndroidStoreSession {
    fn drop(&mut self) {
        self.authority.revoke();
        self.queue.revoke();
        self.transport.close();
    }
}

#[path = "android_turn_client.rs"]
mod turn;

fn exchange<T, F, H>(
    transport: &Arc<BinderTransport>, queue: &CallbackQueue, deadline: Instant, operation: F, handler: H,
) -> Result<T>
where
    T: Send,
    F: FnOnce(&BinderTransport) -> Result<T> + Send,
    H: FnMut(&mut CallbackInvocation) -> Result<CallbackReply>,
{
    exchange_with_pump(transport, queue, deadline, operation, handler, || Ok(()))
}

fn exchange_with_pump<T, F, H>(
    transport: &Arc<BinderTransport>,
    queue: &CallbackQueue,
    deadline: Instant,
    operation: F,
    mut handler: H,
    mut pump: impl FnMut() -> Result<()>,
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
            // 两种反向回调都由持有 SQLite 的同一槽线程消费，不能跨线程共享原生数据库句柄。
            if let Err(code) = pump() {
                queue.revoke();
                transport.close();
                return Err(code);
            }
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

fn prepare_read_callback(prepare: &mut ReadPreparation<'_>, call: &mut CallbackInvocation) -> Result<CallbackReply> {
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

fn create_callback(
    operation: &mut CreateOperation<'_>,
    transport: &Arc<BinderTransport>,
    call: &mut CallbackInvocation,
) -> Result<CallbackReply> {
    match call.operation() {
        CallbackOperation::Checkout => {
            let (envelope, image) = operation.checkout(call.origin(), call.request())?;
            CallbackReply::new(envelope, Some(image))
        },
        CallbackOperation::Publish => {
            let request = Request::parse(Operation::Publish, call.request())?;
            let bytes = request.params()["candidateBytes"].as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .filter(|value| (512..=MAX_IMAGE).contains(value))
                .ok_or(wire::INVALID_REQUEST)?;
            let fd = call.take_candidate().ok_or(wire::INVALID_REQUEST)?;
            let image = read_callback_pipe(fd, bytes, call.deadline())?;
            if image.len() != bytes { return Err(wire::INVALID_REQUEST.into()); }
            let response = operation.publish(
                call.origin(), call.request(), &image,
                |request, image, deadline| verify_on_thread(transport, request, image, deadline),
            )?;
            CallbackReply::new(response, None)
        }
        CallbackOperation::Release => {
            CallbackReply::new(operation.release(call.origin(), call.request())?, None)
        },
        CallbackOperation::Confirm => Err(wire::INVALID_REQUEST.into()),
    }
}

fn business_read_callback(
    operation: &mut ReadOperation<'_>,
    call: &mut CallbackInvocation,
) -> Result<CallbackReply> {
    match call.operation() {
        CallbackOperation::Checkout => {
            let (envelope, image) = operation.checkout(call.origin(), call.request())?;
            CallbackReply::new(envelope, Some(image))
        },
        CallbackOperation::Release => {
            CallbackReply::new(operation.release(call.origin(), call.request())?, None)
        },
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

/// 停止与恢复必须也能在服务进程不可用时找到原始上游身份。此处不创建会话、不发送请求。
pub(crate) fn resolve_session(
    host: &AndroidBinderHost, core: &CoreHost, private_root: &Path, scope: &wire::HandshakeScope,
    local_id: &str,
) -> Result<String> {
    let installation = host.read_installation()?;
    AndroidCreateJournal::open_existing(core, private_root, &installation.installed, scope)?.upstream(local_id)
}
