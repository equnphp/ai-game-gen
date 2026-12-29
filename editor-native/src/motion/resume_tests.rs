use super::gate_tests::{body, load, named_id, sample};
use super::*;
use crate::motion::Drive;

// 每个用例只清理由自身创建的独立目录。
pub(super) struct TempRoot(pub(super) std::path::PathBuf);

impl TempRoot {
    pub(super) fn new() -> Self {
        // 独立冒险的存档用例无需作者样本。明确传入的样本路径仍须真实存在，
        // 依赖具体作者内容的用例继续由 sample() 读取并严格校验，不在此伪造输入。
        let base = match std::env::var_os("GG_MOTION_SAMPLES") {
            Some(report) => std::fs::canonicalize(report).unwrap().parent().unwrap().to_owned(),
            None => std::env::temp_dir(),
        };
        let root = base.join(format!("motion-resume-{}", Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn resume_game(slot: &mut PlayerSlot) -> Playback {
    let mut game = slot.resume().unwrap().unwrap();
    assert!(game.is_paused());
    assert_eq!(game.progress(), crate::motion::Progress::Idle);
    let old = game.frame().clone();
    assert_eq!(game.step(game.token(), Drive::Continue), Err("MOVE_PAUSED"));
    assert_eq!(game.frame(), &old);
    game.set_paused(false);
    game
}

const SLOT1: &str = "4bff1240-8888-4111-8222-000000000001";
const SLOT2: &str = "4bff1240-8888-4111-8222-000000000002";

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn transfer_round_trip_preserves_target_zone_and_rejects_old_token() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_TRANSFER=");
    let actor = named_id(body(&source), "actors", "小角色");
    let arrival = named_id(body(&source), "anchors", "传送落点");
    let target_zone = body(&source)["anchors"][&arrival]["zoneId"]
        .as_str()
        .unwrap();
    let map = load(&source).unwrap();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    assert!(slot.resume().unwrap().is_none());
    let mut play = slot.start_new().unwrap();
    for _ in 0..500 {
        play.step(play.token(), Drive::Manual([1., 0.])).unwrap();
        if play.frame().zone_id == target_zone {
            break;
        }
    }
    assert_eq!(play.frame().zone_id, target_zone);
    assert!(!play.frame().completed && play.frame().tick > 0);
    let saved = play.frame().clone();
    let old_token = play.token();
    assert_eq!(slot.save(&play).unwrap(), 1);
    drop(play);
    drop(slot);

    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    let mut resumed = resume_game(&mut slot);
    assert_eq!(resumed.frame().zone_id, target_zone);
    assert_eq!(resumed.frame().tick, saved.tick);
    assert_eq!(resumed.frame().position, saved.position);
    assert_eq!(resumed.frame().velocity, saved.velocity);
    assert!(!resumed.frame().completed);
    assert_eq!(
        resumed.step(old_token, Drive::Continue).map(|_| ()),
        Err("MOVE_INPUT_STALE")
    );
    assert!(
        !resumed
            .step(resumed.token(), Drive::Manual([0., 0.]))
            .unwrap()
            .completed
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn deferred_gate_survives_reopen_and_closes_after_departure() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&source), "actors", "小角色");
    let gate = named_id(body(&source), "shapes", "闭合门");
    let map = load(&source).unwrap();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    assert!(slot.resume().unwrap().is_none());
    let mut play = slot.start_new().unwrap();
    for _ in 0..500 {
        play.step(play.token(), Drive::Manual([1., 0.])).unwrap();
        if play.frame().deferred.contains(&gate) {
            break;
        }
    }
    assert!(play.frame().opened.contains(&gate) && play.frame().deferred.contains(&gate));
    let before = play.frame().clone();
    assert_eq!(slot.save(&play).unwrap(), 1);
    drop(play);
    drop(slot);
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    let mut resumed = resume_game(&mut slot);
    assert_eq!(resumed.frame().tick, before.tick);
    assert_eq!(resumed.frame().position, before.position);
    assert_eq!(resumed.frame().velocity, before.velocity);
    assert!(resumed.frame().opened.contains(&gate) && resumed.frame().deferred.contains(&gate));
    let mut closed = false;
    for _ in 0..500 {
        let frame = resumed
            .step(resumed.token(), Drive::Manual([1., 0.]))
            .unwrap();
        if !frame.opened.contains(&gate) {
            assert!(!frame.deferred.contains(&gate));
            closed = true;
            break;
        }
        assert!(!frame.completed);
    }
    assert!(closed, "离开门后必须解除延期并关闭");
    assert_eq!(slot.save(&resumed).unwrap(), 2);
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn sensor_overlap_and_once_signal_survive_reopen_and_reentry() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_GATE=");
    let doc = body(&source);
    let actor = named_id(doc, "actors", "小角色");
    let sensor = named_id(doc, "shapes", "开门感应");
    let signal = named_id(doc, "flows", "开门信号");
    let center = [
        doc["shapes"][&sensor]["xMm"].as_f64().unwrap(),
        doc["shapes"][&sensor]["zMm"].as_f64().unwrap(),
    ];
    let radius = doc["actors"][&actor]["radiusMm"].as_f64().unwrap()
        + doc["shapes"][&sensor]["radiusMm"].as_f64().unwrap();
    let map = load(&source).unwrap();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    assert!(slot.resume().unwrap().is_none());
    let mut play = slot.start_new().unwrap();
    let mut signal_count = 0;
    for _ in 0..200 {
        let frame = play.step(play.token(), Drive::Manual([1., 0.])).unwrap();
        signal_count += frame
            .effects
            .iter()
            .filter(|effect| effect.flow_id == signal)
            .count();
        if signal_count > 0 {
            break;
        }
    }
    assert_eq!(signal_count, 1);
    // 先在感应器内部刹停，再持久化一次性信号水位。
    for _ in 0..60 {
        let frame = play.step(play.token(), Drive::Manual([0., 0.])).unwrap();
        signal_count += frame
            .effects
            .iter()
            .filter(|effect| effect.flow_id == signal)
            .count();
        if frame.velocity == [0., 0.] {
            break;
        }
    }
    assert_eq!(signal_count, 1);
    assert_eq!(play.frame().velocity, [0., 0.]);
    assert!(
        (play.frame().position[0] - center[0]).hypot(play.frame().position[1] - center[1]) < radius
    );
    assert_eq!(slot.save(&play).unwrap(), 1);
    drop(play);
    drop(slot);
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    let mut resumed = resume_game(&mut slot);
    for _ in 0..30 {
        let frame = resumed
            .step(resumed.token(), Drive::Manual([0., 0.]))
            .unwrap();
        assert!(
            !frame
                .events
                .iter()
                .any(|event| event.source_id == sensor && event.kind == "enter")
        );
        assert!(!frame.effects.iter().any(|effect| effect.flow_id == signal));
    }
    let mut exited = false;
    for _ in 0..100 {
        let frame = resumed
            .step(resumed.token(), Drive::Manual([-1., 0.]))
            .unwrap();
        assert!(!frame.effects.iter().any(|effect| effect.flow_id == signal));
        if frame
            .events
            .iter()
            .any(|event| event.source_id == sensor && event.kind == "exit")
        {
            exited = true;
            break;
        }
    }
    assert!(exited);
    let mut entered = false;
    for _ in 0..150 {
        let frame = resumed
            .step(resumed.token(), Drive::Manual([1., 0.]))
            .unwrap();
        assert!(!frame.effects.iter().any(|effect| effect.flow_id == signal));
        if frame
            .events
            .iter()
            .any(|event| event.source_id == sensor && event.kind == "enter")
        {
            entered = true;
            break;
        }
    }
    assert!(entered, "离开后重新进入必须产生新事件，但不重复 once 信号");
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn resumed_route_does_not_restart_and_pause_invalidates_old_controls() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&source), "actors", "小角色");
    let map = load(&source).unwrap();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    assert!(slot.resume().unwrap().is_none());
    let mut play = slot.start_new().unwrap();
    play.follow_from_rest(play.token(), [5100., 3500.], 100_000)
        .unwrap();
    for _ in 0..10 {
        play.step(play.token(), Drive::Continue).unwrap();
    }
    assert!(play.frame().tick > 0 && play.frame().velocity[0] > 0.);
    let before = play.frame().clone();
    let old_token = play.token();
    assert_eq!(slot.save(&play).unwrap(), 1);
    drop(play);
    drop(slot);
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    let mut resumed = resume_game(&mut slot);
    assert_eq!(resumed.frame().position, before.position);
    assert_eq!(resumed.frame().velocity, before.velocity);
    assert_eq!(
        resumed.step(old_token, Drive::Continue).map(|_| ()),
        Err("MOVE_INPUT_STALE")
    );
    for _ in 0..60 {
        resumed.step(resumed.token(), Drive::Continue).unwrap();
    }
    let stopped = resumed.frame().position;
    assert_eq!(resumed.frame().velocity, [0., 0.]);
    assert!(stopped[0] < 5100., "恢复后不得复活旧路线");
    for _ in 0..30 {
        resumed.step(resumed.token(), Drive::Continue).unwrap();
    }
    assert_eq!(resumed.frame().position, stopped);
    let pre_pause = resumed.token();
    resumed.set_paused(true);
    assert_eq!(slot.save(&resumed).unwrap(), 2);
    drop(resumed);
    drop(slot);
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    let mut paused = slot.resume().unwrap().unwrap();
    let before = paused.frame().clone();
    assert_eq!(
        paused.step(paused.token(), Drive::Continue).map(|_| ()),
        Err("MOVE_PAUSED")
    );
    assert_eq!(paused.frame(), &before);
    paused.set_paused(false);
    assert_eq!(
        paused.step(pre_pause, Drive::Continue).map(|_| ()),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(
        paused
            .step(paused.token(), Drive::Continue)
            .unwrap()
            .position,
        stopped
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn slots_and_actors_do_not_resume_each_others_progress() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_GATE=");
    let small = named_id(body(&source), "actors", "小角色");
    let large = named_id(body(&source), "actors", "大角色");
    let map = load(&source).unwrap();
    let mut first = PlayerSlot::for_test(&map, &small, &root.0, SLOT1).unwrap();
    assert!(first.resume().unwrap().is_none());
    let mut game1 = first.start_new().unwrap();
    for _ in 0..10 {
        game1.step(game1.token(), Drive::Manual([1., 0.])).unwrap();
    }
    let saved1 = game1.frame().clone();
    assert_eq!(first.save(&game1).unwrap(), 1);
    drop(game1);
    drop(first);
    let mut second = PlayerSlot::for_test(&map, &large, &root.0, SLOT2).unwrap();
    assert!(second.resume().unwrap().is_none());
    let mut game2 = second.start_new().unwrap();
    for _ in 0..20 {
        game2.step(game2.token(), Drive::Manual([1., 0.])).unwrap();
    }
    let saved2 = game2.frame().clone();
    assert_eq!(second.save(&game2).unwrap(), 1);
    drop(game2);
    drop(second);
    let mut first = PlayerSlot::for_test(&map, &small, &root.0, SLOT1).unwrap();
    let first_game = first.resume().unwrap().unwrap();
    assert_eq!(first_game.frame().actor_id, small);
    assert_eq!(first_game.frame().tick, saved1.tick);
    assert_eq!(first_game.frame().position, saved1.position);
    drop(first_game);
    drop(first);
    let mut second = PlayerSlot::for_test(&map, &large, &root.0, SLOT2).unwrap();
    let second_game = second.resume().unwrap().unwrap();
    assert_eq!(second_game.frame().actor_id, large);
    assert_eq!(second_game.frame().tick, saved2.tick);
    assert_eq!(second_game.frame().position, saved2.position);
    drop(second_game);
    drop(second);
    // 不允许用另一角色读取该槽；缺档和明确拒绝均不能返回他人的进度。
    if let Ok(mut wrong_actor) = PlayerSlot::for_test(&map, &large, &root.0, SLOT1) {
        assert!(!matches!(wrong_actor.resume(), Ok(Some(_))));
    }
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn same_actor_and_slot_are_isolated_between_ab_snapshots() {
    let root = TempRoot::new();
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    let actor_a = named_id(body(&samples[0]), "actors", "小角色");
    let actor_b = named_id(body(&samples[1]), "actors", "小角色");
    assert_eq!(actor_a, actor_b);
    let a = load(&samples[0]).unwrap();
    let b = load(&samples[1]).unwrap();
    assert_ne!(a.source_hash(), b.source_hash());

    // 相同本机槽和角色也必须绑定固定快照的版本身份。
    let mut slot_a = PlayerSlot::for_test(&a, &actor_a, &root.0, SLOT1).unwrap();
    assert!(slot_a.resume().unwrap().is_none());
    let mut play_a = slot_a.start_new().unwrap();
    for _ in 0..10 {
        play_a
            .step(play_a.token(), Drive::Manual([1., 0.]))
            .unwrap();
    }
    let saved_a = play_a.frame().clone();
    assert_eq!(slot_a.save(&play_a).unwrap(), 1);
    drop(play_a);
    drop(slot_a);

    let mut slot_b = PlayerSlot::for_test(&b, &actor_b, &root.0, SLOT1).unwrap();
    assert!(slot_b.resume().unwrap().is_none(), "B 版不能读取 A 版进度");
    let mut play_b = slot_b.start_new().unwrap();
    for _ in 0..20 {
        play_b
            .step(play_b.token(), Drive::Manual([1., 0.]))
            .unwrap();
    }
    let saved_b = play_b.frame().clone();
    assert_ne!(saved_a.tick, saved_b.tick);
    assert_eq!(slot_b.save(&play_b).unwrap(), 1);
    drop(play_b);
    drop(slot_b);

    let mut slot_a = PlayerSlot::for_test(&a, &actor_a, &root.0, SLOT1).unwrap();
    let resumed_a = slot_a.resume().unwrap().unwrap();
    assert_eq!(resumed_a.source_hash(), a.source_hash());
    assert_eq!(resumed_a.frame().actor_id, actor_a);
    assert_eq!(resumed_a.frame().run_id, saved_a.run_id);
    assert_eq!(resumed_a.frame().tick, saved_a.tick);
    assert_eq!(resumed_a.frame().position, saved_a.position);
    assert_eq!(resumed_a.frame().velocity, saved_a.velocity);
    drop(resumed_a);
    drop(slot_a);
    let mut slot_b = PlayerSlot::for_test(&b, &actor_b, &root.0, SLOT1).unwrap();
    let resumed_b = slot_b.resume().unwrap().unwrap();
    assert_eq!(resumed_b.source_hash(), b.source_hash());
    assert_eq!(resumed_b.frame().actor_id, actor_b);
    assert_eq!(resumed_b.frame().run_id, saved_b.run_id);
    assert_eq!(resumed_b.frame().tick, saved_b.tick);
    assert_eq!(resumed_b.frame().position, saved_b.position);
    assert_eq!(resumed_b.frame().velocity, saved_b.velocity);
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn completed_run_reopens_terminal_without_replaying_events() {
    let root = TempRoot::new();
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    let source = &samples[1];
    let doc = body(source);
    let actor = named_id(doc, "actors", "小角色");
    let target = named_id(doc, "shapes", "终点");
    let end = [
        doc["shapes"][&target]["xMm"].as_f64().unwrap(),
        doc["shapes"][&target]["zMm"].as_f64().unwrap(),
    ];
    let flows: Vec<_> = doc["flows"]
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
    assert_eq!(flows.len(), 1);
    let map = load(source).unwrap();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    assert!(slot.resume().unwrap().is_none());
    let mut play = slot.start_new().unwrap();
    play.follow_from_rest(play.token(), end, 100_000).unwrap();
    let (mut enters, mut completes) = (0, 0);
    for _ in 0..1200 {
        let frame = play.step(play.token(), Drive::Continue).unwrap();
        enters += frame
            .events
            .iter()
            .filter(|event| event.source_id == target && event.kind == "enter")
            .count();
        completes += frame
            .effects
            .iter()
            .filter(|effect| effect.flow_id == flows[0])
            .count();
        if frame.completed {
            break;
        }
    }
    assert!(play.frame().completed && play.frame().tick > 0);
    assert_eq!((enters, completes), (1, 1));
    let terminal = play.frame().clone();
    assert_eq!(slot.save(&play).unwrap(), 1);
    drop(play);
    drop(slot);

    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT1).unwrap();
    let mut resumed = slot.resume().unwrap().unwrap();
    assert!(resumed.frame().completed);
    assert_eq!(resumed.frame().run_id, terminal.run_id);
    assert_eq!(resumed.frame().tick, terminal.tick);
    assert_eq!(resumed.frame().position, terminal.position);
    assert_eq!(resumed.frame().velocity, terminal.velocity);
    assert!(
        resumed.frame().events.is_empty() && resumed.frame().effects.is_empty(),
        "恢复不能补发终点事件或效果"
    );
    let restored = resumed.frame().clone();
    assert_eq!(
        resumed.step(resumed.token(), Drive::Continue).map(|_| ()),
        Err("MOVE_RUN_COMPLETED")
    );
    assert_eq!(resumed.frame(), &restored, "拒绝终态输入不能再次发布事件");
}
