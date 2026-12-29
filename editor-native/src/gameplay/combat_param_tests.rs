//! 参数必须由实际关卡消费。即使第一关合法，也不能放过后续章节的非法配置。
use super::blueprint;
use serde_json::{Value, json};

fn scene() -> Value {
    json!({"title":"风港","genre":4,"view":"Side","difficulty":1,"length":2,"seed":1,"parameters":{"guardCount":1}})
}

#[test]
fn combat_opts_are_independent_bounded_integers() {
    for (key, min, max) in [("guardTactic", 1, 2), ("guardXp", 1, 100), ("combo", 2, 3)] {
        let mut row = scene();
        for n in [min, max] {
            row["parameters"][key] = json!(n);
            assert!(blueprint::parse(&row.to_string()).is_ok());
        }
        for value in [
            json!(min - 1),
            json!(max + 1),
            json!("2"),
            json!(-1),
            json!(false),
            json!(1.5),
        ] {
            row["parameters"][key] = value;
            assert!(blueprint::parse(&row.to_string()).is_err());
            let mut first = scene();
            first["chapters"] = json!([row]);
            assert!(blueprint::parse(&first.to_string()).is_err());
        }
    }
}
#[test]
fn no_passive_flags_in_legacy_or_other_games() {
    for k in ["guardTactic", "guardXp", "combo"] {
        let mut row = scene();
        row["parameters"] = json!({(k):2});
        for g in 1..=19 {
            row["genre"] = json!(g);
            assert!(blueprint::parse(&row.to_string()).is_err(), "genre={g} {k}");
        }
    }
}
#[test]
fn omission_preserves_serialized_rules() {
    let spec = blueprint::parse(&scene().to_string()).unwrap();
    for raw in [
        serde_json::to_string(&spec).unwrap(),
        serde_json::to_string(&spec.rules().unwrap()).unwrap(),
    ] {
        for key in [
            "guardTactic",
            "guardXp",
            "combo",
            "guard_tactic",
            "guard_xp",
        ] {
            assert!(!raw.contains(key));
        }
    }
}
