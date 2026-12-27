//! 真实 B 版地图的单区守卫与移动目标；不更改固定快照。
use super::gate_tests::{body, load, named_id, sample};
use super::*;
use crate::motion::Point;
use uuid::Uuid;

fn id(value: &str) -> Uuid {
    Uuid::parse_str(value).unwrap()
}

// 样本的围栏是未旋转矩形；独立核对实际中心线穿过该遮挡，避免把距离丢失误当失视。
fn crosses_sample_wall(a: Point, b: Point, source: &serde_json::Value) -> bool {
    source["shapes"].as_object().unwrap().values().any(|shape| {
        if shape["kind"] != "box"
            || shape["blocksSight"] != true
            || shape["enabled"] != true
            || shape["yawMilliDeg"] != 0
        {
            return false;
        }
        let center = [
            shape["xMm"].as_f64().unwrap(),
            shape["zMm"].as_f64().unwrap(),
        ];
        let half = [
            shape["widthMm"].as_f64().unwrap() / 2.,
            shape["depthMm"].as_f64().unwrap() / 2.,
        ];
        let (mut enter, mut exit) = (0_f64, 1_f64);
        for axis in 0..2 {
            let delta = b[axis] - a[axis];
            let lo = center[axis] - half[axis];
            let hi = center[axis] + half[axis];
            if delta == 0. {
                if a[axis] < lo || a[axis] > hi {
                    return false;
                }
            } else {
                let t1 = (lo - a[axis]) / delta;
                let t2 = (hi - a[axis]) / delta;
                enter = enter.max(t1.min(t2));
                exit = exit.min(t1.max(t2));
            }
        }
        enter <= exit
    })
}

fn moved(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn new_session(
    map: &StaticMap,
    zone: &str,
    actor: &str,
    guard: Uuid,
    target: Uuid,
) -> CrowdSession {
    let patrol = Patrol::new(vec![[4200., 3500.], [4700., 3500.]], 0, 8000, 700, 12)
        .unwrap()
        .ping_pong();
    CrowdSession::start(
        map,
        zone,
        vec![
            CrowdMember {
                id: guard,
                actor_id: actor.to_owned(),
                position: [4000., 3500.],
                heading: 0.,
                priority: 0,
                behavior: CrowdBehavior::Guard {
                    patrol,
                    target: Some(target),
                },
                wait_ticks: 180,
            },
            CrowdMember {
                id: target,
                actor_id: actor.to_owned(),
                position: [6500., 3500.],
                heading: 0.,
                priority: 0,
                behavior: CrowdBehavior::Idle,
                wait_ticks: 180,
            },
        ],
        None,
    )
    .expect("真实快照上的两名实例应可启动")
}

#[test]
#[ignore = "需同次 Core 快照"]
fn guard_chases_visible_actor_investigates_occlusion_then_resumes_patrol() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let source = &samples.as_array().unwrap()[1];
    let b = body(source);
    let zone = b["entryZoneId"].as_str().unwrap();
    let actor = named_id(b, "actors", "小角色");
    let speed = b["actors"][&actor]["speedMmPerSec"].as_f64().unwrap();
    let map = load(source).expect("读取实际 B 版快照");
    let guard = id("11111111-1111-4111-8111-111111111111");
    let target = id("22222222-2222-4222-8222-222222222222");
    let guard_start = [4000., 3500.];
    let target_start = [6500., 3500.];
    assert!(
        !crosses_sample_wall(guard_start, target_start, b),
        "初始连线应通过实际门缝"
    );
    let mut session = new_session(&map, zone, &actor, guard, target);
    let mut control = new_session(&map, zone, &actor, guard, target);

    let mut saw_chase = false;
    for _ in 0..12 {
        let token = session.token();
        let frame = session.step(token, &[]).unwrap();
        saw_chase |= frame.members[&guard].phase == Some(PatrolPhase::Chase);
        let token = control.token();
        control.step(token, &[]).unwrap();
    }
    assert!(saw_chase);
    assert!(
        moved(session.frame().members[&guard].position, guard_start) > 1.,
        "追击必须实际移动"
    );

    // 目标沿围栏东侧向北移动，越过门缝后由真实围栏遮断视线。
    let token = session.token();
    session
        .step(
            token,
            &[CrowdCommand::Assign {
                id: target,
                behavior: CrowdBehavior::MoveTo([6500., 6000.]),
            }],
        )
        .unwrap();
    let token = control.token();
    control
        .step(
            token,
            &[CrowdCommand::Assign {
                id: target,
                behavior: CrowdBehavior::MoveTo([6500., 6000.]),
            }],
        )
        .unwrap();
    let mut first_hidden_target = None;
    let mut guard_at_loss = [0., 0.];
    let mut target_moved_hidden = false;
    let mut guard_moved_investigating = false;
    let mut saw_return = false;
    let mut resumed = false;
    let mut stopped_control_target = false;
    let mut compared_hidden_steps = 0;
    for _ in 0..500 {
        let old_guard = session.frame().members[&guard].position;
        let old_target = session.frame().members[&target].position;
        let token = session.token();
        let frame = session.step(token, &[]).unwrap();
        // 从首次失视后的下一步开始，对照局让目标刹停；两局守卫不能读取各自的新隐身坐标。
        let token = control.token();
        let reference = if first_hidden_target.is_some() && !stopped_control_target {
            stopped_control_target = true;
            control
                .step(
                    token,
                    &[CrowdCommand::Assign {
                        id: target,
                        behavior: CrowdBehavior::Idle,
                    }],
                )
                .unwrap()
        } else {
            control.step(token, &[]).unwrap()
        };
        let g = &frame.members[&guard];
        let t = &frame.members[&target];
        assert!(
            moved(old_guard, g.position) <= speed / 60. + 1e-6,
            "守卫不能瞬移"
        );
        assert!(
            moved(old_target, t.position) <= speed / 60. + 1e-6,
            "目标不能瞬移"
        );
        if g.phase == Some(PatrolPhase::Investigate) {
            if first_hidden_target.is_none() {
                assert!(
                    crosses_sample_wall(g.position, t.position, b),
                    "失视须由真实围栏造成"
                );
                first_hidden_target = Some(t.position);
                guard_at_loss = g.position;
            }
            target_moved_hidden |= moved(first_hidden_target.unwrap(), t.position) > 10.;
            guard_moved_investigating |= moved(guard_at_loss, g.position) > 1.;
            if stopped_control_target {
                let other = &reference.members[&guard];
                assert_eq!(other.phase, Some(PatrolPhase::Investigate));
                assert!(
                    moved(other.position, g.position) <= 1e-6,
                    "调查不能追踪不可见目标的新坐标"
                );
                compared_hidden_steps += 1;
            }
        } else if first_hidden_target.is_some() && g.phase == Some(PatrolPhase::Return) {
            saw_return = true;
        } else if saw_return && matches!(g.phase, Some(PatrolPhase::Patrol | PatrolPhase::Dwell)) {
            resumed = true;
            break;
        }
    }
    assert!(first_hidden_target.is_some(), "目标绕过围栏后必须失视");
    assert!(target_moved_hidden, "遮挡后的目标必须真实移动");
    assert!(guard_moved_investigating, "调查阶段必须有真实位移");
    assert!(
        compared_hidden_steps > 0,
        "需要比较隐藏目标改变后的两局守卫"
    );
    assert!(saw_return && resumed, "记忆超时后必须回到原巡逻路线");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn guard_returns_when_last_seen_point_is_not_standable_for_its_body() {
    // A 版原生窄门允许小角色进入门心，但大角色无法在同一点站立。
    let samples = sample("GG_MOTION_SAMPLES=");
    let source = &samples.as_array().unwrap()[0];
    let b = body(source);
    let zone = b["entryZoneId"].as_str().unwrap();
    let large = named_id(b, "actors", "大角色");
    let small = named_id(b, "actors", "小角色");
    let map = load(source).expect("读取实际 A 版 Core 快照");
    let target_point = [6000., 3500.];
    let opened = map.initial_gates().unwrap();
    assert!(
        map.at_foot(&small, zone, target_point, &opened).is_ok(),
        "小目标必须能实际站在门心"
    );
    assert!(
        map.at_foot(&large, zone, target_point, &opened).is_err(),
        "大守卫不能在最后所见点站立"
    );
    assert!(
        !crosses_sample_wall([4500., 3500.], target_point, b),
        "观察必须经过真实门缝"
    );

    let guard = id("33333333-3333-4333-8333-333333333333");
    let target = id("44444444-4444-4444-8444-444444444444");
    let patrol = Patrol::new(vec![[4000., 3500.], [4800., 3500.]], 0, 5000, 900, 6)
        .unwrap()
        .ping_pong();
    let mut game = CrowdSession::start(
        &map,
        zone,
        vec![
            CrowdMember {
                id: guard,
                actor_id: large.clone(),
                position: [4500., 3500.],
                heading: 0.,
                priority: 0,
                behavior: CrowdBehavior::Guard {
                    patrol,
                    target: Some(target),
                },
                wait_ticks: 180,
            },
            CrowdMember {
                id: target,
                actor_id: small,
                position: target_point,
                heading: 0.,
                priority: 0,
                behavior: CrowdBehavior::Idle,
                wait_ticks: 180,
            },
        ],
        None,
    )
    .expect("两种真实体型在各自位置都应可启动");

    let token = game.token();
    let first = game.step(token, &[]).unwrap();
    assert_eq!(first.members[&target].position, target_point);
    assert_eq!(
        first.members[&guard].phase,
        Some(PatrolPhase::Chase),
        "先证明守卫看见该目标"
    );

    // 下一固定步移除目标；仅能调查上一提交帧见到的门心，不能伪造其它位置。
    let token = game.token();
    let frame = game.step(token, &[CrowdCommand::Remove(target)]).unwrap();
    assert!(!frame.members.contains_key(&target));
    assert_eq!(frame.members[&guard].phase, Some(PatrolPhase::Investigate));
    let mut saw_return = false;
    let mut resumed = false;
    let max_step = b["actors"][&large]["speedMmPerSec"].as_f64().unwrap() / 60.;
    for _ in 0..400 {
        let before = game.frame().members[&guard].position;
        let token = game.token();
        let frame = game.step(token, &[]).unwrap();
        let g = &frame.members[&guard];
        assert!(
            moved(before, g.position) <= max_step + 1e-6,
            "恢复巡逻不得瞬移"
        );
        if g.phase == Some(PatrolPhase::Return) {
            saw_return = true;
        }
        if saw_return && matches!(g.phase, Some(PatrolPhase::Patrol | PatrolPhase::Dwell)) {
            resumed = true;
            break;
        }
    }
    assert!(
        saw_return && resumed,
        "不可站的最后所见点不能让守卫永久停止巡逻"
    );
}
