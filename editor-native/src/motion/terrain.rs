//! 将已核固定版本的单区地图投影为静态通行网格，不补全缺失数据。
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MISSING: &str = "MOVE_CAPABILITY_MISSING";
type Result<T> = std::result::Result<T, &'static str>;

fn uuid(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
        && b.iter().enumerate().all(|(i, &v)| {
            [8, 13, 18, 23].contains(&i) || v.is_ascii_digit() || (b'a'..=b'f').contains(&v)
        })
}

fn id(value: &Value) -> Result<&str> {
    value.as_str().filter(|v| uuid(v)).ok_or(MISSING)
}

fn reference<'a>(value: &'a Value, kind: &str) -> Result<&'a str> {
    let object = value.as_object().ok_or(MISSING)?;
    if object.len() != 4
        || value["kind"] != "document"
        || value["type"] != kind
        || !object.get("scopeDocumentId").is_some_and(Value::is_null)
    {
        return Err(MISSING);
    }
    id(&value["id"])
}

fn body<'a>(docs: &BTreeMap<&str, &'a Value>, key: &str, kind: &str) -> Result<&'a Value> {
    let document = *docs.get(key).ok_or(MISSING)?;
    if document["documentId"] != key || document["kind"] != kind || document["schemaVersion"] != 1 {
        return Err(MISSING);
    }
    document
        .get("body")
        .filter(|v| v.is_object())
        .ok_or(MISSING)
}

fn integer(value: &Value, min: usize, max: usize) -> Result<usize> {
    let number = value.as_f64().filter(|v| v.is_finite()).ok_or(MISSING)?;
    if number.fract() != 0. || number < min as f64 || number > max as f64 {
        return Err(MISSING);
    }
    Ok(number as usize)
}

fn empty_object(value: &Value) -> bool {
    value.as_object().is_some_and(|v| v.is_empty())
}

/// 读取单个 motion zone 绑定的地图、导航和所有块，返回行主序通行数据。
pub(super) fn decode(
    zone: &Value,
    docs: &BTreeMap<&str, &Value>,
) -> Result<(usize, usize, Vec<bool>)> {
    let map_id = reference(&zone["map"], "map.definition")?;
    let layer_id = id(&zone["layerId"])?;
    let plane_id = id(&zone["planeId"])?;
    let map = body(docs, map_id, "map.definition")?;
    if map["projection"] != "orthographic" || !map.get("world").is_some_and(Value::is_null) {
        return Err(MISSING);
    }
    for axis in ["x", "y"] {
        if !map["tileSize"][axis]
            .as_f64()
            .is_some_and(|n| n.is_finite() && n > 0.)
        {
            return Err(MISSING);
        }
    }
    let bounds = &map["bounds"];
    if bounds["x"].as_f64() != Some(0.) || bounds["y"].as_f64() != Some(0.) {
        return Err(MISSING);
    }
    let width = integer(&bounds["z"], 1, 128)?;
    let height = integer(&bounds["w"], 1, 128)?;
    let chunk_size = integer(&map["chunkSize"], 16, 64)?;
    if !matches!(chunk_size, 16 | 32 | 64) {
        return Err(MISSING);
    }
    let layers = map["layers"].as_object().ok_or(MISSING)?;
    let planes = map["planes"].as_object().ok_or(MISSING)?;
    if layers.len() != 1
        || planes.len() != 1
        || layers
            .get(layer_id)
            .is_none_or(|layer| layer["planeId"] != plane_id)
        || planes
            .get(plane_id)
            .is_none_or(|plane| plane["baseHeight"].as_f64() != Some(0.))
    {
        return Err(MISSING);
    }
    let navigation_id = reference(&map["navigation"], "map.navigation")?;
    let navigation = body(docs, navigation_id, "map.navigation")?;
    if !empty_object(&navigation["agentProfiles"])
        || !empty_object(&navigation["links"])
        || navigation["invalidSurface"] != "block"
    {
        return Err(MISSING);
    }

    let chunks = map["chunks"].as_array().ok_or(MISSING)?;
    let max_chunks = width.div_ceil(chunk_size) * height.div_ceil(chunk_size);
    if chunks.is_empty() || chunks.len() > max_chunks {
        return Err(MISSING);
    }
    let mut ids = BTreeSet::new();
    let mut coordinates = BTreeSet::new();
    let mut cells = vec![None; width * height];
    for chunk_ref in chunks {
        let chunk_id = reference(chunk_ref, "map.chunk")?;
        if !ids.insert(chunk_id) {
            return Err(MISSING);
        }
        let chunk = body(docs, chunk_id, "map.chunk")?;
        if reference(&chunk["map"], "map.definition")? != map_id
            || !empty_object(&chunk["placements"])
            || !empty_object(&chunk["regions"])
        {
            return Err(MISSING);
        }
        let cx = integer(&chunk["coord"]["x"], 0, width.div_ceil(chunk_size) - 1)?;
        let cy = integer(&chunk["coord"]["y"], 0, height.div_ceil(chunk_size) - 1)?;
        if !coordinates.insert((cx, cy)) {
            return Err(MISSING);
        }
        let entries = chunk["cells"].as_object().ok_or(MISSING)?;
        if entries.len() > 1024 {
            return Err(MISSING);
        }
        for (key, cell) in entries {
            let mut parts = key.split(',');
            let (Some(x), Some(y), Some(layer), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(MISSING);
            };
            let x: usize = x.parse().map_err(|_| MISSING)?;
            let y: usize = y.parse().map_err(|_| MISSING)?;
            if key != &format!("{x},{y},{layer_id}")
                || layer != layer_id
                || x >= width
                || y >= height
                || x / chunk_size != cx
                || y / chunk_size != cy
                || cell["layerId"] != layer_id
                || cell["height"].as_f64() != Some(0.)
                || !cell.get("tile").is_some_and(Value::is_null)
                || !cell.get("tileId").is_some_and(Value::is_null)
            {
                return Err(MISSING);
            }
            let walkable = cell["walkable"].as_bool().ok_or(MISSING)?;
            if cell["terrain"] != if walkable { "ground" } else { "blocked" }
                || cells[y * width + x].replace(walkable).is_some()
            {
                return Err(MISSING);
            }
        }
    }
    let cells = cells
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(MISSING)?;
    Ok((width, height, cells))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MAP: &str = "11111111-1111-4111-8111-111111111111";
    const NAV: &str = "22222222-2222-4222-8222-222222222222";
    const CHUNK: &str = "33333333-3333-4333-8333-333333333333";
    const LAYER: &str = "44444444-4444-4444-8444-444444444444";
    const PLANE: &str = "55555555-5555-4555-8555-555555555555";

    fn reference(id: &str, kind: &str) -> Value {
        json!({"kind":"document","type":kind,"id":id,"scopeDocumentId":null})
    }
    fn document(id: &str, kind: &str, body: Value) -> Value {
        json!({"documentId":id,"kind":kind,"schemaVersion":1,"body":body})
    }
    fn fixture() -> (Value, BTreeMap<String, Value>) {
        let zone = json!({"name":"测试", "map":reference(MAP,"map.definition"),
            "layerId":LAYER,"planeId":PLANE,"neighbors":4});
        let map = json!({"projection":"orthographic","tileSize":{"x":32,"y":32},
            "bounds":{"x":0,"y":0,"z":2,"w":2},"chunkSize":32,
            "layers":{(LAYER):{"name":"Ground","planeId":PLANE,"z":0,"visible":true}},
            "planes":{(PLANE):{"name":"Ground","baseHeight":0}},
            "chunks":[reference(CHUNK,"map.chunk")],"navigation":reference(NAV,"map.navigation"),"world":null});
        let nav = json!({"agentProfiles":{},"links":{},"invalidSurface":"block"});
        let mut cells = serde_json::Map::new();
        for y in 0..2 {
            for x in 0..2 {
                let walkable = (x, y) != (1, 0);
                cells.insert(
                    format!("{x},{y},{LAYER}"),
                    json!({"tile":null,"tileId":null,"layerId":LAYER,
                "height":0,"walkable":walkable,"terrain":if walkable {"ground"} else {"blocked"}}),
                );
            }
        }
        let chunk = json!({"map":reference(MAP,"map.definition"),"coord":{"x":0,"y":0},
            "cells":cells,"placements":{},"regions":{}});
        (
            zone,
            BTreeMap::from([
                (MAP.into(), document(MAP, "map.definition", map)),
                (NAV.into(), document(NAV, "map.navigation", nav)),
                (CHUNK.into(), document(CHUNK, "map.chunk", chunk)),
            ]),
        )
    }
    fn project(zone: &Value, docs: &BTreeMap<String, Value>) -> Result<(usize, usize, Vec<bool>)> {
        let borrowed = docs.iter().map(|(k, v)| (k.as_str(), v)).collect();
        decode(zone, &borrowed)
    }

    #[test]
    fn projects_real_document_shapes_in_row_order() {
        let (zone, docs) = fixture();
        assert_eq!(
            project(&zone, &docs).unwrap(),
            (2, 2, vec![true, false, true, true])
        );
    }

    #[test]
    fn crosses_chunk_boundary_without_reassigning_cells() {
        const NEXT: &str = "66666666-6666-4666-8666-666666666666";
        let (zone, mut docs) = fixture();
        let mut first = serde_json::Map::new();
        let mut second = serde_json::Map::new();
        for y in 0..2 {
            for x in 0..17 {
                let walkable = (x, y) != (16, 0);
                let cell = json!({"tile":null,"tileId":null,"layerId":LAYER,"height":0,
                "walkable":walkable,"terrain":if walkable {"ground"} else {"blocked"}});
                if x < 16 {
                    first.insert(format!("{x},{y},{LAYER}"), cell);
                } else {
                    second.insert(format!("{x},{y},{LAYER}"), cell);
                }
            }
        }
        docs.get_mut(MAP).unwrap()["body"]["bounds"]["z"] = json!(17);
        docs.get_mut(MAP).unwrap()["body"]["chunkSize"] = json!(16);
        docs.get_mut(MAP).unwrap()["body"]["chunks"]
            .as_array_mut()
            .unwrap()
            .push(reference(NEXT, "map.chunk"));
        docs.get_mut(CHUNK).unwrap()["body"]["cells"] = Value::Object(first);
        let extra = json!({"map":reference(MAP,"map.definition"),"coord":{"x":1,"y":0},
            "cells":second,"placements":{},"regions":{}});
        docs.insert(NEXT.into(), document(NEXT, "map.chunk", extra));
        let (width, height, cells) = project(&zone, &docs).unwrap();
        assert_eq!((width, height, cells.len()), (17, 2, 34));
        assert!(!cells[16]);
        assert!(cells[17]);
        let mut bad = docs.clone();
        bad.get_mut(NEXT).unwrap()["body"]["coord"]["x"] = json!(0);
        assert_eq!(project(&zone, &bad).unwrap_err(), MISSING);
    }

    #[test]
    fn rejects_missing_cells_and_unrepresentable_features() {
        let (zone, docs) = fixture();
        let mut cases = Vec::new();
        let mut x = docs.clone();
        x.get_mut(MAP).unwrap()["body"]["projection"] = json!("isometric");
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(MAP).unwrap()["body"]["bounds"]["x"] = json!(1);
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(NAV).unwrap()["body"]["links"] = json!({"extra":{}});
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(NAV).unwrap()["body"]["agentProfiles"] = json!({"extra":{}});
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(CHUNK).unwrap()["body"]["placements"] = json!({"extra":{}});
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(CHUNK).unwrap()["body"]["cells"][format!("0,0,{LAYER}")]["tile"] = json!({});
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(CHUNK).unwrap()["body"]["cells"][format!("0,0,{LAYER}")]["height"] = json!(1);
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(CHUNK).unwrap()["body"]["cells"]
            .as_object_mut()
            .unwrap()
            .remove(&format!("0,0,{LAYER}"));
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(CHUNK).unwrap()["body"]["coord"]["x"] = json!(1);
        cases.push(x);
        let mut x = docs.clone();
        x.get_mut(CHUNK).unwrap()["documentId"] = json!(NAV);
        cases.push(x);
        for x in cases {
            assert_eq!(project(&zone, &x).unwrap_err(), MISSING);
        }
    }

    #[test]
    fn rejects_wrong_relationships_and_terrain_mismatch() {
        let (zone, docs) = fixture();
        let mut wrong = zone.clone();
        wrong["planeId"] = json!(LAYER);
        assert_eq!(project(&wrong, &docs).unwrap_err(), MISSING);
        let mut duplicate = docs.clone();
        duplicate.get_mut(MAP).unwrap()["body"]["chunks"]
            .as_array_mut()
            .unwrap()
            .push(reference(CHUNK, "map.chunk"));
        assert_eq!(project(&zone, &duplicate).unwrap_err(), MISSING);
        let mut bad = docs.clone();
        bad.get_mut(CHUNK).unwrap()["body"]["cells"][format!("0,0,{LAYER}")]["terrain"] =
            json!("blocked");
        assert_eq!(project(&zone, &bad).unwrap_err(), MISSING);
    }
}
