//! 结构指令只授权单个增量。模型给出作者关号，手机以发起时的完整游戏和界面解析。
//! 授权不能互换，例如复制回执不能转作删除，索引也不能用展开后的运行幕号。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    ui_edit::{self, Draft},
};
use crate::gameplay::flow::{Program, structure::Change};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Insert,
    Copy,
    Move,
    Delete,
    Tune,
    Numbers,
}
pub(crate) fn mode(text: &str) -> Option<Mode> {
    let (cmd, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    match cmd.trim() {
        "插入关卡" | "插入一关" | "INSERT" => Some(Mode::Insert),
        "复制关卡" | "复制一关" | "COPY" => Some(Mode::Copy),
        "移动关卡" | "重排关卡" | "调整关序" | "MOVE" => Some(Mode::Move),
        "删除关卡" | "移除关卡" | "DELETE" => Some(Mode::Delete),
        "设置单关数值" | "调整单关数值" | "TUNE-VALUES" => Some(Mode::Numbers),
        "调整单关" | "调整关卡参数" | "TUNE-LEVEL" => Some(Mode::Tune),
        _ => None,
    }
}

pub(crate) fn instructions(m: Mode) -> &'static str {
    match m {
        Mode::Insert => concat!(
            r#"只回一行紧凑JSON，例{"at":2,"chapter":{"title":"新关","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2}}。at为插入后关号，从1起。只给新关，不含chapters或全局字段，不与旧关重名。"#,
            chapter_fields!(), escort_field!(), party_field!()
        ),
        Mode::Copy => {
            r#"只回一行JSON，例{"source":1,"at":2,"title":"新关"}。source原关号，at副本插入后的关号，均从1起。title为1-24字不重复的新关名。原关的玩法与场景自动复制，不复制任务、居民、出口或玩家进度。"#
        }
        Mode::Move => {
            r#"只回一行JSON，例{"source":3,"to":1}。source要移动的原关号，to为移动完成后的目标关号，均从1起。其余关保持相对顺序，不要回传正文。"#
        }
        Mode::Delete => {
            r#"只回一行JSON，例{"source":2,"title":"山谷"}。source为要删除的原关号，从1起；title必须逐字对应原关名。仅允许删一关。目标不明请回{}。"#
        }
        Mode::Numbers => {
            concat!(r#"只回一行JSON，例{"source":2,"parameters":{"pickups":2}}。source原关号从1起，parameters仅含点名的数值整数，不传其他字段。生活batchMinutes，物理stamina，驾驶或赛车topSpeed，跳台pickups/pendulums，平台jumpBuffer/jumpSpeed/checkpoint/platformGap/depthShift，近战guardCount/guardXp/guardTactic/combo/windup/activeTicks/knockback/protection/reach，战斗health/damage/enemyHealth/enemyDamage，射击cooldown/squad/arenaXp/winScore/holdTicks，战棋teamHealth/teamDamage，球赛或格斗seconds。"#, escort_field!(), party_field!())
        }
        Mode::Tune => {
            r#"只回一行JSON，例{"source":1,"difficulty":3}。source为原关号，从1起。仅添加用户指定要改的字段，难度difficulty整数1-5、规模length整数2-6、种子seed整数0-65535，不传其他字段。"#
        }
    }
}
pub(crate) fn schema(m: Mode) -> String {
    identity(instructions(m))
}
pub(super) fn escort(hash: &str) -> Option<Mode> {
    [Mode::Insert, Mode::Numbers].into_iter().find(|&m| {
        instructions(m).strip_suffix(party_field!()).is_some_and(|old| identity(old) == hash)
    })
}
pub(super) fn before_escort(hash: &str) -> Option<Mode> {
    [Mode::Insert, Mode::Numbers].into_iter().find(|&m| {
        instructions(m).strip_suffix(concat!(escort_field!(), party_field!())).is_some_and(|old| identity(old) == hash)
    })
}
fn identity(prompt: &str) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-structure/1\n{prompt}"))
    )
}
pub(super) fn identify(hash: &str) -> Option<Mode> {
    [
        Mode::Insert,
        Mode::Copy,
        Mode::Move,
        Mode::Delete,
        Mode::Tune,
        Mode::Numbers,
    ]
    .into_iter()
    .find(|m| schema(*m) == hash)
}
fn prior(text: &str, m: Mode) -> Result<(Spec, Draft)> {
    let (request, ctx) = ui_edit::bound_context(text)?;
    if mode(request) != Some(m) {
        return Err(BAD);
    }
    let len = ctx.spec.chapters.len() + 1;
    if match m {
        Mode::Insert | Mode::Copy => len >= 32,
        Mode::Delete | Mode::Move => len == 1,
        Mode::Tune | Mode::Numbers => false,
    } {
        return Err(BAD);
    }
    Ok((ctx.spec, ctx.ui))
}
pub(crate) fn check(text: &str) -> bool {
    mode(text).is_none_or(|m| prior(text, m).is_ok())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Insertion {
    at: usize,
    chapter: Box<Spec>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyLevel {
    source: usize,
    at: usize,
    title: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveLevel {
    source: usize,
    to: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Deletion {
    source: usize,
    title: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Numbers {
    source: usize,
    parameters: Box<crate::gameplay::parameters::Parameters>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tuning {
    source: usize,
    difficulty: Option<u8>,
    length: Option<u8>,
    seed: Option<u16>,
}

fn parse(m: Mode, answer: &str, p: &Program) -> Result<Change> {
    if answer.len() > 2048 {
        return Err(BAD);
    }
    let raw = answer.trim();
    let raw = raw
        .strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(raw)
        .trim();
    // serde 的结构体默认也接受位置数组。先要求具名对象，再从原文反序列化以检测重复键。
    let json: serde_json::Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    let fields = json.as_object().ok_or(BAD)?;
    if fields.values().any(|v| v.is_null()) {
        return Err(BAD);
    }
    Ok(match m {
        Mode::Insert => {
            let data = json["chapter"].as_object().ok_or(BAD)?;
            if data.get("parameters").is_some_and(|v| !v.is_object()) {
                return Err(BAD);
            }
            let Insertion { at, chapter } = serde_json::from_str(raw).map_err(|_| BAD)?;
            Change::Insert { at, level: chapter }
        }
        Mode::Copy => {
            let CopyLevel { source, at, title } = serde_json::from_str(raw).map_err(|_| BAD)?;
            Change::Copy {
                source,
                at,
                name: title,
            }
        }
        Mode::Move => {
            let MoveLevel { source, to } = serde_json::from_str(raw).map_err(|_| BAD)?;
            Change::Move { source, to }
        }
        Mode::Delete => {
            let Deletion { source, title } = serde_json::from_str(raw).map_err(|_| BAD)?;
            if p.node(source).ok_or(BAD)?.level.title != title {
                return Err(BAD);
            }
            Change::Delete { source }
        }
        Mode::Numbers => {
            if !json["parameters"].is_object() {
                return Err(BAD);
            }
            let Numbers { source, parameters } = serde_json::from_str(raw).map_err(|_| BAD)?;
            if parameters.empty()
                || parameters.has_quest()
                || parameters.quest_chain.is_some()
                || parameters.encounters.is_some()
                || parameters.guides.is_some()
            {
                return Err(BAD);
            }
            Change::Numbers {
                source,
                values: parameters,
            }
        }
        Mode::Tune => {
            let Tuning {
                source,
                difficulty,
                length,
                seed,
            } = serde_json::from_str(raw).map_err(|_| BAD)?;
            Change::Tune {
                source,
                difficulty,
                length,
                seed,
            }
        }
    })
}

// 显式指定“第 N 关”时，定位权在用户。中文和数字混用也不能让模型改到邻关。
// 只取原关这个位置，不能把“移到第三关”的目的地当成来源。
fn ordinal(text: &str) -> Option<usize> {
    let n = text.trim();
    if let Ok(i) = n.parse::<usize>() {
        return Some(i);
    }
    let digit = |s: &str| {
        "一二三四五六七八九"
            .chars()
            .position(|c| s == c.to_string())
            .map(|i| i + 1)
    };
    if let Some((a, b)) = n.split_once('十') {
        let tens = if a.is_empty() { 1 } else { digit(a)? };
        let units = if b.is_empty() { 0 } else { digit(b)? };
        return Some(tens * 10 + units);
    }
    digit(n)
}

// 只从用户消息识别授权字段。关名、随请求绑定的旧配置和模型回复都不能授予改参权限。
// 整个英文标识符精确匹配，中文取最长别名，避免敌人伤害同时放行玩家伤害。
fn check_fields(body: &str, change: &Change) -> Result<()> {
    const NAMES: &[(&str, &[&str])] = &[
        ("difficulty", &["难度"]), ("length", &["规模", "长度"]), ("seed", &["种子"]),
        ("batchMinutes", &["批次时长", "每批分钟"]), ("stamina", &["体力"]),
        ("topSpeed", &["最高速度", "最高车速", "极速", "限速"]),
        ("pickups", &["收集", "收信", "信件"]), ("pendulums", &["机关", "摆锤"]),
        ("guardCount", &["守卫数"]), ("combo", &["连击", "连招"]),
        ("guardTactic", &["守卫战术"]), ("guardXp", &["守卫经验"]),
        ("windup", &["前摇"]), ("activeTicks", &["有效帧"]), ("knockback", &["击退"]),
        ("protection", &["保护帧", "无敌帧"]), ("reach", &["攻击距离", "攻击范围"]),
        ("jumpSpeed", &["起跳", "跳跃速度"]), ("checkpoint", &["复活旗", "复活点", "检查点"]),
        ("jumpBuffer", &["跳跃缓存", "跳跃缓冲"]), ("platformGap", &["平台间距", "净距"]),
        ("depthShift", &["交错", "纵深偏移"]), ("health", &["血量", "生命值", "生命"]),
        ("damage", &["伤害", "攻击力"]), ("cooldown", &["冷却"]),
        ("squad", &["编队", "前卫", "医师", "三人护卫", "小队战术", "包抄", "掩体"]),
        ("arenaXp", &["战斗经验", "击杀经验"]), ("winScore", &["获胜分数", "胜分"]),
        ("holdTicks", &["占领时间", "占领帧", "坚守时间"]), ("seconds", &["比赛时长", "秒数"]),
        ("enemyHealth", &[]), ("enemyDamage", &[]), ("teamHealth", &[]), ("teamDamage", &[]),
    ];
    let mut allowed = std::collections::BTreeSet::new();
    let mut squad = None;
    for segment in body.split(['。', '；', '，', ',', ';', '！', '、']) {
        // 否定或保留条件不能当作点名授权。混合指令不明确时拒绝整段。
        let lower = segment.to_ascii_lowercase();
        if ["不", "别", "勿", "保持", "保留", "禁止", "除", "keep", "unchanged", "not", "don't"]
            .iter().any(|n| lower.contains(n)) {
            continue;
        }
        // 点名战术时也锁定枚举值。两种互斥的战术不能由模型代选。
        for (name, value) in [("掩体", 1), ("包抄", 2), ("三人护卫", 3), ("前卫", 4), ("医师", 4)] {
            if segment.contains(name) && squad.replace(value).is_some_and(|old| old != value) {
                return Err(BAD);
            }
        }
        let mut rest = segment;
        let mut subject = "";
        while let Some(c) = rest.chars().next() {
            if c.is_ascii_alphabetic() || c == '_' {
                let end = rest.find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_').unwrap_or(rest.len());
                if let Some(&(field, _)) = NAMES.iter().find(|(key, _)| *key == &rest[..end]) {
                    allowed.insert(field);
                }
                rest = &rest[end..];
                continue;
            }
            if let Some((field, alias)) = NAMES.iter()
                .flat_map(|&(key, names)| names.iter().map(move |&alias| (key, alias)))
                .filter(|&(_, alias)| rest.starts_with(alias))
                .max_by_key(|&(_, alias)| alias.len()) {
                allowed.insert(match (subject, field) {
                    ("enemy", "damage") => "enemyDamage",
                    ("enemy", "health") => "enemyHealth",
                    ("team", "damage") => "teamDamage",
                    ("team", "health") => "teamHealth",
                    _ => field,
                });
                rest = &rest[alias.len()..];
                continue;
            }
            if rest.starts_with(['敌', '怪']) || rest.starts_with("对方") {
                subject = "enemy";
            } else if rest.starts_with("队伍") || rest.starts_with("团队") {
                subject = "team";
            } else if rest.starts_with("玩家") || rest.starts_with("我方") || rest.starts_with("主角") {
                subject = "";
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    let valid = match change {
        Change::Numbers { values, .. } => {
            let patch = serde_json::to_value(values).map_err(|_| BAD)?;
            patch.as_object().ok_or(BAD)?.keys().all(|key| allowed.contains(key.as_str()))
                && values.squad.is_none_or(|n| squad.is_none_or(|expected| n == expected))
        }
        Change::Tune { difficulty, length, seed, .. } =>
            (difficulty.is_none() || allowed.contains("difficulty"))
            && (length.is_none() || allowed.contains("length"))
            && (seed.is_none() || allowed.contains("seed")),
        _ => true,
    };
    valid.then_some(()).ok_or(BAD)
}

fn check_source(request: &str, edit: &Change, plan: &Program) -> Result<()> {
    let source = match edit {
        Change::Insert { .. } => return Ok(()),
        Change::Copy { source, .. }
        | Change::Move { source, .. }
        | Change::Delete { source }
        | Change::Numbers { source, .. }
        | Change::Tune { source, .. } => *source,
    };
    let node = plan.node(source).ok_or(BAD)?;
    let (_, body) = request.split_once(['：', ':']).ok_or(BAD)?;
    let (prefix, num) = body.split_once('第').unwrap_or((body, ""));
    let index = num.split_once('关').and_then(|(n, _)| ordinal(n));
    let dest_only = matches!(edit, Change::Move { .. } | Change::Copy { .. })
        && ["到", "至", "放在", "放入", "放进", "作为"]
            .iter()
            .any(|p| prefix.trim_end().ends_with(p));
    if let Some(i) = index.filter(|_| !dest_only) {
        if i != source {
            return Err(BAD);
        }
    } else {
        // 同名不能让模型猜。没有关号时按唯一的原名确认目标，尤其是删除操作。
        let name = &node.level.title;
        let matches = (1..=plan.len())
            .filter_map(|i| plan.node(i))
            .filter(|n| &n.level.title == name)
            .count();
        if matches != 1 || (plan.len() > 1 && !body.contains(name)) {
            return Err(BAD);
        }
    }
    if matches!(edit, Change::Numbers { .. } | Change::Tune { .. }) {
        // 保留关号之前的否定词。显式写了关号也不能把附带的关名当成参数。
        let without_target = if index.is_some() {
            let (_, tail) = num.split_once('关').ok_or(BAD)?;
            let tail = tail.trim_start();
            format!("{prefix} {}", tail.strip_prefix(&node.level.title).unwrap_or(tail))
        } else {
            body.replacen(&node.level.title, " ", 1)
        };
        let mut instruction = String::new();
        let mut closing = None;
        for c in without_target.chars() {
            if let Some(end) = closing {
                if c == end { closing = None; }
            } else if let Some((_, end)) = [('《', '》'), ('“', '”'), ('「', '」'), ('"', '"')]
                .into_iter().find(|&(start, _)| start == c) {
                closing = Some(end);
                instruction.push(' ');
            } else {
                instruction.push(c);
            }
        }
        if closing.is_some() { return Err(BAD); }
        check_fields(&instruction, edit)?;
    }
    Ok(())
}

pub(crate) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<(Spec, Draft)> {
    let (m, max) = match revision {
        ReceiptSchema::Structure(m) => (m, 4),
        ReceiptSchema::EscortStructure(m) => (m, 3),
        ReceiptSchema::BeforeEscortStructure(m) => (m, 2),
        _ => return Err(BAD),
    };
    let (spec, draft) = prior(text, m)?;
    let program = Program::read(&spec)?;
    let change = parse(m, answer, &program)?;
    if match &change {
        Change::Insert { level, .. } => level.parameters.squad.is_some_and(|n| n > max),
        Change::Numbers { values, .. } => values.squad.is_some_and(|n| n > max),
        _ => false,
    } { return Err(BAD); }
    let (request, _) = text.rsplit_once(super::append::PRIOR).ok_or(BAD)?;
    check_source(request, &change, &program)?;
    let (spec, definition) = program.restructure(change, draft.definition.as_ref())?;
    // 即使原候选只改界面，此时也必须和新关卡一起采用，不能误走只写 UI 的入口。
    Ok((
        spec,
        Draft {
            revision: 0,
            joint: true,
            definition,
        },
    ))
}
