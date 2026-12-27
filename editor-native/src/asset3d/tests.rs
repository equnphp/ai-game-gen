use super::*;
use serde_json::{Value, json};

pub(super) fn model() -> Value {
    json!({"name":"Anchor","parts":[
        ["box","23499a",0,0,0,70,15,40,"metal",0,18,0],
        ["ring","ff8020",0,20,0,45,45,45,"glow",0,0,0],
        ["diamond","37ccef",0,24,0,20,30,29,"glow",0,0,-3]],
        "fx":[["roll",1,1],["light",1,2],["bob",2,2],["sparks",2,2]]})
}

#[test]
fn model_loop_reopens() {
    let m = compile(&model().to_string()).unwrap();
    let saved = Model::reopen(&m.glb).unwrap();
    assert_eq!(m.hash(), saved.hash());
    assert_eq!(m.metadata().unwrap()["hasAnimation"], true);
    assert_eq!(
        (m.lights(), m.emitters(), m.parts(), m.tracks()),
        (1, 1, 3, 2)
    );
    let render = |t| saved.preview(108, t, 0.43).unwrap();
    assert_eq!(render(0.), render(2.));
    assert_ne!(render(0.), render(0.41));
    let mut broken = m.glb;
    *broken.last_mut().unwrap() ^= 1;
    assert!(Model::reopen(&broken).is_err());
    for length in 0..30 {
        assert!(Model::reopen(&broken[..length]).is_err());
    }
}

#[test]
fn all_shapes_have_outward_faces() {
    let mut v = model();
    for shape in ["box", "ball", "ring", "drum", "cone", "diamond"] {
        v["parts"][0][0] = json!(shape);
        let m = compile(&v.to_string()).unwrap();
        assert!(m.triangles > 100);
        assert_eq!(m.glb, Model::reopen(&m.glb).unwrap().glb);
    }
}
#[test]
fn refuses_invalid_or_unbounded_data() {
    for fx in [
        json!([["sparks", 9, 2]]),
        json!([["mist", 0, 0]]),
        json!([["bob", 0, 1], ["roll", 0, 1]]),
        json!([["light", 1, 2], ["light", 1, 3]]),
        json!([["script", 1, 2]]),
    ] {
        let mut v = model();
        v["fx"] = fx;
        assert!(compile(&v.to_string()).is_err());
    }
    for (field, value) in [
        (0, json!("bad")),
        (1, json!("+ffeef")),
        (2, json!(1100)),
        (6, json!(-20)),
        (9, json!(400)),
    ] {
        let mut v = model();
        v["parts"][0][field] = value;
        assert!(compile(&v.to_string()).is_err());
    }
    let mut v = model();
    v["path"] = json!("../x");
    assert!(compile(&v.to_string()).is_err());
}
#[test]
fn effects_act_on_real_pixels() {
    let mut v = model();
    let mut frames = vec![];
    for fx in [
        json!([]),
        json!([["light", 2, 4]]),
        json!([["mist", 2, 4]]),
        json!([["sparks", 2, 4]]),
    ] {
        v["fx"] = fx;
        let m = compile(&v.to_string()).unwrap();
        let frame = m.preview(162, 0.64, 0.54).unwrap();
        assert!(!frames.contains(&frame));
        frames.push(frame);
    }
}
#[test]
fn routes_are_explicit() {
    assert!(requested("模型：发光水晶"));
    assert!(requested("3D: amber"));
    assert!(!requested("create a 3D: game"));
    assert!(!requested("3D: "));
    assert!(TASK.len() < 820 && !TASK.contains('\n'));
    assert_eq!(schema_hash().len(), 71);
}

#[test]
fn bounds_are_checked_before_f32_conversion() {
    let mut v = model();
    v["parts"][0][5] = json!(500.000001);
    assert_eq!(compile(&v.to_string()).unwrap_err(), "MODEL_TRANSFORM");
    v["parts"][0][5] = json!(1.999999999);
    assert_eq!(compile(&v.to_string()).unwrap_err(), "MODEL_TRANSFORM");
    let raw = model().to_string().replacen("{", "{\"name\":\"D\",", 1);
    assert_eq!(compile(&raw).unwrap_err(), "MODEL_FORMAT");
    let mut bad = model();
    bad["name"] = json!("a\u{05b0}");
    assert_eq!(compile(&bad.to_string()).unwrap_err(), "MODEL_NAME");
}

#[test]
fn verified_glb_needs_real_identity() {
    let m = compile(&model().to_string()).unwrap();
    let digest = m.hash();
    let n = Model::from_verified_bytes(&m.glb, &digest).unwrap();
    assert_eq!(n.hash(), digest);
    let mut broken = m.glb;
    *broken.last_mut().unwrap() ^= 1;
    assert_eq!(
        Model::from_verified_bytes(&broken, &digest).unwrap_err(),
        "MODEL_CONTENT_MISMATCH"
    );
}

#[test]
fn model_pair_binding_matches_companion() {
    // 由配对端针对同一版指令、Schema 及用户原文计算的固定向量。
    let actual = format!("3D: crystal。{TASK}");
    assert_eq!(
        grant_hash(&actual),
        "sha256:588e6bb0143a41485ae91e6096fb1e1889112a61eed0ecce0fc01d1976fe20c6"
    );
    assert_ne!(grant_hash(&actual), grant_hash(&(actual + " ")));
}
