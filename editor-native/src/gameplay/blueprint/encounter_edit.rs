//! 只编辑用户确认的方案中的出口对话，关卡和委托均由本机保留。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::encounter::Encounter;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Create,
    Update,
    Remove,
    SetOne,
    RemoveOne,
    Endings,
}

// 关号固定在用户确认的指令中，模型无权另选目标。只处理独立前缀，避免误读台词中的第 N 关。
fn scope(text: &str) -> Option<(Mode, u16)> {
    let (cmd, _) = text.split_once(['：', ':'])?;
    let (mode, tail) = if let Some(tail) = cmd
        .strip_prefix("设置第")
        .or_else(|| cmd.strip_prefix("调整第"))
    {
        (Mode::SetOne, tail)
    } else {
        (Mode::RemoveOne, cmd.strip_prefix("移除第")?)
    };
    let number = tail.strip_suffix("关剧情对话")?;
    let chapter = number
        .parse::<u16>()
        .ok()
        .filter(|n| n.to_string() == number)
        .or_else(|| {
            "一二三四五六七八九十"
                .chars()
                .position(|n| n.to_string() == number)
                .map(|n| (n + 1) as u16)
        })?;
    (1..=32).contains(&chapter).then_some((mode, chapter))
}

pub(crate) fn mode(text: &str) -> Option<Mode> {
    let (cmd, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    match cmd {
        "设置多结局" | "调整多结局" => Some(Mode::Endings),
        "设置剧情对话" | "NPC" => Some(Mode::Create),
        "调整剧情对话" | "UPDATE NPC" => Some(Mode::Update),
        "移除剧情对话" | "REMOVE NPC" => Some(Mode::Remove),
        _ => scope(text).map(|(m, _)| m),
    }
}

pub(crate) fn instructions(m: Mode) -> &'static str {
    match m {
        Mode::Endings => {
            r#"仅写最后一关的两个不同结局，严格回一行紧凑JSON，例如{"encounters":[{"chapter":3,"speaker":"船长","line":"航程将尽，要到哪里？","choices":[{"label":"返乡","to":0,"epilogue":"归船点亮故乡的灯火。"},{"label":"远航","to":0,"epilogue":"新航线从此连通北岸。"}]}]}。章节号为当前设置中 chapters 条数加一，只有一行对话。名字和选项各1至8字，台词1至40字，两个不同尾声各1至64字。两项to都为0，其他关由手机保留。"#
        }
        Mode::Create => {
            r#"只回一行紧凑JSON，例如{"encounters":[{"chapter":1,"speaker":"林舟","line":"要绕道取信吗？","choices":[{"label":"继续","to":2}]}]}。为现有关卡设置出口对话；只返回encounters，不写关卡或委托。1至8条，chapter从1严格递增。speaker和label各1至8字，line为1至40字。每条1或2项，首项到紧邻下一关，末关首项to为0结束；第二项只能跳到更后实际关，标签不同，不可跳过任务链所在关。"#
        }
        Mode::Update => {
            r#"只回一行紧凑JSON，例如{"encounters":[{"chapter":1,"speaker":"林舟","line":"继续前进？","choices":[{"label":"继续","to":2}]}]}。回传调整后的全部出口对话，未要求处保留原值；不写关卡或委托。1至8条，chapter从1严格递增。speaker和label各1至8字，line为1至40字。每条1或2项，首项到紧邻下一关，末关首项to为0结束；第二项只能跳到更后实际关，标签不同，不可跳过任务链所在关。"#
        }
        Mode::SetOne => {
            r#"只负责指定关卡，严格返回一行JSON，如{"encounters":[{"chapter":1,"speaker":"林舟","line":"走哪边？","choices":[{"label":"走小路","to":2},{"label":"直达","to":3}]}]}。仅一条，chapter必须为用户指定关号。首项去下一关，末关首项到0结束。可选第二项仅去更后实际关，两项名称不同，不能跳过必做任务。人名和选项1至8字，台词1至40字。既有其他关卡由手机保留。"#
        }
        Mode::RemoveOne => {
            r#"只移除用户指定关的剧情对话，严格返回{"remove":true}，其他对话均由手机保留。"#
        }
        Mode::Remove => {
            r#"只移除当前出口对话，严格返回{"remove":true}，不写关卡、委托、解释或其他字段。"#
        }
    }
}

pub(crate) fn schema(m: Mode) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-encounter/1\n{}", instructions(m)))
    )
}

pub(super) fn identify(hash: &str) -> Option<Mode> {
    [
        Mode::Create,
        Mode::Update,
        Mode::Remove,
        Mode::SetOne,
        Mode::RemoveOne,
        Mode::Endings,
    ]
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
    let rows = spec.parameters.encounters.as_deref().unwrap_or_default();
    let allowed = match m {
        Mode::Endings => {
            let terminal = rows.iter().find(|row| usize::from(row.chapter) == spec.chapters.len() + 1);
            (terminal.is_some() || rows.len() < 8)
                && (!request.starts_with("调整多结局") || terminal.is_some_and(|r| r.choices.len() == 2))
        }
        Mode::Create => rows.is_empty(),
        Mode::Remove | Mode::Update => !rows.is_empty(),
        Mode::SetOne | Mode::RemoveOne => {
            let (_, chapter) = scope(request).ok_or(BAD)?;
            let present = rows.iter().any(|row| row.chapter == chapter);
            usize::from(chapter) <= spec.chapters.len() + 1
                && (present
                    || (m == Mode::SetOne && !request.starts_with("调整第") && rows.len() < 8))
        }
    };
    if !allowed || serde_json::to_string(&spec).map_err(|_| BAD)? != raw {
        return Err(BAD);
    }
    Ok(spec)
}

pub(crate) fn check(text: &str) -> bool {
    mode(text).is_none_or(|m| base(text, m).is_ok())
}

// 直接复用作者文档的严格对象解析，避免回执与存档对字段的解释分叉。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    encounters: Vec<Encounter>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    remove: bool,
}

pub(super) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<Spec> {
    let ReceiptSchema::Encounter(m) = revision else {
        return Err(BAD);
    };
    if answer.len() > 2048 {
        return Err(BAD);
    }
    // 结构体派生默认也可从位置数组反序列化，最外层也只接受对象。
    if !answer.trim_start().starts_with('{') {
        return Err(BAD);
    }
    let mut spec = base(text, m)?;
    if matches!(m, Mode::Remove | Mode::RemoveOne) {
        if !serde_json::from_str::<Removal>(answer)
            .map_err(|_| BAD)?
            .remove
        {
            return Err(BAD);
        }
        if m == Mode::RemoveOne {
            let (_, chapter) = scope(text).ok_or(BAD)?;
            let rows = spec.parameters.encounters.as_mut().ok_or(BAD)?;
            rows.retain(|row| row.chapter != chapter);
            if rows.is_empty() {
                spec.parameters.encounters = None;
            }
        } else {
            spec.parameters.encounters = None;
        }
    } else {
        let Reply { mut encounters } = serde_json::from_str(answer).map_err(|_| BAD)?;
        // 只允许独立委派的多结局请求新增尾声，旧协议回执不可借机扩权。
        if m != Mode::Endings && encounters.iter().any(|row|
            row.choices.iter().any(|c| c.epilogue.is_some())
                && !spec.parameters.encounters.as_ref().is_some_and(|rows| rows.contains(row)))
        {
            return Err(BAD);
        }
        if matches!(m, Mode::SetOne | Mode::Endings) {
            let chapter = if m == Mode::Endings {
                if !encounters.first().is_some_and(|r| r.choices.len() == 2
                    && r.choices.iter().all(|c| c.epilogue.is_some())) { return Err(BAD); }
                (spec.chapters.len() + 1) as u16
            } else {
                scope(text).ok_or(BAD)?.1
            };
            if encounters.len() != 1 || encounters[0].chapter != chapter {
                return Err(BAD);
            }
            let row = encounters.pop().ok_or(BAD)?;
            encounters = spec.parameters.encounters.clone().unwrap_or_default();
            match encounters.binary_search_by_key(&chapter, |entry| entry.chapter) {
                Ok(pos) => encounters[pos] = row,
                Err(pos) => encounters.insert(pos, row),
            }
        }
        // 旧版“调整剧情”只能改普通行。模型省略的尾声原样补回，显式降级或替换则拒绝。
        // 用户仍可通过移除末关剧情或移除全部剧情主动删除。
        if m != Mode::Endings && let Some(previous) = spec.parameters.encounters.as_ref()
            .and_then(|rows| rows.last()).filter(|r| r.choices.iter().any(|c| c.epilogue.is_some()))
        {
            match encounters.iter().find(|r| r.chapter == previous.chapter) {
                Some(row) if row != previous => return Err(BAD),
                None if !encounters.is_empty() => encounters.push(previous.clone()),
                None => return Err(BAD),
                _ => {}
            }
        }
        if spec.parameters.encounters.as_ref() == Some(&encounters) {
            return Err(BAD);
        }
        spec.parameters.encounters = Some(encounters);
    }
    // 合并后交给方案校验，不在协议层维护第二套剧情规则。
    spec.validate()?;
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn original() -> Spec {
        let level =
            json!({"title":"关卡","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2});
        let mut book = level.clone();
        book["chapters"] = json!([level.clone(), level]);
        serde_json::from_value(book).unwrap()
    }
    fn bound(prefix: &str, spec: &Spec) -> String {
        format!(
            "{prefix}：按要求{PRIOR}{}{MARK}2",
            serde_json::to_string(spec).unwrap()
        )
    }
    fn valid() -> Value {
        json!({"encounters":[{"chapter":1,"speaker":"林舟","line":"要绕道取信吗？","choices":[{"label":"取信","to":2},{"label":"直达","to":3}]}]})
    }
    fn make(spec: &Spec, value: &Value) -> Result<Spec> {
        resolve(
            &bound("设置剧情对话", spec),
            &value.to_string(),
            ReceiptSchema::Encounter(Mode::Create),
        )
    }

    #[test]
    fn endings_are_a_separate_permission_and_keep_the_earlier_fork() {
        let old = make(&original(), &valid()).unwrap();
        let command = bound("设置多结局", &old);
        let mode = ReceiptSchema::Encounter(Mode::Endings);
        let mut answer = json!({"encounters":[{"chapter":3,"speaker":"船长","line":"下一站？",
            "choices":[{"label":"回家","to":0,"epilogue":"归船进港。"},
                       {"label":"远航","to":0,"epilogue":"发现新大陆。"}]}]});
        assert!(check(&command));
        assert_eq!(ReceiptSchema::identify(&schema(Mode::Endings)), Some(mode));
        let revised = resolve(&command, &answer.to_string(), mode).unwrap();
        assert_eq!(revised.parameters.encounters.as_ref().unwrap()[0],
            old.parameters.encounters.as_ref().unwrap()[0]);
        assert!(resolve(&bound("设置第3关剧情对话", &old), &answer.to_string(),
            ReceiptSchema::Encounter(Mode::SetOne)).is_err());
        let single = r#"{"encounters":[{"chapter":3,"speaker":"船长","line":"旅程结束","choices":[{"label":"结束","to":0}]}]}"#;
        let update = ReceiptSchema::Encounter(Mode::Update);
        assert!(resolve(&bound("调整剧情对话", &revised), single, update).is_err());
        assert!(resolve(&bound("调整第3关剧情对话", &revised), single,
            ReceiptSchema::Encounter(Mode::SetOne)).is_err());
        let mut other = valid();
        other["encounters"][0]["line"] = json!("走哪条路？");
        let kept = resolve(&bound("调整剧情对话", &revised), &other.to_string(), update).unwrap();
        assert_eq!(kept.parameters.encounters.as_ref().unwrap()[1],
            revised.parameters.encounters.as_ref().unwrap()[1]);
        let removed = resolve(&bound("移除第3关剧情对话", &kept), r#"{"remove":true}"#,
            ReceiptSchema::Encounter(Mode::RemoveOne)).unwrap();
        assert_eq!(removed.parameters.encounters.as_ref().unwrap().len(), 1);
        for invalid in [json!(null), json!("归船进港。"), json!(""), json!("字".repeat(65))] {
            let mut v = answer.clone();
            v["encounters"][0]["choices"][1]["epilogue"] = invalid;
            assert!(resolve(&command, &v.to_string(), mode).is_err());
        }
        answer["encounters"][0]["chapter"] = json!(2);
        assert!(resolve(&command, &answer.to_string(), mode).is_err());
    }

    #[test]
    fn single_row_stays_bound_to_the_requested_chapter() {
        let old = make(&original(), &valid()).unwrap();
        let last = r#"{"encounters":[{"chapter":3,"speaker":"守塔人","line":"欢迎。","choices":[{"label":"完成","to":0}]}]}"#;
        let text = bound("设置第三关剧情对话", &old);
        let answer = ReceiptSchema::Encounter(Mode::SetOne);
        assert!(check(&text));
        assert!(!check(&bound("调整第3关剧情对话", &old)));
        assert!(!check(&bound("移除第2关剧情对话", &old)));
        assert!(!check(&bound("设置第4关剧情对话", &old)));
        assert_eq!(ReceiptSchema::identify(&schema(Mode::SetOne)), Some(answer));
        assert!(resolve(&text, &valid().to_string(), answer).is_err());
        let full = resolve(&text, last, answer).unwrap();
        let first = &full.parameters.encounters.as_ref().unwrap()[0];
        assert_eq!(first, &old.parameters.encounters.as_ref().unwrap()[0]);
        let edit = bound("调整第3关剧情对话", &full);
        let changed = resolve(&edit, &last.replace("欢迎", "再会"), answer).unwrap();
        assert_eq!(&changed.parameters.encounters.as_ref().unwrap()[0], first);
        let remove = bound("移除第3关剧情对话", &changed);
        assert_eq!(
            resolve(
                &remove,
                r#"{"remove":true}"#,
                ReceiptSchema::Encounter(Mode::RemoveOne)
            )
            .unwrap(),
            old
        );
        assert!(
            resolve(
                &remove,
                r#"{"remove":true}"#,
                ReceiptSchema::Encounter(Mode::Remove)
            )
            .is_err()
        );
    }

    #[test]
    fn modes_binding_and_schema_are_distinct() {
        for (name, m) in [
            ("设置剧情对话", Mode::Create),
            ("NPC", Mode::Create),
            ("调整剧情对话", Mode::Update),
            ("UPDATE NPC", Mode::Update),
            ("移除剧情对话", Mode::Remove),
            ("REMOVE NPC", Mode::Remove),
        ] {
            assert_eq!(mode(&format!("{name}:内容")), Some(m));
            assert!(mode(&format!("{name}：  ")).is_none());
            assert_eq!(identify(&schema(m)), Some(m));
        }
        assert_ne!(schema(Mode::Create), schema(Mode::Update));
        assert_ne!(schema(Mode::Update), schema(Mode::Remove));
        let prompt = bound("设置剧情对话", &original());
        assert!(check(&prompt));
        assert!(!check(&prompt.replace("基线 v2", "基线 v02")));
        assert!(!check("设置剧情对话：内容"));
        assert!(
            resolve(
                &prompt,
                &valid().to_string(),
                ReceiptSchema::Encounter(Mode::Update)
            )
            .is_err()
        );
    }

    #[test]
    fn create_update_remove_only_change_encounters() {
        let old = original();
        let created = make(&old, &valid()).unwrap();
        let mut stripped = created.clone();
        stripped.parameters.encounters = None;
        assert_eq!(stripped, old);
        assert!(make(&created, &valid()).is_err());
        let mut next = valid();
        next["encounters"][0]["line"] = json!("继续走吗？");
        let updated = resolve(
            &bound("调整剧情对话", &created),
            &next.to_string(),
            ReceiptSchema::Encounter(Mode::Update),
        )
        .unwrap();
        assert!(
            resolve(
                &bound("调整剧情对话", &created),
                &valid().to_string(),
                ReceiptSchema::Encounter(Mode::Update)
            )
            .is_err()
        );
        let removed = resolve(
            &bound("移除剧情对话", &updated),
            r#"{"remove":true}"#,
            ReceiptSchema::Encounter(Mode::Remove),
        )
        .unwrap();
        assert_eq!(removed, old);
        assert!(
            resolve(
                &bound("移除剧情对话", &updated),
                r#"{"remove":false}"#,
                ReceiptSchema::Encounter(Mode::Remove)
            )
            .is_err()
        );
        assert!(
            resolve(
                &bound("移除剧情对话", &updated),
                r#"{"remove":true,"other":1}"#,
                ReceiptSchema::Encounter(Mode::Remove)
            )
            .is_err()
        );
    }

    #[test]
    fn routes_shape_text_and_limits_are_checked() {
        let old = original();
        let mut v = valid();
        v["encounters"][0]["choices"][0]["to"] = json!(3);
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"][0]["choices"][1]["to"] = json!(0);
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"][0]["choices"][1]["label"] = json!("取信");
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"][0]["speaker"] = json!(" 林舟");
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"][0]["line"] = json!("开始\u{202e}结束");
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"][0]["line"] = json!("字".repeat(41));
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"][0]["choices"][0]["extra"] = json!(true);
        assert!(make(&old, &v).is_err());
        v = valid();
        v["encounters"] = json!([]);
        assert!(make(&old, &v).is_err());
        let prompt = bound("设置剧情对话", &old);
        assert!(
            resolve(
                &prompt,
                &" ".repeat(2049),
                ReceiptSchema::Encounter(Mode::Create)
            )
            .is_err()
        );
        assert!(
            resolve(
                &prompt,
                r#"{"encounters":[],"encounters":[]}"#,
                ReceiptSchema::Encounter(Mode::Create)
            )
            .is_err()
        );
        assert!(
            resolve(
                &prompt,
                r#"[[[1,"林舟","出发",[["继续",2]]]]]"#,
                ReceiptSchema::Encounter(Mode::Create)
            )
            .is_err()
        );
    }

    #[test]
    fn final_exit_order_and_mandatory_chain_cannot_be_skipped() {
        let old = original();
        let mut v = valid();
        v["encounters"] = json!([
            {"chapter":1,"speaker":"林舟","line":"出发","choices":[{"label":"继续","to":2}]},
            {"chapter":3,"speaker":"小安","line":"到了","choices":[{"label":"结束","to":0}]}
        ]);
        assert!(make(&old, &v).is_ok());
        v["encounters"][1]["chapter"] = json!(1);
        assert!(make(&old, &v).is_err());
        v["encounters"][1]["chapter"] = json!(3);
        v["encounters"][1]["choices"][0]["to"] = json!(3);
        assert!(make(&old, &v).is_err());

        // 分路不能跨越第二关的强制任务；普通委托不属于此限制。
        let mut with_chain = original();
        with_chain.parameters.quest_chain = Some(
            serde_json::from_value(json!([
                {"chapter":2,"goal":"clear","count":1,"xp":1},
                {"chapter":3,"goal":"clear","count":1,"xp":1}
            ]))
            .unwrap(),
        );
        assert!(make(&with_chain, &valid()).is_err());
        let mut sequential = valid();
        sequential["encounters"][0]["choices"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(make(&with_chain, &sequential).is_ok());
    }
}
