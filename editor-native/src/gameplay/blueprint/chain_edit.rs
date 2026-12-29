//! 只允许对确认过的完整配置安装任务链，模型无权改关卡、替用户采用或写入运行进度。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::chain::Step;
use serde::Deserialize;
use sha2::{Digest, Sha256};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Create,
    ReplaceQuest,
    Update,
    Remove,
}
pub(crate) fn mode(text: &str) -> Option<Mode> {
    let (cmd, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    match cmd {
        "设置任务链" | "新增任务链" | "CHAIN" => Some(Mode::Create),
        "替换委托为任务链" | "REPLACE QUEST" => Some(Mode::ReplaceQuest),
        "调整任务链" | "修改任务链" | "UPDATE CHAIN" => Some(Mode::Update),
        "移除任务链" | "REMOVE CHAIN" => Some(Mode::Remove),
        _ => None,
    }
}
macro_rules! task {
    ($action:literal)=>{concat!($action,r#"。只回一行紧凑JSON，例如{"steps":[{"chapter":1,"goal":"kill","count":1,"xp":50},{"chapter":2,"goal":"collect","count":1,"xp":50},{"chapter":2,"goal":"deliver","count":1,"xp":100}]}。只返回steps，手机合并原案。2至16步，按关号chapter从1递增，可跳关。第一关是顶层，其后按chapters排列。count正整数，每步xp为1至500。kill击倒不同守卫，collect收信，deliver过关交信并消耗先前collect的库存，clear通关固定count为1。每关只可一项，或先kill或collect再接一项deliver或clear。不得超出本关实际数量。不改关卡，不保留旧委托，不解释。"#)};
}
pub(crate) fn instructions(m: Mode) -> &'static str {
    match m {
        Mode::Create => task!("为现有关卡新建有序任务链"),
        Mode::ReplaceQuest => task!("按请求将旧委托替换为有序任务链"),
        Mode::Update => task!("按请求调整原任务链，回传全部步骤，未指明处保持原值"),
        Mode::Remove => r#"只移除当前任务链，严格返回{"remove":true}，不写关卡、解释或其他字段。"#,
    }
}
pub(crate) fn schema(m: Mode) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-chain/1\n{}", instructions(m)))
    )
}
pub(super) fn identify(hash: &str) -> Option<Mode> {
    [Mode::Create, Mode::ReplaceQuest, Mode::Update, Mode::Remove]
        .into_iter()
        .find(|m| hash == schema(*m))
}
fn base(text: &str, m: Mode) -> Result<Spec> {
    let (body, version) = text.rsplit_once(MARK).ok_or(BAD)?;
    let (request, raw) = body.rsplit_once(PRIOR).ok_or(BAD)?;
    if mode(request) != Some(m) || version.parse::<u64>().map_err(|_| BAD)?.to_string() != version {
        return Err(BAD);
    }
    let spec: Spec = serde_json::from_str(raw).map_err(|_| BAD)?;
    spec.validate()?;
    let p = &spec.parameters;
    let matches_prior = match m {
        Mode::Create => !p.has_quest() && p.quest_chain.is_none(),
        Mode::ReplaceQuest => p.has_quest(),
        Mode::Update | Mode::Remove => p.quest_chain.is_some(),
    };
    if !matches_prior || serde_json::to_string(&spec).map_err(|_| BAD)? != raw {
        return Err(BAD);
    }
    Ok(spec)
}
pub(crate) fn check(text: &str) -> bool {
    mode(text).is_none_or(|m| base(text, m).is_ok())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Steps {
    steps: Vec<Step>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    remove: bool,
}

pub(super) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<Spec> {
    let ReceiptSchema::Chain(m) = revision else {
        return Err(BAD);
    };
    if answer.len() > 2048 {
        return Err(BAD);
    }
    // serde 还可将某些结构体从位置数组读取。协议只接受有字段名的对象，目标必须是小写字符串。
    let raw: serde_json::Value = serde_json::from_str(answer).map_err(|_| BAD)?;
    if !raw.is_object()
        || (m != Mode::Remove
            && !raw["steps"].as_array().is_some_and(|rows| {
                rows.iter()
                    .all(|item| item.is_object() && item["goal"].is_string())
            }))
    {
        return Err(BAD);
    }
    let mut spec = base(text, m)?;
    let p = &mut spec.parameters;
    if m == Mode::Remove {
        if !serde_json::from_str::<Removal>(answer)
            .map_err(|_| BAD)?
            .remove
        {
            return Err(BAD);
        }
        p.quest_chain = None;
    } else {
        let Steps { steps } = serde_json::from_str(answer).map_err(|_| BAD)?;
        if p.quest_chain.as_ref() == Some(&steps) {
            return Err(BAD);
        }
        if m == Mode::ReplaceQuest {
            p.quest_kills = None;
            p.quest_letters = None;
            p.quest_xp = None;
        }
        p.quest_chain = Some(steps);
    }
    spec.validate()?;
    Ok(spec)
}
