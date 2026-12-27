//! 从采用回执锁定的工程版本读取全部地形。可交互标记属于本次试玩，不能进入工程地形回执。
use super::{AdoptionState, MOTION_CATALOG, Observation, Scope, check_catalog, inspect, operations, supports_catalog};
use crate::{
    core_host::CoreHost,
    map_draft_store::Store,
    request,
    text_map::{Draft, Preview, Tile},
};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

const MISMATCH: &str = "MAP_PREVIEW_SNAPSHOT_MISMATCH";

/// 只有同一份工程、分支、草稿字节、文档修订及本次捕获都核对通过才交给窗口。
pub(crate) struct Terrain {
    pub source: Observation,
    pub manifest: String,
    pub cells: Vec<u8>,
}

fn decode(
    draft: &Draft,
    ops: &[Value],
    documents: &[Value],
    head: &str,
    mut fetch: impl FnMut(&str) -> Result<Value, String>,
) -> Result<Vec<u8>, String> {
    let parsed = Preview::read(draft);
    let width = parsed.rows.first().ok_or(MISMATCH)?.len();
    let height = parsed.rows.len();
    let mut cells = vec![None; width * height];
    let mut has_definition = false;
    let mut has_navigation = false;
    for op in ops {
        let id = op["documentId"].as_str().ok_or(MISMATCH)?;
        let row = documents
            .iter()
            .find(|row| row["id"] == id)
            .ok_or(MISMATCH)?;
        let actual = fetch(id)?;
        let body = &actual["body"];
        // 预期操作只包含本编辑器生成的单层有限地形。逐文档检查可拒绝缺块、跨层、错代和未知规则。
        if actual["documentId"] != id
            || actual["revision"] != head
            || actual["schemaVersion"] != 1
            || actual["kind"] != op["documentKind"]
            || actual["versionId"] != row["versionId"]
            || !actual["versionId"].is_string()
            || actual["contentHash"] != row["contentHash"]
            || body != &op["body"]
        {
            return Err(MISMATCH.into());
        }
        match actual["kind"].as_str() {
            Some("map.definition") if !has_definition => has_definition = true,
            Some("map.navigation") if !has_navigation => has_navigation = true,
            Some("map.chunk") => {
                for (key, cell) in body["cells"].as_object().ok_or(MISMATCH)? {
                    let mut parts = key.split(',');
                    let mut coord = || {
                        parts
                            .next()
                            .and_then(|v| v.parse::<usize>().ok())
                            .ok_or(MISMATCH)
                    };
                    let (x, y) = (coord()?, coord()?);
                    if x >= width || y >= height || parts.next() != cell["layerId"].as_str() {
                        return Err(MISMATCH.into());
                    }
                    let walkable = cell["walkable"].as_bool().ok_or(MISMATCH)?;
                    if cells[y * width + x].replace(u8::from(walkable)).is_some() {
                        return Err(MISMATCH.into());
                    }
                }
            }
            _ => return Err(MISMATCH.into()),
        }
    }
    if !has_definition || !has_navigation || parsed.issue.is_some() {
        return Err(MISMATCH.into());
    }
    let terrain = cells
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(MISMATCH)?;
    for (tile, &cost) in parsed.rows.iter().flatten().zip(&terrain) {
        if (cost == 0) != matches!(tile, Tile::Wall | Tile::Door | Tile::Chest) {
            return Err(MISMATCH.into());
        }
    }
    Ok(terrain)
}

/// 捕获只发生在点按试玩时。复制完本局所需数据就释放，不占用整个窗口生命周期。
pub(crate) fn capture(
    host: &mut CoreHost,
    root: &Path,
    source: &Observation,
    documents: &[Value],
) -> Result<Terrain, String> {
    let Observation {
        scope,
        token,
        head,
        state,
    } = source;
    let Scope {
        project, branch, ..
    } = scope;
    let store = Store::for_projects(root)?;
    let (draft, digest) = store.load(scope)?.ok_or(MISMATCH)?;
    if &digest != token
        || !matches!(state, AdoptionState::Current { .. })
        || inspect(host, scope, &draft, documents)? != *state
    {
        return Err(MISMATCH.into());
    }
    let ops = operations(scope, &draft)?;
    let lock = request(
        host,
        "snapshot.capture",
        Some(project),
        Some(head),
        json!({"purpose":"preview","label":"RPG"}),
    )?;
    let consumer = lock["consumerId"].as_str().ok_or(MISMATCH)?;
    let result = (|| {
        let snapshot = lock["snapshotId"].as_str().ok_or(MISMATCH)?;
        let manifest = lock["manifestHash"].as_str().ok_or(MISMATCH)?;
        if lock["projectId"] != *project
            || lock["branchId"] != *branch
            || lock["headRevision"] != *head
            || !supports_catalog(&lock["schemaCatalogHash"])
            || Uuid::parse_str(snapshot).is_err()
            || !manifest
                .strip_prefix("sha256:")
                .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(MISMATCH.into());
        }
        if lock["schemaCatalogHash"] == MOTION_CATALOG {
            // 快照的子注册必须回查实际目录，不能仅凭允许列表中的哈希启动试玩。
            check_catalog(host, project, &lock["schemaCatalogHash"])?;
        }
        let cells = decode(&draft, &ops, documents, head, |id| {
            request(
                host,
                "document.read",
                Some(project),
                None,
                json!({"snapshotId":snapshot,"documentId":id}),
            )
        })?;
        // 工作线程读到末尾再核一次，抵御另一窗口换稿或更新工程头。
        if store.load(scope)?.is_none_or(|(_, hash)| hash != *token) {
            return Err(MISMATCH.into());
        }
        let latest = request(host, "project.read", Some(project), None, json!({}))?;
        if latest["headRevision"] != *head
            || (lock["schemaCatalogHash"] == MOTION_CATALOG
                && latest["schemaCatalogHash"] != lock["schemaCatalogHash"])
        {
            return Err(MISMATCH.into());
        }
        Ok(Terrain {
            source: source.clone(),
            manifest: manifest.into(),
            cells,
        })
    })();
    let released = request(
        host,
        "snapshot.release",
        Some(project),
        None,
        json!({"consumerId":consumer}),
    )?;
    if released["released"] != true {
        return Err("MAP_PREVIEW_RELEASE_FAILED".into());
    }
    result
}

#[cfg(test)]
#[path = "map_playback_tests.rs"]
mod tests;
