//! 角色提案和常规战斗提案采用不同的闭合协议。模型只能请求本轮点名的项目原件。
//! 文件名仅在受控目录里比对，不拼接本机路径，提交后只保存版本和内容摘要。
use crate::job_store::digest;
use serde_json::Value;
pub(crate) const PREFIX: &str = "按对话调整当前关卡人物：";
pub(crate) const TASK: &str = "只输出一行JSON对象，不解释。只含format固定fps-actor/1，outfit为human_urban、human_desert、human_woodland或keep；build为balanced、lean、heavy或keep；motion为patrol、assault、guard或keep；model与walk分别填写本轮用户明确点名的完整OBJ和BVH文件名，不能推测文件名。用户明确恢复内置时对应项为none。未指定的每一项均填keep。只调整人物，不改地图、武器、生命、战术与伤害。";
pub(crate) fn schema() -> String {
    digest(format!("fps-actor/1\n{TASK}").as_bytes())
}

pub(crate) fn wants_actor(s: &str) -> bool {
    let s = s.to_lowercase();
    [
        ".obj",
        ".bvh",
        "动捕",
        "動捕",
        "体型",
        "體型",
        "体格",
        "骨骼",
        "步态",
        "步態",
        "走路姿势",
        "人物造型",
        "身体动作",
        "巡逻姿态",
        "突击姿态",
        "护卫姿态",
        "战斗姿态",
        "角色动作",
        "人物动作",
        "敌人动作",
        "敌方动作",
        "mocap",
        "body type",
        "walking style",
        "gait",
        "体形",
        "モーション",
        "체형",
        "모션",
        "movimiento corporal",
        "morphologie",
    ]
    .iter()
    .any(|p| s.contains(p))
}
fn source(name: &str, ext: &str, user: &str) -> bool {
    if matches!(name, "keep" | "none") {
        return true;
    }
    if name.len() > 192
        || name.starts_with('.')
        || !name.to_ascii_lowercase().ends_with(ext)
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ' | '(' | ')'))
    {
        return false;
    }
    // 不能将本轮中的 abc.obj 擅自截成 c.obj，也不能从先前助手回复取未授权文件。
    let boundary =
        |c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '\\' | ':'));
    user.match_indices(name).any(|(i, _)| {
        let before = &user[..i];
        let left = before
            .chars()
            .next_back()
            .is_none_or(|c| boundary(c) && !c.is_alphanumeric())
            || [
                "使用",
                "换成",
                "改成",
                "导入",
                "指定",
                "换为",
                "改为",
                "选择",
                "绑定",
                "套用",
                "採用",
                "使用する",
                "模型",
                "动作",
                "动捕",
                "文件",
                "和",
                "用",
            ]
            .iter()
            .any(|suffix| before.ends_with(suffix));
        left && user[i + name.len()..].chars().next().is_none_or(boundary)
    })
}
pub(crate) fn validate(v: &Value, request: &str) -> bool {
    let Some(user) = request.strip_prefix(PREFIX) else {
        return false;
    };
    let Some(map) = v.as_object() else {
        return false;
    };
    let Some(model) = v["model"].as_str() else {
        return false;
    };
    let Some(walk) = v["walk"].as_str() else {
        return false;
    };
    map.len() == 6
        && v["format"] == "fps-actor/1"
        && matches!(
            v["outfit"].as_str(),
            Some("keep" | "human_urban" | "human_desert" | "human_woodland")
        )
        && matches!(
            v["build"].as_str(),
            Some("keep" | "balanced" | "lean" | "heavy")
        )
        && matches!(
            v["motion"].as_str(),
            Some("keep" | "patrol" | "assault" | "guard")
        )
        && source(model, ".obj", user)
        && source(walk, ".bvh", user)
        && ["outfit", "build", "motion", "model", "walk"]
            .iter()
            .any(|k| v[*k] != "keep")
}

pub(crate) fn summary(p: &Value, i: usize) -> String {
    let label = |x: [&'static str; 7]| x[i];
    let mut items = vec![
        label([
            "Keep map and weapons",
            "保留地图和武器",
            "保留地圖與武器",
            "地形・武器を維持",
            "맵 및 무기 유지",
            "Conservar mapa y armas",
            "Conserver carte et armes",
        ])
        .to_string(),
    ];
    for key in ["outfit", "build", "motion", "model", "walk"] {
        let name = match p[key].as_str().unwrap_or("keep") {
            "keep" => continue,
            "balanced" => label([
                "Balanced",
                "匀称体型",
                "勻稱體型",
                "標準体形",
                "균형 체형",
                "Complexión media",
                "Silhouette équilibrée",
            ]),
            "lean" => label([
                "Lean",
                "精瘦体型",
                "精瘦體型",
                "細身",
                "날씬한 체형",
                "Esbelto",
                "Mince",
            ]),
            "heavy" => label([
                "Heavy",
                "壮硕体型",
                "壯碩體型",
                "がっしり",
                "건장한 체형",
                "Robusto",
                "Robuste",
            ]),
            "guard" => label([
                "Guard",
                "低姿护卫",
                "低姿護衛",
                "低姿勢の警戒",
                "낮은 경계 자세",
                "Guardia baja",
                "Garde basse",
            ]),
            "patrol" => label([
                "Patrol",
                "巡逻姿态",
                "巡邏姿態",
                "巡回",
                "순찰",
                "Patrulla",
                "Patrouille",
            ]),
            "assault" => label([
                "Assault",
                "突击姿态",
                "突擊姿態",
                "突撃",
                "돌격",
                "Asalto",
                "Assaut",
            ]),
            "human_urban" => label([
                "Urban",
                "城市装束",
                "城市服裝",
                "都市",
                "도시",
                "Urbano",
                "Urbain",
            ]),
            "human_desert" => label([
                "Desert",
                "沙漠装束",
                "沙漠服裝",
                "砂漠",
                "사막",
                "Desierto",
                "Désert",
            ]),
            "human_woodland" => label([
                "Woodland",
                "林地装束",
                "林地服裝",
                "森林",
                "삼림",
                "Bosque",
                "Forêt",
            ]),
            "none" if key == "model" => label([
                "Built-in body",
                "内置人物",
                "內建人物",
                "内蔵モデル",
                "기본 인물",
                "Modelo integrado",
                "Modèle intégré",
            ]),
            "none" => label([
                "Built-in walk",
                "内置步态",
                "內建步態",
                "内蔵歩行",
                "기본 걸음",
                "Marcha integrada",
                "Marche intégrée",
            ]),
            s => s,
        };
        items.push(name.to_string());
    }
    items.join(" · ")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_project_sources() {
        let req = format!("{PREFIX}给敌人使用守卫.obj 和 Walk.BVH，更换体型");
        let mut v = serde_json::json!({"format":"fps-actor/1","outfit":"keep","build":"lean","motion":"guard","model":"守卫.obj","walk":"Walk.BVH"});
        assert!(validate(&v, &req));
        assert!(summary(&v, 1).contains("低姿护卫"));
        assert!(!source("卫.obj", ".obj", &req));
        assert!(!source("守卫.obj", ".obj", "使用突击守卫.obj"));
        assert!(source("守卫.obj", ".obj", "使用「守卫.obj」"));
        for invalid in [
            "../Walk.BVH",
            "a.bvh",
            "alk.BVH",
            "file://Walk.BVH",
            "./Walk.BVH",
            "Walk.BVH.exe",
        ] {
            v["walk"] = invalid.into();
            assert!(!validate(&v, &req));
        }
        v["walk"] = "keep".into();
        v["damage"] = true.into();
        assert!(!validate(&v, &req))
    }
}
