//! 存储 Binder 的严格字节协议。Schema 只验证字段，业务入口还须核对连接、授权和真实 FD。

#[path = "android_store_attach.rs"]
mod attach;
pub use attach::{AttachAuthority, AttachIdentity, CallbackOrigin};
#[path = "android_store_prepare.rs"]
mod prepare;
pub use prepare::{InitPreparation, ReadPreparation, ReadSnapshot};

use super::{
    Result,
    android_image_store::{
        Checkout, CreateReceipt, ImageVerification, Publication, TurnReceipt, VerificationPhase,
    },
    android_wire as wire,
};
use crate::core_host;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::OnceLock};
use std::time::Instant;
use uuid::Uuid;

pub const POLICY_HASH: &str =
    "sha256:df6bcbf72e501e0b4fea78ef8971134e4662b7deaa2350589624dc9713f40cf0";
const PROTOCOL: &str = "gg-android-opencode-store-binder/1";
const SCHEMA: &[u8] = include_bytes!(
    "../../../native/contracts/opencode/android-opencode-store-binder.1/store-binder.schema.json"
);
pub(super) const TURN_PROTOCOL: &str = "gg-android-opencode-turn-store/1";
const TURN_SCHEMA: &[u8] = include_bytes!(
    "../../../native/contracts/opencode/android-opencode-model-turn.1/turn-store.schema.json"
);
static TURN_VALIDATOR: OnceLock<Result<jsonschema::Validator>> = OnceLock::new();
static VALIDATOR: OnceLock<Result<jsonschema::Validator>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Attach,
    Confirm,
    PrepareStore,
    VerifyImage,
    Detach,
    Checkout,
    Publish,
    Release,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Attach => "attach",
            Self::Confirm => "confirm",
            Self::PrepareStore => "prepareStore",
            Self::VerifyImage => "verifyImage",
            Self::Detach => "detach",
            Self::Checkout => "checkout",
            Self::Publish => "publish",
            Self::Release => "release",
        }
    }
}

/// 这是 Rust 已核入站请求的路由和身份，外部数据不能直接构造该类型。
#[derive(Debug)]
pub struct Request {
    op: Operation,
    value: Value,
}

impl Request {
    pub fn encode(
        op: Operation,
        request_id: &str,
        epoch: &str,
        binding_hash: &str,
        params: Value,
    ) -> Result<Vec<u8>> {
        let value = json!({
            "protocol":if params["turnReceipt"].is_object() { TURN_PROTOCOL } else { PROTOCOL },"op":op.name(),"requestId":request_id,
            "runEpoch":epoch,"bindingHash":binding_hash,"params":params,
        });
        let bytes = encode(&value)?;
        Self::parse(op, &bytes)?;
        Ok(bytes)
    }

    pub fn parse(op: Operation, raw: &[u8]) -> Result<Self> {
        let value = parse(raw, op)?;
        if !value["params"].is_object() {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(Self { op, value })
    }

    pub(super) fn is_turn(&self) -> bool { self.value["protocol"] == TURN_PROTOCOL }

    pub fn request_id(&self) -> &str {
        self.value["requestId"].as_str().expect("已校验请求号")
    }
    pub fn epoch(&self) -> &str {
        self.value["runEpoch"].as_str().expect("已校验 epoch")
    }
    pub fn binding_hash(&self) -> &str {
        self.value["bindingHash"].as_str().expect("已校验绑定摘要")
    }
    pub fn params(&self) -> &Value {
        &self.value["params"]
    }
    pub fn operation(&self) -> Operation {
        self.op
    }

    /// 成功回包只可由已校验的原始请求生成。
    pub fn reply(&self, data: Value) -> Result<Vec<u8>> {
        let value = json!({
            "protocol":self.value["protocol"],"op":self.op.name(),"requestId":self.request_id(),
            "runEpoch":self.epoch(),"bindingHash":self.binding_hash(),"ok":true,"data":data,
        });
        let bytes = encode(&value)?;
        self.verify_reply(&bytes)?;
        Ok(bytes)
    }

    pub fn verify_reply(&self, raw: &[u8]) -> Result<Value> {
        let value = parse(raw, self.op)?;
        if value["protocol"] != self.value["protocol"] { return Err(wire::SCOPE_MISMATCH.into()); }
        match value["ok"].as_bool() {
            Some(true) => {
                if value["requestId"] != self.request_id()
                    || value["runEpoch"] != self.epoch()
                    || value["bindingHash"] != self.binding_hash()
                {
                    return Err(wire::IDENTITY_MISMATCH.into());
                }
                Ok(value["data"].clone())
            }
            Some(false) => {
                // 结构化错误可缺身份；非空回显仍须匹配，任何错误均不产生成功状态。
                for key in ["requestId", "runEpoch", "bindingHash"] {
                    if !value[key].is_null() && value[key] != self.value[key] {
                        return Err(wire::IDENTITY_MISMATCH.into());
                    }
                }
                Err(value["error"]["code"]
                    .as_str()
                    .unwrap_or(wire::UNAVAILABLE)
                    .into())
            }
            None => Err(wire::INVALID_REQUEST.into()),
        }
    }
}

/// 可信槽线程持有已授权的写租约。transport 复验载荷只取本次候选或磁盘回读字节。
pub fn publish_image(
    lease: Checkout<'_>,
    ticket: &Value,
    request: &Request,
    image: &[u8],
    deadline: Instant,
    mut transport: impl FnMut(&[u8], &[u8], Instant) -> Result<Vec<u8>>,
) -> Result<(Vec<u8>, Publication)> {
    let (request_id, request_hash, binding_hash, migrations_hash) = lease.publication_scope();
    let params = request.params();
    if request.operation() != Operation::Publish
        || request.request_id() != request_id
        || request.binding_hash() != binding_hash
        || request.epoch() != lease.epoch()
        || &params["ticket"] != ticket
        || ticket["requestHash"] != request_hash
        || params["baseGeneration"] != lease.generation().to_string()
        || params["baseImageHash"] != json!(lease.image_hash())
        || params["migrationsHash"] != migrations_hash
        || params["candidateBytes"] != image.len()
    {
        return Err(wire::SCOPE_MISMATCH.into());
    }
    let image_hash = params["candidateHash"].as_str().ok_or(wire::INVALID_REQUEST)?;
    // init/create 沿用 createReceipt；turn 任务以 turnReceipt 替代，两类回执互斥。
    // 禁止旧协议承载新代写回执，避免混用两种信任边界。
    if request.is_turn() != params["turnReceipt"].is_object() { return Err(wire::INVALID_REQUEST.into()); }
    let (receipt_key, receipt_value) = if params["turnReceipt"].is_object() {
        if params["createReceipt"].is_object() {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        ("turnReceipt", params["turnReceipt"].clone())
    } else {
        ("createReceipt", params["createReceipt"].clone())
    };
    let published = lease.publish(image, image_hash, deadline, |candidate| {
        let phase = match candidate.phase {
            VerificationPhase::Candidate => "candidate",
            VerificationPhase::Committed => "committed",
        };
        let mut expected = json!({
            "ticket":ticket, "phase":phase, "verifyId":Uuid::new_v4().to_string(),
            "generation":candidate.generation.to_string(), "imageHash":candidate.image_hash,
            "migrationsHash":candidate.migrations_hash,
        });
        expected[receipt_key] = receipt_value.clone();
        let bytes = Request::encode(
            Operation::VerifyImage,
            request.request_id(),
            request.epoch(),
            request.binding_hash(),
            {
                let mut params = expected.clone();
                params["bytes"] = json!(candidate.image.len());
                params
            },
        )?;
        let verification = Request::parse(Operation::VerifyImage, &bytes)?;
        let raw = transport(&bytes, candidate.image, deadline)?;
        let data = verification.verify_reply(&raw)?;
        expected["valid"] = json!(true);
        if data != expected {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        // 回显与原值逐字节一致后才按选择键还原；另一键保持空。
        let create_receipt = CreateReceipt::from_json_opt(&data["createReceipt"])?;
        let turn_receipt = if request.is_turn() {
            Some(stage_receipt(&data["turnReceipt"])?)
        } else { None };
        Ok(ImageVerification {
            generation: candidate.generation,
            image_hash: candidate.image_hash.into(),
            migrations_hash: candidate.migrations_hash.into(),
            create_receipt,
            turn_receipt,
        })
    })?;
    let mut data = json!({
        "ticket":ticket, "generation":published.committed.generation.to_string(),
        "imageHash":published.committed.image_hash,
    });
    data[receipt_key] = receipt_value;
    let envelope = request.reply(data)?;
    Ok((envelope, published))
}

/// 同一授权计算 requestHash 和 workerRequestHash 时复用的规范预像。
pub fn worker_request_hash(task: &str, binding_hash: &str, params: &Value) -> Result<String> {
    // 任务字段与内部参数名固定，载荷 JSON 不含浮点数。
    let bytes = encode(&json!({"op":task,"bindingHash":binding_hash,"params":params}))?;
    Ok(crate::job_store::digest(&bytes))
}

pub(crate) fn encode(value: &Value) -> Result<Vec<u8>> {
    // gg-json-v1 要求所有对象键按 ASCII 升序；不能依赖 serde_json 的特性配置。
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(fields) => {
                let mut sorted = BTreeMap::new();
                for (name, field) in fields {
                    sorted.insert(name.clone(), canonical(field));
                }
                json!(sorted)
            }
            Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
            _ => value.clone(),
        }
    }
    serde_json::to_vec(&canonical(value)).map_err(|_| wire::INVALID_REQUEST.into())
}

fn parse(raw: &[u8], op: Operation) -> Result<Value> {
    let value =
        core_host::wire::parse(raw, wire::MAX_ENVELOPE).map_err(|_| wire::INVALID_REQUEST)?;
    let (validators, schema_bytes) = if value["protocol"] == TURN_PROTOCOL {
        (&TURN_VALIDATOR, TURN_SCHEMA)
    } else { (&VALIDATOR, SCHEMA) };
    let validator = validators
        .get_or_init(|| {
            let schema: Value = serde_json::from_slice(schema_bytes).map_err(|_| wire::UNAVAILABLE)?;
            jsonschema::draft202012::options()
                .with_retriever(wire::DenyRetriever)
                .build(&schema)
                .map_err(|_| wire::UNAVAILABLE.into())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    if value["op"] != op.name() || !validator.is_valid(&value) || !valid_numbers(&value) {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(value)
}

fn valid_numbers(value: &Value) -> bool {
    value.as_object().is_none_or(|fields| {
        fields.iter().all(|(name, field)| match name.as_str() {
            "generation" | "baseGeneration" => {
                core_host::wire::u64_string(field).is_ok_and(|number| i64::try_from(number).is_ok())
            }
            "bytes" | "limit" | "candidateBytes" => field.as_u64().is_some(),
            _ => valid_numbers(field),
        })
    })
}

/// 完整 StageReceipt 在两次 verifyImage 中逐字段回查，落入旧发布表时才取持久字段。
pub(super) fn stage_receipt(stage: &Value) -> Result<TurnReceipt> {
    let marker = &stage["marker"];
    let task = match marker["state"].as_str() {
        Some("started") => super::android_image_store::TURN_START_TASK,
        Some("completed") => super::android_image_store::TURN_RESULT_TASK,
        _ => return Err(wire::INVALID_REQUEST.into()),
    };
    TurnReceipt::from_json(&json!({"task":task,"turnId":stage["turnId"],
        "startRequestId":stage["startRequestId"],"planHash":stage["planHash"],
        "userMessageId":marker["userMessageId"],"assistantMessageId":marker["assistantMessageId"],
        "resultHash":marker["resultHash"]}))
}
