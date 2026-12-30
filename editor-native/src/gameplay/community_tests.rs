//! 同一运行时钟调度跨区来访；社交、任务和记忆按居民常驻幕隔离。
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn source() -> Value {
    json!({"title":"邻里","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
        "parameters":{"guides":[
            {"chapter":1,"speaker":"林舟","greeting":"你好。",
             "topics":[{"label":"路线","reply":"向东走。"}],
             "life":{"faction":"绿林","rival":"赤盟","job":"信使","pace":25}},
            {"chapter":2,"speaker":"小岚","greeting":"你好。",
             "topics":[{"label":"路标","reply":"向南走。"}],
             "life":{"faction":"赤盟","rival":"绿林","job":"守卫","pace":25}}]},
        "chapters":[{"title":"对岸","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}]})
}

fn begin() -> (Game, Session) {
    let spec = blueprint::parse_current_chain_fixture(&source().to_string()).unwrap();
    let game = spec
        .game(Uuid::from_u128(901), Uuid::from_u128(902))
        .unwrap();
    let s = game.clone().start(Uuid::from_u128(903)).unwrap();
    (game, s)
}

fn state(s: &Session) -> &story::State {
    let Frame::Story(st) = s.frame() else {
        panic!("应为故事")
    };
    st
}

fn person(s: &Session) -> &str {
    let (g, _, near) = s.local_guide().expect("应有本地或来访居民");
    assert!(near, "交谈需要玩家真实靠近");
    &g.speaker
}

fn request(s: &Session, command: guide::Command) -> Request {
    Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Guide {
            scene: state(s).scene,
            command,
        }),
    }
}

fn send(s: &mut Session, command: guide::Command) {
    let r = request(s, command);
    assert!(!s.advance(&r).unwrap().duplicate);
}

fn chat(s: &mut Session, question: &str, answer: &str) {
    let r = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Chat {
            scene: state(s).scene,
            question: question.into(),
            answer: answer.into(),
        }),
    };
    assert!(!s.advance(&r).unwrap().duplicate);
}

fn tick(s: &mut Session, count: usize) {
    // 只提交真实固定步；对话和重试不伪造或覆盖世界时钟。
    for _ in 0..count {
        assert!(s.control(Pad::default()).unwrap());
    }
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

fn retry(s: &mut Session) {
    let r = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry {
            scene: state(s).scene,
        }),
    };
    assert!(!s.advance(&r).unwrap().duplicate);
}

#[test]
fn visit_and_return_keep_semantic_memory_private_after_recent_turn_eviction() {
    let (game, mut s) = begin();
    assert_eq!(person(&s), "林舟");
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(0));
    chat(&mut s, "我叫小北。", "我记住了。");
    for (q, a) in [
        ("今天天气？", "天气晴朗。"),
        ("路在哪里？", "向东走。"),
        ("你做什么？", "我是信使。"),
    ] {
        chat(&mut s, q, a);
    }
    let social = state(&s).social.as_ref().unwrap();
    assert_eq!(social.affinity(0), 1);
    assert_eq!(social.memory(0).len(), 3);
    assert!(social.memory(0).iter().all(|(q, _)| !q.contains("小北")));
    assert!(
        s.resident_prompt("我叫什么名字？")
            .unwrap()
            .contains("小北")
    );
    send(&mut s, guide::Command::Leave);
    tick(&mut s, 1200);
    assert_eq!(s.scene_index(), 0);
    assert_eq!(person(&s), "小岚");
    let mut s = reopen(&game, &s);
    assert_eq!(person(&s), "小岚");
    send(&mut s, guide::Command::Open);
    let visitor_prompt = s.resident_prompt("我叫什么名字？").unwrap();
    assert!(
        !visitor_prompt.contains("小北"),
        "不同居民不能看到旧居民的私有记忆"
    );
    send(&mut s, guide::Command::Ask(0));
    chat(&mut s, "这片河叫什么？", "叫银河。");
    let social = state(&s).social.as_ref().unwrap();
    assert_eq!((social.affinity(0), social.affinity(1)), (1, 1));
    assert_eq!(social.memory(1).len(), 1);
    assert!(!social.memory(0).iter().any(|(q, _)| q.contains("这片河")));
    send(&mut s, guide::Command::Leave);
    retry(&mut s);
    assert_eq!(person(&s), "小岚", "重试不得将世界时间重置");
    tick(&mut s, 600);
    assert_eq!(person(&s), "林舟");
    send(&mut s, guide::Command::Open);
    let prompt = s.resident_prompt("我叫什么名字？").unwrap();
    assert!(
        prompt.contains("小北"),
        "长期记忆应在短期三条被淘汰后仍可检索"
    );
    assert!(!prompt.contains("银河"), "另一个居民的私有记忆不能串入");
    let copy = reopen(&game, &s);
    assert_eq!(person(&copy), "林舟");
    assert_eq!(copy.resident_prompt("我叫什么名字？").unwrap(), prompt);
}

#[test]
fn visiting_resident_decline_does_not_replace_residents_own_task() {
    let (game, mut s) = begin();
    assert_eq!(person(&s), "林舟");
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(0));
    send(&mut s, guide::Command::Accept);
    assert_eq!(
        state(&s).social.as_ref().unwrap().status(0),
        Some(social::Status::Active)
    );
    send(&mut s, guide::Command::Leave);
    tick(&mut s, 1200);
    assert_eq!(person(&s), "小岚");
    send(&mut s, guide::Command::Open);
    let decline = request(&s, guide::Command::Decline);
    assert!(!s.advance(&decline).unwrap().duplicate);
    assert!(s.advance(&decline).unwrap().duplicate);
    let social = state(&s).social.as_ref().unwrap();
    assert_eq!(social.status(0), Some(social::Status::Active));
    assert_eq!(social.status(1), Some(social::Status::Declined));
    assert_eq!((social.affinity(0), social.affinity(1)), (1, -1));
    assert_eq!(
        (social.reputation("绿林"), social.reputation("赤盟")),
        (1, -1)
    );
    assert_eq!(social.xp(), 0);
    let copy = reopen(&game, &s);
    let social = state(&copy).social.as_ref().unwrap();
    assert_eq!(social.status(0), Some(social::Status::Active));
    assert_eq!(social.status(1), Some(social::Status::Declined));
}
