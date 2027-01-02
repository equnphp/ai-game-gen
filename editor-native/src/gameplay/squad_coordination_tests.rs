//! 经真实动作执行器验证团队策略和旧规则回放，不伪造血量或命中事件。
use super::*;

fn unit(id: u16, team: u8, role: Role, spawn: [i32; 2]) -> Actor {
    Actor {
        id,
        team,
        role,
        spawn,
        hp: 10,
        sight: 7000,
        hearing: 0,
        speed: 0,
        power: 10,
        cooldown: 10,
    }
}
fn arena(actors: Vec<Actor>) -> Rules {
    Rules {
        width: 8,
        open: vec![true; 64],
        actors,
        memory: 6,
        respawn: None,
        score_limit: None,
        squad: Some(2),
        arena_xp: None,
        checkpoints: vec![],
    }
}
fn idle(s: &mut State, r: &Rules) {
    s.apply(r, &Action { inputs: vec![] }).unwrap();
}

#[test]
fn team_does_not_spend_both_shots_on_a_single_weak_target() {
    let mut r = arena(vec![
        unit(1, 1, Role::Player { slot: 0 }, [3500, 3000]),
        unit(2, 1, Role::Player { slot: 1 }, [1500, 5000]),
        unit(10, 2, Role::Guard, [5500, 2500]),
        unit(11, 2, Role::Guard, [5500, 4000]),
    ]);
    let play = |r: &Rules| {
        let mut state = State::start(r).unwrap();
        idle(&mut state, r);
        state
    };
    State::with_legacy_squad(true, || {
        let old = play(&r);
        assert_eq!(old.bodies[&2].hp, 10);
        assert_eq!(old.scores[&2], 1);
        State::with_legacy_squad(false, || assert_eq!(play(&r).scores[&2], 2));
        assert_eq!(play(&r).scores[&2], 1);
    });
    let current = play(&r);
    assert_eq!(current.scores[&2], 2);
    assert_eq!(current.bodies[&2].hp, 0);
    assert_eq!(
        current.hits.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(),
        [(10, 1), (11, 2)]
    );
    r.actors.reverse();
    assert_eq!(current.hits, play(&r).hits);
}

#[test]
fn lost_contact_expires_and_guard_returns_to_known_post() {
    let mut p = unit(1, 1, Role::Player { slot: 0 }, [2500, 3500]);
    p.hp = 500;
    p.speed = 500;
    let mut guard = unit(10, 2, Role::Guard, [5500, 3500]);
    guard.sight = 3000;
    guard.speed = 80;
    let r = arena(vec![p, guard]);
    let mut s = State::start(&r).unwrap();
    s.apply(
        &r,
        &Action {
            inputs: vec![Input {
                actor: 1,
                slot: 0,
                stick: [-1000, 0],
                shoot: None,
            }],
        },
    )
    .unwrap();
    assert!(s.bodies[&10].position[0] < 5500.);
    for _ in 0..25 {
        idle(&mut s, &r);
    }
    let guard = &s.bodies[&10];
    assert!(guard.last_known.is_none());
    assert_eq!(guard.mode, Mode::Idle);
    assert!(distance(guard.position, [5500., 3500.]) <= 100.);
    assert_eq!(guard.ready, 11);
}

#[test]
fn blocked_partner_changes_lane_without_pushing_the_leader() {
    let leader = unit(1, 1, Role::Player { slot: 0 }, [1500, 3500]);
    let obstruction = unit(2, 1, Role::Player { slot: 1 }, [3500, 3500]);
    let mut follower = unit(3, 1, Role::Partner { leader: 1 }, [5000, 3500]);
    follower.speed = 100;
    let r = arena(vec![leader, obstruction, follower]);
    let mut s = State::start(&r).unwrap();
    for _ in 0..60 {
        let old = s.bodies[&3].position;
        idle(&mut s, &r);
        let now = s.bodies[&3].position;
        assert!(!overlaps(old, now, s.bodies[&2].position));
        assert!(s.space.clear(old, now, R));
    }
    assert_eq!(s.bodies[&1].position, [1500., 3500.]);
    assert!(distance(s.bodies[&3].position, s.bodies[&1].position) < 1100.);
}

// 同一份前帧、同一份报告和不同阵营；测试通过固定步输入获得目击，绝不直接写入记忆。
#[test]
fn investigation_fans_out_but_stops_on_the_shared_deadline() {
    let mut player = unit(1, 1, Role::Player { slot: 0 }, [1500, 3500]);
    player.speed = 500;
    player.hp = 800;
    let mut observer = unit(10, 2, Role::Guard, [4500, 3500]);
    observer.sight = 3000;
    let patrol = |id, y| {
        let mut a = unit(id, 2, Role::Guard, [5500, y]);
        a.sight = 300;
        a.speed = 70;
        a
    };
    let r = arena(vec![
        player,
        observer,
        patrol(11, 2500),
        patrol(12, 4500),
        patrol(13, 5500),
    ]);
    let mut reversed = r.clone();
    reversed.actors.reverse();
    let mut a = State::start(&r).unwrap();
    let mut b = State::start(&reversed).unwrap();
    let depart = Action {
        inputs: vec![Input {
            slot: 0,
            actor: 1,
            stick: [-1000, 0],
            shoot: None,
        }],
    };
    a.apply(&r, &depart).unwrap();
    b.apply(&reversed, &depart).unwrap();
    let last = [1500., 3500.];
    let orders = [11, 12, 13].map(|id| a.bodies[&id].order.as_ref().unwrap().goal);
    assert_eq!(orders[0], last);
    assert!(orders[1][1] < last[1] && orders[2][1] > last[1]);
    for tick in 1..=7 {
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::to_value(&b).unwrap()
        );
        for &id in &[11, 12, 13] {
            let body = &a.bodies[&id];
            if tick < 6 {
                assert_eq!(body.mode, Mode::Investigate);
                assert_eq!(body.last_known, Some((last, 6)));
            } else {
                assert!(body.last_known.is_none());
                assert_eq!(body.mode, Mode::Idle);
            }
            assert_eq!(body.ready, 0);
            assert!(!a.hits.iter().any(|v| v.0 == id));
        }
        idle(&mut a, &r);
        idle(&mut b, &reversed);
    }
}

// 真实伤害触发支援位轮换，首个行动者不能永远占住支援位。
#[test]
fn injured_support_is_replaced_by_the_healthy_wing() {
    let mut player = unit(1, 1, Role::Player { slot: 0 }, [1500, 3500]);
    player.hp = 500;
    player.power = 8;
    let mut front = unit(10, 2, Role::Guard, [4500, 3500]);
    front.speed = 80;
    let mut wing = unit(11, 2, Role::Guard, [4500, 2500]);
    wing.speed = 80;
    let r = arena(vec![player, front, wing]);
    let mut s = State::start(&r).unwrap();
    s.apply(
        &r,
        &Action {
            inputs: vec![Input {
                slot: 0,
                actor: 1,
                stick: [0, 0],
                shoot: Some(10),
            }],
        },
    )
    .unwrap();
    assert_eq!(s.bodies[&10].hp, 2);
    assert_eq!(s.bodies[&10].order.as_ref().unwrap().task, Task::Range);
    let pos = s.bodies[&11].position;
    idle(&mut s, &r);
    assert_eq!(s.bodies[&10].order.as_ref().unwrap().task, Task::Flank);
    assert_eq!(s.bodies[&11].order.as_ref().unwrap().task, Task::Range);
    assert_eq!(s.bodies[&11].position, pos);
}

// 不等挤到障碍物跟前才侧移；首个目的节点就要避开真实队员的占位圆。
#[test]
fn occupied_navigation_chooses_a_clear_leg_before_jamming() {
    let leader = unit(1, 1, Role::Player { slot: 0 }, [1500, 3500]);
    let blocker = unit(2, 1, Role::Player { slot: 1 }, [3500, 3500]);
    let mut follower = unit(3, 1, Role::Partner { leader: 1 }, [5500, 3500]);
    follower.speed = 100;
    let r = arena(vec![leader, blocker, follower]);
    let mut s = State::start(&r).unwrap();
    let origin = s.bodies[&3].position;
    idle(&mut s, &r);
    let order = s.bodies[&3].order.as_ref().unwrap();
    assert_eq!(order.task, Task::Follow);
    assert_ne!(order.goal, order.via);
    assert!(!overlaps(origin, order.via, s.bodies[&2].position));
    assert!(s.space.clear(origin, order.via, R));
}

#[test]
fn player_reporting_does_not_take_the_support_slot() {
    let mut target = unit(1, 1, Role::Player { slot: 0 }, [1500, 3500]);
    target.hp = 1000;
    let mut reporter = unit(2, 2, Role::Player { slot: 1 }, [4500, 6000]);
    reporter.sight = 8000;
    let mut support = unit(10, 2, Role::Guard, [4500, 3500]);
    support.speed = 80;
    let mut wing = unit(11, 2, Role::Guard, [4500, 2500]);
    wing.speed = 80;
    let r = arena(vec![target, reporter, support, wing]);
    let mut s = State::start(&r).unwrap();
    idle(&mut s, &r);
    assert_eq!(s.bodies[&10].position, [4500., 3500.]);
    assert!(s.bodies[&11].position[1] < 2500.);
    assert_eq!(s.hits.len(), 2);
    assert!(
        s.hits
            .iter()
            .all(|&(source, victim, _)| source >= 10 && victim == 1)
    );
}

#[test]
fn escort_forms_two_wings_and_files_through_a_narrow_passage() {
    for narrow in [false, true] {
        let mut r = arena(vec![
            unit(1, 1, Role::Player { slot: 0 }, [4500, 3500]),
            unit(2, 1, Role::Partner { leader: 1 }, [2500, 3500]),
            unit(3, 1, Role::Partner { leader: 1 }, [1500, 3500]),
            unit(10, 2, Role::Guard, [7500, 7500]),
        ]);
        r.squad = Some(3);
        if narrow {
            for x in 0..8 {
                r.open[2*8+x] = false;
                r.open[4*8+x] = false;
            }
        }
        for a in &mut r.actors {
            a.sight = 800;
            if a.id <= 3 { a.speed = 80; }
        }
        State::with_squad_policy(Some(4), || {
            let mut s = State::start(&r).unwrap();
            // 队长向右移动一步，为队形确定方向。
            s.apply(&r, &Action { inputs: vec![Input { slot:0, actor:1, stick:[1000,0], shoot:None }] }).unwrap();
            for _ in 0..48 {
                idle(&mut s, &r);
                assert!(distance(s.bodies[&2].position, s.bodies[&3].position) >= 400.);
            }
            let a = s.bodies[&2].position;
            let b = s.bodies[&3].position;
            if narrow {
                assert_eq!((a[1],b[1]),(3500.,3500.));
                assert!(a[0] > b[0] && b[0] > 2900., "{a:?} {b:?}");
            } else {
                assert!(a[1] > 4000. && b[1] < 3000., "{a:?} {b:?}");
            }
        });
    }
}

#[test]
fn escort_reacts_to_a_real_hit_only_after_it_happens() {
    let leader = unit(1, 1, Role::Player { slot:0 }, [3500, 3200]);
    let partner = unit(2, 1, Role::Partner { leader:1 }, [1500, 5000]);
    let mut threat = unit(10, 2, Role::Guard, [5300, 3200]);
    threat.sight = 2400;
    threat.hp = 100;
    threat.power = 2;
    let mut weak = unit(11, 2, Role::Guard, [1400, 7200]);
    weak.sight = 100;
    for (style, policy, target) in [(2,3,11), (3,4,10)] {
        let mut r = arena(vec![leader.clone(),partner.clone(),threat.clone(),weak.clone()]);
        r.squad = Some(style);
        State::with_squad_policy(Some(policy), || {
            let mut s = State::start(&r).unwrap();
            // 伙伴首步处于冷却。命中和下步救援均走真实射线，不能直接伪造伤害记录。
            s.bodies.get_mut(&2).unwrap().ready = 2;
            idle(&mut s, &r);
            assert!(s.hits.iter().any(|&(from,to,_)| from == 10 && to == 1));
            idle(&mut s, &r);
            assert!(s.hits.iter().any(|&(from,to,_)| from == 2 && to == target), "{:?}", s.hits);
        });
    }
}
