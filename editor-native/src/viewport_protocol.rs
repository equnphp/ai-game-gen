//! gg-editor-viewport/1 视口协议模块：命令与回执类型、Schema 校验、seq 门禁与重放缓存、手势状态机。
//!
//! 合同原文：`native/engine3d/viewport-protocol.schema.json`
//! （urn:gamegen:editor:viewport-protocol:1；本 worktree 未检出
//! architecture/full-local-v1/packages/authoring-3d-native-viewport.1 下的 md 文档，
//! 以仓库内 Schema 为准）。要点：
//! - 命令由宿主发往视口 reducer；gesture.end 的持久编辑走既有 propose → validate → commit，
//!   回执里的 requestId/revision/durable 来自那次 Core 提交，本模块不直接访问 Core。
//! - seq 按视口代次从 1 起严格递增；缺口、同号不同内容、已淘汰序号分别回
//!   VIEWPORT_SEQUENCE_GAP / VIEWPORT_REPLAY_MISMATCH / VIEWPORT_STALE_SEQUENCE。
//! - 每个视口代次缓存最近 64 条回执；同 seq 同规范命令直接回放缓存回执；
//!   已提交手势的回执被淘汰后，宿主用原 requestId 查 request.lookup 恢复。
//! - pick 只对当前交互帧有效，过期回 VIEWPORT_STALE_FRAME。
//! - gesture.preview 只更新临时显示投影，不产生提案、不写快照、不改 author head。
//! - 本模块只做协议与状态，不做渲染、egui 绘制或文件 IO；拾取几何见 [`crate::viewport`]。
//!   渲染侧（V2 手势协议层）尚未接入，公开项暂未被 crate 内引用。
#![allow(dead_code)]

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, DeserializeOwned},
};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use uuid::Uuid;

/// 重放缓存容量：每个视口代次保留最近 64 条回执（合同 executionModel.replayCache）。
pub const REPLAY_CACHE_CAPACITY: usize = 64;
/// pick 像素坐标的合法上限（合同 payload.xPx/yPx maximum）。
pub const PICK_COORDINATE_MAX: u32 = 1_000_000;
/// scene3d@1 允许的四元数最小模长，更小视为零四元数（scene3d.cpp 同款约束）。
const QUATERNION_MIN_NORM: f64 = 1e-12;

// ---------------------------------------------------------------------------
// 基础文本编解码：uuid / u64 / sha256 都按 Schema 的字符串形态校验。
// ---------------------------------------------------------------------------

/// 解析无前导零十进制字符串形式的 u64（合同 $defs/u64，最多 19 位数字）。
fn parse_u64_text(text: &str) -> Result<u64, String> {
    let digits_ok = !text.is_empty()
        && text.len() <= 19
        && (text == "0" || (!text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit())));
    if !digits_ok {
        return Err("u64 必须是不超过 19 位、无前导零的十进制字符串".to_owned());
    }
    text.parse::<u64>().map_err(|e| e.to_string())
}

/// 解析小写连字符形式的 v4 uuid（合同 $defs/uuid 的 pattern）。
fn parse_uuid_text(text: &str) -> Result<Uuid, String> {
    let parsed = Uuid::parse_str(text).map_err(|_| "uuid 无法解析".to_owned())?;
    if parsed.get_version_num() == 4 && parsed.to_string() == text {
        Ok(parsed)
    } else {
        Err("uuid 必须是规范小写连字符形式的 v4".to_owned())
    }
}

/// sha256 资源摘要：`sha256:` 前缀加 64 位小写十六进制（合同 $defs/sha256）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sha256(String);

impl Sha256 {
    /// 解析并校验 sha256 文本；格式不符时返回错误说明。
    pub fn parse(text: &str) -> Result<Sha256, String> {
        let hex = text
            .strip_prefix("sha256:")
            .ok_or_else(|| "缺少 sha256: 前缀".to_owned())?;
        let hex_ok =
            hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if hex_ok {
            Ok(Sha256(text.to_owned()))
        } else {
            Err("sha256 必须是 64 位小写十六进制".to_owned())
        }
    }

    /// 合同形态的字符串。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for Sha256 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Sha256 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Sha256::parse(&text).map_err(de::Error::custom)
    }
}

/// 占位字段：Schema 里 required 且类型为 null 的字段（miss/blocked 的 objectId、worldHit）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonNull;

impl Serialize for JsonNull {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_none()
    }
}

impl<'de> Deserialize<'de> for JsonNull {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Option::<Value>::deserialize(deserializer)?;
        let is_null = matches!(value.as_ref(), None | Some(Value::Null));
        if is_null {
            Ok(JsonNull)
        } else {
            Err(de::Error::custom("期望 null"))
        }
    }
}

/// u64 ↔ 无前导零十进制字符串（合同 limits.sequence）。
mod string_u64 {
    use super::{Deserialize, Deserializer, Serializer, de, parse_u64_text};

    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_u64_text(&text).map_err(de::Error::custom)
    }
}

/// uuid ↔ 小写连字符字符串。
mod uuid_string {
    use super::{Deserialize, Deserializer, Serializer, Uuid, de, parse_uuid_text};

    pub fn serialize<S: Serializer>(value: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_uuid_text(&text).map_err(de::Error::custom)
    }
}

/// Option<uuid> ↔ null 或小写连字符字符串（commit_unknown 的 requestId）。
mod uuid_string_opt {
    use super::{Deserialize, Deserializer, Serializer, Uuid, de, parse_uuid_text};

    pub fn serialize<S: Serializer>(
        value: &Option<Uuid>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(id) => serializer.serialize_str(&id.to_string()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Uuid>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            None => Ok(None),
            Some(text) => parse_uuid_text(&text).map(Some).map_err(de::Error::custom),
        }
    }
}

// ---------------------------------------------------------------------------
// 错误码与结构化错误。
// ---------------------------------------------------------------------------

/// 合同 $defs/error.code 的全部枚举值；serde 直接用变体名（与 Schema 字面量一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    VIEWPORT_INVALID_MESSAGE,
    VIEWPORT_WRONG_SESSION,
    VIEWPORT_STALE_GENERATION,
    VIEWPORT_SNAPSHOT_MISMATCH,
    VIEWPORT_SEQUENCE_GAP,
    VIEWPORT_REPLAY_MISMATCH,
    VIEWPORT_STALE_SEQUENCE,
    VIEWPORT_STALE_FRAME,
    VIEWPORT_INVALID_COORDINATE,
    VIEWPORT_OBJECT_UNAVAILABLE,
    VIEWPORT_PICK_LIMIT,
    VIEWPORT_PICK_UNSUPPORTED,
    VIEWPORT_GESTURE_INACTIVE,
    VIEWPORT_GESTURE_BUSY,
    VIEWPORT_INVALID_TRANSFORM,
    VIEWPORT_READ_ONLY,
    VIEWPORT_REVISION_CONFLICT,
    VIEWPORT_COMMIT_UNKNOWN,
    VIEWPORT_RESOURCE_MISSING,
    VIEWPORT_RESOURCE_HASH_MISMATCH,
    VIEWPORT_DEVICE_UNAVAILABLE,
}

impl ErrorCode {
    /// Schema 里的字面量。
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::VIEWPORT_INVALID_MESSAGE => "VIEWPORT_INVALID_MESSAGE",
            ErrorCode::VIEWPORT_WRONG_SESSION => "VIEWPORT_WRONG_SESSION",
            ErrorCode::VIEWPORT_STALE_GENERATION => "VIEWPORT_STALE_GENERATION",
            ErrorCode::VIEWPORT_SNAPSHOT_MISMATCH => "VIEWPORT_SNAPSHOT_MISMATCH",
            ErrorCode::VIEWPORT_SEQUENCE_GAP => "VIEWPORT_SEQUENCE_GAP",
            ErrorCode::VIEWPORT_REPLAY_MISMATCH => "VIEWPORT_REPLAY_MISMATCH",
            ErrorCode::VIEWPORT_STALE_SEQUENCE => "VIEWPORT_STALE_SEQUENCE",
            ErrorCode::VIEWPORT_STALE_FRAME => "VIEWPORT_STALE_FRAME",
            ErrorCode::VIEWPORT_INVALID_COORDINATE => "VIEWPORT_INVALID_COORDINATE",
            ErrorCode::VIEWPORT_OBJECT_UNAVAILABLE => "VIEWPORT_OBJECT_UNAVAILABLE",
            ErrorCode::VIEWPORT_PICK_LIMIT => "VIEWPORT_PICK_LIMIT",
            ErrorCode::VIEWPORT_PICK_UNSUPPORTED => "VIEWPORT_PICK_UNSUPPORTED",
            ErrorCode::VIEWPORT_GESTURE_INACTIVE => "VIEWPORT_GESTURE_INACTIVE",
            ErrorCode::VIEWPORT_GESTURE_BUSY => "VIEWPORT_GESTURE_BUSY",
            ErrorCode::VIEWPORT_INVALID_TRANSFORM => "VIEWPORT_INVALID_TRANSFORM",
            ErrorCode::VIEWPORT_READ_ONLY => "VIEWPORT_READ_ONLY",
            ErrorCode::VIEWPORT_REVISION_CONFLICT => "VIEWPORT_REVISION_CONFLICT",
            ErrorCode::VIEWPORT_COMMIT_UNKNOWN => "VIEWPORT_COMMIT_UNKNOWN",
            ErrorCode::VIEWPORT_RESOURCE_MISSING => "VIEWPORT_RESOURCE_MISSING",
            ErrorCode::VIEWPORT_RESOURCE_HASH_MISMATCH => "VIEWPORT_RESOURCE_HASH_MISMATCH",
            ErrorCode::VIEWPORT_DEVICE_UNAVAILABLE => "VIEWPORT_DEVICE_UNAVAILABLE",
        }
    }

    /// 默认提示键：viewport.error.<去掉 VIEWPORT_ 前缀的小写名>。
    pub fn message_key(&self) -> String {
        format!(
            "viewport.error.{}",
            self.as_str()["VIEWPORT_".len()..].to_ascii_lowercase()
        )
    }

    /// 模块内默认的 retryable 取值；宿主可在构造错误时改写。
    pub fn default_retryable(&self) -> bool {
        matches!(
            self,
            ErrorCode::VIEWPORT_STALE_FRAME
                | ErrorCode::VIEWPORT_INVALID_COORDINATE
                | ErrorCode::VIEWPORT_COMMIT_UNKNOWN
        )
    }
}

/// 结构化错误（合同 $defs/error；code/messageKey/retryable 必填，diagnostic 与 requestId 可选）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewportError {
    pub code: ErrorCode,
    pub message_key: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "uuid_string_opt")]
    pub request_id: Option<Uuid>,
}

impl ViewportError {
    /// 按错误码取默认 messageKey 与 retryable 构造错误。
    pub fn new(code: ErrorCode) -> ViewportError {
        ViewportError {
            code,
            message_key: code.message_key(),
            retryable: code.default_retryable(),
            diagnostic: None,
            request_id: None,
        }
    }

    /// 附加本地诊断（截断到合同上限 512 字符）。
    pub fn with_diagnostic(mut self, diagnostic: impl Into<String>) -> ViewportError {
        self.diagnostic = Some(truncate_text(&diagnostic.into()));
        self
    }

    /// 附加 Core 提交的 requestId（回执错误原样保留原身份）。
    pub fn with_request_id(mut self, request_id: Uuid) -> ViewportError {
        self.request_id = Some(request_id);
        self
    }

    /// 合同形态的 JSON。
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// 回执解析时校验 messageKey/diagnostic 长度约束。
    fn check_bounds(&self) -> Result<(), ViewportError> {
        if self.message_key.is_empty() || self.message_key.len() > 160 {
            return Err(invalid_message("messageKey 长度必须在 1..=160"));
        }
        if self.diagnostic.as_ref().is_some_and(|d| d.len() > 512) {
            return Err(invalid_message("diagnostic 长度必须不超过 512"));
        }
        Ok(())
    }
}

/// 诊断文本截断到合同上限 512 字符。
fn truncate_text(text: &str) -> String {
    text.chars().take(512).collect()
}

/// 构造 VIEWPORT_INVALID_MESSAGE 错误。
fn invalid_message(diagnostic: &str) -> ViewportError {
    ViewportError::new(ErrorCode::VIEWPORT_INVALID_MESSAGE).with_diagnostic(diagnostic)
}

/// 严格反序列化：类型不符、缺字段、未知字段统一折叠成 VIEWPORT_INVALID_MESSAGE。
fn strict_parse<T: DeserializeOwned>(value: &Value) -> Result<T, ViewportError> {
    serde_json::from_value(value.clone()).map_err(|e| invalid_message(&e.to_string()))
}

// ---------------------------------------------------------------------------
// 值类型：快照引用、局部变换、世界命中点、手柄与取消原因、会话上下文。
// ---------------------------------------------------------------------------

/// 快照绑定六元组（合同 $defs/snapshotRef，additionalProperties false）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotRef {
    #[serde(with = "uuid_string")]
    pub snapshot_id: Uuid,
    #[serde(with = "uuid_string")]
    pub project_id: Uuid,
    #[serde(with = "uuid_string")]
    pub branch_id: Uuid,
    #[serde(with = "string_u64")]
    pub head_revision: u64,
    pub manifest_hash: Sha256,
    pub schema_catalog_hash: Sha256,
}

/// 对象局部空间的绝对目标变换（合同 $defs/localTrs）；平移米、旋转弧度、缩放刚体。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalTrs {
    pub t: [f64; 3],
    pub r: [f64; 4],
    pub s: [f64; 3],
}

impl LocalTrs {
    /// 按 Schema 与 scene3d@1 约束校验：有限值、平移范围、四元数分量与模长、缩放 (0,100]。
    pub fn validate(&self) -> Result<(), ViewportError> {
        let invalid = |diagnostic: String| {
            ViewportError::new(ErrorCode::VIEWPORT_INVALID_TRANSFORM).with_diagnostic(diagnostic)
        };
        for (index, value) in self.t.iter().enumerate() {
            if !value.is_finite() {
                return Err(invalid(format!("t[{index}] 不是有限数")));
            }
            if !(-1_000_000.0..=1_000_000.0).contains(value) {
                return Err(invalid(format!("t[{index}] 超出 ±1000000")));
            }
        }
        let mut norm_squared = 0.0;
        for (index, value) in self.r.iter().enumerate() {
            if !value.is_finite() {
                return Err(invalid(format!("r[{index}] 不是有限数")));
            }
            if !(-1.0..=1.0).contains(value) {
                return Err(invalid(format!("r[{index}] 超出 [-1, 1]")));
            }
            norm_squared += value * value;
        }
        if !(norm_squared.sqrt() > QUATERNION_MIN_NORM) {
            return Err(invalid("四元数模长过小（接近零四元数）".to_owned()));
        }
        for (index, value) in self.s.iter().enumerate() {
            if !value.is_finite() {
                return Err(invalid(format!("s[{index}] 不是有限数")));
            }
            if !(*value > 0.0 && *value <= 100.0) {
                return Err(invalid(format!("s[{index}] 必须在 (0, 100] 内")));
            }
        }
        Ok(())
    }

    /// translate 档的合并规则：只取命令里的 t，r、s 沿用手势冻结基线。
    fn merged_with(baseline: &LocalTrs, commanded: &LocalTrs) -> LocalTrs {
        LocalTrs {
            t: commanded.t,
            r: baseline.r,
            s: baseline.s,
        }
    }
}

/// pick 命中的世界坐标（合同 $defs/worldPoint）。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldPoint {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl WorldPoint {
    /// 构造世界命中点。
    pub fn new(x: f64, y: f64, z: f64) -> WorldPoint {
        WorldPoint { x, y, z }
    }
}

/// 变换手柄；首版只接收平移轴（合同 $defs/handle）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Handle {
    TranslateX,
    TranslateY,
    TranslateZ,
}

/// 手势取消原因（合同 $defs/cancelReason）；系统侧变化必须结束旧手势。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelReason {
    Blur,
    TouchCancel,
    ViewportClosed,
    GenerationChanged,
    MappingChanged,
    Locked,
    User,
}

/// 会话与帧上下文（合同 $defs/context）：命令与回执共用的身份、代次与快照绑定。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionContext {
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
}

// ---------------------------------------------------------------------------
// 命令封套：kind/status 用字面量标记类型，配合 deny_unknown_fields 做闭合校验。
// ---------------------------------------------------------------------------

/// 生成序列化为固定字面量的标记类型（kind / status 字段）。
macro_rules! tag_type {
    ($(#[$doc:meta])* $name:ident, $text:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name;
        impl $name {
            /// 协议中的字面量。
            pub const TEXT: &'static str = $text;
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str($text)
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                if text == $text {
                    Ok(Self)
                } else {
                    Err(de::Error::custom(concat!("期望字面量 ", $text)))
                }
            }
        }
    };
}

tag_type!(PickKind, "pick");
tag_type!(GestureBeginKind, "gesture.begin");
tag_type!(GesturePreviewKind, "gesture.preview");
tag_type!(GestureEndKind, "gesture.end");
tag_type!(GestureCancelKind, "gesture.cancel");
tag_type!(HitStatus, "hit");
tag_type!(MissStatus, "miss");
tag_type!(BlockedStatus, "blocked");
tag_type!(FailedStatus, "failed");
tag_type!(CapturedStatus, "captured");
tag_type!(PreviewStatus, "preview");
tag_type!(CommittedStatus, "committed");
tag_type!(NoChangeStatus, "no_change");
tag_type!(RevisionConflictStatus, "revision_conflict");
tag_type!(CommitUnknownStatus, "commit_unknown");
tag_type!(CancelledStatus, "cancelled");

/// 命令公共封套访问器；五种命令共用同一批会话与序号字段。
pub trait CommandEnvelope {
    /// 编辑器会话 id。
    fn editor_session(&self) -> Uuid;
    /// 视口 id。
    fn viewport_id(&self) -> Uuid;
    /// 视口代次。
    fn viewport_generation(&self) -> u64;
    /// 快照绑定。
    fn snapshot_ref(&self) -> &SnapshotRef;
    /// 命令序号（代次内从 1 严格递增）。
    fn seq(&self) -> u64;
    /// 交互帧号；gesture.cancel 没有该字段，返回 None。
    fn frame_seq(&self) -> Option<u64>;
}

/// pick 命令的像素坐标载荷（合同 0..=1000000）。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickPayload {
    pub x_px: u32,
    pub y_px: u32,
}

/// pick 命令：同帧 CPU 拾取入口，几何执行在 [`crate::viewport`]。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickCommand {
    pub kind: PickKind,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    pub payload: PickPayload,
}

/// gesture.begin 命令：按 pickSeq 捕获对象与手柄。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeginCommand {
    pub kind: GestureBeginKind,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    #[serde(with = "string_u64")]
    pub pick_seq: u64,
    pub handle: Handle,
}

/// gesture.preview 命令：只更新临时显示投影。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewCommand {
    pub kind: GesturePreviewKind,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub local_trs: LocalTrs,
}

/// gesture.end 命令：一次手势最多一次，转 Core 提交。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndCommand {
    pub kind: GestureEndKind,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub local_trs: LocalTrs,
}

/// gesture.cancel 命令：没有 frameSeq 字段（合同 commands 分支闭合）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelCommand {
    pub kind: GestureCancelKind,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub reason: CancelReason,
}

/// 有 frameSeq 字段的命令统一返回该字段。
macro_rules! frame_seq_some {
    ($($name:ident),* $(,)?) => {
        $(impl $name {
            fn frame_seq_field(&self) -> Option<u64> { Some(self.frame_seq) }
        })*
    };
}

frame_seq_some!(PickCommand, BeginCommand, PreviewCommand, EndCommand);

impl CancelCommand {
    /// cancel 没有 frameSeq 字段。
    fn frame_seq_field(&self) -> Option<u64> {
        None
    }
}

/// 宏：为命令结构实现公共封套访问器。
macro_rules! command_envelope {
    ($($name:ident),* $(,)?) => {
        $(impl CommandEnvelope for $name {
            fn editor_session(&self) -> Uuid { self.editor_session }
            fn viewport_id(&self) -> Uuid { self.viewport_id }
            fn viewport_generation(&self) -> u64 { self.viewport_generation }
            fn snapshot_ref(&self) -> &SnapshotRef { &self.snapshot_ref }
            fn seq(&self) -> u64 { self.seq }
            fn frame_seq(&self) -> Option<u64> { self.frame_seq_field() }
        })*
    };
}

command_envelope!(PickCommand, BeginCommand, PreviewCommand, EndCommand, CancelCommand);

/// 五种命令的统一入口类型；按 kind 手动分派以支持 deny_unknown_fields 的闭合校验。
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Pick(PickCommand),
    Begin(BeginCommand),
    Preview(PreviewCommand),
    End(EndCommand),
    Cancel(CancelCommand),
}

impl Command {
    /// 从 JSON 解析并按 Schema 校验命令；结构错、未知字段、字段类型错都是
    /// VIEWPORT_INVALID_MESSAGE，pick 坐标超界是 VIEWPORT_INVALID_COORDINATE。
    pub fn from_json(value: &Value) -> Result<Command, ViewportError> {
        let kind = value
            .as_object()
            .and_then(|o| o.get("kind"))
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_message("消息必须是对象且带 kind 字符串"))?;
        let command = match kind {
            PickKind::TEXT => Command::Pick(strict_parse(value)?),
            GestureBeginKind::TEXT => Command::Begin(strict_parse(value)?),
            GesturePreviewKind::TEXT => Command::Preview(strict_parse(value)?),
            GestureEndKind::TEXT => Command::End(strict_parse(value)?),
            GestureCancelKind::TEXT => Command::Cancel(strict_parse(value)?),
            other => return Err(invalid_message(&format!("未知 kind {other}"))),
        };
        if let Command::Pick(pick) = &command {
            if pick.payload.x_px > PICK_COORDINATE_MAX || pick.payload.y_px > PICK_COORDINATE_MAX {
                return Err(ViewportError::new(ErrorCode::VIEWPORT_INVALID_COORDINATE)
                    .with_diagnostic("xPx/yPx 超出 [0, 1000000]"));
            }
        }
        Ok(command)
    }

    /// 合同形态的 JSON。
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// 规范序列化文本：同内容的命令必然得到同一文本，用于重放缓存比对。
    pub fn canonical(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// 命令序号。
    pub fn seq(&self) -> u64 {
        match self {
            Command::Pick(c) => c.seq(),
            Command::Begin(c) => c.seq(),
            Command::Preview(c) => c.seq(),
            Command::End(c) => c.seq(),
            Command::Cancel(c) => c.seq(),
        }
    }

    /// 编辑器会话 id。
    pub fn editor_session(&self) -> Uuid {
        match self {
            Command::Pick(c) => c.editor_session(),
            Command::Begin(c) => c.editor_session(),
            Command::Preview(c) => c.editor_session(),
            Command::End(c) => c.editor_session(),
            Command::Cancel(c) => c.editor_session(),
        }
    }

    /// 视口 id。
    pub fn viewport_id(&self) -> Uuid {
        match self {
            Command::Pick(c) => c.viewport_id(),
            Command::Begin(c) => c.viewport_id(),
            Command::Preview(c) => c.viewport_id(),
            Command::End(c) => c.viewport_id(),
            Command::Cancel(c) => c.viewport_id(),
        }
    }

    /// 视口代次。
    pub fn viewport_generation(&self) -> u64 {
        match self {
            Command::Pick(c) => c.viewport_generation(),
            Command::Begin(c) => c.viewport_generation(),
            Command::Preview(c) => c.viewport_generation(),
            Command::End(c) => c.viewport_generation(),
            Command::Cancel(c) => c.viewport_generation(),
        }
    }

    /// 快照绑定。
    pub fn snapshot_ref(&self) -> &SnapshotRef {
        match self {
            Command::Pick(c) => c.snapshot_ref(),
            Command::Begin(c) => c.snapshot_ref(),
            Command::Preview(c) => c.snapshot_ref(),
            Command::End(c) => c.snapshot_ref(),
            Command::Cancel(c) => c.snapshot_ref(),
        }
    }

    /// 交互帧号；gesture.cancel 为 None。
    pub fn frame_seq(&self) -> Option<u64> {
        match self {
            Command::Pick(c) => c.frame_seq(),
            Command::Begin(c) => c.frame_seq(),
            Command::Preview(c) => c.frame_seq(),
            Command::End(c) => c.frame_seq(),
            Command::Cancel(c) => c.frame_seq(),
        }
    }
}

impl Serialize for Command {
    /// 委托给内部具体命令的序列化（kind 标记字段由具体结构携带）。
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Command::Pick(c) => c.serialize(serializer),
            Command::Begin(c) => c.serialize(serializer),
            Command::Preview(c) => c.serialize(serializer),
            Command::End(c) => c.serialize(serializer),
            Command::Cancel(c) => c.serialize(serializer),
        }
    }
}

// ---------------------------------------------------------------------------
// 回执类型：按合同的 14 个 (kind, status) 组合闭合。
// ---------------------------------------------------------------------------

/// pick 命中回执。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickHit {
    pub kind: PickKind,
    pub status: HitStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub world_hit: WorldPoint,
}

/// pick 落空回执：objectId/worldHit 按合同为 null。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickMiss {
    pub kind: PickKind,
    pub status: MissStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    pub object_id: JsonNull,
    pub world_hit: JsonNull,
}

/// pick 被阻止回执（例如锁定）：objectId/worldHit 按合同为 null。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickBlocked {
    pub kind: PickKind,
    pub status: BlockedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    pub object_id: JsonNull,
    pub world_hit: JsonNull,
}

/// pick 失败回执：带结构化错误。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickFailed {
    pub kind: PickKind,
    pub status: FailedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    pub error: ViewportError,
}

/// gesture.begin 捕获回执：anchorFrameSeq 即命令的 frameSeq。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeginCaptured {
    pub kind: GestureBeginKind,
    pub status: CapturedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub handle: Handle,
    #[serde(with = "string_u64")]
    pub anchor_frame_seq: u64,
}

/// gesture.begin 失败回执。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeginFailed {
    pub kind: GestureBeginKind,
    pub status: FailedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub error: ViewportError,
}

/// gesture.preview 回执：localTrs 已按冻结基线合并（translate 档只改 t）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewReceipt {
    pub kind: GesturePreviewKind,
    pub status: PreviewStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub local_trs: LocalTrs,
}

/// gesture.preview 失败回执。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewFailed {
    pub kind: GesturePreviewKind,
    pub status: FailedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub error: ViewportError,
}

/// gesture.end 提交完成回执：requestId/revision/durable 来自那次 Core 提交。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndCommitted {
    pub kind: GestureEndKind,
    pub status: CommittedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    #[serde(with = "uuid_string")]
    pub request_id: Uuid,
    #[serde(with = "string_u64")]
    pub revision: u64,
    pub durable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resulting_snapshot_ref: Option<SnapshotRef>,
}

/// gesture.end 无变化回执：目标等于基线，不产生提案。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndNoChange {
    pub kind: GestureEndKind,
    pub status: NoChangeStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
}

/// gesture.end 版本冲突回执：保留用户手改，不自动重放。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndRevisionConflict {
    pub kind: GestureEndKind,
    pub status: RevisionConflictStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub error: ViewportError,
}

/// gesture.end 提交结果未知回执：用原 requestId 查 request.lookup 恢复。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndCommitUnknown {
    pub kind: GestureEndKind,
    pub status: CommitUnknownStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    #[serde(default, with = "uuid_string_opt")]
    pub request_id: Option<Uuid>,
    pub error: ViewportError,
}

/// gesture.end 失败回执。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndFailed {
    pub kind: GestureEndKind,
    pub status: FailedStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "string_u64")]
    pub frame_seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub error: ViewportError,
}

/// gesture.cancel 确认回执：没有 frameSeq 字段（合同 results 分支闭合）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelledReceipt {
    pub kind: GestureCancelKind,
    pub status: CancelledStatus,
    #[serde(with = "uuid_string")]
    pub editor_session: Uuid,
    #[serde(with = "uuid_string")]
    pub viewport_id: Uuid,
    #[serde(with = "string_u64")]
    pub viewport_generation: u64,
    pub snapshot_ref: SnapshotRef,
    #[serde(with = "string_u64")]
    pub seq: u64,
    #[serde(with = "uuid_string")]
    pub gesture_id: Uuid,
    #[serde(with = "uuid_string")]
    pub object_id: Uuid,
    pub reason: CancelReason,
}

/// 回执统一类型；构造方用关联函数，解析方用 [`Receipt::from_json`] 闭合校验。
#[derive(Clone, Debug, PartialEq)]
pub enum Receipt {
    PickHit(PickHit),
    PickMiss(PickMiss),
    PickBlocked(PickBlocked),
    PickFailed(PickFailed),
    BeginCaptured(BeginCaptured),
    BeginFailed(BeginFailed),
    Preview(PreviewReceipt),
    PreviewFailed(PreviewFailed),
    EndCommitted(EndCommitted),
    EndNoChange(EndNoChange),
    EndRevisionConflict(EndRevisionConflict),
    EndCommitUnknown(EndCommitUnknown),
    EndFailed(EndFailed),
    Cancelled(CancelledReceipt),
}

impl Receipt {
    /// pick 命中回执。
    pub fn pick_hit(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        object_id: Uuid,
        world_hit: WorldPoint,
    ) -> Receipt {
        Receipt::PickHit(PickHit {
            kind: PickKind,
            status: HitStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            object_id,
            world_hit,
        })
    }

    /// pick 落空回执。
    pub fn pick_miss(context: &SessionContext, seq: u64, frame_seq: u64) -> Receipt {
        Receipt::PickMiss(PickMiss {
            kind: PickKind,
            status: MissStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            object_id: JsonNull,
            world_hit: JsonNull,
        })
    }

    /// pick 被阻止回执（例如锁定）。
    pub fn pick_blocked(context: &SessionContext, seq: u64, frame_seq: u64) -> Receipt {
        Receipt::PickBlocked(PickBlocked {
            kind: PickKind,
            status: BlockedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            object_id: JsonNull,
            world_hit: JsonNull,
        })
    }

    /// pick 失败回执。
    pub fn pick_failed(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        error: ViewportError,
    ) -> Receipt {
        Receipt::PickFailed(PickFailed {
            kind: PickKind,
            status: FailedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            error,
        })
    }

    /// gesture.begin 捕获回执。
    pub fn begin_captured(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        handle: Handle,
        anchor_frame_seq: u64,
    ) -> Receipt {
        Receipt::BeginCaptured(BeginCaptured {
            kind: GestureBeginKind,
            status: CapturedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            handle,
            anchor_frame_seq,
        })
    }

    /// gesture.begin 失败回执。
    pub fn begin_failed(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        error: ViewportError,
    ) -> Receipt {
        Receipt::BeginFailed(BeginFailed {
            kind: GestureBeginKind,
            status: FailedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            error,
        })
    }

    /// gesture.preview 回执（localTrs 为合并后的显示投影）。
    pub fn preview(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        local_trs: LocalTrs,
    ) -> Receipt {
        Receipt::Preview(PreviewReceipt {
            kind: GesturePreviewKind,
            status: PreviewStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            local_trs,
        })
    }

    /// gesture.preview 失败回执。
    pub fn preview_failed(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        error: ViewportError,
    ) -> Receipt {
        Receipt::PreviewFailed(PreviewFailed {
            kind: GesturePreviewKind,
            status: FailedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            error,
        })
    }

    /// gesture.end 提交完成回执。
    pub fn end_committed(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        request_id: Uuid,
        revision: u64,
        durable: bool,
        resulting_snapshot_ref: Option<SnapshotRef>,
    ) -> Receipt {
        Receipt::EndCommitted(EndCommitted {
            kind: GestureEndKind,
            status: CommittedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            request_id,
            revision,
            durable,
            resulting_snapshot_ref,
        })
    }

    /// gesture.end 无变化回执。
    pub fn end_no_change(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
    ) -> Receipt {
        Receipt::EndNoChange(EndNoChange {
            kind: GestureEndKind,
            status: NoChangeStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
        })
    }

    /// gesture.end 版本冲突回执。
    pub fn end_revision_conflict(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        error: ViewportError,
    ) -> Receipt {
        Receipt::EndRevisionConflict(EndRevisionConflict {
            kind: GestureEndKind,
            status: RevisionConflictStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            error,
        })
    }

    /// gesture.end 提交结果未知回执（requestId 可为 null）。
    pub fn end_commit_unknown(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        request_id: Option<Uuid>,
        error: ViewportError,
    ) -> Receipt {
        Receipt::EndCommitUnknown(EndCommitUnknown {
            kind: GestureEndKind,
            status: CommitUnknownStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            request_id,
            error,
        })
    }

    /// gesture.end 失败回执。
    pub fn end_failed(
        context: &SessionContext,
        seq: u64,
        frame_seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        error: ViewportError,
    ) -> Receipt {
        Receipt::EndFailed(EndFailed {
            kind: GestureEndKind,
            status: FailedStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            frame_seq,
            gesture_id,
            object_id,
            error,
        })
    }

    /// gesture.cancel 确认回执。
    pub fn cancelled(
        context: &SessionContext,
        seq: u64,
        gesture_id: Uuid,
        object_id: Uuid,
        reason: CancelReason,
    ) -> Receipt {
        Receipt::Cancelled(CancelledReceipt {
            kind: GestureCancelKind,
            status: CancelledStatus,
            editor_session: context.editor_session,
            viewport_id: context.viewport_id,
            viewport_generation: context.viewport_generation,
            snapshot_ref: context.snapshot_ref.clone(),
            seq,
            gesture_id,
            object_id,
            reason,
        })
    }

    /// 合同形态的 JSON。
    pub fn to_json(&self) -> Value {
        let value = match self {
            Receipt::PickHit(r) => serde_json::to_value(r),
            Receipt::PickMiss(r) => serde_json::to_value(r),
            Receipt::PickBlocked(r) => serde_json::to_value(r),
            Receipt::PickFailed(r) => serde_json::to_value(r),
            Receipt::BeginCaptured(r) => serde_json::to_value(r),
            Receipt::BeginFailed(r) => serde_json::to_value(r),
            Receipt::Preview(r) => serde_json::to_value(r),
            Receipt::PreviewFailed(r) => serde_json::to_value(r),
            Receipt::EndCommitted(r) => serde_json::to_value(r),
            Receipt::EndNoChange(r) => serde_json::to_value(r),
            Receipt::EndRevisionConflict(r) => serde_json::to_value(r),
            Receipt::EndCommitUnknown(r) => serde_json::to_value(r),
            Receipt::EndFailed(r) => serde_json::to_value(r),
            Receipt::Cancelled(r) => serde_json::to_value(r),
        };
        value.unwrap_or(Value::Null)
    }

    /// 回执的 status 字面量。
    pub fn status_text(&self) -> &'static str {
        match self {
            Receipt::PickHit(_) => HitStatus::TEXT,
            Receipt::PickMiss(_) => MissStatus::TEXT,
            Receipt::PickBlocked(_) => BlockedStatus::TEXT,
            Receipt::PickFailed(_)
            | Receipt::BeginFailed(_)
            | Receipt::PreviewFailed(_)
            | Receipt::EndFailed(_) => FailedStatus::TEXT,
            Receipt::BeginCaptured(_) => CapturedStatus::TEXT,
            Receipt::Preview(_) => PreviewStatus::TEXT,
            Receipt::EndCommitted(_) => CommittedStatus::TEXT,
            Receipt::EndNoChange(_) => NoChangeStatus::TEXT,
            Receipt::EndRevisionConflict(_) => RevisionConflictStatus::TEXT,
            Receipt::EndCommitUnknown(_) => CommitUnknownStatus::TEXT,
            Receipt::Cancelled(_) => CancelledStatus::TEXT,
        }
    }

    /// 携带结构化错误的回执返回该错误的引用。
    pub fn error(&self) -> Option<&ViewportError> {
        match self {
            Receipt::PickFailed(r) => Some(&r.error),
            Receipt::BeginFailed(r) => Some(&r.error),
            Receipt::PreviewFailed(r) => Some(&r.error),
            Receipt::EndRevisionConflict(r) => Some(&r.error),
            Receipt::EndCommitUnknown(r) => Some(&r.error),
            Receipt::EndFailed(r) => Some(&r.error),
            _ => None,
        }
    }

    /// 从 JSON 解析并按 Schema 校验回执；未知字段、缺字段、非法 kind/status 组合
    /// 都返回 VIEWPORT_INVALID_MESSAGE。
    pub fn from_json(value: &Value) -> Result<Receipt, ViewportError> {
        let object = value
            .as_object()
            .ok_or_else(|| invalid_message("回执必须是对象"))?;
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_message("回执缺少 kind"))?;
        let status = object
            .get("status")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_message("回执缺少 status"))?;
        let receipt = match (kind, status) {
            (PickKind::TEXT, HitStatus::TEXT) => Receipt::PickHit(strict_parse(value)?),
            (PickKind::TEXT, MissStatus::TEXT) => Receipt::PickMiss(strict_parse(value)?),
            (PickKind::TEXT, BlockedStatus::TEXT) => Receipt::PickBlocked(strict_parse(value)?),
            (PickKind::TEXT, FailedStatus::TEXT) => Receipt::PickFailed(strict_parse(value)?),
            (GestureBeginKind::TEXT, CapturedStatus::TEXT) => {
                Receipt::BeginCaptured(strict_parse(value)?)
            }
            (GestureBeginKind::TEXT, FailedStatus::TEXT) => {
                Receipt::BeginFailed(strict_parse(value)?)
            }
            (GesturePreviewKind::TEXT, PreviewStatus::TEXT) => {
                Receipt::Preview(strict_parse(value)?)
            }
            (GesturePreviewKind::TEXT, FailedStatus::TEXT) => {
                Receipt::PreviewFailed(strict_parse(value)?)
            }
            (GestureEndKind::TEXT, CommittedStatus::TEXT) => {
                Receipt::EndCommitted(strict_parse(value)?)
            }
            (GestureEndKind::TEXT, NoChangeStatus::TEXT) => {
                Receipt::EndNoChange(strict_parse(value)?)
            }
            (GestureEndKind::TEXT, RevisionConflictStatus::TEXT) => {
                Receipt::EndRevisionConflict(strict_parse(value)?)
            }
            (GestureEndKind::TEXT, CommitUnknownStatus::TEXT) => {
                Receipt::EndCommitUnknown(strict_parse(value)?)
            }
            (GestureEndKind::TEXT, FailedStatus::TEXT) => Receipt::EndFailed(strict_parse(value)?),
            (GestureCancelKind::TEXT, CancelledStatus::TEXT) => {
                Receipt::Cancelled(strict_parse(value)?)
            }
            _ => return Err(invalid_message(&format!("kind/status 组合非法：{kind}/{status}"))),
        };
        if let Some(error) = receipt.error() {
            error.check_bounds()?;
        }
        Ok(receipt)
    }
}

// ---------------------------------------------------------------------------
// 手势状态机（纯函数式 reducer）：idle → (begin) active → (preview)* → end | cancel。
// ---------------------------------------------------------------------------

/// 手势状态：无活跃手势或已捕获。
#[derive(Clone, Debug, PartialEq)]
pub enum GestureState {
    /// 无活跃手势。
    Idle,
    /// 已捕获对象与手柄，基线在 begin 时冻结。
    Active(ActiveGesture),
}

/// 活跃手势的锚定信息。
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveGesture {
    /// 手势 id。
    pub gesture_id: Uuid,
    /// 被捕获对象 id。
    pub object_id: Uuid,
    /// 变换手柄。
    pub handle: Handle,
    /// 捕获时的交互帧号（回执 anchorFrameSeq）。
    pub anchor_frame_seq: u64,
    /// begin 时冻结的对象局部基线；preview/end 的 r、s 沿用它。
    pub baseline: LocalTrs,
}

/// 状态机的输入（命令里与状态迁移相关的字段）。
#[derive(Clone, Debug, PartialEq)]
pub enum GestureInput {
    /// 捕获；baseline 为宿主读取的对象当前局部变换。
    Begin {
        gesture_id: Uuid,
        object_id: Uuid,
        handle: Handle,
        frame_seq: u64,
        baseline: LocalTrs,
    },
    /// 预览移动。
    Preview {
        gesture_id: Uuid,
        object_id: Uuid,
        local_trs: LocalTrs,
    },
    /// 结束并提交。
    End {
        gesture_id: Uuid,
        object_id: Uuid,
        local_trs: LocalTrs,
    },
    /// 取消（系统或用户）。
    Cancel {
        gesture_id: Uuid,
        object_id: Uuid,
        reason: CancelReason,
    },
}

/// 状态机单步产出；Failed 表示非法迁移或校验失败，状态保持不变。
#[derive(Clone, Debug, PartialEq)]
pub enum GestureOutcome {
    /// begin 成功。
    Captured {
        handle: Handle,
        anchor_frame_seq: u64,
    },
    /// preview 成功，localTrs 为合并后的显示投影。
    Preview {
        local_trs: LocalTrs,
    },
    /// end 成功且目标不同于基线；宿主执行 propose → validate → commit。
    Commit {
        target: LocalTrs,
    },
    /// end 成功但目标等于基线，不产生提案。
    NoChange,
    /// cancel 确认。
    Cancelled {
        reason: CancelReason,
    },
    /// 非法迁移或校验失败。
    Failed(ViewportError),
}

/// 一步迁移：新状态与产出。
#[derive(Clone, Debug, PartialEq)]
pub struct GestureStep {
    /// 迁移后的状态。
    pub state: GestureState,
    /// 本步产出。
    pub outcome: GestureOutcome,
}

/// 手势非法迁移：状态不符。
fn gesture_inactive(detail: &str) -> ViewportError {
    ViewportError::new(ErrorCode::VIEWPORT_GESTURE_INACTIVE).with_diagnostic(detail)
}

/// 手势非法迁移：已有活跃手势。
fn gesture_busy() -> ViewportError {
    ViewportError::new(ErrorCode::VIEWPORT_GESTURE_BUSY)
        .with_diagnostic("首版每视口最多一个活跃手势")
}

/// 返回状态不变的一步。
fn unchanged(state: &GestureState, outcome: GestureOutcome) -> GestureStep {
    GestureStep {
        state: state.clone(),
        outcome,
    }
}

/// 找到与 gestureId/objectId 都匹配的活跃手势。
fn active_of<'a>(
    state: &'a GestureState,
    gesture_id: &Uuid,
    object_id: &Uuid,
) -> Option<&'a ActiveGesture> {
    match state {
        GestureState::Active(active)
            if active.gesture_id == *gesture_id && active.object_id == *object_id =>
        {
            Some(active)
        }
        _ => None,
    }
}

/// 纯函数式状态机：输入当前状态与一条手势输入，返回新状态与产出；不 panic、不 IO。
/// cancel 在 idle 时同样确认（回执回显命令字段），便于系统侧统一收尾。
pub fn step(state: &GestureState, input: &GestureInput) -> GestureStep {
    match input {
        GestureInput::Begin {
            gesture_id,
            object_id,
            handle,
            frame_seq,
            baseline,
        } => {
            if let GestureState::Active(_) = state {
                return unchanged(state, GestureOutcome::Failed(gesture_busy()));
            }
            if let Err(error) = baseline.validate() {
                return unchanged(state, GestureOutcome::Failed(error));
            }
            GestureStep {
                state: GestureState::Active(ActiveGesture {
                    gesture_id: *gesture_id,
                    object_id: *object_id,
                    handle: *handle,
                    anchor_frame_seq: *frame_seq,
                    baseline: *baseline,
                }),
                outcome: GestureOutcome::Captured {
                    handle: *handle,
                    anchor_frame_seq: *frame_seq,
                },
            }
        }
        GestureInput::Preview {
            gesture_id,
            object_id,
            local_trs,
        } => {
            let Some(active) = active_of(state, gesture_id, object_id) else {
                return unchanged(
                    state,
                    GestureOutcome::Failed(gesture_inactive("当前没有匹配的活跃手势")),
                );
            };
            if let Err(error) = local_trs.validate() {
                return unchanged(state, GestureOutcome::Failed(error));
            }
            unchanged(
                state,
                GestureOutcome::Preview {
                    local_trs: LocalTrs::merged_with(&active.baseline, local_trs),
                },
            )
        }
        GestureInput::End {
            gesture_id,
            object_id,
            local_trs,
        } => {
            let Some(active) = active_of(state, gesture_id, object_id) else {
                return unchanged(
                    state,
                    GestureOutcome::Failed(gesture_inactive("当前没有匹配的活跃手势")),
                );
            };
            if let Err(error) = local_trs.validate() {
                return unchanged(state, GestureOutcome::Failed(error));
            }
            let baseline = active.baseline;
            let target = LocalTrs::merged_with(&baseline, local_trs);
            let outcome = if target == baseline {
                GestureOutcome::NoChange
            } else {
                GestureOutcome::Commit { target }
            };
            GestureStep {
                state: GestureState::Idle,
                outcome,
            }
        }
        GestureInput::Cancel { reason, .. } => GestureStep {
            state: GestureState::Idle,
            outcome: GestureOutcome::Cancelled { reason: *reason },
        },
    }
}

// ---------------------------------------------------------------------------
// 会话层：会话/代次/快照校验、seq 门禁、64 条回执重放缓存、状态机接线。
// ---------------------------------------------------------------------------

/// 重放缓存条目：seq、命令的规范文本与回执 JSON。
struct CacheEntry {
    seq: u64,
    command: String,
    receipt: Value,
}

/// gesture.end 已通过状态机、等待宿主提交后回填回执的中间产物。
#[derive(Clone, Debug, PartialEq)]
pub struct EndDispatch {
    /// 待回填回执的命令序号（调 [`ViewportProtocol::record`] 时使用）。
    pub seq: u64,
    /// 手势 id。
    pub gesture_id: Uuid,
    /// 对象 id。
    pub object_id: Uuid,
    /// 冻结基线合并后的提交目标。
    pub target: LocalTrs,
}

/// admit 的处理结果：回放命中、待拾取、待提交、或已记录的回执。
#[derive(Clone, Debug, PartialEq)]
pub enum Dispatch {
    /// 同 seq 同规范命令命中重放缓存，直接返回缓存回执。
    Replayed(Value),
    /// pick 已过协议门禁；渲染侧执行几何拾取后必须调 [`ViewportProtocol::record`]。
    Pick(PickCommand),
    /// gesture.begin 已过协议门禁；宿主读取对象当前局部变换后调
    /// [`ViewportProtocol::complete_begin`]。
    Begin(BeginCommand),
    /// gesture.end 已结束手势；宿主执行 Core 提交后调 [`ViewportProtocol::record`]。
    End(EndDispatch),
    /// 协议层已处理并缓存回执（含各类失败回执），宿主直接把该 JSON 当回执下发。
    Receipt(Value),
}

/// 视口协议会话：持有会话上下文、seq 门禁、重放缓存与手势状态机状态。
pub struct ViewportProtocol {
    session: SessionContext,
    next_seq: u64,
    current_frame: Option<u64>,
    state: GestureState,
    cache: VecDeque<CacheEntry>,
    /// 已消耗 seq 但回执尚未回填（pick / gesture.end）的规范命令文本。
    pending: HashMap<u64, String>,
    /// 等待宿主提供基线的 gesture.begin。
    begin_pending: Option<BeginCommand>,
}

impl ViewportProtocol {
    /// 以会话上下文新建协议会话；seq 从 1 开始，无当前交互帧，手势处于 idle。
    pub fn new(session: SessionContext) -> ViewportProtocol {
        ViewportProtocol {
            session,
            next_seq: 1,
            current_frame: None,
            state: GestureState::Idle,
            cache: VecDeque::new(),
            pending: HashMap::new(),
            begin_pending: None,
        }
    }

    /// 当前会话上下文。
    pub fn session(&self) -> &SessionContext {
        &self.session
    }

    /// 当前视口代次。
    pub fn generation(&self) -> u64 {
        self.session.viewport_generation
    }

    /// 下一个允许的命令序号。
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// 当前手势状态（渲染侧绘制 gizmo 用）。
    pub fn gesture_state(&self) -> &GestureState {
        &self.state
    }

    /// 宿主在 egui 接受可绘制帧并建立交互投影后调用；此后 pick 的 frameSeq 必须等于它。
    pub fn set_frame(&mut self, frame_seq: u64) {
        self.current_frame = Some(frame_seq);
    }

    /// 进入新视口代次：seq 重置为 1、清空重放缓存与待回填项。
    /// 合同要求代次变化必须先结束旧手势，宿主应先发 gesture.cancel(reason=generation_changed)。
    pub fn begin_generation(&mut self, viewport_generation: u64) {
        self.session.viewport_generation = viewport_generation;
        self.next_seq = 1;
        self.cache.clear();
        self.pending.clear();
        self.begin_pending = None;
    }

    /// 处理一条命令 JSON：解析校验、会话/代次/快照门禁、seq 门禁与重放，然后分派。
    /// 协议级校验失败返回 Err（不消耗 seq、不缓存）；成功返回 [`Dispatch`]。
    pub fn admit(&mut self, raw: &Value) -> Result<Dispatch, ViewportError> {
        let command = Command::from_json(raw)?;
        if command.editor_session() != self.session.editor_session
            || command.viewport_id() != self.session.viewport_id
        {
            return Err(ViewportError::new(ErrorCode::VIEWPORT_WRONG_SESSION)
                .with_diagnostic("editorSession 或 viewportId 不符"));
        }
        if command.viewport_generation() != self.session.viewport_generation {
            return Err(ViewportError::new(ErrorCode::VIEWPORT_STALE_GENERATION)
                .with_diagnostic(format!(
                    "命令代次 {} 与当前 {} 不符",
                    command.viewport_generation(),
                    self.session.viewport_generation
                )));
        }
        if *command.snapshot_ref() != self.session.snapshot_ref {
            return Err(ViewportError::new(ErrorCode::VIEWPORT_SNAPSHOT_MISMATCH)
                .with_diagnostic("snapshotRef 六字段与当前快照绑定不符"));
        }
        let seq = command.seq();
        if seq < self.next_seq {
            return match self.cache.iter().find(|entry| entry.seq == seq) {
                Some(entry) if entry.command == command.canonical() => {
                    Ok(Dispatch::Replayed(entry.receipt.clone()))
                }
                Some(_) => Err(ViewportError::new(ErrorCode::VIEWPORT_REPLAY_MISMATCH)
                    .with_diagnostic(format!("seq {seq} 已有不同内容的命令"))),
                None => Err(ViewportError::new(ErrorCode::VIEWPORT_STALE_SEQUENCE)
                    .with_diagnostic(format!("seq {seq} 的回执已淘汰出缓存"))),
            };
        }
        if seq > self.next_seq {
            return Err(ViewportError::new(ErrorCode::VIEWPORT_SEQUENCE_GAP)
                .with_diagnostic(format!("期望 seq {}，收到 {seq}", self.next_seq)));
        }
        self.next_seq = seq + 1;
        let canonical = command.canonical();
        match command {
            Command::Pick(pick) => {
                if self.current_frame != Some(pick.frame_seq) {
                    let current = self
                        .current_frame
                        .map(|frame| frame.to_string())
                        .unwrap_or_else(|| "无".to_owned());
                    let error = ViewportError::new(ErrorCode::VIEWPORT_STALE_FRAME)
                        .with_diagnostic(format!(
                            "pick 需要当前交互帧 {current}，命令帧 {}",
                            pick.frame_seq
                        ));
                    let receipt =
                        Receipt::pick_failed(&self.session, pick.seq, pick.frame_seq, error);
                    let json = receipt.to_json();
                    self.store(pick.seq, canonical, json.clone());
                    return Ok(Dispatch::Receipt(json));
                }
                self.pending.insert(pick.seq, canonical);
                Ok(Dispatch::Pick(pick))
            }
            Command::Begin(begin) => {
                if let GestureState::Active(_) = self.state {
                    let receipt = Receipt::begin_failed(
                        &self.session,
                        begin.seq,
                        begin.frame_seq,
                        begin.gesture_id,
                        begin.object_id,
                        gesture_busy(),
                    );
                    let json = receipt.to_json();
                    self.store(begin.seq, canonical, json.clone());
                    return Ok(Dispatch::Receipt(json));
                }
                self.begin_pending = Some(begin.clone());
                self.pending.insert(begin.seq, canonical);
                Ok(Dispatch::Begin(begin))
            }
            Command::Preview(preview) => {
                let next = step(
                    &self.state,
                    &GestureInput::Preview {
                        gesture_id: preview.gesture_id,
                        object_id: preview.object_id,
                        local_trs: preview.local_trs,
                    },
                );
                self.state = next.state;
                let receipt = match next.outcome {
                    GestureOutcome::Preview { local_trs } => Receipt::preview(
                        &self.session,
                        preview.seq,
                        preview.frame_seq,
                        preview.gesture_id,
                        preview.object_id,
                        local_trs,
                    ),
                    GestureOutcome::Failed(error) => Receipt::preview_failed(
                        &self.session,
                        preview.seq,
                        preview.frame_seq,
                        preview.gesture_id,
                        preview.object_id,
                        error,
                    ),
                    _ => Receipt::preview_failed(
                        &self.session,
                        preview.seq,
                        preview.frame_seq,
                        preview.gesture_id,
                        preview.object_id,
                        invalid_message("状态机输出类型不符"),
                    ),
                };
                let json = receipt.to_json();
                self.store(preview.seq, canonical, json.clone());
                Ok(Dispatch::Receipt(json))
            }
            Command::End(end) => {
                let next = step(
                    &self.state,
                    &GestureInput::End {
                        gesture_id: end.gesture_id,
                        object_id: end.object_id,
                        local_trs: end.local_trs,
                    },
                );
                self.state = next.state;
                let receipt = match next.outcome {
                    GestureOutcome::Commit { target } => {
                        self.pending.insert(end.seq, canonical);
                        return Ok(Dispatch::End(EndDispatch {
                            seq: end.seq,
                            gesture_id: end.gesture_id,
                            object_id: end.object_id,
                            target,
                        }));
                    }
                    GestureOutcome::NoChange => Receipt::end_no_change(
                        &self.session,
                        end.seq,
                        end.frame_seq,
                        end.gesture_id,
                        end.object_id,
                    ),
                    GestureOutcome::Failed(error) => Receipt::end_failed(
                        &self.session,
                        end.seq,
                        end.frame_seq,
                        end.gesture_id,
                        end.object_id,
                        error,
                    ),
                    _ => Receipt::end_failed(
                        &self.session,
                        end.seq,
                        end.frame_seq,
                        end.gesture_id,
                        end.object_id,
                        invalid_message("状态机输出类型不符"),
                    ),
                };
                let json = receipt.to_json();
                self.store(end.seq, canonical, json.clone());
                Ok(Dispatch::Receipt(json))
            }
            Command::Cancel(cancel) => {
                let next = step(
                    &self.state,
                    &GestureInput::Cancel {
                        gesture_id: cancel.gesture_id,
                        object_id: cancel.object_id,
                        reason: cancel.reason,
                    },
                );
                self.state = next.state;
                let reason = match next.outcome {
                    GestureOutcome::Cancelled { reason } => reason,
                    _ => cancel.reason,
                };
                let receipt = Receipt::cancelled(
                    &self.session,
                    cancel.seq,
                    cancel.gesture_id,
                    cancel.object_id,
                    reason,
                );
                let json = receipt.to_json();
                self.store(cancel.seq, canonical, json.clone());
                Ok(Dispatch::Receipt(json))
            }
        }
    }

    /// 宿主在收到 [`Dispatch::Begin`] 后调用：提供对象当前局部变换作为冻结基线，
    /// 运行状态机并缓存 captured/failed 回执。
    pub fn complete_begin(&mut self, baseline: &LocalTrs) -> Result<Value, ViewportError> {
        let Some(begin) = self.begin_pending.take() else {
            return Err(invalid_message("当前没有等待基线的 gesture.begin"));
        };
        let canonical = self.pending.remove(&begin.seq).unwrap_or_default();
        let next = step(
            &self.state,
            &GestureInput::Begin {
                gesture_id: begin.gesture_id,
                object_id: begin.object_id,
                handle: begin.handle,
                frame_seq: begin.frame_seq,
                baseline: *baseline,
            },
        );
        self.state = next.state;
        let receipt = match next.outcome {
            GestureOutcome::Captured {
                handle,
                anchor_frame_seq,
            } => Receipt::begin_captured(
                &self.session,
                begin.seq,
                begin.frame_seq,
                begin.gesture_id,
                begin.object_id,
                handle,
                anchor_frame_seq,
            ),
            GestureOutcome::Failed(error) => Receipt::begin_failed(
                &self.session,
                begin.seq,
                begin.frame_seq,
                begin.gesture_id,
                begin.object_id,
                error,
            ),
            _ => Receipt::begin_failed(
                &self.session,
                begin.seq,
                begin.frame_seq,
                begin.gesture_id,
                begin.object_id,
                invalid_message("状态机输出类型不符"),
            ),
        };
        let json = receipt.to_json();
        self.store(begin.seq, canonical, json.clone());
        Ok(json)
    }

    /// 宿主为待回填的命令记录回执：pick 的拾取结果（含 failed），或 gesture.end 的
    /// committed / revision_conflict / commit_unknown / failed 提交回执。
    /// 回执写入 64 条缓存后，同 seq 同规范命令的重放会返回同一条回执。
    pub fn record(&mut self, seq: u64, receipt: Receipt) {
        let canonical = self.pending.remove(&seq).unwrap_or_default();
        self.store(seq, canonical, receipt.to_json());
    }

    /// 写入回执缓存；超过 64 条时淘汰最旧序号（此后同 seq 命令回 VIEWPORT_STALE_SEQUENCE）。
    fn store(&mut self, seq: u64, command: String, receipt: Value) {
        self.pending.remove(&seq);
        self.cache.push_back(CacheEntry {
            seq,
            command,
            receipt,
        });
        while self.cache.len() > REPLAY_CACHE_CAPACITY {
            self.cache.pop_front();
        }
    }
}

// ---------------------------------------------------------------------------
// 测试：JSON 校验、全部状态迁移、seq 门禁与重放缓存、localTrs 校验。
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const EDITOR_SESSION: &str = "11111111-1111-4111-8111-111111111111";
    const VIEWPORT: &str = "22222222-2222-4222-8222-222222222222";
    const OBJECT: &str = "33333333-3333-4333-8333-333333333333";
    const GESTURE: &str = "44444444-4444-4444-8444-444444444444";
    const REQUEST: &str = "99999999-9999-4999-8999-999999999999";
    const SHA_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn uuid(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap()
    }

    fn snapshot() -> SnapshotRef {
        SnapshotRef {
            snapshot_id: uuid("55555555-5555-4555-8555-555555555555"),
            project_id: uuid("66666666-6666-4666-8666-666666666666"),
            branch_id: uuid("77777777-7777-4777-8777-777777777777"),
            head_revision: 12,
            manifest_hash: Sha256::parse(SHA_A).unwrap(),
            schema_catalog_hash: Sha256::parse(SHA_B).unwrap(),
        }
    }

    fn session() -> SessionContext {
        SessionContext {
            editor_session: uuid(EDITOR_SESSION),
            viewport_id: uuid(VIEWPORT),
            viewport_generation: 7,
            snapshot_ref: snapshot(),
        }
    }

    fn protocol() -> ViewportProtocol {
        ViewportProtocol::new(session())
    }

    fn baseline() -> LocalTrs {
        LocalTrs {
            t: [0.0; 3],
            r: [0.0, 0.0, 0.0, 1.0],
            s: [1.0; 3],
        }
    }

    fn snapshot_json() -> Value {
        json!({
            "snapshotId": "55555555-5555-4555-8555-555555555555",
            "projectId": "66666666-6666-4666-8666-666666666666",
            "branchId": "77777777-7777-4777-8777-777777777777",
            "headRevision": "12",
            "manifestHash": SHA_A,
            "schemaCatalogHash": SHA_B,
        })
    }

    fn common(kind: &str, seq: u64, frame_seq: Option<u64>) -> Value {
        let mut value = json!({
            "kind": kind,
            "editorSession": EDITOR_SESSION,
            "viewportId": VIEWPORT,
            "viewportGeneration": "7",
            "snapshotRef": snapshot_json(),
            "seq": seq.to_string(),
        });
        if let Some(frame) = frame_seq {
            value["frameSeq"] = json!(frame.to_string());
        }
        value
    }

    fn pick_json(seq: u64, frame_seq: u64) -> Value {
        let mut value = common("pick", seq, Some(frame_seq));
        value["payload"] = json!({"xPx": 12, "yPx": 34});
        value
    }

    fn begin_json(seq: u64, frame_seq: u64) -> Value {
        let mut value = common("gesture.begin", seq, Some(frame_seq));
        value["gestureId"] = json!(GESTURE);
        value["objectId"] = json!(OBJECT);
        value["pickSeq"] = json!("3");
        value["handle"] = json!("translate-x");
        value
    }

    fn preview_json_trs(seq: u64, frame_seq: u64, local_trs: Value) -> Value {
        let mut value = common("gesture.preview", seq, Some(frame_seq));
        value["gestureId"] = json!(GESTURE);
        value["objectId"] = json!(OBJECT);
        value["localTrs"] = local_trs;
        value
    }

    fn preview_json(seq: u64, frame_seq: u64, t: [f64; 3]) -> Value {
        preview_json_trs(
            seq,
            frame_seq,
            json!({"t": t, "r": [0.0, 0.0, 0.0, 1.0], "s": [1.0, 1.0, 1.0]}),
        )
    }

    fn end_json(seq: u64, frame_seq: u64, t: [f64; 3]) -> Value {
        let mut value = common("gesture.end", seq, Some(frame_seq));
        value["gestureId"] = json!(GESTURE);
        value["objectId"] = json!(OBJECT);
        value["localTrs"] = json!({"t": t, "r": [0.0, 0.0, 0.0, 1.0], "s": [1.0, 1.0, 1.0]});
        value
    }

    fn cancel_json(seq: u64, reason: &str) -> Value {
        let mut value = common("gesture.cancel", seq, None);
        value["gestureId"] = json!(GESTURE);
        value["objectId"] = json!(OBJECT);
        value["reason"] = json!(reason);
        value
    }

    fn committed_receipt(seq: u64, frame_seq: u64) -> Receipt {
        Receipt::end_committed(
            &session(),
            seq,
            frame_seq,
            uuid(GESTURE),
            uuid(OBJECT),
            uuid(REQUEST),
            13,
            true,
            Some(snapshot()),
        )
    }

    fn assert_error_code<T>(result: Result<T, ViewportError>, code: ErrorCode) {
        let error = result.err().expect("应当失败");
        assert_eq!(error.code, code, "diagnostic={:?}", error.diagnostic);
    }

    fn receipt_of(dispatch: Dispatch) -> Value {
        match dispatch {
            Dispatch::Receipt(json) | Dispatch::Replayed(json) => json,
            other => panic!("应当是直接回执，实际 {other:?}"),
        }
    }

    #[test]
    fn command_json_accepts_all_kinds() {
        assert!(Command::from_json(&pick_json(1, 4)).is_ok());
        assert!(Command::from_json(&begin_json(1, 4)).is_ok());
        assert!(Command::from_json(&preview_json(1, 4, [1.0, 2.0, 3.0])).is_ok());
        assert!(Command::from_json(&end_json(1, 4, [1.0, 2.0, 3.0])).is_ok());
        assert!(Command::from_json(&cancel_json(1, "user")).is_ok());
    }

    #[test]
    fn command_json_round_trips_to_equal_value() {
        let raw = pick_json(1, 4);
        let command = Command::from_json(&raw).unwrap();
        assert_eq!(command.to_json(), raw);
        assert_eq!(
            command.canonical(),
            Command::from_json(&raw).unwrap().canonical()
        );
    }

    #[test]
    fn command_rejects_structural_errors() {
        assert_eq!(
            Command::from_json(&json!([1, 2])).err().map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_MESSAGE)
        );
        let no_kind = json!({"seq": "1"});
        assert!(Command::from_json(&no_kind).is_err());
        assert_eq!(
            Command::from_json(&common("pan", 1, None))
                .err()
                .map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_MESSAGE)
        );
        let mut extra_field = pick_json(1, 4);
        extra_field["extra"] = json!(1);
        assert_eq!(
            Command::from_json(&extra_field).err().map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_MESSAGE)
        );
        let mut missing_field = begin_json(1, 4);
        missing_field
            .as_object_mut()
            .unwrap()
            .remove("pickSeq")
            .expect("pickSeq 存在");
        assert_eq!(
            Command::from_json(&missing_field).err().map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_MESSAGE)
        );
        let mut cancel_with_frame = cancel_json(1, "user");
        cancel_with_frame["frameSeq"] = json!("1");
        assert_eq!(
            Command::from_json(&cancel_with_frame)
                .err()
                .map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_MESSAGE)
        );
    }

    #[test]
    fn command_rejects_bad_scalar_text() {
        let mut uppercase = pick_json(1, 4);
        uppercase["editorSession"] = json!("AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE");
        assert!(Command::from_json(&uppercase).is_err());

        let mut version_one = pick_json(1, 4);
        version_one["viewportId"] = json!("123e4567-e89b-12d3-a456-426614174000");
        assert!(Command::from_json(&version_one).is_err());

        let mut leading_zero = pick_json(1, 4);
        leading_zero["seq"] = json!("007");
        assert!(Command::from_json(&leading_zero).is_err());

        let mut empty_text = pick_json(1, 4);
        empty_text["seq"] = json!("");
        assert!(Command::from_json(&empty_text).is_err());

        let mut twenty_digits = pick_json(1, 4);
        twenty_digits["seq"] = json!("99999999999999999999");
        assert!(Command::from_json(&twenty_digits).is_err());

        let mut numeric = pick_json(1, 4);
        numeric["viewportGeneration"] = json!(7);
        assert!(Command::from_json(&numeric).is_err());

        let mut bad_hash = pick_json(1, 4);
        bad_hash["snapshotRef"]["manifestHash"] = json!("sha256:AAAA");
        assert!(Command::from_json(&bad_hash).is_err());

        let mut bad_handle = begin_json(1, 4);
        bad_handle["handle"] = json!("rotate-x");
        assert!(Command::from_json(&bad_handle).is_err());

        assert!(Command::from_json(&cancel_json(1, "auto")).is_err());
    }

    #[test]
    fn u64_text_accepts_boundaries() {
        let frame: u64 = "9999999999999999999".parse().expect("19 位数字");
        let mut boundary = pick_json(1, 4);
        boundary["frameSeq"] = json!(frame.to_string());
        assert!(Command::from_json(&boundary).is_ok());

        let mut zero = pick_json(1, 4);
        zero["viewportGeneration"] = json!("0");
        assert!(Command::from_json(&zero).is_ok());
    }

    #[test]
    fn pick_rejects_out_of_range_coordinates() {
        let mut out_of_range = pick_json(1, 4);
        out_of_range["payload"]["xPx"] = json!(PICK_COORDINATE_MAX as u64 + 1);
        assert_error_code(
            Command::from_json(&out_of_range),
            ErrorCode::VIEWPORT_INVALID_COORDINATE,
        );

        let mut boundary = pick_json(1, 4);
        boundary["payload"]["yPx"] = json!(PICK_COORDINATE_MAX);
        assert!(Command::from_json(&boundary).is_ok());
    }

    #[test]
    fn protocol_rejects_wrong_session() {
        let mut raw = pick_json(1, 4);
        raw["editorSession"] = json!("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee");
        assert_error_code(protocol().admit(&raw), ErrorCode::VIEWPORT_WRONG_SESSION);
    }

    #[test]
    fn protocol_rejects_stale_generation() {
        let mut raw = pick_json(1, 4);
        raw["viewportGeneration"] = json!("6");
        assert_error_code(
            protocol().admit(&raw),
            ErrorCode::VIEWPORT_STALE_GENERATION,
        );
    }

    #[test]
    fn protocol_rejects_snapshot_mismatch() {
        let mut raw = pick_json(1, 4);
        raw["snapshotRef"]["headRevision"] = json!("13");
        assert_error_code(
            protocol().admit(&raw),
            ErrorCode::VIEWPORT_SNAPSHOT_MISMATCH,
        );
    }

    #[test]
    fn protocol_enforces_sequence_no_gaps() {
        let mut state = protocol();
        assert!(matches!(
            state.admit(&cancel_json(1, "user")),
            Ok(Dispatch::Receipt(_))
        ));
        assert_eq!(state.next_seq(), 2);
        assert_error_code(
            state.admit(&cancel_json(3, "user")),
            ErrorCode::VIEWPORT_SEQUENCE_GAP,
        );
        assert!(matches!(
            state.admit(&cancel_json(2, "user")),
            Ok(Dispatch::Receipt(_))
        ));
        assert_eq!(state.next_seq(), 3);
    }

    #[test]
    fn protocol_replays_identical_command_and_flags_mismatch() {
        let mut state = protocol();
        let first_receipt = receipt_of(state.admit(&cancel_json(1, "user")).unwrap());
        let replayed = receipt_of(state.admit(&cancel_json(1, "user")).unwrap());
        assert_eq!(replayed, first_receipt);
        assert_error_code(
            state.admit(&cancel_json(1, "blur")),
            ErrorCode::VIEWPORT_REPLAY_MISMATCH,
        );
    }

    #[test]
    fn protocol_marks_evicted_sequence_stale() {
        let mut state = protocol();
        let capacity = REPLAY_CACHE_CAPACITY as u64;
        for seq in 1..=capacity {
            assert!(matches!(
                state.admit(&cancel_json(seq, "user")),
                Ok(Dispatch::Receipt(_))
            ));
        }
        assert!(matches!(
            state.admit(&cancel_json(1, "user")),
            Ok(Dispatch::Replayed(_))
        ));
        assert!(matches!(
            state.admit(&cancel_json(capacity + 1, "user")),
            Ok(Dispatch::Receipt(_))
        ));
        assert_error_code(
            state.admit(&cancel_json(1, "user")),
            ErrorCode::VIEWPORT_STALE_SEQUENCE,
        );
    }

    #[test]
    fn protocol_pick_requires_current_frame() {
        let mut state = protocol();
        let rejected = receipt_of(state.admit(&pick_json(1, 4)).unwrap());
        assert_eq!(rejected["status"], json!("failed"));
        assert_eq!(rejected["error"]["code"], json!("VIEWPORT_STALE_FRAME"));
        assert_eq!(state.next_seq(), 2);

        state.set_frame(4);
        let Dispatch::Pick(pick) = state.admit(&pick_json(2, 4)).unwrap() else {
            panic!("过门禁的 pick 应当转交渲染侧");
        };
        state.record(
            pick.seq,
            Receipt::pick_hit(
                state.session(),
                pick.seq,
                pick.frame_seq,
                uuid(OBJECT),
                WorldPoint::new(1.0, 2.0, 3.0),
            ),
        );
        let replayed = receipt_of(state.admit(&pick_json(2, 4)).unwrap());
        assert_eq!(replayed["status"], json!("hit"));
        assert_eq!(replayed["objectId"], json!(OBJECT));
    }

    #[test]
    fn gesture_full_flow_commit() {
        let mut state = protocol();
        state.set_frame(100);

        assert!(matches!(
            state.admit(&begin_json(1, 100)),
            Ok(Dispatch::Begin(_))
        ));
        let captured = state.complete_begin(&baseline()).unwrap();
        assert_eq!(captured["status"], json!("captured"));
        assert_eq!(captured["anchorFrameSeq"], json!("100"));
        assert!(matches!(
            state.admit(&begin_json(1, 100)),
            Ok(Dispatch::Replayed(_))
        ));

        let busy_receipt = receipt_of(state.admit(&begin_json(2, 100)).unwrap());
        assert_eq!(busy_receipt["status"], json!("failed"));
        assert_eq!(
            busy_receipt["error"]["code"],
            json!("VIEWPORT_GESTURE_BUSY")
        );

        let previewed = receipt_of(
            state
                .admit(&preview_json(3, 100, [4.0, 5.0, 6.0]))
                .unwrap(),
        );
        assert_eq!(previewed["status"], json!("preview"));
        assert_eq!(previewed["localTrs"]["t"], json!([4.0, 5.0, 6.0]));
        assert_eq!(previewed["localTrs"]["r"], json!([0.0, 0.0, 0.0, 1.0]));
        assert_eq!(previewed["localTrs"]["s"], json!([1.0, 1.0, 1.0]));

        let Dispatch::End(end) = state.admit(&end_json(4, 100, [9.0, 0.0, 0.0])).unwrap() else {
            panic!("有变化的 end 应当转交宿主提交");
        };
        assert_eq!(end.target.t, [9.0, 0.0, 0.0]);
        state.record(4, committed_receipt(4, 100));
        let replayed = receipt_of(state.admit(&end_json(4, 100, [9.0, 0.0, 0.0])).unwrap());
        assert_eq!(replayed["status"], json!("committed"));
        assert_eq!(replayed["revision"], json!("13"));

        let duplicate = receipt_of(state.admit(&end_json(5, 100, [1.0, 1.0, 1.0])).unwrap());
        assert_eq!(duplicate["status"], json!("failed"));
        assert_eq!(
            duplicate["error"]["code"],
            json!("VIEWPORT_GESTURE_INACTIVE")
        );

        assert!(matches!(
            state.admit(&begin_json(6, 100)),
            Ok(Dispatch::Begin(_))
        ));
    }

    #[test]
    fn gesture_end_without_change_reports_no_change() {
        let mut state = protocol();
        state.set_frame(100);
        assert!(matches!(
            state.admit(&begin_json(1, 100)),
            Ok(Dispatch::Begin(_))
        ));
        state.complete_begin(&baseline()).unwrap();
        let receipt = receipt_of(state.admit(&end_json(2, 100, [0.0, 0.0, 0.0])).unwrap());
        assert_eq!(receipt["status"], json!("no_change"));
        let duplicate = receipt_of(state.admit(&end_json(3, 100, [1.0, 1.0, 1.0])).unwrap());
        assert_eq!(duplicate["status"], json!("failed"));
        assert_eq!(
            duplicate["error"]["code"],
            json!("VIEWPORT_GESTURE_INACTIVE")
        );
    }

    #[test]
    fn gesture_requires_begin_before_preview() {
        let mut state = protocol();
        state.set_frame(100);
        let receipt =
            receipt_of(state.admit(&preview_json(1, 100, [1.0, 1.0, 1.0])).unwrap());
        assert_eq!(receipt["status"], json!("failed"));
        assert_eq!(
            receipt["error"]["code"],
            json!("VIEWPORT_GESTURE_INACTIVE")
        );

        let pure = step(
            &GestureState::Idle,
            &GestureInput::Preview {
                gesture_id: uuid(GESTURE),
                object_id: uuid(OBJECT),
                local_trs: baseline(),
            },
        );
        assert_eq!(
            pure.outcome,
            GestureOutcome::Failed(gesture_inactive("当前没有匹配的活跃手势"))
        );
    }

    #[test]
    fn step_rejects_second_begin_and_repeated_end() {
        let idle = GestureState::Idle;
        let first = step(
            &idle,
            &GestureInput::Begin {
                gesture_id: uuid(GESTURE),
                object_id: uuid(OBJECT),
                handle: Handle::TranslateX,
                frame_seq: 10,
                baseline: baseline(),
            },
        );
        assert_eq!(
            first.outcome,
            GestureOutcome::Captured {
                handle: Handle::TranslateX,
                anchor_frame_seq: 10,
            }
        );
        let second = step(
            &first.state,
            &GestureInput::Begin {
                gesture_id: uuid(REQUEST),
                object_id: uuid(OBJECT),
                handle: Handle::TranslateY,
                frame_seq: 11,
                baseline: baseline(),
            },
        );
        assert_eq!(
            second.outcome,
            GestureOutcome::Failed(gesture_busy())
        );
        assert_eq!(second.state, first.state);

        let ended = step(
            &first.state,
            &GestureInput::End {
                gesture_id: uuid(GESTURE),
                object_id: uuid(OBJECT),
                local_trs: baseline(),
            },
        );
        assert_eq!(ended.outcome, GestureOutcome::NoChange);
        assert_eq!(ended.state, GestureState::Idle);
        let repeated = step(
            &ended.state,
            &GestureInput::End {
                gesture_id: uuid(GESTURE),
                object_id: uuid(OBJECT),
                local_trs: baseline(),
            },
        );
        assert!(matches!(repeated.outcome, GestureOutcome::Failed(_)));
    }

    #[test]
    fn gesture_cancel_closes_gesture() {
        let mut state = protocol();
        state.set_frame(100);
        assert!(matches!(
            state.admit(&begin_json(1, 100)),
            Ok(Dispatch::Begin(_))
        ));
        state.complete_begin(&baseline()).unwrap();
        let receipt = receipt_of(state.admit(&cancel_json(2, "user")).unwrap());
        assert_eq!(receipt["status"], json!("cancelled"));
        assert_eq!(receipt["reason"], json!("user"));

        let idle_cancel = receipt_of(state.admit(&cancel_json(3, "blur")).unwrap());
        assert_eq!(idle_cancel["status"], json!("cancelled"));

        let after = receipt_of(
            state
                .admit(&preview_json(4, 100, [1.0, 1.0, 1.0]))
                .unwrap(),
        );
        assert_eq!(
            after["error"]["code"],
            json!("VIEWPORT_GESTURE_INACTIVE")
        );
    }

    #[test]
    fn local_trs_validation() {
        assert!(baseline().validate().is_ok());

        let zero_quaternion = LocalTrs {
            r: [0.0; 4],
            ..baseline()
        };
        assert_eq!(
            zero_quaternion.validate().err().map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_TRANSFORM)
        );

        let big_component = LocalTrs {
            r: [1.5, 0.0, 0.0, 0.0],
            ..baseline()
        };
        assert!(big_component.validate().is_err());

        let zero_scale = LocalTrs {
            s: [0.0, 1.0, 1.0],
            ..baseline()
        };
        assert!(zero_scale.validate().is_err());

        let huge_scale = LocalTrs {
            s: [101.0, 1.0, 1.0],
            ..baseline()
        };
        assert!(huge_scale.validate().is_err());

        let far_translation = LocalTrs {
            t: [2_000_000.0, 0.0, 0.0],
            ..baseline()
        };
        assert!(far_translation.validate().is_err());

        let nan_translation = LocalTrs {
            t: [f64::NAN, 0.0, 0.0],
            ..baseline()
        };
        assert!(nan_translation.validate().is_err());

        let infinite_translation = LocalTrs {
            t: [f64::INFINITY, 0.0, 0.0],
            ..baseline()
        };
        assert!(infinite_translation.validate().is_err());
    }

    #[test]
    fn gesture_preview_invalid_transform_keeps_active() {
        let mut state = protocol();
        state.set_frame(100);
        assert!(matches!(
            state.admit(&begin_json(1, 100)),
            Ok(Dispatch::Begin(_))
        ));
        state.complete_begin(&baseline()).unwrap();
        let bad = receipt_of(
            state
                .admit(&preview_json_trs(
                    2,
                    100,
                    json!({"t": [1.0, 0.0, 0.0], "r": [0.0, 0.0, 0.0, 1.0], "s": [0.0, 1.0, 1.0]}),
                ))
                .unwrap(),
        );
        assert_eq!(bad["status"], json!("failed"));
        assert_eq!(bad["error"]["code"], json!("VIEWPORT_INVALID_TRANSFORM"));

        // 状态保持活跃：合法 end 仍能走提交流程。
        assert!(matches!(
            state.admit(&end_json(3, 100, [1.0, 0.0, 0.0])),
            Ok(Dispatch::End(_))
        ));
    }

    #[test]
    fn translate_freezes_rotation_and_scale() {
        let frozen = LocalTrs {
            t: [1.0, 2.0, 3.0],
            r: [0.0, 0.6, 0.8, 0.0],
            s: [2.0, 2.0, 2.0],
        };
        let mut state = protocol();
        state.set_frame(100);
        assert!(matches!(
            state.admit(&begin_json(1, 100)),
            Ok(Dispatch::Begin(_))
        ));
        state.complete_begin(&frozen).unwrap();

        let previewed = receipt_of(
            state
                .admit(&preview_json_trs(
                    2,
                    100,
                    json!({"t": [9.0, 9.0, 9.0], "r": [1.0, 0.0, 0.0, 0.0], "s": [3.0, 3.0, 3.0]}),
                ))
                .unwrap(),
        );
        assert_eq!(previewed["localTrs"]["t"], json!([9.0, 9.0, 9.0]));
        assert_eq!(previewed["localTrs"]["r"], json!([0.0, 0.6, 0.8, 0.0]));
        assert_eq!(previewed["localTrs"]["s"], json!([2.0, 2.0, 2.0]));

        let Dispatch::End(end) = state.admit(&end_json(3, 100, [5.0, 5.0, 5.0])).unwrap() else {
            panic!("end 应当转交宿主提交");
        };
        assert_eq!(end.target.t, [5.0, 5.0, 5.0]);
        assert_eq!(end.target.r, frozen.r);
        assert_eq!(end.target.s, frozen.s);
    }

    #[test]
    fn receipt_json_round_trips() {
        let committed = committed_receipt(3, 100);
        let json = committed.to_json();
        assert_eq!(Receipt::from_json(&json).unwrap(), committed);
        assert_eq!(Receipt::from_json(&json).unwrap().status_text(), "committed");

        let unknown = Receipt::end_commit_unknown(
            &session(),
            4,
            100,
            uuid(GESTURE),
            uuid(OBJECT),
            None,
            ViewportError::new(ErrorCode::VIEWPORT_COMMIT_UNKNOWN),
        );
        let unknown_json = unknown.to_json();
        assert_eq!(unknown_json["requestId"], Value::Null);
        assert!(matches!(
            Receipt::from_json(&unknown_json),
            Ok(Receipt::EndCommitUnknown(_))
        ));

        let mut extra_field = json;
        extra_field["extra"] = json!(1);
        assert_eq!(
            Receipt::from_json(&extra_field).err().map(|e| e.code),
            Some(ErrorCode::VIEWPORT_INVALID_MESSAGE)
        );

        let mut bad_pair = pick_json(1, 4);
        bad_pair["status"] = json!("captured");
        assert!(Receipt::from_json(&bad_pair).is_err());

        assert!(Receipt::from_json(&json!({"kind": "pick"})).is_err());
    }

    #[test]
    fn complete_begin_without_pending_fails() {
        let mut state = protocol();
        assert!(state.complete_begin(&baseline()).is_err());
    }

    #[test]
    fn begin_generation_resets_sequence_and_cache() {
        let mut state = protocol();
        assert!(matches!(
            state.admit(&cancel_json(1, "user")),
            Ok(Dispatch::Receipt(_))
        ));
        state.begin_generation(8);
        assert_eq!(state.generation(), 8);
        assert_eq!(state.next_seq(), 1);

        // 旧代次命令被拒绝。
        assert_error_code(
            state.admit(&cancel_json(2, "user")),
            ErrorCode::VIEWPORT_STALE_GENERATION,
        );

        // 新代次从 seq 1 重新开始，缓存已清空。
        let mut raw = cancel_json(1, "user");
        raw["viewportGeneration"] = json!("8");
        assert!(matches!(state.admit(&raw), Ok(Dispatch::Receipt(_))));
        assert!(matches!(state.admit(&raw), Ok(Dispatch::Replayed(_))));
    }

    #[test]
    fn error_code_metadata() {
        assert_eq!(
            ErrorCode::VIEWPORT_STALE_FRAME.as_str(),
            "VIEWPORT_STALE_FRAME"
        );
        assert_eq!(
            ErrorCode::VIEWPORT_STALE_FRAME.message_key(),
            "viewport.error.stale_frame"
        );
        assert!(ErrorCode::VIEWPORT_STALE_FRAME.default_retryable());
        assert!(!ErrorCode::VIEWPORT_GESTURE_BUSY.default_retryable());
    }
}
