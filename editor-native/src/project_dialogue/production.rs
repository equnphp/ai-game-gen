//! 仅从本项目核实过的回合提取制作要求。实际玩法仍须由模型生成、Core 校验并经用户采用。
use super::{Item, pair};
use crate::{
    job_store::{Result, digest, need},
    opencode_session::{ops_requested, system_task},
};
use serde_json::json;
use std::path::Path;
use uuid::Uuid;
pub const TASK: &str = include_str!("playable.txt");
pub fn schema() -> String {
    digest(format!("fps/1\n{TASK}").as_bytes())
}
pub fn instructions(text: &str) -> &'static str {
    if crate::gameplay::resident_chat::requested(text) {
        crate::gameplay::resident_chat::TASK
    } else if let Some(m) = crate::gameplay::blueprint::structure_edit::mode(text) {
        crate::gameplay::blueprint::structure_edit::instructions(m)
    } else if let Some(m) = crate::gameplay::blueprint::ui_edit::mode(text) {
        crate::gameplay::blueprint::ui_edit::instructions(m)
    } else if let Some(m) = crate::gameplay::blueprint::resident_edit::mode(text) {
        crate::gameplay::blueprint::resident_edit::instructions(m)
    } else if let Some(m) = crate::gameplay::blueprint::guide_edit::mode(text) {
        crate::gameplay::blueprint::guide_edit::instructions(m)
    } else if let Some(m) = crate::gameplay::blueprint::encounter_edit::mode(text) {
        crate::gameplay::blueprint::encounter_edit::instructions(m)
    } else if let Some(m) = crate::gameplay::blueprint::chain_edit::mode(text) {
        crate::gameplay::blueprint::chain_edit::instructions(m)
    } else if let Some(quest) = crate::gameplay::blueprint::append::mode(text) {
        crate::gameplay::blueprint::append::instructions(quest)
    } else if crate::gameplay::blueprint::requested(text) {
        crate::gameplay::blueprint::TASK
    } else if text.starts_with(super::actor::PREFIX) {
        super::actor::TASK
    } else if tuning(text) {
        TUNE
    } else if requested(text) && !ops_requested(text) {
        TASK
    } else {
        system_task(text)
    }
}
const PREFIX: &str = "按对话制作3D射击试玩：";
pub fn requested(text: &str) -> bool {
    crate::gameplay::resident_chat::requested(text) || text.starts_with(PREFIX) || tuning(text) || crate::gameplay::blueprint::requested(text)
}
fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// 非射击项目沿用同一轮授权，优先传达用户明确选择。未绑定的方案不能生成本机玩法。
pub fn game_prompt(item: &Item) -> Option<String> {
    if item.shell || item.pair.pending.is_some() || item.pair.has_questions() {
        return None;
    }
    let plan = item.recent.iter().rev().find(|r| {
        r.session == item.conversation && r.delivery.as_ref().is_some_and(|v| v["kind"] == "plan")
    })?;
    // 不在这里按字符裁掉方案尾部。绑定真实分支配置后统一按 UTF-8 字节预检，
    // 超额沿用可见的 DIALOGUE_SIZE，不把残缺关卡提交给模型。
    let mut message = format!(
        "制作玩法：{}。{}。方案：{}",
        clean(&item.name),
        clean(&item.first),
        clean(&plan.answer)
    );
    let recent = item
        .recent
        .iter()
        .rev()
        .filter(|r| r.session == item.conversation && r.decision)
        .take(4)
        .collect::<Vec<_>>();
    if !recent.is_empty() {
        message.push_str("。用户已确认的选择按时间排列，冲突时以最新为准");
        for decision in recent.into_iter().rev() {
            message.push('。');
            message.push_str(&clean(&decision.user));
        }
    }
    Some(message)
}
pub fn prompt(item: &Item) -> Option<String> {
    if item.shell || item.pair.pending.is_some() || item.pair.has_questions() {
        return None;
    }
    let rows = item
        .recent
        .iter()
        .filter(|r| r.session == item.conversation && r.delivery.is_some())
        .collect::<Vec<_>>();
    let plan = rows
        .iter()
        .rev()
        .find(|r| r.delivery.as_ref().is_some_and(|v| v["kind"] == "plan"))?;
    let title = clean(&item.name);
    let first = item.first.to_ascii_lowercase();
    // 首句只说“3D”时，允许当前主对话后续已确认的明确 FPS 选择。
    // 仅讨论过或其他会话中的关键词不能把普通项目带入射击生成器。
    let chose_fps = item
        .recent
        .iter()
        .rev()
        .find(|r| {
            r.session == item.conversation && r.decision && {
                let text = r.user.to_ascii_lowercase();
                ["fps", "第一人称射击", "第一人稱射擊"]
                    .iter()
                    .any(|word| text.contains(word))
            }
        })
        .map(|r| r.user.trim().to_ascii_lowercase());
    if chose_fps.as_deref().is_some_and(|s| {
        ["不做", "不要", "取消", "放弃", "no "]
            .iter()
            .any(|n| s.contains(n))
    }) {
        return None;
    }
    let confirmed = chose_fps.as_deref().is_some_and(|s| {
        ["fps", "第一人称射击", "第一人稱射擊"].iter().any(|name| {
            s == *name
                || ["选择", "确认", "改为", "制作", "我要", "就做"]
                    .iter()
                    .any(|v| s.starts_with(&format!("{v}{name}")))
        })
    });
    if !confirmed
        && ![
            "射击",
            "射擊",
            "枪战",
            "槍戰",
            "fps",
            "shooter",
            "shooting",
            "拆弹",
            "拆彈",
            "シューティング",
            "슈팅",
            "disparos",
            "tir à la première personne",
        ]
        .iter()
        .any(|t| first.contains(t))
    {
        return None;
    }
    let mut decisions = pair::earlier_inputs(item);
    for r in rows.iter().rev().take(4).rev().filter(|r| r.decision) {
        if !decisions.contains(&r.user) {
            decisions.push(r.user.clone())
        }
    }
    let mut message = format!(
        "{PREFIX}{title}。请把已讨论的方案落实为可通关的原创战斗关卡，使用combat模式。只设计本关布局与规则，不再追问。用户选择优先。"
    );
    // 优先使用最新整份方案和选择，不把旧轮的未选选项并入规则。
    let proposal = clean(&plan.answer);
    let fits = |s: &str| s.len() + 3 + instructions(s).len() <= 4096;
    let mut parts = Vec::new();
    for decision in decisions.iter().rev() {
        let piece = clean(decision);
        if fits(&format!(
            "{message}{}{}。方案：{proposal}",
            parts.join("。"),
            piece
        )) {
            parts.insert(0, piece);
        }
    }
    message.push_str(&parts.join("。"));
    message.push_str("。方案：");
    message.push_str(&proposal);
    if let Some(row) = rows.last().filter(|r| {
        r.request != plan.request && r.delivery.as_ref().unwrap()["kind"] == "discussion"
    }) {
        let extended = format!("{message}。补充讨论供参考：{}", clean(&row.answer));
        if fits(&extended) {
            message = extended;
        }
    }
    if !fits(&message) {
        return None;
    }
    Some(message)
}
pub fn preflight(projects: &Path, project: Uuid, message: &str) -> Result<()> {
    // 准备阶段只交付摘要和项目标识，不含对话原文。手机最终确认前电脑拿不到正文。
    need(
        requested(message) && message.trim() == message && !message.chars().any(char::is_control),
        "DIALOGUE_PRIVATE",
    )?;
    need(crate::gameplay::blueprint::structure_edit::check(message)
        && crate::gameplay::blueprint::ui_edit::check(message) && crate::gameplay::blueprint::resident_edit::check(message) && crate::gameplay::blueprint::guide_edit::check(message) && crate::gameplay::blueprint::encounter_edit::check(message) && crate::gameplay::blueprint::chain_edit::check(message) && crate::gameplay::blueprint::append::check(message), "DIALOGUE_UNAVAILABLE")?;
    pair::safe(message)?;
    let prompt = format!("{message}。{}", instructions(message));
    need(prompt.len() <= 4096, "DIALOGUE_SIZE")?;
    // 预览阶段不创建任何进程、网络请求或配对文件。确认后由机内任务绑定项目快照。
    need(
        projects.is_dir() && !project.is_nil(),
        "DIALOGUE_UNAVAILABLE",
    )
}

// 只传当前会话中明确的升级要求，不向模型开放对象 ID、文档路径或工程写权限。
const UPDATE: &str = "根据对话调整现有射击关卡：";
const TUNE: &str = "只返回一行紧凑JSON，无解释无围栏。只含以下字段：format固定fps-tune/1，outfit按要求选human_urban、human_desert、human_woodland或keep。enemyWeapons是每名敌人依次持有的武器数组，各项仅mp5、ak47、rail、pulse，按人数给出，超过四人循环，要求不同则不能重复。squad高级战术、shotAudio枪声与爆炸声、ak47玩家额外武器、playerGrenades玩家手雷、enemyGrenades敌方手雷必须各为布尔值。开启手雷后自动带预警和爆炸光效。禁止改变其他配置与地图。";
pub fn tuning(s: &str) -> bool {
    s.starts_with(UPDATE) || s.starts_with(super::actor::PREFIX)
}
pub fn tune_schema() -> String {
    digest(format!("fps-tune/1\n{TUNE}").as_bytes())
}
pub fn tune_prompt(item: &Item) -> Option<String> {
    if item.shell || item.pair.pending.is_some() || item.pair.has_questions() {
        return None;
    }
    let mut iter = item
        .recent
        .iter()
        .rev()
        .filter(|r| r.session == item.conversation && r.delivery.is_some());
    let last = iter.next()?;
    if last.delivery.as_ref()?["kind"] != "plan" {
        return None;
    }
    // 角色只读最新一条真实用户要求。旧方案和模型补充的文件名没有资产选择权。
    #[cfg(gg_android_fps)]
    if super::actor::wants_actor(&last.user) {
        let text = format!("{}{}", super::actor::PREFIX, clean(&last.user));
        return (text.len() + 3 + super::actor::TASK.len() <= 4096).then_some(text);
    }
    let mut text = format!(
        "{UPDATE}以最后要求优先。{}。{}",
        clean(&last.user),
        clean(&last.answer)
    );
    // 若方案分两次讨论，保留上一份需求中的约束；绝不引入其他项目或未完成的轮次。
    if let Some(old) = iter.find(|r| r.delivery.as_ref().is_some_and(|b| b["kind"] == "plan")) {
        let expanded = format!(
            "{UPDATE}先前要求：{}。最新要求与方案：{}",
            clean(&old.user),
            &text[UPDATE.len()..]
        );
        if expanded.len() + TUNE.len() + 3 <= 4096 {
            text = expanded
        }
    }
    (text.len() + TUNE.len() + 3 <= 4096).then_some(text)
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod production_tests;
