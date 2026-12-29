//! 双关成长只由真实输入和敌人死亡产生；存档通过原始动作日志重放。
use super::{Frame, Game, Pad, Rules, Session, blueprint, platform, tap_jump::Flight};
use serde_json::json;
use uuid::Uuid;

fn project() -> Uuid {
    Uuid::from_u128(71)
}
fn snapshot() -> Uuid {
    Uuid::from_u128(72)
}
fn run() -> Uuid {
    Uuid::from_u128(73)
}

fn spec(growth: bool) -> blueprint::Spec {
    let mut parameters = json!({
        "guardCount": 1, "checkpoint": 1, "damage": 35,
        "enemyHealth": 30, "reach": 1500
    });
    if growth {
        parameters["guardXp"] = json!(100);
        parameters["combo"] = json!(3);
        parameters["guardTactic"] = json!(1);
    }
    // 两关使用相同名称、种子和守卫编号，验证归属必须包含幕号。
    let chapter = json!({"title":"双关守卫", "genre":4, "view":"Isometric",
        "difficulty":1, "length":2, "seed":21, "parameters":parameters});
    let mut book = chapter.clone();
    book["chapters"] = json!([chapter]);
    blueprint::parse(&book.to_string()).expect("双关作者配置必须可读")
}

fn open(growth: bool) -> (Game, Session) {
    let game = spec(growth).game(project(), snapshot()).unwrap();
    let session = game.clone().start(run()).unwrap();
    (game, session)
}

fn platform(session: &Session) -> &platform::State {
    let Frame::Platform(state) = session.active().1 else {
        panic!("应处于平台幕")
    };
    state
}

fn growth(session: &Session) -> (u16, u16, u16) {
    let Frame::Story(story) = session.frame() else {
        panic!("应处于多关故事")
    };
    let state = story.expedition.as_ref().expect("已启用跨关成长");
    (state.xp(), state.bonus(), state.defeats())
}

fn step(session: &mut Session, pad: Pad) {
    assert!(session.control(pad).expect("手柄固定步应被接受"));
}

fn jump(session: &mut Session, target: usize) {
    let mut route = Flight::begin(session, target);
    assert!(
        route.is_some(),
        "点台不可达: {target}, foot={:?}",
        platform(session).foot
    );
    while let Some(pad) = Flight::next(&mut route, session, false) {
        step(session, pad);
    }
    assert_eq!(platform(session).support, Some(target));
}

fn attack_until_down(session: &mut Session) {
    for _ in 0..100 {
        if platform(session).battle.as_ref().unwrap().defeated() == 1 {
            break;
        }
        step(
            session,
            Pad {
                press: Some(2),
                ..Pad::default()
            },
        );
    }
    assert_eq!(platform(session).battle.as_ref().unwrap().defeated(), 1);
}

fn restore(game: &Game, session: &Session) -> Session {
    let saved = session.save().unwrap();
    let restored = game.clone().resume(session.cursor().run, &saved).unwrap();
    assert_eq!(restored.save().unwrap(), saved);
    assert_eq!(
        serde_json::to_vec(restored.frame()).unwrap(),
        serde_json::to_vec(session.frame()).unwrap()
    );
    restored
}

#[test]
fn two_scenes_keep_growth_through_flag_failure_and_replay() {
    let (game, mut s) = open(true);
    assert_eq!(s.scene_index(), 0);
    assert_eq!(growth(&s), (0, 0, 0));
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 0);
    assert_eq!(s.commands(), ["跳跃", "下落", "攻击"]);

    jump(&mut s, 1);
    let flag = platform(&s).checkpoint;
    assert_ne!(flag, [600, 0, 1300]);
    jump(&mut s, 2);
    let first_guard_platform = platform(&s).battle.as_ref().unwrap().enemies[0].platform;
    attack_until_down(&mut s);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 5);

    // 从移动台沿纵深走出并真实跌落；守卫死亡、旗点与经验都不能被复位重置。
    let prior_failures = platform(&s).failures;
    for _ in 0..160 {
        if platform(&s).failures > prior_failures {
            break;
        }
        step(
            &mut s,
            Pad {
                axis: [0, -1000],
                ..Pad::default()
            },
        );
    }
    assert_eq!(platform(&s).failures, prior_failures + 1);
    assert_eq!(platform(&s).support, Some(1));
    assert_eq!(platform(&s).foot, flag);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(platform(&s).battle.as_ref().unwrap().defeated(), 1);
    s = restore(&game, &s);
    assert_eq!(growth(&s), (100, 5, 1));
    jump(&mut s, 2);
    for _ in 0..8 {
        step(
            &mut s,
            Pad {
                press: Some(2),
                ..Pad::default()
            },
        );
    }
    assert_eq!(growth(&s), (100, 5, 1), "复位后重复攻击不能重复发经验");

    jump(&mut s, 3);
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
    let second = platform(&s).battle.as_ref().unwrap();
    assert_eq!(second.bonus, 5, "新幕开始时须使用已获得的加成");
    assert_eq!(second.enemies[0].platform, first_guard_platform);
    assert_eq!(
        second.enemies[0].guard.hp, 30,
        "同编号守卫必须是另一幕的活敌人"
    );
    s = restore(&game, &s);
    jump(&mut s, 1);
    jump(&mut s, 2);
    attack_until_down(&mut s);
    assert_eq!(growth(&s), (200, 10, 2), "另一幕同编号守卫应独立计分");
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 10);
    let restored = restore(&game, &s);
    assert_eq!(growth(&restored), (200, 10, 2));

    // 新运行从零开始；另一作者快照不能承接原运行的成长日志。
    let fresh = game.clone().start(Uuid::from_u128(74)).unwrap();
    assert_eq!(fresh.scene_index(), 0);
    assert_eq!(growth(&fresh), (0, 0, 0));
    assert_eq!(platform(&fresh).battle.as_ref().unwrap().bonus, 0);
    let other = spec(true).game(project(), Uuid::from_u128(75)).unwrap();
    assert!(other.resume(run(), &s.save().unwrap()).is_err());
}

#[test]
fn previous_two_scene_configuration_keeps_its_replay() {
    // 旧配置不携带成长参数；只通过真实手柄/点台产生并重放旧形状日志。
    let (game, mut s) = open(false);
    let old = serde_json::to_string(&spec(false)).unwrap();
    assert!(!old.contains("guardXp") && !old.contains("guardTactic") && !old.contains("combo"));
    jump(&mut s, 1);
    jump(&mut s, 2);
    attack_until_down(&mut s);
    let mut copy = restore(&game, &s);
    for _ in 0..8 {
        step(&mut s, Pad::default());
        step(&mut copy, Pad::default());
    }
    assert_eq!(s.save().unwrap(), copy.save().unwrap());
    assert_eq!(
        serde_json::to_vec(s.frame()).unwrap(),
        serde_json::to_vec(copy.frame()).unwrap()
    );
}

#[test]
fn retry_same_scene_keeps_experience_without_awarding_same_guard_twice() {
    let (game, mut s) = open(true);
    jump(&mut s, 1);
    jump(&mut s, 2);
    attack_until_down(&mut s);
    assert_eq!(growth(&s), (100, 5, 1));

    // 直接提交故事重试命令，验证同幕守卫重生后账本仍按幕号和目标去重。
    let retry = super::Request {
        expected: s.cursor(),
        action: super::Action::Story(super::story::Action::Retry { scene: 0 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    assert_eq!(s.scene_index(), 0);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 5);
    assert_eq!(
        platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp,
        30
    );
    s = restore(&game, &s);
    jump(&mut s, 1);
    jump(&mut s, 2);
    attack_until_down(&mut s);
    assert_eq!(growth(&s), (100, 5, 1), "重试同一目标不能再次获得经验");
    let restored = restore(&game, &s);
    assert_eq!(growth(&restored), (100, 5, 1));
    assert_eq!(platform(&restored).battle.as_ref().unwrap().defeated(), 1);
}

#[test]
fn next_scene_without_guard_xp_neither_uses_bonus_nor_awards_experience() {
    let mut book = spec(true);
    // 第二关保留同场战斗，但不启用成长；38 血可区分基础 35 与带加成的 40 伤害。
    book.chapters[0].parameters.guard_xp = None;
    book.chapters[0].parameters.enemy_health = Some(38);
    let game = book.game(project(), snapshot()).unwrap();
    let mut s = game.clone().start(run()).unwrap();
    jump(&mut s, 1);
    jump(&mut s, 2);
    attack_until_down(&mut s);
    assert_eq!(growth(&s), (100, 5, 1));
    jump(&mut s, 3);
    step(
        &mut s,
        Pad {
            press: Some(0),
            ..Pad::default()
        },
    );
    assert_eq!(s.scene_index(), 1);
    assert_eq!(growth(&s), (100, 5, 1));
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 0);
    s = restore(&game, &s);
    jump(&mut s, 1);
    jump(&mut s, 2);
    assert_eq!(
        platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp,
        38
    );
    step(
        &mut s,
        Pad {
            press: Some(2),
            ..Pad::default()
        },
    );
    for _ in 0..24 {
        if platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp < 38 {
            break;
        }
        step(&mut s, Pad::default());
    }
    assert_eq!(
        platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp,
        3,
        "未启用成长的关卡首击必须只造成基础 35 点伤害"
    );
    assert_eq!(growth(&s), (100, 5, 1));
    attack_until_down(&mut s);
    assert_eq!(growth(&s), (100, 5, 1), "未启用成长的守卫不能计入账本");
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 0);
    let restored = restore(&game, &s);
    assert_eq!(growth(&restored), (100, 5, 1));
    assert_eq!(platform(&restored).battle.as_ref().unwrap().bonus, 0);
    assert_eq!(platform(&restored).battle.as_ref().unwrap().defeated(), 1);
}
