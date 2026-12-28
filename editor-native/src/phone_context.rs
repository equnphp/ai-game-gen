//! 本轮依据的本地场景差异；调用方必须先确认两个版本属于同一工程和分支。
use serde_json::Value;
use std::collections::BTreeMap;

const OBJECT_LIMIT: usize = 4096;
const CHANGE_LIMIT: usize = 256;
const COMPONENTS: [&str; 7] = ["collider", "character", "model", "key", "door", "checkpoint", "trigger"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeKind {
    Added, Removed, Renamed, Reparented, Moved, Rotated, Scaled, ComponentsChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub id: String,
    pub before_name: Option<String>,
    pub after_name: Option<String>,
    pub kind: ChangeKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Changes {
    pub entries: Vec<Change>,
    pub total: usize,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error { InvalidScene, TooManyObjects }

struct Object<'a> {
    raw: &'a Value,
    name: &'a str,
    parent: Option<&'a str>,
    translation: [f64; 3],
    rotation: [f64; 4],
    scale: [f64; 3],
}

fn uuid(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, &v)| match i {
        8 | 13 | 18 | 23 => v == b'-',
        14 => v == b'4',
        19 => matches!(v, b'8' | b'9' | b'a' | b'b'),
        _ => v.is_ascii_digit() || (b'a'..=b'f').contains(&v),
    })
}

fn vector<const N: usize>(value: &Value) -> Result<[f64; N], Error> {
    let array = value.as_array().filter(|a| a.len() == N).ok_or(Error::InvalidScene)?;
    let mut result = [0.; N];
    for (to, value) in result.iter_mut().zip(array) {
        *to = value.as_f64().filter(|v| v.is_finite()).ok_or(Error::InvalidScene)?;
    }
    Ok(result)
}

fn objects(body: &Value) -> Result<BTreeMap<&str, Object<'_>>, Error> {
    if body.get("format").and_then(Value::as_str) != Some("gg-scene3d/1") { return Err(Error::InvalidScene); }
    let rows = body.get("objects").and_then(Value::as_array).ok_or(Error::InvalidScene)?;
    if rows.len() > OBJECT_LIMIT { return Err(Error::TooManyObjects); }
    let mut result = BTreeMap::new();
    for row in rows {
        let fields = row.as_object().ok_or(Error::InvalidScene)?;
        if fields.keys().any(|k| !matches!(k.as_str(), "id" | "name" | "kind" | "transform" | "parent")
            && !COMPONENTS.contains(&k.as_str())) { return Err(Error::InvalidScene); }
        let id = row.get("id").and_then(Value::as_str).filter(|s| uuid(s)).ok_or(Error::InvalidScene)?;
        let name = row.get("name").and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.chars().count() <= 120).ok_or(Error::InvalidScene)?;
        let kind = row.get("kind").and_then(Value::as_str).ok_or(Error::InvalidScene)?;
        if !matches!(kind, "static" | "character" | "key" | "door" | "checkpoint" | "model") { return Err(Error::InvalidScene); }
        let parent = match row.get("parent") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if uuid(s) => Some(s.as_str()),
            _ => return Err(Error::InvalidScene),
        };
        for key in COMPONENTS {
            if row.get(key).is_some_and(|v| !v.is_object()) { return Err(Error::InvalidScene); }
        }
        let transform = row.get("transform").and_then(Value::as_object).ok_or(Error::InvalidScene)?;
        if transform.len() != 3 { return Err(Error::InvalidScene); }
        let translation = vector(transform.get("translation").ok_or(Error::InvalidScene)?)?;
        let rotation = vector(transform.get("rotation").ok_or(Error::InvalidScene)?)?;
        let scale = vector(transform.get("scale").ok_or(Error::InvalidScene)?)?;
        if result.insert(id, Object { raw: row, name, parent, translation, rotation, scale }).is_some() {
            return Err(Error::InvalidScene);
        }
    }
    Ok(result)
}

// 对名字按保守展示规则筛选；无法证明适合展示时隐藏，不输出原始文本或占位秘密。
fn public_name(name: &str) -> Option<String> {
    if name.chars().count() > 80 || name.chars().any(|c| !(c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '·' | 'ー'))) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if ["password", "passwd", "secret", "token", "apikey", "api key", "api_key", "credential"].iter().any(|s| lower.contains(s))
        || name.split(|c: char| !c.is_ascii_alphanumeric()).any(|s| s.len() >= 24) {
        return None;
    }
    Some(name.to_owned())
}

/// 仅比较已读取的场景正文；不推断改动来源，也不验证调用方的项目／分支身份。
pub(crate) fn compare(before: &Value, after: &Value) -> Result<Changes, Error> {
    let before = objects(before)?;
    let after = objects(after)?;
    let mut ids: Vec<&str> = before.keys().chain(after.keys()).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    let mut result = Changes { entries: Vec::new(), total: 0, truncated: false };
    for id in ids {
        let old = before.get(id);
        let new = after.get(id);
        let mut add = |kind| {
            result.total += 1;
            if result.entries.len() < CHANGE_LIMIT {
                result.entries.push(Change { id: id.to_owned(), before_name: old.and_then(|o| public_name(o.name)),
                    after_name: new.and_then(|o| public_name(o.name)), kind });
            }
        };
        match (old, new) {
            (None, Some(_)) => add(ChangeKind::Added),
            (Some(_), None) => add(ChangeKind::Removed),
            (Some(a), Some(b)) => {
                if a.name != b.name { add(ChangeKind::Renamed); }
                if a.parent != b.parent { add(ChangeKind::Reparented); }
                if a.translation != b.translation { add(ChangeKind::Moved); }
                if a.rotation != b.rotation { add(ChangeKind::Rotated); }
                if a.scale != b.scale { add(ChangeKind::Scaled); }
                if a.raw.get("kind") != b.raw.get("kind") || COMPONENTS.iter().any(|key| a.raw.get(*key) != b.raw.get(*key)) {
                    add(ChangeKind::ComponentsChanged);
                }
            }
            (None, None) => unreachable!(),
        }
    }
    result.truncated = result.total > result.entries.len();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(n: u32) -> String { format!("12345678-1234-4123-8123-{n:012x}") }
    fn item(n: u32, name: &str) -> Value {
        json!({"id":id(n),"name":name,"kind":"static",
            "transform":{"translation":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1]},
            "collider":{"shape":"box","size":[1,1,1]}})
    }
    fn body(rows: Vec<Value>) -> Value { json!({"format":"gg-scene3d/1","objects":rows}) }

    #[test]
    fn kinds_are_sorted_and_never_include_component_values() {
        let mut updated = item(2, "新名称");
        updated["parent"] = json!(id(3));
        updated["transform"] = json!({"translation":[1,2,3],"rotation":[0,1,0,0],"scale":[2,1,1]});
        updated["collider"]["size"] = json!([3,1,1]);
        let out = compare(&body(vec![item(2,"原名称"), item(1,"删除")]), &body(vec![item(3,"新增"),updated])).unwrap();
        let kinds: Vec<_> = out.entries.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [ChangeKind::Removed, ChangeKind::Renamed, ChangeKind::Reparented,
            ChangeKind::Moved, ChangeKind::Rotated, ChangeKind::Scaled, ChangeKind::ComponentsChanged, ChangeKind::Added]);
        assert_eq!((out.total, out.truncated), (8, false));
        assert_eq!(out.entries[1].before_name.as_deref(), Some("原名称"));
        assert_eq!(out.entries[1].after_name.as_deref(), Some("新名称"));
    }

    #[test]
    fn same_objects_order_and_numeric_representation_do_not_create_changes() {
        let a = body(vec![item(1,"一"),item(2,"二")]);
        let mut one = item(1,"一");
        one["transform"]["translation"] = json!([0.0,0.0,-0.0]);
        assert!(compare(&a,&body(vec![item(2,"二"),one])).unwrap().entries.is_empty());
    }

    #[test]
    fn invalid_and_duplicate_ids_are_not_silently_ignored() {
        assert_eq!(compare(&body(vec![item(1,"一"),item(1,"二")]),&body(vec![])), Err(Error::InvalidScene));
        let mut bad = item(1,"一"); bad["transform"]["rotation"] = json!([0,1]);
        assert_eq!(compare(&body(vec![bad]),&body(vec![])), Err(Error::InvalidScene));
        assert_eq!(compare(&json!({"format":"other","objects":[]}),&body(vec![])), Err(Error::InvalidScene));
    }

    #[test]
    fn limits_and_sensitive_names_are_not_exposed() {
        let input = body((0..300).map(|n| item(n,"password-123")).collect());
        let out = compare(&body(vec![]), &input).unwrap();
        assert_eq!((out.total,out.entries.len(),out.truncated),(300,256,true));
        assert!(out.entries.iter().all(|row| row.after_name.is_none()));
        assert_eq!(compare(&body(vec![]),&body((0..4097).map(|n| item(n,"x")).collect())), Err(Error::TooManyObjects));
    }
}
