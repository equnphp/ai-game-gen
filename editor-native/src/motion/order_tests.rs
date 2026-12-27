//! 使用 Core 当次真实快照验证玩家导航命令；不改写快照正文。
use super::{
    NavStatus, NavigationOptions, Playback,
    gate_tests::{body, load, named_id, sample},
};
use crate::motion::Drive;

// 每个固定步的位移不得超过角色已登记的最大速度，避免命令替换产生瞬移。
fn step(game: &mut Playback, drive: Drive, max_speed: f64) {
    let before = game.frame().position;
    let token = game.token();
    let frame = game.step(token, drive).expect("固定步应成功");
    let distance = (frame.position[0] - before[0]).hypot(frame.position[1] - before[1]);
    assert!(
        distance <= max_speed / 60. + 1e-6,
        "单步位移异常：{distance}"
    );
}

fn game() -> (Playback, f64) {
    let source = sample("GG_MOTION_GATE=");
    let body = body(&source);
    let actor = named_id(body, "actors", "小角色");
    let speed = body["actors"][&actor]["speedMmPerSec"].as_f64().unwrap();
    let map = load(&source).expect("读取已固定的门事件快照");
    (map.start(&actor).expect("样本角色应能出生"), speed)
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn replacing_a_moving_target_brakes_and_reaches_only_the_new_point() {
    let (mut game, speed) = game();
    let first = [3500., 3500.];
    let replacement = [2500., 2500.];
    let old = game.token();
    let first_id = game
        .move_to(old, first, NavigationOptions::default())
        .unwrap();
    assert_eq!(
        game.step(old, Drive::Continue).err(),
        Some("MOVE_INPUT_STALE")
    );
    assert_eq!(game.navigation().intent_id, first_id);
    for _ in 0..10 {
        step(&mut game, Drive::Continue, speed);
    }
    assert!(game.frame().position[0] > 2500.);
    assert!(game.frame().velocity[0] > 0., "改点前必须真实处于运动中");

    let before_replacement = game.frame().position;
    let replaced = game.token();
    let new_id = game
        .move_to(replaced, replacement, NavigationOptions::default())
        .unwrap();
    assert!(new_id > first_id);
    assert_eq!(
        game.step(replaced, Drive::Continue).err(),
        Some("MOVE_INPUT_STALE")
    );
    assert_eq!(
        game.frame().position,
        before_replacement,
        "接单不能改变物理位置"
    );

    let mut braking = false;
    let mut stopped = false;
    let mut arrived = false;
    for _ in 0..600 {
        step(&mut game, Drive::Continue, speed);
        braking |= game.navigation().status == NavStatus::Braking;
        if !stopped && game.frame().velocity == [0., 0.] {
            stopped = true;
        }
        if game.navigation().status == NavStatus::Arrived {
            arrived = true;
            break;
        }
        assert_ne!(game.navigation().status, NavStatus::Limited);
        assert_ne!(game.navigation().status, NavStatus::InvalidTarget);
    }
    assert!(braking && stopped, "替换途中目标必须先制动到停止");
    assert!(arrived, "应实际走到新点，不能只返回已接单");
    assert_eq!(game.navigation().intent_id, new_id);
    let at = game.frame().position;
    assert!((at[0] - replacement[0]).hypot(at[1] - replacement[1]) < 1e-6);
    assert_ne!(at, first);
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn cancel_manual_and_pause_cannot_revive_old_route() {
    // 手动接管单独覆盖非零和归零；暂停要经过恢复才继续推进固定步。
    for method in 0..4 {
        let (mut game, speed) = game();
        let original = [3500., 3500.];
        let token = game.token();
        game.move_to(token, original, NavigationOptions::default())
            .unwrap();
        for _ in 0..8 {
            step(&mut game, Drive::Continue, speed);
        }
        assert!(game.frame().velocity[0] > 0.);
        match method {
            0 => {
                let token = game.token();
                game.cancel_route(token).unwrap();
                assert_eq!(
                    game.step(token, Drive::Continue).err(),
                    Some("MOVE_INPUT_STALE")
                );
            }
            1 => step(&mut game, Drive::Manual([1., 0.]), speed),
            2 => step(&mut game, Drive::Manual([0., 0.]), speed),
            _ => {
                let old = game.token();
                game.set_paused(true);
                assert_eq!(game.step(old, Drive::Continue).err(), Some("MOVE_PAUSED"));
                game.set_paused(false);
                assert_eq!(
                    game.step(old, Drive::Continue).err(),
                    Some("MOVE_INPUT_STALE")
                );
            }
        }
        for _ in 0..40 {
            step(&mut game, Drive::Continue, speed);
            assert_ne!(
                game.navigation().status,
                NavStatus::Following,
                "旧目标不能自动恢复"
            );
            assert_ne!(game.navigation().status, NavStatus::Arrived);
        }
        let stopped = game.frame().position;
        assert_eq!(game.frame().velocity, [0., 0.]);
        for _ in 0..40 {
            step(&mut game, Drive::Continue, speed);
        }
        assert_eq!(game.frame().position, stopped, "制动后不能继续追旧目标");
        assert_ne!(stopped, original);
    }
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn approach_real_sensor_reaches_the_requested_interaction_range() {
    let source = sample("GG_MOTION_GATE=");
    let b = body(&source);
    let actor = named_id(b, "actors", "小角色");
    let sensor = named_id(b, "shapes", "开门感应");
    let center = [
        b["shapes"][&sensor]["xMm"].as_f64().unwrap(),
        b["shapes"][&sensor]["zMm"].as_f64().unwrap(),
    ];
    let speed = b["actors"][&actor]["speedMmPerSec"].as_f64().unwrap();
    let map = load(&source).unwrap();
    let mut game = map.start(&actor).unwrap();
    let token = game.token();
    let id = game
        .approach(token, &sensor, 600, true, NavigationOptions::default())
        .unwrap();
    assert_eq!(
        game.step(token, Drive::Continue).err(),
        Some("MOVE_INPUT_STALE")
    );
    let mut arrived = false;
    for _ in 0..900 {
        step(&mut game, Drive::Continue, speed);
        if game.navigation().status == NavStatus::Arrived {
            arrived = true;
            break;
        }
        assert_ne!(game.navigation().status, NavStatus::Limited);
        assert_ne!(game.navigation().status, NavStatus::InvalidTarget);
    }
    assert!(arrived, "接近命令必须实际走到范围内");
    assert_eq!(game.navigation().intent_id, id);
    let p = game.frame().position;
    assert!((p[0] - center[0]).hypot(p[1] - center[1]) <= 600. + 1e-6);
}
