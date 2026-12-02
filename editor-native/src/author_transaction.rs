//! 所有作者写操作共用提案和持久回执，提交结果未知时只查询同一个原请求。
use gamegen_editor_native::{core_host::CoreHost, request, request_with_id};
use serde_json::{Value, json};
use uuid::Uuid;
pub(crate) fn receipt(data: &Value) -> Result<String, String> {
    if data["durable"] != true
        || !["snapshotId", "transactionId"].iter().all(|key| {
            data[*key]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .is_some()
        })
    {
        return Err("未收到持久化回执".into());
    }
    data["revision"]
        .as_str()
        .filter(|s| s.parse::<u64>().is_ok_and(|n| n > 0 && n.to_string() == *s))
        .map(str::to_owned)
        .ok_or_else(|| "缺少持久化修订号".into())
}

pub fn lookup(host: &mut CoreHost, project: &str, id: Uuid) -> Result<Option<String>, String> {
    lookup_for(host, project, id, "document.commit")
}

pub fn lookup_for(
    host: &mut CoreHost,
    project: &str,
    id: Uuid,
    op: &str,
) -> Result<Option<String>, String> {
    let saved = request(
        host,
        "request.lookup",
        Some(project),
        None,
        json!({"targetRequestId":id.to_string()}),
    )?;
    if saved["status"] == "not_found" {
        return Ok(None);
    }
    if saved["op"] != op
        || saved["status"] != "SUCCEEDED"
        || saved["result"]["requestId"] != id.to_string()
        || saved["result"]["op"] != op
        || saved["result"]["ok"] != true
    {
        return Err("原提交的回执无法核对".into());
    }
    receipt(&saved["result"]["data"]).map(Some)
}

pub fn commit(
    host: &mut CoreHost,
    project_id: &str,
    revision: &str,
    commit_id: Uuid,
    params: Value,
) -> Result<String, String> {
    let project = Some(project_id);
    let base = Some(revision);
    let proposal = request(host, "document.propose", project, base, params)?;
    let validated = request(
        host,
        "document.validate",
        project,
        None,
        json!({"proposalId":proposal["proposalId"],
        "proposalHash":proposal["proposalHash"]}),
    )?;
    let commit = request_with_id(
        host,
        commit_id,
        "document.commit",
        project,
        base,
        json!({"proposalId":proposal["proposalId"],
        "validatedHash":validated["validatedHash"]}),
    )
    .and_then(|r| receipt(&r));
    match commit {
        Ok(revision) => Ok(revision),
        // 同一事务可能已持久化。仅查询原号，从不在此处分拆或重发创建操作。
        Err(error) => lookup(host, project_id, commit_id)?.ok_or(error),
    }
}
