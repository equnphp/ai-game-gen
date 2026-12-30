//! 从作者参数生成实战场地。所有移动、瞄准、伤害和占点都经过手机的 Pad 入口。
use super::{Frame, Game, Pad, Session, View, arena, blueprint::Spec};
use uuid::Uuid;

const STILL: [i16; 2] = [0, 0];
const EAST: [i16; 2] = [1000, 0];
const NORTH: [i16; 2] = [0, -1000];
const SOUTH: [i16; 2] = [0, 1000];

fn start(genre: u8, view: View) -> (Game, Session) {
    // 10×8，掩体在 (3,2)、(6,5)。两名守卫初始位于东侧，中央两排连通。
    let game = Spec {
        title: "河谷哨站".into(),
        parameters: Default::default(),
        chapters: vec![],
        genre,
        view,
        seed: 1,
        difficulty: 1,
        length: 2,
    }
    .game(Uuid::new_v4(), Uuid::new_v4())
    .unwrap();
    let session = game.clone().start(Uuid::new_v4()).unwrap();
    assert_eq!(session.coop(), genre == 10);
    assert_eq!(session.view(), view);
    (game, session)
}

pub(super) fn arena(s: &Session) -> &arena::State {
    // 单关和多关均读取实际活动场地，多关最外层为 Story。
    let Frame::Arena(state) = s.active().1 else {
        panic!("应进入原生场地");
    };
    state
}

fn steps(s: &mut Session, count: u16, axis: [i16; 2], other: [i16; 2], shoot: bool) {
    let pad = Pad {
        axis,
        other,
        held: [shoot, false, false, false],
        ..Pad::default()
    };
    for _ in 0..count {
        let before = s.cursor();
        assert!(s.control(pad).unwrap(), "提前结束于 {before:?}");
        assert_eq!(s.cursor().sequence, before.sequence + 1);
    }
}

pub(super) fn reopen(game: &Game, s: &Session) -> Session {
    let bytes = s.save().unwrap();
    let restored = game.clone().resume(s.cursor().run, &bytes).unwrap();
    assert_eq!(restored.cursor(), s.cursor());
    assert_eq!(restored.save().unwrap(), bytes);
    assert_eq!(restored.poses(), s.poses());
    assert_eq!(restored.readout(), s.readout());
    assert_eq!(
        serde_json::to_vec(restored.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    restored
}

#[test]
fn world_pad_diagonal_speed_is_bounded_across_views() {
    for view in [View::Top, View::Isometric, View::Spatial] {
        let (_, mut s) = start(9, view);
        let [x, z] = arena(&s).bodies[&1].position;
        steps(&mut s, 8, [1000, 1000], STILL, false);
        let [u, v] = arena(&s).bodies[&1].position;
        assert!(u > x && v > z);
        assert!(((u - x).hypot(v - z) - 8. * 80.).abs() < 1e-6);
    }
}

#[test]
fn world_pad_save_resume_is_view_independent() {
    // 跨视角只比世界状态，每局有独立的工程和存档标识。
    let mut frames = Vec::new();
    for view in [View::Top, View::Isometric, View::Spatial] {
        let (g, mut s) = start(9, view);
        steps(&mut s, 8, [1000, 1000], STILL, false);
        let mut restored = reopen(&g, &s);
        for session in [&mut restored, &mut s] {
            steps(session, 6, NORTH, STILL, false);
            frames.push(serde_json::to_vec(session.frame()).unwrap());
        }
    }
    assert!(frames.windows(2).all(|pair| pair[0] == pair[1]));
}

fn won(game: &Game, s: &Session) {
    assert!(arena(s).complete);
    assert!(arena(s).objectives_met || arena(s).score_winner == Some(1));
    assert_eq!(s.verdict(), Some("胜利"));
    let mut final_run = reopen(game, s);
    assert_eq!(final_run.verdict(), s.verdict());
    assert!(!final_run.control(Pad::default()).unwrap());
    assert_eq!(final_run.cursor(), s.cursor());
}

#[test]
fn score_battle_cover_blocks_both_movement_and_auto_aim() {
    let (game, mut s) = start(6, View::Top);
    steps(&mut s, 13, NORTH, STILL, false);
    steps(&mut s, 12, EAST, STILL, false);
    let player = arena(&s).bodies[&1].position;
    for enemy in [10, 11] {
        let q = arena(&s).bodies[&enemy].position;
        assert!((q[0] - player[0]).hypot(q[1] - player[1]) < 6800.);
    }
    // 两名守卫均在射程内，玩家向墙顶住并持续开火，也不能隔墙锁敌或穿过掩体。
    steps(&mut s, 16, EAST, STILL, true);
    let blocked = arena(&s);
    assert!((2799.0..=2800.0).contains(&blocked.bodies[&1].position[0]));
    assert_eq!(blocked.bodies[&1].ready, 0);
    assert!(blocked.noise.is_empty() && blocked.hits.is_empty());
    assert_eq!((blocked.bodies[&10].hp, blocked.bodies[&11].hp), (37, 37));
    let mut s = reopen(&game, &s);
    steps(&mut s, 13, SOUTH, STILL, false);
    for _ in 0..60 {
        steps(&mut s, 1, EAST, STILL, true);
        if arena(&s).complete {
            break;
        }
    }
    assert_eq!(arena(&s).scores.get(&1), Some(&2));
    assert_eq!(arena(&s).score_winner, Some(1));
    won(&game, &s);
}

// 每步 80 毫米。先沿 z=3500 穿过中央通道，再从第一块掩体东侧上到中继点。
fn relay(game: &Game, mut s: Session, shoot: bool) -> Session {
    steps(&mut s, 35, EAST, STILL, shoot);
    steps(&mut s, 25, NORTH, STILL, shoot);
    let held = arena(&s).held;
    assert_eq!(arena(&s).stage, 0);
    assert!((1..24).contains(&held));
    let mut s = reopen(game, &s);
    steps(&mut s, 24 - held, STILL, STILL, shoot);
    assert_eq!((arena(&s).stage, arena(&s).held), (1, 0));
    assert_eq!(s.verdict(), None);
    s
}

fn hold_exit(game: &Game, s: &mut Session) {
    let held = arena(s).held;
    assert!((1..22).contains(&held));
    steps(s, 22 - held, STILL, STILL, false);
    assert_eq!(arena(s).stage, 2);
    assert!(arena(s).objectives_met);
    won(game, s);
}

#[test]
fn partner_routes_clear_the_guards_then_reach_both_objectives() {
    for (genre, view) in [(7, View::Spatial), (11, View::Isometric)] {
        let (game, s) = start(genre, view);
        let partner_spawn = arena(&s).bodies[&2].position;
        let mut s = relay(&game, s, true);
        assert_ne!(arena(&s).bodies[&2].position, partner_spawn);
        // 沿北侧空排向东，随后转向出口，避免回头撞上跟随者。
        steps(&mut s, 52, EAST, STILL, true);
        steps(&mut s, 37, SOUTH, STILL, true);
        assert_eq!((arena(&s).bodies[&10].hp, arena(&s).bodies[&11].hp), (0, 0));
        hold_exit(&game, &mut s);
    }
}

#[test]
fn survival_can_finish_under_fire_without_a_kill() {
    let (game, s) = start(9, View::Isometric);
    let mut s = relay(&game, s, false);
    // 从两块掩体之间南下，沿 z=4460 到出口。全程不射击，验证生存目标无需清场。
    steps(&mut s, 37, SOUTH, STILL, false);
    steps(&mut s, 52, EAST, STILL, false);
    hold_exit(&game, &mut s);
    assert!((1..82).contains(&arena(&s).bodies[&1].hp));
    assert!(arena(&s).scores.is_empty());
    assert!(arena(&s).bodies[&10].hp > 0 && arena(&s).bodies[&11].hp > 0);
}

#[test]
fn coop_requires_two_pads_at_once_and_restarts_the_timer_after_leaving() {
    let (game, mut s) = start(10, View::Top);
    steps(&mut s, 87, EAST, STILL, false);
    steps(&mut s, 25, STILL, STILL, false);
    assert_eq!(arena(&s).bodies[&1].position, [8460., 3500.]);
    assert_eq!(arena(&s).bodies[&2].position, [1500., 5500.]);
    assert_eq!((arena(&s).stage, arena(&s).held), (0, 0));

    // 第二根摇杆须独立绕过 (6,5) 掩体。只操纵第二人也不能把第一人拉离原位。
    steps(&mut s, 13, STILL, NORTH, false);
    steps(&mut s, 87, STILL, EAST, false);
    assert_eq!(arena(&s).held, 0);
    steps(&mut s, 6, STILL, SOUTH, false);
    steps(&mut s, 5, STILL, STILL, false);
    assert_eq!(arena(&s).held, 6);
    steps(&mut s, 6, STILL, NORTH, false);
    assert_eq!(arena(&s).held, 0);
    steps(&mut s, 13, STILL, SOUTH, false);
    assert_eq!(arena(&s).bodies[&1].position, [8460., 3500.]);
    assert_eq!(arena(&s).bodies[&2].position, [8460., 5500.]);
    assert_eq!(arena(&s).held, 8);

    let mut s = reopen(&game, &s);
    steps(&mut s, 13, STILL, STILL, false);
    assert_eq!(arena(&s).held, 21);
    assert_eq!(s.verdict(), None);
    steps(&mut s, 1, STILL, STILL, false);
    assert_eq!(arena(&s).stage, 1);
    won(&game, &s);
}
