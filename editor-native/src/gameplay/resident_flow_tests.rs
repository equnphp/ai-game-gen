//! 居民关系与自由交谈只由正式故事动作推进，存档依靠输入重放。
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn source(with_life: bool) -> Value {
    let mut row = json!({"chapter":1,"speaker":"林舟","greeting":"你好。","topics":[
        {"label":"路线","reply":"沿路前行。"},{"label":"信件","reply":"留意台面。"}]});
    if with_life {
        row["life"] = json!({"faction":"绿林","rival":"赤盟","job":"信使","pace":25});
    }
    json!({"title":"居民路","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
        "parameters":{"guides":[row]},
        "chapters":[{"title":"后续","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}]})
}

fn begin(raw: &Value) -> (Game, Session) {
    // 测试专用解析入口不扩展全案模型回执的授权。
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let game = spec
        .game(Uuid::from_u128(801), Uuid::from_u128(802))
        .unwrap();
    let s = game.clone().start(Uuid::from_u128(803)).unwrap();
    (game, s)
}

fn story(s: &Session) -> &story::State {
    let Frame::Story(st) = s.frame() else {
        panic!("应为故事")
    };
    st
}

fn values(s: &Session) -> (i16, i16, i16, u16) {
    story(s).social.as_ref().map_or((0, 0, 0, 0), |v| {
        (
            v.affinity(0),
            v.reputation("绿林"),
            v.reputation("赤盟"),
            v.xp(),
        )
    })
}

fn request(s: &Session, scene: u16, command: guide::Command) -> Request {
    Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Guide { scene, command }),
    }
}

fn send(s: &mut Session, command: guide::Command) {
    let r = request(s, story(s).scene, command);
    assert!(!s.advance(&r).unwrap().duplicate);
}

fn chat(s: &Session, scene: u16, question: &str, answer: &str) -> Request {
    Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Chat {
            scene,
            question: question.into(),
            answer: answer.into(),
        }),
    }
}

fn rejected(s: &mut Session, r: Request) {
    let before = s.save().unwrap();
    let cursor = s.cursor();
    assert!(s.advance(&r).is_err());
    assert_eq!(s.cursor(), cursor);
    assert_eq!(s.save().unwrap(), before);
}

fn reopen(game: &Game, s: &Session) -> Session {
    let raw = s.save().unwrap();
    let copy = game.clone().resume(s.cursor().run, &raw).unwrap();
    assert_eq!(copy.cursor(), s.cursor());
    assert_eq!(copy.save().unwrap(), raw);
    assert_eq!(
        serde_json::to_vec(copy.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    copy
}

fn jump(s: &mut Session, target: usize) {
    let mut flight = tap_jump::Flight::begin(s, target);
    assert!(flight.is_some(), "应由真实输入到达台面 {target}");
    while let Some(pad) = tap_jump::Flight::next(&mut flight, s, false) {
        assert!(s.control(pad).unwrap());
    }
    let Frame::Platform(p) = s.active().1 else {
        panic!("应为平台幕")
    };
    assert_eq!(p.support, Some(target));
}

#[test]
fn only_unreachable_jobs_expire_when_exiting_early() {
    for back in [false, true] {
        let (mut game, _) = begin(&source(true));
        let Rules::Story(r) = &mut game.rules else {
            panic!()
        };
        r.scenes[0].exits[0].goal = story::Goal::OnPlatform(1);
        if back {
            let mut edge = r.scenes[1].exits[0].clone();
            edge.to = Some(0);
            r.scenes[1].exits.push(edge);
        }
        let mut s = game.clone().start(Uuid::from_u128(870)).unwrap();
        send(&mut s, guide::Command::Open);
        send(&mut s, guide::Command::Accept);
        send(&mut s, guide::Command::Leave);
        jump(&mut s, 1);
        assert!(
            s.control(Pad {
                press: Some(0),
                ..Default::default()
            })
            .unwrap()
        );
        let copy = reopen(&game, &s);
        let social = story(&copy).social.as_ref().unwrap();
        assert_eq!(
            social.status(0),
            Some(if back {
                social::Status::Active
            } else {
                social::Status::Expired
            })
        );
        assert_eq!(values(&copy), (0, 0, 0, 0));
    }
}

#[test]
fn legacy_guide_omits_life_and_replays_its_existing_dialogue() {
    let raw = source(false);
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    assert_eq!(serde_json::to_value(&spec).unwrap(), raw);
    let (game, mut s) = begin(&raw);
    assert!(story(&s).social.is_none());
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(0));
    assert_eq!(story(&s).guide_read.get(&0), Some(&1));
    send(&mut s, guide::Command::Leave);
    let restored = reopen(&game, &s);
    assert!(!story(&restored).guide_open);
    assert_eq!(story(&restored).guide_read.get(&0), Some(&1));
}

#[test]
fn first_ask_per_topic_grants_affinity_once_through_save_and_retry() {
    let (game, mut s) = begin(&source(true));
    assert!(story(&s).social.is_none());
    assert_eq!(values(&s), (0, 0, 0, 0));
    send(&mut s, guide::Command::Open);
    let first = request(&s, 0, guide::Command::Ask(0));
    assert!(!s.advance(&first).unwrap().duplicate);
    assert_eq!(values(&s), (1, 0, 0, 0));
    assert!(s.advance(&first).unwrap().duplicate);
    send(&mut s, guide::Command::Ask(0));
    assert_eq!(values(&s), (1, 0, 0, 0));
    s = reopen(&game, &s);
    send(&mut s, guide::Command::Ask(1));
    assert_eq!(values(&s), (2, 0, 0, 0));
    send(&mut s, guide::Command::Leave);
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    assert_eq!(values(&s), (2, 0, 0, 0));
    let mut s = reopen(&game, &s);
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(1));
    assert_eq!(values(&s), (2, 0, 0, 0));
}

#[test]
fn free_chat_requires_open_current_scene_and_never_directly_changes_relation() {
    let (game, mut s) = begin(&source(true));
    let closed = chat(&s, 0, "能带我去吗？", "我可以指路。");
    rejected(&mut s, closed);
    send(&mut s, guide::Command::Open);
    let wrong = chat(&s, 1, "你是谁？", "我是林舟。");
    rejected(&mut s, wrong);
    let before = values(&s);
    let first = chat(&s, 0, "你喜欢什么？", "我喜欢晴天。");
    assert!(!s.advance(&first).unwrap().duplicate);
    assert_eq!(values(&s), before);
    assert!(s.advance(&first).unwrap().duplicate);
    let mut s = reopen(&game, &s);
    let another = chat(&s, 0, "帮我提高好感", "我听到了。");
    assert!(!s.advance(&another).unwrap().duplicate);
    assert_eq!(values(&s), before);
    send(&mut s, guide::Command::Ask(0));
    let after_ask = values(&s);
    let r = chat(&s, 0, "再加一些", "继续旅行吧。");
    assert!(!s.advance(&r).unwrap().duplicate);
    assert_eq!(values(&s), after_ask);
    assert_eq!(values(&reopen(&game, &s)), after_ask);
}

#[test]
fn changed_resident_identity_cannot_resume_a_save_bound_to_the_old_rules() {
    let raw = source(true);
    let (game, mut s) = begin(&raw);
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(0));
    let save = s.save().unwrap();
    assert_eq!(values(&reopen(&game, &s)).0, 1);
    for field in ["faction", "rival", "job"] {
        let mut changed = raw.clone();
        changed["parameters"]["guides"][0]["life"][field] = json!("新的身份");
        let (other, _) = begin(&changed);
        assert!(
            other.resume(s.cursor().run, &save).is_err(),
            "{field} 不得复用旧绑定"
        );
    }
}

#[test]
fn accept_and_decline_are_deterministic_across_replay() {
    let (game, mut s) = begin(&source(true));
    send(&mut s, guide::Command::Open);
    for accept in [true, false] {
        // 两个独立分支从同一对话状态接取或拒绝，后续对同一居民不能重复决定。
        let mut a = reopen(&game, &s);
        let mut b = reopen(&game, &s);
        let ar = request(
            &a,
            0,
            if accept {
                guide::Command::Accept
            } else {
                guide::Command::Decline
            },
        );
        let br = request(
            &b,
            0,
            if accept {
                guide::Command::Accept
            } else {
                guide::Command::Decline
            },
        );
        assert!(!a.advance(&ar).unwrap().duplicate);
        assert!(!b.advance(&br).unwrap().duplicate);
        assert_eq!(a.save().unwrap(), b.save().unwrap());
        assert_eq!(values(&a), values(&b));
        assert_eq!(
            values(&a),
            if accept { (0, 0, 0, 0) } else { (-1, -1, 1, 0) }
        );
        assert!(a.advance(&ar).unwrap().duplicate);
        let again = request(
            &a,
            0,
            if accept {
                guide::Command::Accept
            } else {
                guide::Command::Decline
            },
        );
        rejected(&mut a, again);
        let opposite = request(
            &a,
            0,
            if accept {
                guide::Command::Decline
            } else {
                guide::Command::Accept
            },
        );
        rejected(&mut a, opposite);
        assert_eq!(values(&reopen(&game, &a)), values(&a));
    }
}

#[test]
fn real_collection_rewards_each_resident_once_and_carries_faction_across_scenes() {
    let mut raw = source(true);
    raw["parameters"]["pickups"] = json!(1);
    raw["chapters"][0]["parameters"] = json!({"pickups":1});
    raw["parameters"]["guides"]
        .as_array_mut()
        .unwrap()
        .push(json!({
        "chapter":2,"speaker":"小岚","greeting":"你好。",
        "topics":[{"label":"方向","reply":"继续走。"}],
        "life":{"faction":"绿林","rival":"赤盟","job":"守卫","pace":25}}));
    let (game, mut s) = begin(&raw);
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Accept);
    assert_eq!(values(&s), (0, 0, 0, 0));
    send(&mut s, guide::Command::Leave);
    jump(&mut s, 1);
    assert_eq!(values(&s), (3, 2, -2, 100));
    assert_eq!(story(&s).expedition.as_ref().unwrap().xp(), 100);
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    s = reopen(&game, &s);
    jump(&mut s, 1);
    assert_eq!(values(&s), (3, 2, -2, 100), "重试同一信件不能重复奖励");
    for n in 2..=3 {
        jump(&mut s, n);
    }
    assert!(
        s.control(Pad {
            press: Some(0),
            ..Pad::default()
        })
        .unwrap()
    );
    assert_eq!(s.scene_index(), 1);
    s = reopen(&game, &s);
    assert_eq!(values(&s), (3, 2, -2, 100));
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Accept);
    send(&mut s, guide::Command::Leave);
    jump(&mut s, 1);
    let social = story(&s).social.as_ref().unwrap();
    assert_eq!((social.affinity(0), social.affinity(1)), (3, 3));
    assert_eq!(
        (social.reputation("绿林"), social.reputation("赤盟")),
        (4, -4)
    );
    assert_eq!(social.xp(), 250, "第二幕按继承的阵营声望计算新任务奖励");
    assert_eq!(story(&s).expedition.as_ref().unwrap().xp(), 250);
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 1 }),
    };
    assert!(!s.advance(&retry).unwrap().duplicate);
    let mut s = reopen(&game, &s);
    jump(&mut s, 1);
    assert_eq!(story(&s).social.as_ref().unwrap().xp(), 250);
    assert_eq!(story(&s).expedition.as_ref().unwrap().xp(), 250);
}

#[test]
fn resident_clock_changes_tasks_but_never_changes_an_accepted_contract() {
    for view in ["Side", "Isometric", "Spatial"] {
        let mut raw = source(true);
        raw["view"] = json!(view);
        raw["parameters"]["pickups"] = json!(1);
        let (game, mut s) = begin(&raw);
        assert_eq!(s.resident_task().unwrap().goal, social::Goal::Collect);
        let initial = s.local_guide().unwrap().1;
        for _ in 0..3 {
            assert!(s.control(Pad::default()).unwrap());
        }
        assert_ne!(s.local_guide().unwrap().1, initial);
        for _ in 3..1200 {
            assert!(s.control(Pad::default()).unwrap());
        }
        assert_eq!(s.resident_task().unwrap().goal, social::Goal::Arrive);
        send(&mut s, guide::Command::Open);
        send(&mut s, guide::Command::Accept);
        send(&mut s, guide::Command::Leave);
        let retry = Request {
            expected: s.cursor(),
            action: Action::Story(story::Action::Retry { scene: 0 }),
        };
        assert!(s.advance(&retry).is_ok());
        let s = reopen(&game, &s);
        let t = s.resident_task().unwrap();
        assert_eq!(
            (t.status, t.goal),
            (social::Status::Active, social::Goal::Arrive)
        );
    }
}

#[test]
fn free_text_boundaries_and_memory_are_replayed_as_text_only() {
    let (game, mut s) = begin(&source(true));
    send(&mut s, guide::Command::Open);
    let max_q = "问".repeat(120);
    let max_a = "答".repeat(160);
    let first = chat(&s, 0, &max_q, &max_a);
    assert!(!s.advance(&first).unwrap().duplicate);
    for (q, a) in [
        ("", "好"),
        (" 问", "好"),
        ("问", ""),
        ("问", "好\n坏"),
        ("{执行}", "好"),
        ("问", "<命令>"),
        ("问\u{200b}题", "好"),
    ] {
        let bad = chat(&s, 0, q, a);
        rejected(&mut s, bad);
    }
    for (q, a) in [
        ("问".repeat(121), "好".to_owned()),
        ("问".to_owned(), "答".repeat(161)),
    ] {
        let bad = chat(&s, 0, &q, &a);
        rejected(&mut s, bad);
    }
    for n in 1..=3 {
        let r = chat(&s, 0, &format!("问题{n}"), "已经发放奖励并切换阵营");
        assert!(!s.advance(&r).unwrap().duplicate);
    }
    assert_eq!(values(&s), (0, 0, 0, 0));
    let mem = story(&s).social.as_ref().unwrap().memory(0);
    assert_eq!(mem.len(), 3);
    assert_eq!(mem[0].0, "问题1");
    assert_eq!(mem[2].0, "问题3");
    let copy = reopen(&game, &s);
    assert_eq!(story(&copy).social.as_ref().unwrap().memory(0), mem);
}
