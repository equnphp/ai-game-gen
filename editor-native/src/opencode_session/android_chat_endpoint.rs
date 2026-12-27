//! Android 单次 Chat Completions 的纯数据边界。只处理宿主交来的已授权配置和本轮字节。
//! 不找凭据、不连网、不重试；唯一外发权、价格版本、端点代次和到期时间由宿主账本绑定。

use super::{
    Result, android_store_binder::encode, android_turn_broker_wire::MAX_PIPE_BYTES,
    android_wire as wire,
};
use crate::{core_host::wire as strict, job_store::digest};
use jsonschema::Uri;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

const MAX_CONFIG: usize = 32 * 1024;
pub(super) const MAX_RESPONSE: usize = 1024 * 1024;
pub(super) const MODEL_TIMEOUT_MS: u32 = 30_000;
const SCALE: u128 = 1_000_000_000_000_000_000;
const MAX_PROMPT: usize = 8192;
const MAX_INPUT_TOKENS: u64 = 131_072;
const MAX_OUTPUT_TOKENS: u64 = 128;
const INVALID_CONFIG: &str = "OPENCODE_MODEL_GRANT_INVALID";
const BAD_RESPONSE: &str = "OPENCODE_MODEL_GENERATION_FAILED";

/// 含凭据，刻意不提供 Debug、序列化或克隆。凭据只交给已核对的 HTTPS 传输层。
pub struct ChatEndpoint {
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
    pub max_output_tokens: u32,
    pub currency: String,
    pub self_managed_free: bool,
    max_cost: u128,
    input_price: u128,
    output_price: u128,
    // 只保留请求摘要与用量界，不复制用户正文。同一授权允许原样重建，不能更换本轮输入。
    input_bound: OnceLock<(String, u64)>,
    // 私有进程内防变更值，绝不进入端点散列、授权预像、诊断或账本。
    range: bool,
    seal: [u8; 32],
    sent: OnceLock<()>,
}

/// 只供宿主与已批准计划比对。金额是币种主单位的规范十进制，不能直接当成最小货币单位。
pub struct ChatBudget {
    pub max_calls: u32,
    pub max_input_tokens: u32,
    pub max_output_tokens: u32,
    pub timeout_ms: u32,
    pub currency: String,
    pub max_cost: String,
    pub input_price_per_million_tokens: String,
    pub output_price_per_million_tokens: String,
    pub self_managed_free: bool,
}

/// provider_id 对应响应的真实任务 id。它不能替代独立账单凭据的本地 UUID。
pub struct ChatReceipt {
    pub proposal_json: String,
    pub provider_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl ChatEndpoint {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        Self::parse_bounded(raw, false)
    }

    /// 靶场有单独的用户授权和提示边界。通用模型仍按原先的 128 token 限制。
    pub(crate) fn parse_range(raw: &[u8]) -> Result<Self> {
        let endpoint=Self::parse_bounded(raw, true)?;
        let lower = endpoint.endpoint.to_ascii_lowercase();
        // 现有付费适配的账单状态必须由供应商结算。未取得专门支持前，
        // 手机独立生成只接受用户明确确认的自管、无按量费模型。
        if !endpoint.self_managed_free
            || endpoint.currency != "CNY" || endpoint.max_output_tokens != 512
            || lower.contains("/coding/") || lower.contains("/coding-plan/")
            || (!endpoint.api_key.is_empty() && (endpoint.model.contains(&endpoint.api_key)
                || endpoint.endpoint.contains(&endpoint.api_key)))
        {
            // 不复用桌面套餐专用通道，也不假装成上游 CLI。
            return Err(INVALID_CONFIG.into());
        }
        Ok(endpoint)
    }

    fn parse_bounded(raw: &[u8], range: bool) -> Result<Self> {
        let config = strict::parse(raw, MAX_CONFIG).map_err(|_| INVALID_CONFIG)?;
        strict::shape(
            &config,
            &[
                "endpoint",
                "model",
                "apiKey",
                "maxCalls",
                "maxOutputTokens",
                "maxCost",
                "currency",
                "inputPricePerMillionTokens",
                "outputPricePerMillionTokens",
                "selfManagedFree",
            ],
        )
        .map_err(|_| INVALID_CONFIG)?;
        let field = |key: &str| config[key].as_str().ok_or(INVALID_CONFIG);
        let endpoint = field("endpoint")?;
        let model = field("model")?;
        let api_key = field("apiKey")?;
        let currency = field("currency")?;
        let self_managed_free = config["selfManagedFree"].as_bool().ok_or(INVALID_CONFIG)?;
        let output = config["maxOutputTokens"].as_u64().ok_or(INVALID_CONFIG)?;
        if config["maxCalls"].as_u64() != Some(1)
            || !(1..=if range { 512 } else { MAX_OUTPUT_TOKENS }).contains(&output)
            || !https_endpoint(endpoint)
            || model.trim().is_empty()
            || model.trim() != model
            || model.chars().count() > 256
            || model.chars().any(char::is_control)
            || (api_key.is_empty() && !self_managed_free)
            || api_key.len() > 8192
            || !api_key.bytes().all(|b| b.is_ascii_graphic())
            || currency.len() != 3
            || !currency.bytes().all(|b| b.is_ascii_uppercase())
        {
            return Err(INVALID_CONFIG.into());
        }
        let price = |key: &str| -> Result<u128> {
            let value = field(key)?;
            if self_managed_free && value.is_empty() {
                Ok(0)
            } else {
                amount(value)
            }
        };
        let max_cost = price("maxCost")?;
        let input_price = price("inputPricePerMillionTokens")?;
        let output_price = price("outputPricePerMillionTokens")?;
        // 不能把漏填的价格当作免费，也不能用自管标志掩盖实际报价。
        let prices_match = if self_managed_free {
            max_cost == 0 && input_price == 0 && output_price == 0
        } else {
            max_cost > 0 && input_price > 0 && output_price > 0
        };
        if !prices_match {
            return Err(INVALID_CONFIG.into());
        }
        let mut parsed = Self {
            endpoint: endpoint.into(),
            model: model.into(),
            api_key: api_key.into(),
            max_output_tokens: output as u32,
            currency: currency.into(),
            self_managed_free,
            max_cost,
            input_price,
            output_price,
            input_bound: OnceLock::new(),
            range,
            seal: [0; 32],
            sent: OnceLock::new(),
        };
        parsed.seal = parsed.binding();
        Ok(parsed)
    }

    // 调用方可读取的字段也必须在实际发送时与解析通过的版本一致。摘要在本机用完即弃。
    fn binding(&self) -> [u8; 32] {
        let mut sha = Sha256::new();
        for text in [&self.endpoint, &self.model, &self.api_key, &self.currency] {
            sha.update((text.len() as u64).to_le_bytes());
            sha.update(text.as_bytes());
        }
        sha.update(self.max_output_tokens.to_le_bytes());
        sha.update([u8::from(self.self_managed_free),u8::from(self.range)]);
        sha.finalize().into()
    }

    fn check_binding(&self) -> Result<()> {
        if self.binding() != self.seal {
            return Err(INVALID_CONFIG.into());
        }
        Ok(())
    }

    /// 仅对完整端点 URL 的原始 UTF-8 字节取摘要。模型、凭据版本和预算应按计划各自核对。
    pub fn endpoint_hash(&self) -> String {
        digest(self.endpoint.as_bytes())
    }

    /// 调用 input 后可取得完整规范请求的摘要，不包含 Authorization 头。
    pub fn input_hash(&self) -> Result<&str> {
        self.check_binding()?;
        self.input_bound
            .get()
            .map(|(hash, _)| hash.as_str())
            .ok_or_else(|| INVALID_CONFIG.into())
    }

    pub fn budget(&self) -> Result<ChatBudget> {
        self.check_binding()?;
        let (_, cap) = self.input_bound.get().ok_or(INVALID_CONFIG)?;
        Ok(ChatBudget {
            max_calls: 1,
            max_input_tokens: *cap as u32,
            max_output_tokens: self.max_output_tokens,
            timeout_ms: MODEL_TIMEOUT_MS,
            currency: self.currency.clone(),
            max_cost: decimal(self.max_cost),
            input_price_per_million_tokens: decimal(self.input_price),
            output_price_per_million_tokens: decimal(self.output_price),
            self_managed_free: self.self_managed_free,
        })
    }

    /// 最小单位的精度须来自受信价格版本，不能假设所有币种都是两位小数，也不能向上取整。
    pub fn max_minor_units(&self, fraction_digits: u32) -> Result<String> {
        self.check_binding()?;
        if fraction_digits > 18 {
            return Err(INVALID_CONFIG.into());
        }
        let scale = 10_u128.pow(18 - fraction_digits);
        if self.max_cost % scale != 0 || self.max_cost / scale > i64::MAX as u128 {
            return Err(INVALID_CONFIG.into());
        }
        Ok((self.max_cost / scale).to_string())
    }

    /// 此处只防同一对象发生重复 JNI 调用。跨进程及重连唯一性仍须先取得持久 claim。
    pub(super) fn claim_http_post(&self, body: &[u8]) -> Result<()> {
        let hash = self.input_hash()?;
        if body.is_empty() || body.len() > MAX_RESPONSE || digest(body) != hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        self.sent.set(()).map_err(|_| wire::CONFLICT.into())
    }

    /// 用量 × 每百万单价与预算 × 一百万直接比较，不做浮点运算或向下取整。
    /// 此处仅复核授权报价。没有独立供应商账单时，actualMinorUnits 必须保持空值。
    fn check_budget(&self, input: u64, output: u64) -> Result<()> {
        if input == 0
            || input > MAX_INPUT_TOKENS
            || output == 0
            || output > self.max_output_tokens as u64
        {
            return Err(wire::LIMIT.into());
        }
        let cost = self
            .input_price
            .checked_mul(u128::from(input))
            .and_then(|left| left.checked_add(self.output_price.checked_mul(u128::from(output))?))
            .ok_or(wire::LIMIT)?;
        if cost > self.max_cost.checked_mul(1_000_000).ok_or(wire::LIMIT)? {
            return Err(wire::LIMIT.into());
        }
        Ok(())
    }

    pub fn input(&self, text: &str) -> Result<Vec<u8>> {
        self.check_binding()?;
        if text.trim().is_empty() || text.contains('\0') {
            return Err(wire::INVALID_REQUEST.into());
        }
        if self.range && !self.api_key.is_empty() && text.contains(&self.api_key) {
            return Err(INVALID_CONFIG.into());
        }
        if text.len() > MAX_PROMPT {
            return Err(wire::LIMIT.into());
        }
        let mut request = json!({
            "model":self.model, "max_tokens":self.max_output_tokens, "stream":false,
            "messages":[{"role":"user","content":text}],
        });
        if self.range {
            // 结构约束来自内置规则，用户消息本身保持原样以供回读、摘要和原号恢复。
            request["messages"] = json!([
                {"role":"system","content":super::system_task(text)}, {"role":"user","content":text}
            ]);
        }
        // 方舟对本型号默认启用思考，短输出预算应留给候选正文。其他供应商不注入扩展字段。
        if self.endpoint == "https://ark.cn-beijing.volces.com/api/v3/chat/completions"
            && self.model == "deepseek-v4-1-flash-261214"
        {
            request["thinking"] = json!({"type":"disabled"});
        }
        let bytes = encode(&request)?;
        // 单用户消息按完整规范 UTF-8 请求每字节一 token，再预留模板开销。
        // 只有计价版本确认该保守上界适用时才可授权，不能视作任意供应商的计费保证。
        let ceiling = bytes.len() as u64 + 256;
        self.check_budget(ceiling, u64::from(self.max_output_tokens))?;
        let hash = digest(&bytes);
        let bound = self.input_bound.get_or_init(|| (hash.clone(), ceiling));
        if bound.0 != hash || bound.1 != ceiling {
            return Err(wire::CONFLICT.into());
        }
        Ok(bytes)
    }

    /// 仅消费宿主已核对 TLS 身份及成功状态码的完整非流式正文。失败不能推断未发送或免费。
    pub fn verify_response(&self, raw: &[u8]) -> Result<ChatReceipt> {
        self.check_binding()?;
        if raw.len() > MAX_RESPONSE {
            return Err(wire::LIMIT.into());
        }
        let root = strict::parse(raw, MAX_RESPONSE).map_err(|_| BAD_RESPONSE)?;
        let provider_id = root["id"].as_str().ok_or(BAD_RESPONSE)?;
        if provider_id.is_empty() || provider_id.len() > 256
            // 与 turn_provider_task 持久化前检查一致，额外拒绝回显本次凭据。
            || provider_id.to_ascii_lowercase().starts_with("sk-")
            || provider_id == self.api_key
            || (self.range && !self.api_key.is_empty() && provider_id.contains(&self.api_key))
            || !provider_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
            || root["model"].as_str() != Some(self.model.as_str())
            || root.get("object").is_some_and(|v| v != "chat.completion")
            || !root["error"].is_null() || has_tools(&root)
        {
            return Err(BAD_RESPONSE.into());
        }
        let choices = root["choices"].as_array().ok_or(BAD_RESPONSE)?;
        let [choice] = choices.as_slice() else {
            return Err(BAD_RESPONSE.into());
        };
        let message = &choice["message"];
        let text = message["content"].as_str().ok_or(BAD_RESPONSE)?;
        if choice["index"].as_u64() != Some(0)
            || choice["finish_reason"] != "stop"
            || !choice["delta"].is_null()
            || !choice["error"].is_null()
            || has_tools(choice)
            || message["role"] != "assistant"
            || !message["refusal"].is_null()
            || !message["audio"].is_null()
            || has_tools(message)
            || text.trim().is_empty()
            || (self.range && !self.api_key.is_empty() && text.contains(&self.api_key))
            || text.contains('\0')
        {
            return Err(BAD_RESPONSE.into());
        }
        // 保留原始助手文本，游戏候选的具体 Schema 由后续采用流程独立校验。
        if text.len() > MAX_PIPE_BYTES
            || encode(&json!({"proposalJson":text}))?.len() > MAX_PIPE_BYTES
        {
            return Err(wire::LIMIT.into());
        }
        let usage = &root["usage"];
        let input_tokens = usage["prompt_tokens"].as_u64().ok_or(BAD_RESPONSE)?;
        let output_tokens = usage["completion_tokens"].as_u64().ok_or(BAD_RESPONSE)?;
        let total = usage["total_tokens"].as_u64().ok_or(BAD_RESPONSE)?;
        if input_tokens.checked_add(output_tokens) != Some(total) {
            return Err(BAD_RESPONSE.into());
        }
        if self
            .input_bound
            .get()
            .is_some_and(|(_, cap)| input_tokens > *cap)
        {
            return Err(wire::LIMIT.into());
        }
        self.check_budget(input_tokens, output_tokens)?;
        Ok(ChatReceipt {
            proposal_json: text.into(),
            provider_id: provider_id.into(),
            input_tokens,
            output_tokens,
        })
    }
}

fn has_tools(value: &Value) -> bool {
    [
        "tools",
        "tool_calls",
        "tool_call_id",
        "function_call",
        "functions",
        "tool_choice",
    ]
    .iter()
    .any(|name| !value[*name].is_null())
}

/// 非负十进制定点，保留最多 18 位小数；拒绝指数、符号、别名和溢出，不静默截断。
fn amount(text: &str) -> Result<u128> {
    let (whole, fraction) = match text.split_once('.') {
        Some((_, "")) => return Err(INVALID_CONFIG.into()),
        Some(parts) => parts,
        None => (text, ""),
    };
    if whole.is_empty()
        || whole.len() > 12
        || (whole.len() > 1 && whole.starts_with('0'))
        || fraction.len() > 18
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(INVALID_CONFIG.into());
    }
    let units = whole.parse::<u128>().map_err(|_| INVALID_CONFIG)?;
    let decimals = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>().map_err(|_| INVALID_CONFIG)?
            * 10_u128.pow(18 - fraction.len() as u32)
    };
    Ok(units * SCALE + decimals)
}

fn decimal(value: u128) -> String {
    let whole = value / SCALE;
    let fraction = value % SCALE;
    if fraction == 0 {
        return whole.to_string();
    }
    format!("{whole}.{fraction:018}")
        .trim_end_matches('0')
        .to_owned()
}

/// 只接受配置中固定的完整 HTTPS 目标。URI 先经已有解析器检查，再收窄到无歧义的主机和路径。
/// 禁止 URL 内凭据、端点查询参数、路径跳转及片段。传输层仍须验证 TLS 且禁用重定向。
fn https_endpoint(text: &str) -> bool {
    if text.len() > 2048 || !text.starts_with("https://") {
        return false;
    }
    let Ok(uri) = Uri::parse(text) else {
        return false;
    };
    let Some(auth) = uri.authority() else {
        return false;
    };
    if auth.userinfo().is_some()
        || uri.query().is_some()
        || uri.fragment().is_some()
        || (auth.port().is_some() && !matches!(auth.port_to_u16(), Ok(Some(1..=65535))))
    {
        return false;
    }
    let host = auth.host();
    let valid_host = if let Some(address) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'))
    {
        address.parse::<std::net::Ipv6Addr>().is_ok()
    } else if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        host.parse::<std::net::Ipv4Addr>().is_ok()
    } else {
        host.len() <= 253
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
    };
    let path = uri.path().as_str();
    valid_host
        && path.ends_with("/chat/completions")
        && path.split('/').skip(1).all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Value {
        json!({
            "endpoint":"https://example.invalid/v1/chat/completions",
            "model":"fixed-model","apiKey":"synthetic-placeholder","maxCalls":1,"maxOutputTokens":128,
            "maxCost":"0.01","currency":"CNY","inputPricePerMillionTokens":"1.5",
            "outputPricePerMillionTokens":"2","selfManagedFree":false
        })
    }

    fn response() -> Value {
        json!({
            "id":"provider-task-01","object":"chat.completion","model":"fixed-model",
            "choices":[{"index":0,"message":{"role":"assistant","content":"  候选内容  "},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":32,"completion_tokens":8,"total_tokens":40}
        })
    }

    fn build(config: &Value) -> Result<ChatEndpoint> {
        ChatEndpoint::parse(&serde_json::to_vec(config).unwrap())
    }

    #[test]
    fn range_binds_both_messages_and_separate_limit() {
        let mut c=config();
        c["maxOutputTokens"]=json!(512);
        let parse=|v:&Value|ChatEndpoint::parse_range(&serde_json::to_vec(v).unwrap());
        assert!(build(&c).is_err());
        assert!(parse(&c).is_err());
        c["selfManagedFree"]=json!(true);
        for k in ["inputPricePerMillionTokens","outputPricePerMillionTokens","maxCost"] {
            c[k]=json!("");
        }
        let client=parse(&c).unwrap();
        assert!(client.input("synthetic-placeholder").is_err());
        let input=client.input("测试场景").unwrap();
        let body:Value=serde_json::from_slice(&input).unwrap();
        assert_eq!(body["messages"],json!([{"role":"system","content":super::super::RANGE_TASK},{"role":"user","content":"测试场景"}]));
        assert_eq!(body["max_tokens"],512);
        assert!(client.input("另一工程").is_err());
        let mut reply=response();
        assert!(client.verify_response(&serde_json::to_vec(&reply).unwrap()).is_ok());
        reply["choices"][0]["message"]["content"]=json!("echo synthetic-placeholder");
        assert!(client.verify_response(&serde_json::to_vec(&reply).unwrap()).is_err());
        c["maxOutputTokens"]=json!(513);
        assert!(parse(&c).is_err());
        c["maxOutputTokens"]=json!(512);
        c["endpoint"]=json!("https://example.invalid/api/coding/paas/v4/chat/completions");
        assert!(parse(&c).is_err());
    }
    #[test]
    fn one_message_is_bound_without_credentials_or_tools() {
        let endpoint = build(&config()).unwrap();
        let raw = endpoint.input("构建靶场").unwrap();
        assert_eq!(raw, r#"{"max_tokens":128,"messages":[{"content":"构建靶场","role":"user"}],"model":"fixed-model","stream":false}"#.as_bytes());
        assert_eq!(raw, endpoint.input("构建靶场").unwrap());
        assert_eq!(endpoint.input("换成别的").unwrap_err(), wire::CONFLICT);
        assert_eq!(
            endpoint.input(&"a".repeat(MAX_PROMPT + 1)).unwrap_err(),
            wire::LIMIT
        );
        let receipt = endpoint
            .verify_response(&serde_json::to_vec(&response()).unwrap())
            .unwrap();
        assert_eq!((receipt.input_tokens, receipt.output_tokens), (32, 8));
        assert_eq!(receipt.provider_id, "provider-task-01");
        assert_eq!(receipt.proposal_json, "  候选内容  ");
    }

    #[test]
    fn rejects_unapproved_destinations_headers_and_free_mode() {
        for url in [
            "http://example.invalid/v1/chat/completions",
            "https://other@example.invalid/v1/chat/completions",
            "https://example.invalid:0/v1/chat/completions",
            "https://example.invalid:65536/v1/chat/completions",
            "https://example.invalid/../v1/chat/completions",
            "https://example.invalid/v1/chat/completions?token=x",
            "https://example.invalid/v1/chat/completions#fragment",
            "https://example.invalid/v1/responses",
        ] {
            assert!(!https_endpoint(url));
        }
        assert!(https_endpoint("https://[::1]:8443/v1/chat/completions"));
        for (name, bad) in [
            ("apiKey", json!("bad\r\nheader")),
            ("maxCalls", json!(2)),
            ("maxOutputTokens", json!(129)),
            ("maxCost", json!(0.01)),
            ("currency", json!("cny")),
            ("selfManagedFree", json!(true)),
            ("tools", json!([])),
        ] {
            let mut cfg = config();
            cfg[name] = bad;
            assert!(build(&cfg).is_err());
        }
        let mut free = config();
        for name in [
            "maxCost",
            "inputPricePerMillionTokens",
            "outputPricePerMillionTokens",
        ] {
            free[name] = json!("0");
        }
        assert!(build(&free).is_err());
        free["selfManagedFree"] = json!(true);
        free["apiKey"] = json!("");
        assert!(build(&free).unwrap().input("自管免费").is_ok());
    }

    #[test]
    fn exact_cost_cap_includes_input_and_reserved_output() {
        for invalid in [
            "",
            "0.",
            ".1",
            "1e3",
            "00",
            " 1",
            "-1",
            "+3",
            "0.0000000000000000001",
        ] {
            assert!(amount(invalid).is_err());
        }
        let mut cap = config();
        // (32 × 1.5 + 8 × 2) / 1,000,000 恰好等于 0.000064。
        cap["maxCost"] = json!("0.000064");
        let endpoint = build(&cap).unwrap();
        endpoint.check_budget(32, 8).unwrap();
        assert_eq!(endpoint.check_budget(32, 9).unwrap_err(), wire::LIMIT);
        assert_eq!(endpoint.input("预留输出不足").unwrap_err(), wire::LIMIT);
        cap["maxCost"] = json!("0.000063999999999999");
        let endpoint = build(&cap).unwrap();
        assert_eq!(endpoint.check_budget(32, 8).unwrap_err(), wire::LIMIT);
        assert!(
            endpoint
                .verify_response(&serde_json::to_vec(&response()).unwrap())
                .is_err()
        );
    }

    #[test]
    fn sends_only_the_bound_body_once_and_rejects_rotated_settings() {
        let endpoint = build(&config()).unwrap();
        assert!(endpoint.claim_http_post(b"not-approved").is_err());
        let bytes = endpoint.input("单次授权").unwrap();
        assert_eq!(
            endpoint.endpoint_hash(),
            digest(b"https://example.invalid/v1/chat/completions")
        );
        assert_eq!(endpoint.input_hash().unwrap(), digest(&bytes));
        let budget = endpoint.budget().unwrap();
        assert_eq!(budget.max_calls, 1);
        assert_eq!(budget.max_input_tokens as usize, bytes.len() + 256);
        assert_eq!(budget.max_output_tokens, 128);
        assert_eq!(budget.timeout_ms, 30_000);
        assert_eq!(budget.currency, "CNY");
        assert_eq!(budget.max_cost, "0.01");
        assert_eq!(budget.input_price_per_million_tokens, "1.5");
        assert_eq!(budget.output_price_per_million_tokens, "2");
        assert!(!budget.self_managed_free);
        assert_eq!(endpoint.max_minor_units(2).unwrap(), "1");
        assert!(endpoint.max_minor_units(0).is_err());
        let mut altered = bytes.clone();
        altered.push(b' ');
        assert_eq!(
            endpoint.claim_http_post(&altered).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
        endpoint.claim_http_post(&bytes).unwrap();
        assert_eq!(
            endpoint.claim_http_post(&bytes).unwrap_err(),
            wire::CONFLICT
        );

        let mut rotated = build(&config()).unwrap();
        let bytes = rotated.input("原计划").unwrap();
        rotated.api_key.push('x');
        assert_eq!(rotated.claim_http_post(&bytes).unwrap_err(), INVALID_CONFIG);
        let mut altered = build(&config()).unwrap();
        let bytes = altered.input("原计划").unwrap();
        altered.endpoint = "https://other.invalid/v1/chat/completions".into();
        assert!(altered.claim_http_post(&bytes).is_err());
    }

    #[test]
    fn rejects_truncation_tools_missing_identity_and_inconsistent_usage() {
        let endpoint = build(&config()).unwrap();
        for (path, value) in [
            ("/id", json!("")),
            ("/model", json!("other")),
            ("/id", json!("SK-invalid")),
            ("/id", json!("synthetic-placeholder")),
            ("/id", json!("https://example.invalid/task")),
            ("/id", json!("a".repeat(257))),
            ("/choices/0/finish_reason", json!("length")),
            ("/choices/0/index", json!(1)),
            ("/choices/0/message/role", json!("user")),
            ("/choices/0/message/content", json!(" ")),
            ("/usage/total_tokens", json!(39)),
            ("/usage/prompt_tokens", Value::Null),
            ("/usage/completion_tokens", json!(8.0)),
        ] {
            let mut raw = response();
            *raw.pointer_mut(path).unwrap() = value;
            assert!(
                endpoint
                    .verify_response(&serde_json::to_vec(&raw).unwrap())
                    .is_err()
            );
        }
        let mut raw = response();
        raw["choices"][0]["message"]["tool_calls"] = json!([{"id":"untrusted"}]);
        assert!(
            endpoint
                .verify_response(&serde_json::to_vec(&raw).unwrap())
                .is_err()
        );
        raw["choices"][0]["message"]["tool_calls"] = Value::Null;
        raw["usage"] = json!({"prompt_tokens":32,"completion_tokens":129,"total_tokens":161});
        assert!(
            endpoint
                .verify_response(&serde_json::to_vec(&raw).unwrap())
                .is_err()
        );
        assert!(
            endpoint
                .verify_response(&vec![b' '; MAX_RESPONSE + 1])
                .is_err()
        );
    }
}
