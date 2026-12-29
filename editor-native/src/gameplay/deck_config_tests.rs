//! 动作平台战斗配置的解析、关幕隔离与真实命令入口；不模拟战斗结果。
use super::{Game, Rules, blueprint};
use serde_json::{Value, json};
use uuid::Uuid;

fn source(genre: u8, view: &str, params: Value) -> Value {
    json!({"title":"平台配置", "genre":genre, "view":view, "seed":7,
           "difficulty":2, "length":3, "parameters":params})
}

fn parse(value: &Value) -> blueprint::Spec {
    blueprint::parse(&value.to_string())
        .unwrap_or_else(|error| panic!("配置 {value} 解析失败：{error}"))
}

fn game(value: &Value) -> Game {
    parse(value)
        .game(Uuid::from_u128(1), Uuid::from_u128(2))
        .unwrap_or_else(|error| panic!("配置 {value} 生成规则失败：{error}"))
}

fn rule_bytes(game: &Game) -> Vec<u8> {
    serde_json::to_vec(&game.rules).unwrap()
}

#[test]
fn enabled_combat_accepts_each_boundary_and_consumes_every_parameter() {
    let baseline = source(4, "Isometric", json!({"guardCount":2}));
    let original = rule_bytes(&game(&baseline));
    for (field, low, high) in [
        ("guardCount", 1, 3),
        ("windup", 1, 24),
        ("activeTicks", 1, 12),
        ("knockback", 20, 160),
        ("protection", 12, 120),
        ("reach", 500, 1500),
        ("health", 10, 500),
        ("damage", 1, 200),
        ("enemyHealth", 1, 500),
        ("enemyDamage", 1, 80),
        ("checkpoint", 0, 3),
        ("jumpSpeed", 170, 210),
        ("platformGap", 350, 1000),
        ("depthShift", 0, 900),
        ("jumpBuffer", 1, 12),
    ] {
        let mut any_changed = false;
        for number in [low, high] {
            let mut value = baseline.clone();
            value["parameters"][field] = json!(number);
            let compiled = game(&value);
            let session = compiled
                .clone()
                .start(Uuid::from_u128(3))
                .unwrap_or_else(|error| panic!("{field}={number} 无法启动：{error}"));
            assert_eq!(
                session.commands(),
                ["跳跃", "下落", "攻击"],
                "{field}={number}"
            );
            any_changed |= rule_bytes(&compiled) != original;
        }
        assert!(any_changed, "参数 {field} 的两端都没有改变实际规则");
    }
}

#[test]
fn rejects_out_of_range_types_and_missing_combat_switch() {
    let baseline = source(4, "Isometric", json!({"guardCount":2}));
    for (field, low, high) in [
        ("guardCount", 0, 4),
        ("windup", 0, 25),
        ("activeTicks", 0, 13),
        ("knockback", 19, 161),
        ("protection", 11, 121),
        ("reach", 499, 1501),
        ("health", 9, 501),
        ("damage", 0, 201),
        ("enemyHealth", 0, 501),
        ("enemyDamage", 0, 81),
        ("checkpoint", -1, 4),
        ("jumpSpeed", 169, 211),
        ("platformGap", 349, 1001),
        ("depthShift", -1, 901),
        ("jumpBuffer", 0, 13),
    ] {
        for number in [low, high] {
            let mut value = baseline.clone();
            value["parameters"][field] = json!(number);
            assert!(
                blueprint::parse(&value.to_string()).is_err(),
                "应拒绝 {field}={number}"
            );
        }
        let mut value = baseline.clone();
        value["parameters"][field] = json!(true);
        assert!(
            blueprint::parse(&value.to_string()).is_err(),
            "应拒绝布尔 {field}"
        );
    }
    for (field, number) in [
        ("windup", 2),
        ("activeTicks", 2),
        ("knockback", 30),
        ("protection", 20),
        ("reach", 600),
        ("health", 100),
        ("damage", 20),
        ("enemyHealth", 80),
        ("enemyDamage", 5),
        ("checkpoint", 1),
        ("jumpSpeed", 186),
        ("platformGap", 500),
        ("depthShift", 200),
    ] {
        let mut value = source(4, "Isometric", json!({}));
        value["parameters"][field] = json!(number);
        assert!(
            blueprint::parse(&value.to_string()).is_err(),
            "无 guardCount 不能单独启用 {field}"
        );
    }
    let mut side = source(4, "Side", json!({"guardCount":1,"depthShift":200}));
    assert!(blueprint::parse(&side.to_string()).is_err());
    side["view"] = json!("Spatial");
    assert!(blueprint::parse(&side.to_string()).is_ok());
}

#[test]
fn cross_genre_restrictions_preserve_existing_platform_options() {
    for genre in (1..=19).filter(|&g| g != 4) {
        for (field, value) in [
            ("guardCount", 1),
            ("windup", 1),
            ("activeTicks", 1),
            ("knockback", 20),
            ("protection", 12),
            ("reach", 500),
        ] {
            let mut candidate = source(genre, "Isometric", json!({}));
            candidate["parameters"][field] = json!(value);
            assert!(
                blueprint::parse(&candidate.to_string()).is_err(),
                "类型 {genre} 不应接收 {field}"
            );
        }
    }
    for genre in [4, 5, 15] {
        assert!(
            blueprint::parse(&source(genre, "Isometric", json!({"jumpBuffer":6})).to_string())
                .is_ok()
        );
    }
    assert!(
        blueprint::parse(
            &source(
                5,
                "Isometric",
                json!({"pickups":2,"pendulums":1,
        "jumpSpeed":180,"checkpoint":1,"platformGap":500,"depthShift":200})
            )
            .to_string()
        )
        .is_ok()
    );
}

fn segment(game: &Game, start: usize, end: usize) -> Vec<Vec<u8>> {
    let Rules::Story(story) = &game.rules else {
        panic!("多关必须是章节")
    };
    story.scenes[start..end]
        .iter()
        .map(|s| serde_json::to_vec(&s.rules).unwrap())
        .collect()
}

#[test]
fn legacy_and_combat_four_and_five_have_correct_offsets_and_independent_rules() {
    let old = source(4, "Side", json!({}));
    let combat = source(4, "Isometric", json!({"guardCount":2}));
    let jump = source(5, "Spatial", json!({"jumpBuffer":7}));
    let mut all = old.clone();
    all["chapters"] = json!([combat, jump, old]);
    let original = parse(&all);
    let starts = original.chapter_starts().unwrap();
    // 旧 4 是两幕，新 4 和 5 各一幕；最后旧 4 仍占两幕。
    assert_eq!(starts, [0, 2, 3, 4]);
    let first = game(&all);
    let Rules::Story(story) = &first.rules else {
        panic!("应编译为章节")
    };
    assert_eq!(story.scenes.len(), 6);
    let first_segment = segment(&first, 0, 2);
    let jump_segment = segment(&first, 3, 4);
    let last_segment = segment(&first, 4, 6);
    let combat_segment = segment(&first, 2, 3);
    all["chapters"][0]["parameters"]["guardCount"] = json!(3);
    let changed = parse(&all);
    assert_eq!(changed.chapter_starts().unwrap(), starts);
    let next = game(&all);
    assert_eq!(segment(&next, 0, 2), first_segment);
    assert_ne!(segment(&next, 2, 3), combat_segment);
    assert_eq!(segment(&next, 3, 4), jump_segment);
    assert_eq!(segment(&next, 4, 6), last_segment);
}
