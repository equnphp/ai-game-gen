//! Android OpenCode 离线会话 Binder 首片报文的纯构建与校验（android-opencode-offline-session.1）。
//! 依据 Git 忽略的参考合同 editor-native/out/opencode-reference/（README.md、binder-wire.schema.json、
//! message-page.schema.json）实现；无 JNI、无网络、文件或进程副作用，只构建请求字节与核对回执字节。
//! 严格 JSON（≤32 KiB、UTF-8、重复键、深度、NUL、BOM、整数 token 拒绝）由 super::wire 承担，
//! 本模块补充协议字段闭合、UUID/nonce/摘要格式、作用域绑定、消息页关系与错误代号白名单。
//! 回执文本（消息、part、管道载荷）永远只是数据，不作为指令执行。
//! aidlSha256 按合同是"按 AIDL 声明顺序拼接两份原字节、中间插入单字节 0x00"的 sha256；
//! 冻结值由合同给定，测试用 include_bytes! 独立复算比对；安装行（opencode/installation.json）
//! 是宿主读取入口，经 parse_installation 严格解析与整体校验后交给 validate_installed_binding、
//! connectStore 与 attach。Android 包管理器仍需独立复核签名和实际安装，本模块只核对报文内容。

use super::{MAX_REPLY, OPENAPI_SHA256, VERSION, check_upstream_id, wire};
use jsonschema::{Retrieve, Uri, draft202012};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// 私有 Binder 协议名。
pub const PROTOCOL: &str = "gg-android-opencode-offline-session/1";
/// 冻结的 AIDL 组合摘要（拼接两份 AIDL 原字节、中间插入 0x00）。
pub const AIDL_SHA256: &str =
    "sha256:7cd706351f37f56ca8813e49a27c0cf028441ff1cdad9265e7723478a7e0afad";
/// 安装登记身份的 schema 标识。
const INSTALLED_BINDING_SCHEMA: &str = "gg-android-opencode-installed-binding/1";
/// 安装行（opencode/installation.json）的 schema 标识。
pub const SERVICE_INSTALL_SCHEMA: &str = "gg-android-opencode-service-install/1";
/// Schema 冻结的 serviceClass 常量。
pub const SERVICE_CLASS: &str = "com.aimeta.gamegen.opencode.OfflineSessionService";
/// 冻结的运行时文件名：宿主按该名称加载运行时组件。
pub const RUNTIME_FILENAME: &str = "libgg_opencode_bun.so";
/// 冻结的政策材料摘要（安装行 technical.policyHash）。
pub const POLICY_SHA256: &str =
    "sha256:df6bcbf72e501e0b4fea78ef8971134e4662b7deaa2350589624dc9713f40cf0";
/// 两种部署形态各自唯一允许的包名（Schema oneOf 绑定）。
const PREINSTALLED_PACKAGE: &str = "com.aimeta.gamegen";
const STANDALONE_OFFLINE_PACKAGE: &str = "com.aimeta.gamegen.opencode.offline";
/// 输入与内联回执统一字节上限。
pub const MAX_ENVELOPE: usize = 32 * 1024;
const MESSAGE_SCHEMA_BYTES: &[u8] = include_bytes!(
    "../../../native/contracts/opencode/android-opencode-offline-wire.1/message-page.schema.json"
);
const MESSAGE_SCHEMA_SHA256: &str =
    "57d22741309a753330798299344dc98d27942f05f6c68c39fa8538620d11883b";
static MESSAGE_SCHEMA: OnceLock<Result<jsonschema::Validator, String>> = OnceLock::new();

// 合同登记的十种私有错误码；本模块只返回这些代号，不反射任意文本。
pub const INVALID_REQUEST: &str = "OPENCODE_IPC_INVALID_REQUEST";
pub const IDENTITY_MISMATCH: &str = "OPENCODE_IPC_IDENTITY_MISMATCH";
pub const SCOPE_MISMATCH: &str = "OPENCODE_IPC_SCOPE_MISMATCH";
pub const STALE_EPOCH: &str = "OPENCODE_IPC_STALE_EPOCH";
pub const UNAVAILABLE: &str = "OPENCODE_IPC_UNAVAILABLE";
pub const BUSY: &str = "OPENCODE_IPC_BUSY";
pub const TIMEOUT: &str = "OPENCODE_IPC_TIMEOUT";
pub const NOT_FOUND: &str = "OPENCODE_IPC_NOT_FOUND";
pub const CONFLICT: &str = "OPENCODE_IPC_CONFLICT";
pub const LIMIT: &str = "OPENCODE_IPC_LIMIT";

/// 握手 expected/回显的运行时组件身份，恰含这五项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeBinding {
    pub component_id: String,
    pub generation: String,
    pub runtime_build: String,
    pub aidl_sha256: String,
    pub open_api_sha256: String,
}

/// 握手建立的连接作用域：主体、工程、存储槽。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandshakeScope {
    pub local_principal_id: String,
    pub project_id: String,
    pub service_store_id: String,
}

/// 安装登记身份（部署清单行）。握手不用它，供安装校验整体复核。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstalledBinding {
    pub schema: String,
    pub deployment: Deployment,
    pub package_name: String,
    pub service_class: String,
    pub signer_sha256: String,
    pub runtime_artifact_sha256: String,
    pub binding: RuntimeBinding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Deployment {
    Preinstalled,
    #[serde(rename = "standalone_offline")]
    StandaloneOffline,
}

/// 安装渠道强类型：安装行只接受 development/release 两个字面量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Development,
    Release,
}

/// 安装行的技术材料摘要。policyHash 为冻结值；closure/migrations 只要求合法 sha256 形状。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceMaterials {
    pub policy_hash: String,
    pub closure_hash: String,
    pub migrations_hash: String,
}

/// 安装行是宿主读取入口：宿主从已签 APK assets 读取 opencode/installation.json 后，
/// 经 parse_installation 校验再调用 validate_installed_binding、connectStore 与 attach。
/// Android 包管理器仍需独立复核签名和实际安装；本模块只核对报文内容本身。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceInstallation {
    pub format: String,
    pub channel: Channel,
    pub runtime_filename: String,
    pub installed: InstalledBinding,
    pub technical: ServiceMaterials,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandshakeRequest {
    protocol: String,
    request_id: String,
    nonce: String,
    local_principal_id: String,
    project_id: String,
    service_store_id: String,
    expected: RuntimeBinding,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HealthRequest {
    protocol: String,
    request_id: String,
    run_epoch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateSessionRequest {
    protocol: String,
    request_id: String,
    run_epoch: String,
    local_session_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadSessionRequest {
    protocol: String,
    request_id: String,
    run_epoch: String,
    local_session_id: String,
    upstream_session_id: String,
    // 先容纳 0..=256 的越界值，才能返回合同规定的 LIMIT 而非类型错误。
    limit: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetCreateStatusRequest {
    protocol: String,
    request_id: String,
    run_epoch: String,
    local_session_id: String,
    target_request_id: String,
}

/// 严格解析后的请求：保留请求号、非握手 epoch 与方法载荷。
#[derive(Debug, Clone, PartialEq)]
pub enum BoundRequest {
    Handshake {
        request_id: String,
        scope: HandshakeScope,
        nonce: String,
        expected: RuntimeBinding,
    },
    Health {
        request_id: String,
        epoch: String,
    },
    CreateSession {
        request_id: String,
        epoch: String,
        local_session_id: String,
    },
    ReadSession {
        request_id: String,
        epoch: String,
        local_session_id: String,
        upstream_session_id: String,
        limit: u16,
    },
    GetCreateStatus {
        request_id: String,
        epoch: String,
        local_session_id: String,
        target_request_id: String,
    },
}

impl BoundRequest {
    fn request_id(&self) -> &str {
        match self {
            Self::Handshake { request_id, .. }
            | Self::Health { request_id, .. }
            | Self::CreateSession { request_id, .. }
            | Self::ReadSession { request_id, .. }
            | Self::GetCreateStatus { request_id, .. } => request_id.as_str(),
        }
    }

    // 握手请求没有 epoch；错误回执在此阶段必须为 null。
    fn epoch(&self) -> Option<&str> {
        match self {
            Self::Handshake { .. } => None,
            Self::Health { epoch, .. }
            | Self::CreateSession { epoch, .. }
            | Self::ReadSession { epoch, .. }
            | Self::GetCreateStatus { epoch, .. } => Some(epoch.as_str()),
        }
    }
}

/// 握手回执核验结果：本次连接的运行 epoch，同一连接的后续请求必须回带。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedEpoch {
    pub run_epoch: String,
}

/// 合同错误代号的白名单表示，杜绝反射任意文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    InvalidRequest,
    IdentityMismatch,
    ScopeMismatch,
    StaleEpoch,
    Unavailable,
    Busy,
    Timeout,
    NotFound,
    Conflict,
    Limit,
}

impl IpcError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidRequest => INVALID_REQUEST,
            Self::IdentityMismatch => IDENTITY_MISMATCH,
            Self::ScopeMismatch => SCOPE_MISMATCH,
            Self::StaleEpoch => STALE_EPOCH,
            Self::Unavailable => UNAVAILABLE,
            Self::Busy => BUSY,
            Self::Timeout => TIMEOUT,
            Self::NotFound => NOT_FOUND,
            Self::Conflict => CONFLICT,
            Self::Limit => LIMIT,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            INVALID_REQUEST => Self::InvalidRequest,
            IDENTITY_MISMATCH => Self::IdentityMismatch,
            SCOPE_MISMATCH => Self::ScopeMismatch,
            STALE_EPOCH => Self::StaleEpoch,
            UNAVAILABLE => Self::Unavailable,
            BUSY => Self::Busy,
            TIMEOUT => Self::Timeout,
            NOT_FOUND => Self::NotFound,
            CONFLICT => Self::Conflict,
            LIMIT => Self::Limit,
            _ => return None,
        })
    }
}

/// 消息页。pipe 只返回字节数与摘要形状，由调用方读取管道后核对载荷、摘要与 EOF。
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    Inline { messages: Vec<Value> },
    Pipe { sha256: String, bytes: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CreateStatusOutcome {
    Known { upstream_session_id: String },
    NeedsConfirmation,
}

/// 与当前请求对应的回执结果。错误回执只带白名单代号。
#[derive(Debug, Clone, PartialEq)]
pub enum ReplyOutcome {
    Health,
    Created {
        upstream_session_id: String,
    },
    Read {
        upstream_session_id: String,
        page: ReadOutcome,
    },
    CreateStatus(CreateStatusOutcome),
    Error {
        code: IpcError,
    },
}

/// 构建握手请求。expected 逐项锁定 AIDL 与 OpenAPI 冻结摘要。
pub fn handshake_request(
    request_id: &str,
    scope: &HandshakeScope,
    nonce: &str,
    expected: &RuntimeBinding,
) -> Result<Vec<u8>, String> {
    validate_runtime_binding(expected)?;
    validate_scope(scope)?;
    if !uuid_v4(request_id) || !hex64(nonce) {
        return Err(INVALID_REQUEST.into());
    }
    encode_request(&HandshakeRequest {
        protocol: PROTOCOL.to_owned(),
        request_id: request_id.to_owned(),
        nonce: nonce.to_owned(),
        local_principal_id: scope.local_principal_id.clone(),
        project_id: scope.project_id.clone(),
        service_store_id: scope.service_store_id.clone(),
        expected: expected.clone(),
    })
}

pub fn health_request(request_id: &str, epoch: &str) -> Result<Vec<u8>, String> {
    if !uuid_v4(request_id) || !uuid_v4(epoch) {
        return Err(INVALID_REQUEST.into());
    }
    encode_request(&HealthRequest {
        protocol: PROTOCOL.to_owned(),
        request_id: request_id.to_owned(),
        run_epoch: epoch.to_owned(),
    })
}

pub fn create_session_request(
    request_id: &str,
    epoch: &str,
    local_session_id: &str,
) -> Result<Vec<u8>, String> {
    if !uuid_v4(request_id) || !uuid_v4(epoch) || !uuid_v4(local_session_id) {
        return Err(INVALID_REQUEST.into());
    }
    encode_request(&CreateSessionRequest {
        protocol: PROTOCOL.to_owned(),
        request_id: request_id.to_owned(),
        run_epoch: epoch.to_owned(),
        local_session_id: local_session_id.to_owned(),
    })
}

/// 固定回读一页。limit 1..=256，交互默认值 100 由宿主填入。
pub fn read_session_request(
    request_id: &str,
    epoch: &str,
    local_session_id: &str,
    upstream_session_id: &str,
    limit: u16,
) -> Result<Vec<u8>, String> {
    if !uuid_v4(request_id) || !uuid_v4(epoch) || !uuid_v4(local_session_id)
        || check_upstream_id(upstream_session_id, "ses").is_err()
    {
        return Err(INVALID_REQUEST.into());
    }
    if !(1..=256).contains(&limit) {
        return Err(LIMIT.into());
    }
    encode_request(&ReadSessionRequest {
        protocol: PROTOCOL.to_owned(),
        request_id: request_id.to_owned(),
        run_epoch: epoch.to_owned(),
        local_session_id: local_session_id.to_owned(),
        upstream_session_id: upstream_session_id.to_owned(),
        limit: u32::from(limit),
    })
}

pub fn get_create_status_request(
    request_id: &str,
    epoch: &str,
    local_session_id: &str,
    target_request_id: &str,
) -> Result<Vec<u8>, String> {
    if !uuid_v4(request_id)
        || !uuid_v4(epoch)
        || !uuid_v4(local_session_id)
        || !uuid_v4(target_request_id)
    {
        return Err(INVALID_REQUEST.into());
    }
    encode_request(&GetCreateStatusRequest {
        protocol: PROTOCOL.to_owned(),
        request_id: request_id.to_owned(),
        run_epoch: epoch.to_owned(),
        local_session_id: local_session_id.to_owned(),
        target_request_id: target_request_id.to_owned(),
    })
}

/// 严格解析请求包络为有界请求。方法由 schema 的区分字段决定，形状仍逐类型闭合校验。
pub fn read_request(envelope: &[u8]) -> Result<BoundRequest, String> {
    let value = parse_wire(envelope)?;
    let object = value
        .as_object()
        .ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if object.get("protocol").and_then(Value::as_str) != Some(PROTOCOL) {
        return Err(INVALID_REQUEST.into());
    }
    let request_id = object
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if !uuid_v4(request_id) {
        return Err(INVALID_REQUEST.into());
    }
    if object.contains_key("nonce") {
        let request: HandshakeRequest =
            serde_json::from_value(value).map_err(|_| INVALID_REQUEST.to_owned())?;
        if !uuid_v4(&request.request_id)
            || !uuid_v4(&request.local_principal_id)
            || !uuid_v4(&request.project_id)
            || !uuid_v4(&request.service_store_id)
            || !hex64(&request.nonce)
        {
            return Err(INVALID_REQUEST.into());
        }
        validate_runtime_binding(&request.expected)?;
        Ok(BoundRequest::Handshake {
            request_id: request.request_id,
            scope: HandshakeScope {
                local_principal_id: request.local_principal_id,
                project_id: request.project_id,
                service_store_id: request.service_store_id,
            },
            nonce: request.nonce,
            expected: request.expected,
        })
    } else if object.contains_key("targetRequestId") {
        let request: GetCreateStatusRequest =
            serde_json::from_value(value).map_err(|_| INVALID_REQUEST.to_owned())?;
        if !uuid_v4(&request.request_id)
            || !uuid_v4(&request.run_epoch)
            || !uuid_v4(&request.local_session_id)
            || !uuid_v4(&request.target_request_id)
        {
            return Err(INVALID_REQUEST.into());
        }
        Ok(BoundRequest::GetCreateStatus {
            request_id: request.request_id,
            epoch: request.run_epoch,
            local_session_id: request.local_session_id,
            target_request_id: request.target_request_id,
        })
    } else if object.contains_key("limit") {
        let request: ReadSessionRequest =
            serde_json::from_value(value).map_err(|_| INVALID_REQUEST.to_owned())?;
        if !uuid_v4(&request.request_id)
            || !uuid_v4(&request.run_epoch)
            || !uuid_v4(&request.local_session_id)
        {
            return Err(INVALID_REQUEST.into());
        }
        if !(1..=256).contains(&request.limit) {
            return Err(LIMIT.into());
        }
        Ok(BoundRequest::ReadSession {
            request_id: request.request_id,
            epoch: request.run_epoch,
            local_session_id: request.local_session_id,
            upstream_session_id: request.upstream_session_id,
            limit: request.limit as u16,
        })
    } else if object.contains_key("localSessionId") {
        let request: CreateSessionRequest =
            serde_json::from_value(value).map_err(|_| INVALID_REQUEST.to_owned())?;
        if !uuid_v4(&request.request_id)
            || !uuid_v4(&request.run_epoch)
            || !uuid_v4(&request.local_session_id)
        {
            return Err(INVALID_REQUEST.into());
        }
        Ok(BoundRequest::CreateSession {
            request_id: request.request_id,
            epoch: request.run_epoch,
            local_session_id: request.local_session_id,
        })
    } else {
        let request: HealthRequest =
            serde_json::from_value(value).map_err(|_| INVALID_REQUEST.to_owned())?;
        if !uuid_v4(&request.request_id) || !uuid_v4(&request.run_epoch) {
            return Err(INVALID_REQUEST.into());
        }
        Ok(BoundRequest::Health {
            request_id: request.request_id,
            epoch: request.run_epoch,
        })
    }
}

/// 核对握手回执：请求号、nonce 应答与 expected 逐项相等后给出本次连接的 epoch。
pub fn check_handshake_reply(
    raw: &[u8],
    request_id: &str,
    expected: &RuntimeBinding,
    nonce: &str,
) -> Result<VerifiedEpoch, String> {
    validate_runtime_binding(expected)?;
    if !uuid_v4(request_id) || !hex64(nonce) {
        return Err(INVALID_REQUEST.into());
    }
    match parse_frame(raw)? {
        Frame::Error {
            request_id: echoed,
            run_epoch,
            code,
        } => {
            if echoed.as_deref().is_some_and(|value| value != request_id) {
                return Err(IDENTITY_MISMATCH.into());
            }
            // 握手未建立身份，错误回执 epoch 必须为 null。
            if run_epoch.is_some() {
                return Err(STALE_EPOCH.into());
            }
            Err(code.code().to_owned())
        }
        Frame::Success {
            request_id: echoed,
            run_epoch,
            data,
        } => {
            if echoed != request_id {
                return Err(IDENTITY_MISMATCH.into());
            }
            let object = data.as_object().ok_or_else(|| INVALID_REQUEST.to_owned())?;
            if object.len() != 2 || !object.contains_key("nonce") || !object.contains_key("binding")
            {
                return Err(INVALID_REQUEST.into());
            }
            let binding: RuntimeBinding = serde_json::from_value(
                object
                    .get("binding")
                    .cloned()
                    .ok_or_else(|| INVALID_REQUEST.to_owned())?,
            )
            .map_err(|_| INVALID_REQUEST.to_owned())?;
            if binding != *expected {
                return Err(IDENTITY_MISMATCH.into());
            }
            let echoed_nonce = object
                .get("nonce")
                .and_then(Value::as_str)
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            if !hex64(echoed_nonce) {
                return Err(INVALID_REQUEST.into());
            }
            if echoed_nonce != nonce {
                return Err(IDENTITY_MISMATCH.into());
            }
            Ok(VerifiedEpoch { run_epoch })
        }
    }
}

/// 核对回执与当前请求的绑定：请求号、epoch、作用域回显逐项对账。
/// 覆盖 health/createSession/readSession/getCreateStatus 的成功回执与全部错误回执。
pub fn check_reply(raw: &[u8], request: &BoundRequest) -> Result<ReplyOutcome, String> {
    match parse_frame(raw)? {
        Frame::Error {
            request_id,
            run_epoch,
            code,
        } => {
            if request_id
                .as_deref()
                .is_some_and(|value| value != request.request_id())
            {
                return Err(IDENTITY_MISMATCH.into());
            }
            match request.epoch() {
                None => {
                    if run_epoch.is_some() {
                        return Err(STALE_EPOCH.into());
                    }
                }
                Some(epoch) => {
                    if run_epoch.as_deref().is_some_and(|value| value != epoch) {
                        return Err(STALE_EPOCH.into());
                    }
                }
            }
            Ok(ReplyOutcome::Error { code })
        }
        Frame::Success {
            request_id,
            run_epoch,
            data,
        } => {
            if request_id != request.request_id() {
                return Err(IDENTITY_MISMATCH.into());
            }
            match request {
                BoundRequest::Handshake { .. } => Err(INVALID_REQUEST.into()),
                BoundRequest::Health { epoch, .. } => {
                    if run_epoch != epoch.as_str() {
                        return Err(STALE_EPOCH.into());
                    }
                    check_health_data(&data)?;
                    Ok(ReplyOutcome::Health)
                }
                BoundRequest::CreateSession {
                    epoch,
                    local_session_id,
                    ..
                } => {
                    if run_epoch != epoch.as_str() {
                        return Err(STALE_EPOCH.into());
                    }
                    let upstream_session_id = check_session_data(&data, local_session_id, 2)?;
                    Ok(ReplyOutcome::Created {
                        upstream_session_id,
                    })
                }
                BoundRequest::ReadSession {
                    epoch,
                    local_session_id,
                    limit,
                    ..
                } => {
                    if run_epoch != epoch.as_str() {
                        return Err(STALE_EPOCH.into());
                    }
                    let upstream_session_id = check_session_data(&data, local_session_id, 3)?;
                    let page = check_page(
                        data.get("page").ok_or_else(|| INVALID_REQUEST.to_owned())?,
                        *limit,
                        &upstream_session_id,
                    )?;
                    Ok(ReplyOutcome::Read {
                        upstream_session_id,
                        page,
                    })
                }
                BoundRequest::GetCreateStatus {
                    epoch,
                    local_session_id,
                    ..
                } => {
                    if run_epoch != epoch.as_str() {
                        return Err(STALE_EPOCH.into());
                    }
                    let state = check_status_data(&data, local_session_id)?;
                    Ok(ReplyOutcome::CreateStatus(state))
                }
            }
        }
    }
}

/// 安装登记身份整体复核：schema、部署形态、包名、Service 类、签名与产物摘要、运行时绑定。
pub fn validate_installed_binding(binding: &InstalledBinding) -> Result<(), String> {
    if binding.schema != INSTALLED_BINDING_SCHEMA {
        return Err(IDENTITY_MISMATCH.into());
    }
    if !java_name(&binding.package_name, false) || !java_name(&binding.service_class, true) {
        return Err(INVALID_REQUEST.into());
    }
    if !sha_text(&binding.signer_sha256) || !sha_text(&binding.runtime_artifact_sha256) {
        return Err(INVALID_REQUEST.into());
    }
    validate_runtime_binding(&binding.binding)
}

/// 部署形态与包名一一绑定，错配即安装身份不符。
fn deployment_package_name(deployment: Deployment) -> &'static str {
    match deployment {
        Deployment::Preinstalled => PREINSTALLED_PACKAGE,
        Deployment::StandaloneOffline => STANDALONE_OFFLINE_PACKAGE,
    }
}

/// 安装行整体校验：format/runtimeFilename/policyHash 冻结值、closure/migrations 摘要形状，
/// 以及 Schema 的 serviceClass 常量与 deployment/packageName 两种绑定。
/// 这两类约束只在安装行路径补齐：validate_installed_binding 同时服务于既有 journal、
/// image-store 身份链路，其行为保持原样，此处只加约束、不放宽任何既有检查。
fn validate_service_installation(installation: &ServiceInstallation) -> Result<(), String> {
    if installation.format != SERVICE_INSTALL_SCHEMA
        || installation.runtime_filename != RUNTIME_FILENAME
    {
        return Err(IDENTITY_MISMATCH.into());
    }
    if installation.technical.policy_hash != POLICY_SHA256 {
        return Err(IDENTITY_MISMATCH.into());
    }
    if !sha_text(&installation.technical.closure_hash)
        || !sha_text(&installation.technical.migrations_hash)
    {
        return Err(INVALID_REQUEST.into());
    }
    if installation.installed.service_class != SERVICE_CLASS {
        return Err(IDENTITY_MISMATCH.into());
    }
    if installation.installed.package_name
        != deployment_package_name(installation.installed.deployment)
    {
        return Err(IDENTITY_MISMATCH.into());
    }
    validate_installed_binding(&installation.installed)
}

/// 解析宿主从已签 APK assets 读取的安装行（opencode/installation.json）。
/// 字节上限沿用 MAX_ENVELOPE；UTF-8、NUL、BOM、重复键与深度等 JSON 边界由
/// parse_wire 统一拒绝；额外/缺失/错型字段由 deny_unknown_fields 与强类型反序列化承担。
pub fn parse_installation(raw: &[u8]) -> Result<ServiceInstallation, String> {
    let value = parse_wire(raw)?;
    let installation: ServiceInstallation =
        serde_json::from_value(value).map_err(|_| INVALID_REQUEST.to_owned())?;
    validate_service_installation(&installation)?;
    Ok(installation)
}

fn validate_runtime_binding(binding: &RuntimeBinding) -> Result<(), String> {
    if !host_text(&binding.component_id, 64)
        || !host_text(&binding.generation, 64)
        || !build_text(&binding.runtime_build)
    {
        return Err(INVALID_REQUEST.into());
    }
    if !sha_text(&binding.aidl_sha256) || !sha_text(&binding.open_api_sha256) {
        return Err(INVALID_REQUEST.into());
    }
    // 两个摘要均为身份层冻结值：格式错误按报文缺陷，取值不符按安装身份不符。
    if binding.aidl_sha256 != AIDL_SHA256 {
        return Err(IDENTITY_MISMATCH.into());
    }
    if binding.open_api_sha256 != OPENAPI_SHA256 {
        return Err(IDENTITY_MISMATCH.into());
    }
    Ok(())
}

pub(super) struct DenyRetriever;
impl Retrieve for DenyRetriever {
    fn retrieve(
        &self,
        _uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        // 冻结 Schema 的 $ref 全在自身；任何外部检索请求都不放行。
        Err("external schema retrieval disabled".into())
    }
}

fn message_validator() -> Result<&'static jsonschema::Validator, String> {
    let result = MESSAGE_SCHEMA.get_or_init(|| {
        if MESSAGE_SCHEMA_BYTES.len() != 35_509
            || format!("{:x}", Sha256::digest(MESSAGE_SCHEMA_BYTES)) != MESSAGE_SCHEMA_SHA256
        {
            return Err(UNAVAILABLE.to_owned());
        }
        let schema: Value =
            serde_json::from_slice(MESSAGE_SCHEMA_BYTES).map_err(|_| UNAVAILABLE.to_owned())?;
        draft202012::options()
            .with_retriever(DenyRetriever)
            .build(&schema)
            .map_err(|_| UNAVAILABLE.to_owned())
    });
    result.as_ref().map_err(|code| code.clone())
}

/// 内联和管道消息页共用的完整 Draft 2020-12 结构校验。
fn validate_message_schema(messages: &Value) -> Result<(), String> {
    message_validator()?
        .is_valid(messages)
        .then_some(())
        .ok_or_else(|| INVALID_REQUEST.to_owned())
}

/// 管道原字节先核长度与摘要，再执行与内联完全相同的 Schema、归属和 limit 校验。
pub fn validate_pipe_messages(
    raw: &[u8],
    expected_bytes: usize,
    expected_sha256: &str,
    limit: u16,
    upstream_session_id: &str,
) -> Result<Vec<Value>, String> {
    if raw.len() != expected_bytes || raw.len() > MAX_REPLY {
        return Err(LIMIT.into());
    }
    if format!("sha256:{:x}", Sha256::digest(raw)) != expected_sha256 {
        return Err(INVALID_REQUEST.into());
    }
    let value = wire::parse(raw, MAX_REPLY).map_err(|_| INVALID_REQUEST.to_owned())?;
    validate_message_schema(&value)?;
    let messages = value.as_array().ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if messages.len() > usize::from(limit) {
        return Err(LIMIT.into());
    }
    check_messages(messages, limit, upstream_session_id)?;
    Ok(messages.clone())
}

fn validate_scope(scope: &HandshakeScope) -> Result<(), String> {
    if !uuid_v4(&scope.local_principal_id)
        || !uuid_v4(&scope.project_id)
        || !uuid_v4(&scope.service_store_id)
    {
        return Err(INVALID_REQUEST.into());
    }
    Ok(())
}

fn encode_request<T: Serialize>(request: &T) -> Result<Vec<u8>, String> {
    let raw = serde_json::to_vec(request).map_err(|_| INVALID_REQUEST.to_owned())?;
    if raw.len() > MAX_ENVELOPE {
        return Err(LIMIT.into());
    }
    Ok(raw)
}

/// 回执统一帧：{protocol,requestId,runEpoch,ok,data|error}，闭合且 data/error 二选一。
enum Frame {
    Success {
        request_id: String,
        run_epoch: String,
        data: Value,
    },
    Error {
        request_id: Option<String>,
        run_epoch: Option<String>,
        code: IpcError,
    },
}

fn parse_frame(raw: &[u8]) -> Result<Frame, String> {
    let value = parse_wire(raw)?;
    let object = value
        .as_object()
        .ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if object.len() != 5
        || !["protocol", "requestId", "runEpoch", "ok"]
            .iter()
            .all(|key| object.contains_key(*key))
        || object.contains_key("data") == object.contains_key("error")
    {
        return Err(INVALID_REQUEST.into());
    }
    if object["protocol"].as_str() != Some(PROTOCOL) {
        return Err(INVALID_REQUEST.into());
    }
    let Some(ok) = object["ok"].as_bool() else {
        return Err(INVALID_REQUEST.into());
    };
    if ok {
        let request_id = uuid_field(&object["requestId"])?;
        let run_epoch = uuid_field(&object["runEpoch"])?;
        let data = object
            .get("data")
            .cloned()
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        Ok(Frame::Success {
            request_id,
            run_epoch,
            data,
        })
    } else {
        let request_id = optional_uuid(&object["requestId"])?;
        let run_epoch = optional_uuid(&object["runEpoch"])?;
        // schema if/then：无法解析请求号时 epoch 必须同为 null。
        if request_id.is_none() && run_epoch.is_some() {
            return Err(INVALID_REQUEST.into());
        }
        let error = object
            .get("error")
            .and_then(Value::as_object)
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        if error.len() != 1 {
            return Err(INVALID_REQUEST.into());
        }
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .and_then(IpcError::parse)
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        Ok(Frame::Error {
            request_id,
            run_epoch,
            code,
        })
    }
}

fn uuid_field(value: &Value) -> Result<String, String> {
    let id = value.as_str().ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if !uuid_v4(id) {
        return Err(INVALID_REQUEST.into());
    }
    Ok(id.to_owned())
}

fn optional_uuid(value: &Value) -> Result<Option<String>, String> {
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(uuid_field(value)?))
}

fn check_health_data(data: &Value) -> Result<(), String> {
    let object = data.as_object().ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if object.len() != 2
        || object.get("healthy").and_then(Value::as_bool) != Some(true)
        || object.get("version").and_then(Value::as_str) != Some(VERSION)
    {
        return Err(INVALID_REQUEST.into());
    }
    Ok(())
}

fn check_session_data(
    data: &Value,
    local_session_id: &str,
    expected_len: usize,
) -> Result<String, String> {
    let object = data.as_object().ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if object.len() != expected_len
        || !object.contains_key("localSessionId")
        || !object.contains_key("upstreamSessionId")
    {
        return Err(INVALID_REQUEST.into());
    }
    let echoed = object
        .get("localSessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| INVALID_REQUEST.to_owned())?;
    if !uuid_v4(echoed) {
        return Err(INVALID_REQUEST.into());
    }
    if echoed != local_session_id {
        return Err(SCOPE_MISMATCH.into());
    }
    let upstream = object
        .get("upstreamSessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| INVALID_REQUEST.to_owned())?;
    check_upstream_id(upstream, "ses").map_err(|_| INVALID_REQUEST.to_owned())?;
    Ok(upstream.to_owned())
}

fn check_status_data(data: &Value, local_session_id: &str) -> Result<CreateStatusOutcome, String> {
    let object = data.as_object().ok_or_else(|| INVALID_REQUEST.to_owned())?;
    match object.get("state").and_then(Value::as_str) {
        Some("known") => {
            let upstream_session_id = check_session_data(data, local_session_id, 3)?;
            Ok(CreateStatusOutcome::Known {
                upstream_session_id,
            })
        }
        Some("needs_confirmation") => {
            if object.len() != 2 {
                return Err(INVALID_REQUEST.into());
            }
            let echoed = object
                .get("localSessionId")
                .and_then(Value::as_str)
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            if !uuid_v4(echoed) {
                return Err(INVALID_REQUEST.into());
            }
            if echoed != local_session_id {
                return Err(SCOPE_MISMATCH.into());
            }
            Ok(CreateStatusOutcome::NeedsConfirmation)
        }
        _ => Err(INVALID_REQUEST.into()),
    }
}

fn check_page(page: &Value, limit: u16, upstream: &str) -> Result<ReadOutcome, String> {
    let object = page.as_object().ok_or_else(|| INVALID_REQUEST.to_owned())?;
    match object.get("mode").and_then(Value::as_str) {
        Some("inline") => {
            if object.len() != 2 {
                return Err(INVALID_REQUEST.into());
            }
            let messages_value = object
                .get("messages")
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            validate_message_schema(messages_value)?;
            let messages = messages_value
                .as_array()
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            check_messages(messages, limit, upstream)?;
            Ok(ReadOutcome::Inline {
                messages: messages.clone(),
            })
        }
        Some("pipe") => {
            if object.len() != 3 {
                return Err(INVALID_REQUEST.into());
            }
            let bytes = serde_json::from_value::<u64>(
                object
                    .get("bytes")
                    .cloned()
                    .ok_or_else(|| INVALID_REQUEST.to_owned())?,
            )
            .map_err(|_| INVALID_REQUEST.to_owned())?;
            if bytes == 0 || bytes > MAX_REPLY as u64 {
                return Err(LIMIT.into());
            }
            let sha256 = object
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            if !sha_text(sha256) {
                return Err(INVALID_REQUEST.into());
            }
            Ok(ReadOutcome::Pipe {
                sha256: sha256.to_owned(),
                bytes: bytes as usize,
            })
        }
        _ => Err(INVALID_REQUEST.into()),
    }
}

/// 消息页关系核对：info/part 的会话与消息指向同页一致，消息与 part ID 全页去重，页长不超请求 limit。
fn check_messages(messages: &[Value], limit: u16, upstream: &str) -> Result<(), String> {
    if messages.len() > usize::from(limit) {
        return Err(LIMIT.into());
    }
    let mut seen_messages = BTreeSet::new();
    let mut seen_parts = BTreeSet::new();
    for message in messages {
        let object = message
            .as_object()
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        if object.len() != 2 || !object.contains_key("info") || !object.contains_key("parts") {
            return Err(INVALID_REQUEST.into());
        }
        let info = object
            .get("info")
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        let parts = object
            .get("parts")
            .and_then(Value::as_array)
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        let id = info
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        check_upstream_id(id, "msg").map_err(|_| INVALID_REQUEST.to_owned())?;
        let session = info
            .get("sessionID")
            .and_then(Value::as_str)
            .ok_or_else(|| INVALID_REQUEST.to_owned())?;
        check_upstream_id(session, "ses").map_err(|_| INVALID_REQUEST.to_owned())?;
        if session != upstream {
            return Err(SCOPE_MISMATCH.into());
        }
        if !seen_messages.insert(id.to_owned()) {
            return Err(SCOPE_MISMATCH.into());
        }
        for part in parts {
            let part = part.as_object().ok_or_else(|| INVALID_REQUEST.to_owned())?;
            let part_id = part
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            check_upstream_id(part_id, "prt").map_err(|_| INVALID_REQUEST.to_owned())?;
            let part_session = part
                .get("sessionID")
                .and_then(Value::as_str)
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            check_upstream_id(part_session, "ses").map_err(|_| INVALID_REQUEST.to_owned())?;
            let part_message = part
                .get("messageID")
                .and_then(Value::as_str)
                .ok_or_else(|| INVALID_REQUEST.to_owned())?;
            check_upstream_id(part_message, "msg").map_err(|_| INVALID_REQUEST.to_owned())?;
            if part_session != upstream || part_message != id {
                return Err(SCOPE_MISMATCH.into());
            }
            if !seen_parts.insert(part_id.to_owned()) {
                return Err(SCOPE_MISMATCH.into());
            }
        }
    }
    Ok(())
}

fn parse_wire(raw: &[u8]) -> Result<Value, String> {
    if raw.len() > MAX_ENVELOPE {
        return Err(LIMIT.into());
    }
    wire::parse(raw, MAX_ENVELOPE).map_err(|_| INVALID_REQUEST.to_owned())
}

/// 合同 UuidV4：小写规范形、版本 4、变体位 [89ab]；wire::uuid 不校验变体，这里补齐。
fn uuid_v4(value: &str) -> bool {
    wire::uuid(value)
        && value
            .as_bytes()
            .get(19)
            .is_some_and(|byte| matches!(byte, b'8' | b'9' | b'a' | b'b'))
}

/// nonce：32 字节编码成 64 个小写十六进制字符。
fn hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha_text(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// componentId/generation：^[a-z0-9][a-z0-9._-]*$，1..=maximum。
fn host_text(value: &str, maximum: usize) -> bool {
    let mut bytes = value.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit() => {}
        _ => return false,
    }
    value.len() <= maximum
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
}

/// runtimeBuild：^[A-Za-z0-9][A-Za-z0-9._-]*$，1..=128。
fn build_text(value: &str) -> bool {
    let mut bytes = value.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    value.len() <= 128
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Java 包名/类名段。首段不允许 $；serviceClass 的后续段允许 $。
fn java_segment(value: &str, dollar: bool) -> bool {
    let mut bytes = value.bytes();
    match bytes.next() {
        Some(first)
            if first.is_ascii_alphabetic() || first == b'_' || (dollar && first == b'$') => {}
        _ => return false,
    }
    bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || (dollar && byte == b'$'))
}

fn java_name(value: &str, dollar: bool) -> bool {
    if value.is_empty() || value.len() > 255 {
        return false;
    }
    let mut segments = value.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    if !java_segment(first, false) {
        return false;
    }
    let mut count = 1;
    for segment in segments {
        if !java_segment(segment, dollar) {
            return false;
        }
        count += 1;
    }
    count >= 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REQUEST_ID: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER_REQUEST_ID: &str = "99999999-9999-4999-9999-999999999999";
    const EPOCH: &str = "22222222-2222-4222-9222-222222222222";
    const OTHER_EPOCH: &str = "33333333-3333-4333-a333-333333333333";
    const PRINCIPAL: &str = "44444444-4444-4444-8444-444444444444";
    const PROJECT: &str = "55555555-5555-4555-8555-555555555555";
    const STORE: &str = "66666666-6666-4666-8666-666666666666";
    const LOCAL_SESSION: &str = "77777777-7777-4777-8777-777777777777";
    const TARGET_REQUEST_ID: &str = "88888888-8888-4888-8888-888888888888";
    const UPSTREAM: &str = "ses_unit1";
    const DIGEST: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn nonce() -> String {
        "ab".repeat(32)
    }

    fn binding() -> RuntimeBinding {
        RuntimeBinding {
            component_id: "opencode-offline.1".into(),
            generation: "generation-1".into(),
            runtime_build: "build-1".into(),
            aidl_sha256: AIDL_SHA256.into(),
            open_api_sha256: OPENAPI_SHA256.into(),
        }
    }

    fn scope() -> HandshakeScope {
        HandshakeScope {
            local_principal_id: PRINCIPAL.into(),
            project_id: PROJECT.into(),
            service_store_id: STORE.into(),
        }
    }

    fn handshake_bound() -> BoundRequest {
        BoundRequest::Handshake {
            request_id: REQUEST_ID.into(),
            scope: scope(),
            nonce: nonce(),
            expected: binding(),
        }
    }

    fn health_bound() -> BoundRequest {
        BoundRequest::Health {
            request_id: REQUEST_ID.into(),
            epoch: EPOCH.into(),
        }
    }

    fn create_bound() -> BoundRequest {
        BoundRequest::CreateSession {
            request_id: REQUEST_ID.into(),
            epoch: EPOCH.into(),
            local_session_id: LOCAL_SESSION.into(),
        }
    }

    fn read_bound(limit: u16) -> BoundRequest {
        BoundRequest::ReadSession {
            request_id: REQUEST_ID.into(),
            epoch: EPOCH.into(),
            local_session_id: LOCAL_SESSION.into(),
            upstream_session_id: UPSTREAM.into(),
            limit,
        }
    }

    fn status_bound() -> BoundRequest {
        BoundRequest::GetCreateStatus {
            request_id: REQUEST_ID.into(),
            epoch: EPOCH.into(),
            local_session_id: LOCAL_SESSION.into(),
            target_request_id: TARGET_REQUEST_ID.into(),
        }
    }

    fn handshake_reply(
        request_id: &str,
        epoch: &str,
        nonce: &str,
        binding: RuntimeBinding,
    ) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": request_id,
            "runEpoch": epoch,
            "ok": true,
            "data": {"nonce": nonce, "binding": binding},
        }))
        .unwrap()
    }

    fn success_reply(data: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": true,
            "data": data,
        }))
        .unwrap()
    }

    fn error_reply(request_id: Value, epoch: Value, code: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": request_id,
            "runEpoch": epoch,
            "ok": false,
            "error": {"code": code},
        }))
        .unwrap()
    }

    fn message(id: &str, session: &str, part_id: &str) -> Value {
        json!({
            "info": {
                "id": id, "sessionID": session, "role": "user",
                "time": {"created": 1}, "agent": "fixture",
                "model": {"providerID": "fixture", "modelID": "fixture"}
            },
            "parts": [{"id": part_id, "sessionID": session, "messageID": id,
                "type": "text", "text": "fixture"}],
        })
    }

    fn read_data(page: Value) -> Value {
        json!({"localSessionId": LOCAL_SESSION, "upstreamSessionId": UPSTREAM, "page": page})
    }

    #[test]
    fn aidl_digest_matches_contract() {
        use sha2::{Digest, Sha256};
        let first = include_bytes!(
            "../../android/src/main/aidl/com/aimeta/gamegen/opencode/ipc/v1/IOpenCodeOfflineSession.aidl"
        );
        let second = include_bytes!(
            "../../android/src/main/aidl/com/aimeta/gamegen/opencode/ipc/v1/OpenCodeReadReply.aidl"
        );
        let mut hasher = Sha256::new();
        hasher.update(first);
        hasher.update([0x00]);
        hasher.update(second);
        let hex: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(format!("sha256:{hex}"), AIDL_SHA256);
    }

    #[test]
    fn installed_binding_validation() {
        let installed = InstalledBinding {
            schema: INSTALLED_BINDING_SCHEMA.into(),
            deployment: Deployment::StandaloneOffline,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.opencode.OfflineSession".into(),
            signer_sha256: DIGEST.into(),
            runtime_artifact_sha256: format!("sha256:{}", "c".repeat(64)),
            binding: binding(),
        };
        validate_installed_binding(&installed).unwrap();
        let mut bad = installed.clone();
        bad.schema = "gg-android-opencode-installed-binding/2".into();
        assert_eq!(
            validate_installed_binding(&bad).unwrap_err(),
            IDENTITY_MISMATCH
        );
        let mut bad = installed;
        bad.package_name = "aimeta".into();
        assert_eq!(
            validate_installed_binding(&bad).unwrap_err(),
            INVALID_REQUEST
        );
    }

    #[test]
    fn request_builders_roundtrip() {
        let raw = handshake_request(REQUEST_ID, &scope(), &nonce(), &binding()).unwrap();
        assert_eq!(read_request(&raw).unwrap(), handshake_bound());
        let raw = health_request(REQUEST_ID, EPOCH).unwrap();
        assert_eq!(read_request(&raw).unwrap(), health_bound());
        let raw = create_session_request(REQUEST_ID, EPOCH, LOCAL_SESSION).unwrap();
        assert_eq!(read_request(&raw).unwrap(), create_bound());
        let raw = read_session_request(REQUEST_ID, EPOCH, LOCAL_SESSION, UPSTREAM, 100).unwrap();
        assert_eq!(read_request(&raw).unwrap(), read_bound(100));
        let raw =
            get_create_status_request(REQUEST_ID, EPOCH, LOCAL_SESSION, TARGET_REQUEST_ID).unwrap();
        assert_eq!(read_request(&raw).unwrap(), status_bound());
    }

    #[test]
    fn builder_input_validation() {
        assert_eq!(
            handshake_request("not-a-uuid", &scope(), &nonce(), &binding()).unwrap_err(),
            INVALID_REQUEST
        );
        assert_eq!(
            handshake_request(REQUEST_ID, &scope(), "ABC".repeat(32).as_str(), &binding())
                .unwrap_err(),
            INVALID_REQUEST
        );
        let mut bad_scope = scope();
        bad_scope.project_id = "55555555-5555-4555-c555-555555555555".into();
        assert_eq!(
            handshake_request(REQUEST_ID, &bad_scope, &nonce(), &binding()).unwrap_err(),
            INVALID_REQUEST
        );
        let mut bad = binding();
        bad.aidl_sha256 = "sha256:short".into();
        assert_eq!(
            handshake_request(REQUEST_ID, &scope(), &nonce(), &bad).unwrap_err(),
            INVALID_REQUEST
        );
        let mut bad = binding();
        bad.aidl_sha256 = format!("sha256:{}", "0".repeat(64));
        assert_eq!(
            handshake_request(REQUEST_ID, &scope(), &nonce(), &bad).unwrap_err(),
            IDENTITY_MISMATCH
        );
        let mut bad = binding();
        bad.open_api_sha256 = format!("sha256:{}", "0".repeat(64));
        assert_eq!(
            handshake_request(REQUEST_ID, &scope(), &nonce(), &bad).unwrap_err(),
            IDENTITY_MISMATCH
        );
        assert_eq!(
            read_session_request(REQUEST_ID, EPOCH, LOCAL_SESSION, UPSTREAM, 0).unwrap_err(),
            LIMIT
        );
        assert_eq!(
            read_session_request(REQUEST_ID, EPOCH, LOCAL_SESSION, UPSTREAM, 257).unwrap_err(),
            LIMIT
        );
        assert_eq!(
            health_request(REQUEST_ID, OTHER_EPOCH.replace('a', "g").as_str()).unwrap_err(),
            INVALID_REQUEST
        );
    }

    #[test]
    fn handshake_roundtrip_ok() {
        let raw = handshake_request(REQUEST_ID, &scope(), &nonce(), &binding()).unwrap();
        let request = read_request(&raw).unwrap();
        assert_eq!(request, handshake_bound());
        let reply = handshake_reply(REQUEST_ID, EPOCH, &nonce(), binding());
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap(),
            VerifiedEpoch {
                run_epoch: EPOCH.into()
            }
        );
    }

    #[test]
    fn handshake_identity_mismatches() {
        let mut other = binding();
        other.generation = "generation-2".into();
        let reply = handshake_reply(REQUEST_ID, EPOCH, &nonce(), other);
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap_err(),
            IDENTITY_MISMATCH
        );
        let other_nonce = "cd".repeat(32);
        let reply = handshake_reply(REQUEST_ID, EPOCH, &other_nonce, binding());
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap_err(),
            IDENTITY_MISMATCH
        );
        let reply = handshake_reply(OTHER_REQUEST_ID, EPOCH, &nonce(), binding());
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap_err(),
            IDENTITY_MISMATCH
        );
        // schema 的 if/then 先于业务 epoch 核对：requestId=null 时 epoch 必须为 null。
        let reply = error_reply(json!(null), json!(OTHER_EPOCH), UNAVAILABLE);
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap_err(),
            INVALID_REQUEST
        );
        let reply = error_reply(json!(REQUEST_ID), json!(OTHER_EPOCH), UNAVAILABLE);
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap_err(),
            STALE_EPOCH
        );
        let reply = error_reply(json!(null), json!(null), UNAVAILABLE);
        assert_eq!(
            check_handshake_reply(&reply, REQUEST_ID, &binding(), &nonce()).unwrap_err(),
            UNAVAILABLE
        );
    }

    #[test]
    fn reply_identity_and_epoch() {
        let data = json!({"healthy": true, "version": "1.3.14"});
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": OTHER_REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": true,
            "data": data,
        }))
        .unwrap();
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            IDENTITY_MISMATCH
        );
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": OTHER_EPOCH,
            "ok": true,
            "data": data,
        }))
        .unwrap();
        assert_eq!(check_reply(&raw, &health_bound()).unwrap_err(), STALE_EPOCH);
        let raw = error_reply(json!(OTHER_REQUEST_ID), json!(EPOCH), BUSY);
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            IDENTITY_MISMATCH
        );
        let raw = error_reply(json!(REQUEST_ID), json!(OTHER_EPOCH), BUSY);
        assert_eq!(check_reply(&raw, &health_bound()).unwrap_err(), STALE_EPOCH);
        let raw = error_reply(json!(REQUEST_ID), json!(EPOCH), BUSY);
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap(),
            ReplyOutcome::Error {
                code: IpcError::Busy
            }
        );
        let raw = error_reply(json!(null), json!(null), TIMEOUT);
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap(),
            ReplyOutcome::Error {
                code: IpcError::Timeout
            }
        );
    }

    #[test]
    fn error_reply_null_rules() {
        let raw = error_reply(json!(null), json!(EPOCH), BUSY);
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = error_reply(json!(REQUEST_ID), json!(null), BUSY);
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap(),
            ReplyOutcome::Error {
                code: IpcError::Busy
            }
        );
        let raw = error_reply(json!(REQUEST_ID), json!(EPOCH), "OPENCODE_IPC_EXPLODE");
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": false,
            "error": {"code": BUSY, "message": "boom"},
        }))
        .unwrap();
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
    }

    #[test]
    fn reply_shape_rejects() {
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": true,
            "data": {"healthy": true, "version": "1.3.14"},
            "query": {"x": 1},
        }))
        .unwrap();
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": true,
            "data": {"healthy": true, "version": "1.3.14"},
            "error": {"code": BUSY},
        }))
        .unwrap();
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = success_reply(json!({"healthy": true, "version": "1.3.14", "extra": 1}));
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = success_reply(json!({"healthy": true, "version": "1.3.15"}));
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = success_reply(json!("healthy"));
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = success_reply(json!({"healthy": false, "version": "1.3.14"}));
        assert_eq!(
            check_reply(&raw, &health_bound()).unwrap_err(),
            INVALID_REQUEST
        );
    }

    #[test]
    fn limit_and_integer_tokens() {
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "localSessionId": LOCAL_SESSION,
            "upstreamSessionId": "ses_limit0",
            "limit": 0,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap_err(), LIMIT);
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "localSessionId": LOCAL_SESSION,
            "upstreamSessionId": "ses_limit257",
            "limit": 257,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap_err(), LIMIT);
        for limit in [json!("64"), json!(1.0), json!(1e0), json!(-1)] {
            let raw = serde_json::to_vec(&json!({
                "protocol": PROTOCOL,
                "requestId": REQUEST_ID,
                "runEpoch": EPOCH,
                "localSessionId": LOCAL_SESSION,
                "upstreamSessionId": "ses_limit_invalid",
                "limit": limit,
            }))
            .unwrap();
            assert_eq!(read_request(&raw).unwrap_err(), INVALID_REQUEST);
        }
    }

    #[test]
    fn strict_json_rejects() {
        let raw = format!(
            r#"{{"protocol":"{PROTOCOL}","requestId":"{REQUEST_ID}","requestId":"{REQUEST_ID}","runEpoch":"{EPOCH}"}}"#,
        );
        assert_eq!(read_request(raw.as_bytes()).unwrap_err(), INVALID_REQUEST);
        let deep = (0..40).fold(json!(null), |acc, _| json!([acc]));
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "deep": deep,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap_err(), INVALID_REQUEST);
        let mut poisoned = health_request(REQUEST_ID, EPOCH).unwrap();
        poisoned.truncate(poisoned.len() - 1);
        poisoned.extend_from_slice(b"\0}");
        assert_eq!(read_request(&poisoned).unwrap_err(), INVALID_REQUEST);
        let raw = health_request(REQUEST_ID, EPOCH).unwrap();
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend_from_slice(&raw);
        assert_eq!(read_request(&bom).unwrap_err(), INVALID_REQUEST);
        let mut raw = health_request(REQUEST_ID, EPOCH).unwrap();
        raw.resize(MAX_ENVELOPE + 1, b' ');
        assert_eq!(read_request(&raw).unwrap_err(), LIMIT);
        raw.resize(MAX_ENVELOPE, b' ');
        assert!(read_request(&raw).is_ok());
    }

    #[test]
    fn method_dispatch_and_extra_fields() {
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "foo": 1,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap_err(), INVALID_REQUEST);
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "localSessionId": LOCAL_SESSION,
            "targetRequestId": TARGET_REQUEST_ID,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap(), status_bound());
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "nonce": nonce(),
            "localPrincipalId": PRINCIPAL,
            "projectId": PROJECT,
            "serviceStoreId": STORE,
            "expected": binding(),
            "limit": 8,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap_err(), INVALID_REQUEST);
        let raw = serde_json::to_vec(&json!({
            "protocol": "gg-android-opencode-offline-session/2",
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
        }))
        .unwrap();
        assert_eq!(read_request(&raw).unwrap_err(), INVALID_REQUEST);
    }

    #[test]
    fn read_inline_ok() {
        let raw = success_reply(read_data(inline_page()));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap(),
            ReplyOutcome::Read {
                upstream_session_id: UPSTREAM.into(),
                page: ReadOutcome::Inline {
                    messages: vec![message("msg_1", UPSTREAM, "prt_1")],
                },
            }
        );
    }

    #[test]
    fn read_session_and_scope_mismatches() {
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": true,
            "data": {"localSessionId": OTHER_REQUEST_ID, "upstreamSessionId": UPSTREAM, "page": inline_page()},
        }))
        .unwrap();
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            SCOPE_MISMATCH
        );
        let raw = serde_json::to_vec(&json!({
            "protocol": PROTOCOL,
            "requestId": REQUEST_ID,
            "runEpoch": EPOCH,
            "ok": true,
            "data": {"localSessionId": LOCAL_SESSION, "upstreamSessionId": "msg_1", "page": inline_page()},
        }))
        .unwrap();
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = success_reply(
            json!({"localSessionId": OTHER_REQUEST_ID, "upstreamSessionId": UPSTREAM}),
        );
        assert_eq!(
            check_reply(&raw, &create_bound()).unwrap_err(),
            SCOPE_MISMATCH
        );
        let raw =
            success_reply(json!({"localSessionId": LOCAL_SESSION, "upstreamSessionId": UPSTREAM}));
        assert_eq!(
            check_reply(&raw, &create_bound()).unwrap(),
            ReplyOutcome::Created {
                upstream_session_id: UPSTREAM.into()
            }
        );
    }

    #[test]
    fn read_inline_over_limit() {
        let messages: Vec<Value> = (0..9)
            .map(|index| message(&format!("msg_{index}"), UPSTREAM, &format!("prt_{index}")))
            .collect();
        let raw = success_reply(read_data(json!({"mode": "inline", "messages": messages})));
        assert_eq!(check_reply(&raw, &read_bound(8)).unwrap_err(), LIMIT);
    }

    #[test]
    fn read_pipe_bounds() {
        let raw = success_reply(read_data(pipe_page(1)));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap(),
            ReplyOutcome::Read {
                upstream_session_id: UPSTREAM.into(),
                page: ReadOutcome::Pipe {
                    sha256: DIGEST.into(),
                    bytes: 1,
                },
            }
        );
        let raw = success_reply(read_data(pipe_page(MAX_REPLY as u64)));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap(),
            ReplyOutcome::Read {
                upstream_session_id: UPSTREAM.into(),
                page: ReadOutcome::Pipe {
                    sha256: DIGEST.into(),
                    bytes: MAX_REPLY,
                },
            }
        );
        let raw = success_reply(read_data(pipe_page(0)));
        assert_eq!(check_reply(&raw, &read_bound(8)).unwrap_err(), LIMIT);
        let raw = success_reply(read_data(pipe_page(MAX_REPLY as u64 + 1)));
        assert_eq!(check_reply(&raw, &read_bound(8)).unwrap_err(), LIMIT);
        let raw = success_reply(read_data(json!({
            "mode": "pipe",
            "bytes": 16,
            "sha256": "sha256:zz",
        })));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            INVALID_REQUEST
        );
    }

    #[test]
    fn duplicate_ids_rejected() {
        let raw = success_reply(read_data(json!({
            "mode": "inline",
            "messages": [
                message("msg_1", UPSTREAM, "prt_1"),
                message("msg_1", UPSTREAM, "prt_2"),
            ],
        })));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            SCOPE_MISMATCH
        );
        let raw = success_reply(read_data(json!({
            "mode": "inline",
            "messages": [
                message("msg_1", UPSTREAM, "prt_1"),
                message("msg_2", UPSTREAM, "prt_1"),
            ],
        })));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            SCOPE_MISMATCH
        );
        let mut page = inline_page();
        page["messages"][0]["parts"][0]["sessionID"] = json!("ses_other");
        page["messages"][0]["parts"][0]["messageID"] = json!("msg_9");
        let raw = success_reply(read_data(page));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            SCOPE_MISMATCH
        );
        let mut page = inline_page();
        page["messages"][0]["parts"][0]["messageID"] = json!("msg_9");
        let raw = success_reply(read_data(page));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            SCOPE_MISMATCH
        );
    }

    #[test]
    fn create_status_replies() {
        let raw = success_reply(
            json!({"state": "known", "localSessionId": LOCAL_SESSION, "upstreamSessionId": UPSTREAM}),
        );
        assert_eq!(
            check_reply(&raw, &status_bound()).unwrap(),
            ReplyOutcome::CreateStatus(CreateStatusOutcome::Known {
                upstream_session_id: UPSTREAM.into()
            })
        );
        let raw =
            success_reply(json!({"state": "needs_confirmation", "localSessionId": LOCAL_SESSION}));
        assert_eq!(
            check_reply(&raw, &status_bound()).unwrap(),
            ReplyOutcome::CreateStatus(CreateStatusOutcome::NeedsConfirmation)
        );
        let raw = success_reply(json!({"state": "unknown_state", "localSessionId": LOCAL_SESSION}));
        assert_eq!(
            check_reply(&raw, &status_bound()).unwrap_err(),
            INVALID_REQUEST
        );
        let raw = success_reply(
            json!({"state": "known", "localSessionId": OTHER_REQUEST_ID, "upstreamSessionId": UPSTREAM}),
        );
        assert_eq!(
            check_reply(&raw, &status_bound()).unwrap_err(),
            SCOPE_MISMATCH
        );
    }

    fn inline_page() -> Value {
        json!({"mode": "inline", "messages": [message("msg_1", UPSTREAM, "prt_1")]})
    }

    fn pipe_page(bytes: u64) -> Value {
        json!({"mode": "pipe", "bytes": bytes, "sha256": DIGEST})
    }
    #[test]
    fn full_schema_rejects_bad_part_and_pattern_but_keeps_scope_error() {
        let mut page = inline_page();
        page["messages"][0]["parts"][0]["type"] = json!("unknown-part");
        let raw = success_reply(read_data(page));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            INVALID_REQUEST
        );

        let mut page = inline_page();
        page["messages"][0]["info"]["id"] = json!("bad id with spaces");
        let raw = success_reply(read_data(page));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            INVALID_REQUEST
        );

        let mut page = inline_page();
        page["messages"][0]["info"]["sessionID"] = json!("ses_other");
        page["messages"][0]["parts"][0]["sessionID"] = json!("ses_other");
        let raw = success_reply(read_data(page));
        assert_eq!(
            check_reply(&raw, &read_bound(8)).unwrap_err(),
            SCOPE_MISMATCH
        );
    }

    #[test]
    fn pipe_payload_uses_digest_and_the_same_schema() {
        use sha2::{Digest, Sha256};
        let messages = json!([message("msg_pipe", UPSTREAM, "prt_pipe")]);
        let raw = serde_json::to_vec(&messages).unwrap();
        let digest = format!("sha256:{:x}", Sha256::digest(&raw));
        let validated = validate_pipe_messages(&raw, raw.len(), &digest, 8, UPSTREAM).unwrap();
        assert_eq!(validated.len(), 1);
        assert_eq!(
            validate_pipe_messages(&raw, raw.len() + 1, &digest, 8, UPSTREAM).unwrap_err(),
            LIMIT
        );

        let mut bad = messages.clone();
        bad[0]["parts"][0]["type"] = json!("unknown-part");
        let bad_raw = serde_json::to_vec(&bad).unwrap();
        let bad_digest = format!("sha256:{:x}", Sha256::digest(&bad_raw));
        assert_eq!(
            validate_pipe_messages(&bad_raw, bad_raw.len(), &bad_digest, 8, UPSTREAM).unwrap_err(),
            INVALID_REQUEST
        );
    }

    fn service_materials() -> Value {
        json!({
            "policyHash": POLICY_SHA256,
            "closureHash": format!("sha256:{}", "d".repeat(64)),
            "migrationsHash": format!("sha256:{}", "e".repeat(64)),
        })
    }

    fn installed_binding_json(deployment: &str, package: &str) -> Value {
        json!({
            "schema": INSTALLED_BINDING_SCHEMA,
            "deployment": deployment,
            "packageName": package,
            "serviceClass": SERVICE_CLASS,
            "signerSha256": DIGEST,
            "runtimeArtifactSha256": format!("sha256:{}", "c".repeat(64)),
            "binding": {
                "componentId": "opencode-offline.1",
                "generation": "generation-1",
                "runtimeBuild": "build-1",
                "aidlSha256": AIDL_SHA256,
                "openApiSha256": OPENAPI_SHA256,
            },
        })
    }

    fn installation_json(channel: &str, deployment: &str, package: &str) -> Value {
        json!({
            "format": SERVICE_INSTALL_SCHEMA,
            "channel": channel,
            "runtimeFilename": RUNTIME_FILENAME,
            "installed": installed_binding_json(deployment, package),
            "technical": service_materials(),
        })
    }

    #[test]
    fn installation_development_preinstalled_ok() {
        let raw = serde_json::to_vec(&installation_json(
            "development",
            "preinstalled",
            "com.aimeta.gamegen",
        ))
        .unwrap();
        let parsed = parse_installation(&raw).unwrap();
        assert_eq!(parsed.format, SERVICE_INSTALL_SCHEMA);
        assert_eq!(parsed.channel, Channel::Development);
        assert_eq!(parsed.runtime_filename, RUNTIME_FILENAME);
        assert_eq!(parsed.installed.deployment, Deployment::Preinstalled);
        assert_eq!(parsed.installed.package_name, "com.aimeta.gamegen");
        assert_eq!(parsed.installed.service_class, SERVICE_CLASS);
        assert_eq!(parsed.technical.policy_hash, POLICY_SHA256);
        assert_eq!(
            parsed.technical.closure_hash,
            format!("sha256:{}", "d".repeat(64))
        );
        assert_eq!(
            parsed.technical.migrations_hash,
            format!("sha256:{}", "e".repeat(64))
        );
        // 安装行内的登记身份也能独立通过既有整体复核。
        validate_installed_binding(&parsed.installed).unwrap();
    }

    #[test]
    fn installation_release_standalone_offline_ok() {
        let raw = serde_json::to_vec(&installation_json(
            "release",
            "standalone_offline",
            "com.aimeta.gamegen.opencode.offline",
        ))
        .unwrap();
        let parsed = parse_installation(&raw).unwrap();
        assert_eq!(parsed.channel, Channel::Release);
        assert_eq!(parsed.installed.deployment, Deployment::StandaloneOffline);
        assert_eq!(
            parsed.installed.package_name,
            "com.aimeta.gamegen.opencode.offline"
        );
        validate_installed_binding(&parsed.installed).unwrap();
    }

    #[test]
    fn installation_rejects_frozen_identity_mismatches() {
        // format 冻结值。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["format"] = json!("gg-android-opencode-service-install/2");
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), IDENTITY_MISMATCH);
        // runtimeFilename 冻结值。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["runtimeFilename"] = json!("libgg_opencode_bun2.so");
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), IDENTITY_MISMATCH);
        // policyHash 冻结值。
        let mut value = installation_json(
            "release",
            "standalone_offline",
            "com.aimeta.gamegen.opencode.offline",
        );
        value["technical"]["policyHash"] = json!(format!("sha256:{}", "0".repeat(64)));
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), IDENTITY_MISMATCH);
        // serviceClass Schema 常量。
        let mut value = installation_json(
            "release",
            "standalone_offline",
            "com.aimeta.gamegen.opencode.offline",
        );
        value["installed"]["serviceClass"] = json!("com.aimeta.gamegen.opencode.OfflineSession");
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), IDENTITY_MISMATCH);
    }

    #[test]
    fn installation_rejects_deployment_package_binding() {
        // preinstalled 只能是 com.aimeta.gamegen。
        let value = installation_json(
            "development",
            "preinstalled",
            "com.aimeta.gamegen.opencode.offline",
        );
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), IDENTITY_MISMATCH);
        // standalone_offline 只能是 com.aimeta.gamegen.opencode.offline。
        let value = installation_json("release", "standalone_offline", "com.aimeta.gamegen");
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), IDENTITY_MISMATCH);
    }

    #[test]
    fn installation_rejects_technical_hash_shapes() {
        // closureHash 形状非法。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["technical"]["closureHash"] = json!("sha256:short");
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // migrationsHash 非小写十六进制。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["technical"]["migrationsHash"] = json!(format!("sha256:{}", "F".repeat(64)));
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // 摘要错型。
        let mut value = installation_json(
            "release",
            "standalone_offline",
            "com.aimeta.gamegen.opencode.offline",
        );
        value["technical"]["closureHash"] = json!(7);
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
    }

    #[test]
    fn installation_rejects_shape_and_json_edges() {
        // 顶层额外字段。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["extra"] = json!(1);
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // 嵌套额外字段。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["technical"]["surprise"] = json!(1);
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // 顶层缺失字段。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value
            .as_object_mut()
            .unwrap()
            .remove("runtimeFilename")
            .unwrap();
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // 嵌套缺失字段。
        let mut value = installation_json(
            "release",
            "standalone_offline",
            "com.aimeta.gamegen.opencode.offline",
        );
        value["installed"]
            .as_object_mut()
            .unwrap()
            .remove("signerSha256")
            .unwrap();
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // channel 错型。
        let mut value = installation_json("development", "preinstalled", "com.aimeta.gamegen");
        value["channel"] = json!(1);
        let raw = serde_json::to_vec(&value).unwrap();
        assert_eq!(parse_installation(&raw).unwrap_err(), INVALID_REQUEST);
        // 重复键由 wire 层拒绝。
        let installed = serde_json::to_string(&installed_binding_json(
            "preinstalled",
            "com.aimeta.gamegen",
        ))
        .unwrap();
        let technical = serde_json::to_string(&service_materials()).unwrap();
        let raw = format!(
            r#"{{"format":"{SERVICE_INSTALL_SCHEMA}","channel":"development","channel":"release","runtimeFilename":"{RUNTIME_FILENAME}","installed":{installed},"technical":{technical}}}"#,
        );
        assert_eq!(
            parse_installation(raw.as_bytes()).unwrap_err(),
            INVALID_REQUEST
        );
        // NUL 拒绝。
        let mut poisoned =
            serde_json::to_vec(&installation_json("development", "preinstalled", "com.aimeta.gamegen"))
                .unwrap();
        poisoned.truncate(poisoned.len() - 1);
        poisoned.extend_from_slice(b"\0}");
        assert_eq!(
            parse_installation(&poisoned).unwrap_err(),
            INVALID_REQUEST
        );
        // 非法 UTF-8 拒绝。
        let mut poisoned =
            serde_json::to_vec(&installation_json("development", "preinstalled", "com.aimeta.gamegen"))
                .unwrap();
        poisoned.truncate(poisoned.len() - 1);
        poisoned.extend_from_slice(&[0xFF, b'}']);
        assert_eq!(
            parse_installation(&poisoned).unwrap_err(),
            INVALID_REQUEST
        );
    }

    #[test]
    fn installation_rejects_oversized_input() {
        let mut raw = serde_json::to_vec(&installation_json(
            "release",
            "standalone_offline",
            "com.aimeta.gamegen.opencode.offline",
        ))
        .unwrap();
        raw.resize(MAX_ENVELOPE + 1, b' ');
        assert_eq!(parse_installation(&raw).unwrap_err(), LIMIT);
    }
}
