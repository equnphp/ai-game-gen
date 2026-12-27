//! 普通地图的运行时命令。固定版本来自本次 Core，两种关门分支均使用真实提交的运行规则。
use super::{
    NavStatus as Status, NavigationOptions, Playback,
    gate_tests::{body, load, named_id, sample},
};
use crate::motion::{Drive, TravelCost};

fn next(game: &mut Playback) -> Status {
    game.step(game.token(), Drive::Continue).unwrap();
    game.navigation().status
}
fn arrive(game: &mut Playback) {
    for _ in 0..1200 {
        match next(game) {
            Status::Arrived => return,
            Status::Braking | Status::Following => {}
            s => panic!("目标意外终止 {s:?}"),
        }
    }
    panic!("未在固定步预算内到达");
}

#[test]
#[ignore = "需要同次 Core 门快照"]
fn physical_object_can_be_approached_twice_without_opening_it() {
    let s = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&s), "actors", "大角色");
    let gate = named_id(body(&s), "shapes", "闭合门");
    let map = load(&s).unwrap();
    let mut game = map.start(&actor).unwrap();
    let mut prior = None;
    for _ in 0..2 {
        let id = game
            .approach(game.token(), &gate, 650, true, NavigationOptions::default())
            .unwrap();
        arrive(&mut game);
        let f = game.frame();
        assert!(f.opened.is_empty() && f.effects.is_empty());
        assert!(f.position[0] <= 5400. && (f.position[0] - 5350.).abs() < 1e-6);
        assert_eq!(f.velocity, [0.; 2]);
        assert!((f.heading - std::f64::consts::FRAC_PI_2).abs() < 1e-7);
        if let Some((at, last)) = prior {
            assert_eq!(f.position, at);
            assert!(id > last);
            assert_eq!(game.navigation().route_cost, Some(0));
        }
        prior = Some((f.position, id));
    }
    println!(
        "GG_ROUTE_INTERACT=foot:{:?} reach:650 heading:{} opened:0 repeat:0",
        game.frame().position,
        game.frame().heading
    );
}

#[test]
#[ignore = "需要同次 Core 门快照"]
fn nearby_sensor_behind_door_requires_a_real_line_of_sight() {
    let s = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&s), "actors", "大角色");
    let sensor = named_id(body(&s), "shapes", "终点");
    let mut game = load(&s).unwrap().start(&actor).unwrap();
    // 出生点与目标只差 7000，但门关闭；站在墙前不能径直交互。
    game.approach(
        game.token(),
        &sensor,
        8000,
        true,
        NavigationOptions::default(),
    )
    .unwrap();
    assert_eq!(next(&mut game), Status::Following);
    arrive(&mut game);
    let f = game.frame();
    assert!(f.opened.is_empty() && !f.completed && f.position[1] > 4000.);
    let expected = (9500. - f.position[0]).atan2(3500. - f.position[1]);
    assert!((expected - f.heading).abs() < 1e-7);
}

#[test]
#[ignore = "需要同次 Core 门快照"]
fn waiting_for_a_door_never_pays_or_restarts_the_clock() {
    let s = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&s), "actors", "大角色");
    let mut game = load(&s).unwrap().start(&actor).unwrap();
    let start = game.frame().position;
    let options = NavigationOptions {
        wait_ticks: 17,
        ..Default::default()
    };
    game.move_to(game.token(), [6000., 3500.], options).unwrap();
    for tick in 1..=17 {
        if tick == 9 {
            game.set_costs(
                game.token(),
                TravelCost::economic(12, 10, &[2; 120]).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(next(&mut game), Status::Waiting);
        assert_eq!(game.navigation().waited, tick);
        assert_eq!(game.frame().position, start);
        assert!(game.frame().effects.is_empty() && game.frame().opened.is_empty());
    }
    assert_eq!(next(&mut game), Status::Timeout);
    assert_eq!(game.navigation().waited, 17);
    assert_eq!(game.frame().generation, 1);
    game.move_to(
        game.token(),
        [6000., 3500.],
        NavigationOptions {
            wait_ticks: 0,
            ..options
        },
    )
    .unwrap();
    assert_eq!(next(&mut game), Status::Blocked);
    game.move_to(game.token(), [6000., 1500.], options).unwrap();
    assert_eq!(next(&mut game), Status::InvalidTarget);
}

#[test]
#[ignore = "需要同次 Core 门快照"]
fn closing_the_shortcut_replans_or_waits_on_the_actual_gameplay_tick() {
    for (key, detour) in [("GG_MOTION_DETOUR=", true), ("GG_MOTION_WAIT=", false)] {
        let s = sample(key);
        let actor = named_id(body(&s), "actors", "小角色");
        let gate = named_id(body(&s), "shapes", "近路");
        let mut game = load(&s).unwrap().start(&actor).unwrap();
        assert!(game.frame().opened.contains(&gate));
        let goal = [8500., 3500.];
        let intent = game
            .move_to(game.token(), goal, Default::default())
            .unwrap();
        assert_eq!(next(&mut game), Status::Following);
        assert_eq!(game.navigation().route_cost, Some(60));
        let mut closed = None;
        let mut max_z = 0f64;
        for _ in 0..1000 {
            let status = next(&mut game);
            let f = game.frame();
            max_z = max_z.max(f.position[1]);
            assert_eq!(game.navigation().intent_id, intent);
            if !f.opened.contains(&gate) {
                assert_eq!(f.generation, 2);
                if closed.is_none() {
                    closed = Some(f.tick);
                    assert_eq!(status, Status::Braking);
                    assert_eq!(game.navigation().route_cost, None);
                }
                // 正在关门的那一帧也不能倒推或穿进已闭门体。
                assert!(f.position[0] <= 5600. || f.position[0] >= 6400. || f.position[1] >= 8300.);
            }
            if status == Status::Arrived || status == Status::Waiting {
                break;
            }
        }
        let shut = closed.expect("必须由真实感应事件关门");
        println!(
            "GG_ROUTE_GATE=closed:{} status:{:?} tick:{} max_z:{} pos:{:?}",
            shut,
            game.navigation().status,
            game.frame().tick,
            max_z,
            game.frame().position
        );
        if detour {
            assert_eq!(game.navigation().status, Status::Arrived);
            assert!(max_z >= 8300.);
            assert!((game.frame().position[0] - goal[0]).abs() < 1e-6);
            assert!((game.frame().position[1] - goal[1]).abs() < 1e-6);
        } else {
            let stopped = game.frame().position;
            assert_eq!(game.navigation().status, Status::Waiting);
            assert_eq!(game.frame().velocity, [0.; 2]);
            assert!(stopped[0] <= 5600.);
            for (budget, status) in [(1, Status::Limited), (100_000, Status::Waiting)] {
                game.move_to(
                    game.token(),
                    goal,
                    NavigationOptions {
                        budget,
                        ..Default::default()
                    },
                )
                .unwrap();
                assert_eq!(next(&mut game), status);
                assert_eq!(game.frame().position, stopped);
                assert!(game.frame().opened.is_empty());
            }
            game.set_paused(true);
            game.set_paused(false);
            assert_eq!(next(&mut game), Status::Cancelled);
        }
    }
}

#[test]
#[ignore = "需要同次 Core 门快照"]
fn follow_uses_latest_target_and_cannot_revive_lost_or_replaced_intent() {
    let s = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&s), "actors", "大角色");
    let mut game = load(&s).unwrap().start(&actor).unwrap();
    let id = game
        .follow(game.token(), [5200., 3500.], 500, Default::default())
        .unwrap();
    for _ in 0..20 {
        assert_eq!(next(&mut game), Status::Following);
    }
    let p = [1500., 6500.];
    game.update_follow(game.token(), id, Some(p)).unwrap();
    arrive(&mut game);
    let f = game.frame();
    assert!((f.position[0] - p[0]).hypot(f.position[1] - p[1]) <= 500.);
    assert_eq!(game.navigation().intent_id, id);
    let last = f.position;
    game.update_follow(game.token(), id, Some([4500., 6500.]))
        .unwrap();
    for _ in 0..18 {
        next(&mut game);
    }
    assert_ne!(game.frame().position, last);
    game.update_follow(game.token(), id, None).unwrap();
    for _ in 0..60 {
        assert_eq!(next(&mut game), Status::TargetLost);
    }
    assert_eq!(game.frame().velocity, [0.; 2]);
    let replacement = game
        .follow(game.token(), p, 500, Default::default())
        .unwrap();
    assert!(replacement > id);
    let token = game.token();
    assert_eq!(
        game.update_follow(token, id, Some([3200., 3500.])),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(token, game.token());
    arrive(&mut game);
}

#[test]
#[ignore = "需要同次 Core 传送快照"]
fn transfer_drops_zone_costs_and_inflight_intent() {
    let s = sample("GG_MOTION_TRANSFER=");
    let actor = named_id(body(&s), "actors", "小角色");
    let mut game = load(&s).unwrap().start(&actor).unwrap();
    let zone = game.frame().zone_id.clone();
    game.set_costs(
        game.token(),
        TravelCost::economic(12, 10, &[2; 120]).unwrap(),
    )
    .unwrap();
    game.move_to(game.token(), [5100., 3500.], Default::default())
        .unwrap();
    for _ in 0..200 {
        next(&mut game);
        if game.frame().zone_id != zone {
            break;
        }
    }
    assert_ne!(zone, game.frame().zone_id);
    assert_eq!(game.navigation().cost_revision, 2);
    assert_eq!(game.navigation().status, Status::Cancelled);
    let at = game.frame().position;
    for _ in 0..50 {
        next(&mut game);
    }
    assert_eq!(game.frame().position, at);
    assert!(!game.frame().completed);
}
