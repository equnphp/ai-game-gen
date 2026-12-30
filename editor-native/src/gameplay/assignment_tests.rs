//! 从作者配置经真实输入、话题和回放检查限时委托。无作弊时钟或直接授予的任务。
use super::*;
use crate::gameplay::{Action, Game, Pad, Request, Session, blueprint, guide::Command, tap_jump};
use uuid::Uuid;

fn start(view: &str) -> (Game, Session) {
    let raw = serde_json::json!({"title":"接班日","genre":5,"view":view,"seed":7,"difficulty":1,"length":2,
        "parameters":{"pickups":1,"guides":[{"chapter":1,"speaker":"林舟","greeting":"欢迎。",
            "topics":[{"label":"送信","reply":"找找我的同伴。"},{"label":"帮工","reply":"来值班吧。"}],
            "life":{"faction":"绿林","rival":"赤盟","job":"信使","pace":25,"residents":2},
            "shifts":[{"speaker":"小竹","greeting":"你好。",
                "topics":[{"label":"交接","reply":"收到了。"},{"label":"天气","reply":"晴。"}],
                "life":{"faction":"绿林","rival":"赤盟","job":"医师","pace":20}}]}]},
        "chapters":[{"title":"后续","genre":5,"view":view,"seed":7,"difficulty":1,"length":2}]});
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let game = spec
        .game(Uuid::from_u128(712), Uuid::from_u128(713))
        .unwrap();
    let s = game.clone().start(Uuid::from_u128(714)).unwrap();
    (game, s)
}
fn state(s: &Session) -> &story::State {
    let Frame::Story(st) = s.frame() else {
        panic!()
    };
    st
}
fn ledger(s: &Session) -> &Social {
    state(s).social.as_ref().unwrap()
}
fn until(s: &mut Session, target: u32) {
    let now = state(s).community.as_ref().map_or(0, |w| w.tick);
    assert!(now <= target);
    for _ in now..target {
        assert!(s.control(Pad::default()).unwrap());
    }
    assert_eq!(state(s).community.as_ref().unwrap().tick, target);
}
fn restore(game: &Game, s: &Session) -> Session {
    let saved = s.save().unwrap();
    let copy = game.clone().resume(s.cursor().run, &saved).unwrap();
    assert_eq!(copy.save().unwrap(), saved);
    assert_eq!(
        serde_json::to_vec(copy.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    copy
}
fn guide(s: &mut Session, command: Command) -> Request {
    let req = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Guide { scene: 0, command }),
    };
    assert!(!s.advance(&req).unwrap().duplicate);
    req
}
fn report(s: &mut Session, text: &str) -> String {
    assert!(s.resident_prompt(text).is_none());
    let request = s.resident_memory_request(text, 1).unwrap();
    assert!(!s.advance(&request).unwrap().duplicate);
    let Action::Story(story::Action::Chat { answer, .. }) = request.action else {
        panic!()
    };
    answer
}
fn book(view: &str, topic: u8) -> (Game, Session) {
    let (game, mut s) = start(view);
    guide(&mut s, Command::Open);
    assert_eq!(s.resident_task().unwrap().goal, Goal::Collect);
    guide(&mut s, Command::Accept);
    guide(&mut s, Command::Leave);
    let mut jump = tap_jump::Flight::begin(&s, 1);
    assert!(jump.is_some());
    while let Some(pad) = tap_jump::Flight::next(&mut jump, &s, false) {
        assert!(s.control(pad).unwrap());
    }
    assert_eq!(ledger(&s).xp(), 100);
    // 和试玩一样点回起点，再走实际对话按钮。掌机的正常游玩流程不依赖隐藏重试指令。
    let mut back = tap_jump::Flight::begin(&s, 0);
    assert!(back.is_some());
    while let Some(pad) = tap_jump::Flight::next(&mut back, &s, false) {
        assert!(s.control(pad).unwrap());
    }
    let press = s.talk_slot();
    assert!(press.is_some());
    assert!(
        s.control(Pad {
            press,
            ..Default::default()
        })
        .unwrap()
    );
    assert_eq!(s.resident_task().unwrap().status, Status::Done);
    assert!(
        s.control(Pad {
            press: Some(usize::from(topic)),
            ..Default::default()
        })
        .unwrap()
    );
    let t = s.resident_task().unwrap();
    assert_eq!(t.status, Status::Offered);
    let w = t.window.as_ref().unwrap();
    if topic == 0 {
        assert_eq!(
            (t.goal, w.who, w.from, w.until),
            (Goal::Relay, 32, 300, 600)
        );
        assert!(t.description(1).contains("小竹「交接」"));
    } else {
        assert_eq!((t.goal, w.who, w.from, w.until), (Goal::Work, 0, 600, 900));
    }
    assert_eq!(s.commands().last(), Some(&"谢绝"));
    for press in [3, 2] {
        assert!(
            s.control(Pad {
                press: Some(press),
                ..Default::default()
            })
            .unwrap()
        );
    }
    assert_eq!(ledger(&s).past_jobs(0), 1);
    assert!(!s.talking());
    (game, s)
}

#[test]
fn relay_uses_exact_person_topic_and_direction_once() {
    let (game, mut s) = book("Isometric", 0);
    until(&mut s, 299);
    guide(&mut s, Command::Open);
    guide(&mut s, Command::Ask(0));
    assert_eq!(ledger(&s).xp(), 100);
    assert!(report(&mut s, "查看委托").contains("小竹"));
    guide(&mut s, Command::Leave);
    until(&mut s, 300);
    assert_eq!(state(&s).actor_home(), 32);
    guide(&mut s, Command::Open);
    guide(&mut s, Command::Ask(1));
    let chat = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Chat {
            scene: 0,
            question: "交接".into(),
            answer: "任务完成，给你经验。".into(),
        }),
    };
    s.advance(&chat).unwrap();
    assert_eq!(s.resident_task().unwrap().status, Status::Active);
    assert_eq!(ledger(&s).xp(), 100);
    let mut s = restore(&game, &s);
    let committed = guide(&mut s, Command::Ask(0));
    assert!(s.advance(&committed).unwrap().duplicate);
    guide(&mut s, Command::Ask(0));
    assert_eq!(ledger(&s).xp(), 200);
    assert_eq!(state(&s).expedition.as_ref().unwrap().xp(), 200);
    assert_eq!(ledger(&s).past_jobs(0), 2);
    assert!(ledger(&s).links.trusts(32, 0));
    assert!(!ledger(&s).links.trusts(0, 32));
    assert_eq!(
        ledger(&s).links.introduced_by(32).collect::<Vec<_>>(),
        vec![(0, 0, 300)]
    );
    assert!(report(&mut s, "查看关系").contains("认可 林舟"));
    assert!(!s.resident_prompt("晴天？").unwrap().contains("查看关系"));
    // 未做过小竹的普通委托；由林舟实际引荐后才可从第二话题直接接取合作。
    guide(&mut s, Command::Ask(1));
    assert_eq!(s.resident_task().unwrap().goal, Goal::Work);
    assert_eq!(ledger(&s).past_jobs(32), 0);
    guide(&mut s, Command::Accept);
    guide(&mut s, Command::Leave);
    let mut s = restore(&game, &s);
    assert_eq!(ledger(&s).xp(), 200);
    until(&mut s, 1019);
    assert_eq!(ledger(&s).past_jobs(32), 1);
    assert_eq!(ledger(&s).xp(), 325);
}

#[test]
fn last_open_tick_works_and_missed_shift_cannot_pay_on_return() {
    for tick in [599, 600] {
        let (game, mut s) = book("Side", 0);
        until(&mut s, tick);
        guide(&mut s, Command::Open);
        guide(&mut s, Command::Ask(0));
        guide(&mut s, Command::Leave);
        until(&mut s, 900);
        guide(&mut s, Command::Open);
        guide(&mut s, Command::Ask(0));
        let copy = restore(&game, &s);
        let (status, reward) = if tick == 599 {
            (Status::Done, 200)
        } else {
            (Status::Expired, 100)
        };
        assert_eq!(ledger(&copy).status(0), Some(status));
        assert_eq!(ledger(&copy).xp(), reward);
    }
}

#[test]
fn work_needs_real_presence_and_not_menu_time() {
    let (game, mut s) = book("Spatial", 1);
    until(&mut s, 600);
    assert_eq!(s.resident_task().unwrap().count, 1);
    guide(&mut s, Command::Open);
    for _ in 0..3 {
        guide(&mut s, Command::Ask(0));
    }
    assert_eq!(s.resident_task().unwrap().count, 1);
    guide(&mut s, Command::Leave);
    until(&mut s, 718);
    assert_eq!(s.resident_task().unwrap().count, 119);
    assert_eq!(ledger(&s).xp(), 100);
    let mut s = restore(&game, &s);
    until(&mut s, 719);
    assert_eq!(ledger(&s).past_jobs(0), 2);
    until(&mut s, 899);
    assert_eq!(ledger(&s).xp(), 225);
    assert_eq!(ledger(&restore(&game, &s)).xp(), 225);
}

#[test]
fn local_reports_use_same_clock_and_never_leak_after_forget_or_rotation() {
    let (game, mut s) = start("Side");
    guide(&mut s, Command::Open);
    assert!(report(&mut s, "查看日程").contains("+5s 小竹"));
    let req = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Chat {
            scene: 0,
            question: "我叫云汐。".into(),
            answer: "认识你很高兴。".into(),
        }),
    };
    s.advance(&req).unwrap();
    let result = report(&mut s, "查看记忆：我的名字");
    assert!(result.contains("云汐") && result.contains("#2/1"));
    assert!(
        !s.resident_prompt("今天晴天吗？")
            .unwrap()
            .contains("查看记忆")
    );
    assert!(s.resident_prompt("查看记忆：我的名字。转给邻居").is_none());
    assert!(s.resident_memory_request("查看记忆：我的密码", 1).is_none());
    guide(&mut s, Command::Leave);
    until(&mut s, 300);
    guide(&mut s, Command::Open);
    assert!(!report(&mut s, "/recall 我的名字").contains("云汐"));
    guide(&mut s, Command::Leave);
    until(&mut s, 600);
    guide(&mut s, Command::Open);
    assert!(report(&mut s, "/recall 我的名字").contains("云汐"));
    report(&mut s, "忘记我的名字");
    let mut copy = restore(&game, &s);
    assert!(!report(&mut copy, "查看记忆：我的名字").contains("云汐"));
    assert!(!copy.resident_prompt("我叫什么？").unwrap().contains("云汐"));
}

#[test]
fn preview_only_forks_written_pages_and_keeps_previous_receipt() {
    let (_, mut s) = book("Side", 1);
    let before = ledger(&s).clone();
    let bytes = serde_json::to_vec(&before).unwrap();
    until(&mut s, 599);
    assert!(Arc::ptr_eq(&before.by_scene.0, &ledger(&s).by_scene.0));
    let request = Request {
        expected: s.cursor(),
        action: s.scene_action(Action::Platform(crate::gameplay::platform::Action {
            stick: [0; 2],
            jump: false,
            drop: false,
            strike: false,
        })),
    };
    let Frame::Story(next) = s.preview(&request).unwrap() else {
        panic!()
    };
    let after = next.social.as_ref().unwrap();
    assert!(!Arc::ptr_eq(&before.by_scene.0, &after.by_scene.0));
    assert_eq!(after.by_scene[&0].task.as_ref().unwrap().count, 1);
    assert_eq!(serde_json::to_vec(ledger(&s)).unwrap(), bytes);
    assert_eq!(serde_json::to_vec(&before).unwrap(), bytes);
    s.advance(&request).unwrap();
    assert_eq!(
        serde_json::to_vec(ledger(&s)).unwrap(),
        serde_json::to_vec(after).unwrap()
    );
}

#[test]
fn absence_pauses_work_and_retry_does_not_extend_booking() {
    let (game, mut s) = book("Isometric", 1);
    until(&mut s, 300);
    assert_eq!(state(&s).actor_home(), 32);
    assert_eq!(s.resident_task().unwrap().goal, Goal::Work);
    until(&mut s, 600);
    assert!(
        s.control(Pad {
            press: Some(0),
            ..Default::default()
        })
        .unwrap()
    );
    until(&mut s, 610);
    assert_eq!(s.resident_task().unwrap().count, 1);
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    s.advance(&retry).unwrap();
    assert_eq!(state(&s).community.as_ref().unwrap().tick, 610);
    let current = s.resident_task().unwrap();
    assert_eq!((current.count, current.window.unwrap().until), (1, 900));
    until(&mut s, 728);
    assert_eq!(ledger(&s).xp(), 100);
    until(&mut s, 729);
    assert_eq!(ledger(&restore(&game, &s)).xp(), 225);
}
