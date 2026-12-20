//! Android OpenCode 生产模型计划与授权的纯数据合同（android-opencode-model-turn.1）。
//! 依据冻结合同 architecture/full-local-v1/packages/android-opencode-model-turn.1/host.schema.json
//! 的 PlanPreimage/Authorization 及其嵌套定义手写；不 include schema 原文、不读 architecture
//! 路径，形状约束由强类型 serde（camelCase + deny_unknown_fields）加显式校验承担。
//! 本文件只做纯数据：无 Binder/JNI、无网络、无 SQLite、无文件与时钟副作用。当前时间一律由
//! 调用方传入 ensure_not_expired，绝不写入任何哈希；不发起模型调用，不伪造授权来源或模型结果。
//! planHash 对整个 PlanPreimage 的 canonical JSON 原字节求 sha256，复用 android_store_binder::encode
//! 与 job_store::digest；调用输入的字节另由 validate_input 核对 inputHash。
//! 需在父模块注册后参与编译（本文件不改父模块），与 android_turn_broker_wire 同一门槛：
//!   #[cfg(any(target_os = "android", test))]
//!   #[path = "opencode_session/android_host_plan.rs"]
//!   pub mod android_host_plan;

use super::{Result, android_wire as wire};
use crate::job_store::digest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// JSON 安全整数上界（schema 对 profileRevision/expiresAtUnixMs 的 maximum）。
const SAFE_INT_MAX: i64 = 9_007_199_254_740_991;
/// PlanPreimage 的 schema 冻结常量。
pub const PLAN_SCHEMA: &str = "gg-android-opencode-turn-plan/1";
/// Authorization 的 schema 冻结常量。
pub const AUTHORIZATION_SCHEMA: &str = "gg-android-opencode-turn-authorization/1";

/// Endpoint.protocol 冻结枚举：schema 只放行 chat_completions。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostProtocol {
    #[serde(rename = "chat_completions")]
    ChatCompletions,
}

/// Endpoint.egress 枚举：本机自有或外部出口。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostEgress {
    #[serde(rename = "owned_local")]
    OwnedLocal,
    #[serde(rename = "external")]
    External,
}

/// Limit.payer 枚举：自管费用或提供方账户代付。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostPayer {
    #[serde(rename = "self_managed")]
    SelfManaged,
    #[serde(rename = "provider_account")]
    ProviderAccount,
}

/// schema $defs/Binding：计划绑定的存储槽身份。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostBinding {
    pub local_principal_id: String,
    pub project_id: String,
    pub service_store_id: String,
    pub component_id: String,
    pub generation: String,
    pub runtime_build: String,
}

/// schema $defs/Endpoint：本次调用的端点身份；credentialVersion 为 Counter 或 null。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostEndpoint {
    pub endpoint_profile_id: String,
    pub endpoint_revision: String,
    pub endpoint_hash: String,
    pub provider_id: String,
    pub model_id: String,
    pub protocol: HostProtocol,
    pub egress: HostEgress,
    pub credential_version: Option<String>,
}

/// schema $defs/ApprovedContext：已批准上下文的摘要集合，skillVersions 至多 100 项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApprovedContext {
    pub snapshot_hash: String,
    pub context_hash: String,
    pub schema_catalog_hash: String,
    pub skill_versions: Vec<String>,
    pub egress_scope_hash: String,
    pub proposal_schema_hash: String,
}

/// schema $defs/Limit：单次调用限额。maxCalls 冻结为 1；token/时限按 schema 上下界。
/// pricingVersion/currency/maxMinorUnits 按 schema 可空；provider_account 的价格闭合
/// 是授权绑定期的跨字段约束，由 HostAuthorization::authorization_for 承担。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostLimit {
    pub max_calls: u32,
    pub max_input_tokens: u32,
    pub max_output_tokens: u32,
    pub timeout_ms: u32,
    pub pricing_version: Option<String>,
    pub currency: Option<String>,
    pub max_minor_units: Option<String>,
    pub payer: HostPayer,
}

/// schema $defs/PlanPreimage：生产模型计划预像。planHash 由 plan_hash() 对其
/// canonical JSON 原字节计算；allowedTools 冻结为空数组。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostPlan {
    pub schema: String,
    pub plan_id: String,
    pub binding: HostBinding,
    pub branch_id: String,
    pub local_session_id: String,
    pub upstream_session_id: String,
    pub profile_revision: i64,
    pub model_profile_id: String,
    pub model_profile_hash: String,
    pub endpoint: HostEndpoint,
    pub context: ApprovedContext,
    pub prompt_hash: String,
    pub input_hash: String,
    pub allowed_tools: Vec<String>,
    pub limit: HostLimit,
    pub expires_at_unix_ms: i64,
}

/// schema $defs/Authorization：授权凭据。planHash 必须与计划预像的 canonical 摘要一致，
/// 授权截止不得晚于计划截止；本结构不产生授权，只核对调用方交来的数据。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostAuthorization {
    pub schema: String,
    pub authorization_receipt_id: String,
    pub plan_id: String,
    pub plan_hash: String,
    pub local_principal_id: String,
    pub egress_scope_hash: String,
    pub limit: HostLimit,
    pub expires_at_unix_ms: i64,
}

impl HostLimit {
    fn validate(&self) -> Result<()> {
        if self.max_calls != 1
            || !(1..=131_072).contains(&self.max_input_tokens)
            || !(1..=8_192).contains(&self.max_output_tokens)
            || !(1..=300_000).contains(&self.timeout_ms)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        if let Some(text) = &self.pricing_version {
            if text.is_empty() || text.len() > 128 {
                return Err(wire::INVALID_REQUEST.into());
            }
        }
        if let Some(text) = &self.currency {
            // schema：^[A-Z]{3}$。
            if text.len() != 3 || !text.bytes().all(|byte| byte.is_ascii_uppercase()) {
                return Err(wire::INVALID_REQUEST.into());
            }
        }
        if let Some(text) = &self.max_minor_units {
            if !counter_text(text) {
                return Err(wire::INVALID_REQUEST.into());
            }
        }
        Ok(())
    }

    /// provider_account 必须同时携带三项价格材料；self_managed 允许整组为空。
    fn pricing_complete(&self) -> bool {
        match self.payer {
            HostPayer::SelfManaged => true,
            HostPayer::ProviderAccount => {
                self.pricing_version.is_some()
                    && self.currency.is_some()
                    && self.max_minor_units.is_some()
            }
        }
    }
}

impl HostBinding {
    fn validate(&self) -> Result<()> {
        if !uuid_v4(&self.local_principal_id)
            || !uuid_v4(&self.project_id)
            || !uuid_v4(&self.service_store_id)
            || !bounded_text(&self.component_id, 128)
            || !bounded_text(&self.generation, 248)
            || !bounded_text(&self.runtime_build, 128)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(())
    }
}

impl HostEndpoint {
    fn validate(&self) -> Result<()> {
        if !uuid_v4(&self.endpoint_profile_id)
            || !counter_text(&self.endpoint_revision)
            || !sha_text(&self.endpoint_hash)
            || !bounded_text(&self.provider_id, 128)
            || !bounded_text(&self.model_id, 256)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        if self
            .credential_version
            .as_deref()
            .is_some_and(|text| !counter_text(text))
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(())
    }
}

impl ApprovedContext {
    fn validate(&self) -> Result<()> {
        if !sha_text(&self.snapshot_hash)
            || !sha_text(&self.context_hash)
            || !sha_text(&self.schema_catalog_hash)
            || !sha_text(&self.egress_scope_hash)
            || !sha_text(&self.proposal_schema_hash)
            || self.skill_versions.len() > 100
            || self.skill_versions.iter().any(|text| !sha_text(text))
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(())
    }
}

impl HostPlan {
    /// 从已解析的 JSON Value 严格解析计划：未知/缺失字段由 serde 拒绝，
    /// 常量、UUIDv4、摘要、会话 ID、限额与安全整数范围在此逐项闭合。
    pub fn from_value(value: Value) -> Result<Self> {
        let plan: Self = serde_json::from_value(value).map_err(|_| wire::INVALID_REQUEST.to_owned())?;
        plan.validate()?;
        Ok(plan)
    }

    /// 序列化为 JSON Value；只吐出通过全部校验的计划。
    pub fn to_value(&self) -> Result<Value> {
        self.validate()?;
        serde_json::to_value(self).map_err(|_| wire::INVALID_REQUEST.to_owned())
    }

    /// planHash：对整个 PlanPreimage 的 canonical JSON（对象键 ASCII 升序）原字节求 sha256。
    /// 只依赖计划内容本身；当前时间与调用环境不参与。
    pub fn plan_hash(&self) -> Result<String> {
        let value = self.to_value()?;
        let bytes = super::android_store_binder::encode(&value)?;
        Ok(digest(&bytes))
    }

    /// 核对调用输入字节与计划承诺的 inputHash 一致；不一致按载荷身份不符拒绝。
    pub fn validate_input(&self, raw: &[u8]) -> Result<()> {
        if !sha_text(&self.input_hash) {
            return Err(wire::INVALID_REQUEST.into());
        }
        if digest(raw) == self.input_hash {
            Ok(())
        } else {
            Err(wire::IDENTITY_MISMATCH.into())
        }
    }

    /// 调用时刻必须早于计划截止；now 由调用方传入，本结构不读时钟、不修改任何状态。
    pub fn ensure_not_expired(&self, now_unix_ms: i64) -> Result<()> {
        if now_unix_ms >= self.expires_at_unix_ms {
            Err(wire::SCOPE_MISMATCH.into())
        } else {
            Ok(())
        }
    }

    fn validate(&self) -> Result<()> {
        if self.schema != PLAN_SCHEMA {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        if !uuid_v4(&self.plan_id)
            || !uuid_v4(&self.branch_id)
            || !uuid_v4(&self.local_session_id)
            || !uuid_v4(&self.model_profile_id)
            || !session_text(&self.upstream_session_id)
            || !sha_text(&self.model_profile_hash)
            || !sha_text(&self.prompt_hash)
            || !sha_text(&self.input_hash)
            || !(0..=SAFE_INT_MAX).contains(&self.profile_revision)
            || !(1..=SAFE_INT_MAX).contains(&self.expires_at_unix_ms)
            || !self.allowed_tools.is_empty()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.binding.validate()?;
        self.endpoint.validate()?;
        self.context.validate()?;
        self.limit.validate()
    }
}

impl HostAuthorization {
    /// 从已解析的 JSON Value 严格解析授权，规则与 HostPlan::from_value 一致。
    pub fn from_value(value: Value) -> Result<Self> {
        let authorization: Self =
            serde_json::from_value(value).map_err(|_| wire::INVALID_REQUEST.to_owned())?;
        authorization.validate()?;
        Ok(authorization)
    }

    /// 序列化为 JSON Value；只吐出通过全部校验的授权。
    pub fn to_value(&self) -> Result<Value> {
        self.validate()?;
        serde_json::to_value(self).map_err(|_| wire::INVALID_REQUEST.to_owned())
    }

    /// 绑定授权到具体计划：planId、planHash（对计划预像现算）、主体、出口范围与限额
    /// 逐项一致；授权截止不得晚于计划截止；provider_account 必须价格闭合。
    /// 本方法只做核对，不产生、不存储、不延长任何授权。
    pub fn authorization_for(&self, plan: &HostPlan) -> Result<()> {
        self.validate()?;
        plan.validate()?;
        // 声明的 planHash 与计划预像的 canonical 摘要不符即计划身份被伪造。
        let plan_hash = plan.plan_hash()?;
        if self.plan_id != plan.plan_id || self.plan_hash != plan_hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        if self.local_principal_id != plan.binding.local_principal_id {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        if self.egress_scope_hash != plan.context.egress_scope_hash || self.limit != plan.limit {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        // 授权窗口不得越出计划窗口；短于计划窗口是允许的。
        if self.expires_at_unix_ms > plan.expires_at_unix_ms {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        if !self.limit.pricing_complete() {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(())
    }

    /// 调用时刻必须早于授权截止；now 由调用方传入，不进入任何哈希。
    pub fn ensure_not_expired(&self, now_unix_ms: i64) -> Result<()> {
        if now_unix_ms >= self.expires_at_unix_ms {
            Err(wire::SCOPE_MISMATCH.into())
        } else {
            Ok(())
        }
    }

    fn validate(&self) -> Result<()> {
        if self.schema != AUTHORIZATION_SCHEMA {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        if !uuid_v4(&self.authorization_receipt_id)
            || !uuid_v4(&self.plan_id)
            || !uuid_v4(&self.local_principal_id)
            || !sha_text(&self.plan_hash)
            || !sha_text(&self.egress_scope_hash)
            || !(1..=SAFE_INT_MAX).contains(&self.expires_at_unix_ms)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.limit.validate()
    }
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

/// 合同 Counter：^(0|[1-9][0-9]{0,18})$，无前导零、至多 19 位。
fn counter_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 19
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
}

/// 合同 Session：^ses[A-Za-z0-9_-]{1,125}$，总长 4..=128。
fn session_text(value: &str) -> bool {
    value.len() >= 4
        && value.len() <= 128
        && value.starts_with("ses")
        && value
            .bytes()
            .skip(3)
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// 普通文本字段：非空且字节长不超上界（schema 只约束长度）。
fn bounded_text(value: &str, maximum: usize) -> bool {
    // JSON Schema 的 maxLength 按 Unicode 码点计数。
    !value.is_empty() && value.chars().count() <= maximum
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PRINCIPAL: &str = "44444444-4444-4444-8444-444444444444";
    const OTHER_PRINCIPAL: &str = "d0d0d0d0-d0d0-4d0d-8d0d-d0d0d0d0d0d0";
    const PROJECT: &str = "55555555-5555-4555-8555-555555555555";
    const STORE: &str = "66666666-6666-4666-8666-666666666666";
    const BRANCH: &str = "77777777-7777-4777-8777-777777777777";
    const LOCAL_SESSION: &str = "88888888-8888-4888-9888-888888888888";
    const PLAN_ID: &str = "99999999-9999-4999-8999-999999999999";
    const OTHER_PLAN_ID: &str = "e1e1e1e1-e1e1-4e1e-8e1e-e1e1e1e1e1e1";
    const MODEL_PROFILE: &str = "a1a11111-1111-4111-8111-111111111111";
    const ENDPOINT_PROFILE: &str = "b2b22222-2222-4222-9222-222222222222";
    const RECEIPT: &str = "c3c33333-3333-4333-a333-333333333333";
    const UPSTREAM: &str = "ses_unit1";
    const EXPIRES: i64 = 1_800_000_000_000;
    const INPUT_BYTES: &[u8] = b"turn-input-bytes";

    /// 测试夹具：同一十六进制字符填充的合法摘要（sha256: + 64 个小写 hex），避免手抄 64 位出错。
    fn digest_of(hex_char: char) -> String {
        let text: String = std::iter::repeat(hex_char).take(64).collect();
        format!("sha256:{text}")
    }

    fn limit_value(payer: &str, priced: bool) -> Value {
        json!({
            "maxCalls": 1, "maxInputTokens": 4096, "maxOutputTokens": 512, "timeoutMs": 60000,
            "pricingVersion": if priced { json!("list-2026-01") } else { Value::Null },
            "currency": if priced { json!("USD") } else { Value::Null },
            "maxMinorUnits": if priced { json!("1500") } else { Value::Null },
            "payer": payer,
        })
    }

    fn plan_value() -> Value {
        json!({
            "schema": PLAN_SCHEMA,
            "planId": PLAN_ID,
            "binding": {
                "localPrincipalId": PRINCIPAL, "projectId": PROJECT, "serviceStoreId": STORE,
                "componentId": "opencode-offline.1", "generation": "generation-1",
                "runtimeBuild": "build-1",
            },
            "branchId": BRANCH,
            "localSessionId": LOCAL_SESSION,
            "upstreamSessionId": UPSTREAM,
            "profileRevision": 3,
            "modelProfileId": MODEL_PROFILE,
            "modelProfileHash": digest_of('a'),
            "endpoint": {
                "endpointProfileId": ENDPOINT_PROFILE, "endpointRevision": "7",
                "endpointHash": digest_of('b'), "providerId": "provider-one", "modelId": "model-one",
                "protocol": "chat_completions", "egress": "external", "credentialVersion": "3",
            },
            "context": {
                "snapshotHash": digest_of('c'), "contextHash": digest_of('d'),
                "schemaCatalogHash": digest_of('e'),
                "skillVersions": [digest_of('f')], "egressScopeHash": digest_of('1'),
                "proposalSchemaHash": digest_of('2'),
            },
            "promptHash": digest_of('3'),
            "inputHash": digest_of('4'),
            "allowedTools": [],
            "limit": limit_value("provider_account", true),
            "expiresAtUnixMs": EXPIRES,
        })
    }

    /// 同一计划、键序不同：canonical 摘要必须不变。
    fn reordered_plan_value() -> Value {
        json!({
            "expiresAtUnixMs": EXPIRES,
            "limit": limit_value("provider_account", true),
            "allowedTools": [],
            "inputHash": digest_of('4'),
            "promptHash": digest_of('3'),
            "context": {
                "proposalSchemaHash": digest_of('2'), "egressScopeHash": digest_of('1'),
                "skillVersions": [digest_of('f')], "schemaCatalogHash": digest_of('e'),
                "contextHash": digest_of('d'), "snapshotHash": digest_of('c'),
            },
            "endpoint": {
                "credentialVersion": "3", "egress": "external",
                "protocol": "chat_completions", "modelId": "model-one",
                "providerId": "provider-one", "endpointHash": digest_of('b'),
                "endpointRevision": "7", "endpointProfileId": ENDPOINT_PROFILE,
            },
            "modelProfileHash": digest_of('a'),
            "modelProfileId": MODEL_PROFILE,
            "profileRevision": 3,
            "upstreamSessionId": UPSTREAM,
            "localSessionId": LOCAL_SESSION,
            "branchId": BRANCH,
            "binding": {
                "runtimeBuild": "build-1", "generation": "generation-1",
                "componentId": "opencode-offline.1", "serviceStoreId": STORE,
                "projectId": PROJECT, "localPrincipalId": PRINCIPAL,
            },
            "planId": PLAN_ID,
            "schema": PLAN_SCHEMA,
        })
    }

    fn authorization_value(plan_hash: &str) -> Value {
        json!({
            "schema": AUTHORIZATION_SCHEMA,
            "authorizationReceiptId": RECEIPT,
            "planId": PLAN_ID,
            "planHash": plan_hash,
            "localPrincipalId": PRINCIPAL,
            "egressScopeHash": digest_of('1'),
            "limit": limit_value("provider_account", true),
            "expiresAtUnixMs": EXPIRES,
        })
    }

    fn mutated(base: &Value, change: impl FnOnce(&mut Value)) -> Value {
        let mut value = base.clone();
        change(&mut value);
        value
    }

    fn valid_plan() -> HostPlan {
        HostPlan::from_value(plan_value()).unwrap()
    }

    fn valid_authorization_for(plan: &HostPlan) -> HostAuthorization {
        // 授权夹具必须从当前计划复制限额与作用域，避免把夹具不一致误当生产约束。
        let mut raw = authorization_value(&plan.plan_hash().unwrap());
        raw["planId"] = json!(plan.plan_id);
        raw["localPrincipalId"] = json!(plan.binding.local_principal_id);
        raw["egressScopeHash"] = json!(plan.context.egress_scope_hash);
        raw["limit"] = serde_json::to_value(&plan.limit).unwrap();
        raw["expiresAtUnixMs"] = json!(plan.expires_at_unix_ms);
        HostAuthorization::from_value(raw).unwrap()
    }

    #[test]
    fn plan_hash_is_canonical_and_stable() {
        let plan = valid_plan();
        let reordered = HostPlan::from_value(reordered_plan_value()).unwrap();
        assert_eq!(plan, reordered);
        assert_eq!(plan.plan_hash().unwrap(), reordered.plan_hash().unwrap());
        assert_eq!(plan.plan_hash().unwrap(), plan.plan_hash().unwrap());
        // canonical 编码按对象键 ASCII 升序：顶层首键必为 allowedTools。
        let bytes = crate::opencode_session::android_store_binder::encode(&plan.to_value().unwrap())
            .unwrap();
        assert!(bytes.starts_with(br#"{"allowedTools":"#));
        // 任一字段变化都会改变 planHash。
        let altered = mutated(&plan_value(), |value| {
            value["profileRevision"] = json!(4);
        });
        assert_ne!(
            plan.plan_hash().unwrap(),
            HostPlan::from_value(altered).unwrap().plan_hash().unwrap()
        );
        assert!(sha_text(&plan.plan_hash().unwrap()));
    }

    #[test]
    fn from_value_rejects_missing_and_unknown_fields() {
        for name in [
            "schema",
            "planId",
            "binding",
            "branchId",
            "localSessionId",
            "upstreamSessionId",
            "profileRevision",
            "modelProfileId",
            "modelProfileHash",
            "endpoint",
            "context",
            "promptHash",
            "inputHash",
            "allowedTools",
            "limit",
            "expiresAtUnixMs",
        ] {
            let raw = mutated(&plan_value(), |value| {
                value.as_object_mut().unwrap().remove(name);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        let raw = mutated(&plan_value(), |value| {
            value
                .as_object_mut()
                .unwrap()
                .insert("extra".into(), Value::Null);
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        let raw = mutated(&plan_value(), |value| {
            value["limit"]
                .as_object_mut()
                .unwrap()
                .insert("surplus".into(), Value::Null);
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        let plan = valid_plan();
        for name in [
            "schema",
            "authorizationReceiptId",
            "planId",
            "planHash",
            "localPrincipalId",
            "egressScopeHash",
            "limit",
            "expiresAtUnixMs",
        ] {
            let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
                value.as_object_mut().unwrap().remove(name);
            });
            assert_eq!(
                HostAuthorization::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value
                .as_object_mut()
                .unwrap()
                .insert("extra".into(), Value::Null);
        });
        assert_eq!(
            HostAuthorization::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
    }

    #[test]
    fn from_value_rejects_bad_uuid_hash_and_text_formats() {
        // UUID：非 canonical 大写、版本位非 4、变体位非法均拒绝。
        for bad in [
            "99999999-9999-4999-8999-99999999999A",
            "99999999-9999-1999-8999-999999999999",
            "99999999-9999-4999-c999-999999999999",
            "not-a-uuid",
        ] {
            let raw = mutated(&plan_value(), |value| {
                value["planId"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        // 摘要：缺前缀、大小写混用、长度不足均拒绝。
        let raw = mutated(&plan_value(), |value| {
            value["inputHash"] = json!(digest_of('4').strip_prefix("sha256:").unwrap());
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        let raw = mutated(&plan_value(), |value| {
            value["modelProfileHash"] = json!(digest_of('a').to_uppercase().replacen("SHA256:", "sha256:", 1));
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        let raw = mutated(&plan_value(), |value| {
            value["promptHash"] = json!("sha256:3333");
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // 上游会话 ID 不符 ses 前缀、字符集或长度上界。
        let too_long = format!("ses{}", "a".repeat(126));
        for bad in ["srx_unit1", "ses", "ses_坏字符", too_long.as_str()] {
            let raw = mutated(&plan_value(), |value| {
                value["upstreamSessionId"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        // Counter：前导零拒绝。
        let raw = mutated(&plan_value(), |value| {
            value["endpoint"]["endpointRevision"] = json!("007");
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // currency 必须 ^[A-Z]{3}$。
        let raw = mutated(&plan_value(), |value| {
            value["limit"]["currency"] = json!("usd");
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // skillVersions 至多 100 项且每项为摘要。
        let raw = mutated(&plan_value(), |value| {
            let overflow: Vec<String> = std::iter::repeat(digest_of('f')).take(101).collect();
            value["context"]["skillVersions"] = json!(overflow);
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
        // schema 冻结常量不符按身份不符拒绝。
        let raw = mutated(&plan_value(), |value| {
            value["schema"] = json!("gg-android-opencode-turn-plan/2");
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
        let raw = mutated(
            &authorization_value(&valid_plan().plan_hash().unwrap()),
            |value| {
                value["schema"] = json!("gg-android-opencode-turn-authorization/2");
            },
        );
        assert_eq!(
            HostAuthorization::from_value(raw).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
    }

    #[test]
    fn from_value_rejects_non_empty_allowed_tools() {
        let raw = mutated(&plan_value(), |value| {
            value["allowedTools"] = json!(["read_file"]);
        });
        assert_eq!(
            HostPlan::from_value(raw).unwrap_err(),
            wire::INVALID_REQUEST
        );
    }

    #[test]
    fn from_value_rejects_max_calls_other_than_one() {
        for bad in [0u32, 2, 64] {
            let raw = mutated(&plan_value(), |value| {
                value["limit"]["maxCalls"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
    }

    #[test]
    fn from_value_rejects_out_of_range_numbers() {
        for bad in [0u32, 131_073] {
            let raw = mutated(&plan_value(), |value| {
                value["limit"]["maxInputTokens"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        for bad in [0u32, 8_193] {
            let raw = mutated(&plan_value(), |value| {
                value["limit"]["maxOutputTokens"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        for bad in [0u32, 300_001] {
            let raw = mutated(&plan_value(), |value| {
                value["limit"]["timeoutMs"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        // profileRevision/expiresAt 是非负安全整数；越上界、负数、零点拒绝。
        for bad in [-1i64, SAFE_INT_MAX + 1] {
            let raw = mutated(&plan_value(), |value| {
                value["profileRevision"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
        for bad in [0i64, SAFE_INT_MAX + 1] {
            let raw = mutated(&plan_value(), |value| {
                value["expiresAtUnixMs"] = json!(bad);
            });
            assert_eq!(
                HostPlan::from_value(raw).unwrap_err(),
                wire::INVALID_REQUEST
            );
        }
    }

    #[test]
    fn validate_input_checks_committed_digest() {
        let plan = HostPlan::from_value(mutated(&plan_value(), |value| {
            value["inputHash"] = json!(digest(INPUT_BYTES));
        }))
        .unwrap();
        assert_eq!(plan.validate_input(INPUT_BYTES), Ok(()));
        assert_eq!(
            plan.validate_input(b"other-bytes"),
            Err(wire::IDENTITY_MISMATCH.to_owned())
        );
        // 存量 inputHash 形状非法时按报文缺陷拒绝，不进入比较。
        let forged = HostPlan {
            input_hash: "sha256:short".into(),
            ..valid_plan()
        };
        assert_eq!(
            forged.validate_input(INPUT_BYTES),
            Err(wire::INVALID_REQUEST.to_owned())
        );
    }

    #[test]
    fn authorization_for_rejects_wrong_plan_identity() {
        let plan = valid_plan();
        // planId 与授权不一致。
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["planId"] = json!(OTHER_PLAN_ID);
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::IDENTITY_MISMATCH.to_owned())
        );
        // planHash 与计划预像现算摘要不一致（伪造计划身份）。
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["planHash"] = json!(digest_of('5'));
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::IDENTITY_MISMATCH.to_owned())
        );
    }

    #[test]
    fn authorization_for_rejects_wrong_principal() {
        let plan = valid_plan();
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["localPrincipalId"] = json!(OTHER_PRINCIPAL);
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::IDENTITY_MISMATCH.to_owned())
        );
    }

    #[test]
    fn authorization_for_rejects_wrong_scope_or_limit() {
        let plan = valid_plan();
        // 出口范围摘要不一致。
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["egressScopeHash"] = json!(digest_of('5'));
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::SCOPE_MISMATCH.to_owned())
        );
        // 限额不一致（只改授权一侧）。
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["limit"]["maxInputTokens"] = json!(2048);
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::SCOPE_MISMATCH.to_owned())
        );
    }

    #[test]
    fn authorization_deadline_must_not_exceed_plan_deadline() {
        let plan = valid_plan();
        // 授权截止晚于计划截止：拒绝。
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["expiresAtUnixMs"] = json!(EXPIRES + 1);
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::SCOPE_MISMATCH.to_owned())
        );
        // 授权截止不晚于计划截止（相等或更短）：允许。
        let raw = mutated(&authorization_value(&plan.plan_hash().unwrap()), |value| {
            value["expiresAtUnixMs"] = json!(EXPIRES - 1);
        });
        let authorization = HostAuthorization::from_value(raw).unwrap();
        assert_eq!(authorization.authorization_for(&plan), Ok(()));
        let authorization = valid_authorization_for(&plan);
        assert_eq!(authorization.authorization_for(&plan), Ok(()));
    }

    #[test]
    fn ensure_not_expired_uses_caller_time_only() {
        let plan = valid_plan();
        let authorization = valid_authorization_for(&plan);
        assert_eq!(plan.ensure_not_expired(EXPIRES - 1), Ok(()));
        assert_eq!(
            plan.ensure_not_expired(EXPIRES),
            Err(wire::SCOPE_MISMATCH.to_owned())
        );
        assert_eq!(authorization.ensure_not_expired(EXPIRES - 1), Ok(()));
        assert_eq!(
            authorization.ensure_not_expired(EXPIRES),
            Err(wire::SCOPE_MISMATCH.to_owned())
        );
        // 时间判断是纯入参比较：哈希与结构不变。
        let before = plan.plan_hash().unwrap();
        let _ = plan.ensure_not_expired(EXPIRES);
        assert_eq!(plan.plan_hash().unwrap(), before);
    }

    #[test]
    fn provider_account_requires_complete_pricing() {
        // 计划与授权同侧改价：限额仍一致，价格闭合检查才会被触达。
        let raw = mutated(&plan_value(), |value| {
            value["limit"] = limit_value("provider_account", false);
        });
        let plan = HostPlan::from_value(raw).unwrap();
        let authorization = valid_authorization_for(&plan);
        assert_eq!(
            authorization.authorization_for(&plan),
            Err(wire::INVALID_REQUEST.to_owned())
        );
        // 任一价格材料缺失同样拒绝。
        for drop in ["pricingVersion", "currency", "maxMinorUnits"] {
            let raw = mutated(&plan_value(), |value| {
                value["limit"][drop] = Value::Null;
            });
            let plan = HostPlan::from_value(raw).unwrap();
            let authorization = valid_authorization_for(&plan);
            assert_eq!(
                authorization.authorization_for(&plan),
                Err(wire::INVALID_REQUEST.to_owned())
            );
        }
    }

    #[test]
    fn self_managed_allows_null_pricing_and_full_flow() {
        let raw = mutated(&plan_value(), |value| {
            value["endpoint"]["egress"] = json!("owned_local");
            value["limit"] = limit_value("self_managed", false);
            value["inputHash"] = json!(digest(INPUT_BYTES));
        });
        let plan = HostPlan::from_value(raw).unwrap();
        let authorization = valid_authorization_for(&plan);
        assert_eq!(authorization.authorization_for(&plan), Ok(()));
        assert_eq!(plan.ensure_not_expired(EXPIRES - 1), Ok(()));
        assert_eq!(authorization.ensure_not_expired(EXPIRES - 1), Ok(()));
        assert_eq!(plan.validate_input(INPUT_BYTES), Ok(()));
    }

    #[test]
    fn to_value_from_value_roundtrip() {
        let plan = valid_plan();
        let reparsed = HostPlan::from_value(plan.to_value().unwrap()).unwrap();
        assert_eq!(plan, reparsed);
        let authorization = valid_authorization_for(&plan);
        let reparsed = HostAuthorization::from_value(authorization.to_value().unwrap()).unwrap();
        assert_eq!(authorization, reparsed);
        // 键序不同的输入同样收敛到同一结构。
        let reordered = HostPlan::from_value(reordered_plan_value()).unwrap();
        assert_eq!(plan, reordered);
    }
}
