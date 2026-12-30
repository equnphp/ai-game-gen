//! 只编辑已确认作者方案中现有向导的居民生活，不增删向导或关卡。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::{encounter::object, resident::Life};
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Set,
    Remove,
}

pub(crate) fn mode(text: &str) -> Option<Mode> {
    let (command, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    match command {
        "设置居民生活" => Some(Mode::Set),
        "移除居民生活" => Some(Mode::Remove),
        _ => None,
    }
}

pub(crate) fn instructions(mode: Mode) -> &'static str {
    match mode {
        Mode::Set => {
            r#"只为已有向导设置居民生活，严格返回一行紧凑JSON，例如{"residents":[{"chapter":1,"faction":"守桥队","rival":"商会","job":"巡守","pace":25}]}。只返回要求变更的关，每关最多一条，chapter必须是已有向导的作者关号；faction、rival、job各1到8字，阵营和对手不同，同阵营对手相同，双方都出场时互为对手；pace是10至60的整数（毫米/步）。未列出的向导保持原样，不增加向导，不返回关卡或其他字段。"#
        }
        Mode::Remove => {
            r#"只移除所有现有居民生活，严格返回{"remove":true}，保留向导、关卡和其他配置，不返回其他字段。"#
        }
    }
}

pub(crate) fn schema(mode: Mode) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-resident/1\n{}", instructions(mode)))
    )
}

pub(super) fn identify(hash: &str) -> Option<Mode> {
    // 已在手机确认的首版提示未写明速度范围，实际字段与校验逻辑一致。只读兼容该确切摘要。
    if hash == "sha256:994b30d5636d23083851dc2973731d07953ed8ec95affef6612b5e92fd43b3c1" {
        return Some(Mode::Set);
    }
    [Mode::Set, Mode::Remove]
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
    let guides = spec.parameters.guides.as_deref().ok_or(BAD)?;
    // 移除生活不能隐式移除具名同伴。先明确清空轮班，再执行原有命令。
    if guides.is_empty()
        || (expected == Mode::Remove
            && (!guides.iter().any(|g| g.life.is_some())
                || guides.iter().any(|g| !g.shifts.is_empty())))
    {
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
    residents: Vec<Row>,
}

// 派生结构体默认可接受位置数组，这里沿用作者文档的对象解析边界。
struct Row {
    chapter: u16,
    faction: String,
    rival: String,
    job: String,
    pace: u16,
}
impl<'de> Deserialize<'de> for Row {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            chapter: u16,
            faction: String,
            rival: String,
            job: String,
            pace: u16,
        }
        let row: Fields = object(deserializer)?;
        Ok(Self {
            chapter: row.chapter,
            faction: row.faction,
            rival: row.rival,
            job: row.job,
            pace: row.pace,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    remove: bool,
}

pub(super) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<Spec> {
    let ReceiptSchema::Resident(mode) = revision else {
        return Err(BAD);
    };
    if answer.len() > 2048 || !answer.trim_start().starts_with('{') {
        return Err(BAD);
    }
    let mut spec = base(text, mode)?;
    let old = spec.clone();
    let guides = spec.parameters.guides.as_mut().ok_or(BAD)?;
    match mode {
        Mode::Set => {
            let Reply { residents } = serde_json::from_str(answer).map_err(|_| BAD)?;
            if residents.is_empty() || residents.len() > 32 {
                return Err(BAD);
            }
            let mut seen = BTreeSet::new();
            for row in residents {
                if !seen.insert(row.chapter) {
                    return Err(BAD);
                }
                let guide = guides
                    .iter_mut()
                    .find(|g| g.chapter == row.chapter)
                    .ok_or(BAD)?;
                guide.life = Some(Life {
                    faction: row.faction,
                    rival: row.rival,
                    job: row.job,
                    pace: row.pace,
                    // 修改职业时，保留作者在工作流设置的本区人口。
                    residents: guide.life.as_ref().map_or(1, |l| l.residents),
                });
            }
        }
        Mode::Remove => {
            if !serde_json::from_str::<Removal>(answer)
                .map_err(|_| BAD)?
                .remove
            {
                return Err(BAD);
            }
            for guide in guides {
                guide.life = None;
            }
        }
    }
    if spec == old {
        return Err(BAD);
    }
    // 文本、速度、阵营关系与向导排序由最终作者方案的统一校验决定。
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
        all["parameters"] = json!({"guides":[
            {"chapter":1,"speaker":"林舟","greeting":"欢迎。","topics":[{"label":"问路","reply":"向右走。"}]},
            {"chapter":2,"speaker":"小安","greeting":"你好。","topics":[{"label":"安全","reply":"小心。"}]}
        ]});
        serde_json::from_value(all).unwrap()
    }
    fn bound(command: &str, spec: &Spec) -> String {
        format!(
            "{command}：按要求{PRIOR}{}{MARK}2",
            serde_json::to_string(spec).unwrap()
        )
    }
    fn answer(chapter: u16) -> String {
        json!({"residents":[{"chapter":chapter,"faction":"守桥队","rival":"商会","job":"巡守","pace":25}]}).to_string()
    }

    #[test]
    fn partial_changes_preserve_other_guides_and_removal_keeps_them() {
        let old = original();
        let second = resolve(
            &bound("设置居民生活", &old),
            &answer(2),
            ReceiptSchema::Resident(Mode::Set),
        )
        .unwrap();
        let both = resolve(
            &bound("设置居民生活", &second),
            &answer(1),
            ReceiptSchema::Resident(Mode::Set),
        )
        .unwrap();
        assert_eq!(
            both.parameters.guides.as_ref().unwrap()[1],
            second.parameters.guides.as_ref().unwrap()[1]
        );
        assert_eq!(
            both.parameters.guides.as_ref().unwrap()[0].speaker,
            old.parameters.guides.as_ref().unwrap()[0].speaker
        );
        let cleared = resolve(
            &bound("移除居民生活", &both),
            r#"{"remove":true}"#,
            ReceiptSchema::Resident(Mode::Remove),
        )
        .unwrap();
        assert_eq!(cleared, old);
    }

    #[test]
    fn scope_noop_and_identity_are_checked() {
        let old = original();
        let prompt = bound("设置居民生活", &old);
        assert!(check(&prompt));
        assert!(!check(&prompt.replace("基线 v2", "基线 v02")));
        assert!(!check(&bound("移除居民生活", &old)));
        assert!(mode("设置居民生活： ").is_none());
        assert_eq!(identify(&schema(Mode::Set)), Some(Mode::Set));
        assert_ne!(schema(Mode::Set), schema(Mode::Remove));
        assert_eq!(
            identify("sha256:994b30d5636d23083851dc2973731d07953ed8ec95affef6612b5e92fd43b3c1"),
            Some(Mode::Set)
        );
        assert!(resolve(&prompt, &answer(3), ReceiptSchema::Resident(Mode::Set)).is_err());
        assert!(resolve(&prompt, &answer(1), ReceiptSchema::Resident(Mode::Remove)).is_err());
        let next = resolve(&prompt, &answer(1), ReceiptSchema::Resident(Mode::Set)).unwrap();
        assert!(
            resolve(
                &bound("设置居民生活", &next),
                &answer(1),
                ReceiptSchema::Resident(Mode::Set)
            )
            .is_err()
        );
    }

    #[test]
    fn closed_object_and_unique_rows_are_required() {
        let prompt = bound("设置居民生活", &original());
        for bad in [
            r#"{"residents":[]}"#,
            r#"{"residents":[[1,"守桥队","商会","巡守",25]]}"#,
            r#"{"residents":[{"chapter":1,"chapter":1,"faction":"守桥队","rival":"商会","job":"巡守","pace":25}]}"#,
            r#"{"residents":[{"chapter":1,"faction":"守桥队","rival":"商会","job":"巡守","pace":25,"extra":1}]}"#,
            r#"{"residents":[{"chapter":1,"faction":"守桥队","rival":"商会","job":"巡守","pace":25},{"chapter":1,"faction":"守桥队","rival":"商会","job":"巡守","pace":25}]}"#,
            r#"{"residents":[{"chapter":true,"faction":"守桥队","rival":"商会","job":"巡守","pace":25}]}"#,
            r#"{"residents":[],"extra":1}"#,
        ] {
            assert!(resolve(&prompt, bad, ReceiptSchema::Resident(Mode::Set)).is_err());
        }
        assert!(
            resolve(
                &prompt,
                &" ".repeat(2049),
                ReceiptSchema::Resident(Mode::Set)
            )
            .is_err()
        );
    }
}
