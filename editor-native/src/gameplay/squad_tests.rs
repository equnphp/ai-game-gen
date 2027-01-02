//! 射击成长只认真实固定步击倒；重复目标、重试和跨玩法均经同一日志重放。
use super::{
    Action, Frame, Game, Pad, Request, Rules, Session, View, arena, blueprint, story,
    tap_jump::Flight,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn project() -> Uuid {
    Uuid::from_u128(81)
}
fn snapshot() -> Uuid {
    Uuid::from_u128(82)
}
fn run() -> Uuid {
    Uuid::from_u128(83)
}

fn authored(genre: u8, parameters: Value) -> Value {
    json!({"title":"跨玩法成长", "genre":genre, "view":"Top", "seed":1,
        "difficulty":1, "length":2, "parameters":parameters})
}

fn arena_state(s: &Session) -> &arena::State {
    let Frame::Arena(state) = s.active().1 else {
        panic!("应处于射击幕")
    };
    state
}

fn growth(s: &Session) -> (u16, u16, u16) {
    let Frame::Story(state) = s.frame() else {
        panic!("成长关必须经故事运行")
    };
    let ledger = state.expedition.as_ref().expect("射击成长账本应已启用");
    (ledger.xp(), ledger.bonus(), ledger.defeats())
}

fn step(s: &mut Session, pad: Pad) {
    let before = s.cursor();
    assert!(s.control(pad).expect("真实手柄固定步应被接受"));
    assert_eq!(s.cursor().sequence, before.sequence + 1);
}

fn reopen(game: &Game, s: &Session) -> Session {
    let saved = s.save().unwrap();
    let restored = game.clone().resume(s.cursor().run, &saved).unwrap();
    assert_eq!(restored.cursor(), s.cursor());
    assert_eq!(restored.save().unwrap(), saved);
    assert_eq!(
        serde_json::to_vec(restored.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    restored
}

#[test]
fn dialogue_fields_are_optional_independent_and_genre_bound() {
    for genre in [6, 7, 9, 10, 11] {
        for parameters in [
            json!({}),
            json!({"squad":1}),
            json!({"squad":2}),
            json!({"arenaXp":1}),
            json!({"arenaXp":100}),
            json!({"squad":2,"arenaXp":100}),
        ] {
            let raw = authored(genre, parameters.clone()).to_string();
            let spec = blueprint::parse(&raw).expect("合法类型与参数应可读取");
            let roundtrip = serde_json::to_value(&spec).unwrap();
            assert_eq!(roundtrip["parameters"]["squad"], parameters["squad"]);
            assert_eq!(roundtrip["parameters"]["arenaXp"], parameters["arenaXp"]);
        }
        let trio = authored(genre, json!({"squad":3})).to_string();
        assert_eq!(blueprint::parse(&trio).is_ok(), genre == 11);
        let roles = authored(genre, json!({"squad":4})).to_string();
        assert_eq!(blueprint::parse(&roles).is_ok(), genre == 11);
        assert!(blueprint::parse_receipt(&roles, blueprint::ReceiptSchema::Escort).is_err());
        assert!(blueprint::parse_receipt(&trio, blueprint::ReceiptSchema::Quest).is_err());
        for parameters in [
            json!({"squad":0}),
            json!({"squad":5}),
            json!({"arenaXp":0}),
            json!({"arenaXp":101}),
            json!({"squad":1.5}),
        ] {
            assert!(blueprint::parse(&authored(genre, parameters).to_string()).is_err());
        }
    }
    for genre in [1, 2, 3, 4, 5, 8, 12, 13, 14, 15, 16, 17, 18, 19] {
        for parameters in [json!({"squad":1}), json!({"arenaXp":100})] {
            assert!(blueprint::parse(&authored(genre, parameters).to_string()).is_err());
        }
    }
}

#[test]
fn authored_genre_six_records_a_real_guard_defeat() {
    let spec = blueprint::parse(
        &authored(
            6,
            json!({"health":500,"damage":200,
        "enemyDamage":1,"cooldown":3,"winScore":5,"arenaXp":100}),
        )
        .to_string(),
    )
    .unwrap();
    let game = spec.game(project(), snapshot()).unwrap();
    let mut s = game.clone().start(run()).unwrap();
    assert!(
        matches!(s.frame(), Frame::Story(_)),
        "单关成长也必须绑定故事账本"
    );
    assert_eq!(growth(&s), (0, 0, 0));
    let Rules::Arena(r) = s.active().0 else {
        panic!("真实第六类须产生对战场")
    };
    assert_eq!(
        (r.arena_xp, r.squad, r.score_limit),
        (Some(100), None, Some(5))
    );
    assert_eq!(
        r.actors
            .iter()
            .filter(|a| matches!(a.role, arena::Role::Guard))
            .count(),
        2
    );
    // 中央通道向东并实际瞄准：每步通过 Pad，不替换帧、血量或计分。
    for _ in 0..160 {
        if growth(&s).2 > 0 {
            break;
        }
        step(
            &mut s,
            Pad {
                axis: [1000, 0],
                held: [true, false, false, false],
                ..Pad::default()
            },
        );
    }
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(arena_state(&s).bonus, 5);
    let resumed = reopen(&game, &s);
    assert_eq!(growth(&resumed), (100, 5, 1));
}

fn actor(
    id: u16,
    team: u8,
    role: arena::Role,
    spawn: [i32; 2],
    hp: u16,
    power: u16,
) -> arena::Actor {
    arena::Actor {
        id,
        team,
        role,
        spawn,
        hp,
        power,
        sight: 6500,
        hearing: 6500,
        speed: 40,
        cooldown: 3,
    }
}

fn arena_rules() -> arena::Rules {
    // 开阔的 6×6 场地和唯一守卫，使每次重生后的射击必然指向同一身份。
    arena::Rules {
        width: 6,
        open: vec![true; 36],
        actors: vec![
            actor(
                1,
                1,
                arena::Role::Player { slot: 0 },
                [1000, 3000],
                500,
                200,
            ),
            actor(10, 2, arena::Role::Guard, [3000, 3000], 37, 1),
        ],
        checkpoints: vec![],
        memory: 60,
        respawn: Some(8),
        score_limit: Some(5),
        squad: None,
        arena_xp: Some(100),
    }
}

fn cross_game(first: arena::Rules) -> Game {
    let raw = json!({"title":"下一幕", "genre":4, "view":"Isometric", "seed":21,
        "difficulty":1, "length":2, "parameters":{"guardCount":1,"guardXp":100,
        "checkpoint":1,"damage":35,"enemyHealth":30,"reach":1500}});
    let platform = blueprint::parse(&raw.to_string()).unwrap();
    let Rules::Story(mut tail) = platform.single_rules().unwrap() else {
        panic!("平台应展开为故事幕")
    };
    let next = tail.scenes.remove(0);
    Game {
        project: project(),
        snapshot: snapshot(),
        view: View::Top,
        rules: Rules::Story(story::Rules {
            chain: None,
            encounters: None,
            guides: None,
            quest: None,
            scenes: vec![
                story::Scene {
                    view: View::Top,
                    rules: Rules::Arena(first),
                    exits: vec![story::Exit {
                        goal: story::Goal::ArenaWin(1),
                        to: Some(1),
                        requires: None,
                        grant: None,
                    }],
                },
                next,
            ],
        }),
    }
}

fn fire_until_score(s: &mut Session, target: u16) {
    for _ in 0..180 {
        if arena_state(s).scores.get(&1).copied().unwrap_or(0) >= target {
            break;
        }
        step(
            s,
            Pad {
                held: [true, false, false, false],
                ..Pad::default()
            },
        );
    }
    assert_eq!(
        arena_state(s).scores.get(&1).copied(),
        Some(target),
        "应实际击倒守卫并记分"
    );
}

#[test]
fn repeated_respawn_retry_and_platform_transition_share_one_growth_ledger() {
    let game = cross_game(arena_rules());
    let mut s = game.clone().start(run()).unwrap();
    assert_eq!(growth(&s), (0, 0, 0));
    assert_eq!(arena_state(&s).bonus, 0);
    fire_until_score(&mut s, 1);
    assert_eq!(arena_state(&s).bodies[&10].hp, 0);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(arena_state(&s).bonus, 5);
    s = reopen(&game, &s);

    // 同一守卫实际复活、再次被击倒，比分变化不应变成第二份成长奖励。
    fire_until_score(&mut s, 2);
    assert_eq!(arena_state(&s).bodies[&10].hp, 0);
    assert_eq!(growth(&s), (100, 5, 1));
    s = reopen(&game, &s);
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    assert_eq!(arena_state(&s).bodies[&10].hp, 37);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(arena_state(&s).bonus, 5);
    s = reopen(&game, &s);
    fire_until_score(&mut s, 1);
    assert_eq!(growth(&s), (100, 5, 1));
    fire_until_score(&mut s, 5);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(s.commands(), ["前进"]);
    step(
        &mut s,
        Pad {
            press: Some(0),
            ..Pad::default()
        },
    );
    assert_eq!(s.scene_index(), 1);
    assert_eq!(growth(&s), (100, 5, 1));
    let Frame::Platform(next) = s.active().1 else {
        panic!("应切换到平台玩法")
    };
    assert_eq!(next.battle.as_ref().unwrap().bonus, 5);
    s = reopen(&game, &s);
    for target in [1, 2] {
        let mut route = Flight::begin(&s, target);
        assert!(route.is_some());
        while let Some(pad) = Flight::next(&mut route, &s, false) {
            step(&mut s, pad);
        }
        assert!(matches!(s.active().1, Frame::Platform(p) if p.support==Some(target)));
    }
    for _ in 0..100 {
        if growth(&s).2 == 2 {
            break;
        }
        step(
            &mut s,
            Pad {
                press: Some(2),
                ..Pad::default()
            },
        );
    }
    assert_eq!(growth(&s), (200, 10, 2));
    let resumed = reopen(&game, &s);
    assert_eq!(growth(&resumed), (200, 10, 2));
}

#[test]
fn growth_rules_reject_wrong_guard_team_or_guard_count() {
    let base = arena_rules();
    assert!(cross_game(base.clone()).start(run()).is_ok());
    let mut no_guard = base.clone();
    no_guard.actors.pop();
    assert!(cross_game(no_guard).start(run()).is_err());
    let mut wrong_team = base.clone();
    wrong_team.actors[1].team = 1;
    assert!(cross_game(wrong_team).start(run()).is_err());
    let mut wrong_player = base.clone();
    wrong_player.actors[0].team = 2;
    assert!(cross_game(wrong_player).start(run()).is_err());
    let mut too_many = base;
    // 所有附加守卫都占用不同可行位置，避免只因出生点重叠而误判规则检查。
    for (i, pos) in [
        [3000, 1000],
        [4000, 1000],
        [5000, 1000],
        [3000, 5000],
        [4000, 5000],
        [5000, 5000],
    ]
    .into_iter()
    .enumerate()
    {
        too_many
            .actors
            .push(actor(11 + i as u16, 2, arena::Role::Guard, pos, 37, 1));
    }
    assert!(cross_game(too_many).start(run()).is_err());
}
