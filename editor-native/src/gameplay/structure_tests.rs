//! 同时经过生产请求、模型回执、工作流、编译和玩家存档。所有工程均为内存构造。
use super::{
    View,
    blueprint::{
        self, ReceiptSchema, Spec,
        structure_edit::{self as edit, Mode},
        ui_edit::{self, Draft},
    },
    flow::Program,
    hud::{
        Field, UiProgram,
        conditions::{Op, Rule},
    },
};
use serde_json::json;
use uuid::Uuid;

fn level(name: &str, seed: u16) -> Spec {
    Spec {
        title: name.into(),
        genre: 5,
        seed,
        view: View::Side,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: vec![],
    }
}
fn book() -> Spec {
    let mut s = level("港口", 1);
    s.chapters = vec![level("桥", 2), level("灯塔", 3)];
    s
}
fn draft() -> Draft {
    Draft {
        joint: true,
        revision: 0,
        definition: Some(UiProgram {
            rules: vec![Rule {
                id: "light".into(),
                text: "点灯".into(),
                requires: String::new(),
                field: Field::Chapter,
                op: Op::Eq,
                value: 3,
            }],
            ..Default::default()
        }),
    }
}
fn try_edit(prompt: &str, answer: &str, s: &Spec, d: Draft) -> Result<(Spec, Draft), &'static str> {
    let m = edit::mode(prompt).unwrap();
    let text = ui_edit::bind(prompt, s, d, 7);
    assert!(blueprint::requested(&text));
    // 生产对话路由只随 Android 编译；结构解析与其余断言仍需在桌面回归。
    #[cfg(target_os = "android")]
    assert_eq!(
        crate::project_dialogue::production::instructions(&text),
        edit::instructions(m)
    );
    let r = ReceiptSchema::identify(&edit::schema(m)).unwrap();
    assert_eq!(r, ReceiptSchema::Structure(m));
    edit::resolve(&text, answer, r)
}
#[test]
fn insert_copy_move_tune_remove_roundtrip_without_dropping_interface() {
    let s = book();
    let d = draft();
    let (a, i) = try_edit(
        "插入关卡：在第二关之前加一关",
        &json!({"at":2,"chapter":level("小店",22)}).to_string(),
        &s,
        d.clone(),
    )
    .unwrap();
    assert_eq!(a.level(2), s.level(1));
    assert_eq!(i.definition.as_ref().unwrap().rules[0].value, 4);
    let (b, i) = try_edit(
        "复制关卡：把第二关复制到关尾",
        r#"{"source":2,"at":5,"title":"老店"}"#,
        &a,
        i,
    )
    .unwrap();
    assert_eq!(b.level(4), &level("老店", 22));
    let (c, i) = try_edit(
        "重排关卡：第五关移到第一关",
        r#"{"source":5,"to":1}"#,
        &b,
        i,
    )
    .unwrap();
    assert_eq!(c.title, "老店");
    assert_eq!(c.level(1).title, "港口");
    let (t, i) = try_edit(
        "调整单关：第一关难度升至四",
        r#"{"source":1,"difficulty":4}"#,
        &c,
        i,
    )
    .unwrap();
    assert_eq!(t.difficulty, 4);
    assert_eq!(t.chapters, c.chapters);
    let (w, i) = try_edit(
        "删除关卡：删除老店",
        r#"{"source":1,"title":"老店"}"#,
        &t,
        i,
    )
    .unwrap();
    let (v, i) = try_edit(
        "删除关卡：删除小店",
        r#"{"source":2,"title":"小店"}"#,
        &w,
        i,
    )
    .unwrap();
    assert_eq!(s, v);
    assert_eq!(i, d);
    assert_eq!(Program::read(&v).unwrap().spec(), v);
}

#[test]
fn rebinding_expanded_scenes_relocates_destination_guide_quest_and_hud() {
    let mut data = serde_json::to_value(book()).unwrap();
    data["parameters"] = json!({
    "encounters":[{"chapter":1,"speaker":"舟","line":"准备好了吗","choices":[{"label":"走桥","to":2},{"label":"直达","to":3}]},
    {"chapter":3,"speaker":"舟","line":"到了","choices":[{"label":"结束","to":0}]}],
    "guides":[{"chapter":3,"speaker":"云","greeting":"你好","topics":[{"label":"路标","reply":"向东"}]}],
    "questChain":[{"chapter":1,"goal":"clear","count":1,"xp":20},{"chapter":3,"goal":"clear","count":1,"xp":50}]
    });
    let s: Spec = serde_json::from_value(data).unwrap();
    let mut new = level("古堡", 71);
    new.genre = 4;
    let (a, d) = try_edit(
        "插入关卡：第三关前放一段古堡",
        &json!({"at":3,"chapter":new}).to_string(),
        &s,
        draft(),
    )
    .unwrap();
    assert_eq!(a.chapter_starts().unwrap(), [0, 1, 2, 4]);
    let p = Program::read(&a).unwrap();
    assert_eq!(p.node(1).unwrap().exit.as_ref().unwrap().choices[1].to, 4);
    let n = p.node(4).unwrap();
    assert_eq!(n.guide.as_ref().unwrap().chapter, 4);
    assert_eq!(n.steps[0].chapter, 4);
    assert_eq!(n.exit.as_ref().unwrap().choices[0].to, 0);
    assert_eq!(d.definition.as_ref().unwrap().rules[0].value, 4);
    assert!(
        try_edit(
            "删除关卡：第一关",
            r#"{"source":1,"title":"港口"}"#,
            &a,
            d.clone()
        )
        .is_err()
    );
    assert!(
        try_edit(
            "复制关卡：在结局后复制",
            r#"{"source":2,"at":5,"title":"副本"}"#,
            &a,
            d.clone()
        )
        .is_err()
    );
    // 原目的地不可被新关冒名，也不可跳过必经任务。
    assert!(try_edit("移动关卡：对调第二和第三", r#"{"source":2,"to":3}"#, &a, d).is_err());
    let game = a.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
    game.start(Uuid::from_u128(3)).unwrap();
}

#[test]
fn global_quest_moves_to_new_root_once_and_copy_has_no_identity() {
    let mut s = book();
    let p = &mut s.parameters;
    p.quest_letters = Some(1);
    p.quest_xp = Some(80);
    p.pickups = Some(1);
    p.guides=Some(serde_json::from_value(json!([{"chapter":1,"speaker":"舟","greeting":"你好","topics":[{"label":"路","reply":"走吧"}]}])).unwrap());
    let (a, i) = try_edit(
        "复制关卡：第一关复制到开头",
        r#"{"source":1,"at":1,"title":"序章"}"#,
        &s,
        draft(),
    )
    .unwrap();
    assert_eq!(a.parameters.quest_xp, Some(80));
    assert_eq!(a.parameters.guides.as_ref().unwrap().len(), 1);
    assert_eq!(a.parameters.guides.as_ref().unwrap()[0].chapter, 2);
    assert_eq!(a.level(1).parameters.quest_xp, None);
    assert_eq!(a.level(1).parameters.pickups, Some(1));
    let (b, _) = try_edit("移动关卡：第一关移到最后", r#"{"source":1,"to":4}"#, &a, i).unwrap();
    assert_eq!(b.parameters.quest_letters, Some(1));
    assert_eq!(b.level(3).parameters.quest_letters, None);
    assert_eq!(b.parameters.guides.as_ref().unwrap()[0].chapter, 1);
}

#[test]
fn refuse_dangling_references_invalid_targets_and_ambiguous_payloads() {
    let s = book();
    for response in [
        r#"{"source":3,"title":"灯塔"}"#,
        r#"{"source":2,"title":"灯塔"}"#,
        r#"{"source":2,"title":"桥","extra":9}"#,
        r#"{"source":1,"source":2,"title":"桥"}"#,
        r#"[2,"桥"]"#,
    ] {
        assert!(try_edit("删除关卡：第二关", response, &s, draft()).is_err());
    }
    for response in [
        r#"{"source":0,"to":1}"#,
        r#"{"source":2,"to":2}"#,
        r#"{"source":1,"to":4}"#,
    ] {
        assert!(try_edit("重排关卡：第二关", response, &s, draft()).is_err());
    }
    for response in [
        r#"{"source":1,"seed":null,"length":3}"#,
        r#"{"source":2}"#,
        r#"{"source":1,"difficulty":6}"#,
        r#"{"source":1,"extra":3}"#,
    ] {
        assert!(try_edit("调整单关：第二关", response, &s, draft()).is_err());
    }
    assert!(
        try_edit(
            "调整单关：港口难度",
            r#"{"source":2,"difficulty":5}"#,
            &s,
            draft()
        )
        .is_err()
    );
    let mut i = draft();
    i.definition.as_mut().unwrap().rules[0].op = Op::Ge;
    assert!(try_edit("移动关卡：把灯塔提到前面", r#"{"source":3,"to":1}"#, &s, i).is_err());
    let mut i = draft();
    i.definition.as_mut().unwrap().fields = vec![Field::Pickups];
    let mut city = level("辅路", 38);
    city.genre = 3;
    assert!(
        try_edit(
            "插入关卡：增加城市",
            &json!({"at":2,"chapter":city}).to_string(),
            &s,
            i
        )
        .is_err()
    );
    let msg = ui_edit::bind("移动关卡：第一关移到第二关", &s, draft(), 7);
    assert!(edit::check(&msg));
    assert!(!edit::check(&msg.replace("基线 v7", "基线 v07")));
    assert!(!edit::check("移动关卡：第一关移到第二关"));
    for rev in [
        ReceiptSchema::Current,
        ReceiptSchema::Structure(Mode::Delete),
        ReceiptSchema::Append(false),
    ] {
        assert!(edit::resolve(&msg, r#"{"source":1,"to":2}"#, rev).is_err());
    }
    assert_eq!(s, book());
}

#[test]
fn all_genres_copy_and_retune_recompile_the_real_rules() {
    for genre in 1..=19 {
        let mut s = level("一", 22);
        s.genre = genre;
        let d = Draft {
            revision: 3,
            joint: false,
            definition: None,
        };
        let (a, d) = try_edit(
            "复制关卡：复制到第二关",
            r#"{"source":1,"at":2,"title":"二"}"#,
            &s,
            d,
        )
        .unwrap();
        assert!(d.joint && d.revision == 0);
        let (b, d) = try_edit(
            "调整单关：第二关调整种子",
            r#"{"source":2,"seed":8}"#,
            &a,
            d,
        )
        .unwrap();
        assert_eq!(b.seed, 22);
        assert_eq!(b.level(1).seed, 8);
        let (c, _) = try_edit(
            "插入关卡：中间加新关",
            &json!({"at":2,"chapter":Spec{genre,..level("中段",17)}}).to_string(),
            &b,
            d,
        )
        .unwrap();
        assert_eq!(
            c.levels().map(|u| u.seed).collect::<Vec<_>>(),
            vec![22, 17, 8]
        );
        let game = c.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
        let session = game.start(Uuid::from_u128(3)).unwrap();
        assert_eq!(session.cursor().sequence, 0);
    }
}

// 模型不能借“设置单关数值”改错关号、带入跨关奖励或用其他类型的专属参数。
#[test]
fn value_overrides_stay_local_and_respect_the_explicit_source() {
    let mut s = book();
    s.chapters[0].parameters.pickups = Some(1);
    s.chapters[0].parameters.jump_speed = Some(194);
    let answer = r#"{"source":2,"parameters":{"pickups":2,"pendulums":1}}"#;
    let (after, i) = try_edit("设置单关数值：只改第二关的收集和机关", answer, &s, draft()).unwrap();
    assert_eq!(i, draft());
    let mut expected = s.clone();
    expected.chapters[0].parameters.pickups = Some(2);
    expected.chapters[0].parameters.pendulums = Some(1);
    assert_eq!(after, expected);
    assert!(try_edit("设置单关数值：只改第1关", answer, &s, draft()).is_err());
    assert!(
        try_edit(
            "调整单关：第三关难度",
            r#"{"source":2,"difficulty":4}"#,
            &s,
            draft()
        )
        .is_err()
    );
    assert!(
        try_edit(
            "删除关卡：第一关",
            r#"{"source":2,"title":"桥"}"#,
            &s,
            draft()
        )
        .is_err()
    );
    for msg in [
        r#"{"source":2,"parameters":{"questXp":50,"questLetters":1}}"#,
        r#"{"source":2,"parameters":{"pickups":0,"pickups":1}}"#,
        r#"{"source":2,"parameters":{"topSpeed":400}}"#,
        r#"{"source":2,"parameters":{"pickups":5}}"#,
        r#"{"source":2,"parameters":{"health":100}}"#,
        r#"{"source":2,"parameters":{"pickups":null}}"#,
    ] {
        assert!(try_edit("设置单关数值：第二关", msg, &s, draft()).is_err());
    }
}
#[test]
fn named_fields_do_not_grant_unrelated_changes() {
    let mut s = book();
    s.chapters[0].genre = 11;
    let enemy = r#"{"source":2,"parameters":{"enemyDamage":20}}"#;
    let mixed = r#"{"source":2,"parameters":{"enemyDamage":20,"damage":35}}"#;
    let ask = "设置单关数值：第二关只调敌人的伤害，玩家伤害保持不变";
    assert!(try_edit(ask, enemy, &s, draft()).is_ok());
    assert!(try_edit(ask, mixed, &s, draft()).is_err());
    assert!(try_edit("设置单关数值：第2关", enemy, &s, draft()).is_err());
    assert!(try_edit("设置单关数值：第2关enemyDamage", mixed, &s, draft()).is_err());
    assert!(try_edit("设置单关数值：第2关敌人伤害和玩家伤害", mixed, &s, draft()).is_ok());
    let extra = r#"{"source":2,"difficulty":3,"seed":123}"#;
    assert!(try_edit("调整单关：第二关只改难度", extra, &s, draft()).is_err());
    assert!(try_edit("调整单关：第二关难度和种子", extra, &s, draft()).is_ok());
    let negative = "调整单关：不要改第二关种子，只改难度";
    assert!(try_edit(negative, extra, &s, draft()).is_err());
    assert!(try_edit(negative, r#"{"source":2,"difficulty":3}"#, &s, draft()).is_ok());
    let formation = "设置单关数值：第二关只改为协同包抄";
    let roles = r#"{"source":2,"parameters":{"squad":4}}"#;
    assert!(try_edit(formation, roles, &s, draft()).is_err());
    assert!(try_edit(formation, &roles.replace("4", "2"), &s, draft()).is_ok());
    s.chapters[0].title = "敌人伤害".into();
    let titled = "设置单关数值：第二关《敌人伤害》只改冷却";
    assert!(try_edit(titled, enemy, &s, draft()).is_err());
    assert!(try_edit(titled, r#"{"source":2,"parameters":{"cooldown":10}}"#, &s, draft()).is_ok());
    assert!(try_edit("设置单关数值：敌人伤害只改冷却", enemy, &s, draft()).is_err());
}

#[test]
fn every_genre_accepts_its_own_single_level_parameters() {
    for genre in 1..=19 {
        let mut s = book();
        s.chapters[0].genre = genre;
        let patch = match genre {
            1 => json!({"batchMinutes":12}),
            2 => json!({"stamina":210}),
            3 | 19 => json!({"topSpeed":500}),
            4 => json!({"guardCount":2,"combo":3,"guardXp":30}),
            5 => json!({"pickups":1}),
            15 => json!({"jumpBuffer":4}),
            8 | 12 | 16 | 17 => json!({"teamDamage":51}),
            13 | 14 | 18 => json!({"seconds":60}),
            _ => json!({"health":100,"enemyDamage":25,"cooldown":8}),
        };
        let answer = json!({"source":2,"parameters":patch}).to_string();
        let fields = patch.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join("、");
        let request = format!("设置单关数值：第2关的{fields}");
        let (result, _) = try_edit(&request, &answer, &s, draft()).unwrap();
        assert_eq!(
            serde_json::to_value(&result.chapters[0].parameters).unwrap(),
            patch
        );
        assert_eq!(result.level(2), s.level(2));
        assert_eq!(result.parameters, s.parameters);
    }
}
