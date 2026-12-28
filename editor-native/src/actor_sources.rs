//! 只能按工程内已导入原件的精确文件名绑定。持久引用不含路径，运行时按快照和版本回读。
use crate::{
    core_host::{CoreHost, wire},
    request,
};
use serde_json::{Value, json};

const INVALID: &str = "ACTOR_SOURCE_INVALID";
const STALE: &str = "ACTOR_SOURCE_CHANGED";

fn limit(ext: &str) -> Result<usize, String> {
    match ext {
        "obj" => Ok(32 << 20),
        "bvh" => Ok(16 << 20),
        _ => Err(INVALID.into()),
    }
}

fn check_name(name: &str, ext: &str) -> Result<(), String> {
    if !name
        .rsplit_once('.')
        .is_some_and(|(base, suffix)| !base.trim().is_empty() && suffix.eq_ignore_ascii_case(ext))
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn uuid(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| wire::uuid(s) && matches!(s.as_bytes()[19], b'8' | b'9' | b'a' | b'b'))
        .ok_or_else(|| INVALID.into())
}

fn parse_ref(reference: &Value) -> Result<(&str, &str), String> {
    wire::shape(reference, &["assetId", "versionId", "hash"]).map_err(|_| INVALID)?;
    let id = uuid(&reference["assetId"])?;
    uuid(&reference["versionId"])?;
    let hash = reference["hash"].as_str().ok_or(INVALID)?;
    if !hash.strip_prefix("sha256:").is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }) {
        return Err(INVALID.into());
    }
    Ok((id, hash))
}

fn identity(row: &Value, ext: &str) -> Result<(Value, usize), String> {
    let max = limit(ext)?;
    let source = &row["source"];
    let name = source["displayName"].as_str().ok_or(INVALID)?;
    check_name(name, ext)?;
    let meta = &row["metadata"];
    let origin = &meta["provenance"];
    // metadata.name 可被编辑或截短。来源原名、实际摘要以及上传时登记的来源证明必须一致。
    if meta["assetType"] != "binary"
        || source["kind"] != "local_file"
        || origin["sourceKind"] != "local_file"
        || origin["sourceName"] != name
        || origin["sourceHash"] != row["contentHash"]
        || row["hash"] != row["contentHash"]
        || row["localOnly"] != true
        || origin["localOnly"] != true
    {
        return Err(INVALID.into());
    }
    wire::u64_string(&row["headRevision"]).map_err(|_| INVALID)?;
    let bytes = wire::u64_string(&row["byteLength"]).map_err(|_| INVALID)?;
    if !(1..=max as u64).contains(&bytes) {
        return Err("LIMIT_EXCEEDED".into());
    }
    let reference =
        json!({"assetId":row["assetId"],"versionId":row["versionId"],"hash":row["hash"]});
    parse_ref(&reference)?;
    Ok((reference, bytes as usize))
}

/// 一次提案的 OBJ、BVH 与 requiredAssets 共用同一份目录，避免耗尽 Core 的两个目录租约。
/// 仅接收 asset_library::browse 的同一读会话返回值。
pub(crate) struct Catalog(Vec<Value>);

impl Catalog {
    pub(crate) fn from_rows(rows: Vec<Value>, head: &str) -> Result<Self, String> {
        let mut previous = "";
        for row in &rows {
            if row["headRevision"] != head {
                return Err("REVISION_CONFLICT".into());
            }
            let id = uuid(&row["assetId"])?;
            if id <= previous {
                return Err("CORE_CONTRACT_VIOLATION".into());
            }
            previous = id;
        }
        Ok(Self(rows))
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        // validate.requiredAssets 枚举工程内全部资产，不能只收集角色用到的两项。
        self.0
            .iter()
            .map(|row| row["assetId"].as_str().unwrap().to_owned())
            .collect()
    }

    pub(crate) fn bind(&self, name: &str, ext: &str) -> Result<Value, String> {
        limit(ext)?;
        check_name(name, ext)?;
        // 先核重名，再核来源。即使同名的另一条记录不是可用模型，也不擅自选择。
        let mut found = self
            .0
            .iter()
            .filter(|row| row["source"]["displayName"] == name);
        let row = found.next().ok_or("ACTOR_SOURCE_NOT_FOUND")?;
        if found.next().is_some() {
            return Err("ACTOR_SOURCE_AMBIGUOUS".into());
        }
        Ok(identity(row, ext)?.0)
    }
}

fn decode(
    row: &Value,
    reference: &Value,
    ext: &str,
    load: impl FnOnce(&str, usize) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    let (_, hash) = parse_ref(reference)?;
    let (actual, size) = identity(row, ext)?;
    if &actual != reference {
        return Err(STALE.into());
    }
    let bytes = load(hash, size)?;
    if bytes.len() != size || crate::job_store::digest(&bytes) != hash {
        return Err("HASH_MISMATCH".into());
    }
    String::from_utf8(bytes).map_err(|_| "ACTOR_SOURCE_UTF8".into())
}

pub(crate) fn read(
    host: &mut CoreHost,
    project: &str,
    snapshot: Option<&str>,
    reference: &Value,
    ext: &str,
) -> Result<String, String> {
    let (id, _) = parse_ref(reference)?;
    let max = limit(ext)?;
    let mut params = json!({"assetId":id});
    if let Some(snapshot) = snapshot {
        if !wire::uuid(snapshot) {
            return Err(INVALID.into());
        }
        params["snapshotId"] = json!(snapshot);
    }
    // 固定快照读不到时原样失败，不回退到当前版本。
    let row = request(host, "asset.read", Some(project), None, params)?;
    decode(&row, reference, ext, |hash, size| {
        host.actor_blob_chunks(hash, size, max)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: usize, name: &str, bytes: &[u8]) -> Value {
        let hash = crate::job_store::digest(bytes);
        json!({
            "assetId": format!("00000000-0000-4000-8000-{id:012}"),
            "versionId": "01000000-0000-4000-8000-000000000001",
            "headRevision":"7","localOnly":true,"hash":hash,"contentHash":hash,
            "byteLength":bytes.len().to_string(),
            "source":{"kind":"local_file","displayName":name},
            "metadata":{"assetType":"binary","name":"可改的名称","provenance":{
                "localOnly":true,"sourceKind":"local_file","sourceName":name,"sourceHash":hash}}
        })
    }

    #[test]
    fn exact_name_and_full_sorted_inventory() {
        let rows = vec![
            row(1, "其他.png", b"a"),
            row(2, "守卫.OBJ", b"b"),
            row(3, "巡逻.bvh", b"c"),
        ];
        let expected: Vec<_> = rows
            .iter()
            .map(|r| r["assetId"].as_str().unwrap().to_owned())
            .collect();
        let catalog = Catalog::from_rows(rows.clone(), "7").unwrap();
        assert_eq!(catalog.ids(), expected);
        let model = catalog.bind("守卫.OBJ", "obj").unwrap();
        assert_eq!(model.as_object().unwrap().len(), 3);
        assert_eq!(model["assetId"], expected[1]);
        assert_eq!(
            catalog.bind("巡逻.bvh", "bvh").unwrap()["assetId"],
            expected[2]
        );
        for name in ["守卫.obj", "../守卫.OBJ", "守卫.bvh", "可改的名称"] {
            assert!(catalog.bind(name, "obj").is_err());
        }
        assert!(Catalog::from_rows(rows.clone(), "8").is_err());
        let mut reversed = rows.clone();
        reversed.reverse();
        assert!(Catalog::from_rows(reversed, "7").is_err());
        let mut duplicate = rows;
        duplicate.push(row(4, "守卫.OBJ", b"d"));
        let same = Catalog::from_rows(duplicate, "7").unwrap();
        assert_eq!(
            same.bind("守卫.OBJ", "obj").unwrap_err(),
            "ACTOR_SOURCE_AMBIGUOUS"
        );
    }

    #[test]
    fn stale_or_malformed_source_rejected_before_read() {
        let original = row(1, "act.obj", b"abc");
        let reference = identity(&original, "obj").unwrap().0;
        assert_eq!(
            decode(&original, &reference, "obj", |_, n| {
                assert_eq!(n, 3);
                Ok(b"abc".to_vec())
            })
            .unwrap(),
            "abc"
        );
        for (key, value) in [
            ("/assetId", json!("00000000-0000-4000-8000-000000000002")),
            ("/versionId", json!("01000000-0000-4000-8000-000000000002")),
            ("/hash", json!("sha256:bad")),
            ("/byteLength", json!("0")),
            ("/byteLength", json!("33554433")),
            ("/headRevision", json!("07")),
            ("/source/displayName", json!("a.obj")),
            ("/source/kind", json!("generated")),
            ("/metadata/assetType", json!("model")),
            ("/metadata/provenance/sourceHash", json!("bad")),
            ("/metadata/provenance/sourceName", json!("act.bvh")),
            ("/localOnly", json!(false)),
        ] {
            let mut altered = original.clone();
            *altered.pointer_mut(key).unwrap() = value;
            assert!(decode(&altered, &reference, "obj", |_, _| panic!("不应读取")).is_err());
        }
        let mut forged = reference.clone();
        forged["path"] = json!("a.obj");
        assert!(decode(&original, &forged, "obj", |_, _| panic!("不应读取")).is_err());
        assert!(decode(&original, &reference, "obj", |_, _| Ok(b"abd".to_vec())).is_err());
        assert!(decode(&original, &reference, "obj", |_, _| Ok(b"ab".to_vec())).is_err());
    }

    #[test]
    fn bvh_utf8_and_exact_budget() {
        let mut r = row(1, "act.bvh", &[0xff]);
        let reference = identity(&r, "bvh").unwrap().0;
        assert_eq!(
            decode(&r, &reference, "bvh", |_, _| Ok(vec![0xff])).unwrap_err(),
            "ACTOR_SOURCE_UTF8"
        );
        r["byteLength"] = json!("16777216");
        assert!(identity(&r, "bvh").is_ok());
        r["byteLength"] = json!("16777217");
        assert!(identity(&r, "bvh").is_err());
    }
}
