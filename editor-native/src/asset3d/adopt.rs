//! 将已生成的 GLB 暂存为工程资产；提交结果不明时只核对原请求，不重复创建。
use crate::{author_transaction, core_host::CoreHost};
use serde_json::{Value, json};
use uuid::Uuid;

const CHUNK: usize = 1_048_576;

// 已收到明确拒绝才能清理暂存；传输错误或含糊回执保留原身份和上传。
enum Failure {
    Known(String),
    Unknown(String),
}

fn call(
    host: &mut CoreHost,
    project: &str,
    revision: Option<&str>,
    request_id: Uuid,
    op: &str,
    params: Value,
) -> Result<Value, Failure> {
    let mut message = json!({"protocolVersion":"1.1","requestId":request_id.to_string(),
        "op":op,"projectId":project,"params":params});
    if let Some(head) = revision {
        message["expectedRevision"] = json!(head);
    }
    let reply = loop {
        match host.request(&message) {
            Err(error) if error.starts_with("CORE_RESULT_PENDING (") => continue,
            Err(error) => return Err(Failure::Unknown(format!("{op} ({request_id}): {error}"))),
            Ok(reply) => break reply,
        }
    };
    if reply["ok"] == true {
        return Ok(reply["data"].clone());
    }
    if reply["ok"] != false {
        return Err(Failure::Unknown(format!(
            "{op} ({request_id}): CORE_CONTRACT_VIOLATION"
        )));
    }
    let Some(code) = reply["error"]["code"].as_str() else {
        return Err(Failure::Unknown(format!(
            "{op} ({request_id}): CORE_CONTRACT_VIOLATION"
        )));
    };
    if matches!(code, "COMMIT_OUTCOME_UNKNOWN" | "IO_ERROR")
        || reply["error"]["outcome"] == "submitted_unknown"
    {
        return Err(Failure::Unknown(format!("{op} ({request_id}): {code}")));
    }
    Err(Failure::Known(code.to_owned()))
}

fn current_head(host: &mut CoreHost, project: &str, head: &str) -> Result<(), Failure> {
    let info = call(
        host,
        project,
        None,
        Uuid::new_v4(),
        "project.read",
        json!({}),
    )?;
    if info["id"] != project || info["headRevision"].as_str().is_none() {
        return Err(Failure::Known("CORE_CONTRACT_VIOLATION".into()));
    }
    if info["headRevision"] != head {
        return Err(Failure::Known("REVISION_CONFLICT".into()));
    }
    Ok(())
}

// 旧回执没有 assetPlans；只能用原快照证明该版本存在并匹配，不能声称已核计划版本。
fn valid_uuid(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let id = Uuid::parse_str(text).ok()?;
    (id.get_version_num() == 4 && id.to_string() == text).then(|| text.to_owned())
}

fn planned_version(plans: &Value, asset: Uuid) -> Result<String, String> {
    let rows = plans.as_array().ok_or("MODEL_ASSET_PLAN_INVALID")?;
    if rows.len() != 1 || rows[0]["proposedAssetId"] != asset.to_string() {
        return Err("MODEL_ASSET_PLAN_INVALID".into());
    }
    valid_uuid(&rows[0]["plannedVersionId"]).ok_or_else(|| "MODEL_ASSET_PLAN_INVALID".into())
}

fn lookup_receipt(host: &mut CoreHost, project: &str, id: Uuid) -> Result<Option<Value>, String> {
    let saved = call(
        host,
        project,
        None,
        Uuid::new_v4(),
        "request.lookup",
        json!({"targetRequestId":id.to_string()}),
    )
    .map_err(|error| match error {
        Failure::Known(error) | Failure::Unknown(error) => error,
    })?;
    if saved["status"] == "not_found" {
        return Ok(None);
    }
    if saved["status"] != "SUCCEEDED"
        || saved["op"] != "document.commit"
        || saved["result"]["requestId"] != id.to_string()
        || saved["result"]["op"] != "document.commit"
        || saved["result"]["ok"] != true
    {
        return Err("MODEL_COMMIT_RECEIPT_INVALID".into());
    }
    Ok(Some(saved["result"]["data"].clone()))
}

fn verify_receipt(
    host: &mut CoreHost,
    project: &str,
    asset: Uuid,
    model: &super::Model,
    receipt: &Value,
    proposal_version: Option<&str>,
) -> Result<String, String> {
    // receipt 同时验证 durable、transactionId、snapshotId 和规范修订号。
    let revision = author_transaction::receipt(receipt)?;
    let snapshot = valid_uuid(&receipt["snapshotId"]).ok_or("MODEL_COMMIT_RECEIPT_INVALID")?;
    valid_uuid(&receipt["transactionId"]).ok_or("MODEL_COMMIT_RECEIPT_INVALID")?;
    let receipt_version = if let Some(plans) = receipt.get("assetPlans") {
        Some(planned_version(plans, asset)?)
    } else {
        None
    };
    if proposal_version.is_some()
        && receipt_version.as_deref().is_some()
        && proposal_version != receipt_version.as_deref()
    {
        return Err("MODEL_ASSET_PLAN_INVALID".into());
    }
    let expected_version = proposal_version.or(receipt_version.as_deref());
    let saved = call(
        host,
        project,
        None,
        Uuid::new_v4(),
        "asset.read",
        json!({"assetId":asset.to_string(),"snapshotId":snapshot}),
    )
    .map_err(|error| match error {
        Failure::Known(error) | Failure::Unknown(error) => error,
    })?;
    let version = valid_uuid(&saved["versionId"]).ok_or("MODEL_CONTENT_MISMATCH")?;
    let name = format!("{}.glb", model.name().chars().take(76).collect::<String>());
    let hash = model.hash();
    let preflight = model.metadata().map_err(str::to_owned)?;
    let settings = json!({"settingsKind":"model.gltf.import","settingsVersion":1,"values":{
        "sourceFormat":"gltf2","sourceVersion":"2.0","unitScale":1,"sourceYAxis":"up",
        "sourceRotationUnit":"radian","selectedAnimations":[],"selectedSkins":[],
        "includeEvents":true,"includeAttachments":true,"boneNameMap":[],"animationNameMap":[],
        "weightPolicy":"preserve","texturePolicy":"reject","maxTriangles":600000,"maxTextureBytes":0
    }});
    let provenance = json!({"sourceKind":"generated","sourceName":name,"sourceHash":hash,
        "licenseId":"unknown","attribution":"","commercialUse":"unknown","localOnly":true});
    if expected_version.is_some_and(|planned| planned != version)
        || saved["assetId"] != asset.to_string()
        || saved["headRevision"] != revision
        || saved["hash"] != hash
        || saved["contentHash"] != hash
        || saved["byteLength"] != model.glb.len().to_string()
        || saved["mediaType"] != "model/gltf-binary"
        || saved["localOnly"] != true
        || saved["source"] != json!({"kind":"generated","displayName":name})
        || saved["license"] != json!({"identifier":"unknown","status":"unknown"})
        || saved["metadata"]["name"] != name
        || saved["metadata"]["logicalPath"] != format!("/Generated/{asset}")
        || saved["metadata"]["tags"] != json!([])
        || saved["metadata"]["favorite"] != false
        || saved["metadata"]["assetType"] != "model"
        || saved["metadata"]["importSettings"] != settings
        || saved["metadata"]["provenance"] != provenance
        || saved["metadata"]["model"] != preflight
        || preflight["originalHash"] != hash
    {
        return Err("MODEL_CONTENT_MISMATCH".into());
    }
    Ok(revision)
}

fn recover_with_plan(
    host: &mut CoreHost,
    project: &str,
    asset: Uuid,
    id: Uuid,
    model: &super::Model,
    planned: Option<&str>,
) -> Result<String, String> {
    let receipt = lookup_receipt(host, project, id)?
        .ok_or_else(|| format!("MODEL_COMMIT_OUTCOME_UNKNOWN ({id})"))?;
    verify_receipt(host, project, asset, model, &receipt, planned)
}

/// 只读取原提交回执和原快照；未知或不匹配时不上传、不重提。
pub(crate) fn recover(
    host: &mut CoreHost,
    project: &str,
    asset: Uuid,
    id: Uuid,
    model: &super::Model,
) -> Result<String, String> {
    recover_with_plan(host, project, asset, id, model, None)
}

/// 使用调用方指定的资产与提交身份，把真实 GLB 保存到资源库，不修改场景。
pub(crate) fn adopt(
    host: &mut CoreHost,
    project: &str,
    head: &str,
    asset: Uuid,
    id: Uuid,
    model: &super::Model,
) -> Result<String, String> {
    // 初次提交前查持久回执；结果未知的调用必须由调用方转入 recover。
    if let Some(receipt) = lookup_receipt(host, project, id)? {
        return verify_receipt(host, project, asset, model, &receipt, None);
    }
    if asset.get_version_num() != 4 || id.get_version_num() != 4 {
        return Err("INVALID_MESSAGE".into());
    }
    if model.glb.is_empty() || model.glb.len() > 64 * 1024 * 1024 {
        return Err("LIMIT_EXCEEDED".into());
    }
    let base_name: String = model.name().chars().take(76).collect();
    let name = format!("{base_name}.glb");
    if base_name.trim().is_empty()
        || name.len() > 255
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err("INVALID_NAME".into());
    }
    let hash = model.hash();
    let preflight = model.metadata().map_err(str::to_owned)?;
    if preflight["originalHash"] != hash {
        return Err("HASH_MISMATCH".into());
    }
    let mut upload: Option<String> = None;
    let result = (|| -> Result<String, Failure> {
        current_head(host, project, head)?;
        let size = model.glb.len().to_string();
        let begin = call(
            host,
            project,
            None,
            Uuid::new_v4(),
            "asset.upload_begin",
            json!({
                "assetId":asset.to_string(),"byteLength":size,"mediaType":"model/gltf-binary",
                "source":{"kind":"generated","displayName":name},
                "license":{"identifier":"unknown","status":"unknown"},"expectedHash":hash
            }),
        )?;
        let upload_id = begin["uploadId"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .filter(|id| id.get_version_num() == 4)
            .map(|id| id.to_string())
            .ok_or_else(|| Failure::Unknown("MODEL_UPLOAD_ID_UNKNOWN".into()))?;
        upload = Some(upload_id.clone());
        if begin["chunkBytes"] != CHUNK || begin["nextOffset"] != "0" {
            return Err(Failure::Known("CORE_CONTRACT_VIOLATION".into()));
        }
        for (index, block) in model.glb.chunks(CHUNK).enumerate() {
            let offset = index
                .checked_mul(CHUNK)
                .ok_or_else(|| Failure::Known("LIMIT_EXCEEDED".into()))?
                as u64;
            loop {
                match host.upload_write(&upload_id, offset, block) {
                    Err(error) if error.starts_with("CORE_RESULT_PENDING (") => continue,
                    // 块写入异常可能已经生效；不要取消未知状态的上传。
                    Err(error) => {
                        return Err(Failure::Unknown(format!(
                            "MODEL_UPLOAD_OUTCOME_UNKNOWN ({upload_id}@{offset}): {error}"
                        )));
                    }
                    Ok(_) => break,
                }
            }
        }
        let ready = call(
            host,
            project,
            None,
            Uuid::new_v4(),
            "asset.upload_finish",
            json!({"uploadId":upload_id}),
        )?;
        if ready["state"] != "READY" || ready["contentHash"] != hash || ready["byteLength"] != size
        {
            return Err(Failure::Known("HASH_MISMATCH".into()));
        }
        // 上传期间其他写入可能改变版本；提案自身仍绑定相同的 expectedRevision。
        current_head(host, project, head)?;
        let metadata = json!({
            "name":name,"logicalPath":format!("/Generated/{asset}"),"tags":[],"favorite":false,
            "assetType":"model",
            "importSettings":{"settingsKind":"model.gltf.import","settingsVersion":1,"values":{
                "sourceFormat":"gltf2","sourceVersion":"2.0","unitScale":1,"sourceYAxis":"up",
                "sourceRotationUnit":"radian","selectedAnimations":[],"selectedSkins":[],
                "includeEvents":true,"includeAttachments":true,"boneNameMap":[],"animationNameMap":[],
                "weightPolicy":"preserve","texturePolicy":"reject","maxTriangles":600000,"maxTextureBytes":0
            }},
            "model":preflight,
            "provenance":{"sourceKind":"generated","sourceName":name,"sourceHash":hash,
                "licenseId":"unknown","attribution":"","commercialUse":"unknown","localOnly":true}
        });
        let proposal = call(
            host,
            project,
            Some(head),
            Uuid::new_v4(),
            "document.propose",
            json!({"operations":[{"kind":"attach_asset","uploadId":upload_id,"metadata":metadata}]}),
        )?;
        // 本次提案只能对应目标资产的一条计划版本。
        let planned = planned_version(&proposal["assetPlans"], asset).map_err(Failure::Known)?;
        let proposal_id = proposal["proposalId"]
            .as_str()
            .ok_or_else(|| Failure::Known("CORE_CONTRACT_VIOLATION".into()))?;
        let proposal_hash = proposal["proposalHash"]
            .as_str()
            .ok_or_else(|| Failure::Known("CORE_CONTRACT_VIOLATION".into()))?;
        if proposal["baseRevision"] != head {
            return Err(Failure::Known("REVISION_CONFLICT".into()));
        }
        let validated = call(
            host,
            project,
            Some(head),
            Uuid::new_v4(),
            "document.validate",
            json!({"proposalId":proposal_id,"proposalHash":proposal_hash}),
        )?;
        let validated_hash = validated["validatedHash"]
            .as_str()
            .ok_or_else(|| Failure::Known("CORE_CONTRACT_VIOLATION".into()))?;
        // 唯一持久写请求使用调用方的 id；不明时不能用新 id 重新提交。
        let commit = call(
            host,
            project,
            Some(head),
            id,
            "document.commit",
            json!({"proposalId":proposal_id,"validatedHash":validated_hash}),
        );
        match commit {
            Ok(data) => verify_receipt(host, project, asset, model, &data, Some(&planned)).map_err(
                |error| Failure::Unknown(format!("MODEL_COMMIT_VERIFY_FAILED ({id}): {error}")),
            ),
            Err(Failure::Unknown(error)) => {
                recover_with_plan(host, project, asset, id, model, Some(&planned)).map_err(
                    |reason| {
                        Failure::Unknown(format!(
                            "MODEL_COMMIT_OUTCOME_UNKNOWN ({id}): {error}; {reason}"
                        ))
                    },
                )
            }
            Err(error) => Err(error),
        }
    })();
    match result {
        Ok(revision) => Ok(revision),
        Err(Failure::Unknown(error)) => match upload {
            Some(upload_id) => Err(format!("{error}; MODEL_UPLOAD_RETAINED ({upload_id})")),
            None => Err(error),
        },
        Err(Failure::Known(error)) => {
            if let Some(upload_id) = upload {
                if call(
                    host,
                    project,
                    None,
                    Uuid::new_v4(),
                    "asset.upload_cancel",
                    json!({"uploadId":upload_id}),
                )
                .is_err()
                {
                    return Err(format!(
                        "{error}; MODEL_UPLOAD_CLEANUP_UNKNOWN ({upload_id})"
                    ));
                }
            }
            Err(error)
        }
    }
}
