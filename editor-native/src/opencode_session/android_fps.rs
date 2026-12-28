//! Android 整关测试只接收靶场数据。校验通过仅说明候选可复核，不能据此提交工程或启动试玩。
use crate::core_host::wire;
use serde_json::Value;
use std::collections::HashSet;

const INVALID: &str = "FPS_SCHEMA_INVALID";
// 首个基础体样例的保守站立包络，网格和射线不替代运行时物理。
const RADIUS: f64 = 0.35;
const HEIGHT: f64 = 1.8;
const EYE: f64 = 1.6;
const STEP: f64 = 0.5;

type Point = [f64; 3];

struct Block {
    center: Point,
    half: Point,
}

impl Block {
    fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|k| (self.center[k] - other.center[k]).abs() < self.half[k] + other.half[k])
    }

    fn blocks_player(&self, eye: Point) -> bool {
        self.center[1] - self.half[1] < HEIGHT
            && [0, 2]
                .into_iter()
                .all(|k| (self.center[k] - eye[k]).abs() < self.half[k] + RADIUS)
    }

    // 眼睛到靶心的有限线段必须在同一参数处同时进入三个轴的区间。
    fn occludes(&self, eye: Point, target: Point) -> bool {
        let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
        for k in 0..3 {
            let delta = target[k] - eye[k];
            let offset = self.center[k] - eye[k];
            if delta == 0.0 {
                if offset.abs() > self.half[k] {
                    return false;
                }
            } else {
                let a = (offset - self.half[k]) / delta;
                let b = (offset + self.half[k]) / delta;
                enter = enter.max(a.min(b));
                exit = exit.min(a.max(b));
                if enter > exit {
                    return false;
                }
            }
        }
        true
    }
}

fn shape(value: &Value, keys: &[&str]) -> Result<(), String> {
    wire::shape(value, keys).map_err(|_| INVALID.into())
}

fn number(v: &Value, low: f64, high: f64) -> Result<f64, String> {
    v.as_f64()
        .filter(|x| (low..=high).contains(x))
        .ok_or_else(|| INVALID.into())
}

fn position(v: &Value, y: f64) -> Result<Point, String> {
    Ok([
        number(&v["xM"], -24., 24.)?,
        y,
        number(&v["zM"], -24., 24.)?,
    ])
}

// 提案版本只由格式与战斗参数决定：旧版不带 combat，新版必须带完整闭合的六项。
// 该函数是版本与枚举的唯一判定处，安卓采用流程与对话校验共用。
pub(crate) fn rules_version(proposal: &Value) -> Result<u32, String> {
    let invalid = || INVALID.to_string();
    match proposal.get("format").and_then(Value::as_str) {
        Some("gg-scene3d-target-range-proposal/1") if proposal.get("combat").is_none() => Ok(1),
        Some("gg-scene3d-target-range-proposal/2") => {
            let combat = proposal.get("combat").and_then(Value::as_object).ok_or_else(invalid)?;
            let enemy = combat.get("enemy").and_then(Value::as_object).ok_or_else(invalid)?;
            let allowed = |obj: &serde_json::Map<String, Value>, key: &str, choices: &[&str]| {
                obj.get(key).and_then(Value::as_str).is_some_and(|s| choices.contains(&s))
            };
            if combat.len() != 6
                || enemy.len() != 3
                || !allowed(combat, "mode", &["combat", "range"])
                || !allowed(combat, "weapon", &["mp5", "pulse", "rail"])
                || !allowed(combat, "recoil", &["standard", "strong", "light"])
                || !allowed(combat, "ballistics", &["projectile"])
                || !allowed(combat, "hitReaction", &["regional"])
                || !allowed(enemy, "outfit", &["woodland", "desert", "urban"])
                || !allowed(enemy, "goggles", &["amber", "smoke"])
                || !allowed(enemy, "armor", &["olive", "sand", "black"])
            {
                return Err(invalid());
            }
            Ok(2)
        }
        _ => Err(invalid()),
    }
}

pub(crate) fn validate(raw: &str) -> Result<Value, String> {
    let v = wire::parse(raw.as_bytes(), 65536).map_err(|_| "FPS_JSON_INVALID")?;
    let version = rules_version(&v)?;
    let mut root = vec!["format", "name", "arena", "spawn", "targets", "goal"];
    if version == 2 {
        root.push("combat");
    }
    shape(&v, &root)?;
    let format = if version == 2 {
        "gg-scene3d-target-range-proposal/2"
    } else {
        "gg-scene3d-target-range-proposal/1"
    };
    if v["format"] != format
        || v["goal"] != "hit_all_targets"
        || !v["name"].as_str().is_some_and(|n| {
            !n.trim().is_empty() && n.chars().count() <= 80 && !n.chars().any(char::is_control)
        })
    {
        return Err(INVALID.into());
    }
    let arena = &v["arena"];
    shape(arena, &["widthM", "depthM", "cover"])?;
    let hw = number(&arena["widthM"], 8., 48.)? / 2.;
    let hd = number(&arena["depthM"], 8., 48.)? / 2.;
    let inside = |p: Point| p[0].abs() + RADIUS <= hw && p[2].abs() + RADIUS <= hd;
    let spawn = &v["spawn"];
    shape(spawn, &["xM", "zM", "yawCdeg"])?;
    let start = position(spawn, EYE)?;
    if !inside(start)
        || !spawn["yawCdeg"]
            .as_i64()
            .is_some_and(|y| (-18000..18000).contains(&y))
    {
        return Err("FPS_SPAWN".into());
    }
    let cover = arena["cover"]
        .as_array()
        .filter(|c| c.len() <= 16)
        .ok_or(INVALID)?;
    let targets = v["targets"]
        .as_array()
        .filter(|t| (2..=12).contains(&t.len()))
        .ok_or(INVALID)?;
    let mut blocks = Vec::with_capacity(cover.len() + targets.len());
    for item in cover {
        shape(item, &["xM", "zM", "widthM", "heightM", "depthM"])?;
        let y = number(&item["heightM"], 0.5, 4.)? / 2.;
        blocks.push(Block {
            center: position(item, y)?,
            half: [
                number(&item["widthM"], 0.5, 8.)? / 2.,
                y,
                number(&item["depthM"], 0.5, 8.)? / 2.,
            ],
        });
    }
    for t in targets {
        shape(t, &["xM", "zM", "centerYM", "halfExtentM"])?;
        blocks.push(Block {
            center: position(t, number(&t["centerYM"], 0.4, 3.)?)?,
            half: [number(&t["halfExtentM"], 0.2, 0.8)?; 3],
        });
    }
    for (i, b) in blocks.iter().enumerate() {
        if b.center[1] < b.half[1]
            || b.center[0].abs() + b.half[0] > hw
            || b.center[2].abs() + b.half[2] > hd
            || blocks[..i].iter().any(|o| b.overlaps(o))
        {
            return Err("FPS_GEOMETRY".into());
        }
        if b.blocks_player(start) {
            return Err("FPS_SPAWN_COLLISION".into());
        }
    }

    // 以真实出生点为网格原点。四向步长小于任何膨胀障碍的最小厚度，单步不能跨墙。
    // 只接受能给每个靶找到可达观察点的场地，窄于采样步长的通道可能被保守拒绝。
    let mut pending: Vec<_> = (cover.len()..blocks.len()).collect();
    let mut seen = HashSet::new();
    let mut stack = vec![(0_i32, 0_i32)];
    while let Some((x, z)) = stack.pop() {
        if !seen.insert((x, z)) {
            continue;
        }
        let eye = [
            start[0] + f64::from(x) * STEP,
            EYE,
            start[2] + f64::from(z) * STEP,
        ];
        if !inside(eye) || blocks.iter().any(|b| b.blocks_player(eye)) {
            continue;
        }
        pending.retain(|&index| {
            blocks
                .iter()
                .enumerate()
                .any(|(i, b)| i != index && b.occludes(eye, blocks[index].center))
        });
        if pending.is_empty() {
            return Ok(v);
        }
        stack.extend([(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)]);
    }
    Err("FPS_UNREACHABLE".into())
}

#[cfg(test)]
mod tests {
    use super::validate;
    use serde_json::{Value, json};

    fn range() -> Value {
        json!({
            "format": "gg-scene3d-target-range-proposal/1", "name": "晨光",
            "arena": {"widthM": 8, "depthM": 12, "cover": []},
            "spawn": {"xM": 0, "zM": 4, "yawCdeg": 0},
            "targets": [
                {"xM": -2, "zM": -3, "centerYM": 1.4, "halfExtentM": 0.5},
                {"xM": 2, "zM": -3, "centerYM": 1.6, "halfExtentM": 0.4}
            ],
            "goal": "hit_all_targets"
        })
    }

    #[test]
    fn strict_object_shapes() {
        let mut p = range();
        assert_eq!(validate(&p.to_string()).unwrap(), p);
        let duplicate = p
            .to_string()
            .replacen('{', r#"{"goal":"hit_all_targets","#, 1);
        assert!(validate(&duplicate).is_err());
        p["arena"].as_object_mut().unwrap().remove("cover");
        assert!(validate(&p.to_string()).is_err());
        let mut p = range();
        p["spawn"] = json!([0, 4, 0]);
        assert!(validate(&p.to_string()).is_err());
        p = range();
        p["targets"][0]["url"] = json!("test");
        assert!(validate(&p.to_string()).is_err());
    }

    #[test]
    fn check_body_geometry_and_limits() {
        let mut p = range();
        p["spawn"]["xM"] = json!(3.9);
        assert!(validate(&p.to_string()).is_err());
        p = range();
        p["targets"][0] = p["targets"][1].clone();
        assert!(validate(&p.to_string()).is_err());
        p = range();
        p["targets"][1]["centerYM"] = json!(0.4);
        p["targets"][1]["halfExtentM"] = json!(0.8);
        assert!(validate(&p.to_string()).is_err());
        p = range();
        p["spawn"]["yawCdeg"] = json!(18000);
        assert!(validate(&p.to_string()).is_err());
        p = range();
        p["arena"]["cover"] = json!([{"xM":0,"zM":4,"widthM":2,"depthM":2,"heightM":2}]);
        assert!(validate(&p.to_string()).is_err());
    }

    #[test]
    fn full_wall_blocks_but_low_wall_and_detour_work() {
        let mut p = range();
        // 墙横跨整座场地，两靶都在墙后。降低后能越过墙顶看到靶心。
        p["arena"]["cover"] = json!([{"xM":0,"zM":0,"widthM":8,"depthM":1,"heightM":3}]);
        assert_eq!(validate(&p.to_string()).unwrap_err(), "FPS_UNREACHABLE");
        p["arena"]["cover"][0]["heightM"] = json!(0.5);
        assert!(validate(&p.to_string()).is_ok());
        p["arena"]["cover"][0]["heightM"] = json!(3);
        p["arena"]["cover"][0]["widthM"] = json!(6);
        assert!(validate(&p.to_string()).is_ok());
    }

    #[test]
    fn distinct_editable_ranges_pass_geometry_and_reachability() {
        // 两种结构都使用用户可编辑的数据，不约束场地名称的语言或风格。
        let open = json!({
            "format": "gg-scene3d-target-range-proposal/1", "name": "Open deck",
            "arena": {"widthM": 18, "depthM": 22, "cover": []},
            "spawn": {"xM": 0, "zM": 8, "yawCdeg": 0},
            "targets": [
                {"xM": -4, "zM": -6, "centerYM": 1.4, "halfExtentM": 0.5},
                {"xM": 5, "zM": -5, "centerYM": 1.6, "halfExtentM": 0.4}
            ],
            "goal": "hit_all_targets"
        });
        let covered = json!({
            "format": "gg-scene3d-target-range-proposal/1", "name": "另一处场地",
            "arena": {"widthM": 20, "depthM": 18, "cover": [
                {"xM": 4, "zM": 3, "widthM": 2, "heightM": 2, "depthM": 1}
            ]},
            "spawn": {"xM": -6, "zM": 6, "yawCdeg": 4500},
            "targets": [
                {"xM": -5, "zM": -5, "centerYM": 1.4, "halfExtentM": 0.4},
                {"xM": -1, "zM": -6, "centerYM": 1.4, "halfExtentM": 0.4},
                {"xM": 3, "zM": -5, "centerYM": 1.4, "halfExtentM": 0.4},
                {"xM": 6, "zM": -2, "centerYM": 1.4, "halfExtentM": 0.4}
            ],
            "goal": "hit_all_targets"
        });
        assert_ne!(open["arena"]["widthM"], json!(24));
        assert_ne!(open["spawn"], covered["spawn"]);
        assert_eq!(open["arena"]["cover"].as_array().unwrap().len(), 0);
        assert_eq!(open["targets"].as_array().unwrap().len(), 2);
        assert_eq!(covered["arena"]["cover"].as_array().unwrap().len(), 1);
        assert_eq!(covered["targets"].as_array().unwrap().len(), 4);
        assert_eq!(validate(&open.to_string()).unwrap(), open);
        assert_eq!(validate(&covered.to_string()).unwrap(), covered);
    }

    fn combat() -> Value {
        json!({"mode":"combat","weapon":"mp5","recoil":"strong","ballistics":"projectile",
            "hitReaction":"regional","enemy":{"outfit":"urban","goggles":"smoke","armor":"black"}})
    }

    // 模型只能经对话给出这些参数；枚举、闭合和版本由校验入口守住，运行时不再猜测。
    #[test]
    fn combat_proposal_is_closed_typed_and_versioned() {
        let mut p = range();
        p["format"] = json!("gg-scene3d-target-range-proposal/2");
        p["combat"] = combat();
        assert_eq!(validate(&p.to_string()).unwrap(), p);
        let cases: [(&[&str], Value); 8] = [
            (&["combat", "weapon"], json!("ak47")),
            (&["combat", "recoil"], json!("heavy")),
            (&["combat", "mode"], json!("pvp")),
            (&["combat", "ballistics"], json!("hitscan")),
            (&["combat", "hitReaction"], json!("uniform")),
            (&["combat", "enemy", "outfit"], json!("navy")),
            (&["combat", "enemy", "goggles"], json!(true)),
            (&["combat", "enemy", "armor"], json!(3)),
        ];
        for (path, bad) in cases {
            let mut q = p.clone();
            let mut at = &mut q;
            for key in path {
                at = &mut at[*key];
            }
            *at = bad;
            assert_eq!(validate(&q.to_string()).unwrap_err(), "FPS_SCHEMA_INVALID");
        }
        let mut q = p.clone();
        q["combat"]["enemy"]["extra"] = json!(1);
        assert!(validate(&q.to_string()).is_err());
        let mut q = p.clone();
        q["combat"]["extra"] = json!(1);
        assert!(validate(&q.to_string()).is_err());
        let mut q = p.clone();
        q["combat"].as_object_mut().unwrap().remove("mode");
        assert!(validate(&q.to_string()).is_err());
        // 新版缺 combat、旧版夹带 combat 都拒绝；旧版六字段照常可用。
        let mut q = p.clone();
        q.as_object_mut().unwrap().remove("combat");
        assert!(validate(&q.to_string()).is_err());
        let mut q = range();
        q["combat"] = combat();
        assert!(validate(&q.to_string()).is_err());
        assert_eq!(validate(&range().to_string()).unwrap(), range());
    }

    #[test]
    fn otherwise_valid_range_rejects_out_of_bounds_cover() {
        let mut proposal = range();
        // 掩体中心在场地内，但宽度使其一端越过边界；不能仅检查中心。
        proposal["arena"]["cover"] = json!([
            {"xM": 3.5, "zM": 0, "widthM": 2, "heightM": 2, "depthM": 1}
        ]);
        assert_eq!(validate(&proposal.to_string()).unwrap_err(), "FPS_GEOMETRY");
    }
}
