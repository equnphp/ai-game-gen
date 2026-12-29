//! 小回执只追加一个关卡；委托仅在明确允许时写入根配置。
use super::super::Spec;
use super::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn prior() -> Spec {
    let raw = json!({"title":"射击首关","genre":6,"view":"Top","seed":1,
        "difficulty":1,"length":2,"parameters":{"arenaXp":100},
        "chapters":[{"title":"信件关","genre":5,"view":"Isometric","seed":7,
            "difficulty":1,"length":2,"parameters":{"pickups":1}}]});
    super::super::parse(&raw.to_string()).unwrap()
}

fn chapter() -> Value {
    json!({"title":"平台守卫","genre":4,"view":"Side","seed":21,
        "difficulty":1,"length":2,"parameters":{"guardCount":1,"guardXp":100}})
}

fn answer(chapter: Value, quest: Option<Value>) -> String {
    let mut response = json!({"chapter":chapter});
    if let Some(quest) = quest {
        response["quest"] = quest;
    }
    response.to_string()
}

fn rejected_unchanged(prior: &Spec, response: &str, with_quest: bool) {
    let before = prior.clone();
    assert!(
        merge(prior, response, with_quest).is_err(),
        "非法回执必须拒绝: {response}"
    );
    assert_eq!(*prior, before, "失败不能改动原作者配置");
}

#[test]
fn append_one_chapter_without_changing_prior() {
    let original = prior();
    let before = original.clone();
    let result = merge(&original, &answer(chapter(), None), false).unwrap();
    assert_eq!(original, before);
    assert_eq!(result.title, before.title);
    assert_eq!(result.parameters, before.parameters);
    assert_eq!(result.chapters.len(), 2);
    assert_eq!(result.chapters[0], before.chapters[0]);
    assert_eq!(
        result.chapters[1],
        super::super::parse(&chapter().to_string()).unwrap()
    );
    assert!(result.validate().is_ok());
}

#[test]
fn three_chapters_can_add_one_global_quest_and_start() {
    let original = prior();
    let before = original.clone();
    let response = answer(chapter(), Some(json!({"kills":3,"letters":1,"xp":200})));
    let result = merge(&original, &response, true).unwrap();
    assert_eq!(original, before);
    assert_eq!(
        (
            result.parameters.quest_kills,
            result.parameters.quest_letters,
            result.parameters.quest_xp
        ),
        (Some(3), Some(1), Some(200))
    );
    assert_eq!(result.chapters[0], before.chapters[0]);
    assert_eq!(
        result.chapters[1],
        super::super::parse(&chapter().to_string()).unwrap()
    );
    // 实际作品应能展开并启动，不能只接受一个看似合法的合并对象。
    let game = result.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
    let session = game.start(Uuid::from_u128(3)).unwrap();
    let crate::gameplay::Frame::Story(story) = session.frame() else {
        panic!("三关须进入故事")
    };
    let quest = story.quest.as_ref().expect("委托应绑定运行态");
    assert_eq!((quest.kills(), quest.letters(), quest.reward()), (0, 0, 0));
}

#[test]
fn quest_can_have_either_goal_but_needs_positive_xp() {
    let p = prior();
    for (quest, kills, letters, xp) in [
        (json!({"kills":1,"xp":1}), Some(1), None, 1),
        (json!({"letters":1,"xp":500}), None, Some(1), 500),
    ] {
        let result = merge(&p, &answer(chapter(), Some(quest)), true).unwrap();
        assert_eq!(
            (
                result.parameters.quest_kills,
                result.parameters.quest_letters,
                result.parameters.quest_xp
            ),
            (kills, letters, Some(xp))
        );
    }
    for quest in [
        json!({"xp":200}),
        json!({"kills":1}),
        json!({"kills":0,"xp":200}),
        json!({"letters":0,"xp":200}),
        json!({"kills":1,"xp":0}),
        json!({"kills":1,"xp":501}),
        json!({"kills":null,"xp":200}),
        json!({"kills":1,"xp":null}),
        json!({"kills":1.5,"xp":200}),
    ] {
        rejected_unchanged(&p, &answer(chapter(), Some(quest)), true);
    }
}

#[test]
fn quest_presence_must_match_authorized_mode() {
    let p = prior();
    for quest in [Value::Null, json!({}), json!({"kills":1,"xp":200})] {
        rejected_unchanged(&p, &answer(chapter(), Some(quest)), false);
    }
    rejected_unchanged(&p, &answer(chapter(), None), true);
    rejected_unchanged(&p, &answer(chapter(), Some(Value::Null)), true);
}

#[test]
fn existing_quest_cannot_be_replaced_but_plain_append_preserves_it() {
    let mut raw = serde_json::to_value(prior()).unwrap();
    raw["parameters"]["questKills"] = json!(1);
    raw["parameters"]["questXp"] = json!(100);
    let p = super::super::parse(&raw.to_string()).unwrap();
    rejected_unchanged(
        &p,
        &answer(chapter(), Some(json!({"letters":1,"xp":200}))),
        true,
    );
    let result = merge(&p, &answer(chapter(), None), false).unwrap();
    assert_eq!(
        (
            result.parameters.quest_kills,
            result.parameters.quest_letters,
            result.parameters.quest_xp
        ),
        (Some(1), None, Some(100))
    );
    assert_eq!(result.chapters[0], p.chapters[0]);
}

#[test]
fn goal_cannot_exceed_real_available_targets() {
    let p = prior();
    // 原两名守卫加新关一名，已有信件一封，不能将重复击倒算成更多身份。
    for quest in [
        json!({"kills":4,"xp":200}),
        json!({"letters":2,"xp":200}),
        json!({"kills":3,"letters":2,"xp":200}),
    ] {
        rejected_unchanged(&p, &answer(chapter(), Some(quest)), true);
    }
}

#[test]
fn chapter_cannot_smuggle_nested_chapters_or_quest() {
    let p = prior();
    for nested in [json!([]), Value::Null, json!([chapter()])] {
        let mut added = chapter();
        added["chapters"] = nested;
        rejected_unchanged(&p, &answer(added, None), false);
    }
    for (key, value) in [
        ("questKills", json!(1)),
        ("questLetters", json!(1)),
        ("questXp", json!(100)),
        ("questXp", Value::Null),
    ] {
        let mut added = chapter();
        added["parameters"][key] = value;
        rejected_unchanged(&p, &answer(added, None), false);
        rejected_unchanged(
            &p,
            &answer(chapter_with_quest(key), Some(json!({"kills":1,"xp":200}))),
            true,
        );
    }
}

fn chapter_with_quest(key: &str) -> Value {
    let mut added = chapter();
    added["parameters"][key] = json!(1);
    added
}

#[test]
fn invalid_reply_shapes_and_duplicate_keys_are_rejected() {
    let p = prior();
    for raw in [
        "{}".to_owned(),
        format!("{}{}", answer(chapter(), None), " ".repeat(2048)),
        json!({"chapter":null}).to_string(),
        json!({"chapter":chapter(),"extra":true}).to_string(),
        json!({"chapter":chapter(),"quest":{"kills":1,"xp":200,"extra":true}}).to_string(),
        format!("{{\"chapter\":{},\"chapter\":{}}}", chapter(), chapter()),
        format!("```json\n{}\n```", answer(chapter(), None)),
        format!("{} trailing", answer(chapter(), None)),
    ] {
        rejected_unchanged(&p, &raw, raw.contains("\"quest\""));
    }
}

#[test]
fn adding_a_thirty_third_runtime_scene_is_rejected() {
    let mut p = prior();
    let level = super::super::parse(
        &json!({"title":"跳台","genre":5,"view":"Side",
        "seed":7,"difficulty":1,"length":2})
        .to_string(),
    )
    .unwrap();
    p.chapters = vec![level; 31];
    assert!(p.validate().is_ok(), "夹具必须先处于 32 幕上限内");
    rejected_unchanged(&p, &answer(chapter(), None), false);
}
