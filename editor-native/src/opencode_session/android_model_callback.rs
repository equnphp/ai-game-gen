//! 一次用户授权仅对应一轮模型回调。由已通过握手的宿主登记，不相信请求中自报的进程或作用域。
//! 宿主持有 ModelCallback，Java 侧以 id().to_string() 构造 OpenCodeModelCallback，
//! 在 startTurn 之前用 watchService(IBinder) 绑定已确认的远端；撤权/断线后旧句柄作废。

use super::{
    Result,
    android_store_binder::encode,
    android_turn::ModelKey,
    android_turn_broker_wire::{
        self as broker, BrokerRequest, ModelPage, ModelPhase, ModelSummary,
    },
    android_wire as wire,
};
use crate::job_store::{digest, uuid_text};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

/// 三项都必须来自同一次已验证的存储 attach 反调，不能取自 PackageManager 的宿主 UID。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelCaller {
    pub uid: u32,
    pub pid: u32,
    pub android_user: u32,
}

/// 本次调用已核对 Binder 身份、epoch、操作和完整五元组。宿主须在自己的派发 CAS 前
/// 再检查 require_active()、持久授权、已提交用户消息、凭据版本与额度。
#[derive(Clone)]
pub struct ModelInvocation {
    pub caller: ModelCaller,
    pub run_epoch: String,
    pub request_id: String,
    pub key: ModelKey,
    pub deadline: Instant,
    revoked: Arc<AtomicBool>,
}

impl ModelInvocation {
    pub fn require_active(&self) -> Result<()> {
        if self.revoked.load(Ordering::Acquire) {
            return Err(wire::STALE_EPOCH.into());
        }
        if Instant::now() >= self.deadline {
            return Err(wire::TIMEOUT.into());
        }
        Ok(())
    }
}

/// 唯一业务交接点。只允许同步登记和读取已落盘的结果，网络必须异步且由宿主负责。
pub trait ModelBroker: Send + Sync + 'static {
    fn claim_model(&self, call: &ModelInvocation) -> Result<ModelSummary>;
    fn read_model(&self, call: &ModelInvocation) -> Result<(ModelSummary, ModelPage)>;

    /// 已有管道描述时从同一条不可变结果取回规范 JSON 原字节。宿主若直接返回 Inline
    /// 的实际文本，则由回调自动按字节和码点上限决定是否转管道，不需要覆写本方法。
    fn read_pipe(&self, _call: &ModelInvocation, _summary: &ModelSummary) -> Result<Vec<u8>> {
        Err(wire::UNAVAILABLE.into())
    }
}

struct Entry {
    caller: ModelCaller,
    run_epoch: String,
    key: ModelKey,
    allow_submit: bool,
    broker: Arc<dyn ModelBroker>,
    revoked: Arc<AtomicBool>,
    // 一把锁只保护这一轮的短回调。首次 submit 进入业务层后，后续请求仅回读。
    submitted: Mutex<bool>,
}

/// 单轮回调的唯一生命周期。重连消费已有结果时必须传 allow_submit=false。
pub struct ModelCallback {
    id: Uuid,
    entry: Arc<Entry>,
}

impl ModelCallback {
    pub fn register(
        caller: ModelCaller,
        run_epoch: &str,
        key: ModelKey,
        allow_submit: bool,
        broker: Arc<dyn ModelBroker>,
    ) -> Result<Self> {
        caller.validate()?;
        if !uuid_text(run_epoch) {
            return Err(wire::INVALID_REQUEST.into());
        }
        key.validate()?;
        let id = Uuid::new_v4();
        let entry = Arc::new(Entry {
            caller,
            run_epoch: run_epoch.to_owned(),
            key,
            allow_submit,
            broker,
            revoked: Arc::new(AtomicBool::new(false)),
            submitted: Mutex::new(false),
        });
        let mut registry = registry().lock().map_err(|_| wire::UNAVAILABLE)?;
        if registry.contains_key(&id)
            || registry.values().any(|live| {
                live.run_epoch == run_epoch
                    && live.key == entry.key
                    && !live.revoked.load(Ordering::Acquire)
            })
        {
            return Err(wire::CONFLICT.into());
        }
        registry.insert(id, Arc::clone(&entry));
        Ok(Self { id, entry })
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    pub fn revoked(&self) -> bool {
        self.entry.revoked.load(Ordering::Acquire)
    }

    pub fn revoke(&self) {
        self.entry.revoked.store(true, Ordering::Release);
        unregister(&self.id);
    }
}

impl Drop for ModelCallback {
    fn drop(&mut self) {
        self.revoke();
    }
}

impl ModelCaller {
    fn validate(&self) -> Result<()> {
        // Android UID 自带用户号。既核分区也核本代 Service 实际 UID/PID，不把 PID 当授权。
        if self.uid % 100_000 <= 1000
            || self.uid > i32::MAX as u32
            || self.android_user != self.uid / 100_000
            || self.pid == 0
            || self.pid > i32::MAX as u32
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        Ok(())
    }
}

fn registry() -> &'static Mutex<HashMap<Uuid, Arc<Entry>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<Uuid, Arc<Entry>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn unregister(id: &Uuid) {
    // 不持全局锁等待业务、析构 broker 或执行任何跨进程操作。
    let old = registry().lock().ok().and_then(|mut map| map.remove(id));
    if let Some(entry) = old {
        entry.revoked.store(true, Ordering::Release);
    }
}

fn lookup(id: &Uuid) -> Result<Arc<Entry>> {
    let entry = registry()
        .lock()
        .map_err(|_| wire::UNAVAILABLE)?
        .get(id)
        .cloned()
        .ok_or(wire::STALE_EPOCH)?;
    if entry.revoked.load(Ordering::Acquire) {
        return Err(wire::STALE_EPOCH.into());
    }
    Ok(entry)
}

struct Reply {
    envelope: Vec<u8>,
    // 只有 readModel 的 pipe 页有正文。不能向隔离进程返回凭据、原始端点或供应商报文。
    body: Vec<u8>,
}

fn fail_reply(
    method: &str,
    request: Option<&BrokerRequest>,
    code: &str,
    may_have_submitted: bool,
) -> Result<Reply> {
    // 未通过身份与五元组核对时，不向对端回显其自报的请求号和运行代次。
    let code = match code {
        wire::INVALID_REQUEST
        | wire::IDENTITY_MISMATCH
        | wire::SCOPE_MISMATCH
        | wire::STALE_EPOCH
        | wire::UNAVAILABLE
        | wire::BUSY
        | wire::TIMEOUT
        | wire::CONFLICT
        | wire::NOT_FOUND
        | wire::LIMIT
        | "OPENCODE_MODEL_UNAVAILABLE"
        | "OPENCODE_MODEL_GRANT_INVALID"
        | "OPENCODE_MODEL_GENERATION_FAILED" => code,
        _ => wire::UNAVAILABLE,
    };
    let outcome = if may_have_submitted {
        "submitted_unknown"
    } else {
        "not_submitted"
    };
    Ok(Reply {
        envelope: encode(&json!({
            "protocolVersion":broker::PROTOCOL_VERSION,
            "requestId":request.map(BrokerRequest::request_id),
            "runEpoch":request.map(BrokerRequest::run_epoch),
            "method":method,"ok":false,"error":{"code":code,"outcome":outcome},
        }))?,
        body: Vec::new(),
    })
}

fn success(request: &BrokerRequest, data: Value) -> Result<Vec<u8>> {
    encode(&json!({
        "protocolVersion":broker::PROTOCOL_VERSION,
        "requestId":request.request_id(),"runEpoch":request.run_epoch(),
        "method":request.method(),"ok":true,"data":data,
    }))
}

fn summary_value(summary: &ModelSummary, request: &BrokerRequest) -> Result<Value> {
    if &summary.key != request.key() {
        return Err(wire::CONFLICT.into());
    }
    let key = &summary.key;
    let value = json!({
        "turnId":key.turn_id,"startRequestId":key.start_request_id,"planHash":key.plan_hash,
        "modelCallId":key.model_call_id,"inputHash":key.input_hash,
        "phase":summary.phase.as_str(),"resultHash":summary.result_hash,
    });
    if (summary.phase == ModelPhase::Succeeded) != summary.result_hash.is_some() {
        return Err(wire::CONFLICT.into());
    }
    Ok(value)
}

fn submit_reply(request: &BrokerRequest, summary: ModelSummary) -> Result<Reply> {
    let envelope = success(request, summary_value(&summary, request)?)?;
    if envelope.len() > wire::MAX_ENVELOPE {
        return Err(wire::LIMIT.into());
    }
    broker::check_submit_receipt(&envelope, request.request_id(), request.run_epoch())?;
    Ok(Reply {
        envelope,
        body: Vec::new(),
    })
}

fn result_bytes(text: &str) -> Result<Vec<u8>> {
    if text.is_empty() || text.contains('\0') {
        return Err(wire::INVALID_REQUEST.into());
    }
    if text.len() > broker::MAX_PIPE_BYTES {
        return Err(wire::LIMIT.into());
    }
    let bytes = encode(&json!({"proposalJson":text}))?;
    if bytes.len() > broker::MAX_PIPE_BYTES {
        return Err(wire::LIMIT.into());
    }
    Ok(bytes)
}

fn read_reply(
    request: &BrokerRequest,
    call: &ModelInvocation,
    backend: &dyn ModelBroker,
    summary: ModelSummary,
    page: ModelPage,
) -> Result<Reply> {
    let model = summary_value(&summary, request)?;
    let succeeded = summary.phase == ModelPhase::Succeeded;
    if succeeded == matches!(page, ModelPage::None) {
        return Err(wire::CONFLICT.into());
    }
    let make = |page: Value| success(request, json!({"model":model,"page":page}));
    let mut body = Vec::new();
    let envelope = match page {
        ModelPage::None => make(json!({"mode":"none"}))?,
        ModelPage::Inline { proposal_json } => {
            let raw = result_bytes(&proposal_json)?;
            let hash = digest(&raw);
            if summary.result_hash.as_deref() != Some(hash.as_str()) {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            // 内联须同时满足码点数与整个信封的 32 KiB 字节限制。超出时整份规范结果改走管道。
            let inline = if proposal_json.chars().count() <= broker::MAX_PROPOSAL_CHARS {
                Some(make(
                    json!({"mode":"inline","result":{"proposalJson":proposal_json}}),
                )?)
            } else {
                None
            };
            if let Some(envelope) = inline.filter(|raw| raw.len() <= wire::MAX_ENVELOPE) {
                envelope
            } else {
                body = raw;
                make(json!({"mode":"pipe","bytes":body.len(),"sha256":hash}))?
            }
        }
        ModelPage::Pipe { bytes, ref sha256 } => {
            if bytes == 0 || bytes > broker::MAX_PIPE_BYTES {
                return Err(wire::LIMIT.into());
            }
            call.require_active()?;
            body = backend.read_pipe(call, &summary)?;
            broker::verify_pipe_payload(&body, &page)?;
            let value = crate::core_host::wire::parse(&body, broker::MAX_PIPE_BYTES)
                .map_err(|_| wire::INVALID_REQUEST)?;
            let proposal = value["proposalJson"]
                .as_str()
                .ok_or(wire::INVALID_REQUEST)?;
            // 模型代 worker 只接受规范原字节。完整重编码对照也排除额外字段、尾空白和别名。
            if result_bytes(proposal)? != body || summary.result_hash.as_ref() != Some(sha256) {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            make(json!({"mode":"pipe","bytes":bytes,"sha256":sha256}))?
        }
    };
    if envelope.len() > wire::MAX_ENVELOPE {
        return Err(wire::LIMIT.into());
    }
    let (_, verified_page) =
        broker::check_read_receipt(&envelope, request.request_id(), request.run_epoch())?;
    if !body.is_empty() {
        broker::verify_pipe_payload(&body, &verified_page)?;
    }
    Ok(Reply { envelope, body })
}

fn invoke(
    id: &Uuid,
    caller: ModelCaller,
    method: &str,
    raw: &[u8],
    deadline: Instant,
) -> Result<Reply> {
    caller.validate()?;
    let entry = lookup(id)?;
    if entry.caller != caller {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    let request = match broker::parse_request(raw) {
        Ok(req) if req.method() == method => req,
        _ => return fail_reply(method, None, wire::INVALID_REQUEST, false),
    };
    if request.run_epoch() != entry.run_epoch {
        return fail_reply(method, None, wire::STALE_EPOCH, false);
    }
    if request.key() != &entry.key {
        return fail_reply(method, None, wire::CONFLICT, false);
    }
    let call = ModelInvocation {
        caller,
        run_epoch: entry.run_epoch.clone(),
        request_id: request.request_id().into(),
        key: entry.key.clone(),
        deadline,
        revoked: Arc::clone(&entry.revoked),
    };
    call.require_active()?;
    let mut submitted = match entry.submitted.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) => {
            return fail_reply(method, Some(&request), wire::BUSY, false);
        }
        Err(_) => return Err(wire::UNAVAILABLE.into()),
    };
    // 单句柄在未知结果后不重试 claim；跨句柄及进程重连的唯一性仍由宿主持久 CAS 决定。
    let submit = method == broker::METHOD_SUBMIT_MODEL;
    if submit && !entry.allow_submit {
        return fail_reply(
            method,
            Some(&request),
            "OPENCODE_MODEL_GRANT_INVALID",
            false,
        );
    }
    let result = if submit {
        let summary = if *submitted {
            entry.broker.read_model(&call).map(|(summary, _)| summary)
        } else {
            *submitted = true;
            call.require_active()?;
            entry.broker.claim_model(&call)
        };
        summary.and_then(|value| submit_reply(&request, value))
    } else {
        entry.broker.read_model(&call).and_then(|(summary, page)| {
            read_reply(&request, &call, entry.broker.as_ref(), summary, page)
        })
    };
    call.require_active()?;
    match result {
        Ok(reply) => Ok(reply),
        Err(code) => fail_reply(method, Some(&request), &code, submit),
    }
}

#[cfg(target_os = "android")]
mod jni_bridge {
    use super::*;
    use jni::{
        Env, EnvUnowned, JValue, jni_sig, jni_str,
        objects::{JByteArray, JClass, JObject, JString},
    };

    // JNI 异常与 panic 在进程内截断，Java 把空值转成固定 IPC 错误，不向服务泄露原始文本。
    struct CallbackError;
    impl<T: Default, E: std::error::Error> jni::errors::ErrorPolicy<T, E> for CallbackError {
        type Captures<'env: 'method, 'method> = ();

        fn on_error<'env: 'method, 'method>(
            _env: &mut Env<'env>,
            _capture: &mut Self::Captures<'env, 'method>,
            _error: E,
        ) -> jni::errors::Result<T> {
            Ok(T::default())
        }

        fn on_panic<'env: 'method, 'method>(
            _env: &mut Env<'env>,
            _capture: &mut Self::Captures<'env, 'method>,
            _panic: Box<dyn std::any::Any + Send + 'static>,
        ) -> jni::errors::Result<T> {
            Ok(T::default())
        }
    }

    fn token(env: &mut Env<'_>, handle: &JString<'_>) -> jni::errors::Result<Uuid> {
        if !handle.is_null() {
            let text = handle.try_to_string(env)?;
            if uuid_text(&text) {
                if let Ok(id) = Uuid::parse_str(&text) {
                    return Ok(id);
                }
            }
        }
        Err(jni::errors::Error::NullPtr("invalid model callback"))
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_aimeta_gamegen_OpenCodeModelCallback_nativeInvoke<'caller>(
        mut unowned: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        handle: JString<'caller>,
        uid: i32,
        pid: i32,
        user: i32,
        operation: i32,
        request: JByteArray<'caller>,
        remaining_nanos: i64,
    ) -> JObject<'caller> {
        unowned
            .with_env(|env| -> jni::errors::Result<_> {
                if !(1..=15_000_000_000).contains(&remaining_nanos)
                    || uid <= 0
                    || pid <= 0
                    || user < 0
                {
                    return Ok(JObject::null());
                }
                let deadline = Instant::now() + Duration::from_nanos(remaining_nanos as u64);
                let id = token(env, &handle)?;
                let caller = ModelCaller {
                    uid: uid as u32,
                    pid: pid as u32,
                    android_user: user as u32,
                };
                let method = match operation {
                    1 => broker::METHOD_SUBMIT_MODEL,
                    2 => broker::METHOD_READ_MODEL,
                    _ => return Ok(JObject::null()),
                };
                if request.is_null() || request.len(env)? > wire::MAX_ENVELOPE {
                    return Ok(JObject::null());
                }
                let raw = env.convert_byte_array(&request)?;
                let reply = match invoke(&id, caller, method, &raw, deadline) {
                    Ok(reply) => reply,
                    Err(_) => return Ok(JObject::null()),
                };
                let envelope = env.byte_array_from_slice(&reply.envelope)?;
                let body = env.byte_array_from_slice(&reply.body)?;
                let class = env.find_class(jni_str!(
                    "com/aimeta/gamegen/OpenCodeModelCallback$Response"
                ))?;
                env.new_object(
                    &class,
                    jni_sig!("([B[B)V"),
                    &[JValue::Object(&envelope), JValue::Object(&body)],
                )
            })
            .resolve::<CallbackError>()
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_aimeta_gamegen_OpenCodeModelCallback_nativeLive<'caller>(
        mut unowned: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        handle: JString<'caller>,
    ) -> i32 {
        unowned
            .with_env(|env| -> jni::errors::Result<_> {
                let id = token(env, &handle)?;
                Ok(if lookup(&id).is_ok() { 1 } else { 0 })
            })
            .resolve::<CallbackError>()
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_com_aimeta_gamegen_OpenCodeModelCallback_nativeRevoke<'caller>(
        mut unowned: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        handle: JString<'caller>,
    ) {
        unowned
            .with_env(|env| -> jni::errors::Result<_> {
                let id = token(env, &handle)?;
                unregister(&id);
                Ok(())
            })
            .resolve::<CallbackError>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const CALLER: ModelCaller = ModelCaller {
        uid: 199_003,
        pid: 412,
        android_user: 1,
    };

    #[derive(Default)]
    struct Ledger {
        claims: AtomicUsize,
        reads: AtomicUsize,
        result: Option<String>,
        wrong_hash: bool,
    }

    impl ModelBroker for Ledger {
        fn claim_model(&self, call: &ModelInvocation) -> Result<ModelSummary> {
            call.require_active()?;
            self.claims.fetch_add(1, Ordering::SeqCst);
            Ok(ModelSummary {
                key: call.key.clone(),
                phase: ModelPhase::InFlight,
                result_hash: None,
            })
        }

        fn read_model(&self, call: &ModelInvocation) -> Result<(ModelSummary, ModelPage)> {
            call.require_active()?;
            self.reads.fetch_add(1, Ordering::SeqCst);
            if let Some(text) = &self.result {
                let hash = if self.wrong_hash {
                    digest(b"bad")
                } else {
                    digest(&result_bytes(text)?)
                };
                return Ok((
                    ModelSummary {
                        key: call.key.clone(),
                        phase: ModelPhase::Succeeded,
                        result_hash: Some(hash),
                    },
                    ModelPage::Inline {
                        proposal_json: text.clone(),
                    },
                ));
            }
            Ok((
                ModelSummary {
                    key: call.key.clone(),
                    phase: ModelPhase::InFlight,
                    result_hash: None,
                },
                ModelPage::None,
            ))
        }
    }

    fn id() -> String {
        Uuid::new_v4().to_string()
    }

    fn setup(ledger: &Arc<Ledger>, allow_submit: bool) -> (ModelCallback, String, ModelKey) {
        let epoch = id();
        let key = ModelKey {
            turn_id: id(),
            start_request_id: id(),
            model_call_id: id(),
            plan_hash: digest(b"plan"),
            input_hash: digest(b"input"),
        };
        let callback =
            ModelCallback::register(CALLER, &epoch, key.clone(), allow_submit, ledger.clone())
                .unwrap();
        (callback, epoch, key)
    }

    fn end() -> Instant {
        Instant::now() + Duration::from_secs(15)
    }

    fn error(reply: Reply) -> Value {
        assert!(reply.body.is_empty());
        let header: Value = serde_json::from_slice(&reply.envelope).unwrap();
        assert_eq!(header["ok"], false);
        header["error"]["code"].clone()
    }

    #[test]
    fn submission_is_once_and_replay_is_read_only() {
        let ledger = Arc::new(Ledger::default());
        let (token, epoch, key) = setup(&ledger, true);
        let req = id();
        let raw = broker::submit_model_request(&req, &epoch, &key).unwrap();
        for _ in 0..2 {
            let reply = invoke(
                &token.id(),
                CALLER,
                broker::METHOD_SUBMIT_MODEL,
                &raw,
                end(),
            )
            .unwrap();
            let summary = broker::check_submit_receipt(&reply.envelope, &req, &epoch).unwrap();
            assert_eq!(summary.key, key);
            assert_eq!(summary.phase, ModelPhase::InFlight);
        }
        assert_eq!(ledger.claims.load(Ordering::SeqCst), 1);
        assert_eq!(ledger.reads.load(Ordering::SeqCst), 1);
        token.revoke();
        assert!(token.revoked());
        assert!(
            invoke(
                &token.id(),
                CALLER,
                broker::METHOD_SUBMIT_MODEL,
                &raw,
                end()
            )
            .is_err()
        );
    }

    #[test]
    fn mismatch_deadline_and_recovery_never_claim() {
        let ledger = Arc::new(Ledger::default());
        let (token, epoch, key) = setup(&ledger, false);
        let req = id();
        let raw = broker::submit_model_request(&req, &epoch, &key).unwrap();
        let submit = broker::METHOD_SUBMIT_MODEL;
        for caller in [
            ModelCaller { pid: 1, ..CALLER },
            ModelCaller {
                uid: 199_008,
                ..CALLER
            },
            ModelCaller {
                android_user: 0,
                ..CALLER
            },
        ] {
            assert!(invoke(&token.id(), caller, submit, &raw, end()).is_err());
        }
        assert!(invoke(&token.id(), CALLER, submit, &raw, Instant::now()).is_err());
        let send = |raw: &[u8]| error(invoke(&token.id(), CALLER, submit, raw, end()).unwrap());
        assert_eq!(send(&raw), "OPENCODE_MODEL_GRANT_INVALID");
        assert_eq!(
            send(&broker::submit_model_request(&req, &id(), &key).unwrap()),
            wire::STALE_EPOCH
        );
        let other = ModelKey {
            input_hash: digest(b"changed"),
            ..key.clone()
        };
        assert_eq!(
            send(&broker::submit_model_request(&req, &epoch, &other).unwrap()),
            wire::CONFLICT
        );
        let read = broker::read_model_request(&req, &epoch, &key).unwrap();
        assert_eq!(send(&read), wire::INVALID_REQUEST);
        let reply = invoke(&token.id(), CALLER, broker::METHOD_READ_MODEL, &read, end()).unwrap();
        assert_eq!(
            broker::check_read_receipt(&reply.envelope, &req, &epoch)
                .unwrap()
                .1,
            ModelPage::None
        );
        assert_eq!(ledger.claims.load(Ordering::SeqCst), 0);
        assert_eq!(ledger.reads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn only_verified_model_text_may_reach_inline_or_pipe() {
        for (text, pipe, wrong) in [
            ("短消息".to_owned(), false, false),
            ("中".repeat(15000), true, false),
            ("x".repeat(16385), true, false),
            ("不一致".to_owned(), false, true),
        ] {
            let ledger = Arc::new(Ledger {
                result: Some(text.clone()),
                wrong_hash: wrong,
                ..Ledger::default()
            });
            let (token, epoch, key) = setup(&ledger, false);
            let req = id();
            let raw = broker::read_model_request(&req, &epoch, &key).unwrap();
            let reply =
                invoke(&token.id(), CALLER, broker::METHOD_READ_MODEL, &raw, end()).unwrap();
            if wrong {
                assert_eq!(error(reply), wire::IDENTITY_MISMATCH);
                continue;
            }
            assert!(reply.envelope.len() <= wire::MAX_ENVELOPE);
            let (summary, page) =
                broker::check_read_receipt(&reply.envelope, &req, &epoch).unwrap();
            assert_eq!(summary.key, key);
            if pipe {
                broker::verify_pipe_payload(&reply.body, &page).unwrap();
                assert_eq!(result_bytes(&text).unwrap(), reply.body);
            } else {
                assert_eq!(
                    page,
                    ModelPage::Inline {
                        proposal_json: text
                    }
                );
                assert!(reply.body.is_empty());
            }
        }
        let overhead = encode(&json!({"proposalJson":""})).unwrap().len();
        assert_eq!(
            result_bytes(&"x".repeat(broker::MAX_PIPE_BYTES - overhead))
                .unwrap()
                .len(),
            broker::MAX_PIPE_BYTES
        );
        assert_eq!(
            result_bytes(&"x".repeat(broker::MAX_PIPE_BYTES - overhead + 1)).unwrap_err(),
            wire::LIMIT
        );
    }
}
