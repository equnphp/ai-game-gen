//! 固定 A 版快照的响应投影回归；改动只发生在内存副本，不代表 Core 已保存。
use super::*;
use crate::motion::Blocker;

// 需要调用方提供当次 --emit-snapshots 的标准输出路径；没有真实样本时显式忽略。
fn sample_a() -> Value {
    let path = std::env::var_os("GG_MOTION_SAMPLES").expect("需要 GG_MOTION_SAMPLES");
    let report = std::fs::read_to_string(path).expect("无法读取固定快照样本");
    let line = report
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.strip_prefix("GG_MOTION_SAMPLES="))
        .expect("缺少 GG_MOTION_SAMPLES 输出");
    let samples: Vec<Value> = serde_json::from_str(line).expect("样本 JSON 无效");
    assert_eq!(samples.len(), 2, "需要同次 A/B 两个快照");
    samples[0].clone()
}

fn body(sample: &Value) -> &Value {
    &sample["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .expect("缺少运动文档")["body"]
}

fn actor_id(body: &Value, radius: u64) -> String {
    body["actors"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, actor)| actor["radiusMm"] == radius)
        .map(|(id, _)| id.clone())
        .expect("A 版缺少对应半径的角色")
}

fn upper_wall(body: &Value) -> String {
    body["shapes"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, shape)| {
            shape["role"] == "solid"
                && shape["kind"] == "box"
                && shape["xMm"] == 6000
                && shape["zMm"] == 1550
                && shape["depthMm"] == 3100
        })
        .map(|(id, _)| id.clone())
        .expect("样本不是预期 A 版的上围栏")
}

fn load(sample: &Value) -> Result<StaticMap, String> {
    let docs = sample["documents"].as_array().unwrap();
    let entry = docs
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .unwrap();
    read_locked(
        &sample["capture"],
        &sample["capture"],
        entry["documentId"].as_str().unwrap(),
        |id| {
            docs.iter()
                .find(|row| row["documentId"] == id)
                .cloned()
                .ok_or_else(|| INVALID.to_owned())
        },
    )
}

// 仅调整内存副本并重算对应正文摘要；capture 保持样本原值，不能当作新的真实 Core 版本。
fn synthetic(sample: &Value, change: impl FnOnce(&mut Value)) -> Value {
    let mut result = sample.clone();
    let row = result["documents"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["kind"] == "motion.space")
        .unwrap();
    change(&mut row["body"]);
    row["contentHash"] = json!(digest(&row["body"]).unwrap());
    result
}

fn upper_hit(map: &StaticMap, actor_id: &str, wall_id: &str) -> bool {
    let actor = map.at_spawn(actor_id).unwrap();
    let result = actor
        .collision_space()
        .sweep([2500., 1500.], [9500., 1500.], actor.radius_mm())
        .unwrap();
    result
        .first
        .is_some_and(|hit| actor.shape_id(hit.blocker) == Some(wall_id))
}

fn upper_clear(map: &StaticMap, actor_id: &str) -> bool {
    let actor = map.at_spawn(actor_id).unwrap();
    let result = actor
        .collision_space()
        .sweep([2500., 1500.], [9500., 1500.], actor.radius_mm())
        .unwrap();
    result.first.is_none() && !result.exhausted && result.end == [9500., 1500.]
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn actual_a_large_actor_cannot_pass_the_narrow_gap_straight() {
    let sample = sample_a();
    let large = actor_id(body(&sample), 500);
    let map = load(&sample).unwrap();
    let actor = map.at_spawn(&large).unwrap();
    let hit = actor
        .collision_space()
        .sweep(actor.spawn(), [9500., 3500.], actor.radius_mm())
        .unwrap();
    assert!(matches!(
        hit.first.map(|h| h.blocker),
        Some(Blocker::Shape(_))
    ));
    assert!(hit.first.and_then(|h| actor.shape_id(h.blocker)).is_some());
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn disabled_shape_stops_blocking_without_changing_other_shapes() {
    let sample = sample_a();
    let large = actor_id(body(&sample), 500);
    let wall = upper_wall(body(&sample));
    let original = load(&sample).unwrap();
    assert!(upper_hit(&original, &large, &wall));
    let changed = synthetic(&sample, |body| {
        body["shapes"][&wall]["enabled"] = json!(false)
    });
    let projected = load(&changed).unwrap();
    assert_ne!(original.source_hash(), projected.source_hash());
    assert!(upper_clear(&projected, &large));
    // 另一段围栏仍能阻挡其所在的路径。
    let actor = projected.at_spawn(&large).unwrap();
    assert!(
        actor
            .collision_space()
            .sweep([2500., 6000.], [9500., 6000.], 500)
            .unwrap()
            .first
            .is_some()
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn opened_gate_does_not_block() {
    let sample = sample_a();
    let large = actor_id(body(&sample), 500);
    let wall = upper_wall(body(&sample));
    assert!(upper_hit(&load(&sample).unwrap(), &large, &wall));
    let changed = synthetic(&sample, |body| {
        body["shapes"][&wall]["role"] = json!("gate");
        body["shapes"][&wall]["open"] = json!(true);
    });
    assert!(upper_clear(&load(&changed).unwrap(), &large));
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn actor_override_ignore_only_applies_to_that_actor() {
    let sample = sample_a();
    let small = actor_id(body(&sample), 300);
    let large = actor_id(body(&sample), 500);
    let wall = upper_wall(body(&sample));
    let original = load(&sample).unwrap();
    assert!(upper_hit(&original, &small, &wall));
    assert!(upper_hit(&original, &large, &wall));
    let changed = synthetic(&sample, |body| {
        body["shapes"][&wall]["responses"][&large] = json!("ignore")
    });
    let projected = load(&changed).unwrap();
    assert!(upper_clear(&projected, &large));
    assert!(upper_hit(&projected, &small, &wall));
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn invisible_solid_remains_a_blocker() {
    let sample = sample_a();
    let large = actor_id(body(&sample), 500);
    let wall = upper_wall(body(&sample));
    let changed = synthetic(&sample, |body| {
        body["shapes"][&wall]["visible"] = json!(false)
    });
    assert!(upper_hit(&load(&changed).unwrap(), &large, &wall));
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn spawn_inside_a_blocker_is_rejected_for_both_actors() {
    let sample = sample_a();
    let small = actor_id(body(&sample), 300);
    let large = actor_id(body(&sample), 500);
    let wall = upper_wall(body(&sample));
    let changed = synthetic(&sample, |body| {
        body["shapes"][&wall]["xMm"] = json!(2500);
        body["shapes"][&wall]["zMm"] = json!(3500);
    });
    let projected = load(&changed).unwrap();
    for actor in [&small, &large] {
        assert!(matches!(
            projected.at_spawn(actor),
            Err("MOVE_SPAWN_BLOCKED")
        ));
    }
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn explicit_response_overrides_default_for_one_actor_only() {
    let sample = sample_a();
    let small = actor_id(body(&sample), 300);
    let large = actor_id(body(&sample), 500);
    let wall = upper_wall(body(&sample));
    let changed = synthetic(&sample, |body| {
        body["shapes"][&wall]["defaultResponse"] = json!("ignore");
        body["shapes"][&wall]["responses"]
            .as_object_mut()
            .unwrap()
            .remove(&large);
    });
    let projected = load(&changed).unwrap();
    assert!(upper_hit(&projected, &small, &wall));
    assert!(upper_clear(&projected, &large));
}
