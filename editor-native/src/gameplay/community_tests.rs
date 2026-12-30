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

fn cast_member(name: &str) -> Value {
    json!({"speaker":name, "greeting":"轮到我执勤了。", "topics":[{"label":"风景","reply":"山川秀美。"}],
        "life":{"faction":"绿林","rival":"赤盟","job":"医师","pace":20}})
}

#[test]
fn roster_batches_bind_the_chapter_keep_originals_and_roundtrip_the_flow() {
    use super::blueprint::{
        ReceiptSchema,
        append::{MARK, PRIOR},
        guide_edit,
    };
    let old = blueprint::parse_current_chain_fixture(&source().to_string()).unwrap();
    let bind = |cmd: &str, spec: &blueprint::Spec| {
        format!(
            "{cmd}：请按名单{PRIOR}{}{MARK}0",
            serde_json::to_string(spec).unwrap()
        )
    };
    let answer = |people: &[&str]| {
        json!({"shifts":people.iter().map(|n| cast_member(n)).collect::<Vec<_>>()}).to_string()
    };
    let command = bind("设置第一关居民轮班", &old);
    let receipt = ReceiptSchema::Guide(guide_edit::Mode::SetShifts);
    assert!(blueprint::requested(&command));
    assert!(guide_edit::check(&command));
    let next = blueprint::append::resolve(&command, &answer(&["小敏", "一帆"]), receipt).unwrap();
    assert_eq!(
        next.parameters.guides.as_ref().unwrap()[1],
        old.parameters.guides.as_ref().unwrap()[1]
    );
    let lead = &next.parameters.guides.as_ref().unwrap()[0];
    assert_eq!(lead.speaker, "林舟");
    assert_eq!(lead.life.as_ref().unwrap().residents, 3);
    assert_eq!(lead.shifts[0].home(), 0);
    assert_eq!(lead.shifts[1].chapter, 65);
    assert_eq!(super::flow::Program::read(&next).unwrap().spec(), next);
    let update = bind("调整第1关场景向导", &next);
    let main = ReceiptSchema::Guide(guide_edit::Mode::SetOne);
    let mut change = json!({"guides":[{"chapter":1,"speaker":"林舟","greeting":"欢迎回来。",
        "topics":[{"label":"问路","reply":"向右走。"}]}]});
    let edited = blueprint::append::resolve(&update, &change.to_string(), main).unwrap();
    let updated = &edited.parameters.guides.as_ref().unwrap()[0];
    assert_eq!(updated.greeting, "欢迎回来。");
    assert_eq!(updated.life, lead.life);
    assert_eq!(updated.shifts, lead.shifts);
    change["guides"][0]["shifts"] = json!([]);
    assert!(blueprint::append::resolve(&update, &change.to_string(), main).is_err());
    let more = bind("追加第1关居民轮班", &next);
    let appending = ReceiptSchema::Guide(guide_edit::Mode::AddShifts);
    let more_people = blueprint::append::resolve(&more, &answer(&["白露"]), appending).unwrap();
    assert_eq!(
        &more_people.parameters.guides.as_ref().unwrap()[0].shifts[..2],
        &lead.shifts
    );
    assert!(!guide_edit::check(&bind("移除第1关场景向导", &more_people)));
    assert!(blueprint::append::resolve(&more, &answer(&["林舟"]), appending).is_err());
    assert!(blueprint::append::resolve(&more, &answer(&["小敏"]), appending).is_err());
    assert!(blueprint::append::resolve(&more, &answer(&["小笛"]), receipt).is_err());
    for key in ["chapter", "shifts", "extra"] {
        let mut item = cast_member("冒名");
        item[key] = json!(1);
        let invalid = json!({"shifts":[item]}).to_string();
        assert!(blueprint::append::resolve(&more, &invalid, appending).is_err());
    }
    let clear = bind("移除第1关居民轮班", &next);
    let cleared = blueprint::append::resolve(
        &clear,
        r#"{"remove":true}"#,
        ReceiptSchema::Guide(guide_edit::Mode::ClearShifts),
    )
    .unwrap();
    assert!(
        cleared.parameters.guides.as_ref().unwrap()[0]
            .shifts
            .is_empty()
    );
    assert_eq!(
        cleared.parameters.guides.as_ref().unwrap()[0].speaker,
        "林舟"
    );
}

#[test]
fn changing_shifts_preserves_identity_and_private_memory_after_travel() {
    let mut raw = source();
    let lead = &mut raw["parameters"]["guides"][0];
    lead["life"]["residents"] = json!(2);
    lead["shifts"] = json!([cast_member("小敏")]);
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let game = spec
        .game(Uuid::from_u128(981), Uuid::from_u128(982))
        .unwrap();
    let mut s = game.clone().start(Uuid::from_u128(983)).unwrap();
    assert_eq!(s.census(0), Some((2, 0, 0)));
    assert_eq!(person(&s), "林舟");
    send(&mut s, guide::Command::Open);
    chat(&mut s, "我叫小东。", "明白。");
    send(&mut s, guide::Command::Ask(0));
    send(&mut s, guide::Command::Accept);
    send(&mut s, guide::Command::Leave);
    tick(&mut s, 300);
    assert_eq!(person(&s), "小敏");
    send(&mut s, guide::Command::Open);
    assert!(
        !s.resident_prompt("我叫什么名字？")
            .unwrap()
            .contains("小东")
    );
    assert!(
        !s.resident_prompt("我叫什么名字？")
            .unwrap()
            .contains("来访")
    );
    chat(&mut s, "我喜欢喝红茶。", "好的。");
    send(&mut s, guide::Command::Decline);
    let ledger = state(&s).social.as_ref().unwrap();
    assert_eq!(ledger.status(0), Some(social::Status::Active));
    assert_eq!(ledger.status(32), Some(social::Status::Declined));
    assert!(ledger.links.bond(0, 32) > 0);
    assert_eq!(ledger.memory(32).len(), 1);
    assert_eq!(ledger.memory(0).len(), 1);
    send(&mut s, guide::Command::Leave);
    tick(&mut s, 900);
    assert_eq!(person(&s), "小岚");
    assert_eq!(s.census(0), Some((1, 1, 1)));
    assert_eq!(s.census(1), Some((2, 2, 0)));
    tick(&mut s, 900);
    assert_eq!(person(&s), "小敏");
    let mut s = reopen(&game, &s);
    send(&mut s, guide::Command::Open);
    let text = s.resident_prompt("我喜欢喝什么？").unwrap();
    assert!(text.contains("红茶"));
    assert!(!text.contains("小东"));
}

#[test]
fn cast_limits_count_real_individuals_and_keep_legacy_encoding() {
    let mut raw = source();
    let old = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    assert!(!serde_json::to_string(&old).unwrap().contains("shifts"));
    let level = raw["chapters"][0].clone();
    raw["chapters"] = json!(vec![level; 8]);
    let mut lead = raw["parameters"]["guides"][0].clone();
    lead["life"]["residents"] = json!(8);
    lead["shifts"] = json!(
        (1..=7)
            .map(|i| cast_member(&format!("居民{i}")))
            .collect::<Vec<_>>()
    );
    let mut rows = Vec::new();
    for chapter in 1..=8 {
        lead["chapter"] = json!(chapter);
        rows.push(lead.clone());
    }
    raw["parameters"]["guides"] = json!(rows);
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    assert_eq!(
        spec.parameters
            .guides
            .unwrap()
            .iter()
            .flat_map(|g| g.members())
            .count(),
        64
    );
    lead["chapter"] = json!(9);
    lead.as_object_mut().unwrap().remove("shifts");
    raw["parameters"]["guides"]
        .as_array_mut()
        .unwrap()
        .push(lead);
    assert!(blueprint::parse_current_chain_fixture(&raw.to_string()).is_err());
}

#[test]
fn full_local_roster_keeps_eight_contacts_topics_and_tasks_across_resume() {
    let mut raw = source();
    let rows = raw["parameters"]["guides"].as_array_mut().unwrap();
    rows.truncate(1);
    rows[0]["life"]["residents"] = json!(8);
    rows[0]["shifts"] = json!(
        (1..=7)
            .map(|i| cast_member(&format!("居民{i}")))
            .collect::<Vec<_>>()
    );
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let game = spec
        .game(Uuid::from_u128(991), Uuid::from_u128(992))
        .unwrap();
    let mut s = game.clone().start(Uuid::from_u128(993)).unwrap();
    for i in 0..8u16 {
        if i != 0 {
            tick(&mut s, 300);
        }
        assert_eq!(s.census(0), Some((8, 0, 0)));
        let (g, _, near) = s.local_guide().unwrap();
        assert!(near);
        assert_eq!(g.chapter, 1 + i * guide::REGION_COUNT);
        send(&mut s, guide::Command::Open);
        send(&mut s, guide::Command::Ask(0));
        chat(&mut s, &format!("我是旅人{i}。"), "你好。");
        send(
            &mut s,
            if i % 2 == 0 {
                guide::Command::Accept
            } else {
                guide::Command::Decline
            },
        );
        send(&mut s, guide::Command::Leave);
    }
    let saved = reopen(&game, &s);
    let st = state(&saved);
    let social = st.social.as_ref().unwrap();
    assert_eq!(st.guide_read.len(), 8);
    for i in 0..8u16 {
        let key = i * guide::REGION_COUNT;
        assert_eq!(st.guide_read.get(&key), Some(&1));
        assert_eq!(social.memory(key).len(), 1);
        assert_eq!(social.memory(key)[0].0, format!("我是旅人{i}。"));
        assert_eq!(
            social.status(key),
            Some(if i % 2 == 0 {
                social::Status::Active
            } else {
                social::Status::Declined
            })
        );
    }
    assert!(social.links.bond(0, 7 * guide::REGION_COUNT) > 0);
}
