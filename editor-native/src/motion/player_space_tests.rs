use super::gate_tests::{body, load, named_id, sample};
use super::player_space::validate;
use super::*;

// 所有负例仅修改内存副本，保留 Core 固定快照原回执。
fn fixed(source: &Value) -> (String, Value) {
    let entry = load(source).unwrap().entry;
    let document = body(source).clone();
    assert!(validate(&entry, &document).is_ok());
    (entry, document)
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn real_ab_gate_and_transfer_bodies_are_valid() {
    let versions = sample("GG_MOTION_SAMPLES=");
    let versions = versions.as_array().unwrap();
    assert_eq!(versions.len(), 2);
    for source in versions {
        fixed(source);
    }
    fixed(&sample("GG_MOTION_GATE="));
    fixed(&sample("GG_MOTION_TRANSFER="));
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn document_and_subobjects_must_have_unique_ids() {
    let source = sample("GG_MOTION_GATE=");
    let (entry, original) = fixed(&source);
    let actor = named_id(&original, "actors", "小角色");
    let sensor = named_id(&original, "shapes", "开门感应");
    let mut duplicate = original.clone();
    duplicate["shapes"][&actor] = original["shapes"][&sensor].clone();
    assert!(
        validate(&entry, &duplicate).is_err(),
        "不同对象表不得复用同一 ID"
    );
    let mut document_id = original.clone();
    document_id["shapes"][&entry] = original["shapes"][&sensor].clone();
    assert!(
        validate(&entry, &document_id).is_err(),
        "子对象不得使用文档 ID"
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn invalid_responses_and_missing_references_are_rejected() {
    let source = sample("GG_MOTION_GATE=");
    let (entry, original) = fixed(&source);
    let actor = named_id(&original, "actors", "小角色");
    let gate = named_id(&original, "shapes", "闭合门");
    let flow = named_id(&original, "flows", "开门");
    let absent = Uuid::new_v4().to_string();
    assert!(
        !original["actors"]
            .as_object()
            .unwrap()
            .contains_key(&absent)
    );
    assert!(
        !original["shapes"]
            .as_object()
            .unwrap()
            .contains_key(&absent)
    );
    let mut bad = original.clone();
    bad["shapes"][&gate]["responses"][&actor] = json!("trigger");
    assert!(validate(&entry, &bad).is_err(), "门不能使用触发器响应");
    let mut bad = original.clone();
    bad["flows"][&flow]["sourceId"] = json!(absent);
    assert!(validate(&entry, &bad).is_err(), "流程来源必须存在");
    let mut bad = original.clone();
    bad["shapes"][&gate]["responses"][&absent] = json!("block");
    assert!(validate(&entry, &bad).is_err(), "角色响应不能引用未知角色");
    let mut bad = original.clone();
    bad["flows"][&flow]["action"]["gateId"] = json!(absent);
    assert!(validate(&entry, &bad).is_err(), "开门动作不能引用未知门");
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn contradictory_gate_and_terminal_flows_are_rejected() {
    let source = sample("GG_MOTION_GATE=");
    let (entry, original) = fixed(&source);
    let flow = named_id(&original, "flows", "开门");
    let extra = Uuid::new_v4().to_string();
    assert!(!original["flows"].as_object().unwrap().contains_key(&extra));
    let mut bad = original.clone();
    let mut inverse = original["flows"][&flow].clone();
    inverse["action"]["open"] = json!(false);
    bad["flows"][&extra] = inverse;
    assert!(
        validate(&entry, &bad).is_err(),
        "同一事件不能对同一门写入相反状态"
    );

    let source = sample("GG_MOTION_TRANSFER=");
    let (entry, original) = fixed(&source);
    let flow = named_id(&original, "flows", "进入目标区");
    let extra = Uuid::new_v4().to_string();
    assert!(!original["flows"].as_object().unwrap().contains_key(&extra));
    let mut bad = original.clone();
    let mut conflict = original["flows"][&flow].clone();
    conflict["action"] = json!({"type": "complete"});
    bad["flows"][&extra] = conflict;
    assert!(
        validate(&entry, &bad).is_err(),
        "同一事件不能同时传送和完成"
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn transfer_requires_existing_arrival_in_another_zone() {
    let source = sample("GG_MOTION_TRANSFER=");
    let (entry, original) = fixed(&source);
    let arrival = named_id(&original, "anchors", "传送落点");
    let flow = named_id(&original, "flows", "进入目标区");
    let actor = named_id(&original, "actors", "小角色");
    let absent = Uuid::new_v4().to_string();
    assert!(
        !original["anchors"]
            .as_object()
            .unwrap()
            .contains_key(&absent)
    );
    let mut same_zone = original.clone();
    same_zone["anchors"][&arrival]["zoneId"] = original["entryZoneId"].clone();
    assert!(
        validate(&entry, &same_zone).is_err(),
        "传送落点必须在另一独立区域"
    );
    let mut wrong_role = original.clone();
    wrong_role["anchors"][&arrival]["role"] = json!("checkpoint");
    assert!(
        validate(&entry, &wrong_role).is_err(),
        "传送目标必须是 arrival 锚点"
    );
    let mut missing = original.clone();
    missing["flows"][&flow]["action"]["arrivalId"] = json!(absent);
    assert!(
        validate(&entry, &missing).is_err(),
        "传送不能引用不存在的锚点"
    );
    let mut bad_spawn = original.clone();
    bad_spawn["actors"][&actor]["spawnId"] = json!(arrival);
    assert!(
        validate(&entry, &bad_spawn).is_err(),
        "角色出生锚点不能指向异区 arrival"
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn closed_schema_rejects_unknown_fields_at_each_level() {
    let source = sample("GG_MOTION_GATE=");
    let (entry, original) = fixed(&source);
    let gate = named_id(&original, "shapes", "闭合门");
    let flow = named_id(&original, "flows", "开门");
    let mut bad = original.clone();
    bad["unexpected"] = json!(true);
    assert!(validate(&entry, &bad).is_err());
    let mut bad = original.clone();
    bad["shapes"][&gate]["unexpected"] = json!(true);
    assert!(validate(&entry, &bad).is_err());
    let mut bad = original.clone();
    bad["flows"][&flow]["action"]["unexpected"] = json!(true);
    assert!(validate(&entry, &bad).is_err());
}
