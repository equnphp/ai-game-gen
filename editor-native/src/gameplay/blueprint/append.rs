//! 小回执只描述一关。原配置来自发起时用户确认的消息，不能从可变的当前界面补齐。
use super::{BAD, ReceiptSchema, Result, Spec};
use crate::gameplay::quest::Plan;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub(crate) const PRIOR: &str = "。当前设置为";
pub(crate) const MARK: &str = "。试玩基线 v";

const ADD: &str = concat!(
    r#"只回一行紧凑JSON，仅新增一关，例如{"chapter":{"title":"海岸","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,"parameters":{"pickups":1}}}。旧关与委托由手机保留，禁止回传、嵌套或修改。"#,
    chapter_fields!(), escort_field!(), party_field!()
);
const WITH_QUEST: &str = concat!(
    r#"只回一行紧凑JSON，只写新增一关和全局委托，例如{"chapter":{"title":"海岸","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,"parameters":{"pickups":1}},"quest":{"kills":1,"letters":1,"xp":200}}。旧关由手机保留，不要回传。quest里击倒kills和收信letters均为正整数，至少选一，不超全程可达量，经验xp必填1-500。"#,
    chapter_fields!(), escort_field!(), party_field!()
);

pub(crate) fn mode(text: &str) -> Option<bool> {
    let (cmd, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    match cmd {
        "追加关卡" | "追加一关" | "APPEND" => Some(false),
        "追加关卡并新增委托" | "APPEND+QUEST" => Some(true),
        _ => None,
    }
}
pub(crate) fn instructions(quest: bool) -> &'static str {
    if quest { WITH_QUEST } else { ADD }
}
pub(crate) fn schema(quest: bool) -> String {
    identity(instructions(quest))
}
pub(super) fn escort(quest: bool) -> String {
    identity(instructions(quest).strip_suffix(party_field!()).expect("三人护卫指令版本"))
}
pub(super) fn before_escort(quest: bool) -> String {
    identity(instructions(quest).strip_suffix(concat!(escort_field!(), party_field!())).expect("追加关卡指令版本"))
}
fn identity(prompt: &str) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-append/1\n{prompt}"))
    )
}

// 仅接受原样绑定的配置和版本。纯相机说明、空白工程或一次加入两个委托均不能发起。
pub(crate) fn prior(text: &str, quest: bool) -> Result<Spec> {
    let (body, version) = text.rsplit_once(MARK).ok_or(BAD)?;
    let (request, raw) = body.rsplit_once(PRIOR).ok_or(BAD)?;
    if mode(request) != Some(quest)
        || version.parse::<u64>().map_err(|_| BAD)?.to_string() != version
    {
        return Err(BAD);
    }
    let old: Spec = serde_json::from_str(raw).map_err(|_| BAD)?;
    old.validate()?;
    // 新增一关会把原末关的结局悄悄改成转场。先要求独立移除末关结局，避免发出必败请求。
    if old.parameters.encounters.as_ref().is_some_and(|v| {
        v.last()
            .is_some_and(|e| usize::from(e.chapter) == old.chapters.len() + 1)
    }) || old.chapters.len() >= 31
        || (quest && (old.parameters.has_quest() || old.parameters.quest_chain.is_some()))
        || serde_json::to_string(&old).map_err(|_| BAD)? != raw
    {
        return Err(BAD);
    }
    Ok(old)
}
pub(crate) fn check(text: &str) -> bool {
    mode(text).is_none_or(|quest| prior(text, quest).is_ok())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Addition {
    chapter: Spec,
    #[serde(default, deserialize_with = "present")]
    quest: Option<Plan>,
}
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Plan>, D::Error> {
    Plan::deserialize(d).map(Some)
}

fn merge(prior: &Spec, answer: &str, with_quest: bool) -> Result<Spec> {
    prior.validate()?;
    // 新增量协议只允许一份完整 JSON，不继承全案旧回执的 Markdown 围栏兼容行为。
    if answer.len() > 2048 {
        return Err(BAD);
    }
    let Addition { chapter, quest } = serde_json::from_str(answer).map_err(|_| BAD)?;
    if quest.is_some() != with_quest
        || !chapter.chapters.is_empty()
        || chapter.parameters.has_quest()
        || chapter.parameters.quest_chain.is_some()
        || chapter.parameters.encounters.is_some()
        || chapter.parameters.guides.is_some()
    {
        return Err(BAD);
    }
    let mut next = prior.clone();
    next.chapters.push(chapter);
    if let Some(q) = quest {
        if next.parameters.has_quest() || next.parameters.quest_chain.is_some() {
            return Err(BAD);
        }
        next.parameters.quest_kills = (q.kills > 0).then_some(q.kills);
        next.parameters.quest_letters = (q.letters > 0).then_some(q.letters);
        next.parameters.quest_xp = Some(q.xp);
    }
    // 目标数量、战斗字段适用性和展开后的幕数均以合并后的全案为准。
    next.validate()?;
    Ok(next)
}

pub(crate) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<Spec> {
    if super::resident_edit::mode(text).is_some() || matches!(revision,ReceiptSchema::Resident(_)) {
        return super::resident_edit::resolve(text,answer,revision);
    }
    if super::guide_edit::mode(text).is_some() || matches!(revision, ReceiptSchema::Guide(_)) {
        return super::guide_edit::resolve(text, answer, revision);
    }
    if super::encounter_edit::mode(text).is_some()
        || matches!(revision, ReceiptSchema::Encounter(_))
    {
        return super::encounter_edit::resolve(text, answer, revision);
    }
    if super::chain_edit::mode(text).is_some() || matches!(revision, ReceiptSchema::Chain(_)) {
        return super::chain_edit::resolve(text, answer, revision);
    }
    match (mode(text), revision) {
        (Some(q), ReceiptSchema::Append(granted)) if q == granted => {
            merge(&prior(text, q)?, answer, q)
        }
        (Some(q), ReceiptSchema::BeforeEscortAppend(granted) | ReceiptSchema::EscortAppend(granted)) if q == granted => {
            let max = if matches!(revision, ReceiptSchema::EscortAppend(_)) { 3 } else { 2 };
            let spec = merge(&prior(text, q)?, answer, q)?;
            if spec.chapters.last().is_some_and(|l| l.parameters.squad.is_some_and(|n| n > max)) {
                return Err(BAD);
            }
            Ok(spec)
        }
        (Some(_), _) | (_, ReceiptSchema::EscortAppend(_) | ReceiptSchema::Append(_) | ReceiptSchema::BeforeEscortAppend(_)) => Err(BAD),
        _ => {
            let mut spec = super::parse_receipt(answer, revision)?;
            // 旧协议只允许模型调整关卡，不允许它删链。按请求发出时的设置恢复原链并复核容量。
            if matches!(revision, ReceiptSchema::Current | ReceiptSchema::Escort | ReceiptSchema::Quest)
                && let Some((body, _)) = text.rsplit_once(MARK)
                && let Some((_, raw)) = body.rsplit_once(PRIOR)
                && raw.starts_with('{')
            {
                let prior: Spec = serde_json::from_str(raw).map_err(|_| BAD)?;
                // 全案指令无权删除对话或改道。合并后再核对每个目的地、必做任务和容量。
                spec.parameters.guides = prior.parameters.guides;
                spec.parameters.encounters = prior.parameters.encounters;
                spec.parameters.quest_chain = prior.parameters.quest_chain;
                spec.validate()?;
            }
            Ok(spec)
        }
    }
}

#[cfg(test)]
#[path = "../append_tests.rs"]
mod tests;
