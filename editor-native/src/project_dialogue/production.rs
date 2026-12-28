//! 仅从本项目核实过的回合提取制作要求。实际玩法仍须由模型生成、Core 校验并经用户采用。
use super::{Item, pair};
use crate::{
    job_store::{Result, digest, need},
    opencode_session::{ops_requested, system_task},
};
use serde_json::json;
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use uuid::Uuid;
pub const TASK: &str = include_str!("playable.txt");
pub fn schema() -> String {
    digest(format!("fps/1\n{TASK}").as_bytes())
}
pub fn instructions(text: &str) -> &'static str {
    if requested(text) && !ops_requested(text) {
        TASK
    } else {
        system_task(text)
    }
}
const PREFIX: &str = "按对话制作3D射击试玩：";
pub fn requested(text: &str) -> bool {
    text.starts_with(PREFIX)
}
fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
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
    if ![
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
    pair::safe(message)?;
    let prompt = format!("{message}。{}", instructions(message));
    need(prompt.len() <= 4096, "DIALOGUE_SIZE")?;
    let offer = pair::offer(projects)?;
    let raw = digest(prompt.as_bytes());
    let ops = ops_requested(message);
    let binding = if ops {
        digest(format!("{}\n{raw}", crate::opencode_session::OPS_SCHEMA).as_bytes())
    } else {
        digest(format!("{}\n{raw}", schema()).as_bytes())
    };
    let data = json!({"schema":"gg-dialogue-playable/1","offer":offer,"project":project,"task":if ops{"ops"}else{"range"},"promptHash":binding});
    let dir = projects.parent().ok_or("DIALOGUE_UNAVAILABLE")?;
    let tmp = dir.join(format!("dialogue-{}.pending", offer.offer_id));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|_| "DIALOGUE_UNAVAILABLE")?;
    file.write_all(data.to_string().as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(tmp, dir.join(format!("dialogue-{}.game", offer.offer_id))))
        .map_err(|_| "DIALOGUE_UNAVAILABLE".into())
}
