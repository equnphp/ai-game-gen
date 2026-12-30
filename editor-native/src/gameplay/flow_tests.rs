//! 用作者关编号测试流程编辑；每次失败都必须保留完整原案。
use super::flow::{Edit, Program};
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn parse(raw: &Value) -> blueprint::Spec {
    // 增量字段使用测试专用入口，不能据此扩大模型全案授权。
    blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap()
}

fn book(mandatory: u16) -> Value {
    json!({"title":"流程起点","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
    "parameters":{"questChain":[
        {"chapter":1,"goal":"clear","count":1,"xp":50},
        {"chapter":mandatory,"goal":"clear","count":1,"xp":100}],
        "encounters":[{"chapter":1,"speaker":"林舟","line":"走哪边？",
            "choices":[{"label":"走近路","to":2},{"label":"绕远路","to":3}]}]},
    "chapters":[
        {"title":"第二关","genre":5,"view":"Isometric","seed":8,"difficulty":2,"length":2},
        {"title":"第三关","genre":5,"view":"Isometric","seed":9,"difficulty":3,"length":2},
        {"title":"第四关","genre":5,"view":"Isometric","seed":10,"difficulty":4,"length":2}
    ]})
}

fn launch(spec: blueprint::Spec, serial: u128) {
    let game = spec
        .game(Uuid::from_u128(serial), Uuid::from_u128(serial + 1))
        .unwrap();
    let s = game.start(Uuid::from_u128(serial + 2)).unwrap();
    assert_eq!(s.cursor().sequence, 0);
}

fn snapshot(p: &Program) -> Value {
    serde_json::to_value(p.spec()).unwrap()
}

fn unchanged_after_error(p: &mut Program, chapter: usize, edit: Edit) {
    let before = snapshot(p);
    let count = p.len();
    assert!(p.edit(chapter, edit).is_err());
    assert_eq!(snapshot(p), before, "无效编辑必须保留整个原案");
    assert_eq!(p.len(), count);
}

#[test]
fn all_nineteen_single_chapter_genres_roundtrip_and_start() {
    for genre in 1..=19u8 {
        let raw = json!({"title":"原作","genre":genre,"view":"Isometric",
            "seed":7,"difficulty":1,"length":2});
        let spec = parse(&raw);
        let p = Program::read(&spec).unwrap();
        assert_eq!(p.len(), 1, "作者关数不能误用内部幕数，类型 {genre}");
        assert_eq!(p.spec(), spec, "未编辑不能重写旧作品，类型 {genre}");
        launch(p.spec(), 1000 + u128::from(genre) * 3);
    }
}

#[test]
fn chapter_edits_are_isolated_from_siblings_and_global_settings() {
    let original = parse(&book(4));
    let mut p = Program::read(&original).unwrap();
    assert_eq!(p.len(), 4);
    let mut expected = serde_json::to_value(&original).unwrap();
    p.edit(2, Edit::Difficulty(5)).unwrap();
    expected["chapters"][0]["difficulty"] = json!(5);
    assert_eq!(snapshot(&p), expected);
    p.edit(3, Edit::Length(3)).unwrap();
    expected["chapters"][1]["length"] = json!(3);
    assert_eq!(snapshot(&p), expected);
    p.edit(4, Edit::Reward(375)).unwrap();
    expected["parameters"]["questChain"][1]["xp"] = json!(375);
    assert_eq!(snapshot(&p), expected, "只修改指定作者关的第一项任务奖励");
    assert_eq!(serde_json::to_value(&original).unwrap(), book(4));
    launch(p.spec(), 2001);
}

#[test]
fn invalid_indices_ranges_or_missing_features_are_atomic() {
    let mut p = Program::read(&parse(&book(4))).unwrap();
    unchanged_after_error(&mut p, 0, Edit::Difficulty(2));
    unchanged_after_error(&mut p, 5, Edit::Difficulty(2));
    unchanged_after_error(&mut p, 1, Edit::Difficulty(0));
    unchanged_after_error(&mut p, 1, Edit::Difficulty(6));
    unchanged_after_error(&mut p, 2, Edit::Length(1));
    unchanged_after_error(&mut p, 2, Edit::Length(7));
    unchanged_after_error(&mut p, 1, Edit::Pace(0));
    unchanged_after_error(&mut p, 1, Edit::Reward(0));
    unchanged_after_error(&mut p, 1, Edit::Reward(501));
    unchanged_after_error(&mut p, 2, Edit::Reward(50));
    unchanged_after_error(&mut p, 2, Edit::Swap);
    unchanged_after_error(&mut p, 1, Edit::Route(0));
    unchanged_after_error(&mut p, 1, Edit::Route(2));
    unchanged_after_error(&mut p, 1, Edit::Route(5));
    launch(p.spec(), 3001);
}

#[test]
fn swap_changes_which_text_leads_where_without_reordering_forward_exit() {
    let mut p = Program::read(&parse(&book(4))).unwrap();
    let before = snapshot(&p);
    p.edit(1, Edit::Swap).unwrap();
    let after = snapshot(&p);
    let a = &before["parameters"]["encounters"][0]["choices"];
    let b = &after["parameters"]["encounters"][0]["choices"];
    assert_eq!(b[0]["to"], a[0]["to"]);
    assert_eq!(b[1]["to"], a[1]["to"]);
    assert_eq!(b[0]["label"], a[1]["label"]);
    assert_eq!(b[1]["label"], a[0]["label"]);
    let mut expected = before.clone();
    expected["parameters"]["encounters"][0]["choices"][0]["label"] = a[1]["label"].clone();
    expected["parameters"]["encounters"][0]["choices"][1]["label"] = a[0]["label"].clone();
    assert_eq!(after, expected);
    p.edit(1, Edit::Swap).unwrap();
    assert_eq!(snapshot(&p), before);
    launch(p.spec(), 4001);
}

#[test]
fn route_edit_respects_required_chapters_and_keeps_other_fields() {
    let mut p = Program::read(&parse(&book(4))).unwrap();
    let mut expected = snapshot(&p);
    p.edit(1, Edit::Route(4)).unwrap();
    expected["parameters"]["encounters"][0]["choices"][1]["to"] = json!(4);
    assert_eq!(snapshot(&p), expected);
    launch(p.spec(), 5001);

    // 跳到第四关会越过第三关任务，必须回滚完整编辑。
    let mut guarded = Program::read(&parse(&book(3))).unwrap();
    unchanged_after_error(&mut guarded, 1, Edit::Route(4));
    launch(guarded.spec(), 5004);
}

#[test]
fn invalid_original_never_becomes_an_editable_program() {
    let mut spec = parse(&book(4));
    spec.difficulty = 0;
    assert!(Program::read(&spec).is_err());
}
