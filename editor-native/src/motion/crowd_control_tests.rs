use super::gate_tests::{body, load, named_id, sample};
use super::*;
use uuid::Uuid;

fn ids() -> (Uuid, Uuid, Uuid) {
    (
        Uuid::parse_str("10000000-0000-4000-8000-000000000001").unwrap(),
        Uuid::parse_str("10000000-0000-4000-8000-000000000002").unwrap(),
        Uuid::parse_str("10000000-0000-4000-8000-000000000003").unwrap(),
    )
}

fn fixture() -> (StaticMap, String, String) {
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    let source = &samples[1];
    let actor = named_id(body(source), "actors", "小角色");
    let zone = body(source)["entryZoneId"].as_str().unwrap().to_owned();
    (load(source).unwrap(), actor, zone)
}

fn member(id: Uuid, actor: &str, position: [f64; 2], behavior: CrowdBehavior) -> CrowdMember {
    CrowdMember {
        id,
        actor_id: actor.to_owned(),
        position,
        heading: 0.,
        priority: 0,
        behavior,
        wait_ticks: 180,
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn instance_ids_and_initial_footprints_are_checked() {
    let (map, actor, zone) = fixture();
    let (a, b, _) = ids();
    // 两个实例可引用同一作者角色，但初始身体不能重叠。
    let valid = CrowdSession::start(
        &map,
        &zone,
        vec![
            member(a, &actor, [1500., 3500.], CrowdBehavior::Idle),
            member(b, &actor, [2500., 3500.], CrowdBehavior::Idle),
        ],
        None,
    )
    .unwrap();
    assert_eq!(valid.frame().members.len(), 2);
    assert!(valid.frame().members.contains_key(&a) && valid.frame().members.contains_key(&b));
    assert!(
        CrowdSession::start(
            &map,
            &zone,
            vec![
                member(a, &actor, [1500., 3500.], CrowdBehavior::Idle),
                member(b, &actor, [1700., 3500.], CrowdBehavior::Idle),
            ],
            None
        )
        .is_err()
    );
    assert!(
        CrowdSession::start(
            &map,
            &zone,
            vec![
                member(a, &actor, [1500., 3500.], CrowdBehavior::Idle),
                member(a, &actor, [2500., 3500.], CrowdBehavior::Idle),
            ],
            None
        )
        .is_err()
    );
    assert!(
        CrowdSession::start(
            &map,
            &zone,
            vec![member(
                Uuid::nil(),
                &actor,
                [1500., 3500.],
                CrowdBehavior::Idle
            ),],
            None
        )
        .is_err()
    );
    assert!(
        CrowdSession::start(
            &map,
            &zone,
            vec![member(
                a,
                "ffffffff-ffff-4fff-8fff-ffffffffffff",
                [1500., 3500.],
                CrowdBehavior::Idle
            ),],
            None
        )
        .is_err()
    );
    assert!(
        CrowdSession::start(
            &map,
            &zone,
            vec![member(a, &actor, [f64::NAN, 3500.], CrowdBehavior::Idle),],
            None
        )
        .is_err()
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn invalid_batch_leaves_entire_frame_and_token_unchanged() {
    let (map, actor, zone) = fixture();
    let (a, b, missing) = ids();
    let mut game = CrowdSession::start(
        &map,
        &zone,
        vec![
            member(a, &actor, [1500., 3500.], CrowdBehavior::Idle),
            member(b, &actor, [2500., 3500.], CrowdBehavior::Idle),
        ],
        None,
    )
    .unwrap();
    let before = game.frame().clone();
    let token = game.token();
    // 先给已存在角色合法命令，再给未知实例命令，不能部分执行前一项。
    let commands = [
        CrowdCommand::Assign {
            id: a,
            behavior: CrowdBehavior::Manual([1., 0.]),
        },
        CrowdCommand::Remove(missing),
    ];
    assert!(game.step(token, &commands).is_err());
    assert_eq!(game.frame(), &before);
    let frame = game.step(token, &[]).unwrap();
    assert_eq!(frame.tick, before.tick + 1, "失败批次不能消耗旧令牌");
    assert_eq!(frame.members[&a].position, before.members[&a].position);
    assert_eq!(frame.members[&b].position, before.members[&b].position);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn stale_tokens_and_pause_never_advance_the_frame() {
    let (map, actor, zone) = fixture();
    let (a, _, _) = ids();
    let mut game = CrowdSession::start(
        &map,
        &zone,
        vec![member(
            a,
            &actor,
            [1500., 3500.],
            CrowdBehavior::Manual([1., 0.]),
        )],
        None,
    )
    .unwrap();
    let old = game.token();
    game.step(old, &[]).unwrap();
    let after = game.frame().clone();
    assert!(game.step(old, &[]).is_err());
    assert_eq!(game.frame(), &after);
    let pre_pause = game.token();
    game.set_paused(true);
    let paused = game.frame().clone();
    assert!(game.step(game.token(), &[]).is_err());
    assert_eq!(game.frame(), &paused);
    game.set_paused(false);
    assert!(game.step(pre_pause, &[]).is_err());
    assert_eq!(game.frame(), &paused);
    assert_eq!(game.step(game.token(), &[]).unwrap().tick, paused.tick + 1);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn removing_follow_target_stops_chase_and_settles() {
    let (map, actor, zone) = fixture();
    let (target, follower, _) = ids();
    let mut game = CrowdSession::start(
        &map,
        &zone,
        vec![
            member(target, &actor, [4500., 3500.], CrowdBehavior::Idle),
            member(
                follower,
                &actor,
                [1500., 3500.],
                CrowdBehavior::Follow {
                    target,
                    distance_mm: 600,
                },
            ),
        ],
        None,
    )
    .unwrap();
    for _ in 0..30 {
        game.step(game.token(), &[]).unwrap();
    }
    assert!(
        game.frame().members[&follower].position[0] > 1500.,
        "移除前必须真实跟随"
    );
    game.step(game.token(), &[CrowdCommand::Remove(target)])
        .unwrap();
    assert!(!game.frame().members.contains_key(&target));
    let mut lost = matches!(
        &game.frame().members[&follower].status,
        CrowdStatus::TargetLost
    );
    for _ in 0..90 {
        let frame = game.step(game.token(), &[]).unwrap();
        assert!(!frame.members.contains_key(&target));
        lost |= matches!(&frame.members[&follower].status, CrowdStatus::TargetLost);
    }
    assert!(lost, "失去目标必须暴露目标丢失状态");
    assert_eq!(game.frame().members[&follower].velocity, [0., 0.]);
    let settled = game.frame().members[&follower].position;
    for _ in 0..20 {
        let frame = game.step(game.token(), &[]).unwrap();
        assert_eq!(
            frame.members[&follower].position, settled,
            "目标移除后不能继续追逐旧位置"
        );
        assert_eq!(frame.members[&follower].velocity, [0., 0.]);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn token_from_another_session_is_rejected_without_consuming_own_token() {
    let (map, actor, zone) = fixture();
    let (a, _, _) = ids();
    let first = CrowdSession::start(
        &map,
        &zone,
        vec![member(a, &actor, [1500., 3500.], CrowdBehavior::Idle)],
        None,
    )
    .unwrap();
    let mut second = CrowdSession::start(
        &map,
        &zone,
        vec![member(a, &actor, [1500., 3500.], CrowdBehavior::Idle)],
        None,
    )
    .unwrap();
    let foreign = first.token();
    let own = second.token();
    let before = second.frame().clone();
    assert!(second.step(foreign, &[]).is_err());
    assert_eq!(second.frame(), &before);
    assert_eq!(
        second.step(own, &[]).unwrap().tick,
        before.tick + 1,
        "拒绝跨局令牌不能消耗本局令牌"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn sixteen_instances_of_same_actor_step_but_seventeen_are_rejected() {
    let (map, actor, zone) = fixture();
    // 左侧开阔区域按一米间距放置，额外实例也具备独立合法位置。
    let members = |count: usize| -> Vec<CrowdMember> {
        (0..count)
            .map(|i| {
                let id = Uuid::parse_str(&format!("20000000-0000-4000-8000-{i:012x}")).unwrap();
                let position = if i < 16 {
                    [700. + (i % 4) as f64 * 1000., 700. + (i / 4) as f64 * 1000.]
                } else {
                    [4700., 700.]
                };
                member(id, &actor, position, CrowdBehavior::Idle)
            })
            .collect()
    };
    let mut game = CrowdSession::start(&map, &zone, members(16), None).unwrap();
    assert_eq!(game.frame().members.len(), 16);
    let before = game.frame().tick;
    let frame = game.step(game.token(), &[]).unwrap();
    assert_eq!(frame.tick, before + 1);
    assert_eq!(frame.members.len(), 16);
    assert!(CrowdSession::start(&map, &zone, members(17), None).is_err());
}

#[test]
#[ignore = "需同次 Core 快照"]
fn duplicate_commands_for_one_member_reject_the_whole_batch() {
    let (map, actor, zone) = fixture();
    let (a, b, _) = ids();
    let mut game = CrowdSession::start(
        &map,
        &zone,
        vec![
            member(a, &actor, [1500., 3500.], CrowdBehavior::Idle),
            member(b, &actor, [2500., 3500.], CrowdBehavior::Idle),
        ],
        None,
    )
    .unwrap();
    let before = game.frame().clone();
    let token = game.token();
    let duplicate_assign = [
        CrowdCommand::Assign {
            id: a,
            behavior: CrowdBehavior::Manual([1., 0.]),
        },
        CrowdCommand::Assign {
            id: a,
            behavior: CrowdBehavior::Idle,
        },
    ];
    assert!(game.step(token, &duplicate_assign).is_err());
    assert_eq!(game.frame(), &before);
    let duplicate_remove = [CrowdCommand::Remove(b), CrowdCommand::Remove(b)];
    assert!(game.step(token, &duplicate_remove).is_err());
    assert_eq!(game.frame(), &before);
    let mixed = [
        CrowdCommand::Assign {
            id: a,
            behavior: CrowdBehavior::Manual([1., 0.]),
        },
        CrowdCommand::Remove(a),
    ];
    assert!(game.step(token, &mixed).is_err());
    assert_eq!(game.frame(), &before);
    let frame = game.step(token, &[]).unwrap();
    assert_eq!(frame.tick, before.tick + 1, "错误批次不得消耗本步令牌");
    assert_eq!(frame.members.len(), 2);
    assert_eq!(frame.members[&a].position, before.members[&a].position);
    assert_eq!(frame.members[&b].position, before.members[&b].position);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn npc_detours_around_stationary_manual_player_and_arrives() {
    let (map, actor, zone) = fixture();
    let (player, npc, _) = ids();
    let player_position = [3000., 3500.];
    let goal = [4500., 3500.];
    let clearance = 2. * f64::from(map.at_spawn(&actor).unwrap().radius_mm());
    let mut game = CrowdSession::start(
        &map,
        &zone,
        vec![
            member(
                player,
                &actor,
                player_position,
                CrowdBehavior::Manual([0., 0.]),
            ),
            member(npc, &actor, [1500., 3500.], CrowdBehavior::MoveTo(goal)),
        ],
        None,
    )
    .unwrap();
    let mut previous = game.frame().members[&npc].position;
    let mut deviation = 0_f64;
    for _ in 0..900 {
        let frame = game.step(game.token(), &[]).unwrap();
        assert_eq!(
            frame.members[&player].position, player_position,
            "手动玩家必须全程静止"
        );
        let next = frame.members[&npc].position;
        // 核整段实际位移与静止身体的最短距离，不能只比较帧末点。
        let d = [next[0] - previous[0], next[1] - previous[1]];
        let length2 = d[0] * d[0] + d[1] * d[1];
        let t = if length2 == 0. {
            0.
        } else {
            (((player_position[0] - previous[0]) * d[0]
                + (player_position[1] - previous[1]) * d[1])
                / length2)
                .clamp(0., 1.)
        };
        let nearest = [previous[0] + t * d[0], previous[1] + t * d[1]];
        assert!(
            (nearest[0] - player_position[0]).hypot(nearest[1] - player_position[1])
                >= clearance - 0.01,
            "NPC 不能穿过静止玩家"
        );
        previous = next;
        deviation = deviation.max((next[1] - player_position[1]).abs());
        if matches!(&frame.members[&npc].status, CrowdStatus::Arrived) {
            break;
        }
        assert!(!matches!(&frame.members[&npc].status, CrowdStatus::Timeout));
    }
    let frame = game.frame();
    assert!(
        matches!(&frame.members[&npc].status, CrowdStatus::Arrived),
        "NPC 应在开阔地自主绕行到达"
    );
    assert!(
        (frame.members[&npc].position[0] - goal[0])
            .hypot(frame.members[&npc].position[1] - goal[1])
            < 1.,
        "到达状态须对应真实目标位置"
    );
    assert!(
        deviation >= clearance - 0.01,
        "NPC 实际路线必须绕过玩家身体"
    );
    assert_eq!(frame.members[&player].position, player_position);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn npc_times_out_when_manual_player_occupies_the_goal() {
    let (map, actor, zone) = fixture();
    let (player, npc, _) = ids();
    let occupied_goal = [3500., 3500.];
    let clearance = 2. * f64::from(map.at_spawn(&actor).unwrap().radius_mm());
    let mut waiter = member(
        npc,
        &actor,
        [1500., 3500.],
        CrowdBehavior::MoveTo(occupied_goal),
    );
    waiter.wait_ticks = 60;
    let mut game = CrowdSession::start(
        &map,
        &zone,
        vec![
            member(
                player,
                &actor,
                occupied_goal,
                CrowdBehavior::Manual([0., 0.]),
            ),
            waiter,
        ],
        None,
    )
    .unwrap();
    let mut previous = game.frame().members[&npc].position;
    for _ in 0..600 {
        let frame = game.step(game.token(), &[]).unwrap();
        assert_eq!(
            frame.members[&player].position, occupied_goal,
            "手动玩家必须全程静止"
        );
        let next = frame.members[&npc].position;
        let d = [next[0] - previous[0], next[1] - previous[1]];
        let length2 = d[0] * d[0] + d[1] * d[1];
        let t = if length2 == 0. {
            0.
        } else {
            (((occupied_goal[0] - previous[0]) * d[0] + (occupied_goal[1] - previous[1]) * d[1])
                / length2)
                .clamp(0., 1.)
        };
        let nearest = [previous[0] + t * d[0], previous[1] + t * d[1]];
        assert!(
            (nearest[0] - occupied_goal[0]).hypot(nearest[1] - occupied_goal[1])
                >= clearance - 0.01,
            "NPC 等待时不能穿透占据目标的玩家"
        );
        previous = next;
        assert!(
            !matches!(&frame.members[&npc].status, CrowdStatus::Arrived),
            "被占据的目标不能报告到达"
        );
        if matches!(&frame.members[&npc].status, CrowdStatus::Timeout) {
            break;
        }
    }
    assert!(
        matches!(&game.frame().members[&npc].status, CrowdStatus::Timeout),
        "等待上限后必须明确超时"
    );
    assert_eq!(game.frame().members[&player].position, occupied_goal);
}
