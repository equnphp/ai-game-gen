//! 跨关委托只消费真实击倒和收信；回放、重试与奖励均通过正式运行入口。
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn project() -> Uuid {
    Uuid::from_u128(91)
}
fn snapshot() -> Uuid {
    Uuid::from_u128(92)
}
fn run() -> Uuid {
    Uuid::from_u128(93)
}

fn book() -> Value {
    // 首关两名守卫各有 100 经验；委托另要求收一封信，完成后奖励 200。
    json!({"title":"跨幕委托", "genre":6, "view":"Top", "seed":1,
    "difficulty":1, "length":2,
    "parameters":{"health":500,"damage":200,"enemyDamage":1,"cooldown":3,
        "winScore":5,"arenaXp":100,"questKills":2,"questLetters":1,"questXp":200},
    "chapters":[
        {"title":"信件关", "genre":5, "view":"Isometric", "seed":7,
            "difficulty":1, "length":2, "parameters":{"pickups":1}},
        {"title":"无守卫经验", "genre":4, "view":"Isometric", "seed":21,
            "difficulty":1, "length":2,
            "parameters":{"guardCount":1,"checkpoint":1,"damage":30,
                "enemyHealth":45,"reach":1500}}
    ]})
}

fn start(raw: &Value) -> (Game, Session) {
    let spec = blueprint::parse(&raw.to_string()).expect("跨关作者配置应合法");
    let game = spec.game(project(), snapshot()).unwrap();
    let session = game.clone().start(run()).unwrap();
    (game, session)
}

fn progress(s: &Session) -> (u16, u16, u16, u16) {
    let Frame::Story(state) = s.frame() else {
        panic!("委托必须绑定故事进度")
    };
    let quest = state.quest.as_ref().expect("已启用委托");
    let ledger = state.expedition.as_ref().expect("经验账本应存在");
    (quest.kills(), quest.letters(), quest.reward(), ledger.xp())
}

fn platform(s: &Session) -> &platform::State {
    let Frame::Platform(state) = s.active().1 else {
        panic!("应处于平台幕")
    };
    state
}

fn arena_score(s: &Session) -> u16 {
    let Frame::Arena(state) = s.active().1 else {
        panic!("应处于对战幕")
    };
    state.scores.get(&1).copied().unwrap_or(0)
}

fn step(s: &mut Session, pad: Pad) {
    let before = s.cursor();
    assert!(s.control(pad).expect("真实输入应提交"));
    assert_eq!(s.cursor().sequence, before.sequence + 1);
}

fn shoot_until(s: &mut Session, points: u16) {
    for _ in 0..1800 {
        if arena_score(s) >= points {
            break;
        }
        // 中央通道保持真实前进和自动瞄准；守卫重生与命中由对战规则裁定。
        step(
            s,
            Pad {
                axis: [1000, 0],
                held: [true, false, false, false],
                ..Pad::default()
            },
        );
    }
    assert_eq!(arena_score(s), points, "对战必须由真实击倒产生比分");
}

fn jump(s: &mut Session, target: usize) {
    let mut flight = tap_jump::Flight::begin(s, target);
    assert!(flight.is_some(), "台面 {target} 应能通过正常输入抵达");
    while let Some(pad) = tap_jump::Flight::next(&mut flight, s, false) {
        step(s, pad);
    }
    assert_eq!(platform(s).support, Some(target));
}

fn next(s: &mut Session, scene: usize) {
    assert_eq!(s.commands(), ["前进"]);
    step(
        s,
        Pad {
            press: Some(0),
            ..Pad::default()
        },
    );
    assert_eq!(s.scene_index(), scene);
}

fn reopen(game: &Game, s: &Session) -> Session {
    let saved = s.save().unwrap();
    let reopened = game.clone().resume(s.cursor().run, &saved).unwrap();
    assert_eq!(reopened.cursor(), s.cursor());
    assert_eq!(reopened.save().unwrap(), saved);
    assert_eq!(
        serde_json::to_vec(reopened.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    reopened
}

#[test]
fn quest_deduplicates_kills_and_letters_across_retry_and_replay() {
    let (game, mut s) = start(&book());
    assert_eq!(s.scene_index(), 0);
    assert_eq!(progress(&s), (0, 0, 0, 0));
    shoot_until(&mut s, 2);
    assert_eq!(progress(&s), (2, 0, 0, 200));
    s = reopen(&game, &s);

    // 同幕重试使两个守卫重生，但不能重复统计旧身份或重复发守卫经验。
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    assert_eq!(arena_score(&s), 0);
    assert_eq!(progress(&s), (2, 0, 0, 200));
    shoot_until(&mut s, 2);
    assert_eq!(progress(&s), (2, 0, 0, 200));
    s = reopen(&game, &s);
    shoot_until(&mut s, 5);
    assert_eq!(progress(&s), (2, 0, 0, 200));
    next(&mut s, 1);

    assert!(platform(&s).collected.is_empty());
    jump(&mut s, 1);
    assert!(platform(&s).collected.contains(&1));
    assert_eq!(
        progress(&s),
        (2, 1, 200, 400),
        "完整目标应恰好发一次委托奖励"
    );
    s = reopen(&game, &s);
    assert_eq!(progress(&s), (2, 1, 200, 400));

    // 信件所在幕重试后重新落到原台，按幕与真实信件身份去重。
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 1 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    assert!(platform(&s).collected.is_empty());
    assert_eq!(progress(&s), (2, 1, 200, 400));
    jump(&mut s, 1);
    assert_eq!(progress(&s), (2, 1, 200, 400));
    s = reopen(&game, &s);
    jump(&mut s, 2);
    jump(&mut s, 3);
    next(&mut s, 2);

    // 本关未配置 guardXp：只应用委托奖励 200 对应的 10 点，不继承此前守卫成长。
    let battle = platform(&s).battle.as_ref().unwrap();
    assert_eq!(battle.bonus, 10);
    assert_eq!(battle.enemies[0].guard.hp, 45);
    jump(&mut s, 1);
    jump(&mut s, 2);
    step(
        &mut s,
        Pad {
            press: Some(2),
            ..Pad::default()
        },
    );
    for _ in 0..24 {
        if platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp < 45 {
            break;
        }
        step(&mut s, Pad::default());
    }
    assert_eq!(
        platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp,
        5,
        "首击应使用基础 30 加委托 10，而非不加成或叠入此前敌人经验"
    );
    assert_eq!(progress(&s), (2, 1, 200, 400));
    let mut restored = reopen(&game, &s);
    assert_eq!(progress(&restored), (2, 1, 200, 400));
    assert_eq!(
        platform(&restored).battle.as_ref().unwrap().enemies[0]
            .guard
            .hp,
        5
    );
    for _ in 0..100 {
        if platform(&restored).battle.as_ref().unwrap().defeated() == 1 {
            break;
        }
        step(
            &mut restored,
            Pad {
                press: Some(2),
                ..Pad::default()
            },
        );
    }
    assert_eq!(platform(&restored).battle.as_ref().unwrap().defeated(), 1);
    let (kills, letters, reward, experience) = progress(&restored);
    assert!((2..=3).contains(&kills));
    assert_eq!(
        (letters, reward, experience),
        (1, 200, 400),
        "完成后击倒无敌人经验的守卫不得重复发放奖励"
    );
    let again = reopen(&game, &restored);
    assert_eq!(progress(&again), progress(&restored));
}

#[test]
fn quest_can_award_experience_without_per_enemy_growth() {
    let mut source = book();
    let p = source["parameters"].as_object_mut().unwrap();
    p.remove("arenaXp");
    p.remove("questLetters");
    p.insert("questKills".into(), json!(1));
    p.insert("questXp".into(), json!(100));
    let (game, mut s) = start(&source);
    shoot_until(&mut s, 1);
    assert_eq!(progress(&s), (1, 0, 100, 100), "经验只能来自本次委托奖励");
    let Frame::Arena(arena) = s.active().1 else {
        panic!("应处于对战幕")
    };
    assert_eq!(arena.bonus, 5, "无单敌经验的参与幕仍须应用委托加成");
    let restored = reopen(&game, &s);
    assert_eq!(progress(&restored), (1, 0, 100, 100));
}

#[test]
fn quest_configuration_requires_a_root_goal_and_positive_reward() {
    let source = book();
    for change in 0..6 {
        let mut bad = source.clone();
        match change {
            0 => {
                bad["parameters"].as_object_mut().unwrap().remove("questXp");
            }
            1 => bad["parameters"]["questXp"] = json!(0),
            2 => bad["parameters"]["questXp"] = json!(501),
            3 => bad["parameters"]["questKills"] = json!(0),
            4 => bad["parameters"]["questLetters"] = json!(0),
            _ => bad["chapters"][0]["parameters"]["questKills"] = json!(1),
        }
        assert!(
            blueprint::parse(&bad.to_string()).is_err(),
            "无效委托配置 {change} 不应进入运行时"
        );
    }
    let mut missing_goals = source;
    let p = missing_goals["parameters"].as_object_mut().unwrap();
    p.remove("questKills");
    p.remove("questLetters");
    assert!(blueprint::parse(&missing_goals.to_string()).is_err());
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn adopted_quest_persists_without_duplicate_reward_and_isolates_new_edition() {
    use crate::motion_snapshot::play_book::Book;

    // 只创建和清理本用例的独立临时目录，绝不访问真实工程位置。
    struct TempRoot(std::path::PathBuf);
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("gamegen-quest-book-{}", Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    let root = TempRoot(path);
    let owner = Uuid::new_v4();
    let spec = blueprint::parse(&book().to_string()).unwrap();
    let mut adopted = Book::open(&root.0, owner, "main").unwrap();
    assert!(adopted.current().is_none());

    // 试验局只使用候选规则；未采用前不能凭试验结果创建正式版本。
    let mut preview = spec
        .clone()
        .game(owner, Uuid::new_v4())
        .unwrap()
        .start(Uuid::new_v4())
        .unwrap();
    shoot_until(&mut preview, 2);
    assert_eq!(progress(&preview), (2, 0, 0, 200));
    assert!(adopted.current().is_none());
    adopted
        .adopt(0, "测试专用候选", Uuid::new_v4(), spec.clone())
        .unwrap();
    let first = adopted.current().unwrap().clone();
    assert_eq!(first.version, 1);
    let mut session = adopted.resume().unwrap();
    assert_ne!(session.cursor().run, preview.cursor().run);
    assert_eq!(progress(&session), (0, 0, 0, 0));
    shoot_until(&mut session, 2);
    assert_eq!(progress(&session), (2, 0, 0, 200));
    adopted.checkpoint(&session).unwrap();
    let saved = session.save().unwrap();
    drop(adopted);

    let adopted = Book::open(&root.0, owner, "main").unwrap();
    let mut session = adopted.resume().unwrap();
    assert_eq!(session.save().unwrap(), saved);
    assert_eq!(progress(&session), (2, 0, 0, 200));
    shoot_until(&mut session, 5);
    next(&mut session, 1);
    jump(&mut session, 1);
    assert_eq!(progress(&session), (2, 1, 200, 400));
    adopted.checkpoint(&session).unwrap();
    // 对已提交的相同动作日志补确认，不得触发第二次奖励。
    adopted.checkpoint(&session).unwrap();
    let completed = session.save().unwrap();
    drop(adopted);

    let adopted = Book::open(&root.0, owner, "main").unwrap();
    let mut session = adopted.resume().unwrap();
    assert_eq!(session.save().unwrap(), completed);
    assert_eq!(progress(&session), (2, 1, 200, 400));
    // 真实重试与重新收取同一封信应保留奖励，并能再次持久化。
    let retry = Request {
        expected: session.cursor(),
        action: Action::Story(story::Action::Retry { scene: 1 }),
    };
    assert!(!session.advance(&retry).unwrap().duplicate);
    jump(&mut session, 1);
    assert_eq!(progress(&session), (2, 1, 200, 400));
    adopted.checkpoint(&session).unwrap();
    let repeated = session.save().unwrap();
    drop(adopted);

    let mut adopted = Book::open(&root.0, owner, "main").unwrap();
    let old = adopted.resume().unwrap();
    assert_eq!(old.save().unwrap(), repeated);
    assert_eq!(progress(&old), (2, 1, 200, 400));
    let mut changed = spec;
    changed.chapters[1].difficulty = 2;
    adopted
        .adopt(1, "测试专用升级", Uuid::new_v4(), changed)
        .unwrap();
    let second = adopted.current().unwrap().clone();
    assert_eq!(second.version, 2);
    assert_ne!(second.snapshot, first.snapshot);
    assert!(adopted.checkpoint(&old).is_err(), "旧运行不得写进新版槽位");
    let fresh = adopted.resume().unwrap();
    assert_ne!(fresh.cursor().run, old.cursor().run);
    assert_eq!(fresh.scene_index(), 0);
    assert_eq!(progress(&fresh), (0, 0, 0, 0), "新版不得继承旧版委托奖励");
    adopted.checkpoint(&fresh).unwrap();
    let current = fresh.save().unwrap();
    drop(adopted);
    let reopened = Book::open(&root.0, owner, "main").unwrap();
    assert_eq!(reopened.current().unwrap().version, 2);
    let restored = reopened.resume().unwrap();
    assert_eq!(restored.save().unwrap(), current);
    assert_eq!(progress(&restored), (0, 0, 0, 0));
}
