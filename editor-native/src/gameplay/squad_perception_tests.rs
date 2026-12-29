//! 小队感知只经真实固定步观察，不注入位置、情报或命中结果。
use super::*;

fn actor(id: u16, team: u8, role: Role, spawn: [i32; 2], sight: u16, speed: u16) -> Actor {
    Actor { id, team, role, spawn, hp: 500, sight, hearing: 0, speed, power: 10, cooldown: 20 }
}

fn rules(actors: Vec<Actor>) -> Rules {
    Rules { squad: Some(2), arena_xp: None, width: 16, open: vec![true; 128], actors,
        checkpoints: vec![], memory: 5, respawn: None, score_limit: None }
}

fn advance(s: &mut State, r: &Rules, inputs: Vec<Input>) {
    s.apply(r, &Action { inputs }).expect("固定步必须成功");
}

fn player(slot: u8, id: u16, stick: [i16; 2], shoot: Option<u16>) -> Input {
    Input { slot, actor: id, stick, shoot }
}

fn sixteen() -> Rules {
    let mut actors = vec![
        actor(1, 1, Role::Player { slot: 0 }, [1500, 1500], 3200, 0),
        actor(2, 2, Role::Player { slot: 1 }, [4500, 1500], 1, 500),
        actor(3, 1, Role::Partner { leader: 1 }, [1500, 3500], 6000, 0),
    ];
    // 远处十二名队友和第三阵营均无观察能力，不应制造额外情报。
    for n in 0..12u16 {
        actors.push(actor(20 + n, 1, Role::Partner { leader: 1 },
            [9500 + i32::from(n % 6) * 1000, 500 + i32::from(n / 6) * 1000], 1, 0));
    }
    actors.push(actor(200, 3, Role::Guard, [14500, 6500], 1, 0));
    let mut r = rules(actors);
    r.open[2 * 16 + 3] = false;
    r
}

#[test]
fn sixteen_actors_share_only_the_last_real_player_observation() {
    let r = sixteen();
    assert_eq!(r.actors.len(), 16);
    let mut reversed = r.clone();
    reversed.actors.reverse();
    let mut a = State::start(&r).unwrap();
    let mut b = State::start(&reversed).unwrap();
    let original = a.bodies[&2].position;
    assert!(!a.space.clear(a.bodies[&3].position, original, 50));
    // 第二玩家移出第一玩家视距；情报只能来自移动前的同一帧。
    let input = vec![player(1, 2, [1000, 0], None)];
    advance(&mut a, &r, input.clone());
    advance(&mut b, &reversed, input);
    assert_ne!(a.bodies[&2].position, original);
    for tick in 1..=6 {
        assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::to_value(&b).unwrap());
        let observer = &a.bodies[&3];
        if tick < 5 {
            assert_eq!(observer.mode, Mode::Investigate);
            assert_eq!(observer.last_known, Some((original, 5)));
        } else {
            assert_eq!(observer.last_known, None);
        }
        assert_eq!(observer.ready, 0, "墙后调查不能变成开火");
        assert!(!a.hits.iter().any(|&(attacker, _, _)| attacker == 3));
        assert_eq!(a.bodies[&200].last_known, None, "异队无目击者不能接收情报");
        advance(&mut a, &r, vec![]);
        advance(&mut b, &reversed, vec![]);
    }
}

#[test]
fn downed_player_cannot_refresh_an_allied_report() {
    let mut r = sixteen();
    r.actors[0].hp = 100;
    r.actors[1].sight = 3200;
    r.actors[1].power = 200;
    let mut s = State::start(&r).unwrap();
    let target = s.bodies[&2].position;
    // 本步目击者倒地，报告仍是步首真实观察；后续不能凭死亡队友刷新。
    advance(&mut s, &r, vec![player(1, 2, [0, 0], Some(1))]);
    assert_eq!(s.bodies[&1].hp, 0);
    assert_eq!(s.bodies[&3].last_known, Some((target, 5)));
    for tick in 2..=6 {
        advance(&mut s, &r, vec![]);
        if tick < 5 { assert_eq!(s.bodies[&3].last_known, Some((target, 5))); }
        else { assert_eq!(s.bodies[&3].last_known, None); }
        assert_eq!(s.bodies[&3].ready, 0);
        assert!(!s.hits.iter().any(|&(attacker, _, _)| attacker == 3));
    }
}

#[test]
fn shooter_skips_nearest_seen_target_when_a_friend_blocks_the_shot() {
    let r = rules(vec![
        actor(1, 1, Role::Player { slot: 0 }, [1500, 6500], 1, 0),
        actor(2, 2, Role::Player { slot: 1 }, [4500, 3500], 1, 0),
        actor(3, 1, Role::Partner { leader: 1 }, [3000, 3500], 1, 0),
        actor(4, 2, Role::Player { slot: 2 }, [4500, 5500], 1, 0),
        actor(10, 1, Role::Guard, [1500, 3500], 5500, 0),
    ]);
    let mut s = State::start(&r).unwrap();
    let p = s.bodies[&10].position;
    assert!(s.space.clear(p, s.bodies[&2].position, 50));
    assert!(intersects(p, s.bodies[&2].position, s.bodies[&3].position, f64::from(R)));
    assert!(distance(p, s.bodies[&2].position) < distance(p, s.bodies[&4].position));
    advance(&mut s, &r, vec![]);
    assert!(s.hits.iter().any(|&(attacker, victim, damage)| attacker == 10 && victim == 4 && damage > 0));
    assert!(!s.hits.iter().any(|&(attacker, victim, _)| attacker == 10 && victim == 2));
    assert_eq!(s.bodies[&2].hp, 500);
}

#[test]
fn legacy_no_squad_replays_the_same_visible_world_and_damage() {
    use crate::gameplay::{self, Frame, Game, Request, View};
    use uuid::Uuid;
    let mut r = rules(vec![
        actor(1, 1, Role::Player { slot: 0 }, [1500, 1500], 5500, 0),
        actor(10, 2, Role::Guard, [4500, 1500], 5500, 60),
    ]);
    r.squad = None;
    let game = Game { project:Uuid::from_u128(201), snapshot:Uuid::from_u128(202),
        view:View::Top, rules:gameplay::Rules::Arena(r) };
    let mut session = game.clone().start(Uuid::from_u128(203)).unwrap();
    let action = gameplay::Action::Arena(Action { inputs: vec![] });
    session.advance(&Request { expected:session.cursor(), action:action.clone() }).unwrap();
    let Frame::Arena(frame) = session.frame() else { panic!("应处于对战场") };
    assert_eq!(frame.bodies[&10].position, [4440., 1500.]);
    assert_eq!(frame.bodies[&1].hp, 490);
    for _ in 0..7 { session.advance(&Request { expected:session.cursor(), action:action.clone() }).unwrap(); }
    let saved = session.save().unwrap();
    let copy = game.resume(session.cursor().run, &saved).unwrap();
    assert_eq!(copy.save().unwrap(), saved);
    assert_eq!(serde_json::to_vec(copy.frame()).unwrap(), serde_json::to_vec(session.frame()).unwrap());
}
