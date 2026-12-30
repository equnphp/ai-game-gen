//! 向导对话只通过正式故事动作进入回放，不替代移动、出口或任务奖励。
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn source(view: &str) -> Value {
    json!({"title":"向导路","genre":5,"view":view,"seed":7,"difficulty":1,"length":2,
        "parameters":{"pickups":1,"questChain":[
            {"chapter":1,"goal":"collect","count":1,"xp":50},
            {"chapter":1,"goal":"clear","count":1,"xp":100}],
            "guides":[
                {"chapter":1,"speaker":"林舟","greeting":"你好。","topics":[
                    {"label":"路标","reply":"向东走。"},{"label":"信件","reply":"留意台面。"}]},
                {"chapter":2,"speaker":"小岚","greeting":"又见面了。","topics":[
                    {"label":"方向","reply":"继续前行。"}]}],
            "encounters":[{"chapter":1,"speaker":"守门人","line":"准备好了？",
                "choices":[{"label":"前进","to":2}]}]},
        "chapters":[{"title":"第二关","genre":5,"view":view,"seed":7,"difficulty":1,"length":2}]})
}

fn begin(raw: &Value) -> (Game, Session) {
    // 全案中的增量字段只通过测试专用入口构造，不代表全案授权。
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let game = spec
        .game(Uuid::from_u128(701), Uuid::from_u128(702))
        .unwrap();
    let s = game.clone().start(Uuid::from_u128(703)).unwrap();
    (game, s)
}

fn st(s: &Session) -> &story::State {
    let Frame::Story(state) = s.frame() else {
        panic!("应为故事")
    };
    state
}

fn guide(s: &Session, scene: u16, command: guide::Command) -> Request {
    Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Guide { scene, command }),
    }
}

fn send(s: &mut Session, command: guide::Command) {
    let request = guide(s, st(s).scene, command);
    assert!(!s.advance(&request).unwrap().duplicate);
}

fn rejected(s: &mut Session, request: Request) {
    let saved = s.save().unwrap();
    let cursor = s.cursor();
    assert!(s.advance(&request).is_err());
    assert_eq!(s.cursor(), cursor);
    assert_eq!(s.save().unwrap(), saved, "失败不能提交帧、奖励或日志");
}

fn reopen(game: &Game, s: &Session) -> Session {
    let save = s.save().unwrap();
    let copy = game.clone().resume(s.cursor().run, &save).unwrap();
    assert_eq!(copy.cursor(), s.cursor());
    assert_eq!(copy.save().unwrap(), save);
    assert_eq!(
        serde_json::to_vec(copy.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    copy
}

fn jump(s: &mut Session, target: usize) {
    let mut flight = tap_jump::Flight::begin(s, target);
    assert!(flight.is_some());
    while let Some(pad) = tap_jump::Flight::next(&mut flight, s, false) {
        assert!(s.control(pad).unwrap());
    }
    let Frame::Platform(p) = s.active().1 else {
        panic!("应为平台幕")
    };
    assert_eq!(p.support, Some(target));
}

#[test]
fn author_guides_are_global_ordered_bounded_and_on_platform_chapters() {
    let raw = source("Side");
    let parse = |v: &Value| blueprint::parse_current_chain_fixture(&v.to_string());
    let spec = parse(&raw).unwrap();
    assert_eq!(serde_json::to_value(spec).unwrap(), raw);
    let mut invalid = Vec::new();
    let mut v = raw.clone();
    v["parameters"]["guides"] = json!([]);
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"] = Value::Null;
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][1]["chapter"] = json!(1);
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][0]["chapter"] = json!(0);
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][1]["chapter"] = json!(3);
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][0]["topics"] = json!([]);
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][0]["topics"] = json!([
        {"label":"一","reply":"一"},{"label":"二","reply":"二"},{"label":"三","reply":"三"}]);
    invalid.push(v);
    for (field, value) in [
        ("speaker", ""),
        ("speaker", "一二三四五六七八九"),
        ("greeting", ""),
    ] {
        let mut v = raw.clone();
        v["parameters"]["guides"][0][field] = json!(value);
        invalid.push(v);
    }
    let mut v = raw.clone();
    v["parameters"]["guides"][0]["greeting"] = json!("字".repeat(41));
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][0]["topics"][0]["label"] = json!("一二三四五六七八九");
    invalid.push(v);
    let mut v = raw.clone();
    v["parameters"]["guides"][0]["topics"][0]["reply"] = json!("");
    invalid.push(v);
    let mut v = raw.clone();
    v["chapters"][0]["parameters"] = json!({"guides":[{"chapter":2,"speaker":"甲","greeting":"你好","topics":[{"label":"路","reply":"东"}]}]});
    invalid.push(v);
    let mut v = raw.clone();
    v["chapters"][0]["genre"] = json!(6);
    invalid.push(v);
    for (index, v) in invalid.iter().enumerate() {
        assert!(parse(v).is_err(), "无效向导配置 {index} 应拒绝");
    }
}

#[test]
fn other_platform_genres_can_open_their_own_first_scene_guide() {
    for genre in [4, 15] {
        let mut raw = source("Side");
        raw["genre"] = json!(genre);
        raw["parameters"].as_object_mut().unwrap().remove("pickups");
        raw["parameters"]
            .as_object_mut()
            .unwrap()
            .remove("questChain");
        let (_, mut s) = begin(&raw);
        send(&mut s, guide::Command::Open);
        send(&mut s, guide::Command::Ask(0));
        assert_eq!(st(&s).guide_read.get(&0), Some(&1));
        send(&mut s, guide::Command::Leave);
        assert_eq!(s.scene_index(), 0);
    }
}

#[test]
fn dialogue_reopens_and_replays_without_moving_or_paying_in_three_views() {
    for view in ["Side", "Isometric", "Spatial"] {
        let (game, mut s) = begin(&source(view));
        assert!(!st(&s).guide_open);
        assert_eq!(st(&s).guide_topic, None);
        assert!(st(&s).guide_read.is_empty());
        let unopened = guide(&s, 0, guide::Command::Ask(0));
        rejected(&mut s, unopened);
        let wrong_scene = guide(&s, 1, guide::Command::Open);
        rejected(&mut s, wrong_scene);
        send(&mut s, guide::Command::Open);
        assert!(st(&s).guide_open);
        assert_eq!(st(&s).guide_topic, None);
        let ask = guide(&s, 0, guide::Command::Ask(0));
        assert!(!s.advance(&ask).unwrap().duplicate);
        assert_eq!(st(&s).guide_topic, Some(0));
        assert_eq!(st(&s).guide_read.get(&0), Some(&1));
        assert!(s.advance(&ask).unwrap().duplicate);
        let mut s = reopen(&game, &s);
        send(&mut s, guide::Command::Ask(1));
        assert_eq!(st(&s).guide_topic, Some(1));
        assert_eq!(st(&s).guide_read.get(&0), Some(&3));
        send(&mut s, guide::Command::Ask(0));
        assert_eq!(st(&s).guide_read.get(&0), Some(&3));
        let invalid = guide(&s, 0, guide::Command::Ask(2));
        rejected(&mut s, invalid);
        let duplicate_open = guide(&s, 0, guide::Command::Open);
        rejected(&mut s, duplicate_open);
        let before = st(&s).expedition.as_ref().unwrap().xp();
        send(&mut s, guide::Command::Leave);
        assert_eq!(s.scene_index(), 0);
        assert!(!st(&s).guide_open);
        assert_eq!(st(&s).guide_topic, None);
        assert_eq!(st(&s).guide_read.get(&0), Some(&3));
        assert_eq!(st(&s).expedition.as_ref().unwrap().xp(), before);
        let mut s = reopen(&game, &s);
        send(&mut s, guide::Command::Open);
        assert_eq!(st(&s).guide_topic, None, "再打开应从问候开始");
        assert_eq!(st(&s).guide_read.get(&0), Some(&3));
        assert_eq!(st(&reopen(&game, &s)).guide_topic, None);
    }
}

#[test]
fn open_dialogue_blocks_play_retry_and_exit_without_partial_commit() {
    let (_, mut s) = begin(&source("Isometric"));
    send(&mut s, guide::Command::Open);
    let play = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Play {
            scene: 0,
            input: Box::new(Action::Platform(platform::Action {
                stick: [1000, 0],
                jump: false,
                drop: false,
                strike: false,
            })),
        }),
    };
    rejected(&mut s, play);
    let retry = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    rejected(&mut s, retry);
    let exit = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Exit { scene: 0, index: 0 }),
    };
    rejected(&mut s, exit);
    assert!(st(&s).guide_open);
    send(&mut s, guide::Command::Leave);
    let leave = guide(&s, 0, guide::Command::Leave);
    rejected(&mut s, leave);
    jump(&mut s, 1);
    let distant = guide(&s, 0, guide::Command::Open);
    rejected(&mut s, distant);
}

#[test]
fn guide_and_existing_exit_dialogue_keep_separate_progress_across_chapters() {
    let (game, mut s) = begin(&source("Isometric"));
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(1));
    send(&mut s, guide::Command::Leave);
    for n in 1..=3 {
        jump(&mut s, n);
    }
    assert_eq!(s.commands(), ["前进"]);
    assert_eq!(st(&s).chain.as_ref().unwrap().xp(), 50);
    assert!(
        s.control(Pad {
            press: Some(0),
            ..Pad::default()
        })
        .unwrap()
    );
    assert_eq!(s.scene_index(), 1);
    assert_eq!(st(&s).expedition.as_ref().unwrap().xp(), 150);
    assert_eq!(st(&s).guide_read.get(&0), Some(&2));
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(0));
    assert_eq!(st(&s).guide_read.get(&1), Some(&1));
    assert_eq!(st(&s).guide_read.get(&0), Some(&2));
    assert_eq!(
        st(&reopen(&game, &s)).expedition.as_ref().unwrap().xp(),
        150
    );
}

#[test]
fn old_story_keeps_its_serialized_rules_and_rejects_guide_actions() {
    let mut raw = source("Side");
    raw["parameters"].as_object_mut().unwrap().remove("guides");
    let (game, mut s) = begin(&raw);
    assert!(
        !serde_json::to_string(&game.rules)
            .unwrap()
            .contains("guides")
    );
    let absent = guide(&s, 0, guide::Command::Open);
    rejected(&mut s, absent);
    for n in 1..=3 {
        jump(&mut s, n);
    }
    assert_eq!(s.commands(), ["前进"]);
    assert!(
        s.control(Pad {
            press: Some(0),
            ..Pad::default()
        })
        .unwrap()
    );
    assert_eq!(reopen(&game, &s).scene_index(), 1);
}

#[test]
fn save_rejects_changed_content_and_reordered_questions() {
    let raw = source("Spatial");
    let (_, mut s) = begin(&raw);
    send(&mut s, guide::Command::Open);
    send(&mut s, guide::Command::Ask(0));
    let save = s.save().unwrap();
    for order in [false, true] {
        let mut changed = raw.clone();
        let topics = changed["parameters"]["guides"][0]["topics"]
            .as_array_mut()
            .unwrap();
        if order {
            topics.swap(0, 1);
        } else {
            topics[0]["reply"] = json!("改道");
        }
        let (g, _) = begin(&changed);
        assert!(g.resume(s.cursor().run, &save).is_err());
    }
}

#[test]
fn guide_checks_depth_even_while_standing_on_the_same_ledge() {
    let (_, mut s) = begin(&source("Spatial"));
    for _ in 0..9 {
        s.control(Pad {
            axis: [0, 1000],
            ..Default::default()
        })
        .unwrap();
    }
    let Frame::Platform(p) = s.active().1 else {
        panic!()
    };
    assert_eq!(p.support, Some(0));
    assert_eq!(s.talk_slot(), None);
    let too_far = guide(&s, 0, guide::Command::Open);
    rejected(&mut s, too_far);
    for _ in 0..9 {
        s.control(Pad {
            axis: [0, -1000],
            ..Default::default()
        })
        .unwrap();
    }
    send(&mut s, guide::Command::Open);
}
