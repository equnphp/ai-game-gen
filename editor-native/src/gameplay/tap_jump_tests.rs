use super::*;
use crate::gameplay::platform::{Action, Block, Kind, Rules, State};

fn deck(x: i32, y: i32, z: i32) -> Block {
    Block {
        min: [x, y - 200, z],
        max: [x + 2400, y, z + 1600],
        kind: Kind::Solid,
        half: 0,
        travel: [0; 3],
    }
}

fn level(target: Block) -> Rules {
    let mut start = deck(0, 0, 0);
    start.max[0] = 1200;
    Rules {
        spawn: [700, 0, 800],
        radius: 150,
        height: 550,
        kill_y: -900,
        depth: false,
        jump: 186,
        speed: 105,
        gravity: 10,
        grace: 5,
        buffer: 6,
        pickups: 0,
        pendulums: 0,
        respawn_index: 0,
        combat: None,
        blocks: vec![start, target],
    }
}

// 只对外部承诺做断言。路径与落点必须能由真实执行器逐步重放，不指定摇杆解法或飞行时长。
fn replay(r: &Rules, start: &State, target: usize) -> State {
    let before = format!("{r:?} {start:?}");
    let actions = plan(r, start, target).expect("应能从原地起跳抵达目标台");
    assert_eq!(format!("{r:?} {start:?}"), before);
    assert!((1..=96).contains(&actions.len()));

    let mut current = start.clone();
    let mut jumps = 0;
    let mut airborne = false;
    for action in actions {
        if action.jump && !current.jump_held {
            jumps += 1;
        }
        if jumps == 0 {
            assert_eq!(action.stick, [0, 0], "不可在起跳前自动助跑");
        }
        assert!(!action.drop);
        let tick = current.tick;
        current.apply(r, &action).expect("每帧必须是合法的平台输入");
        assert_eq!(current.tick, tick + 1);
        assert_eq!(current.failures, start.failures, "死亡复位不能算作到达");
        assert!(!current.air_used);
        airborne |= current.support.is_none();
        if let Some(id) = current.support.filter(|_| airborne) {
            assert_eq!(id, target, "单跳不能借另一落脚点中转");
        }
    }
    assert!(airborne);
    assert_eq!(jumps, 1);
    assert_eq!(current.support, Some(target));
    current
}

#[test]
fn side_jump_is_read_only_and_replays_in_both_directions() {
    for x in [2400, -3400] {
        let r = level(deck(x, 120, 0));
        let s = State::start(&r).unwrap();
        let end = replay(&r, &s, 1);
        assert_eq!(end.foot[2], s.foot[2]);
        assert_eq!(end.foot[1], r.blocks[1].max[1]);
    }
}

#[test]
fn depth_offset_requires_actual_z_movement() {
    let mut r = level(deck(1800, 80, 2100));
    r.depth = true;
    let s = State::start(&r).unwrap();
    let end = replay(&r, &s, 1);
    assert!(end.foot[0] > s.foot[0] && end.foot[2] > s.foot[2]);
}

#[test]
fn authored_jump_strength_gap_depth_and_static_checkpoints_replay() {
    use crate::gameplay::{Rules as GameRules, blueprint::parse};
    // 使用真实第 5 类平台生成规则，逐一将每个中间台替换为静态检查点。
    for jump in [170, 180, 190, 200, 210] {
        for gap in [350, 1000] {
            for depth in [0, 900] {
                for seed in [0, 1] {
                    for checkpoint in 1..=4 {
                        let spec = parse(&format!(
                            r#"{{"title":"跳台","genre":5,"view":"Isometric","seed":{seed},"length":4,"difficulty":3,"parameters":{{"platformGap":{gap},"depthShift":{depth},"jumpSpeed":{jump},"checkpoint":{checkpoint}}}}}"#
                        )).unwrap();
                        let GameRules::Story(story) = spec.rules().unwrap() else {
                            panic!("缺失跳台场景")
                        };
                        let GameRules::Platform(rules) = &story.scenes[0].rules else {
                            panic!("缺失跳台规则")
                        };
                        assert_eq!(usize::from(rules.respawn_index), checkpoint);
                        assert_eq!(rules.jump, jump);
                        assert_eq!(rules.blocks[checkpoint].kind, Kind::Checkpoint);
                        assert_eq!(rules.blocks[checkpoint].travel, [0; 3]);
                        let mut state = State::start(&rules).unwrap();
                        for target in 1..rules.blocks.len() {
                            let actions = plan(&rules, &state, target).unwrap_or_else(|| {
                                panic!("无路径: jump={jump}, gap={gap}, depth={depth}, seed={seed}, checkpoint={checkpoint}, target={target}")
                            });
                            assert!((1..=96).contains(&actions.len()));
                            let prior_failures = state.failures;
                            let prior_stomped = state.stomped.clone();
                            for action in &actions {
                                state.apply(&rules, action).unwrap();
                                assert_eq!(state.failures, prior_failures);
                                assert_eq!(state.stomped, prior_stomped);
                            }
                            assert_eq!(state.support, Some(target));
                            if target == checkpoint {
                                let b = &rules.blocks[target];
                                assert_eq!(
                                    state.checkpoint,
                                    [
                                        (b.min[0] + b.max[0]) / 2,
                                        b.max[1],
                                        (b.min[2] + b.max[2]) / 2
                                    ]
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn moving_platform_uses_its_landing_frame() {
    let r = level(Block {
        travel: [360, 150, 0],
        half: 150,
        ..deck(2200, 40, 0)
    });
    let mut s = State::start(&r).unwrap();
    // 从已有运行帧发起，避免只覆盖移动台的初始相位。
    for _ in 0..7 {
        s.apply(
            &r,
            &Action {
                stick: [0; 2],
                jump: false,
                drop: false,
                strike: false,
            },
        )
        .unwrap();
    }
    let end = replay(&r, &s, 1);
    let target = &r.blocks[1];
    let actual = target.origin(end.tick);
    assert_ne!(actual, target.origin(s.tick));
    assert_eq!(end.foot[1], actual[1] + target.max[1] - target.min[1]);
}

#[test]
fn bounded_wait_replays_idle_frames_on_moving_support_before_jump() {
    // 合成慢速降落台用于确定性验证等待与跟随，不冒充实际摆锤夹具。
    let mut r = level(Block {
        travel: [0, -1800, 0],
        half: 144,
        ..deck(1800, 2200, 0)
    });
    r.blocks[0].travel = [180, 0, 0];
    r.blocks[0].half = 72;
    // 出生必须是静止实心台。通过真实横移登上移动板，不直接注入支撑编号。
    r.blocks.push(deck(-2300, 0, 0));
    r.spawn = [-400, 0, 800];
    let mut start = State::start(&r).unwrap();
    for _ in 0..10 {
        start
            .apply(
                &r,
                &Action {
                    stick: [1000, 0],
                    jump: false,
                    drop: false,
                    strike: false,
                },
            )
            .unwrap();
    }
    assert_eq!(start.support, Some(0));
    assert_eq!(start.failures, 0);
    assert!(plan_with_wait(&r, &start, 1, false).is_none());
    let actions = plan_with_wait(&r, &start, 1, true).expect("应等待移动台进入单跳范围");
    let wait = actions.iter().position(|a| a.jump).unwrap();
    assert!((1..=WAIT_LIMIT).contains(&wait));
    assert!(actions[..wait].iter().all(|a| a.stick == [0, 0] && !a.drop));
    let mut current = start.clone();
    for (i, action) in actions.iter().enumerate() {
        current.apply(&r, action).unwrap();
        assert_eq!(current.failures, start.failures);
        assert_eq!(current.stomped, start.stomped);
        if i < wait {
            assert_eq!(current.support, Some(0));
        }
    }
    assert_ne!(
        r.blocks[0].origin(start.tick + wait as u32),
        r.blocks[0].origin(start.tick)
    );
    assert_eq!(current.support, Some(1));
}

#[test]
fn rejects_same_unknown_airborne_and_still_held() {
    let r = level(deck(2400, 120, 0));
    let mut s = State::start(&r).unwrap();
    for target in [0, r.blocks.len(), usize::MAX] {
        assert!(plan(&r, &s, target).is_none());
    }
    let held = Action {
        stick: [0; 2],
        jump: true,
        drop: false,
        strike: false,
    };
    s.apply(&r, &held).unwrap();
    assert!(s.support.is_none());
    assert!(plan(&r, &s, 1).is_none());
    // 单独排除空中松键，避免测试仅命中按住跳跃键的限制。
    let mut released = s.clone();
    released
        .apply(
            &r,
            &Action {
                stick: [0; 2],
                jump: false,
                drop: false,
                strike: false,
            },
        )
        .unwrap();
    assert!(released.support.is_none() && !released.jump_held);
    assert!(plan(&r, &released, 1).is_none());
    for _ in 0..96 {
        if s.support.is_some() {
            break;
        }
        s.apply(&r, &held).unwrap();
    }
    assert_eq!(s.support, Some(0));
    assert!(s.jump_held);
    assert!(plan(&r, &s, 1).is_none());
}

#[test]
fn high_wall_blocks_an_otherwise_reachable_deck() {
    let mut r = level(deck(2400, 120, 0));
    r.blocks.push(Block {
        min: [1600, -1500, 0],
        max: [1650, 6000, 1600],
        ..deck(0, 0, 0)
    });
    let s = State::start(&r).unwrap();
    assert!(plan(&r, &s, 1).is_none());
}

#[test]
fn death_plane_cannot_be_crossed_to_claim_a_lower_target() {
    let r = level(deck(2300, -1300, 0));
    let s = State::start(&r).unwrap();
    let before = format!("{s:?}");
    assert!(plan(&r, &s, 1).is_none());
    assert_eq!(format!("{s:?}"), before);
}

#[test]
fn distant_deck_is_out_of_single_jump_range() {
    let r = level(deck(20_000, 0, 0));
    let s = State::start(&r).unwrap();
    assert!(plan(&r, &s, 1).is_none());
}
