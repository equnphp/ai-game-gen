//! 出口对话必须由真实目标解锁，选择、奖励和回放共用正式故事动作。
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn source() -> Value {
    json!({"title":"分路起点","genre":5,"view":"Isometric","seed":7,
    "difficulty":1,"length":2,
    "parameters":{"pickups":1,"questChain":[
        {"chapter":1,"goal":"collect","count":1,"xp":50},
        {"chapter":1,"goal":"clear","count":1,"xp":100}],
        "encounters":[{"chapter":1,"speaker":"林舟","line":"要绕道取信吗？",
            "choices":[{"label":"去取信","to":2},{"label":"直达塔顶","to":3}]}]},
    "chapters":[
        {"title":"取信路","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2},
        {"title":"塔顶路","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}
    ]})
}

fn parse(raw: &Value) -> blueprint::Spec {
    // 任务链采用独立增量授权，测试入口只用于构造完整作者配置。
    blueprint::parse_current_chain_fixture(&raw.to_string()).expect("作者配置应合法")
}

fn begin(raw: &Value) -> (Game, Session) {
    let game = parse(raw)
        .game(Uuid::from_u128(501), Uuid::from_u128(502))
        .unwrap();
    let session = game.clone().start(Uuid::from_u128(503)).unwrap();
    (game, session)
}

fn story(s: &Session) -> &story::State {
    let Frame::Story(st) = s.frame() else {
        panic!("应为故事")
    };
    st
}

fn progress(s: &Session) -> (usize, u16, u16) {
    let st = story(s);
    (
        st.chain.as_ref().unwrap().done(),
        st.chain.as_ref().unwrap().xp(),
        st.expedition.as_ref().unwrap().xp(),
    )
}

fn jump(s: &mut Session, target: usize) {
    let mut flight = tap_jump::Flight::begin(s, target);
    assert!(flight.is_some(), "应能真实跳至台面 {target}");
    while let Some(pad) = tap_jump::Flight::next(&mut flight, s, false) {
        assert!(s.control(pad).unwrap());
    }
    let Frame::Platform(p) = s.active().1 else {
        panic!("应为平台幕")
    };
    assert_eq!(p.support, Some(target));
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

fn exit(s: &Session, index: u16) -> Request {
    Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Exit {
            scene: story(s).scene,
            index,
        }),
    }
}

#[test]
fn author_dialogue_roundtrips_and_rejects_bad_shapes_and_text() {
    let mut good = source();
    good["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("questChain");
    let spec = blueprint::parse_current_chain_fixture(&good.to_string()).expect("作者配置应可解析");
    assert_eq!(serde_json::to_value(&spec).unwrap(), good);
    let encounter = good["parameters"]["encounters"][0].clone();
    let mut bad = Vec::new();
    let mut item = good.clone();
    item["parameters"]["encounters"] = json!([]);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"] = Value::Null;
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"] = json!([encounter.clone(), encounter.clone()]);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["chapter"] = json!(0);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"] = json!([]);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"] = json!([
        {"label":"一","to":2},{"label":"二","to":3},{"label":"三","to":3}]);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"][0]["to"] = json!(3);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"][1]["to"] = json!(0);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"][1]["to"] = json!(4);
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"][1]["label"] = json!("去取信");
    bad.push(item);
    for (field, value) in [
        ("speaker", " 林舟"),
        ("speaker", "一二三四五六七八九"),
        ("line", ""),
        ("line", "可见\u{200b}隐藏"),
        ("line", "方向\u{202e}覆盖"),
        ("line", "换\n行"),
    ] {
        let mut item = good.clone();
        item["parameters"]["encounters"][0][field] = json!(value);
        bad.push(item);
    }
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"][0]["label"] = json!(" 尝试");
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["choices"][0]["label"] = json!("一二三四五六七八九");
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["line"] = json!("字".repeat(41));
    bad.push(item);
    let mut item = good.clone();
    item["parameters"]["encounters"][0]["extra"] = json!(1);
    bad.push(item);
    let mut item = good.clone();
    item["chapters"][0]["parameters"] = json!({"encounters":[encounter]});
    bad.push(item);
    for (n, value) in bad.iter().enumerate() {
        assert!(
            blueprint::parse_current_chain_fixture(&value.to_string()).is_err(),
            "无效配置 {n} 不能被采纳"
        );
    }
}

#[test]
fn terminal_dialogue_accepts_only_its_single_ending_and_ordered_chapters() {
    let mut raw = source();
    raw["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("questChain");
    let terminal = json!({"chapter":3,"speaker":"林舟","line":"旅程结束。",
        "choices":[{"label":"结束","to":0}]});
    raw["parameters"]["encounters"]
        .as_array_mut()
        .unwrap()
        .push(terminal.clone());
    assert!(blueprint::parse_current_chain_fixture(&raw.to_string()).is_ok());
    let mut bad = raw.clone();
    bad["parameters"]["encounters"][1]["choices"][0]["to"] = json!(3);
    assert!(blueprint::parse_current_chain_fixture(&bad.to_string()).is_err());
    let mut bad = raw.clone();
    bad["parameters"]["encounters"][1]["choices"] = json!([
        {"label":"结束","to":0},{"label":"重来","to":0}]);
    assert!(blueprint::parse_current_chain_fixture(&bad.to_string()).is_err());
    let mut bad = raw;
    bad["parameters"]["encounters"]
        .as_array_mut()
        .unwrap()
        .reverse();
    assert!(blueprint::parse_current_chain_fixture(&bad.to_string()).is_err());
}

#[test]
fn branch_cannot_skip_a_mandatory_chain_but_can_skip_optional_quest() {
    let mut mandatory = source();
    mandatory["parameters"]["questChain"] = json!([
        {"chapter":1,"goal":"collect","count":1,"xp":50},
        {"chapter":2,"goal":"clear","count":1,"xp":100}]);
    assert!(blueprint::parse_current_chain_fixture(&mandatory.to_string()).is_err());
    let mut optional = source();
    optional["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("questChain");
    optional["parameters"]["questLetters"] = json!(1);
    optional["parameters"]["questXp"] = json!(100);
    assert!(blueprint::parse_current_chain_fixture(&optional.to_string()).is_ok());
}

#[test]
fn multi_scene_author_chapter_maps_choices_only_to_its_final_scene() {
    let mut raw = source();
    raw["genre"] = json!(4);
    raw["parameters"].as_object_mut().unwrap().remove("pickups");
    raw["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("questChain");
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    let Rules::Story(rules) = spec.rules().unwrap() else {
        panic!("应展开为故事")
    };
    assert_eq!(rules.scenes.len(), 4);
    assert_eq!(rules.scenes[0].exits.len(), 1);
    assert_eq!(rules.scenes[0].exits[0].to, Some(1));
    assert_eq!(rules.scenes[1].exits.len(), 2);
    assert_eq!(rules.scenes[1].exits[0].to, Some(2));
    assert_eq!(rules.scenes[1].exits[1].to, Some(3));
}

#[test]
fn both_real_choices_resume_at_fork_and_never_duplicate_exit_reward() {
    let (game, mut initial) = begin(&source());
    assert!(story(&initial).available.is_empty());
    let premature = exit(&initial, 1);
    let before = initial.save().unwrap();
    assert!(initial.advance(&premature).is_err());
    assert_eq!(initial.save().unwrap(), before);
    // 此时按钮 1 是平台下落，不得被解释为尚未解锁的分支。
    let _ = initial
        .control(Pad {
            press: Some(1),
            ..Pad::default()
        })
        .unwrap();
    assert_eq!(initial.scene_index(), 0);
    assert!(story(&initial).available.is_empty());
    for n in 1..=3 {
        jump(&mut initial, n);
        if n < 3 {
            assert!(story(&initial).available.is_empty(), "未到终点不能交谈");
        }
    }
    assert_eq!(progress(&initial), (1, 50, 50));
    assert_eq!(story(&initial).available.len(), 2);
    assert_eq!(initial.commands(), ["去取信", "直达塔顶"]);
    let blocked = Request {
        expected: initial.cursor(),
        action: Action::Story(story::Action::Retry { scene: 0 }),
    };
    let snapshot = initial.save().unwrap();
    assert!(initial.advance(&blocked).is_err());
    assert_eq!(initial.save().unwrap(), snapshot);
    let fork = reopen(&game, &initial);
    assert_eq!(fork.commands(), initial.commands());
    for choice in 0..=1 {
        let mut s = reopen(&game, &fork);
        let stale = exit(&s, choice as u16);
        assert!(
            s.control(Pad {
                press: Some(choice),
                ..Pad::default()
            })
            .unwrap()
        );
        assert_eq!(s.scene_index(), choice + 1);
        assert_eq!(progress(&s), (2, 150, 150));
        assert!(s.advance(&stale).unwrap().duplicate);
        assert_eq!(progress(&s), (2, 150, 150));
        let restored = reopen(&game, &s);
        assert_eq!(restored.scene_index(), choice + 1);
        assert_eq!(story(&restored).answers.get(&0), Some(&(choice as u16)));
        assert_eq!(progress(&restored), (2, 150, 150));
    }
    // 两条选择都从同一个冻结分岔点恢复，不能污染另一个分支。
    assert_eq!(fork.scene_index(), 0);
    assert_eq!(progress(&fork), (1, 50, 50));
}

#[test]
fn two_authored_endings_only_reveal_the_selected_text_after_a_real_clear() {
    let mut raw = source();
    raw["parameters"]["encounters"].as_array_mut().unwrap().push(json!({
        "chapter":3,"speaker":"林舟","line":"到塔顶了，接下来呢？",
        "choices":[{"label":"留下","to":0,"epilogue":"灯塔亮了。"},
                   {"label":"启程","to":0,"epilogue":"船队启航。"}]}));
    let (game, mut s) = begin(&raw);
    for n in 1..=3 { jump(&mut s, n); }
    assert!(s.control(Pad { press: Some(1), ..Pad::default() }).unwrap());
    assert_eq!(s.scene_index(), 2);
    for n in 1..=3 { jump(&mut s, n); }
    assert_eq!(s.commands(), ["留下","启程"]);
    assert_eq!(s.ending(), None);
    for (k, expected) in [("留下","灯塔亮了。"),("启程","船队启航。")].into_iter().enumerate() {
        let mut branch = reopen(&game, &s);
        assert!(branch.control(Pad { press: Some(k), ..Pad::default() }).unwrap());
        assert!(story(&branch).complete);
        assert_eq!(branch.ending(), Some(expected));
        assert_eq!(reopen(&game, &branch).ending(), Some(expected));
        assert_eq!(s.ending(), None);
    }
}

#[test]
fn old_linear_work_keeps_one_forward_exit_and_no_dialogue_fields() {
    let mut raw = source();
    raw["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("encounters");
    raw["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("questChain");
    let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
    assert!(!serde_json::to_string(&spec).unwrap().contains("encounters"));
    let game = spec
        .game(Uuid::from_u128(511), Uuid::from_u128(512))
        .unwrap();
    let mut s = game.clone().start(Uuid::from_u128(513)).unwrap();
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
    assert_eq!(s.scene_index(), 1);
    let copy = reopen(&game, &s);
    assert_eq!(copy.scene_index(), 1);
}

#[test]
fn compiled_routes_bind_text_and_prevent_bypassing_facts_or_tampering_with_goals() {
    let (game, mut play) = begin(&source());
    for n in 1..=3 {
        jump(&mut play, n);
    }
    let mut changed = game.clone();
    let Rules::Story(ref mut r) = changed.rules else {
        panic!()
    };
    r.encounters.as_mut().unwrap()[0].line = "换条路？".into();
    assert!(
        changed
            .resume(play.cursor().run, &play.save().unwrap())
            .is_err()
    );

    for variant in 0..4 {
        let mut altered = game.clone();
        let Rules::Story(ref mut r) = altered.rules else {
            panic!()
        };
        match variant {
            0 => r.scenes[0].exits[1].goal = story::Goal::OnPlatform(0),
            1 => r.scenes[0].exits[1].to = None,
            2 => r.scenes[0].exits[1].grant = Some(660),
            // 仅走第二关能拿到该事实，选择直达第三关时将被永久锁住。
            _ => {
                r.scenes[1].exits[0].grant = Some(660);
                r.scenes[2].exits[0].requires = Some(660);
            }
        }
        assert!(altered.start(Uuid::from_u128(601)).is_err());
    }
}

#[test]
fn single_chapter_last_answer_finishes_once() {
    let mut raw = source();
    raw.as_object_mut().unwrap().remove("chapters");
    raw["parameters"]["encounters"] = json!([{"chapter":1,"speaker":"向导","line":"信到了。","choices":[{"label":"告别","to":0}]}]);
    let (game, mut s) = begin(&raw);
    for n in 1..=3 {
        jump(&mut s, n);
    }
    assert_eq!(s.commands(), ["告别"]);
    assert!(s.verdict().is_none());
    let request = exit(&s, 0);
    s.advance(&request).unwrap();
    assert!(s.advance(&request).unwrap().duplicate);
    assert_eq!(progress(&s), (2, 150, 150));
    let saved = reopen(&game, &s);
    assert_eq!(saved.verdict(), Some("完成"));
    assert!(saved.encounter().is_none());
    assert!(saved.commands().is_empty());
}
