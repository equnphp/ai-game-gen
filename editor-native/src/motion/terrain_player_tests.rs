//! 证明地形块改动只影响对应区域玩家块与投影哈希；全部修改仅在内存副本上，不代表 Core 已写回。
use super::digest;
use crate::motion_snapshot::gate_tests::{body, load, sample};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn blocking_one_terrain_cell_changes_its_zone_block_and_player_hash() {
    let source = sample("GG_MOTION_GATE=");
    let doc = body(&source);
    let actor = doc["actors"]
        .as_object()
        .unwrap()
        .values()
        .find(|row| row["name"] == "小角色")
        .unwrap();
    let anchor = &doc["anchors"][actor["spawnId"].as_str().unwrap()];
    let zone = &doc["zones"][anchor["zoneId"].as_str().unwrap()];
    let (layer_id, map_id) = (
        zone["layerId"].as_str().unwrap(),
        zone["map"]["id"].as_str().unwrap(),
    );
    let docs = source["documents"].as_array().unwrap();
    let row_of = |id: &str| {
        docs.iter()
            .find(|row| row["documentId"].as_str() == Some(id))
            .unwrap()
    };
    let map = &row_of(map_id)["body"];
    let width = map["bounds"]["z"].as_u64().unwrap() as usize;
    let spawn = (
        anchor["xMm"].as_f64().unwrap(),
        anchor["zMm"].as_f64().unwrap(),
    );
    // 按 terrain.rs 的真实数据结构（块文档 cells 键 x,y,layerId）枚举 ground 通行格，选离出生点最远的格。
    let mut target = (0_f64, "", 0_usize, 0_usize, "");
    for chunk_ref in map["chunks"].as_array().unwrap() {
        let chunk_id = chunk_ref["id"].as_str().unwrap();
        for (key, cell) in row_of(chunk_id)["body"]["cells"].as_object().unwrap() {
            if cell["walkable"] != json!(true) || cell["terrain"] != json!("ground") {
                continue;
            }
            let mut parts = key.split(',');
            let (Some(x), Some(y), Some(l), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let (Ok(x), Ok(y)) = (x.parse::<usize>(), y.parse::<usize>()) else {
                continue;
            };
            if l != layer_id {
                continue;
            }
            let distance =
                ((x as f64 + 0.5) * 1000. - spawn.0).hypot((y as f64 + 0.5) * 1000. - spawn.1);
            if distance > target.0 {
                target = (distance, chunk_id, x, y, key);
            }
        }
    }
    let (distance, chunk_id, x, y, key) = target;
    assert!(distance >= 1000., "必须选中远离出生点的通行格");
    // 只改内存副本：该格 walkable 置否、terrain 同步改 blocked，并按 event_rollback_tests 样式重算被改正文 contentHash。
    let mut changed = source.clone();
    let rows = changed["documents"].as_array_mut().unwrap();
    let row = rows
        .iter_mut()
        .find(|row| row["documentId"].as_str() == Some(chunk_id))
        .unwrap();
    let cell = &mut row["body"]["cells"][key];
    cell["walkable"] = json!(false);
    cell["terrain"] = json!("blocked");
    row["contentHash"] = json!(digest(&row["body"]).unwrap());
    let base = load(&source).unwrap();
    let next = load(&changed).unwrap();
    // 相同规则摘要、空能力：投影哈希差异只能来自通行块本身。
    let rules = format!("sha256:{:x}", Sha256::digest(include_bytes!("blocks.rs")));
    let base_blocks = base.player_blocks().unwrap();
    let next_blocks = next.player_blocks().unwrap();
    let zone_block = format!("blocks/zones/{}.json", anchor["zoneId"].as_str().unwrap());
    let diff: Vec<&str> = base_blocks
        .iter()
        .filter(|(name, bytes)| next_blocks.get(name.as_str()) != Some(*bytes))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(diff, vec![zone_block.as_str()], "只有对应区域块允许变化");
    assert_ne!(
        next.player_hash(&rules, &[]).unwrap(),
        base.player_hash(&rules, &[]).unwrap()
    );
    // 行主序逐格核对：恰好选中格由通行变阻挡；出生格与其余格保持可通行，出生点不受影响。
    let before: Value = serde_json::from_slice(&base_blocks[&zone_block]).unwrap();
    let after: Value = serde_json::from_slice(&next_blocks[&zone_block]).unwrap();
    let (old, new) = (
        before["walkable"].as_array().unwrap(),
        after["walkable"].as_array().unwrap(),
    );
    let spawn_idx = (spawn.1 as usize / 1000) * width + (spawn.0 as usize / 1000);
    let flips: Vec<usize> = old
        .iter()
        .zip(new)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect();
    assert_eq!(flips, vec![y * width + x], "行主序下必须精确改动选中格");
    assert_eq!(
        (
            old[spawn_idx].as_u64(),
            new[spawn_idx].as_u64(),
            new[y * width + x].as_u64()
        ),
        (Some(1), Some(1), Some(0))
    );
}
