use gamegen_editor_native::{core_host::CoreHost, request};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const GRAPH_1: &str = include_str!("../../native/engine/node-catalog.json");
const GRAPH_2: &str = include_str!("../../native/engine/node-runtime-projection.json");
const SCHEMA_1: &str = include_str!("../../native/core/schema/documents_v2.schema.json");
const SCHEMA_2: &str = include_str!("../../native/engine/graph2-author.schema.json");
const REGISTRY_A: &str = include_str!("../../native/core/schema/legacy-registry.preimage.json");
const REGISTRY_B: &str = include_str!("../../native/core/schema/st01-registry.preimage.json");
const REGISTRY_C: &str =
    include_str!("../../native/core/schema/text-map/map-registry.preimage.json");
const INVALID_CATALOG: &str = "GRAPH_CATALOG_INVALID";
const MISMATCH: &str = "GRAPH_CATALOG_MISMATCH";
const UNAVAILABLE: &str = "GRAPH_CATALOG_UNAVAILABLE";

/// 返回已核对节点描述。游戏图按编译目录分派，助手工作流只披露可编写的编辑器本地域。
pub fn nodes(host: &mut CoreHost, project: &str) -> Result<Vec<Value>, String> {
    let project = Some(project);
    let info = request(host, "project.read", project, None, json!({}))?;
    if info["formatVersion"] != 2 {
        return Err(UNAVAILABLE.into());
    }
    let active = info["schemaCatalogHash"].as_str().ok_or(INVALID_CATALOG)?;
    if ![
        digest(REGISTRY_A),
        digest(REGISTRY_B),
        digest(REGISTRY_C),
        crate::map_adoption::EXPORT_CATALOG.to_owned(),
        crate::map_adoption::PUBLIC_CATALOG.to_owned(),
        crate::map_adoption::ANIMATION_CATALOG.to_owned(),
        crate::map_adoption::ANIMATION_TINT_CATALOG.to_owned(),
    ]
    .iter()
    .any(|id| id == active)
    {
        return Err(MISMATCH.into());
    }
    let listings = registered_graphs(host, project, active)?;
    let capabilities = request(
        host,
        "core.capabilities",
        project,
        None,
        json!({"includeNodeCatalogs":true}),
    )
    .map_err(|code| {
        if matches!(
            code.as_str(),
            "INVALID_MESSAGE" | "UNSUPPORTED" | "UNSUPPORTED_METHOD"
        ) {
            UNAVAILABLE.to_owned()
        } else {
            code
        }
    })?;
    let profiles = capabilities["nodeCatalogs"].as_array().ok_or(UNAVAILABLE)?;
    let frozen = decode(REGISTRY_B)?;
    let expected = frozen["compileProfiles"]
        .as_array()
        .ok_or(INVALID_CATALOG)?;
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for profile in profiles {
        let id = profile["compileProfileId"]
            .as_str()
            .ok_or(INVALID_CATALOG)?;
        if !seen.insert(id) {
            return Err(INVALID_CATALOG.into());
        }
        // 未登记 profile 不会沿用相似名字或当前宿主的另一份目录。
        let Some(expected) = expected
            .iter()
            .find(|entry| entry["compileProfileId"] == id)
        else {
            continue;
        };
        let schema_version = expected["graphSchemaVersion"]
            .as_u64()
            .ok_or(INVALID_CATALOG)?;
        if profile["graphSchemaVersion"] != schema_version
            || profile["catalogHash"] != expected["catalogHash"]
        {
            return Err(MISMATCH.into());
        }
        let Some(schema_hash) = listings
            .iter()
            .find_map(|(version, hash)| (*version == schema_version).then_some(hash))
        else {
            continue;
        };
        let required = string_set(&profile["requiredCapabilities"])?;
        let (embedded, base_capability) = match schema_version {
            1 => (GRAPH_1, "graph1.base.v1"),
            2 => (GRAPH_2, "graph2.events.v1"),
            _ => continue,
        };
        if !required.contains(base_capability) {
            continue;
        }
        let catalog = decode(embedded)?;
        let catalog_hash = json_digest(&catalog)?;
        if profile["catalogHash"] != catalog_hash {
            return Err(MISMATCH.into());
        }
        verify_author_schema(host, project, schema_version, schema_hash)?;
        let mut node_ids = BTreeSet::new();
        for node in catalog["nodes"].as_array().ok_or(INVALID_CATALOG)? {
            let node_id = node["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or(INVALID_CATALOG)?;
            let node_version = node["version"]
                .as_u64()
                .filter(|&v| v != 0)
                .ok_or(INVALID_CATALOG)?;
            if !node_ids.insert((node_id, node_version)) {
                return Err(INVALID_CATALOG.into());
            }
            let schemas = node["supportedGraphSchemas"]
                .as_array()
                .ok_or(INVALID_CATALOG)?;
            if !schemas.iter().any(|version| version == schema_version) {
                continue;
            }
            let mut node_requirements = if schema_version == 2 {
                string_set(&node["requiredCapabilities"])?
            } else {
                BTreeSet::from([base_capability])
            };
            // Graph1 冻结目录没有逐节点能力字段；其实际 AUDIO_PLAY 指令仍要求同一音源能力。
            if node_id == "audio.play" {
                node_requirements.insert("audio.source.play.v1");
            }
            if node_requirements.is_subset(&required) {
                rows.push(row(
                    node,
                    schema_version,
                    &catalog_hash,
                    schema_hash,
                    Some(id),
                    &node_requirements,
                )?);
            }
            // Core 作者校验允许编辑器本地工作流使用这一子集，编译器的 ST01 则仅供 game_client 行为图。
            if schema_version == 2
                && (node["effect"] == "pure"
                    || matches!(
                        node_id,
                        "variable.read" | "variable.write" | "flow.branch" | "flow.sequence"
                    ))
            {
                rows.push(row(
                    node,
                    schema_version,
                    &catalog_hash,
                    schema_hash,
                    None,
                    &BTreeSet::new(),
                )?);
            }
        }
    }
    if rows.is_empty() {
        return Err(UNAVAILABLE.into());
    }
    let current = request(host, "project.read", project, None, json!({}))?;
    if current["schemaCatalogHash"] != active || current["headRevision"] != info["headRevision"] {
        return Err("GRAPH_CATALOG_PROJECT_CHANGED".into());
    }
    Ok(rows)
}

fn registered_graphs(
    host: &mut CoreHost,
    project: Option<&str>,
    active: &str,
) -> Result<Vec<(u64, String)>, String> {
    let mut cursor = Value::Null;
    let mut visited = BTreeSet::new();
    let mut listings = Vec::new();
    loop {
        let data = request(
            host,
            "schema.catalog.list",
            project,
            None,
            json!({"after":cursor,"limit":100}),
        )?;
        if data["schemaCatalogHash"] != active {
            return Err(MISMATCH.into());
        }
        for item in data["items"].as_array().ok_or(INVALID_CATALOG)? {
            if item["kind"] != "graph" || item["status"] != "implemented" {
                continue;
            }
            let version = item["schemaVersion"].as_u64().ok_or(INVALID_CATALOG)?;
            let hash = item["schemaHash"].as_str().ok_or(INVALID_CATALOG)?;
            if listings.iter().any(|(seen, _)| version == *seen) {
                return Err(INVALID_CATALOG.into());
            }
            listings.push((version, hash.to_owned()));
        }
        match data.get("nextAfter") {
            Some(Value::Null) => return Ok(listings),
            Some(Value::String(next)) if visited.len() < 64 && visited.insert(next.clone()) => {
                cursor = Value::String(next.clone());
            }
            _ => return Err(INVALID_CATALOG.into()),
        }
    }
}

fn verify_author_schema(
    host: &mut CoreHost,
    project: Option<&str>,
    version: u64,
    listed: &str,
) -> Result<(), String> {
    let description = request(
        host,
        "schema.describe",
        project,
        None,
        json!({"kind":"graph","schemaVersion":version}),
    )?;
    let schema = if version == 1 {
        let legacy = decode(SCHEMA_1)?;
        let mut graph = legacy["oneOf"]
            .as_array()
            .and_then(|branches| {
                branches.iter().find(|schema| {
                    schema["properties"]["kind"]["const"] == "graph"
                        && schema["properties"]["schemaVersion"]["const"] == 1
                })
            })
            .cloned()
            .ok_or(INVALID_CATALOG)?;
        graph["$defs"] = legacy["$defs"].clone();
        graph
    } else {
        decode(SCHEMA_2)?
    };
    if description["status"] != "implemented"
        || description["kind"] != "graph"
        || description["schemaVersion"] != version
        || description["schemaHash"] != listed
        || description["schemaJson"] != schema
        || json_digest(&schema)? != listed
    {
        return Err(MISMATCH.into());
    }
    Ok(())
}

fn row(
    node: &Value,
    version: u64,
    catalog: &str,
    schema: &str,
    profile: Option<&str>,
    requirements: &BTreeSet<&str>,
) -> Result<Value, String> {
    let mut entry = node.as_object().ok_or(INVALID_CATALOG)?.clone();
    let domain = if profile.is_some() {
        "game_client"
    } else {
        "editor_local"
    };
    entry.insert("executionDomain".into(), json!(domain));
    entry.insert(
        "graphType".into(),
        json!(if profile.is_some() {
            "behavior"
        } else {
            "workflow"
        }),
    );
    entry.insert("graphSchemaVersion".into(), json!(version));
    entry.insert("catalogHash".into(), json!(catalog));
    entry.insert("schemaHash".into(), json!(schema));
    entry.insert("compileProfileId".into(), json!(profile));
    entry.insert("authoringOnly".into(), json!(profile.is_none()));
    entry.insert("requiredCapabilities".into(), json!(requirements));
    Ok(Value::Object(entry))
}

fn string_set(value: &Value) -> Result<BTreeSet<&str>, String> {
    let values = value.as_array().ok_or(INVALID_CATALOG)?;
    let strings: Option<BTreeSet<&str>> = values.iter().map(Value::as_str).collect();
    strings
        .filter(|strings| strings.len() == values.len())
        .ok_or_else(|| INVALID_CATALOG.to_owned())
}

fn decode(value: &str) -> Result<Value, String> {
    serde_json::from_str(value).map_err(|_| INVALID_CATALOG.to_owned())
}

fn digest(value: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(value.as_bytes()))
}

fn json_digest(value: &Value) -> Result<String, String> {
    fn canonical(value: &Value) -> Result<Value, String> {
        match value {
            // 两套绑定合同均为整数数值；先拒绝需要另一套浮点规范化口径的输入。
            Value::Number(n) if !n.is_i64() && !n.is_u64() => Err(INVALID_CATALOG.into()),
            Value::Object(object) => {
                let sorted = object.iter().collect::<std::collections::BTreeMap<_, _>>();
                sorted
                    .into_iter()
                    .map(|(key, value)| Ok((key.clone(), canonical(value)?)))
                    .collect::<Result<serde_json::Map<String, Value>, String>>()
                    .map(Value::Object)
            }
            Value::Array(items) => items
                .iter()
                .map(canonical)
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            primitive => Ok(primitive.clone()),
        }
    }
    let encoded = serde_json::to_string(&canonical(value)?).map_err(|_| INVALID_CATALOG)?;
    Ok(digest(&encoded))
}
