//! 工程资源目录（Core 1.1 `asset.list`）的全量分页读取。
//!
//! 调用方提供只读专用 session（`project.open mode=read_only`）并在结束时关闭；
//! 本模块只发送只读 asset.list。首页参数 snapshotId=null、assetType=null、
//! pathPrefix=""、query=""、afterId=null、limit=100；后续每页绑定首页回执的
//! readSnapshotId/headRevision 并携带 nextAfterId 游标，过滤参数保持不变。
//! 条目按 assetId 字典序升序（SQLite BINARY 即 UTF-8 字节序，与 `str` 的 Ord 一致），
//! 全程严格递增校验（页内与跨页），任何违约或失败整体报错、绝不返回半份列表；
//! 空工程正常成功，工程再大也不设合同外的页数上限。Core 只读租约有时限，
//! 翻页过慢得到的 CURSOR_EXPIRED 原样上抛，由调用方决定整体重试。

use gamegen_editor_native::{core_host::CoreHost, request};
use serde_json::{Value, json};
use uuid::Uuid;

/// 校验单条回执中 UI 展示所需的关键字段类型（metadata.name/logicalPath/
/// assetType/tags/favorite、source.displayName、license.identifier、contentHash、
/// byteLength、usedByCount、versionId、headRevision），返回 assetId。
fn check_entry<'a>(row: &'a Value, head: &str, last: &str) -> Result<&'a str, String> {
    let id = uuid_str(&row["assetId"])?;
    // assetId 全程严格递增，等价排除重复与乱序；条目修订必须与整次读取的绑定一致。
    if (!last.is_empty() && last >= id) || revision_str(&row["headRevision"])? != head {
        return Err(contract_violation());
    }
    uuid_str(&row["versionId"])?;
    if decimal_str(&row["byteLength"])?.parse::<u64>().is_err()
        || row["usedByCount"].as_u64().is_none()
        || row["contentHash"].as_str().is_none()
    {
        return Err(contract_violation());
    }
    let metadata = &row["metadata"];
    if metadata["name"].as_str().is_none()
        || metadata["logicalPath"].as_str().is_none()
        || metadata["assetType"].as_str().is_none()
        || !metadata["favorite"].is_boolean()
        || !metadata["tags"]
            .as_array()
            .is_some_and(|tags| tags.iter().all(Value::is_string))
        || row["source"]["displayName"].as_str().is_none()
        || row["license"]["identifier"].as_str().is_none()
    {
        return Err(contract_violation());
    }
    Ok(id)
}

/// 读取工程的完整资源清单（全量、无过滤），按 assetId 字典序返回已校验的原始条目。
pub fn list(host: &mut CoreHost, project: &str) -> Result<Vec<Value>, String> {
    let mut params = json!({
        "snapshotId": Value::Null,
        "assetType": Value::Null,
        "pathPrefix": "",
        "query": "",
        "afterId": Value::Null,
        "limit": 100,
    });
    let mut items = Vec::new();
    // 所有页共用的只读版本绑定：首页确定，续页必须原样回传。
    let mut bound_snapshot = String::new();
    let mut bound_head = String::new();
    let mut last_id = String::new();
    loop {
        let mut page = request(host, "asset.list", Some(project), None, params.clone())?;
        let object = page.as_object_mut().ok_or_else(contract_violation)?;
        let snapshot = uuid_str(
            object
                .get("readSnapshotId")
                .ok_or_else(contract_violation)?,
        )?;
        let head = revision_str(object.get("headRevision").ok_or_else(contract_violation)?)?;
        if bound_snapshot.is_empty() {
            bound_snapshot = snapshot.to_owned();
            bound_head = head.to_owned();
            params["snapshotId"] = json!(&bound_snapshot);
        } else if bound_snapshot != snapshot || bound_head != head {
            return Err(contract_violation());
        }
        // 合同：nextAfterId 字段必须真实存在，缺字段视为违约而非读完。
        let next = match object.remove("nextAfterId") {
            Some(Value::Null) => None,
            Some(cursor @ Value::String(_)) => Some(cursor),
            _ => return Err(contract_violation()),
        };
        let rows = match object.remove("items") {
            Some(Value::Array(rows)) if rows.len() <= 100 => rows,
            _ => return Err(contract_violation()),
        };
        for row in &rows {
            last_id = check_entry(row, &bound_head, &last_id)?.to_owned();
        }
        let Some(cursor) = next else {
            // 没有游标即读取完成；空清单同样在此成功返回。
            items.extend(rows);
            return Ok(items);
        };
        let next = uuid_str(&cursor)?;
        // 游标必须指向本页末条 assetId（Core 以末条为界续页）；空页不得携带游标。
        if rows.last().and_then(|row| row["assetId"].as_str()) != Some(next) {
            return Err(contract_violation());
        }
        items.extend(rows);
        params["afterId"] = json!(next);
    }
}

/// 统一的合同违约错误。
fn contract_violation() -> String {
    "CORE_CONTRACT_VIOLATION".to_owned()
}

/// 合同中的 uuid 字段：必须为小写连字符形式且版本号为 4。
fn uuid_str(value: &Value) -> Result<&str, String> {
    let text = value.as_str().ok_or_else(contract_violation)?;
    match Uuid::parse_str(text) {
        Ok(id) if id.get_version_num() == 4 && id.to_string() == text => Ok(text),
        _ => Err(contract_violation()),
    }
}

/// 合同中的十进制数字段：全数字、无多余前导零（空串、"+1"、"01" 均拒绝）。
fn decimal_str(value: &Value) -> Result<&str, String> {
    let text = value.as_str().ok_or_else(contract_violation)?;
    let digits = text.as_bytes();
    if !digits.is_empty()
        && digits.iter().all(u8::is_ascii_digit)
        && (text == "0" || digits[0] != b'0')
    {
        Ok(text)
    } else {
        Err(contract_violation())
    }
}

/// 合同中的修订号：十进制字符串，模式 ^(0|[1-9][0-9]{0,18})$。
fn revision_str(value: &Value) -> Result<&str, String> {
    let text = decimal_str(value)?;
    if text.len() <= 19 {
        Ok(text)
    } else {
        Err(contract_violation())
    }
}
