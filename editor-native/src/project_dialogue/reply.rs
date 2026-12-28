//! 配对来源的模型正文校验；来源、授权与执行结果仍由宿主单独核实。

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SCHEMA_HASH: &str = "sha256:0bd506683eef19d5f991ca70b4f5ae978c7c5e505bb9c4f9988228c7bf391418";
const INVALID: &str = "DIALOGUE_REPLY_INVALID";
const LIMIT: usize = 262_144;

fn object<'a>(value: &'a Value, fields: &[&str]) -> Result<&'a Map<String, Value>, String> {
    let map = value.as_object().ok_or(INVALID)?;
    if map.len() != fields.len() || fields.iter().any(|key| !map.contains_key(*key)) {
        return Err(INVALID.into());
    }
    Ok(map)
}

fn visible(value: &Value, maximum: usize) -> Result<(), String> {
    let text = value.as_str().ok_or(INVALID)?;
    let count = text.chars().count();
    if count == 0 || count > maximum || text.chars().any(char::is_control)
        || !text.chars().any(|c| !c.is_whitespace()) {
        return Err(INVALID.into());
    }
    Ok(())
}

fn key(value: &Value) -> Result<&str, String> {
    let text = value.as_str().ok_or(INVALID)?;
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 || !bytes[0].is_ascii_lowercase()
        || !bytes[1..].iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-') {
        return Err(INVALID.into());
    }
    Ok(text)
}

fn array(value: &Value, minimum: usize, maximum: usize) -> Result<&[Value], String> {
    let values = value.as_array().ok_or(INVALID)?;
    if values.len() < minimum || values.len() > maximum { return Err(INVALID.into()); }
    Ok(values)
}

fn unique_keys(values: &[Value]) -> Result<BTreeSet<&str>, String> {
    let mut keys = BTreeSet::new();
    for item in values {
        if !keys.insert(key(item)?) { return Err(INVALID.into()); }
    }
    Ok(keys)
}

fn questions(values: &Value, known_stages: &[String]) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    for question in array(values, 1, 4)? {
        let q = object(question, &["key", "prompt", "reason", "impact", "required", "allowFree", "choices", "suggestedChoice", "blockedStages"])?;
        if !ids.insert(key(&q["key"])?) { return Err(INVALID.into()); }
        visible(&q["prompt"], 384)?;
        visible(&q["reason"], 256)?;
        visible(&q["impact"], 256)?;
        q["required"].as_bool().ok_or(INVALID)?;
        let free = q["allowFree"].as_bool().ok_or(INVALID)?;
        let choices = array(&q["choices"], 0, 6)?;
        if !free && choices.is_empty() { return Err(INVALID.into()); }
        let mut choice_ids = BTreeSet::new();
        for choice in choices {
            let c = object(choice, &["key", "label"])?;
            if !choice_ids.insert(key(&c["key"])?) { return Err(INVALID.into()); }
            visible(&c["label"], 96)?;
        }
        if !q["suggestedChoice"].is_null() && !choice_ids.contains(key(&q["suggestedChoice"])?) {
            return Err(INVALID.into());
        }
        let blocked = unique_keys(array(&q["blockedStages"], 0, 8)?)?;
        if blocked.iter().any(|id| !known_stages.iter().any(|known| known == *id)) {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

fn plan(values: &Value) -> Result<(), String> {
    let mut graph = BTreeMap::new();
    for stage in array(values, 1, 8)? {
        let s = object(stage, &["key", "title", "summary", "dependsOn"])?;
        let id = key(&s["key"])?;
        visible(&s["title"], 96)?;
        visible(&s["summary"], 384)?;
        let dependencies = unique_keys(array(&s["dependsOn"], 0, 8)?)?;
        if dependencies.contains(id) || graph.insert(id, dependencies).is_some() {
            return Err(INVALID.into());
        }
    }
    if graph.values().flatten().any(|id| !graph.contains_key(id)) { return Err(INVALID.into()); }
    // 仅八个阶段，逐轮剔除依赖已处理的节点即可检测所有环。
    let mut done = BTreeSet::new();
    while done.len() < graph.len() {
        let before = done.len();
        for (&id, dependencies) in &graph {
            if dependencies.iter().all(|dependency| done.contains(dependency)) { done.insert(id); }
        }
        if done.len() == before { return Err(INVALID.into()); }
    }
    Ok(())
}

pub(crate) fn parse(raw: &str, known_stages: &[String]) -> Result<Value, String> {
    // 共用宿主严格解析器：有界字节、递归重复键、NUL、BOM、尾随内容及深度。
    let value = crate::core_host::wire::parse(raw.as_bytes(), LIMIT).map_err(|_| INVALID.to_owned())?;
    let kind = value.get("kind").and_then(Value::as_str).ok_or(INVALID)?;
    let fields: &[&str] = match kind {
        "discussion" => &["schema", "kind", "text"],
        "clarification" => &["schema", "kind", "text", "questions"],
        "plan" => &["schema", "kind", "text", "stages"],
        _ => return Err(INVALID.into()),
    };
    let obj = object(&value, fields)?;
    if obj["schema"] != "gg-project-dialogue-reply/1" { return Err(INVALID.into()); }
    visible(&obj["text"], 2048)?;
    match kind {
        "clarification" => questions(&obj["questions"], known_stages)?,
        "plan" => plan(&obj["stages"])?,
        _ => (),
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(value: Value, known: &[&str]) -> Result<Value, String> {
        parse(&value.to_string(), &known.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }
    fn question() -> Value {
        json!({"key":"q1", "prompt":"选择玩法", "reason":"缺少信息", "impact":"影响场景", "required":true,
            "allowFree":false, "choices":[{"key":"a", "label":"冒险"}], "suggestedChoice":"a", "blockedStages":["build"]})
    }
    fn clarification() -> Value {
        json!({"schema":"gg-project-dialogue-reply/1", "kind":"clarification", "text":"请确认", "questions":[question()]})
    }
    fn stage(id: &str, deps: &[&str]) -> Value {
        json!({"key":id, "title":"阶段", "summary":"说明", "dependsOn":deps})
    }
    fn plan_reply(stages: Vec<Value>) -> Value {
        json!({"schema":"gg-project-dialogue-reply/1", "kind":"plan", "text":"建议", "stages":stages})
    }

    #[test]
    fn valid_variants_preserve_original_values() {
        let simple = json!({"schema":"gg-project-dialogue-reply/1", "kind":"discussion", "text":"讨论"});
        assert_eq!(check(simple.clone(), &[]).unwrap(), simple);
        let q = clarification();
        assert_eq!(check(q.clone(), &["build"]).unwrap(), q);
        let p = plan_reply(vec![stage("a", &[]), stage("b", &["a"])]);
        assert_eq!(check(p.clone(), &[]).unwrap(), p);
    }

    #[test]
    fn strict_bytes_duplicates_depth_and_control() {
        let valid = r#"{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"ok"}"#;
        assert!(parse(&format!("{}{}", " ".repeat(LIMIT - valid.len()), valid), &[]).is_ok());
        assert!(parse(&format!(" {}{}", " ".repeat(LIMIT - valid.len()), valid), &[]).is_err());
        assert!(parse(r#"{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"a","text":"b"}"#, &[]).is_err());
        assert!(parse(&clarification().to_string().replace("\"label\":\"冒险\"", "\"label\":\"冒险\",\"label\":\"a\""), &["build".into()]).is_err());
        assert!(parse(&format!("{}0{}", "[".repeat(34), "]".repeat(34)), &[]).is_err());
        assert!(parse(&valid.replace("ok", "\\u0000"), &[]).is_err());
        assert!(parse(&valid.replace("ok", "\\n"), &[]).is_err());
        assert!(parse(&valid.replace("ok", "   "), &[]).is_err());
        assert!(parse(&format!("{valid} true"), &[]).is_err());
    }

    #[test]
    fn question_references_and_closed_fields() {
        let q = clarification();
        assert!(check(q.clone(), &[]).is_err());
        let mut v = q.clone(); v["questions"][0]["suggestedChoice"] = json!("other");
        assert!(check(v, &["build"]).is_err());
        let mut v = q.clone(); v["questions"][0]["blockedStages"] = json!(["build", "build"]);
        assert!(check(v, &["build"]).is_err());
        let mut v = q.clone(); v["questions"][0]["choices"] = json!([]);
        assert!(check(v.clone(), &["build"]).is_err());
        v["questions"][0]["allowFree"] = json!(true);
        v["questions"][0]["suggestedChoice"] = Value::Null;
        assert!(check(v, &["build"]).is_ok());
        let mut v = q.clone(); v["questions"][0]["choices"] = json!([{"key":"a","label":"A"},{"key":"a","label":"B"}]);
        assert!(check(v, &["build"]).is_err());
        let mut v = q.clone(); v["questions"].as_array_mut().unwrap().push(question());
        assert!(check(v, &["build"]).is_err());
        let mut v = q; v["questions"][0]["extra"] = json!(1);
        assert!(check(v, &["build"]).is_err());
    }

    #[test]
    fn plan_rejects_missing_duplicate_self_and_cycles() {
        for stages in [vec![stage("a", &["missing"])], vec![stage("a", &["a"])],
            vec![stage("a", &[]), stage("a", &[])], vec![stage("a", &["b"]), stage("b", &["a"])],
            vec![stage("a", &[]), stage("b", &["a", "a"])]] {
            assert!(check(plan_reply(stages), &[]).is_err());
        }
        assert!(check(plan_reply(vec![stage("b", &["a"]), stage("a", &[])]), &[]).is_ok());
    }
}
