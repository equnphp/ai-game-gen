//! 玩家固定正文的单文档复核；地图块和实际角色净空由调用方另行验证。
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use super::INVALID;

type Result<T> = std::result::Result<T, &'static str>;

// 冻结 Schema 的引用全部是本地定义，不允许校验期间访问外部资源。
struct NoExternalSchema;
impl jsonschema::Retrieve for NoExternalSchema {
    fn retrieve(
        &self,
        _: &jsonschema::Uri<String>,
    ) -> std::result::Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err("external schema retrieval disabled".into())
    }
}

fn schema() -> Result<&'static jsonschema::Validator> {
    static VALIDATOR: OnceLock<std::result::Result<jsonschema::Validator, ()>> = OnceLock::new();
    VALIDATOR
        .get_or_init(|| {
            let schema: Value = serde_json::from_str(include_str!(
                "../../../native/core/schema/motion/motion-space.schema.json"
            ))
            .map_err(|_| ())?;
            jsonschema::draft202012::options()
                .with_retriever(NoExternalSchema)
                .build(&schema)
                .map_err(|_| ())
        })
        .as_ref()
        .map_err(|_| INVALID)
}

fn uuid(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            14 => c == b'4',
            19 => matches!(c, b'8' | b'9' | b'a' | b'b'),
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
        })
}

// 与 Core 的 Unicode 标量规则一致，不用平台相关的空白分类代替。
fn valid_name(value: &Value) -> bool {
    let Some(value) = value.as_str() else {
        return false;
    };
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let whitespace = |c: char| {
        matches!(c as u32,
        0x09..=0x0d | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a |
        0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
    };
    if whitespace(first) {
        return false;
    }
    let mut last = first;
    let mut count = 1usize;
    for c in chars {
        last = c;
        count += 1;
    }
    count <= 80
        && !whitespace(last)
        && !value
            .chars()
            .any(|c| matches!(c as u32, 0..=0x1f | 0x7f..=0x9f))
}

fn table<'a>(body: &'a Value, key: &str) -> Result<&'a Map<String, Value>> {
    body.get(key).and_then(Value::as_object).ok_or(INVALID)
}

fn text<'a>(row: &'a Value, key: &str) -> Result<&'a str> {
    row.get(key).and_then(Value::as_str).ok_or(INVALID)
}

fn target<'a>(rows: &'a Map<String, Value>, id: &str) -> Result<&'a Value> {
    if !uuid(id) {
        return Err(INVALID);
    }
    rows.get(id).ok_or(INVALID)
}

fn integers(row: &Value, keys: &[&str]) -> Result<()> {
    for key in keys {
        let n = row.get(*key).ok_or(INVALID)?;
        // JSON Schema 的 integer 可能接受 1.0；Core 只接受整数存储类型。
        if !n.is_i64() && !n.is_u64() {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn response_allowed(role: &str, response: &str) -> bool {
    match role {
        "decor" => response == "ignore",
        "sensor" => matches!(response, "trigger" | "ignore"),
        "solid" | "gate" => matches!(response, "block" | "ignore"),
        _ => false,
    }
}

/// 只校验 motion.space 正文及其内部引用，不替代地图外键和运行净空验证。
pub(super) fn validate(entry: &str, body: &Value) -> Result<()> {
    if !uuid(entry) || !schema()?.is_valid(body) || !valid_name(&body["name"]) {
        return Err(INVALID);
    }
    integers(body, &["cellMm", "tickHz"])?;
    let zones = table(body, "zones")?;
    let actors = table(body, "actors")?;
    let anchors = table(body, "anchors")?;
    let shapes = table(body, "shapes")?;
    let flows = table(body, "flows")?;

    // 文档 ID 和五类对象 ID 共用唯一域，不能仅验证各表内的唯一性。
    let mut ids = BTreeSet::new();
    ids.insert(entry);
    for rows in [zones, actors, anchors, shapes, flows] {
        for (id, row) in rows {
            if !uuid(id) || !ids.insert(id.as_str()) || !valid_name(&row["name"]) {
                return Err(INVALID);
            }
        }
    }

    let entry_zone = text(body, "entryZoneId")?;
    target(zones, entry_zone)?;
    let mut maps = BTreeSet::new();
    for zone in zones.values() {
        integers(zone, &["neighbors"])?;
        let map_id = text(&zone["map"], "id")?;
        if !uuid(map_id)
            || !maps.insert(map_id)
            || !uuid(text(zone, "layerId")?)
            || !uuid(text(zone, "planeId")?)
        {
            return Err(INVALID);
        }
    }
    for actor in actors.values() {
        integers(
            actor,
            &[
                "radiusMm",
                "heightMm",
                "speedMmPerSec",
                "accelMmPerSec2",
                "brakeMmPerSec2",
            ],
        )?;
        let spawn = target(anchors, text(actor, "spawnId")?)?;
        if text(spawn, "role")? != "spawn" || text(spawn, "zoneId")? != entry_zone {
            return Err(INVALID);
        }
    }
    for anchor in anchors.values() {
        integers(anchor, &["xMm", "zMm", "yawMilliDeg"])?;
        target(zones, text(anchor, "zoneId")?)?;
    }
    for shape in shapes.values() {
        integers(shape, &["xMm", "zMm"])?;
        if text(shape, "kind")? == "box" {
            integers(shape, &["widthMm", "depthMm", "yawMilliDeg"])?;
        } else {
            integers(shape, &["radiusMm"])?;
        }
        target(zones, text(shape, "zoneId")?)?;
        let role = text(shape, "role")?;
        if (role != "gate" && shape["open"].as_bool().ok_or(INVALID)?)
            || !response_allowed(role, text(shape, "defaultResponse")?)
        {
            return Err(INVALID);
        }
        for (actor, response) in table(shape, "responses")? {
            target(actors, actor)?;
            if !response_allowed(role, response.as_str().ok_or(INVALID)?) {
                return Err(INVALID);
            }
        }
    }

    let mut terminal = BTreeMap::<(&str, &str, &str), &Value>::new();
    let mut gate_writes = BTreeMap::<(&str, &str, &str, &str), bool>::new();
    for flow in flows.values() {
        let actor = text(flow, "actorId")?;
        let source = text(flow, "sourceId")?;
        let event = text(flow, "event")?;
        target(actors, actor)?;
        let shape = target(shapes, source)?;
        let role = text(shape, "role")?;
        let sensor = matches!(event, "enter" | "exit");
        if (sensor && role != "sensor") || (!sensor && !matches!(role, "solid" | "gate")) {
            return Err(INVALID);
        }
        let response = table(shape, "responses")?
            .get(actor)
            .unwrap_or(&shape["defaultResponse"])
            .as_str()
            .ok_or(INVALID)?;
        if response != if sensor { "trigger" } else { "block" } {
            return Err(INVALID);
        }
        let action = &flow["action"];
        match text(action, "type")? {
            "signal" => {
                if !valid_name(&action["label"]) {
                    return Err(INVALID);
                }
            }
            "setOpen" => {
                let gate = text(action, "gateId")?;
                if text(target(shapes, gate)?, "role")? != "gate" {
                    return Err(INVALID);
                }
                let open = action["open"].as_bool().ok_or(INVALID)?;
                if gate_writes
                    .insert((actor, source, event, gate), open)
                    .is_some_and(|old| old != open)
                {
                    return Err(INVALID);
                }
            }
            "checkpoint" => {
                let anchor = target(anchors, text(action, "anchorId")?)?;
                if text(anchor, "role")? != "checkpoint"
                    || text(anchor, "zoneId")? != text(shape, "zoneId")?
                {
                    return Err(INVALID);
                }
            }
            "transfer" => {
                let anchor = target(anchors, text(action, "arrivalId")?)?;
                if text(anchor, "role")? != "arrival"
                    || text(anchor, "zoneId")? == text(shape, "zoneId")?
                {
                    return Err(INVALID);
                }
            }
            "complete" => (),
            _ => return Err(INVALID),
        }
        if matches!(text(action, "type")?, "complete" | "transfer")
            && terminal
                .insert((actor, source, event), action)
                .is_some_and(|old| old != action)
        {
            return Err(INVALID);
        }
    }
    Ok(())
}
