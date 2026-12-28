//! 靶场提案到 scene3d 文档体的纯函数转换。
//! 输入已通过 `opencode_session::android_fps::validate`，本模块不做 IO、不读工程或外部输入，
//! 只按 native/engine3d/scene3d.schema.json 组装几何，规则体（fps_rules）与场景体分开返回。
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

// scene3d 固定常量：tickRate 由 Schema 锁定为 60，重力和移速取常规玩法值。
const TICK_RATE: i64 = 60;
const MOVE_SPEED: f64 = 3.0;
const GRAVITY_Y: f64 = -9.81;
// 地板与四围边统一厚度 0.2m；围边外侧高 4m；地板顶面即 y=0。
const SLAB: f64 = 0.2;
const WALL_HEIGHT: f64 = 4.0;
// 角色包络与 android_fps 校验常量保持一致：脚下 y=0，height 1.8，radius 0.35。
const PLAYER_HEIGHT: f64 = 1.8;
const PLAYER_RADIUS: f64 = 0.35;
// 提案字段缺失时的保守错误码。输入已过校验，正常路径不应触达，仅防御性兜底。
const SHAPE: &str = "RANGE_CONVERT_SHAPE";

// 新版战斗字段必须完整闭合，旧版规则保持原来的五字段。
// 版本与战斗枚举只在对话校验入口判定一次；这里保留采用流程使用的形状错误码。
pub(crate) fn rules_version(proposal: &Value) -> Result<u32, String> {
    crate::opencode_session::android_fps::rules_version(proposal).map_err(|_| SHAPE.to_string())
}

// 对象 ID：SHA256(seed 字节 + 固定角色标识 + index) 前 16 字节，经
// uuid::Builder::from_random_bytes 装配为稳定 UUID v4。同 seed、同角色、同序号必得同一 ID。
pub(crate) fn object_id(seed: &Uuid, role: &str, index: usize) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(role.as_bytes());
    hasher.update((index as u64).to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

// 提案数值字段的防御性读取；缺失或类型不符时返回形状错误，不做隐式默认。
fn number(container: &Value, key: &str) -> Result<f64, String> {
    container
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| SHAPE.to_string())
}

// 变换体。朝向只记规则：这里一律写单位四元数，不写入 yaw。
fn transform(x: f64, y: f64, z: f64) -> Value {
    json!({"translation":[x,y,z],"rotation":[0.0,0.0,0.0,1.0],"scale":[1.0,1.0,1.0]})
}

// 静态盒体对象。size 必须是完整边长（非半边）。
fn static_box(id: &Uuid, name: &str, at: [f64; 3], size: [f64; 3]) -> Value {
    json!({
        "id": id.to_string(),
        "name": name,
        "kind": "static",
        "transform": transform(at[0], at[1], at[2]),
        "collider": {"shape": "box", "size": size},
    })
}

/// 把已校验的靶场提案转换为 (scene3d body, fps_rules body)。
/// 两个返回值都是文档 body，不含 document 外壳；场景体的 fps_rules 由调用方另行挂载。
/// 生成顺序固定：地板、四围边、掩体、角色、目标立方体。
pub(crate) fn convert(
    proposal: &Value,
    scene_id: &str,
    seed: Uuid,
) -> Result<(Value, Value), String> {
    let version = rules_version(proposal)?;
    // 场景名直接取自提案 name；出生坐标与朝向取自 spawn。
    let name = proposal
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| SHAPE.to_string())?;
    let arena = proposal.get("arena").ok_or_else(|| SHAPE.to_string())?;
    let width = number(arena, "widthM")?;
    let depth = number(arena, "depthM")?;
    let (hw, hd) = (width / 2.0, depth / 2.0);
    let spawn = proposal.get("spawn").ok_or_else(|| SHAPE.to_string())?;
    let spawn_x = number(spawn, "xM")?;
    let spawn_z = number(spawn, "zM")?;
    let yaw = spawn
        .get("yawCdeg")
        .and_then(Value::as_i64)
        .ok_or_else(|| SHAPE.to_string())?;

    let mut objects = Vec::new();

    // 1) 地板：厚 SLAB，顶面 y=0，故中心 y=-SLAB/2。
    objects.push(static_box(
        &object_id(&seed, "floor", 0),
        "地板",
        [0.0, -SLAB / 2.0, 0.0],
        [width, SLAB, depth],
    ));

    // 2) 四围边在场外侧：厚 0.2m、高 4m，底 y=0、顶 y=4。
    //    x 向围边沿 z 加长 2*SLAB，正好盖住四角缺口。
    objects.push(static_box(
        &object_id(&seed, "wall", 0),
        "围墙x-",
        [-(hw + SLAB / 2.0), WALL_HEIGHT / 2.0, 0.0],
        [SLAB, WALL_HEIGHT, depth + 2.0 * SLAB],
    ));
    objects.push(static_box(
        &object_id(&seed, "wall", 1),
        "围墙x+",
        [hw + SLAB / 2.0, WALL_HEIGHT / 2.0, 0.0],
        [SLAB, WALL_HEIGHT, depth + 2.0 * SLAB],
    ));
    objects.push(static_box(
        &object_id(&seed, "wall", 2),
        "围墙z-",
        [0.0, WALL_HEIGHT / 2.0, -(hd + SLAB / 2.0)],
        [width + 2.0 * SLAB, WALL_HEIGHT, SLAB],
    ));
    objects.push(static_box(
        &object_id(&seed, "wall", 3),
        "围墙z+",
        [0.0, WALL_HEIGHT / 2.0, hd + SLAB / 2.0],
        [width + 2.0 * SLAB, WALL_HEIGHT, SLAB],
    ));

    // 3) 掩体：底面贴地（中心 y=height/2），collider.size 记完整边长。
    let cover = arena
        .get("cover")
        .and_then(Value::as_array)
        .ok_or_else(|| SHAPE.to_string())?;
    for (index, item) in cover.iter().enumerate() {
        let (x, z) = (number(item, "xM")?, number(item, "zM")?);
        let h = number(item, "heightM")?;
        let w = number(item, "widthM")?;
        let d = number(item, "depthM")?;
        objects.push(static_box(
            &object_id(&seed, "cover", index),
            &format!("掩体{index}"),
            [x, h / 2.0, z],
            [w, h, d],
        ));
    }

    // 4) 角色：脚下 y=0，包络 height 1.8 / radius 0.35。
    let player_id = object_id(&seed, "player", 0);
    objects.push(json!({
        "id": player_id.to_string(),
        "name": "玩家",
        "kind": "character",
        "transform": transform(spawn_x, 0.0, spawn_z),
        "character": {"height": PLAYER_HEIGHT, "radius": PLAYER_RADIUS},
    }));

    // 5) 目标静态立方体：中心 y=centerYM，边长为 2*halfExtentM 的完整边长。
    let targets = proposal
        .get("targets")
        .and_then(Value::as_array)
        .ok_or_else(|| SHAPE.to_string())?;
    let mut target_ids = Vec::with_capacity(targets.len());
    for (index, item) in targets.iter().enumerate() {
        let (x, z) = (number(item, "xM")?, number(item, "zM")?);
        let center_y = number(item, "centerYM")?;
        let half = number(item, "halfExtentM")?;
        let id = object_id(&seed, "target", index);
        target_ids.push(id.to_string());
        objects.push(static_box(
            &id,
            &format!("靶{index}"),
            [x, center_y, z],
            [2.0 * half, 2.0 * half, 2.0 * half],
        ));
    }

    // 场景体严格贴合 scene3d.schema.json 的七个必填字段，不夹带规则字段。
    let scene = json!({
        "format": "gg-scene3d/1",
        "name": name,
        "tickRate": TICK_RATE,
        "gravity": [0.0, GRAVITY_Y, 0.0],
        "moveSpeed": MOVE_SPEED,
        "resources": [],
        "objects": objects,
    });

    // 规则与场景分开存储；旧版保持原字节语义，第三版必须完整保存双点任务。
    let mut rules = json!({
        "sceneDocumentId": scene_id,
        "playerObjectId": player_id.to_string(),
        "targetObjectIds": target_ids,
        "goal": "hit_all_targets",
        "yawCdeg": yaw,
    });
    if version >= 2 {
        rules["combat"] = proposal["combat"].clone();
    }
    if version == 3 {
        rules["goal"] = proposal["goal"].clone();
        rules["objective"] = proposal["objective"].clone();
    }
    Ok((scene, rules))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // 与 android_fps 校验样例同构的最小提案，额外带一个掩体覆盖掩体分支。
    fn proposal() -> Value {
        json!({
            "format": "gg-scene3d-target-range-proposal/1", "name": "晨光",
            "arena": {"widthM": 8, "depthM": 12, "cover": [
                {"xM": -2, "zM": 0, "widthM": 2, "depthM": 1, "heightM": 1.5}]},
            "spawn": {"xM": 0, "zM": 4, "yawCdeg": -9000},
            "targets": [
                {"xM": -2, "zM": -3, "centerYM": 1.4, "halfExtentM": 0.5},
                {"xM": 2, "zM": -3, "centerYM": 1.6, "halfExtentM": 0.4}],
            "goal": "hit_all_targets"
        })
    }

    fn uuid_v4(text: &str) -> Uuid {
        let id = Uuid::parse_str(text).expect("对象 ID 必须是合法 UUID");
        assert_eq!(id.get_version_num(), 4, "对象 ID 必须是 v4");
        id
    }

    fn approx(actual: &Value, expected: [f64; 3]) {
        let got: Vec<f64> = actual
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        for (g, e) in got.iter().zip(expected) {
            assert!((g - e).abs() < 1e-9, "{g} != {e}");
        }
    }

    #[test]
    fn ids_stable_across_calls_and_seeds() {
        let seed = Uuid::nil();
        let (a, ra) = convert(&proposal(), "doc-1", seed).unwrap();
        let (b, rb) = convert(&proposal(), "doc-1", seed).unwrap();
        // 同 seed 两次转换完全一致，包括全部对象 ID 与规则体。
        assert_eq!(a, b);
        assert_eq!(ra, rb);
        // 换 seed 只变 ID，几何不变。
        let (c, _) = convert(&proposal(), "doc-1", Uuid::new_v4()).unwrap();
        assert_ne!(a["objects"][0]["id"], c["objects"][0]["id"]);
        assert_eq!(a["objects"][0]["collider"], c["objects"][0]["collider"]);
        assert_eq!(
            a["objects"].as_array().unwrap().len(),
            c["objects"].as_array().unwrap().len()
        );
        // 规则体里的玩家与靶 ID 必须能在场景体对象中找到，且同为稳定 UUID v4。
        let objs = a["objects"].as_array().unwrap();
        let player_text = ra["playerObjectId"].as_str().unwrap();
        assert!(objs.iter().any(|o| o["id"] == json!(player_text)));
        for text in ra["targetObjectIds"].as_array().unwrap() {
            assert!(objs.iter().any(|o| &o["id"] == text));
        }
        uuid_v4(player_text);
        // 全部对象 ID 互不相同。
        let ids: HashSet<&str> = objs.iter().map(|o| o["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), objs.len());
    }

    #[test]
    fn body_dimensions_and_layout() {
        let seed = Uuid::nil();
        let (scene, rules) = convert(&proposal(), "doc-9", seed).unwrap();
        // 场景体字段集与 Schema 必填七字段一致，不夹带 fps_rules。
        let mut scene_keys: Vec<&str> = scene
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        scene_keys.sort_unstable();
        assert_eq!(
            scene_keys,
            [
                "format",
                "gravity",
                "moveSpeed",
                "name",
                "objects",
                "resources",
                "tickRate"
            ]
        );
        assert_eq!(scene["format"], "gg-scene3d/1");
        assert_eq!(scene["name"], "晨光");
        assert_eq!(scene["tickRate"], 60);
        assert_eq!(scene["objects"].as_array().unwrap().len(), 9);

        let objs = scene["objects"].as_array().unwrap();
        // 地板顶面 y=0：厚 0.2、中心 y=-0.1，完整边长 8x12。
        assert_eq!(objs[0]["name"], "地板");
        approx(&objs[0]["transform"]["translation"], [0.0, -0.1, 0.0]);
        approx(&objs[0]["collider"]["size"], [8.0, 0.2, 12.0]);
        // 四围边外侧厚 0.2、高 4：内壁贴住场地边界，中心 y=2。
        assert_eq!(objs[1]["name"], "围墙x-");
        approx(&objs[1]["transform"]["translation"], [-4.1, 2.0, 0.0]);
        approx(&objs[1]["collider"]["size"], [0.2, 4.0, 12.4]);
        approx(&objs[2]["transform"]["translation"], [4.1, 2.0, 0.0]);
        approx(&objs[2]["collider"]["size"], [0.2, 4.0, 12.4]);
        approx(&objs[3]["transform"]["translation"], [0.0, 2.0, -6.1]);
        approx(&objs[3]["collider"]["size"], [8.4, 4.0, 0.2]);
        approx(&objs[4]["transform"]["translation"], [0.0, 2.0, 6.1]);
        approx(&objs[4]["collider"]["size"], [8.4, 4.0, 0.2]);
        // 掩体贴地：中心 y=1.5/2，size 记完整边长。
        approx(&objs[5]["transform"]["translation"], [-2.0, 0.75, 0.0]);
        approx(&objs[5]["collider"]["size"], [2.0, 1.5, 1.0]);
        // 角色：脚下 y=0，包络 1.8/0.35。
        assert_eq!(objs[6]["kind"], "character");
        approx(&objs[6]["transform"]["translation"], [0.0, 0.0, 4.0]);
        assert_eq!(objs[6]["character"], json!({"height": 1.8, "radius": 0.35}));
        // 目标静态立方体：size 是完整边长 2*halfExtent，中心 y=centerYM。
        assert_eq!(objs[7]["kind"], "static");
        approx(&objs[7]["transform"]["translation"], [-2.0, 1.4, -3.0]);
        approx(&objs[7]["collider"]["size"], [1.0, 1.0, 1.0]);
        approx(&objs[8]["collider"]["size"], [0.8, 0.8, 0.8]);
        approx(&objs[8]["transform"]["translation"], [2.0, 1.6, -3.0]);
        // 朝向只记规则：所有 transform 都用单位四元数，不写 yaw。
        for o in objs {
            assert_eq!(o["transform"]["rotation"], json!([0.0, 0.0, 0.0, 1.0]));
        }

        // 规则体恰五字段，goal 固定，yawCdeg 原样透传。
        let mut rule_keys: Vec<&str> = rules
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        rule_keys.sort_unstable();
        assert_eq!(
            rule_keys,
            [
                "goal",
                "playerObjectId",
                "sceneDocumentId",
                "targetObjectIds",
                "yawCdeg"
            ]
        );
        assert_eq!(rules["goal"], "hit_all_targets");
        assert_eq!(rules["sceneDocumentId"], "doc-9");
        assert_eq!(rules["yawCdeg"], -9000);
        assert_eq!(rules["targetObjectIds"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn rejects_missing_fields_without_defaults() {
        let seed = Uuid::nil();
        let mut p = proposal();
        p.as_object_mut().unwrap().remove("name");
        assert!(convert(&p, "d", seed).is_err());
        let mut p = proposal();
        p.as_object_mut().unwrap().remove("spawn");
        assert!(convert(&p, "d", seed).is_err());
        let mut p = proposal();
        p["spawn"] = json!({"xM": 0, "zM": 4});
        assert!(convert(&p, "d", seed).is_err());
    }

    #[test]
    fn v2_preserves_combat_and_v1_rules_remain_unchanged() {
        let old = proposal();
        let mut new = old.clone();
        new["format"] = json!("gg-scene3d-target-range-proposal/2");
        new["combat"] = json!({
            "mode":"combat", "weapon":"rail", "recoil":"strong",
            "enemy":{"outfit":"urban", "goggles":"smoke", "armor":"black"},
            "ballistics":"projectile", "hitReaction":"regional"
        });
        let (scene1, rules1) = convert(&old, "doc", Uuid::nil()).unwrap();
        let (scene2, mut rules2) = convert(&new, "doc", Uuid::nil()).unwrap();
        assert_eq!(rules_version(&old).unwrap(), 1);
        assert_eq!(rules_version(&new).unwrap(), 2);
        assert_eq!(scene1, scene2);
        assert_eq!(rules2["combat"], new["combat"]);
        assert_eq!(rules2.as_object().unwrap().len(), 6);
        rules2.as_object_mut().unwrap().remove("combat");
        assert_eq!(rules1, rules2);
    }

    #[test]
    fn v3_keeps_both_defuse_and_combat_settings() {
        let mut p = proposal();
        p["format"] = json!("gg-scene3d-target-range-proposal/3");
        p["goal"] = json!("defuse");
        p["combat"] = json!({
            "mode":"combat", "weapon":"pulse", "recoil":"standard",
            "enemy":{"outfit":"desert", "goggles":"smoke", "armor":"black"},
            "ballistics":"projectile", "hitReaction":"regional"
        });
        p["objective"] = json!({"sites":[[-3,2],[3,2]],"plan":"flank","theme":"sandstone",
            "fuseSeconds":60,"roundsToWin":1});
        let (scene, rules) = convert(&p, "doc", Uuid::nil()).unwrap();
        assert_eq!(rules_version(&p).unwrap(), 3);
        assert_eq!(rules.as_object().unwrap().len(), 7);
        for key in ["objective", "combat", "goal"] {
            assert_eq!(rules[key], p[key]);
            assert!(scene.get(key).is_none());
        }
        p.as_object_mut().unwrap().remove("objective");
        assert!(convert(&p, "doc", Uuid::nil()).is_err());
    }

    #[test]
    fn combat_is_required_closed_and_typed() {
        let mut v2 = proposal();
        v2["format"] = json!("gg-scene3d-target-range-proposal/2");
        assert!(convert(&v2, "doc", Uuid::nil()).is_err());
        v2["combat"] = json!({
            "mode":"range", "weapon":"mp5", "recoil":"light",
            "enemy":{"outfit":"woodland", "goggles":"amber", "armor":"olive"},
            "ballistics":"projectile", "hitReaction":"regional"
        });
        assert!(convert(&v2, "doc", Uuid::nil()).is_ok());
        for path in ["mode", "weapon", "recoil", "ballistics", "hitReaction"] {
            let mut bad = v2.clone();
            bad["combat"][path] = json!("invalid");
            assert!(convert(&bad, "doc", Uuid::nil()).is_err());
        }
        for path in ["outfit", "goggles", "armor"] {
            let mut bad = v2.clone();
            bad["combat"]["enemy"][path] = json!(false);
            assert!(convert(&bad, "doc", Uuid::nil()).is_err());
        }
        let mut bad = v2.clone();
        bad["combat"]["enemy"]["extra"] = json!(1);
        assert!(convert(&bad, "doc", Uuid::nil()).is_err());
        let mut bad = v2.clone();
        bad["combat"]["extra"] = json!(1);
        assert!(convert(&bad, "doc", Uuid::nil()).is_err());
        let mut bad = v2.clone();
        bad["format"] = json!("gg-scene3d-target-range-proposal/1");
        assert!(convert(&bad, "doc", Uuid::nil()).is_err());
    }
}
