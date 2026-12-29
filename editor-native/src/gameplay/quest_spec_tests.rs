//! 作者委托配置只检查真实解析、规则编译和启动，不伪造战斗或通关。
use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

// 固定上一代 /9 的实际任务原文，防止新版 TASK 更新后把旧摘要误算成当前摘要。
const TASK_9: &str = r#"只返回原创玩法紧凑JSON，不写脚本或解释。每关必含{"title":"示例","genre":4,"view":"Side","difficulty":1,"length":2,"seed":1}，可加parameters对象。第一关在顶层，其他关放顶层chapters数组，禁止嵌套。调整时返回全部关，未点名处保留原值。标题1-24字母汉字数字空格。视角Side横版/Isometric斜视/Spatial透视/Top俯视。数值只用整数，种子0-65535，难度1-5，规模2-6(中间台数/订单数/守卫数/章节数)。genre编号及各自可选parameters范围如下，勿加其他字段：1生活batchMinutes5-80，2物理stamina40-300，3城市和19赛车topSpeed200-600。4动作平台，5跳台，15能力探索均可jumpBuffer1-12。4同场近战必设guardCount=1至length(清敌再到终点)，可设前摇windup1-24、有效帧activeTicks1-12、击退knockback20-160、保护帧protection12-120、攻击距离reach500-1500、命中连击段数combo2-3、守卫战术guardTactic(1普通/2识招防反)、每名守卫经验guardXp1-100(跨关每100经验加5攻击上限50，仅设此项的关有效)。仅5可收信pickups和摆锤pendulums均0至length+1。5或4近战可设起跳jumpSpeed170-210、复活旗checkpoint0至length、净距platformGap350-1000、非横版交错depthShift0-900。4近战和6射击对战/7剧情射击/9生存/10双人/11即时冒险均可health10-500,damage1-200,enemyHealth1-500,enemyDamage1-80。后五类可cooldown3-120、小队战术squad(1掩体/2协同包抄)、每名守卫经验arenaXp1-100(跨关同guardXp规则，复生不再发)，其中6可winScore1-30，另四类可holdTicks1-180。8队伍/12战棋/16日历社交/17剧情战术可teamHealth10-300,teamDamage1-100。13篮球/14足球/18格斗可seconds10-300，18可health10-500。"#;

fn level(genre: u8, params: Value) -> Value {
    json!({"title":"委托关卡", "genre":genre, "view":"Isometric", "seed":7,
           "difficulty":1, "length":2, "parameters":params})
}

fn book() -> Value {
    let mut first = level(6, json!({}));
    first["chapters"] = json!([
        level(5, json!({"pickups":2})),
        level(4, json!({"guardCount":1}))
    ]);
    first
}

fn start(value: &Value) -> Result<Session> {
    let spec = blueprint::parse(&value.to_string())?;
    spec.game(Uuid::from_u128(1), Uuid::from_u128(2))?
        .start(Uuid::from_u128(3))
}

fn accepts(value: &Value) {
    let session = start(value).unwrap_or_else(|error| panic!("应接受 {value}：{error}"));
    assert_eq!(session.cursor().sequence, 0);
    assert!(!session.save().unwrap().is_empty());
}

fn rejects(value: &Value) {
    assert!(start(value).is_err(), "不得接受 {value}");
}

#[test]
fn real_six_five_four_chapters_accept_global_targets_without_per_enemy_xp() {
    let mut all = book();
    all["parameters"] = json!({"questKills":3, "questLetters":2, "questXp":500});
    accepts(&all);
    assert!(all["parameters"].get("arenaXp").is_none());
    assert!(all["chapters"][1]["parameters"].get("guardXp").is_none());
    let mut kills = level(6, json!({"questKills":2,"questXp":1}));
    accepts(&kills);
    kills = level(4, json!({"guardCount":1,"questKills":1,"questXp":500}));
    accepts(&kills);
    accepts(&level(5, json!({"pickups":2,"questLetters":2,"questXp":1})));
    accepts(&book()); // 旧配置不强迫开启委托。
}

#[test]
fn incomplete_empty_out_of_range_and_noninteger_goals_reject() {
    for params in [
        json!({"questKills":1}),
        json!({"questLetters":1}),
        json!({"questXp":1}),
        json!({"questKills":0,"questXp":1}),
        json!({"questLetters":0,"questXp":1}),
        json!({"questKills":0,"questLetters":0,"questXp":1}),
        json!({"questKills":1,"questXp":0}),
        json!({"questKills":1,"questXp":501}),
        json!({"questKills":true,"questXp":1}),
        json!({"questKills":1.5,"questXp":1}),
        json!({"questLetters":"1","questXp":1}),
        json!({"questKills":1,"questXp":false}),
        json!({"questKills":null,"questXp":1}),
        json!({"questKills":1,"questXp":null}),
        json!({"questKills":-1,"questXp":1}),
        json!({"questLetters":-1,"questXp":1}),
    ] {
        let mut value = book();
        value["parameters"] = params;
        rejects(&value);
    }
}

#[test]
fn child_cannot_define_or_shadow_the_single_global_quest() {
    for field in ["questKills", "questLetters", "questXp"] {
        let mut value = book();
        value["parameters"] = json!({"questKills":1,"questXp":10});
        value["chapters"][0]["parameters"][field] = json!(1);
        rejects(&value);
        // 字段即使为 null 也不应在子关借空值绕过归属检查。
        value["chapters"][0]["parameters"][field] = Value::Null;
        rejects(&value);
    }
    let mut child_only = book();
    child_only["chapters"][1]["parameters"]["questKills"] = json!(1);
    child_only["chapters"][1]["parameters"]["questXp"] = json!(10);
    rejects(&child_only);
}

#[test]
fn target_cannot_exceed_distinct_guards_or_letters_across_chapters() {
    let mut value = book(); // 射击两名守卫、近战一名守卫、跳台两封信。
    value["parameters"] = json!({"questKills":3,"questLetters":2,"questXp":1});
    accepts(&value);
    value["parameters"]["questKills"] = json!(4);
    rejects(&value);
    value["parameters"]["questKills"] = json!(3);
    value["parameters"]["questLetters"] = json!(3);
    rejects(&value);
    rejects(&level(5, json!({"pickups":0,"questLetters":1,"questXp":1})));
    rejects(&level(
        4,
        json!({"guardCount":1,"questKills":2,"questXp":1}),
    ));
}

#[test]
fn version_nine_reads_legacy_fields_but_never_accepts_new_fields_even_null() {
    let hash = format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-spec/9\n{TASK_9}"))
    );
    let old = blueprint::ReceiptSchema::identify(&hash).expect("原版 /9 摘要必须保留登记");
    assert_ne!(old, blueprint::ReceiptSchema::Current);
    let legacy = book();
    let parsed = blueprint::parse_receipt(&legacy.to_string(), old).expect("旧版跨关配置必须可读");
    assert!(
        parsed
            .game(Uuid::from_u128(1), Uuid::from_u128(2))
            .unwrap()
            .start(Uuid::from_u128(3))
            .is_ok()
    );
    for field in ["questKills", "questLetters", "questXp"] {
        for data in [json!(1), Value::Null] {
            let mut value = legacy.clone();
            value["parameters"][field] = data.clone();
            assert!(
                blueprint::parse_receipt(&value.to_string(), old).is_err(),
                "旧版顶层不得携带 {field}"
            );
            let mut value = legacy.clone();
            value["chapters"][0]["parameters"][field] = data;
            assert!(
                blueprint::parse_receipt(&value.to_string(), old).is_err(),
                "旧版子关不得携带 {field}"
            );
        }
    }
}

#[test]
fn score_limit_bounds_distinct_quest_kills() {
    // 两名守卫可被正常生成，但单局先达到一分即结束，不能承诺两个击倒。
    let mut value = level(6, json!({"winScore":1, "questKills":1, "questXp":10}));
    accepts(&value);
    value["parameters"]["questKills"] = json!(2);
    rejects(&value);
}

#[test]
fn direct_rule_tampering_cannot_bypass_start_validation() {
    let value = level(6, json!({"winScore":1, "questKills":1, "questXp":10}));
    let spec = blueprint::parse(&value.to_string()).unwrap();
    let mut game = spec.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
    assert!(
        game.clone().start(Uuid::from_u128(3)).is_ok(),
        "原始委托应能启动"
    );
    let Rules::Story(story) = &mut game.rules else {
        panic!("委托必须绑定故事规则")
    };
    story.quest.as_mut().expect("应有委托").kills = 2;
    assert!(
        game.start(Uuid::from_u128(3)).is_err(),
        "直接篡改后的不可能目标必须在启动时拒绝"
    );
}

#[test]
fn legacy_duel_and_exploration_are_not_guard_defeats() {
    for genre in [4, 15] {
        let value = level(genre, json!({"questKills":1, "questXp":10}));
        rejects(&value);
    }
    // 实际启用同场守卫后才有可计入的击倒身份。
    accepts(&level(
        4,
        json!({"guardCount":1, "questKills":1, "questXp":10}),
    ));
}
