//! 仅按用户确认的原案编辑一个作者关的场景向导。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::guide::{Guide, MAX_CAST, MAX_SHIFTS, REGION_COUNT, Shift};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    SetOne,
    RemoveOne,
    AddShifts,
    SetShifts,
    ClearShifts,
}

// 只从确认的命令标题取关号，正文和模型回执不能替换编辑目标。
fn scope(text: &str) -> Option<(Mode, u16)> {
    let (cmd, _) = text.split_once(['：', ':'])?;
    let (mode, number) = if let Some(tail) = cmd.strip_suffix("居民轮班") {
        if let Some(n) = tail
            .strip_prefix("追加第")
            .or_else(|| tail.strip_prefix("新增第"))
        {
            (Mode::AddShifts, n.strip_suffix('关')?)
        } else if let Some(n) = tail
            .strip_prefix("设置第")
            .or_else(|| tail.strip_prefix("调整第"))
        {
            (Mode::SetShifts, n.strip_suffix('关')?)
        } else {
            (
                Mode::ClearShifts,
                tail.strip_prefix("移除第")?.strip_suffix('关')?,
            )
        }
    } else if let Some(tail) = cmd
        .strip_prefix("设置第")
        .or_else(|| cmd.strip_prefix("调整第"))
    {
        (Mode::SetOne, tail.strip_suffix("关场景向导")?)
    } else {
        (
            Mode::RemoveOne,
            cmd.strip_prefix("移除第")?.strip_suffix("关场景向导")?,
        )
    };
    let chapter = number
        .parse::<u16>()
        .ok()
        .filter(|n| n.to_string() == number)
        .or_else(|| {
            let digit = |c: char| {
                "一二三四五六七八九"
                    .chars()
                    .position(|n| n == c)
                    .map(|n| (n + 1) as u16)
            };
            let chars: Vec<_> = number.chars().collect();
            match chars.as_slice() {
                ['十'] => Some(10),
                [n] => digit(*n),
                ['十', n] => Some(10 + digit(*n)?),
                [n, '十'] => Some(digit(*n)? * 10),
                [n, '十', m] => Some(digit(*n)? * 10 + digit(*m)?),
                _ => None,
            }
        })?;
    (1..=32).contains(&chapter).then_some((mode, chapter))
}

pub(crate) fn mode(text: &str) -> Option<Mode> {
    let (_, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    scope(text).map(|(mode, _)| mode)
}

pub(crate) fn instructions(mode: Mode) -> &'static str {
    match mode {
        Mode::AddShifts => {
            r#"只追加指定关的换班居民。只返回一行JSON，如{"shifts":[{"speaker":"小帆","greeting":"早安","topics":[{"label":"问路","reply":"沿河走。"}],"life":{"faction":"守桥队","rival":"商会","job":"医师","pace":20}}]}。只列新角色，不返回主向导、已有班次和关号。每关最多7个换班居民，名字不重复；阵营与对手沿用同盟配置，职业、名字和话题各1至8字，话题1至2个，问候和回答各1至40字，步速整数10到60。"#
        }
        Mode::SetShifts => {
            r#"只重设指定关的全部换班居民，不包含主向导。只返回一行JSON，如{"shifts":[{"speaker":"小帆","greeting":"早安","topics":[{"label":"问路","reply":"沿河走。"}],"life":{"faction":"守桥队","rival":"商会","job":"医师","pace":20}}]}。1至7人，名字不重复；阵营与对手沿用同盟配置，职业、名字和话题各1至8字，话题1至2个，问候和回答各1至40字，步速整数10到60。禁止返回关号和主向导。"#
        }
        Mode::ClearShifts => r#"只清空指定关的换班居民，保留主向导。严格返回{"remove":true}。"#,
        Mode::SetOne => {
            r#"只编辑用户指定的一关，严格返回一行紧凑JSON，例如{"guides":[{"chapter":1,"speaker":"林舟","greeting":"前方有路。","topics":[{"label":"问路","reply":"向右前进。"}]}]}。guides必须恰好一条，chapter必须等于指定作者关号；speaker和label各1至8字，greeting和reply各1至40字，topics为1或2个不同名称的话题。不改关卡、任务、出口或其他向导。"#
        }
        Mode::RemoveOne => {
            r#"只移除用户指定关的场景向导，严格返回{"remove":true}；不要返回其他字段或修改其他关卡。"#
        }
    }
}

pub(crate) fn schema(mode: Mode) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-guide/1\n{}", instructions(mode)))
    )
}

pub(super) fn identify(hash: &str) -> Option<Mode> {
    [
        Mode::SetOne,
        Mode::RemoveOne,
        Mode::AddShifts,
        Mode::SetShifts,
        Mode::ClearShifts,
    ]
    .into_iter()
    .find(|m| hash == schema(*m))
}

fn base(text: &str, expected: Mode) -> Result<Spec> {
    let (body, version) = text.rsplit_once(MARK).ok_or(BAD)?;
    let (request, raw) = body.rsplit_once(PRIOR).ok_or(BAD)?;
    if mode(request) != Some(expected)
        || version.parse::<u64>().map_err(|_| BAD)?.to_string() != version
    {
        return Err(BAD);
    }
    let spec: Spec = serde_json::from_str(raw).map_err(|_| BAD)?;
    spec.validate()?;
    if serde_json::to_string(&spec).map_err(|_| BAD)? != raw {
        return Err(BAD);
    }
    let (_, chapter) = scope(request).ok_or(BAD)?;
    if usize::from(chapter) > spec.chapters.len() + 1
        || !matches!(spec.level(usize::from(chapter) - 1).genre, 4 | 5 | 15)
    {
        return Err(BAD);
    }
    let rows = spec.parameters.guides.as_deref().unwrap_or_default();
    let primary = rows.iter().find(|row| row.chapter == chapter);
    let present = primary.is_some();
    let cast: usize = rows.iter().map(|g| 1 + g.shifts.len()).sum();
    let allowed = match expected {
        // 主向导的旧命令不能连带删除其他居民。
        Mode::RemoveOne => primary.is_some_and(|g| g.shifts.is_empty()),
        Mode::SetOne if request.starts_with("调整第") => present,
        Mode::SetOne => present || (rows.len() < usize::from(REGION_COUNT) && cast < MAX_CAST),
        Mode::ClearShifts => primary.is_some_and(|g| !g.shifts.is_empty()),
        Mode::SetShifts => primary.is_some_and(|g| g.life.is_some()),
        Mode::AddShifts => primary.is_some_and(|g| {
            g.life.is_some() && g.shifts.len() + 1 < MAX_SHIFTS && cast < MAX_CAST
        }),
    };
    if !allowed {
        return Err(BAD);
    }
    Ok(spec)
}

pub(crate) fn check(text: &str) -> bool {
    mode(text).is_none_or(|mode| base(text, mode).is_ok())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    guides: Vec<Guide>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Roster {
    shifts: Vec<Shift>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    remove: bool,
}

pub(super) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<Spec> {
    let ReceiptSchema::Guide(mode) = revision else {
        return Err(BAD);
    };
    if answer.len() > 2048 || !answer.trim_start().starts_with('{') {
        return Err(BAD);
    }
    let mut spec = base(text, mode)?;
    let (_, chapter) = scope(
        text.rsplit_once(MARK)
            .ok_or(BAD)?
            .0
            .rsplit_once(PRIOR)
            .ok_or(BAD)?
            .0,
    )
    .ok_or(BAD)?;
    match mode {
        Mode::SetShifts | Mode::AddShifts | Mode::ClearShifts => {
            // 模型不提供关号、身份或人口预算。只触碰用户明确选中的一关轮班表。
            let lead = spec
                .parameters
                .guides
                .as_mut()
                .ok_or(BAD)?
                .iter_mut()
                .find(|g| g.chapter == chapter)
                .ok_or(BAD)?;
            let mut shifts = Vec::new();
            if mode == Mode::ClearShifts {
                if !serde_json::from_str::<Removal>(answer)
                    .map_err(|_| BAD)?
                    .remove
                {
                    return Err(BAD);
                }
            } else {
                let list = serde_json::from_str::<Roster>(answer)
                    .map_err(|_| BAD)?
                    .shifts;
                if list.is_empty() || list.len() >= MAX_SHIFTS {
                    return Err(BAD);
                }
                if mode == Mode::AddShifts {
                    shifts.clone_from(&lead.shifts);
                }
                shifts.extend(list.into_iter().map(Shift::into_guide));
                if shifts.len() >= MAX_SHIFTS {
                    return Err(BAD);
                }
            }
            let old = std::mem::replace(&mut lead.shifts, shifts);
            lead.rebind(chapter);
            if lead.shifts == old {
                return Err(BAD);
            }
            // 先将现有普通槽位转为具名居民，人口不足时才提高下限。清空名单不会删除普通人口。
            let life = lead.life.as_mut().ok_or(BAD)?;
            life.residents = life.residents.max(1 + lead.shifts.len() as u16);
        }
        Mode::RemoveOne => {
            if !serde_json::from_str::<Removal>(answer)
                .map_err(|_| BAD)?
                .remove
            {
                return Err(BAD);
            }
            let rows = spec.parameters.guides.as_mut().ok_or(BAD)?;
            rows.retain(|row| row.chapter != chapter);
            if rows.is_empty() {
                spec.parameters.guides = None;
            }
        }
        Mode::SetOne => {
            // 使用作者文档的闭合对象解析，避免回执和恢复时的字段解释不同。
            let Reply { mut guides } = serde_json::from_str(answer).map_err(|_| BAD)?;
            if guides.len() != 1 || guides[0].chapter != chapter {
                return Err(BAD);
            }
            let mut row = guides.pop().ok_or(BAD)?;
            // 修改台词不能借机创建、清空或替换阵营。
            if row.life.is_some() || !row.shifts.is_empty() {
                return Err(BAD);
            }
            let mut rows = spec.parameters.guides.clone().unwrap_or_default();
            match rows.binary_search_by_key(&chapter, |item| item.chapter) {
                Ok(pos) => {
                    row.life = rows[pos].life.clone();
                    row.shifts.clone_from(&rows[pos].shifts);
                    rows[pos] = row
                }
                Err(pos) => rows.insert(pos, row),
            }
            if spec.parameters.guides.as_ref() == Some(&rows) {
                return Err(BAD);
            }
            spec.parameters.guides = Some(rows);
        }
    }
    // 以完整合并后作者规则校验文本、话题、排序和场景类型。
    spec.validate()?;
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn original() -> Spec {
        let level =
            json!({"title":"山径","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2});
        let mut all = level.clone();
        all["chapters"] = json!([level.clone(), level]);
        serde_json::from_value(all).unwrap()
    }
    fn bound(cmd: &str, spec: &Spec) -> String {
        format!(
            "{cmd}：按要求{PRIOR}{}{MARK}2",
            serde_json::to_string(spec).unwrap()
        )
    }
    fn guide(chapter: u16, text: &str) -> String {
        json!({"guides":[{"chapter":chapter,"speaker":"林舟","greeting":text,
            "topics":[{"label":"问路","reply":"向右走。"}]}]})
        .to_string()
    }

    #[test]
    fn scoped_set_update_and_remove_preserve_other_chapters() {
        let old = original();
        let first = resolve(
            &bound("设置第1关场景向导", &old),
            &guide(1, "欢迎。"),
            ReceiptSchema::Guide(Mode::SetOne),
        )
        .unwrap();
        let full = resolve(
            &bound("设置第三关场景向导", &first),
            &guide(3, "向前。"),
            ReceiptSchema::Guide(Mode::SetOne),
        )
        .unwrap();
        assert_eq!(
            full.parameters.guides.as_ref().unwrap()[0],
            first.parameters.guides.as_ref().unwrap()[0]
        );
        let changed = resolve(
            &bound("调整第3关场景向导", &full),
            &guide(3, "小心。"),
            ReceiptSchema::Guide(Mode::SetOne),
        )
        .unwrap();
        let removed = resolve(
            &bound("移除第三关场景向导", &changed),
            r#"{"remove":true}"#,
            ReceiptSchema::Guide(Mode::RemoveOne),
        )
        .unwrap();
        assert_eq!(removed, first);
        let bare = resolve(
            &bound("移除第1关场景向导", &removed),
            r#"{"remove":true}"#,
            ReceiptSchema::Guide(Mode::RemoveOne),
        )
        .unwrap();
        assert_eq!(bare, old);
    }

    #[test]
    fn command_base_schema_and_noop_are_checked() {
        let old = original();
        assert!(mode("设置场景向导：全部").is_none());
        assert!(mode("设置第01关场景向导：内容").is_none());
        assert_eq!(mode("设置第三十二关场景向导：内容"), Some(Mode::SetOne));
        assert!(mode("设置第三十三关场景向导：内容").is_none());
        assert!(!check(&bound("调整第1关场景向导", &old)));
        assert!(!check(&bound("移除第1关场景向导", &old)));
        assert!(!check(&bound("设置第4关场景向导", &old)));
        let mut non_platform = old.clone();
        non_platform.chapters[0].genre = 7;
        assert!(!check(&bound("设置第2关场景向导", &non_platform)));
        assert!(!check(
            &bound("设置第1关场景向导", &old).replace("基线 v2", "基线 v02")
        ));
        assert_eq!(identify(&schema(Mode::SetOne)), Some(Mode::SetOne));
        assert_ne!(schema(Mode::SetOne), schema(Mode::RemoveOne));
        let first = resolve(
            &bound("设置第1关场景向导", &old),
            &guide(1, "欢迎。"),
            ReceiptSchema::Guide(Mode::SetOne),
        )
        .unwrap();
        assert!(
            resolve(
                &bound("调整第1关场景向导", &first),
                &guide(1, "欢迎。"),
                ReceiptSchema::Guide(Mode::SetOne)
            )
            .is_err()
        );
        assert!(
            resolve(
                &bound("调整第1关场景向导", &first),
                &guide(2, "再见。"),
                ReceiptSchema::Guide(Mode::SetOne)
            )
            .is_err()
        );
        assert!(
            resolve(
                &bound("移除第1关场景向导", &first),
                r#"{"remove":false}"#,
                ReceiptSchema::Guide(Mode::RemoveOne)
            )
            .is_err()
        );
    }

    #[test]
    fn reply_rejects_arrays_extra_rows_and_unknown_fields() {
        let old = original();
        let prompt = bound("设置第1关场景向导", &old);
        let revision = ReceiptSchema::Guide(Mode::SetOne);
        for bad in [
            r#"[[[1,"林舟","欢迎",[["问路","向右"]]]]]"#,
            r#"{"guides":[[1,"林舟","欢迎",[{"label":"问路","reply":"向右"}]]]}"#,
            r#"{"guides":[{"chapter":1,"speaker":"林舟","greeting":"欢迎","topics":[["问路","向右"]]}]}"#,
            r#"{"guides":[{"chapter":1,"speaker":"林舟","greeting":"欢迎","topics":[{"label":"问路","reply":"向右","extra":1}]}]}"#,
            r#"{"guides":[{"chapter":1,"speaker":"林舟","speaker":"林舟","greeting":"欢迎","topics":[{"label":"问路","reply":"向右"}]}]}"#,
            r#"{"guides":[],"guides":[]}"#,
            r#"{"guides":[{"chapter":1,"speaker":"林舟","greeting":"欢迎","topics":[{"label":"问路","reply":"向右"}]},{"chapter":2,"speaker":"林舟","greeting":"欢迎","topics":[{"label":"问路","reply":"向右"}]}]}"#,
        ] {
            assert!(resolve(&prompt, bad, revision).is_err());
        }
        assert!(resolve(&prompt, &" ".repeat(2049), revision).is_err());
    }
}
