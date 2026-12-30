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
