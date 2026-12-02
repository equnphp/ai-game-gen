//! 资源写入统一使用 Core 的暂存、提案、校验和持久提交。读取文件时只持有一个分块。
use gamegen_editor_native::{
    core_host::{CoreHost, open_selected_file},
    request,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub fn browse(
    host: &CoreHost,
    root: &Path,
    directory: &str,
    project: &str,
    branch: &str,
) -> Result<Vec<Value>, String> {
    // 一个目录视图绑定一个 SQLite 读快照。结束后释放独立会话，让连续刷新不会耗尽读游标。
    let mut reader = host.sibling(root)?;
    let opened = request(
        &mut reader,
        "project.open",
        None,
        None,
        json!({"directory":directory,"mode":"read_only"}),
    )?;
    if opened["projectId"] != project || opened["branchId"] != branch {
        return Err("PROJECT_CHANGED".into());
    }
    let items = crate::asset_catalog::list(&mut reader, project)?;
    reader.shutdown()?;
    Ok(items)
}

fn stage(
    host: &mut CoreHost,
    project: &str,
    path: &Path,
    uploads: &mut Vec<String>,
) -> Result<Value, String> {
    let mut file = open_selected_file(path)?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if size > 64 * 1024 * 1024 {
        return Err("LIMIT_EXCEEDED".into());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("INVALID_NAME")?;
    let asset = Uuid::new_v4().to_string();
    let begin = request(
        host,
        "asset.upload_begin",
        Some(project),
        None,
        json!({
            "assetId":asset,"byteLength":size.to_string(),"mediaType":"application/octet-stream",
            "source":{"kind":"local_file","displayName":name},"license":{"identifier":"unknown","status":"unknown"}
        }),
    )?;
    let upload = begin["uploadId"]
        .as_str()
        .ok_or("CORE_CONTRACT_VIOLATION")?
        .to_owned();
    uploads.push(upload.clone());
    if begin["chunkBytes"] != 1048576 || begin["nextOffset"] != "0" {
        return Err("CORE_CONTRACT_VIOLATION".into());
    }
    let mut digest = Sha256::new();
    let mut offset = 0u64;
    let mut buffer = vec![0; 1048576];
    while offset < size {
        let count = (size - offset).min(buffer.len() as u64) as usize;
        let block = &mut buffer[..count];
        file.read_exact(block).map_err(|e| e.to_string())?;
        loop {
            match host.upload_write(&upload, offset, block) {
                Err(e) if e.starts_with("CORE_RESULT_PENDING (") => continue,
                result => {
                    result?;
                    break;
                }
            }
        }
        digest.update(&*block);
        offset += count as u64;
    }
    if file.read(&mut buffer[..1]).map_err(|e| e.to_string())? != 0 {
        return Err("FILE_CHANGED".into());
    }
    let hash = format!("sha256:{:x}", digest.finalize());
    let ready = request(
        host,
        "asset.upload_finish",
        Some(project),
        None,
        json!({"uploadId":upload}),
    )?;
    if ready["state"] != "READY"
        || ready["contentHash"] != hash
        || ready["byteLength"] != size.to_string()
    {
        return Err("HASH_MISMATCH".into());
    }
    // 通用导入保留原始字节；类型语义和商用授权只能由专门的解码或确权流程给出。
    Ok(json!({"kind":"attach_asset","uploadId":upload,"metadata":{
        "name":name.chars().take(80).collect::<String>(),"logicalPath":format!("/Imported/{asset}"),"tags":[],"favorite":false,
        "assetType":"binary","importSettings":{"settingsKind":"binary.default","settingsVersion":1,"values":{}},
        "provenance":{"sourceKind":"local_file","sourceName":name,"sourceHash":hash,"licenseId":"unknown","attribution":"","commercialUse":"unknown","localOnly":true}
    }}))
}

pub fn import(
    host: &mut CoreHost,
    project: &str,
    head: &str,
    files: &[PathBuf],
    id: Uuid,
) -> Result<String, String> {
    if files.is_empty() || files.len() > 64 {
        return Err("LIMIT_EXCEEDED".into());
    }
    if let Some(revision) = crate::author_transaction::lookup(host, project, id)? {
        return Ok(revision);
    }
    let mut uploads = Vec::new();
    let result = (|| {
        let ops = files
            .iter()
            .map(|p| stage(host, project, p, &mut uploads))
            .collect::<Result<Vec<_>, _>>()?;
        crate::author_transaction::commit(host, project, head, id, json!({"operations":ops}))
    })();
    if result.is_err() {
        // 在确认没有提交后清理仍属本次的上传。未知结果保留原请求身份供恢复。
        if let Some(revision) = crate::author_transaction::lookup(host, project, id)? {
            return Ok(revision);
        }
        for upload in uploads {
            request(
                host,
                "asset.upload_cancel",
                Some(project),
                None,
                json!({"uploadId":upload}),
            )?;
        }
    }
    result
}
