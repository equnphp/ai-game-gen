//! Android 射击关卡只接收结构化数据。校验通过仅说明候选可复核，不能据此提交工程或启动试玩。
use crate::core_host::wire;
use serde_json::{Value, json};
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

const DEFUSE: &str = "gg-scene3d-target-range-proposal/3";

fn tuple(v: &Value, len: usize) -> Result<&[Value], String> {
    v.as_array()
        .filter(|items| items.len() == len)
        .map(Vec::as_slice)
        .ok_or_else(|| INVALID.into())
}

// 只接收闭合的紧凑数据。展开时不补任何布局、敌人数或爆点选择，
// 展开后的对象与直接收到的第三版提案共用同一套数值、枚举和通行性校验。
fn expand_ops(v: &Value) -> Result<Value, String> {
    shape(
        v,
        &[
            "format",
            "name",
            "size",
            "spawn",
            "cover",
            "enemies",
            "weapon",
            "outfit",
            "sites",
            "fuseSeconds",
            "plan",
            "theme",
            "roundsToWin",
        ],
    )?;
    let size = tuple(&v["size"], 2)?;
    let spawn = tuple(&v["spawn"], 2)?;
    let mut cover = Vec::new();
    for row in v["cover"]
        .as_array()
        .filter(|a| a.len() <= 16)
        .ok_or(INVALID)?
    {
        let r = tuple(row, 5)?;
        cover.push(json!({"xM":r[0],"zM":r[1],"widthM":r[2],"depthM":r[3],"heightM":r[4]}));
    }
    let mut targets = Vec::new();
    for row in v["enemies"]
        .as_array()
        .filter(|a| (2..=6).contains(&a.len()))
        .ok_or(INVALID)?
    {
        let r = tuple(row, 2)?;
        targets.push(json!({"xM":r[0],"zM":r[1],"centerYM":1.2,"halfExtentM":0.35}));
    }
    Ok(json!({
        "format":DEFUSE, "name":v["name"], "goal":"defuse",
        "arena":{"widthM":size[0],"depthM":size[1],"cover":cover},
        "spawn":{"xM":spawn[0],"zM":spawn[1],"yawCdeg":0}, "targets":targets,
        "combat":{"mode":"combat","weapon":v["weapon"],"recoil":"standard",
            "ballistics":"projectile","hitReaction":"regional",
            "enemy":{"outfit":v["outfit"],"goggles":"smoke","armor":"black"}},
        "objective":{"sites":v["sites"],"fuseSeconds":v["fuseSeconds"],"plan":v["plan"],
            "theme":v["theme"],"roundsToWin":v["roundsToWin"]}
    }))
}

fn sites(objective: &Value) -> Result<[Point; 2], String> {
    let rows = tuple(&objective["sites"], 2)?;
    let point = |row: &Value| -> Result<Point, String> {
        let p = tuple(row, 2)?;
        Ok([number(&p[0], -23., 23.)?, 0., number(&p[1], -23., 23.)?])
    };
    let a = point(&rows[0])?;
    let b = point(&rows[1])?;
    if (a[0] - b[0]).hypot(a[2] - b[2]) < 6. {
        return Err("FPS_SITE_SPACING".into());
    }
    Ok([a, b])
}

// 采用流程也调用该函数；缺少任务配置时不得把拆弹降级为普通靶场。
pub(crate) fn rules_version(proposal: &Value) -> Result<u32, String> {
    let version = match proposal["format"].as_str() {
        Some("gg-scene3d-target-range-proposal/1")
            if proposal.get("combat").is_none() && proposal.get("objective").is_none() =>
        {
            return Ok(1);
        }
        Some("gg-scene3d-target-range-proposal/2") if proposal.get("objective").is_none() => 2,
        Some(DEFUSE) => 3,
        _ => return Err(INVALID.into()),
    };
    let combat = &proposal["combat"];
    let enemy = &combat["enemy"];
    shape(
        combat,
        &[
            "mode",
            "weapon",
            "recoil",
            "ballistics",
            "hitReaction",
            "enemy",
        ],
    )?;
    shape(enemy, &["outfit", "goggles", "armor"])?;
    if !matches!(combat["mode"].as_str(), Some("combat" | "range"))
        || !matches!(combat["weapon"].as_str(), Some("mp5" | "pulse" | "rail"))
        || !matches!(
            combat["recoil"].as_str(),
            Some("standard" | "strong" | "light")
        )
        || combat["ballistics"] != "projectile"
        || combat["hitReaction"] != "regional"
        || !matches!(
            enemy["outfit"].as_str(),
            Some("woodland" | "desert" | "urban")
        )
        || !matches!(enemy["goggles"].as_str(), Some("amber" | "smoke"))
        || !matches!(enemy["armor"].as_str(), Some("olive" | "sand" | "black"))
    {
        return Err(INVALID.into());
    }
    if version == 3 {
        let o = &proposal["objective"];
        shape(o, &["sites", "fuseSeconds", "plan", "theme", "roundsToWin"])?;
        if proposal["goal"] != "defuse"
            || combat["mode"] != "combat"
            || !proposal["targets"]
                .as_array()
                .is_some_and(|a| (2..=6).contains(&a.len()))
            || !matches!(o["fuseSeconds"].as_u64(), Some(20..=60))
            || !matches!(o["roundsToWin"].as_u64(), Some(1..=5))
            || !matches!(o["plan"].as_str(), Some("split" | "rush" | "flank"))
            || !matches!(o["theme"].as_str(), Some("sandstone" | "harbor"))
        {
            return Err(INVALID.into());
        }
        sites(o)?;
    }
    Ok(version)
}

// 与 Battle::open 对齐半米格、格心、周界和角色包络。敌人开局后是动态角色，
// 不把其出生点当作静态墙；无效坐标也不能由 nearest 悄悄吸附到墙的另一侧。
fn check_routes(
    hw: f64,
    hd: f64,
    start: Point,
    cover: &[Block],
    enemies: &[Block],
    sites: [Point; 2],
) -> Result<(), String> {
    use crate::navigation::grid::route;
    const BOT: f64 = 0.46;
    let w = (hw * 2. / STEP).floor() as usize;
    let h = (hd * 2. / STEP).floor() as usize;
    let center = |(x, z): (usize, usize)| {
        [
            (x as f64 + 0.5) * STEP - hw,
            0.,
            (z as f64 + 0.5) * STEP - hd,
        ]
    };
    let clear = |p: Point| {
        p[0].abs() + BOT < hw
            && p[2].abs() + BOT < hd
            && !cover.iter().any(|b| {
                [0, 2]
                    .into_iter()
                    .all(|k| (p[k] - b.center[k]).abs() <= b.half[k] + BOT)
            })
    };
    let mut costs = vec![0u8; w * h];
    for z in 1..h - 1 {
        for x in 1..w - 1 {
            costs[z * w + x] = u8::from(clear(center((x, z))));
        }
    }
    let cell = |p: Point| -> Result<(usize, usize), String> {
        let x = ((p[0] + hw) / STEP).floor() as usize;
        let z = ((p[2] + hd) / STEP).floor() as usize;
        if p[0].abs() > 23.
            || p[2].abs() > 23.
            || !clear(p)
            || x >= w
            || z >= h
            || costs[z * w + x] == 0
        {
            return Err("FPS_SPAWN_COLLISION".into());
        }
        Ok((x, z))
    };
    let origin = cell(start)?;
    let mut occupied: Vec<Point> = Vec::new();
    for p in enemies.iter().map(|b| b.center).chain(sites) {
        let goal = cell(p)?;
        let at = center(goal);
        if (at[0] - start[0]).hypot(at[2] - start[2]) < 1.
            || occupied
                .iter()
                .any(|q| (at[0] - q[0]).hypot(at[2] - q[2]) < 2. * BOT)
        {
            return Err("FPS_SPAWN_COLLISION".into());
        }
        if route(w, h, &costs, origin, goal, true).is_none() {
            return Err("FPS_UNREACHABLE".into());
        }
        occupied.push(at);
    }
    Ok(())
}

/// 对话制作的短格式不增加猜测或补全。位置、掩体、武器均来自实际模型，先展开再按原规则校验。
#[cfg(target_os = "android")]
pub(crate) fn playable(raw: &str) -> Result<Value, String> {
    let v = wire::parse(raw.as_bytes(),12288).map_err(|_|"FPS_JSON_INVALID")?;
    shape(&v, &["format","name","size","spawn","cover","enemies","weapon","outfit","recoil"])?;
    if v["format"] != "fps/1" { return Err(INVALID.into()) }
    // 紧凑格式只允许整数米。先校验独有的尺寸和站位，再复用通用场景规则。
    let ints = |row: &Value, n| -> Result<Vec<i64>,String> {
        tuple(row,n)?.iter().map(|x| x.as_i64().filter(|n| (-40..=40).contains(n)).ok_or_else(|| INVALID.into())).collect()
    };
    let size = ints(&v["size"],2)?;
    let spawn = ints(&v["spawn"],2)?;
    let inside = |p: &[i64], w: i64, d: i64| {
        p[0].abs()*2 + w + 4 <= size[0] && p[1].abs()*2 + d + 4 <= size[1]
    };
    if !size.iter().all(|n| (24..=40).contains(n)) || spawn[1] <= 0 || !inside(&spawn,0,0) {
        return Err(INVALID.into());
    }
    let mut cover = Vec::new();
    for item in v["cover"].as_array().filter(|a|(4..=6).contains(&a.len())).ok_or(INVALID)? {
        let x = ints(item,5)?;
        if !(2..=4).contains(&x[2]) || !(2..=4).contains(&x[3]) || !(1..=3).contains(&x[4])
            || !inside(&x,x[2],x[3]) {
            return Err(INVALID.into());
        }
        cover.push(json!({"xM":x[0],"zM":x[1],"widthM":x[2],"depthM":x[3],"heightM":x[4]}))
    }
    let mut targets = Vec::new();
    for item in v["enemies"].as_array().filter(|a|(3..=4).contains(&a.len())).ok_or(INVALID)? {
        let x = ints(item,2)?;
        if x[1] >= 0 || !inside(&x,0,0) { return Err(INVALID.into()); }
        targets.push(json!({"xM":x[0],"zM":x[1],"centerYM":1.2,"halfExtentM":0.35}));
    }
    let expanded = json!({"format":"gg-scene3d-target-range-proposal/2","name":v["name"],"goal":"hit_all_targets",
        "arena":{"widthM":size[0],"depthM":size[1],"cover":cover},"spawn":{"xM":spawn[0],"zM":spawn[1],"yawCdeg":0},
        "targets":targets,"combat":{"mode":"combat","weapon":v["weapon"],"recoil":v["recoil"],"ballistics":"projectile",
        "hitReaction":"regional","enemy":{"outfit":v["outfit"],"goggles":"smoke","armor":"black"}}});
    validate_layout(&expanded.to_string(), true)
}
pub(crate) fn validate(raw: &str) -> Result<Value, String> {
    validate_layout(raw, false)
}
pub(crate) fn validate_layout(raw: &str, from_conversation: bool) -> Result<Value, String> {
    let mut v = wire::parse(raw.as_bytes(), 65536).map_err(|_| "FPS_JSON_INVALID")?;
    if v["format"] == "ops/1" {
        v = expand_ops(&v)?;
    }
    let version = rules_version(&v)?;
    let mut root = vec!["format", "name", "arena", "spawn", "targets", "goal"];
    if version >= 2 {
        root.push("combat");
    }
    if version == 3 {
        root.push("objective");
    }
    shape(&v, &root)?;
    if (version < 3 && v["goal"] != "hit_all_targets")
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
        if (version == 3 && (b.center[0].abs() > 23. || b.center[2].abs() > 23.))
            || b.center[1] < b.half[1]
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

    if version == 3 {
        let (walls, bots) = blocks.split_at(cover.len());
        check_routes(hw, hd, start, walls, bots, sites(&v["objective"])?)?;
        return Ok(v);
    }

    if from_conversation {
        let (walls, bots) = blocks.split_at(cover.len());
        // 人物中心到最近矩形边界至少两米。两侧中线都必须能从出生点走到，
        // 同时确认每个敌人的实际寻路格可到达，不能只靠看得见靶心判定可玩。
        for p in std::iter::once(start).chain(bots.iter().map(|b| b.center)) {
            for wall in walls {
                let gap = |i:usize| ((p[i] - wall.center[i]).abs() - wall.half[i]).max(0.);
                if gap(0).hypot(gap(2)) < 2. { return Err("FPS_SPAWN_COLLISION".into()); }
            }
        }
        check_routes(hw, hd, start, walls, bots, [[1.-hw,0.,0.],[hw-1.,0.,0.]])?;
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

    // 纯内存边界样本，校验不读工程，也不替模型生成任何候选。
    #[cfg(target_os = "android")]
    #[test]
    fn conversation_geometry_is_checked_before_review() {
        let v = json!({"format":"fps/1","name":"测试","size":[32,32],"spawn":[0,13],
            "cover":[[-7,4,3,2,2],[7,2,3,3,3],[0,-6,4,2,2],[-10,-10,3,2,2]],
            "enemies":[[-6,-2],[5,-5],[0,-12]],"weapon":"mp5","outfit":"urban","recoil":"standard"});
        let result = super::playable(&v.to_string()).unwrap();
        assert_eq!(result["targets"].as_array().unwrap().len(),3);
        assert_eq!(validate(&result.to_string()).unwrap(),result);
        for (path, value) in [("/size/1",json!(23)),("/size/0",json!(41)),("/cover/0/2",json!(5)),
            ("/cover/0/3",json!(2.5)),("/cover/0/4",json!(4)),("/enemies/0",json!([0,-4])),
            ("/enemies/0/1",json!(2)),("/spawn/1",json!(15)),("/spawn/1",json!(-1))] {
            let mut bad = v.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(super::playable(&bad.to_string()).is_err(),"{path}");
        }
    }

    fn compact() -> Value {
        json!({"format":"ops/1","name":"test","size":[8,12],"spawn":[0,4],
            "cover":[],"enemies":[[-2,-3],[2,-3]],"weapon":"mp5","outfit":"urban",
            "sites":[[-3,1],[3,1]],"fuseSeconds":20,"plan":"split","theme":"harbor","roundsToWin":5})
    }

    #[test]
    fn ops_is_closed_normalized_and_reentrant() {
        let input = compact();
        let v = validate(&input.to_string()).unwrap();
        assert_eq!(super::rules_version(&v).unwrap(), 3);
        assert_eq!(v["format"], super::DEFUSE);
        assert_eq!(v["goal"], "defuse");
        assert_eq!(v["objective"]["sites"], input["sites"]);
        assert_eq!(
            v["targets"][0],
            json!({"xM":-2,"zM":-3,"centerYM":1.2,"halfExtentM":0.35})
        );
        assert_eq!(v["spawn"]["yawCdeg"], 0);
        assert_eq!(v["combat"]["recoil"], "standard");
        assert_eq!(v["combat"]["enemy"]["outfit"], "urban");
        assert_eq!(validate(&v.to_string()).unwrap(), v);
        for key in input.as_object().unwrap().keys() {
            let mut bad = input.clone();
            bad.as_object_mut().unwrap().remove(key);
            assert!(validate(&bad.to_string()).is_err(), "{key}");
        }
        for (key, bad) in [
            ("other", json!(true)),
            ("size", json!([8, 12, 10])),
            ("spawn", json!(["0", 4])),
            ("cover", json!([[0, 0, 1, 1]])),
            ("enemies", json!([[0, 0]])),
            ("weapon", json!("other")),
            ("outfit", json!(null)),
            ("plan", json!("sprint")),
            ("theme", json!("other")),
            ("fuseSeconds", json!(19)),
            ("fuseSeconds", json!(60.5)),
            ("roundsToWin", json!(0)),
            ("roundsToWin", json!(6)),
            ("sites", json!([[-2, 1], [3, 1]])),
            ("sites", json!([[-3, 1], [3, 1, 0]])),
        ] {
            let mut altered = input.clone();
            altered[key] = bad;
            assert!(validate(&altered.to_string()).is_err(), "{key}");
        }
        for (key, bad) in [
            ("format", json!("gg-scene3d-target-range-proposal/2")),
            ("goal", json!("hit_all_targets")),
            ("objective", json!({})),
        ] {
            let mut altered = v.clone();
            altered[key] = bad;
            assert!(validate(&altered.to_string()).is_err(), "{key}");
        }
        let mut bad = v.clone();
        bad["objective"]["extra"] = json!(1);
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = v;
        bad["combat"]["mode"] = json!("range");
        assert!(validate(&bad.to_string()).is_err());
    }

    #[test]
    fn ops_requires_walkable_sites_and_enemies_not_just_line_of_sight() {
        let mut input = compact();
        // 矮墙仍然可见，但阻断走路；互换敌人与站点所在侧，分别确认两者都要可达。
        input["cover"] = json!([[0, 0, 8, 1, 0.5]]);
        assert_eq!(validate(&input.to_string()).unwrap_err(), "FPS_UNREACHABLE");
        input["enemies"] = json!([[-2, 3], [2, 3]]);
        // -1 对齐到 -0.75 时仍在矮墙的半径扩张区域内，退到 -2 只测不可达。
        input["sites"] = json!([[-3, -2], [3, -2]]);
        assert_eq!(validate(&input.to_string()).unwrap_err(), "FPS_UNREACHABLE");
        input["cover"][0][2] = json!(4);
        assert!(validate(&input.to_string()).is_ok());
        input["cover"] = json!([[-3, -2, 1, 1, 0.5]]);
        assert!(validate(&input.to_string()).is_err());
        input["cover"] = json!([]);
        input["enemies"] = json!([[0, 4], [2, 3]]);
        assert!(validate(&input.to_string()).is_err());
        input["enemies"] = json!([[0.01, -2], [0.74, -2]]);
        assert!(validate(&input.to_string()).is_err());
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

// 战斗更新与整图生成严格分开。任何额外字段（包括坐标、命令、对象标识）均拒绝。
#[cfg(target_os="android")]
pub(crate) fn tune(raw:&str)->Result<Value,String>{
    let v=wire::parse(raw.as_bytes(),4096).map_err(|_|INVALID)?;
    shape(&v,&["format","outfit","enemyWeapons","squad","shotAudio","ak47","playerGrenades","enemyGrenades"])?;
    let guns=v["enemyWeapons"].as_array().ok_or(INVALID)?;
    if v["format"]!="fps-tune/1" || !matches!(v["outfit"].as_str(),Some("keep"|"human_urban"|"human_desert"|"human_woodland"))
        || !(1..=12).contains(&guns.len()) || !guns.iter().all(|g|matches!(g.as_str(),Some("mp5"|"ak47"|"rail"|"pulse")))
        || !["squad","shotAudio","ak47","playerGrenades","enemyGrenades"].iter().all(|k|v[*k].is_boolean()){
        return Err(INVALID.into())
    }
    Ok(v)
}
#[cfg(all(test,target_os="android"))]
#[test]
fn tune_is_closed_and_never_edits_layout(){
    let mut row=json!({"format":"fps-tune/1","outfit":"human_urban","enemyWeapons":["ak47","mp5","rail"],
        "squad":true,"shotAudio":true,"ak47":true,"playerGrenades":true,"enemyGrenades":true});
    assert_eq!(tune(&row.to_string()).unwrap(),row);
    row["cover"]=json!([]);
    assert!(tune(&row.to_string()).is_err());
    row.as_object_mut().unwrap().remove("cover");
    row["ak47"]=json!(1);
    assert!(tune(&row.to_string()).is_err());
}
