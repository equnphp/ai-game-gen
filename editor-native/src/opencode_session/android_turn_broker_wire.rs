//! Android OpenCode 模型 Broker（android-opencode-fps.1）submitModel/readModel 的纯数据 wire 增量。
//! 依据冻结合同 architecture/full-local-v1/packages/android-opencode-fps.1/android-turn.schema.json
//! 与同目录 aidl/com/aimeta/gamegen/opencode/turn/v1/ 三份 AIDL（已逐字节复制进 Android 工程）。
//! 本模块只构造请求、canonical 编码与核对报文：无 Binder/JNI、无网络、无 SQLite、无 UI，
//! 不发起模型调用也不虚构模型结果；回执文本（proposalJson、pipe 载荷）永远只是数据。
//! 请求恰五键、成功回执恰六键闭合；protocolVersion/method/ok 为冻结常量；
//! requestId/runEpoch 是 UUIDv4（复用 job_store::uuid_text 的版本+变体+规范小写判定）；
//! 摘要一律 "sha256:<64 位小写 hex>"；submit/read 的 params 恰是 super::android_turn::ModelKey 五字段。
//! 成功回执必须逐字回显请求的 requestId 与 runEpoch，否则分别按身份/epoch 不符拒绝。
//! ModelSummary 附加跨字段约束：resultHash 仅 phase=succeeded 非空，其余 phase 必须为 null。
//! Failure 帧（error.outcome 与 OPENCODE_MODEL_* 代号）的解码不在本文件范围，留给后续增量。
//! 请求沿用 offline wire 的 32 KiB 包络上限；回执沿用父模块 MAX_REPLY 有界解析
//! （inline 提案 16384 码点的多字节 UTF-8 可达约 49 KiB，32 KiB 会误拒合法载荷）。
//! 需在父模块注册后参与编译（本文件不改父模块），与 android_turn 同一门槛：
//!   #[cfg(any(target_os = "android", test))]
//!   #[path = "opencode_session/android_turn_broker_wire.rs"]
//!   pub mod android_turn_broker_wire;

use super::{
    MAX_REPLY, Result,
    android_turn::ModelKey,
    android_wire as wire,
};
use crate::core_host;
use serde_json::{Map, Value, json};

/// 冻结的协议版本常量。
pub const PROTOCOL_VERSION: &str = "gg-android-opencode-turn/1";
/// 本 Broker 只接受这两种方法；协议其余方法由 turn 通道负责，不在此放行。
pub const METHOD_SUBMIT_MODEL: &str = "submitModel";
pub const METHOD_READ_MODEL: &str = "readModel";
/// inline 提案文本的长度上界（JSON Schema 的 minLength/maxLength 按 Unicode 码点计数）。
pub const MAX_PROPOSAL_CHARS: usize = 16384;
/// pipe 回执声明的载荷字节上界。
pub const MAX_PIPE_BYTES: usize = 262144;

/// 模型调用的六个阶段；与 schema 的 ModelPhase 枚举一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelPhase {
    Queued,
    InFlight,
    Succeeded,
    Failed,
    Cancelled,
    NeedsConfirmation,
}

impl ModelPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::InFlight => "in_flight",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::NeedsConfirmation => "needs_confirmation",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "queued" => Self::Queued,
            "in_flight" => Self::InFlight,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "needs_confirmation" => Self::NeedsConfirmation,
            _ => return None,
        })
    }
}

/// 模型结果页。pipe 只声明字节数与摘要，由调用方读管道后用 verify_pipe_payload 对账。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelPage {
    None,
    Inline { proposal_json: String },
    Pipe { bytes: usize, sha256: String },
}

/// 模型调用状态摘要。五个身份字段复用 ModelKey，代表同一身份约束。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSummary {
    pub key: ModelKey,
    pub phase: ModelPhase,
    pub result_hash: Option<String>,
}

/// 严格解析后的 submitModel/readModel 请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrokerRequest {
    Submit {
        request_id: String,
        run_epoch: String,
        key: ModelKey,
    },
    Read {
        request_id: String,
        run_epoch: String,
        key: ModelKey,
    },
}

impl BrokerRequest {
    pub fn method(&self) -> &'static str {
        match self {
            Self::Submit { .. } => METHOD_SUBMIT_MODEL,
            Self::Read { .. } => METHOD_READ_MODEL,
        }
    }

    pub fn request_id(&self) -> &str {
        match self {
            Self::Submit { request_id, .. } | Self::Read { request_id, .. } => request_id,
        }
    }

    pub fn run_epoch(&self) -> &str {
        match self {
            Self::Submit { run_epoch, .. } | Self::Read { run_epoch, .. } => run_epoch,
        }
    }

    pub fn key(&self) -> &ModelKey {
        match self {
            Self::Submit { key, .. } | Self::Read { key, .. } => key,
        }
    }
}

/// 构造 submitModel 请求：canonical 字节、固定协议版本与方法名。
pub fn submit_model_request(request_id: &str, run_epoch: &str, key: &ModelKey) -> Result<Vec<u8>> {
    encode_request(METHOD_SUBMIT_MODEL, request_id, run_epoch, key)
}

/// 构造 readModel 请求：与 submitModel 同一 params 五字段，仅 method 不同。
pub fn read_model_request(request_id: &str, run_epoch: &str, key: &ModelKey) -> Result<Vec<u8>> {
    encode_request(METHOD_READ_MODEL, request_id, run_epoch, key)
}

fn encode_request(method: &str, request_id: &str, run_epoch: &str, key: &ModelKey) -> Result<Vec<u8>> {
    if !uuid_v4(request_id) || !uuid_v4(run_epoch) || key.validate().is_err() {
        return Err(wire::INVALID_REQUEST.into());
    }
    // 复用既有 canonical JSON（对象键 ASCII 升序），保证同一请求字节逐次稳定。
    super::android_store_binder::encode(&json!({
        "method": method,
        "params": params_value(key),
        "protocolVersion": PROTOCOL_VERSION,
        "requestId": request_id,
        "runEpoch": run_epoch,
    }))
}

fn params_value(key: &ModelKey) -> Value {
    json!({
        "inputHash": key.input_hash,
        "modelCallId": key.model_call_id,
        "planHash": key.plan_hash,
        "startRequestId": key.start_request_id,
        "turnId": key.turn_id,
    })
}

/// 从报文字节严格解析请求（严格 JSON、重复键、深度、BOM、NUL 由 core_host::wire 承担）。
pub fn parse_request(raw: &[u8]) -> Result<BrokerRequest> {
    let value = core_host::wire::parse(raw, wire::MAX_ENVELOPE)
        .map_err(|_| wire::INVALID_REQUEST.to_owned())?;
    parse_request_value(value)
}

/// 从已解析的 Value 严格解析请求；未知/缺失字段、错类型、非法常量一律拒绝。
pub fn parse_request_value(value: Value) -> Result<BrokerRequest> {
    let object = value.as_object().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if object.len() != 5
        || !["protocolVersion", "requestId", "runEpoch", "method", "params"]
            .iter()
            .all(|name| object.contains_key(*name))
        || object["protocolVersion"].as_str() != Some(PROTOCOL_VERSION)
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    let request_id = uuid_field(&object["requestId"])?;
    let run_epoch = uuid_field(&object["runEpoch"])?;
    let method = object["method"]
        .as_str()
        .ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    let key = parse_model_key(&object["params"])?;
    Ok(match method {
        METHOD_SUBMIT_MODEL => BrokerRequest::Submit {
            request_id,
            run_epoch,
            key,
        },
        METHOD_READ_MODEL => BrokerRequest::Read {
            request_id,
            run_epoch,
            key,
        },
        // startTurn/readTurn/stopTurn 属 turn 通道方法，本 Broker 报文一律不收。
        _ => return Err(wire::INVALID_REQUEST.into()),
    })
}

/// 核对 submitModel 成功回执：六键闭合、ok=true、method 冻结、requestId/runEpoch 必须回显请求。
pub fn check_submit_receipt(
    raw: &[u8],
    request_id: &str,
    run_epoch: &str,
) -> Result<ModelSummary> {
    let data = parse_success_envelope(raw, METHOD_SUBMIT_MODEL, request_id, run_epoch)?;
    parse_model_summary(&data)
}

/// 核对 readModel 成功回执：data 恰 {model, page} 两键，逐项严格解析。
pub fn check_read_receipt(
    raw: &[u8],
    request_id: &str,
    run_epoch: &str,
) -> Result<(ModelSummary, ModelPage)> {
    let data = parse_success_envelope(raw, METHOD_READ_MODEL, request_id, run_epoch)?;
    let object = data.as_object().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if object.len() != 2 || !object.contains_key("model") || !object.contains_key("page") {
        return Err(wire::INVALID_REQUEST.into());
    }
    let summary = parse_model_summary(&data["model"])?;
    let page = parse_model_page(&data["page"])?;
    Ok((summary, page))
}

/// 成功回执统一骨架：恰六键、协议/方法/ok 冻结、身份与 epoch 逐字回显。
fn parse_success_envelope(
    raw: &[u8],
    method: &str,
    request_id: &str,
    run_epoch: &str,
) -> Result<Value> {
    if !uuid_v4(request_id) || !uuid_v4(run_epoch) {
        return Err(wire::INVALID_REQUEST.into());
    }
    let value =
        core_host::wire::parse(raw, MAX_REPLY).map_err(|_| wire::INVALID_REQUEST.to_owned())?;
    let object = value.as_object().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if object.len() != 6
        || !["protocolVersion", "requestId", "runEpoch", "method", "ok", "data"]
            .iter()
            .all(|name| object.contains_key(*name))
        || object["protocolVersion"].as_str() != Some(PROTOCOL_VERSION)
        || object["method"].as_str() != Some(method)
        || object["ok"].as_bool() != Some(true)
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    if uuid_field(&object["requestId"])? != request_id {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    if uuid_field(&object["runEpoch"])? != run_epoch {
        return Err(wire::STALE_EPOCH.into());
    }
    Ok(object["data"].clone())
}

/// ModelSummary：恰七键；跨字段约束 resultHash 仅 succeeded 非空，其余必须为 null。
fn parse_model_summary(value: &Value) -> Result<ModelSummary> {
    let object = value.as_object().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if object.len() != 7
        || ![
            "turnId",
            "startRequestId",
            "planHash",
            "modelCallId",
            "inputHash",
            "phase",
            "resultHash",
        ]
        .iter()
        .all(|name| object.contains_key(*name))
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    let key = parse_model_key_fields(object)?;
    let phase = object["phase"]
        .as_str()
        .and_then(ModelPhase::parse)
        .ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    let result_hash = if object["resultHash"].is_null() {
        None
    } else {
        Some(sha_field(&object["resultHash"])?)
    };
    if result_hash.is_some() != (phase == ModelPhase::Succeeded) {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(ModelSummary {
        key,
        phase,
        result_hash,
    })
}

/// ModelPage 三形态：none 恰一键、inline 恰两键、pipe 恰三键；越界按 LIMIT，形状错误按 INVALID。
fn parse_model_page(value: &Value) -> Result<ModelPage> {
    let object = value.as_object().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    // mode 缺失时 Value 索引得 Null，避免 Map 索引对缺失键 panic。
    match value["mode"].as_str() {
        Some("none") => {
            if object.len() != 1 {
                return Err(wire::INVALID_REQUEST.into());
            }
            Ok(ModelPage::None)
        }
        Some("inline") => {
            if object.len() != 2 || !object.contains_key("result") {
                return Err(wire::INVALID_REQUEST.into());
            }
            let result = object["result"]
                .as_object()
                .ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
            if result.len() != 1 || !result.contains_key("proposalJson") {
                return Err(wire::INVALID_REQUEST.into());
            }
            let proposal = result["proposalJson"]
                .as_str()
                .ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
            // 提案只是数据文本，不解析执行；长度按码点与 schema minLength/maxLength 一致。
            let chars = proposal.chars().count();
            if chars == 0 {
                return Err(wire::INVALID_REQUEST.into());
            }
            if chars > MAX_PROPOSAL_CHARS {
                return Err(wire::LIMIT.into());
            }
            Ok(ModelPage::Inline {
                proposal_json: proposal.to_owned(),
            })
        }
        Some("pipe") => {
            if object.len() != 3 || !object.contains_key("bytes") || !object.contains_key("sha256")
            {
                return Err(wire::INVALID_REQUEST.into());
            }
            // as_u64 拒绝浮点与字符串 token；0 与越上界按 LIMIT，与 offline wire 一致。
            let bytes = object["bytes"]
                .as_u64()
                .ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
            if bytes == 0 || bytes > MAX_PIPE_BYTES as u64 {
                return Err(wire::LIMIT.into());
            }
            let sha256 = sha_field(&object["sha256"])?;
            Ok(ModelPage::Pipe {
                bytes: bytes as usize,
                sha256,
            })
        }
        _ => Err(wire::INVALID_REQUEST.into()),
    }
}

/// 管道读到原字节后与回执声明对账；载荷文本仍只是数据，不做任何解释执行。
pub fn verify_pipe_payload(raw: &[u8], page: &ModelPage) -> Result<()> {
    let ModelPage::Pipe { bytes, sha256 } = page else {
        return Err(wire::INVALID_REQUEST.into());
    };
    if raw.len() != *bytes || !sha_text(sha256) {
        return Err(wire::INVALID_REQUEST.into());
    }
    if crate::job_store::digest(raw) != *sha256 {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    Ok(())
}

/// params 与 ModelSummary 共用的 ModelKey 五字段提取；再经 ModelKey::validate 双重把关。
fn parse_model_key_fields(object: &Map<String, Value>) -> Result<ModelKey> {
    if !["turnId", "startRequestId", "planHash", "modelCallId", "inputHash"]
        .iter()
        .all(|name| object.contains_key(*name))
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    let key = ModelKey {
        turn_id: uuid_field(&object["turnId"])?,
        start_request_id: uuid_field(&object["startRequestId"])?,
        plan_hash: sha_field(&object["planHash"])?,
        model_call_id: uuid_field(&object["modelCallId"])?,
        input_hash: sha_field(&object["inputHash"])?,
    };
    key.validate()?;
    Ok(key)
}

fn parse_model_key(value: &Value) -> Result<ModelKey> {
    let object = value.as_object().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if object.len() != 5 {
        return Err(wire::INVALID_REQUEST.into());
    }
    parse_model_key_fields(object)
}

fn uuid_field(value: &Value) -> Result<String> {
    let text = value.as_str().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if !uuid_v4(text) {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(text.to_owned())
}

fn sha_field(value: &Value) -> Result<String> {
    let text = value.as_str().ok_or_else(|| wire::INVALID_REQUEST.to_owned())?;
    if !sha_text(text) {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(text.to_owned())
}

/// 合同 UuidV4：canonical 小写、版本 4、RFC4122 变体，与 job_store::uuid_text 同一判定。
fn uuid_v4(value: &str) -> bool {
    crate::job_store::uuid_text(value)
}

/// 合同 Sha256：前缀 sha256: 加 64 个小写十六进制字符。
fn sha_text(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER_REQUEST_ID: &str = "99999999-9999-4999-9999-999999999999";
    const EPOCH: &str = "22222222-2222-4222-9222-222222222222";
    const OTHER_EPOCH: &str = "33333333-3333-4333-a333-333333333333";
    const TURN: &str = "66666666-6666-4666-8666-666666666666";
    const START_REQUEST: &str = "77777777-7777-4777-8777-777777777777";
    const MODEL_CALL: &str = "55555555-5555-4555-8555-555555555555";
    const PLAN_HASH: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const INPUT_HASH: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn key() -> ModelKey {
        ModelKey {
            turn_id: TURN.into(),
            start_request_id: START_REQUEST.into(),
            plan_hash: PLAN_HASH.into(),
            model_call_id: MODEL_CALL.into(),
            input_hash: INPUT_HASH.into(),
        }
    }

    fn submit_request() -> Vec<u8> {
        submit_model_request(REQUEST_ID, EPOCH, &key()).unwrap()
    }

    fn request_value() -> Value {
        serde_json::from_slice(&submit_request()).unwrap()
    }

    fn summary_value(phase: &str, result_hash: Value) -> Value {
        json!({
            "turnId": TURN, "startRequestId": START_REQUEST, "planHash": PLAN_HASH,
            "modelCallId": MODEL_CALL, "inputHash": INPUT_HASH,
            "phase": phase, "resultHash": result_hash,
        })
    }

    fn submit_receipt(request_id: &str, epoch: &str, data: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "protocolVersion": PROTOCOL_VERSION, "requestId": request_id,
            "runEpoch": epoch, "method": METHOD_SUBMIT_MODEL, "ok": true, "data": data,
        }))
        .unwrap()
    }

    fn read_receipt(request_id: &str, epoch: &str, data: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "protocolVersion": PROTOCOL_VERSION, "requestId": request_id,
            "runEpoch": epoch, "method": METHOD_READ_MODEL, "ok": true, "data": data,
        }))
        .unwrap()
    }

    fn mutated(base: &Value, change: impl FnOnce(&mut Value)) -> Vec<u8> {
        let mut value = base.clone();
        change(&mut value);
        serde_json::to_vec(&value).unwrap()
    }

    #[test]
    fn request_encode_is_canonical_and_roundtrips() {
        let raw = submit_request();
        // canonical 编码按对象键 ASCII 升序：method 最先，同一请求字节逐次稳定。
        assert!(raw.starts_with(br#"{"method":"submitModel","params":"#));
        assert_eq!(raw, submit_request());
        let parsed = parse_request(&raw).unwrap();
        assert_eq!(
            parsed,
            BrokerRequest::Submit {
                request_id: REQUEST_ID.into(),
                run_epoch: EPOCH.into(),
                key: key(),
            }
        );
        // 两个入口（字节与 Value）解析结果一致；readModel 仅 method 不同。
        assert_eq!(parse_request_value(request_value()).unwrap(), parsed);
        let raw = read_model_request(REQUEST_ID, EPOCH, &key()).unwrap();
        assert_eq!(parse_request(&raw).unwrap().method(), METHOD_READ_MODEL);
        assert_eq!(raw, read_model_request(REQUEST_ID, EPOCH, &key()).unwrap());
    }

    #[test]
    fn builder_rejects_invalid_identity_inputs() {
        assert_eq!(
            submit_model_request("not-a-uuid", EPOCH, &key()).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(
            read_model_request(REQUEST_ID, "22222222-2222-4222-c222-222222222222", &key())
                .unwrap_err(),
            wire::INVALID_REQUEST
        );
        let mut bad = key();
        bad.model_call_id = "55555555-5555-1555-8555-555555555555".into();
        assert_eq!(
            submit_model_request(REQUEST_ID, EPOCH, &bad).unwrap_err(),
            wire::INVALID_REQUEST
        );
    }

    #[test]
    fn request_rejects_missing_and_unknown_fields() {
        let base = request_value();
        for name in ["protocolVersion", "requestId", "runEpoch", "method", "params"] {
            let raw = mutated(&base, |value| {
                value.as_object_mut().unwrap().remove(name);
            });
            assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        }
        for name in ["turnId", "startRequestId", "planHash", "modelCallId", "inputHash"] {
            let raw = mutated(&base, |value| {
                value["params"].as_object_mut().unwrap().remove(name);
            });
            assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        }
        let raw = mutated(&base, |value| {
            value
                .as_object_mut()
                .unwrap()
                .insert("extra".into(), Value::Null);
        });
        assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        let raw = mutated(&base, |value| {
            value["params"]
                .as_object_mut()
                .unwrap()
                .insert("grantHash".into(), Value::Null);
        });
        assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
    }

    #[test]
    fn request_rejects_wrong_constants_and_types() {
        let base = request_value();
        for method in ["startTurn", "readTurn", "submitmodel", ""] {
            let raw = mutated(&base, |value| {
                value["method"] = json!(method);
            });
            assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        }
        let raw = mutated(&base, |value| {
            value["protocolVersion"] = json!("gg-android-opencode-turn/2");
        });
        assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        let raw = mutated(&base, |value| {
            value["requestId"] = json!(1);
        });
        assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        let raw = mutated(&base, |value| {
            value["params"]["planHash"] = json!(42);
        });
        assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
    }

    #[test]
    fn request_rejects_illegal_uuid_and_hash() {
        let base = request_value();
        let bad_ids = [
            "11111111-1111-4111-c111-111111111111".to_owned(), // 变体位非法
            "11111111-1111-1111-8111-111111111111".to_owned(), // 版本位不是 4
            "ABCDEFAB-1234-4ABC-8ABC-ABCDEFABCDEF".to_owned(), // 非规范小写
        ];
        for bad in bad_ids {
            let raw = mutated(&base, |value| {
                value["requestId"] = json!(&bad);
            });
            assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
            let raw = mutated(&base, |value| {
                value["runEpoch"] = json!(&bad);
            });
            assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        }
        let bad_hashes = [
            format!("sha256:{}", "A".repeat(64)),
            format!("sha256:{}", "a".repeat(63)),
            format!("{}", "a".repeat(64)),
            "sha3:".to_owned() + &"a".repeat(64),
        ];
        for bad in bad_hashes {
            let raw = mutated(&base, |value| {
                value["params"]["planHash"] = json!(bad);
            });
            assert_eq!(parse_request(&raw).unwrap_err(), wire::INVALID_REQUEST);
        }
    }

    #[test]
    fn summary_binds_result_hash_to_succeeded_phase() {
        // succeeded 必须携带 resultHash；其余阶段必须为 null。
        for phase in ["queued", "in_flight", "failed", "cancelled", "needs_confirmation"] {
            let value = summary_value(phase, Value::Null);
            parse_model_summary(&value).unwrap();
            let value = summary_value(phase, json!(INPUT_HASH));
            assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
        }
        let value = summary_value("succeeded", json!(INPUT_HASH));
        let parsed = parse_model_summary(&value).unwrap();
        assert_eq!(parsed.phase, ModelPhase::Succeeded);
        assert_eq!(parsed.result_hash.as_deref(), Some(INPUT_HASH));
        assert_eq!(parsed.key, key());
        let value = summary_value("succeeded", Value::Null);
        assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
    }

    #[test]
    fn summary_rejects_shape_and_type_defects() {
        let mut value = summary_value("queued", Value::Null);
        let object = value.as_object_mut().unwrap();
        object.remove("phase");
        assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
        let mut value = summary_value("queued", Value::Null);
        value
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), Value::Null);
        assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
        let value = summary_value("running", Value::Null);
        assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
        let value = summary_value("queued", json!("sha256:short"));
        assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
        let mut value = summary_value("queued", json!(null));
        value["turnId"] = json!("ses_not_uuid");
        assert_eq!(parse_model_summary(&value).unwrap_err(), wire::INVALID_REQUEST);
    }

    #[test]
    fn page_supports_three_modes_with_bounds() {
        assert_eq!(parse_model_page(&json!({"mode":"none"})).unwrap(), ModelPage::None);
        assert_eq!(
            parse_model_page(&json!({"mode":"none","x":1})).unwrap_err(),
            wire::INVALID_REQUEST
        );
        let inline = |proposal: Value| json!({"mode":"inline","result":{"proposalJson":proposal}});
        assert_eq!(
            parse_model_page(&inline(json!("x"))).unwrap(),
            ModelPage::Inline {
                proposal_json: "x".into()
            }
        );
        // 上界 16384 个码点恰可通过；多字节 UTF-8（每码点 3 字节）同样按码点计数。
        assert!(parse_model_page(&inline(json!("x".repeat(16384)))).is_ok());
        assert!(parse_model_page(&inline(json!("生".repeat(16384)))).is_ok());
        assert_eq!(
            parse_model_page(&inline(json!("x".repeat(16385)))).unwrap_err(),
            wire::LIMIT
        );
        assert_eq!(parse_model_page(&inline(json!(""))).unwrap_err(), wire::INVALID_REQUEST);
        assert_eq!(
            parse_model_page(&inline(json!(1))).unwrap_err(),
            wire::INVALID_REQUEST
        );
        let extra = json!({"mode":"inline","result":{"proposalJson":"x","more":1}});
        assert_eq!(parse_model_page(&extra).unwrap_err(), wire::INVALID_REQUEST);
        let pipe = |bytes: Value, sha: Value| json!({"mode":"pipe","bytes":bytes,"sha256":sha});
        assert_eq!(
            parse_model_page(&pipe(json!(1), json!(INPUT_HASH))).unwrap(),
            ModelPage::Pipe {
                bytes: 1,
                sha256: INPUT_HASH.into()
            }
        );
        assert!(parse_model_page(&pipe(json!(262144), json!(INPUT_HASH))).is_ok());
        assert_eq!(parse_model_page(&pipe(json!(0), json!(INPUT_HASH))).unwrap_err(), wire::LIMIT);
        assert_eq!(
            parse_model_page(&pipe(json!(262145), json!(INPUT_HASH))).unwrap_err(),
            wire::LIMIT
        );
        assert_eq!(
            parse_model_page(&pipe(json!(1.5), json!(INPUT_HASH))).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(
            parse_model_page(&pipe(json!("2"), json!(INPUT_HASH))).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(
            parse_model_page(&pipe(json!(1), json!("sha256:zz"))).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(
            parse_model_page(&json!({"mode":"pipe","bytes":1})).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(
            parse_model_page(&json!({"mode":"inline"})).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(parse_model_page(&json!({"mode":"all"})).unwrap_err(), wire::INVALID_REQUEST);
        assert_eq!(parse_model_page(&json!(null)).unwrap_err(), wire::INVALID_REQUEST);
    }

    #[test]
    fn submit_receipt_echoes_request_identity() {
        let raw = submit_receipt(REQUEST_ID, EPOCH, summary_value("queued", Value::Null));
        let summary = check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap();
        assert_eq!(summary.phase, ModelPhase::Queued);
        assert_eq!(summary.result_hash, None);
        assert_eq!(summary.key, key());
        let raw = submit_receipt(OTHER_REQUEST_ID, EPOCH, summary_value("queued", Value::Null));
        assert_eq!(
            check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
        let raw = submit_receipt(REQUEST_ID, OTHER_EPOCH, summary_value("queued", Value::Null));
        assert_eq!(
            check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
            wire::STALE_EPOCH
        );
    }

    #[test]
    fn read_receipt_carries_model_and_page() {
        let data = json!({
            "model": summary_value("succeeded", json!(INPUT_HASH)),
            "page": {"mode":"inline","result":{"proposalJson":"{\"ok\":1}"}},
        });
        let raw = read_receipt(REQUEST_ID, EPOCH, data);
        let (summary, page) = check_read_receipt(&raw, REQUEST_ID, EPOCH).unwrap();
        assert_eq!(summary.phase, ModelPhase::Succeeded);
        assert_eq!(summary.result_hash.as_deref(), Some(INPUT_HASH));
        assert_eq!(
            page,
            ModelPage::Inline {
                proposal_json: "{\"ok\":1}".into()
            }
        );
    }

    #[test]
    fn receipt_rejects_envelope_defects() {
        let good = submit_receipt(REQUEST_ID, EPOCH, summary_value("queued", Value::Null));
        let base: Value = serde_json::from_slice(&good).unwrap();
        for name in ["protocolVersion", "requestId", "runEpoch", "method", "ok", "data"] {
            let raw = mutated(&base, |value| {
                value.as_object_mut().unwrap().remove(name);
            });
            assert_eq!(
                check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        let raw = mutated(&base, |value| {
            value["ok"] = json!(false);
        });
        assert_eq!(
            check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // submitModel 回执上出现 readModel 方法名属于身份缺陷。
        let raw = mutated(&base, |value| {
            value["method"] = json!(METHOD_READ_MODEL);
        });
        assert_eq!(
            check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // 非 UUID 的回显请求号先是形状缺陷（schema 要求 Uuid），按 INVALID 拒绝。
        let raw = mutated(&base, |value| {
            value["requestId"] = json!("garbage");
        });
        assert_eq!(
            check_submit_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // readModel 回执的 data 必须恰含 model 与 page。
        let only_model = json!({"model": summary_value("queued", Value::Null)});
        let raw = read_receipt(REQUEST_ID, EPOCH, only_model);
        assert_eq!(
            check_read_receipt(&raw, REQUEST_ID, EPOCH).unwrap_err(),
            wire::INVALID_REQUEST
        );
    }

    #[test]
    fn pipe_payload_matches_declared_digest() {
        let payload = b"proposal-bytes".to_vec();
        let page = ModelPage::Pipe {
            bytes: payload.len(),
            sha256: crate::job_store::digest(&payload),
        };
        verify_pipe_payload(&payload, &page).unwrap();
        assert_eq!(
            verify_pipe_payload(b"tampered-bytes", &page).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
        let short: &[u8] = &payload[..payload.len() - 1];
        assert_eq!(
            verify_pipe_payload(short, &page).unwrap_err(),
            wire::INVALID_REQUEST
        );
        assert_eq!(
            verify_pipe_payload(&payload, &ModelPage::None).unwrap_err(),
            wire::INVALID_REQUEST
        );
    }
}
