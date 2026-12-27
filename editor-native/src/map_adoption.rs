//! 将作者明确选择的独立地形范围一次性提交给工程。原草稿保留对象和关卡语义。
use crate::{
    map_draft_store::Scope,
    text_map::{Draft, Preview, Tile},
};
use gamegen_editor_native::{core_host::CoreHost, request};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;
#[path = "map_receipt.rs"]
mod map_receipt;
#[path = "map_playback.rs"]
pub(crate) mod playback;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdoptionState {
    Never,
    Current { revision: String },
    Changed { revision: String },
    Absent { revision: String },
    Existing,
    Unavailable,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Observation {
    pub scope: Scope,
    pub token: String,
    pub head: String,
    pub state: AdoptionState,
}

pub const CATALOG: &str = "sha256:670664d189c59131d3fb2e54b74ef7b5e1b6f4dc7452cd6018dc00de4d0d2f19";
pub const EXPORT_CATALOG: &str =
    "sha256:3e3149a321ea5ffcc145a9a090f4bdce55bb7f3e299ecf3cf7b942905a0541b4";
pub const PUBLIC_CATALOG:&str="sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
// 动画作者注册继承公开地图与导出 Schema，目录正文仍由实际 Core 逐项验证。
pub const ANIMATION_CATALOG: &str =
    "sha256:361baf52af192cf0ba35d001ef787259787fea450c04423e8d859f191f6bc950";
pub const ANIMATION_TINT_CATALOG: &str =
    "sha256:610a1735717e1d8b0a65f79e0149bf6249fabdecdce8885877b46d8b5f1c8586";
pub const MOTION_CATALOG: &str =
    "sha256:cd2acbb864af9922b349c081a319c0fe5a9bcabd33ea6ca8a52c570459dfff75";
const MOTION_BODY_SCHEMA: &str =
    "sha256:de547ed22b378b06dafe1a8921c0f49dd152e950a01ead8ba1bcc557c20b7183";
pub fn supports_catalog(hash: &Value) -> bool {
    // 子注册只是待核对候选；写入和试玩入口仍必须核对实际目录与父子关系。
    matches!(hash.as_str(), Some(CATALOG | EXPORT_CATALOG | PUBLIC_CATALOG | ANIMATION_CATALOG | ANIMATION_TINT_CATALOG | MOTION_CATALOG))
}

fn catalog_identity_matches(catalog: &Value, expected: &Value) -> bool {
    if !supports_catalog(expected) { return false; }
    if expected.as_str() != Some(MOTION_CATALOG) {
        // 既有注册仍要求工程身份与主目录完全相等。
        return &catalog["schemaCatalogHash"] == expected;
    }
    if catalog["schemaCatalogHash"] != ANIMATION_TINT_CATALOG { return false; }
    let Some(items) = catalog["items"].as_array() else { return false };
    let mut rows = items.iter().filter(|item| item["kind"] == "motion.space" && item["schemaVersion"] == 1);
    let Some(row) = rows.next() else { return false };
    rows.next().is_none()
        && row["registryHash"] == MOTION_CATALOG
        && row["baseRegistryHash"] == ANIMATION_TINT_CATALOG
        && row["bodySchemaHash"] == MOTION_BODY_SCHEMA
}

const MOTION_SCHEMA_BYTES: &[u8] =
    include_bytes!("../../native/core/schema/motion/motion-space.schema.json");

fn motion_description_matches(row: &Value, description: &Value) -> bool {
    if description["kind"] != "motion.space" || description["schemaVersion"] != 1
        || description["namespace"] != "document" || description["status"] != "implemented"
        || description["registryHash"] != MOTION_CATALOG
        || description["bodySchemaHash"] != MOTION_BODY_SCHEMA
        || description["baseRegistryHash"] != ANIMATION_TINT_CATALOG
        || format!("sha256:{:x}", Sha256::digest(MOTION_SCHEMA_BYTES)) != MOTION_BODY_SCHEMA
    { return false; }
    let Some(schema) = description.get("schemaJson").filter(|v| v.is_object()) else { return false };
    // 目录和描述不能用同一份被改写的 Schema 相互证明。比对随编辑器编入的登记原件。
    let Ok(expected) = serde_json::from_slice::<Value>(MOTION_SCHEMA_BYTES) else { return false };
    let mut listed = description.clone();
    let Some(object) = listed.as_object_mut() else { return false };
    object.remove("schemaJson");
    if schema != &expected || &listed != row { return false; }
    let mut canonical = schema.clone();
    canonical.sort_all_objects();
    let Ok(bytes) = serde_json::to_vec(&canonical) else { return false };
    description["schemaHash"] == format!("sha256:{:x}", Sha256::digest(bytes))
}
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

pub(crate) fn check_catalog(
    host: &mut CoreHost,
    project: &str,
    expected: &Value,
) -> Result<(), String> {
    let mut catalog = request(
        host,
        "schema.catalog.list",
        Some(project),
        None,
        json!({"after":null,"limit":100}),
    )?;
    if expected.as_str() == Some(MOTION_CATALOG) {
        // 子行可能不在首页；每页都绑定同一父目录，游标重复或预算耗尽均不推断为不存在。
        let first = catalog["items"].as_array().ok_or("缺少实际文档目录")?;
        if first.len() > 100 { return Err("文档目录分页超出上限".into()); }
        let mut all = first.clone();
        let mut seen = HashSet::new();
        loop {
            if catalog["schemaCatalogHash"] != ANIMATION_TINT_CATALOG || all.len() > 4096 {
                return Err("当前 Core 未启用地图注册表".into());
            }
            let next = catalog.get("nextAfter").ok_or("文档目录缺少分页标记")?;
            if next.is_null() { break; }
            let cursor = next.as_str().filter(|v| !v.is_empty()).ok_or("文档目录游标无效")?;
            if !seen.insert(cursor.to_owned()) || seen.len() > 64 {
                return Err("文档目录分页无效".into());
            }
            catalog = request(host, "schema.catalog.list", Some(project), None,
                json!({"after":cursor,"limit":100}))?;
            let page = catalog["items"].as_array().ok_or("缺少实际文档目录")?;
            if page.len() > 100 || all.len().saturating_add(page.len()) > 4096 {
                return Err("文档目录分页超出上限".into());
            }
            all.extend(page.iter().cloned());
        }
        catalog["items"] = Value::Array(all);
    }
    let items = catalog["items"].as_array().ok_or("缺少实际文档目录")?;
    if !catalog_identity_matches(&catalog, expected) {
        return Err("当前 Core 未启用地图注册表".into());
    }
    if expected.as_str() == Some(MOTION_CATALOG) {
        let row = items.iter().find(|item| item["kind"] == "motion.space" && item["schemaVersion"] == 1)
            .ok_or("Core 未登记运动文档")?;
        let description = request(host, "schema.describe", Some(project), None,
            json!({"kind":"motion.space","schemaVersion":1}))?;
        if !motion_description_matches(row, &description) {
            return Err("Core 的运动注册目录与实际描述不一致".into());
        }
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

#[cfg(test)]
mod catalog_tests {
    use super::*;

    fn child_catalog() -> Value {
        json!({"schemaCatalogHash": ANIMATION_TINT_CATALOG, "items": [{
            "kind":"motion.space", "schemaVersion":1, "registryHash":MOTION_CATALOG,
            "baseRegistryHash":ANIMATION_TINT_CATALOG, "bodySchemaHash":MOTION_BODY_SCHEMA
        }]})
    }

    #[test]
    fn child_requires_exact_parent_and_unique_registered_row() {
        let expected = json!(MOTION_CATALOG);
        let catalog = child_catalog();
        assert!(supports_catalog(&expected));
        assert!(catalog_identity_matches(&catalog, &expected));
        for field in ["registryHash", "baseRegistryHash", "bodySchemaHash", "kind", "schemaVersion"] {
            let mut changed = catalog.clone();
            changed["items"][0][field] = json!("different");
            assert!(!catalog_identity_matches(&changed, &expected), "{field}");
        }
        let mut wrong_parent = catalog.clone();
        wrong_parent["schemaCatalogHash"] = json!(PUBLIC_CATALOG);
        assert!(!catalog_identity_matches(&wrong_parent, &expected));
        let mut duplicate = catalog.clone();
        duplicate["items"].as_array_mut().unwrap().push(catalog["items"][0].clone());
        assert!(!catalog_identity_matches(&duplicate, &expected));
        assert!(!catalog_identity_matches(&json!({"schemaCatalogHash":ANIMATION_TINT_CATALOG,"items":[]}), &expected));
    }

    #[test]
    fn old_catalogs_still_require_exact_identity() {
        for old in [CATALOG, EXPORT_CATALOG, PUBLIC_CATALOG, ANIMATION_CATALOG, ANIMATION_TINT_CATALOG] {
            assert!(catalog_identity_matches(&json!({"schemaCatalogHash":old}), &json!(old)));
            assert!(!catalog_identity_matches(&json!({"schemaCatalogHash":MOTION_CATALOG}), &json!(old)));
        }
        assert!(!catalog_identity_matches(&json!({"schemaCatalogHash":"unknown"}), &json!("unknown")));
    }

    #[test]
    fn child_description_must_match_row_and_actual_schema_bytes() {
        let mut schema: Value = serde_json::from_slice(MOTION_SCHEMA_BYTES).unwrap();
        schema.sort_all_objects();
        let hash = format!("sha256:{:x}", Sha256::digest(serde_json::to_vec(&schema).unwrap()));
        let row = json!({"kind":"motion.space","schemaVersion":1,"namespace":"document",
            "status":"implemented","registryHash":MOTION_CATALOG,"bodySchemaHash":MOTION_BODY_SCHEMA,
            "baseRegistryHash":ANIMATION_TINT_CATALOG,"schemaHash":hash.clone()});
        let description = json!({"kind":"motion.space","schemaVersion":1,"namespace":"document",
            "status":"implemented","registryHash":MOTION_CATALOG,"bodySchemaHash":MOTION_BODY_SCHEMA,
            "baseRegistryHash":ANIMATION_TINT_CATALOG,"schemaHash":hash,"schemaJson":schema});
        assert!(motion_description_matches(&row, &description));
        for field in ["kind","schemaVersion","namespace","status","registryHash","baseRegistryHash","bodySchemaHash","schemaHash","schemaJson"] {
            let mut bad = description.clone(); bad[field] = json!("different");
            assert!(!motion_description_matches(&row, &bad), "{field}");
        }
        let mut bad = description.clone(); bad["schemaJson"]["type"] = json!("array");
        assert!(!motion_description_matches(&row, &bad));
        assert!(!motion_description_matches(&json!({"schemaHash":"wrong"}), &description));
    }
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
    let revision = crate::author_transaction::lookup(host, &scope.project, commit_id)?;
    let operations = params["operations"].as_array().ok_or("缺少预期地图操作")?;
    map_receipt::classify(operations, documents, revision)
}

pub fn adopt(host: &mut CoreHost, scope: &Scope, draft: &Draft) -> Result<String, String> {
    let project = Some(scope.project.as_str());
    let params = json!({"operations":operations(scope, draft)?});
    let commit_id = commit_identity(scope, draft, &params)?;
    if let Some(revision) = crate::author_transaction::lookup(host, &scope.project, commit_id)? {
        return Ok(revision);
    }
    let info = request(host, "project.read", project, None, json!({}))?;
    if info["headRevision"] != draft.base_revision
        || !supports_catalog(&info["schemaCatalogHash"])
        || info["formatVersion"] != 2
        || !info["readOnlyReasons"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err("工程修订或写入能力有变化，请重新核对草稿".into());
    }
    check_catalog(host, &scope.project, &info["schemaCatalogHash"])?;
    crate::author_transaction::commit(
        host,
        &scope.project,
        &draft.base_revision,
        commit_id,
        params,
    )
}
