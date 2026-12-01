//! 将原登记的 create_document 预期与 Core document.list 实际结果逐一核对，
//! 纯函数判定该次地图登记的采纳状态，不发起任何请求。

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

// 与单次工程事务操作上限和 Core 工程文档总数上限一致。
const MAX_OPERATIONS: usize = 64;
const MAX_DOCUMENTS: usize = 500;

// 一条 create_document 登记的预期身份与内容哈希。
struct Expected<'a> {
    kind: &'a str,
    schema_version: u64,
    hash: String,
}

// document.list 一行中参与核对的字段（id/kind/schemaVersion/contentHash）。
struct Registered<'a> {
    kind: &'a str,
    schema_version: u64,
    hash: &'a str,
}

// 取非空字符串字段；缺失或为空都视为输入畸形。
fn text<'a>(object: &'a Map<String, Value>, key: &str, message: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| message.to_owned())
}

// 正文数字均为整数时，serde_json 序列化与 Core 的 dump 字节一致，哈希才可比。
fn body_hash(body: &Map<String, Value>) -> Result<String, String> {
    fn has_float(value: &Value) -> bool {
        match value {
            Value::Number(number) => !number.is_i64() && !number.is_u64(),
            Value::Array(items) => items.iter().any(has_float),
            Value::Object(map) => map.values().any(has_float),
            _ => false,
        }
    }
    if body.values().any(has_float) {
        return Err("预期正文包含非整数数字，内容哈希不可比".into());
    }
    let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

// 逐条解析 create_document 并登记预期；重复或畸形立即失败。
fn expected<'a>(operations: &'a [Value]) -> Result<BTreeMap<&'a str, Expected<'a>>, String> {
    if operations.is_empty() {
        return Err("缺少 create_document 操作".into());
    }
    if operations.len() > MAX_OPERATIONS {
        return Err("创建操作超过输入上限".into());
    }
    let mut entries = BTreeMap::new();
    for operation in operations {
        let object = operation.as_object().ok_or("创建操作必须是对象")?;
        if object.get("kind").and_then(Value::as_str) != Some("create_document") {
            return Err("只接受 create_document 操作".into());
        }
        let entry = Expected {
            kind: text(object, "documentKind", "创建操作缺少 documentKind")?,
            schema_version: object
                .get("schemaVersion")
                .and_then(Value::as_u64)
                .filter(|n| *n > 0)
                .ok_or("创建操作 schemaVersion 必须是正整数")?,
            hash: body_hash(
                object
                    .get("body")
                    .and_then(Value::as_object)
                    .ok_or("创建操作缺少正文对象")?,
            )?,
        };
        let id = text(object, "documentId", "创建操作缺少 documentId")?;
        if entries.insert(id, entry).is_some() {
            return Err("创建操作重复登记同一文档".into());
        }
    }
    Ok(entries)
}

// 解析 document.list 的全部行；重复 id 属歧义输入。
fn registered<'a>(documents: &'a [Value]) -> Result<BTreeMap<&'a str, Registered<'a>>, String> {
    if documents.len() > MAX_DOCUMENTS {
        return Err("文档列表超过输入上限".into());
    }
    let mut entries = BTreeMap::new();
    for document in documents {
        let object = document.as_object().ok_or("文档条目必须是对象")?;
        let entry = Registered {
            kind: text(object, "kind", "文档条目缺少 kind")?,
            schema_version: object
                .get("schemaVersion")
                .and_then(Value::as_u64)
                .filter(|n| *n > 0)
                .ok_or("文档条目 schemaVersion 必须是正整数")?,
            hash: text(object, "contentHash", "文档条目缺少 contentHash")?,
        };
        let id = text(object, "id", "文档条目缺少 id")?;
        if !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
            || !entry.hash.strip_prefix("sha256:").is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            return Err("文档条目身份或内容摘要无效".into());
        }
        if entries.insert(id, entry).is_some() {
            return Err("文档列表重复登记同一文档".into());
        }
    }
    Ok(entries)
}

// 全部预期文档都在且身份与内容一致为 Current；一份都不在为 Absent；
// 部分在或任一不符为 Changed。只核对登记的预期文档，无关文档不影响结论。
pub(super) fn classify(
    operations: &[Value],
    documents: &[Value],
    revision: Option<String>,
) -> Result<super::AdoptionState, String> {
    let expected = expected(operations)?;
    let registered = registered(documents)?;
    // 当前草稿版本没有回执时，旧地图的任一残留区块或导航文档也会占用其稳定身份。
    let Some(revision) = revision else {
        return Ok(if expected.keys().any(|id| registered.contains_key(id)) {
            super::AdoptionState::Existing
        } else {
            super::AdoptionState::Never
        });
    };
    let mut matched = 0usize;
    for (id, expected) in &expected {
        let Some(saved) = registered.get(*id) else {
            continue;
        };
        matched += 1;
        if saved.kind != expected.kind
            || saved.schema_version != expected.schema_version
            || saved.hash != expected.hash
        {
            // 已存在的预期文档身份或内容不符：工程按其它方向演化过。
            return Ok(super::AdoptionState::Changed { revision });
        }
    }
    Ok(if matched == 0 {
        super::AdoptionState::Absent { revision }
    } else if matched == expected.len() {
        super::AdoptionState::Current { revision }
    } else {
        super::AdoptionState::Changed { revision }
    })
}
