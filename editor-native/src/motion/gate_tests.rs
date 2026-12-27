use super::*;

// 只读取 Core 输出的固定快照回执，不补写或合成文档。
#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn independent_playbacks_are_not_tied_to_the_reader_or_each_other() {
    use crate::motion::Drive;
    let source = sample("GG_MOTION_GATE=");
    let small = named_id(body(&source), "actors", "小角色");
    let large = named_id(body(&source), "actors", "大角色");
    let map = load(&source).unwrap();
    let mut active = map.start(&small).unwrap();
    let mut other = map.start(&large).unwrap();
    let mut repeat = map.start(&small).unwrap();
    drop(map);
    assert_eq!(active.source_hash(), other.source_hash());
    assert_ne!(active.frame().run_id, repeat.frame().run_id);
    assert_eq!(
        repeat.step(active.token(), Drive::Continue),
        Err("MOVE_INPUT_STALE")
    );
    for _ in 0..50 {
        active
            .step(active.token(), Drive::Manual([1., 0.]))
            .unwrap();
    }
    assert_eq!(active.frame().opened.len(), 1);
    assert!(repeat.frame().opened.is_empty() && other.frame().opened.is_empty());
    assert_eq!((repeat.frame().tick, other.frame().tick), (0, 0));
    for _ in 0..120 {
        other.step(other.token(), Drive::Manual([1., 0.])).unwrap();
    }
    assert!(other.frame().opened.is_empty() && other.frame().position[0] <= 5400.);
    let mut signals = 0;
    for _ in 0..50 {
        let frame = repeat
            .step(repeat.token(), Drive::Manual([1., 0.]))
            .unwrap();
        signals += frame
            .effects
            .iter()
            .filter(|e| matches!(e.action, Action::Signal(_)))
            .count();
    }
    assert_eq!(signals, 1);
    assert_eq!(repeat.frame().position, active.frame().position);
    assert_eq!(active.frame().tick, 50);
}

pub(super) fn sample(prefix: &str) -> Value {
    let report = std::fs::read_to_string(std::env::var_os("GG_MOTION_SAMPLES").unwrap()).unwrap();
    let line = report
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap();
    serde_json::from_str(line).unwrap()
}

pub(super) fn body(sample: &Value) -> &Value {
    &sample["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .unwrap()["body"]
}

pub(super) fn named_id(body: &Value, table: &str, name: &str) -> String {
    let found: Vec<_> = body[table]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, row)| row["name"] == name)
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(found.len(), 1, "夹具中的名称必须唯一：{name}");
    found.into_iter().next().unwrap()
}

pub(super) fn load(sample: &Value) -> Result<StaticMap, String> {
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

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn automatic_route_replans_after_a_gate_change_and_rejects_stale_input() {
    use crate::motion::{Drive, Progress};
    let sample = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&sample), "actors", "小角色");
    let map = load(&sample).unwrap();
    let mut game = map.start(&actor).unwrap();
    let old = game.token();
    let start = game.frame().generation;
    let goal = [5100., 3500.];
    game.follow_from_rest(old, goal, 100000).unwrap();
    assert_eq!(game.step(old, Drive::Continue), Err("MOVE_INPUT_STALE"));
    let mut braking = false;
    for _ in 0..300 {
        let frame = game.step(game.token(), Drive::Continue).unwrap();
        braking |=
            frame.generation > start && frame.velocity == [0.; 2] && frame.position[0] < goal[0];
        if game.progress() == Progress::Arrived {
            break;
        }
    }
    assert!(braking);
    assert_eq!(game.frame().generation, start + 1);
    assert_eq!(game.progress(), Progress::Arrived);
    assert!((game.frame().position[0] - goal[0]).abs() < 1e-8);
    assert_eq!(game.frame().position[1], goal[1]);
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_gate_opens_defers_closing_and_completes() {
    let sample = sample("GG_MOTION_GATE=");
    let body = body(&sample);
    let actor = named_id(body, "actors", "小角色");
    let gate = named_id(body, "shapes", "闭合门");
    let approach = named_id(body, "shapes", "开门感应");
    let inside = named_id(body, "shapes", "门内关门感应");
    let open_flow = named_id(body, "flows", "开门");
    let signal_flow = named_id(body, "flows", "开门信号");
    let close_flow = named_id(body, "flows", "门内请求关门");
    let map = load(&sample).unwrap();
    let mut game = map.start(&actor).unwrap();
    assert!(!game.frame().opened.contains(&gate));
    let (mut opening, mut opened, mut close_request, mut deferred, mut closed) =
        (false, false, false, false, false);
    let mut signal_count = 0;
    let mut completed = false;
    for _ in 0..500 {
        let token = game.token();
        let frame = game
            .step(token, crate::motion::Drive::Manual([1., 0.]))
            .unwrap();
        if frame.effects.iter().any(|e| e.flow_id == open_flow) {
            assert!(
                frame
                    .events
                    .iter()
                    .any(|e| e.source_id == approach && e.kind == "enter")
            );
            opening = true;
        }
        signal_count += frame
            .effects
            .iter()
            .filter(|e| e.flow_id == signal_flow)
            .count();
        if frame.opened.contains(&gate) {
            assert!(opening, "开门状态必须来自入口事件");
            opened = true;
        }
        if frame.effects.iter().any(|e| e.flow_id == close_flow) {
            assert!(opened);
            assert!(
                frame
                    .events
                    .iter()
                    .any(|e| e.source_id == inside && e.kind == "enter")
            );
            close_request = true;
        }
        if frame.deferred.contains(&gate) {
            assert!(opened && close_request && frame.opened.contains(&gate));
            deferred = true;
        }
        if deferred && !frame.opened.contains(&gate) {
            assert!(!frame.deferred.contains(&gate));
            closed = true;
        }
        if frame.completed {
            assert!(closed, "完成前必须见到占用延期和离门后的关闭");
            completed = true;
            break;
        }
    }
    assert!(opening && opened && close_request && deferred && closed && completed);
    assert_eq!(signal_count, 1, "once 信号只应出现一次");
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_transfer_suppresses_arrival_overlap_until_reentry() {
    let sample = sample("GG_MOTION_TRANSFER=");
    let body = body(&sample);
    let actor = named_id(body, "actors", "小角色");
    let arrival = named_id(body, "anchors", "传送落点");
    let destination = named_id(body, "shapes", "落点感应");
    let transfer_flow = named_id(body, "flows", "进入目标区");
    let complete_flow = named_id(body, "flows", "落点完成");
    let target_zone = body["anchors"][&arrival]["zoneId"].as_str().unwrap();
    let center = [
        body["shapes"][&destination]["xMm"].as_f64().unwrap(),
        body["shapes"][&destination]["zMm"].as_f64().unwrap(),
    ];
    let clear = body["actors"][&actor]["radiusMm"].as_f64().unwrap()
        + body["shapes"][&destination]["radiusMm"].as_f64().unwrap();
    let map = load(&sample).unwrap();
    let mut game = map.start(&actor).unwrap();
    let (mut transfer_seen, mut arrived, mut left, mut completed) = (false, false, false, false);
    for _ in 0..500 {
        let token = game.token();
        let direction = if left { [-1., 0.] } else { [1., 0.] };
        let frame = game
            .step(token, crate::motion::Drive::Manual(direction))
            .unwrap();
        transfer_seen |= frame.effects.iter().any(|e| e.flow_id == transfer_flow);
        if frame.zone_id == target_zone {
            if !arrived {
                assert!(!frame.completed, "落点初始重叠不能立即完成");
                arrived = true;
            }
            if !left {
                assert!(!frame.completed, "离开落点前不能完成");
                assert!(!frame.effects.iter().any(|e| e.flow_id == complete_flow));
                let distance = (frame.position[0] - center[0]).hypot(frame.position[1] - center[1]);
                if distance > clear + 1. {
                    left = true;
                }
            } else if frame.completed {
                assert!(
                    frame
                        .events
                        .iter()
                        .any(|e| e.source_id == destination && e.kind == "enter")
                );
                assert!(frame.effects.iter().any(|e| e.flow_id == complete_flow));
                completed = true;
                break;
            }
        } else {
            assert!(!arrived, "不应在测试中离开目标区");
            assert!(!frame.completed);
        }
    }
    assert!(transfer_seen && arrived && left && completed);
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_ab_follow_reaches_terminal_once_on_real_routes() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    for (version, sample) in samples.iter().enumerate() {
        let body = body(sample);
        let target = named_id(body, "shapes", "终点");
        let end = [
            body["shapes"][&target]["xMm"].as_f64().unwrap(),
            body["shapes"][&target]["zMm"].as_f64().unwrap(),
        ];
        let map = load(sample).unwrap();
        for actor_name in ["小角色", "大角色"] {
            let actor = named_id(body, "actors", actor_name);
            let complete_flows: Vec<_> = body["flows"]
                .as_object()
                .unwrap()
                .iter()
                .filter(|(_, flow)| {
                    flow["actorId"] == actor
                        && flow["sourceId"] == target
                        && flow["event"] == "enter"
                        && flow["action"]["type"] == "complete"
                })
                .map(|(id, _)| id.clone())
                .collect();
            assert_eq!(complete_flows.len(), 1);
            let mut game = map.start(&actor).unwrap();
            let start_z = game.frame().position[1];
            let token = game.token();
            game.follow_from_rest(token, end, 100_000).unwrap();
            let (mut enters, mut completions) = (0, 0);
            let mut max_z = start_z;
            let mut max_deviation = 0_f64;
            for _ in 0..1200 {
                let token = game.token();
                let frame = game.step(token, crate::motion::Drive::Continue).unwrap();
                max_z = max_z.max(frame.position[1]);
                max_deviation = max_deviation.max((frame.position[1] - start_z).abs());
                enters += frame
                    .events
                    .iter()
                    .filter(|e| e.source_id == target && e.kind == "enter")
                    .count();
                completions += frame
                    .effects
                    .iter()
                    .filter(|e| e.flow_id == complete_flows[0])
                    .count();
                if frame.completed {
                    break;
                }
            }
            assert!(game.frame().completed, "{actor_name} 未在预算内到达终态");
            assert_eq!(
                (enters, completions),
                (1, 1),
                "终点事件和终态只应各触发一次"
            );
            if version == 0 && actor_name == "大角色" {
                assert!(max_z >= 8500., "A 版大角色应绕过围栏");
            } else {
                assert!(max_deviation < 1e-6, "直行路线不应绕行");
            }
            // 完成后再次输入必须拒绝，已发布帧也不能改变。
            let terminal = game.frame().clone();
            let token = game.token();
            assert_eq!(
                game.step(token, crate::motion::Drive::Continue).err(),
                Some("MOVE_RUN_COMPLETED")
            );
            assert_eq!(game.frame(), &terminal);
        }
    }
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_a_large_actor_contact_epochs_remain_stable() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    let body = body(&samples[0]);
    let actor = named_id(body, "actors", "大角色");
    let map = load(&samples[0]).unwrap();
    let mut game = map.start(&actor).unwrap();
    let mut first = std::collections::BTreeMap::<String, u64>::new();
    // 两侧墙等距，按真实 source_id 分别记录，不预设碰撞只来自某一侧。
    for _ in 0..200 {
        let token = game.token();
        let frame = game
            .step(token, crate::motion::Drive::Manual([1., 0.]))
            .unwrap();
        assert!(!frame.completed);
        for event in frame
            .events
            .iter()
            .filter(|event| event.kind == "contactBegin")
        {
            assert_eq!(body["shapes"][&event.source_id]["role"], "solid");
            assert!(event.contact_epoch > 0);
            assert!(
                first
                    .insert(event.source_id.clone(), event.contact_epoch)
                    .is_none(),
                "同一墙面持续接触不得重复开始"
            );
        }
    }
    assert_eq!(first.len(), 2, "在窄门的精确中线上应同时接触两侧墙端");
    let mut ended = std::collections::BTreeMap::<String, u64>::new();
    for _ in 0..70 {
        let token = game.token();
        let frame = game
            .step(token, crate::motion::Drive::Manual([-1., 0.]))
            .unwrap();
        assert!(!frame.completed);
        for event in frame
            .events
            .iter()
            .filter(|event| event.kind == "contactEnd")
        {
            if let Some(epoch) = first.get(&event.source_id) {
                assert_eq!(*epoch, event.contact_epoch, "离开必须结束同一接触代");
                assert!(
                    ended
                        .insert(event.source_id.clone(), event.contact_epoch)
                        .is_none()
                );
            }
        }
    }
    assert_eq!(ended, first, "所有已接触墙面都必须真实离开");
    let mut second = std::collections::BTreeMap::<String, u64>::new();
    for _ in 0..160 {
        let token = game.token();
        let frame = game
            .step(token, crate::motion::Drive::Manual([1., 0.]))
            .unwrap();
        assert!(!frame.completed);
        for event in frame
            .events
            .iter()
            .filter(|event| event.kind == "contactBegin")
        {
            assert_eq!(body["shapes"][&event.source_id]["role"], "solid");
            if let Some(previous) = first.get(&event.source_id) {
                assert!(
                    event.contact_epoch > *previous,
                    "再次接触同一墙面必须递增代次"
                );
            }
            assert!(
                second
                    .insert(event.source_id.clone(), event.contact_epoch)
                    .is_none(),
                "再次长按时同一墙面不得连发开始事件"
            );
        }
    }
    assert!(
        first.keys().any(|id| second.contains_key(id)),
        "再次前进必须重新接触原墙面"
    );
    assert!(!game.frame().completed, "撞墙停留不应通关");
}
