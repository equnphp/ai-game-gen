//! 将作者明确选择的独立地形范围一次性提交给工程。原草稿保留对象和关卡语义。
use crate::{
    map_draft_store::Scope,
    text_map::{Draft, Preview, Tile},
};
use gamegen_editor_native::{core_host::CoreHost, request, request_with_id};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;
#[path = "map_receipt.rs"]
mod map_receipt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdoptionState {
    Never,
    Current { revision: String },
    Changed { revision: String },
    Absent { revision: String },
    Existing,
    Unavailable,
}

#[derive(Clone)]
pub struct Observation {
    pub scope: Scope,
    pub token: String,
    pub head: String,
    pub state: AdoptionState,
}

pub const CATALOG: &str = "sha256:670664d189c59131d3fb2e54b74ef7b5e1b6f4dc7452cd6018dc00de4d0d2f19";
const KINDS: [&str; 5] = [
    "map.definition",
    "map.chunk",
    "map.navigation",
    "asset.atlas",
    "asset.tileset",
];
const CHUNK: usize = 32;

fn stable_id(scope: &Scope, role: &str) -> Uuid {
    // 草稿 ID、工程和分支共同确定身份。修改布局不会给同一地图分配第二批对象。
    let digest = Sha256::digest(format!(
        "gg-map-adopt-v1/{}/{}/{}/{role}",
        scope.project, scope.branch, scope.draft
    ));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}
fn reference(id: Uuid, kind: &str) -> Value {
    json!({"kind":"document","type":kind,"id":id.to_string(),"scopeDocumentId":null})
}
fn create(id: Uuid, kind: &str, body: Value) -> Value {
    json!({"kind":"create_document","documentKind":kind,"schemaVersion":1,"documentId":id.to_string(),"body":body})
}
fn operations(scope: &Scope, draft: &Draft) -> Result<Vec<Value>, String> {
    let parsed = Preview::read(draft);
    if parsed.issue.is_some() || parsed.rows.is_empty() {
        return Err("请先修正字符布局和图例".into());
    }
    let map = stable_id(scope, "map");
    let navigation = stable_id(scope, "navigation");
    let layer = stable_id(scope, "layer").to_string();
    let plane = stable_id(scope, "plane").to_string();
    let mut chunks = BTreeMap::<(usize, usize), Map<String, Value>>::new();
    for (y, row) in parsed.rows.iter().enumerate() {
        for (x, tile) in row.iter().enumerate() {
            // 门和箱体在基础通行面阻挡移动；此处不写入未经绑定的开门、奖励或出生行为。
            let walkable = !matches!(tile, Tile::Wall | Tile::Door | Tile::Chest);
            chunks.entry((x/CHUNK,y/CHUNK)).or_default().insert(format!("{x},{y},{layer}"),
                json!({"height":0,"walkable":walkable,"terrain":if walkable {"ground"}else{"blocked"},
                    "tile":null,"tileId":null,"layerId":layer}));
        }
    }
    if chunks.len() + 2 > 64 {
        return Err("地图超过一次工程事务的操作上限".into());
    }
    let mut ops = Vec::new();
    let mut refs = Vec::new();
    for ((x, y), cells) in chunks {
        let id = stable_id(scope, &format!("chunk/{x}/{y}"));
        refs.push(reference(id, "map.chunk"));
        ops.push(create(
            id,
            "map.chunk",
            json!({"map":reference(map,"map.definition"),"coord":{"x":x,"y":y},
            "cells":cells,"placements":{},"regions":{}}),
        ));
    }
    ops.push(create(
        navigation,
        "map.navigation",
        json!({"agentProfiles":{},"links":{},"invalidSurface":"block"}),
    ));
    ops.push(create(map,"map.definition",json!({"projection":if draft.isometric{"isometric"}else{"orthographic"},
        "tileSize":{"x":32,"y":32},"bounds":{"x":0,"y":0,"z":parsed.rows[0].len(),"w":parsed.rows.len()},
        "chunkSize":CHUNK,"layers":{(layer):{"name":"Ground","planeId":plane,"z":0,"visible":true}},
        "planes":{(plane):{"name":"Ground","baseHeight":0}},"chunks":refs,
        "navigation":reference(navigation,"map.navigation"),"world":null})));
    Ok(ops)
}

pub(crate) fn check_catalog(host: &mut CoreHost, project: &str) -> Result<(), String> {
    let catalog = request(
        host,
        "schema.catalog.list",
        Some(project),
        None,
        json!({"after":null,"limit":100}),
    )?;
    let items = catalog["items"].as_array().ok_or("缺少实际文档目录")?;
    if catalog["schemaCatalogHash"] != CATALOG {
        return Err("当前 Core 未启用地图注册表".into());
    }
    for kind in KINDS {
        let item = items
            .iter()
            .find(|item| item["kind"] == kind && item["schemaVersion"] == 1)
            .ok_or("Core 未登记全部地图文档")?;
        let schema = request(
            host,
            "schema.describe",
            Some(project),
            None,
            json!({"kind":kind,"schemaVersion":1}),
        )?;
        if schema["kind"] != kind
            || schema["schemaVersion"] != 1
            || schema["status"] != "implemented"
            || schema["schemaHash"].as_str().is_none()
            || schema["schemaHash"] != item["schemaHash"]
        {
            return Err("Core 的文档目录与实际描述不一致".into());
        }
    }
    Ok(())
}

fn receipt(data: &Value) -> Result<String, String> {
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

fn lookup(host: &mut CoreHost, project: &str, id: Uuid) -> Result<Option<String>, String> {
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
    if saved["op"] != "document.commit"
        || saved["status"] != "SUCCEEDED"
        || saved["result"]["requestId"] != id.to_string()
        || saved["result"]["op"] != "document.commit"
        || saved["result"]["ok"] != true
    {
        return Err("原地图提交的回执无法核对".into());
    }
    receipt(&saved["result"]["data"]).map(Some)
}

fn commit_identity(scope: &Scope, draft: &Draft, params: &Value) -> Result<Uuid, String> {
    // 沿用首次交付的请求字节和命名规则，使升级前已提交的草稿也能找回回执。
    let encoded = serde_json::to_vec(params).map_err(|e| e.to_string())?;
    Ok(stable_id(
        scope,
        &format!(
            "commit/{}/{:x}",
            draft.base_revision,
            Sha256::digest(&encoded)
        ),
    ))
}

pub fn inspect(
    host: &mut CoreHost,
    scope: &Scope,
    draft: &Draft,
    documents: &[Value],
) -> Result<AdoptionState, String> {
    let params = json!({"operations":operations(scope, draft)?});
    let commit_id = commit_identity(scope, draft, &params)?;
    let revision = lookup(host, &scope.project, commit_id)?;
    let operations = params["operations"].as_array().ok_or("缺少预期地图操作")?;
    map_receipt::classify(operations, documents, revision)
}

pub fn adopt(host: &mut CoreHost, scope: &Scope, draft: &Draft) -> Result<String, String> {
    let project = Some(scope.project.as_str());
    let base = Some(draft.base_revision.as_str());
    let params = json!({"operations":operations(scope, draft)?});
    let commit_id = commit_identity(scope, draft, &params)?;
    if let Some(revision) = lookup(host, &scope.project, commit_id)? {
        return Ok(revision);
    }
    let info = request(host, "project.read", project, None, json!({}))?;
    if info["headRevision"] != draft.base_revision
        || info["schemaCatalogHash"] != CATALOG
        || info["formatVersion"] != 2
        || !info["readOnlyReasons"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err("工程修订或写入能力有变化，请重新核对草稿".into());
    }
    check_catalog(host, &scope.project)?;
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
        Err(error) => lookup(host, &scope.project, commit_id)?.ok_or(error),
    }
}
