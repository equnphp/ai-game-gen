//! 场景登记和放置分别由用户触发；不使用更新资源行来模拟替换。
use crate::{author_transaction, core_host::CoreHost};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Plan {
    pub project: String,
    pub head: String,
    pub registry: String,
    pub document: String,
    pub version: String,
    pub hash: String,
    pub name: String,
    pub asset: Uuid,
    pub request: Uuid,
    pub size: usize,
    pub object: Option<Uuid>,
}

enum Failure {
    Known(String),
    Unknown(String),
}

fn call(
    host: &mut CoreHost,
    plan: &Plan,
    id: Uuid,
    op: &str,
    revision: Option<&str>,
    params: Value,
) -> Result<Value, Failure> {
    let mut message = json!({"protocolVersion":"1.1","requestId":id.to_string(),
        "op":op,"projectId":plan.project,"params":params});
    if let Some(head) = revision {
        message["expectedRevision"] = json!(head);
    }
    let reply = loop {
        match host.request(&message) {
            // CoreHost 只续等同一任务，并不会重新提交原请求。
            Err(e) if e.starts_with("CORE_RESULT_PENDING (") => continue,
            Err(e) => return Err(Failure::Unknown(format!("{op}: {e}"))),
            Ok(v) => break v,
        }
    };
    if reply["ok"] == true {
        return Ok(reply["data"].clone());
    }
    if reply["ok"] != false {
        return Err(Failure::Unknown(format!("{op}: CORE_CONTRACT_VIOLATION")));
    }
    let Some(code) = reply["error"]["code"].as_str() else {
        return Err(Failure::Unknown(format!("{op}: CORE_CONTRACT_VIOLATION")));
    };
    if matches!(code, "COMMIT_OUTCOME_UNKNOWN" | "IO_ERROR")
        || reply["error"]["outcome"] == "submitted_unknown"
    {
        Err(Failure::Unknown(format!("{op}: {code}")))
    } else {
        Err(Failure::Known(code.into()))
    }
}

fn text(error: Failure) -> String {
    match error {
        Failure::Known(e) | Failure::Unknown(e) => e,
    }
}

fn uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|v| v.get_version_num() == 4 && v.to_string() == value)
}
fn hash(value: &str) -> bool {
    value.len() == 71
        && value.starts_with("sha256:")
        && value.as_bytes()[7..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}
fn check(plan: &Plan) -> Result<u64, String> {
    let base = plan.head.parse::<u64>().map_err(|_| "INVALID_MESSAGE")?;
    if base.to_string() != plan.head
        || base >= i64::MAX as u64
        || !uuid(&plan.project)
        || !uuid(&plan.document)
        || !uuid(&plan.version)
        || plan.asset.get_version_num() != 4
        || plan.request.get_version_num() != 4
        || plan.object.is_some_and(|v| v.get_version_num() != 4)
        || !hash(&plan.hash)
        || !hash(&plan.registry)
        || plan.size == 0
        || plan.size > 4 * 1024 * 1024
        || plan.name.trim().is_empty()
        || plan.name.chars().count() > 120
        || plan.name.chars().any(char::is_control)
    {
        return Err("INVALID_MESSAGE".into());
    }
    Ok(base)
}

fn read(host: &mut CoreHost, plan: &Plan, op: &str, params: Value) -> Result<Value, String> {
    call(host, plan, Uuid::new_v4(), op, None, params).map_err(text)
}

fn lookup(host: &mut CoreHost, plan: &Plan) -> Result<Option<Value>, String> {
    let saved = read(
        host,
        plan,
        "request.lookup",
        json!({"targetRequestId":plan.request.to_string()}),
    )?;
    if saved["status"] == "not_found" {
        return Ok(None);
    }
    if saved["status"] != "SUCCEEDED"
        || saved["op"] != "document.commit"
        || saved["result"]["requestId"] != plan.request.to_string()
        || saved["result"]["op"] != "document.commit"
        || saved["result"]["ok"] != true
    {
        return Err("MODEL_COMMIT_RECEIPT_INVALID".into());
    }
    Ok(Some(saved["result"]["data"].clone()))
}

// 旧修订可以有多个快照；均需按修订读取，不能用当前 head 代替。
fn base_snapshot(host: &mut CoreHost, plan: &Plan) -> Result<String, String> {
    let mut after: Option<String> = None;
    for _ in 0..100 {
        let params = if let Some(id) = &after {
            json!({"limit":100,"afterId":id})
        } else {
            json!({"limit":100})
        };
        let page = read(host, plan, "snapshot.list", params)?;
        let rows = page["snapshots"]
            .as_array()
            .ok_or("CORE_CONTRACT_VIOLATION")?;
        for row in rows {
            if row["revision"] == plan.head {
                let id = row["snapshotId"]
                    .as_str()
                    .filter(|v| uuid(v))
                    .ok_or("CORE_CONTRACT_VIOLATION")?;
                return Ok(id.to_owned());
            }
        }
        match page["nextAfterId"].as_str() {
            None if page["nextAfterId"].is_null() => break,
            Some(next) if uuid(next) && after.as_deref().is_none_or(|old| next > old) => {
                after = Some(next.to_owned())
            }
            _ => return Err("CORE_CONTRACT_VIOLATION".into()),
        }
    }
    Err("MODEL_BASE_SNAPSHOT_UNAVAILABLE".into())
}

fn document(
    host: &mut CoreHost,
    plan: &Plan,
    snapshot: Option<&str>,
    revision: &str,
) -> Result<Value, String> {
    let params = match snapshot {
        Some(id) => json!({"documentId":plan.document,"snapshotId":id}),
        None => json!({"documentId":plan.document}),
    };
    let doc = read(host, plan, "document.read", params)?;
    if doc["documentId"] != plan.document
        || doc["revision"] != revision
        || doc["kind"] != "scene3d"
        || doc["schemaVersion"] != 1
        || doc["versionId"].as_str().is_none_or(|id| !uuid(id))
        || !doc["body"]["resources"].is_array()
        || !doc["body"]["objects"].is_array()
    {
        return Err("MODEL_DOCUMENT_MISMATCH".into());
    }
    Ok(doc)
}

fn asset(
    host: &mut CoreHost,
    plan: &Plan,
    snapshot: Option<&str>,
    revision: &str,
) -> Result<Value, String> {
    let params = match snapshot {
        Some(id) => json!({"assetId":plan.asset.to_string(),"snapshotId":id}),
        None => json!({"assetId":plan.asset.to_string()}),
    };
    let data = read(host, plan, "asset.read", params)?;
    let source = &data["source"];
    let provenance = &data["metadata"]["provenance"];
    // 此入口只接当前生成资源；跨项目复用/派生需要额外来源令牌，不能从摘要推断许可。
    if data["assetId"] != plan.asset.to_string()
        || data["versionId"] != plan.version
        || data["headRevision"] != revision
        || data["hash"] != plan.hash
        || data["contentHash"] != plan.hash
        || data["byteLength"] != plan.size.to_string()
        || data["mediaType"] != "model/gltf-binary"
        || data["localOnly"] != true
        || data["metadata"]["assetType"] != "model"
        || data["metadata"]["model"]["originalHash"] != plan.hash
        || source["kind"] != "generated"
        || source["displayName"].as_str().is_none_or(str::is_empty)
        || provenance["sourceKind"] != "generated"
        || provenance["sourceName"] != source["displayName"]
        || provenance["sourceHash"] != plan.hash
        || provenance["localOnly"] != true
        || data["license"]["identifier"]
            .as_str()
            .is_none_or(str::is_empty)
        || provenance["licenseId"] != data["license"]["identifier"]
    {
        return Err("MODEL_ASSET_MISMATCH".into());
    }
    Ok(data)
}

fn resource(plan: &Plan, a: &Value) -> Value {
    json!({"id":plan.asset.to_string(),"version":plan.version,"mediaType":"model/gltf-binary",
        "sha256":plan.hash,"bytes":plan.size,"license":{"source":a["source"]["displayName"],"rights":a["license"]["identifier"]}})
}
fn object(plan: &Plan, id: Uuid) -> Value {
    json!({"id":id.to_string(),"name":plan.name,"kind":"model",
        "transform":{"translation":[0.0,0.0,0.0],"rotation":[0.0,0.0,0.0,1.0],"scale":[1,1,1]},
        "model":{"resourceId":plan.asset.to_string()}})
}

// 根据基线构造唯一允许的差异；同 ID 的旧资源绝不能被新版覆盖。
fn expected_body(plan: &Plan, before: &Value, row: &Value) -> Result<(Value, bool), String> {
    let mut body = before["body"].clone();
    let resources = body["resources"]
        .as_array()
        .ok_or("MODEL_DOCUMENT_MISMATCH")?;
    let matches: Vec<_> = resources
        .iter()
        .filter(|r| r["id"] == plan.asset.to_string())
        .collect();
    if matches.len() > 1 || matches.first().is_some_and(|v| *v != row) {
        return Err("MODEL_RESOURCE_CONFLICT".into());
    }
    if let Some(id) = plan.object {
        if matches.len() != 1 {
            return Err("SCENE3D_RESOURCE_MISSING".into());
        }
        let objects = body["objects"]
            .as_array_mut()
            .ok_or("MODEL_DOCUMENT_MISMATCH")?;
        if objects.iter().any(|o| o["id"] == id.to_string()) {
            return Err("OBJECT_ALREADY_EXISTS".into());
        }
        objects.push(object(plan, id));
        objects.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        Ok((body, true))
    } else if matches.is_empty() {
        let resources = body["resources"]
            .as_array_mut()
            .ok_or("MODEL_DOCUMENT_MISMATCH")?;
        resources.push(row.clone());
        resources.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        Ok((body, true))
    } else {
        Ok((body, false))
    }
}

fn verify(
    host: &mut CoreHost,
    plan: &Plan,
    receipt: &Value,
    prior: Option<(Value, Value)>,
) -> Result<String, String> {
    let base = check(plan)?;
    let revision = author_transaction::receipt(receipt)?;
    if revision != (base + 1).to_string()
        || receipt["transactionId"].as_str().is_none_or(|v| !uuid(v))
    {
        return Err("MODEL_COMMIT_RECEIPT_INVALID".into());
    }
    let snapshot = receipt["snapshotId"]
        .as_str()
        .filter(|v| uuid(v))
        .ok_or("MODEL_COMMIT_RECEIPT_INVALID")?;
    let (before, base_asset) = match prior {
        Some(v) => v,
        None => {
            let base_id = base_snapshot(host, plan)?;
            (
                document(host, plan, Some(&base_id), &plan.head)?,
                asset(host, plan, Some(&base_id), &plan.head)?,
            )
        }
    };
    let after = document(host, plan, Some(snapshot), &revision)?;
    let saved_asset = asset(host, plan, Some(snapshot), &revision)?;
    let mut first = base_asset.clone();
    let mut second = saved_asset.clone();
    first
        .as_object_mut()
        .ok_or("MODEL_ASSET_MISMATCH")?
        .remove("headRevision");
    second
        .as_object_mut()
        .ok_or("MODEL_ASSET_MISMATCH")?
        .remove("headRevision");
    if first != second {
        return Err("MODEL_ASSET_MISMATCH".into());
    }
    let (wanted, changed) = expected_body(plan, &before, &resource(plan, &base_asset))?;
    if !changed || after["body"] != wanted {
        return Err("MODEL_COMMIT_CONTENT_MISMATCH".into());
    }
    Ok(revision)
}

/// 仅查询原提交号及其历史快照；未查到不能推断没有发生，也不能重新提交。
pub(crate) fn recover(host: &mut CoreHost, plan: &Plan) -> Result<String, String> {
    check(plan)?;
    let receipt = lookup(host, plan)?
        .ok_or_else(|| format!("MODEL_COMMIT_OUTCOME_UNKNOWN ({})", plan.request))?;
    verify(host, plan, &receipt, None)
}

/// 用户明确选择登记或放置后调用一次；提交结果含糊时只核对原号。
pub(crate) fn apply(host: &mut CoreHost, plan: &Plan) -> Result<String, String> {
    check(plan)?;
    if let Some(receipt) = lookup(host, plan)? {
        return verify(host, plan, &receipt, None);
    }
    let project = read(host, plan, "project.read", json!({}))?;
    if project["id"] != plan.project || project["headRevision"] != plan.head {
        return Err("REVISION_CONFLICT".into());
    }
    if project["schemaCatalogHash"] != plan.registry {
        return Err("REGISTRY_MISMATCH".into());
    }
    let before = document(host, plan, None, &plan.head)?;
    let a = asset(host, plan, None, &plan.head)?;
    // 原件正式登记、放置前重新验证字节，不能只凭列表元数据确认资源可用。
    super::library::Entry::parse(&a)
        .ok_or("MODEL_ASSET_MISMATCH")?
        .load(&plan.head, &a, |hash, n| host.model_blob(hash, n))?;
    let row = resource(plan, &a);
    let (wanted, changed) = expected_body(plan, &before, &row)?;
    if !changed {
        let current = read(host, plan, "project.read", json!({}))?;
        if current["id"] != plan.project || current["headRevision"] != plan.head {
            return Err("REVISION_CONFLICT".into());
        }
        if current["schemaCatalogHash"] != plan.registry {
            return Err("REGISTRY_MISMATCH".into());
        }
        return Ok(plan.head.clone());
    }
    let (op, path, params) = if let Some(id) = plan.object {
        (
            "scene3d.object.add",
            "/objects",
            json!({"documentId":plan.document,"expectedRegistryHash":plan.registry,"object":object(plan,id)}),
        )
    } else {
        (
            "scene3d.resource.attach",
            "/resources",
            json!({"documentId":plan.document,"expectedRegistryHash":plan.registry,
            "assetId":plan.asset.to_string(),"expectedVersionId":plan.version}),
        )
    };
    let proposal = call(host, plan, Uuid::new_v4(), op, Some(&plan.head), params).map_err(text)?;
    if proposal["status"] == "conflict" {
        return Err(proposal["reasonCode"]
            .as_str()
            .unwrap_or("REVISION_CONFLICT")
            .to_owned());
    }
    if proposal["status"] != "proposed"
        || proposal["baseRevision"] != plan.head
        || proposal["registryHash"] != plan.registry
        || proposal["normalizedOperations"]
            != json!([{"kind":"set_field","documentId":plan.document,"path":path,"value":wanted[&path[1..]]}])
    {
        return Err("MODEL_PROPOSAL_MISMATCH".into());
    }
    let proposal_id = proposal["proposalId"]
        .as_str()
        .filter(|v| uuid(v))
        .ok_or("MODEL_PROPOSAL_MISMATCH")?;
    let proposal_hash = proposal["proposalHash"]
        .as_str()
        .filter(|v| hash(v))
        .ok_or("MODEL_PROPOSAL_MISMATCH")?;
    let validated = call(
        host,
        plan,
        Uuid::new_v4(),
        "document.validate",
        Some(&plan.head),
        json!({"proposalId":proposal_id,"proposalHash":proposal_hash}),
    )
    .map_err(text)?;
    if validated["baseRevision"] != plan.head
        || validated["registryHash"] != plan.registry
        || !validated["readSet"].as_array().is_some_and(|v| {
            v.iter()
                .any(|r| r["documentId"] == plan.document && r["versionId"] == before["versionId"])
        })
        || validated["writeSet"] != json!([{"documentId":plan.document,"path":path}])
    {
        return Err("MODEL_VALIDATION_MISMATCH".into());
    }
    let validated_hash = validated["validatedHash"]
        .as_str()
        .filter(|v| hash(v))
        .ok_or("MODEL_VALIDATION_MISMATCH")?;
    match call(
        host,
        plan,
        plan.request,
        "document.commit",
        Some(&plan.head),
        json!({"proposalId":proposal_id,"validatedHash":validated_hash}),
    ) {
        Ok(receipt) => verify(host, plan, &receipt, Some((before, a)))
            .map_err(|e| format!("MODEL_COMMIT_VERIFY_UNKNOWN ({}): {e}", plan.request)),
        Err(Failure::Known(e)) => Err(e),
        Err(Failure::Unknown(e)) => recover(host, plan).map_err(|reason| {
            format!(
                "MODEL_COMMIT_OUTCOME_UNKNOWN ({}): {e}; {reason}",
                plan.request
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        let id = |n: &str| Uuid::parse_str(n).unwrap();
        Plan {
            project: "11111111-1111-4111-8111-111111111111".into(),
            head: "3".into(),
            registry: format!("sha256:{}", "a".repeat(64)),
            document: "22222222-2222-4222-8222-222222222222".into(),
            version: "33333333-3333-4333-8333-333333333333".into(),
            hash: format!("sha256:{}", "b".repeat(64)),
            name: "模型".into(),
            asset: id("44444444-4444-4444-8444-444444444444"),
            request: id("55555555-5555-4555-8555-555555555555"),
            size: 10,
            object: None,
        }
    }

    #[test]
    fn resource_never_replaces_existing_row() {
        let p = plan();
        let row = json!({"id":p.asset.to_string(),"version":p.version,"sha256":p.hash});
        let empty = json!({"body":{"resources":[],"objects":[]}});
        assert_eq!(
            expected_body(&p, &empty, &row).unwrap().0["resources"],
            json!([row])
        );
        let existing = json!({"body":{"resources":[row],"objects":[]}});
        assert!(!expected_body(&p, &existing, &row).unwrap().1);
        let mut other = row.clone();
        other["version"] = json!("other");
        assert_eq!(
            expected_body(&p, &existing, &other).unwrap_err(),
            "MODEL_RESOURCE_CONFLICT"
        );
    }

    #[test]
    fn placing_requires_bound_resource_and_fresh_object() {
        let mut p = plan();
        p.object = Some(Uuid::parse_str("66666666-6666-4666-8666-666666666666").unwrap());
        let row = json!({"id":p.asset.to_string(),"version":p.version});
        let empty = json!({"body":{"resources":[],"objects":[]}});
        assert_eq!(
            expected_body(&p, &empty, &row).unwrap_err(),
            "SCENE3D_RESOURCE_MISSING"
        );
        let prior = json!({"body":{"resources":[row],"objects":[]}});
        let (body, changed) = expected_body(&p, &prior, &row).unwrap();
        assert!(changed);
        assert_eq!(
            body["objects"][0]["model"]["resourceId"],
            p.asset.to_string()
        );
        let duplicate =
            json!({"body":{"resources":[row],"objects":[object(&p,p.object.unwrap())]}});
        assert_eq!(
            expected_body(&p, &duplicate, &row).unwrap_err(),
            "OBJECT_ALREADY_EXISTS"
        );
    }
}
