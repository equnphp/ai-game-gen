//! 用真实固定步串起击倒、收集和出关交付；不能通过修改帧伪造任务完成。
use super::*;
use serde_json::json;
use uuid::Uuid;

fn fixture() -> blueprint::Spec {
    let raw = json!({"title":"有序委托", "genre":6, "view":"Top", "seed":1,
    "difficulty":1, "length":2,
    "parameters":{"health":500,"damage":200,"enemyDamage":1,"cooldown":3,
        "winScore":5,"arenaXp":100,
        "questChain":[
            {"chapter":1,"goal":"kill","count":1,"xp":50},
            {"chapter":2,"goal":"collect","count":1,"xp":50},
            {"chapter":2,"goal":"deliver","count":1,"xp":100}
        ]},
    "chapters":[
        {"title":"收信关", "genre":5, "view":"Isometric", "seed":7,
            "difficulty":1, "length":2, "parameters":{"pickups":1}},
        {"title":"后续守卫", "genre":4, "view":"Isometric", "seed":21,
            "difficulty":1, "length":2,
            "parameters":{"guardCount":1,"checkpoint":1,"damage":30,
                "enemyHealth":45,"reach":1500}}
    ]});
    blueprint::parse_current_chain_fixture(&raw.to_string()).expect("测试链与关卡应合法")
}

fn begin() -> (Game, Session) {
    let game = fixture()
        .game(Uuid::from_u128(101), Uuid::from_u128(102))
        .unwrap();
    let session = game.clone().start(Uuid::from_u128(103)).unwrap();
    (game, session)
}

fn progress(s: &Session) -> (usize, u16, u16, u16, u16) {
    let Frame::Story(story) = s.frame() else {
        panic!("链必须属于故事")
    };
    let chain = story.chain.as_ref().expect("已启用有序任务链");
    let experience = story.expedition.as_ref().expect("链奖励需要经验账本").xp();
    (
        chain.done(),
        chain.count(),
        chain.cargo(),
        chain.xp(),
        experience,
    )
}

fn platform(s: &Session) -> &platform::State {
    let Frame::Platform(state) = s.active().1 else {
        panic!("应处于平台幕")
    };
    state
}

fn score(s: &Session) -> u16 {
    let Frame::Arena(state) = s.active().1 else {
        panic!("应处于对战幕")
    };
    state.scores.get(&1).copied().unwrap_or(0)
}

fn step(s: &mut Session, pad: Pad) {
    let cursor = s.cursor();
    assert!(s.control(pad).expect("真实手柄输入应提交"));
    assert_eq!(s.cursor().sequence, cursor.sequence + 1);
}

fn shoot_until(s: &mut Session, wanted: u16) {
    for _ in 0..1800 {
        if score(s) >= wanted {
            break;
        }
        step(
            s,
            Pad {
                axis: [1000, 0],
                held: [true, false, false, false],
                ..Pad::default()
            },
        );
    }
    assert_eq!(score(s), wanted, "应由真实射击得到目标比分");
}

fn jump(s: &mut Session, target: usize) {
    let mut flight = tap_jump::Flight::begin(s, target);
    assert!(flight.is_some(), "应能正常起跳至台面 {target}");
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

fn retry(s: &mut Session, scene: u16) {
    let action = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene }),
    };
    assert!(!s.advance(&action).unwrap().duplicate);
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
fn ordered_chain_settles_real_events_once_and_delivers_on_exit() {
    let (game, mut s) = begin();
    assert_eq!(s.scene_index(), 0);
    assert_eq!(progress(&s), (0, 0, 0, 0, 0));

    shoot_until(&mut s, 1);
    assert_eq!(
        progress(&s),
        (1, 0, 0, 50, 150),
        "首个真实击倒同时取得守卫经验与第一步奖励"
    );
    shoot_until(&mut s, 2);
    assert_eq!(
        progress(&s),
        (1, 0, 0, 50, 250),
        "后续击倒不能重复完成同一步"
    );
    s = reopen(&game, &s);
    retry(&mut s, 0);
    assert_eq!(progress(&s), (1, 0, 0, 50, 250));
    shoot_until(&mut s, 2);
    assert_eq!(progress(&s), (1, 0, 0, 50, 250), "同幕守卫重试不能重复发放");
    s = reopen(&game, &s);
    shoot_until(&mut s, 5);
    next(&mut s, 1);
    assert_eq!(progress(&s), (1, 0, 0, 50, 250));

    jump(&mut s, 1);
    assert!(platform(&s).collected.contains(&1));
    assert_eq!(
        progress(&s),
        (2, 0, 1, 100, 300),
        "收信只完成收集步，尚未交付"
    );
    s = reopen(&game, &s);
    retry(&mut s, 1);
    assert!(platform(&s).collected.is_empty());
    jump(&mut s, 1);
    assert_eq!(
        progress(&s),
        (2, 0, 1, 100, 300),
        "同幕同一封信不能增加货物或奖励"
    );
    s = reopen(&game, &s);
    jump(&mut s, 2);
    jump(&mut s, 3);
    assert_eq!(s.commands(), ["前进"]);
    assert_eq!(
        progress(&s),
        (2, 0, 1, 100, 300),
        "未执行出关前不得提前交付"
    );
    next(&mut s, 2);
    let (done, _, cargo, reward, xp) = progress(&s);
    assert_eq!((done, cargo, reward, xp), (3, 0, 200, 400));
    let mut s = reopen(&game, &s);
    assert_eq!(
        (
            progress(&s).0,
            progress(&s).2,
            progress(&s).3,
            progress(&s).4
        ),
        (3, 0, 200, 400)
    );

    // 第三关无 guardXp：只应用链奖励 200 的 10 点，不能叠入先前守卫经验。
    assert_eq!(platform(&s).battle.as_ref().unwrap().bonus, 10);
    jump(&mut s, 1);
    jump(&mut s, 2);
    assert_eq!(
        platform(&s).battle.as_ref().unwrap().enemies[0].guard.hp,
        45
    );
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
        "首击必须是基础 30 加链加成 10"
    );
    let reopened = reopen(&game, &s);
    assert_eq!(
        (
            progress(&reopened).0,
            progress(&reopened).2,
            progress(&reopened).3,
            progress(&reopened).4
        ),
        (3, 0, 200, 400)
    );
    assert_eq!(
        platform(&reopened).battle.as_ref().unwrap().enemies[0]
            .guard
            .hp,
        5
    );
}

#[test]
fn adopted_chain_reopens_before_delivery_and_never_pays_twice() {
    use crate::motion_snapshot::play_book::Book;
    // 使用本用例独立项目槽。保存重开后继续真实输入，不修改用户工程。
    struct Slot(std::path::PathBuf);
    impl Drop for Slot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("gamegen-chain-{}", Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    let dir = Slot(path);
    let id = Uuid::new_v4();
    let open = || Book::open(&dir.0, id, "main").unwrap();
    let mut book = open();
    let proposal = Uuid::new_v4();
    book.adopt(0, "chain", proposal, fixture()).unwrap();
    let mut s = book.resume().unwrap();
    shoot_until(&mut s, 5);
    next(&mut s, 1);
    jump(&mut s, 1);
    assert_eq!(progress(&s), (2, 0, 1, 100, 300));
    book.checkpoint(&s).unwrap();
    drop(book);
    let mut book = open();
    let mut restored = book.resume().unwrap();
    assert_eq!(restored.save().unwrap(), s.save().unwrap());
    let early = Request {
        expected: restored.cursor(),
        action: Action::Story(story::Action::Exit { scene: 1, index: 0 }),
    };
    assert!(restored.advance(&early).is_err());
    assert_eq!(progress(&restored), (2, 0, 1, 100, 300));
    jump(&mut restored, 2);
    jump(&mut restored, 3);
    let exit = Request {
        expected: restored.cursor(),
        action: Action::Story(story::Action::Exit { scene: 1, index: 0 }),
    };
    assert!(!restored.advance(&exit).unwrap().duplicate);
    assert!(restored.advance(&exit).unwrap().duplicate);
    assert_eq!(progress(&restored), (3, 0, 0, 200, 400));
    book.checkpoint(&restored).unwrap();
    book.adopt(0, "chain", proposal, fixture()).unwrap();
    drop(book);
    let mut book = open();
    let loaded = book.resume().unwrap();
    assert_eq!(progress(&loaded), (3, 0, 0, 200, 400));
    assert_eq!(loaded.save().unwrap(), restored.save().unwrap());
    let mut changed = fixture();
    changed.parameters.quest_chain.as_mut().unwrap()[2].xp = 150;
    book.adopt(1, "chain", Uuid::new_v4(), changed).unwrap();
    assert_eq!(progress(&book.resume().unwrap()), (0, 0, 0, 0, 0));
    assert!(book.checkpoint(&loaded).is_err());
}

#[test]
fn clear_requires_the_last_scene_of_a_chapter_and_never_skips_a_branch() {
    let raw = json!({"title":"双幕","genre":4,"view":"Side","seed":5,"difficulty":1,"length":2,
        "parameters":{"questChain":[{"chapter":1,"goal":"clear","count":1,"xp":75},
            {"chapter":2,"goal":"clear","count":1,"xp":125}]},
        "chapters":[{"title":"收尾","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}]});
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let Rules::Story(mut rules) = spec.rules().unwrap() else {
        panic!()
    };
    assert_eq!(rules.scenes.len(), 3);
    let steps = rules.chain.as_ref().unwrap();
    assert_eq!((steps[0].chapter, steps[1].chapter), (2, 3));
    assert!(story::State::start(&rules).is_ok());
    // 禁止构造绕过待办步骤的捷径、回边或在末幕前结束。
    rules.scenes[0].exits[0].to = Some(2);
    assert!(story::State::start(&rules).is_err());
}

#[test]
fn carry_between_chapters_and_settle_the_final_exit() {
    let raw = json!({"title":"收信","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
        "parameters":{"pickups":1,"questChain":[{"chapter":1,"goal":"collect","count":1,"xp":40},
            {"chapter":2,"goal":"deliver","count":1,"xp":60},{"chapter":3,"goal":"clear","count":1,"xp":100}]},
        "chapters":[{"title":"交信","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2},
                    {"title":"终点","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}]});
    let game = blueprint::parse_current_chain_fixture(&raw.to_string())
        .unwrap()
        .game(Uuid::new_v4(), Uuid::new_v4())
        .unwrap();
    let mut s = game.clone().start(Uuid::new_v4()).unwrap();
    for i in 0..3 {
        for target in 1..=3 {
            jump(&mut s, target)
        }
        assert_eq!(
            progress(&s),
            if i < 2 {
                (1, 0, 1, 40, 40)
            } else {
                (2, 0, 0, 100, 100)
            }
        );
        next(&mut s, (i + 1).min(2));
        s = reopen(&game, &s);
    }
    assert_eq!(s.verdict(), Some("完成"));
    assert_eq!(progress(&s), (3, 0, 0, 200, 200));
}
