//! 异常输入只在真实快照的内存副本上合成，不代表 Core 已保存这些改动。
use super::*;
use crate::motion::Drive;

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn crossed_between_ticks_emits_both_edges_but_cannot_trigger_behind_a_gate() {
    let source = sample("GG_MOTION_GATE=");
    let actor = named(body(&source), "actors", "小角色");
    let trigger = named(body(&source), "shapes", "开门感应");
    let gate = named(body(&source), "shapes", "闭合门");
    for behind in [false, true] {
        let scene = synthetic(&source, |body| {
            let role = &mut body["actors"][&actor];
            role["radiusMm"] = json!(50);
            role["speedMmPerSec"] = json!(12000);
            role["accelMmPerSec2"] = json!(120000);
            // 第六步的 X 从 3000 到 3200。对照组把同一感应区放在闭合门的另一侧。
            let sensor = &mut body["shapes"][&trigger];
            sensor["xMm"] = json!(if behind { 5950 } else { 3100 });
            sensor["radiusMm"] = json!(10);
        });
        let map = load(&scene).unwrap();
        let mut session = map.start(&actor).unwrap();
        for _ in 0..if behind { 60 } else { 6 } {
            let frame = session
                .step(session.token(), Drive::Manual([1., 0.]))
                .unwrap();
            if behind || frame.tick < 6 {
                assert!(!frame.opened.contains(&gate));
                assert!(frame.events.iter().all(|e| e.source_id != trigger));
            } else {
                let edges: Vec<_> = frame
                    .events
                    .iter()
                    .filter(|e| e.source_id == trigger)
                    .collect();
                assert_eq!(edges.len(), 2);
                assert_eq!((edges[0].kind, edges[1].kind), ("enter", "exit"));
                assert_eq!(edges[0].contact_epoch, edges[1].contact_epoch);
                assert_eq!((edges[0].ordinal, edges[1].ordinal), (0, 1));
                assert!(
                    (edges[0].point[0] - 3040.).abs() < 1e-6
                        && (edges[1].point[0] - 3160.).abs() < 1e-6
                );
                assert!(frame.opened.contains(&gate));
            }
        }
        if behind {
            assert!((5849. ..=5850.).contains(&session.frame().position[0]));
        }
    }
}

fn sample(prefix: &str) -> Value {
    let path = std::env::var_os("GG_MOTION_SAMPLES").expect("需要 GG_MOTION_SAMPLES");
    let report = std::fs::read_to_string(path).expect("无法读取同次 Core 快照输出");
    let line = report
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .expect("缺少指定快照样本");
    serde_json::from_str(line).expect("样本 JSON 无效")
}

fn body(sample: &Value) -> &Value {
    &sample["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .expect("缺少运动文档")["body"]
}

fn named(body: &Value, table: &str, name: &str) -> String {
    let ids: Vec<_> = body[table]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, row)| row["name"] == name)
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(ids.len(), 1, "样本名称必须唯一：{name}");
    ids[0].clone()
}

fn load(sample: &Value) -> Result<StaticMap, String> {
    let documents = sample["documents"].as_array().unwrap();
    let entry = documents
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .unwrap();
    read_locked(
        &sample["capture"],
        &sample["capture"],
        entry["documentId"].as_str().unwrap(),
        |id| {
            documents
                .iter()
                .find(|row| row["documentId"] == id)
                .cloned()
                .ok_or_else(|| INVALID.to_owned())
        },
    )
}

// 只改该次测试的正文副本并重算内容摘要；原快照身份未改变，因此不是真实事务回执。
pub(super) fn synthetic(sample: &Value, change: impl FnOnce(&mut Value)) -> Value {
    let mut copy = sample.clone();
    let row = copy["documents"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["kind"] == "motion.space")
        .unwrap();
    change(&mut row["body"]);
    row["contentHash"] = json!(digest(&row["body"]).unwrap());
    copy
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn conflicting_simultaneous_gate_effects_roll_back_and_original_token_can_retry() {
    let source = sample("GG_MOTION_GATE=");
    let actor = named(body(&source), "actors", "小角色");
    let approach = named(body(&source), "shapes", "开门感应");
    let inside = named(body(&source), "shapes", "门内关门感应");
    let gate = named(body(&source), "shapes", "闭合门");
    let signal = named(body(&source), "flows", "开门信号");
    let open = named(body(&source), "flows", "开门");
    let close = named(body(&source), "flows", "门内请求关门");
    let changed = synthetic(&source, |body| {
        // 半径 300 的角色从 (2500,3500) 出生；两个独立圆心各距脚点 501 mm。
        // 首步斜向同时进入；从同一原令牌改向 +X 只会进入第一个感应区。
        body["shapes"][&approach]["xMm"] = json!(3001);
        body["shapes"][&approach]["zMm"] = json!(3500);
        body["shapes"][&approach]["radiusMm"] = json!(200);
        body["shapes"][&inside]["xMm"] = json!(2500);
        body["shapes"][&inside]["zMm"] = json!(4001);
        body["shapes"][&inside]["radiusMm"] = json!(200);
        assert_eq!(body["flows"][&open]["action"]["gateId"], gate);
        assert_eq!(body["flows"][&close]["action"]["gateId"], gate);
        assert_eq!(body["flows"][&open]["action"]["open"], true);
        assert_eq!(body["flows"][&close]["action"]["open"], false);
    });
    let map = load(&changed).unwrap();
    let mut game = map.start(&actor).unwrap();
    let before = game.frame().clone();
    let progress = game.progress();
    let token = game.token();
    assert_eq!(
        game.step(token, Drive::Manual([1., 1.])).map(|_| ()),
        Err("MOVE_EFFECT_CONFLICT")
    );
    assert_eq!(game.frame(), &before);
    assert_eq!(game.token(), token);
    assert_eq!(game.progress(), progress);
    assert!(
        !game
            .frame()
            .effects
            .iter()
            .any(|effect| effect.flow_id == signal)
    );
    // 失败候选的信号去重水位也必须回滚；单独进入后仍能实际发出一次。
    let frame = game.step(token, Drive::Manual([1., 0.])).unwrap();
    assert_eq!(frame.tick, before.tick + 1);
    assert!(
        frame
            .events
            .iter()
            .any(|e| e.source_id == approach && e.kind == "enter")
    );
    assert!(
        !frame
            .events
            .iter()
            .any(|e| e.source_id == inside && e.kind == "enter")
    );
    assert_eq!(
        frame
            .effects
            .iter()
            .filter(|effect| effect.flow_id == signal)
            .count(),
        1
    );
    assert!(frame.opened.contains(&gate));
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn blocked_transfer_arrival_keeps_original_zone_frame_and_token() {
    let source = sample("GG_MOTION_TRANSFER=");
    let actor = named(body(&source), "actors", "小角色");
    let arrival = named(body(&source), "anchors", "传送落点");
    let template = body(&source)["shapes"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, shape)| shape["role"] == "solid" && shape["kind"] == "box")
        .map(|(id, _)| id.clone())
        .expect("缺少实体围栏样本");
    let new_wall = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    let changed = synthetic(&source, |body| {
        assert!(body["shapes"].get(new_wall).is_none());
        let anchor = body["anchors"][&arrival].clone();
        let mut wall = body["shapes"][&template].clone();
        wall["name"] = json!("合成落点阻挡");
        wall["zoneId"] = anchor["zoneId"].clone();
        wall["xMm"] = anchor["xMm"].clone();
        wall["zMm"] = anchor["zMm"].clone();
        wall["widthMm"] = json!(1000);
        wall["depthMm"] = json!(1000);
        body["shapes"][new_wall] = wall;
    });
    let map = load(&changed).unwrap();
    let mut game = map.start(&actor).unwrap();
    let mut rejected = false;
    for _ in 0..500 {
        let before = game.frame().clone();
        let token = game.token();
        let progress = game.progress();
        match game.step(token, Drive::Manual([1., 0.])).map(|_| ()) {
            Ok(()) => assert_eq!(game.frame().zone_id, before.zone_id),
            Err(code) => {
                assert_eq!(code, "MOVE_SPAWN_BLOCKED");
                assert_eq!(game.frame(), &before);
                assert_eq!(game.token(), token);
                assert_eq!(game.progress(), progress);
                rejected = true;
                break;
            }
        }
    }
    assert!(rejected, "落点被覆盖后必须拒绝整步传送");
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn spawn_inside_sensor_pause_and_reentry_preserve_epochs_and_watermarks() {
    let source = sample("GG_MOTION_GATE=");
    let actor = named(body(&source), "actors", "小角色");
    let sensor = named(body(&source), "shapes", "开门感应");
    let signal = named(body(&source), "flows", "开门信号");
    let spawn = body(&source)["actors"][&actor]["spawnId"]
        .as_str()
        .unwrap()
        .to_owned();
    let changed = synthetic(&source, |body| {
        let anchor = body["anchors"][&spawn].clone();
        body["shapes"][&sensor]["xMm"] = anchor["xMm"].clone();
        body["shapes"][&sensor]["zMm"] = anchor["zMm"].clone();
        body["flows"][&signal]["repeat"] = json!("perEntry");
    });
    let map = load(&changed).unwrap();
    let mut game = map.start(&actor).unwrap();
    let token = game.token();
    let first = game.step(token, Drive::Manual([0., 0.])).unwrap();
    assert_eq!(
        first
            .events
            .iter()
            .filter(|e| e.source_id == sensor && e.kind == "enter")
            .count(),
        1
    );
    assert_eq!(
        first
            .events
            .iter()
            .find(|e| e.source_id == sensor && e.kind == "enter")
            .unwrap()
            .contact_epoch,
        1
    );
    assert_eq!(
        first.effects.iter().filter(|e| e.flow_id == signal).count(),
        1
    );
    let before_pause = game.frame().clone();
    let old = game.token();
    game.set_paused(true);
    assert_eq!(
        game.step(old, Drive::Manual([0., 0.])).map(|_| ()),
        Err("MOVE_PAUSED")
    );
    assert_eq!(game.frame(), &before_pause);
    game.set_paused(false);
    assert_eq!(
        game.step(old, Drive::Manual([0., 0.])).map(|_| ()),
        Err("MOVE_INPUT_STALE")
    );
    let resumed_token = game.token();
    let resumed = game.step(resumed_token, Drive::Manual([0., 0.])).unwrap();
    assert!(
        !resumed
            .events
            .iter()
            .any(|e| e.source_id == sensor && e.kind == "enter")
    );
    assert!(!resumed.effects.iter().any(|e| e.flow_id == signal));
    let mut left = false;
    for _ in 0..240 {
        let token = game.token();
        let frame = game.step(token, Drive::Manual([-1., 0.])).unwrap();
        assert!(!frame.effects.iter().any(|e| e.flow_id == signal));
        if let Some(event) = frame
            .events
            .iter()
            .find(|e| e.source_id == sensor && e.kind == "exit")
        {
            assert_eq!(event.contact_epoch, 1);
            left = true;
            break;
        }
    }
    assert!(left, "必须实际离开感应区");
    let mut reentered = false;
    for _ in 0..240 {
        let token = game.token();
        let frame = game.step(token, Drive::Manual([1., 0.])).unwrap();
        if let Some(event) = frame
            .events
            .iter()
            .find(|e| e.source_id == sensor && e.kind == "enter")
        {
            assert_eq!(event.contact_epoch, 2);
            assert_eq!(
                frame.effects.iter().filter(|e| e.flow_id == signal).count(),
                1
            );
            reentered = true;
            break;
        }
    }
    assert!(reentered, "离开后重新进入应生成新代次");
}
