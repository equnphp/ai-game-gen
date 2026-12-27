//! scene3d 本地模型资源的只读状态判定。
//! 对照 native/core/application/session.cpp 中 `scene3d.resource.attach` 写入
//! body.resources 的六字段资源行（id/version/mediaType/sha256/bytes/license），
//! 在不写入、不做 I/O、不涉及 UI 的前提下，预先判定一次 attach 会得到
//! Missing、Registered 还是 Conflict。资产来源与本地权限等更严格的检查由
//! 调用方负责；本模块只依据已解析的 JSON 值给出结论，绝不产生覆盖现有
//! 资源行的建议。

use serde_json::Value;
use uuid::Uuid;

/// attach 相对文档 body 的只读判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Relation {
    /// 资源数组没有同 id 行且资产输入有效：attach 将新增一行资源。
    Missing,
    /// 唯一同 id 行且六字段与资产行严格一致：attach 将报 unchanged，无需改写。
    Registered,
    /// 同 id 重复、版本/摘要/大小/mediaType/许可任一不一致，或资产与 body
    /// 任一输入非法：一律按冲突处理，绝不覆盖已登记的资源行。
    Conflict,
}

/// 本判定接受登记的资产字节上限；比 scene3d 文档 schema 更严，按任务约定执行。
const MAX_BYTES: u64 = 4_194_304;

/// attach 六字段在资产行中的期望值；全部字段借用于输入资产行。
struct ExpectedRow<'a> {
    id: &'a str,
    version: &'a str,
    media_type: &'a str,
    sha256: &'a str,
    bytes: u64,
    source: &'a str,
    rights: &'a str,
}

/// 判定把 `asset`（真实 Core asset.list 行或 asset.read 结果）登记进 `body`
/// （已解析的 scene3d 文档 body）的只读结果；语义见 [`Relation`]。
pub(crate) fn relation(body: &Value, asset: &Value) -> Relation {
    // 资产输入合法性先于文档状态判断：非法资产行永远按冲突，不给写路径留任何入口。
    let Some(expected) = expected_row(asset) else {
        return Relation::Conflict;
    };
    // body 必须带 resources 数组；每一行的 id 都必须是规范非零 UUID，否则视为非法文档。
    let Some(resources) = body.get("resources").and_then(Value::as_array) else {
        return Relation::Conflict;
    };
    let mut same_id = 0usize;
    let mut existing: Option<&Value> = None;
    for row in resources {
        let Some(id_value) = row.as_object().and_then(|object| object.get("id")) else {
            return Relation::Conflict;
        };
        // 所有资源行（含无关行）的 id 都要求规范非零 UUID：大写、紧凑式、URN 等
        // 变体一律按冲突处理，防止同一资源以不同书写形式绕过同 id 判定。
        let Some(id) = canonical_uuid(id_value) else {
            return Relation::Conflict;
        };
        if id == expected.id {
            same_id += 1;
            existing = Some(row);
        }
    }
    match (same_id, existing) {
        // 无同 id 且输入有效才允许判定为 Missing。
        (0, _) => Relation::Missing,
        // 唯一同 id 且六字段严格一致才判定为 Registered；重复或不一致都是冲突。
        (1, Some(row)) if row_matches(row, &expected) => Relation::Registered,
        _ => Relation::Conflict,
    }
}

/// 从资产行提取 attach 六字段的期望值；任一约束不满足即返回 None（非法输入）。
fn expected_row(asset: &Value) -> Option<ExpectedRow<'_>> {
    let object = asset.as_object()?;
    let id = canonical_uuid(object.get("assetId")?)?;
    let version = canonical_uuid(object.get("versionId")?)?;
    let media_type = object.get("mediaType")?.as_str()?;
    if media_type != "model/gltf-binary" {
        return None;
    }
    let sha256 = content_hash(object.get("contentHash")?)?;
    let bytes = byte_length(object.get("byteLength")?)?;
    let source = non_empty_str(object.get("source")?.as_object()?.get("displayName")?)?;
    let rights = non_empty_str(object.get("license")?.as_object()?.get("identifier")?)?;
    Some(ExpectedRow {
        id,
        version,
        media_type,
        sha256,
        bytes,
        source,
        rights,
    })
}

/// 规范非零 UUID：只接受小写连字符形式，拒绝大写、紧凑、花括号、URN 等变体
/// 与 nil 值，防止同一资产因书写差异被误判为不同资源。
fn canonical_uuid(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    let uuid = Uuid::parse_str(text).ok()?;
    (uuid.as_hyphenated().to_string() == text && !uuid.is_nil()).then_some(text)
}

/// contentHash 必须是 `sha256:` 前缀加恰好 64 个小写十六进制字符。
fn content_hash(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    let hex = text.strip_prefix("sha256:")?;
    let canonical = hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    canonical.then_some(text)
}

/// byteLength 必须是无前导零的十进制字符串，数值落在 1..=MAX_BYTES；
/// "0" 与前导零形式都拒绝，非字符串（直接给数字）也拒绝。
fn byte_length(value: &Value) -> Option<u64> {
    let text = value.as_str()?;
    let shape_ok = !text.is_empty()
        && !(text.len() > 1 && text.starts_with('0'))
        && text.bytes().all(|b| b.is_ascii_digit());
    if !shape_ok {
        return None;
    }
    let bytes = text.parse::<u64>().ok()?;
    (1..=MAX_BYTES).contains(&bytes).then_some(bytes)
}

/// 非空字符串字段。
fn non_empty_str(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// 对照 attach 写入的六字段逐一严格比较：资源行必须恰好是六键结构，出现
/// 额外字段视为不一致；id/version/mediaType/sha256 按字符串，bytes 必须是
/// JSON 数字（attach 经 decimal() 写成数字而非字符串），license 必须恰好是
/// {source, rights} 两键，与文档 schema 的 additionalProperties:false 一致。
fn row_matches(row: &Value, expected: &ExpectedRow<'_>) -> bool {
    // 同 id 行必须恰好六键；缺少或多余字段都不算匹配。
    let six_keys = row.as_object().is_some_and(|object| object.len() == 6);
    let id = row.get("id").and_then(Value::as_str) == Some(expected.id);
    let version = row.get("version").and_then(Value::as_str) == Some(expected.version);
    let media_type = row.get("mediaType").and_then(Value::as_str) == Some(expected.media_type);
    let sha256 = row.get("sha256").and_then(Value::as_str) == Some(expected.sha256);
    let bytes = row.get("bytes").and_then(Value::as_u64) == Some(expected.bytes);
    let license = row
        .get("license")
        .and_then(Value::as_object)
        .is_some_and(|license| {
            license.len() == 2
                && license.get("source").and_then(Value::as_str) == Some(expected.source)
                && license.get("rights").and_then(Value::as_str) == Some(expected.rights)
        });
    six_keys && id && version && media_type && sha256 && bytes && license
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ASSET_ID: &str = "3f6b5c8e-1a2d-4e9b-8c7d-2f4a6b8d0e1f";
    const VERSION_ID: &str = "b2e4a6d8-0c1f-4a3e-9d5b-7f8e9a0b1c2d";
    const OTHER_ID: &str = "9a8b7c6d-5e4f-4a3b-2c1d-0e9f8a7b6c5d";
    const HASH: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SOURCE: &str = "Imported GLB";
    const RIGHTS: &str = "CC-BY-4.0";

    /// 满足全部约束的 Core 资产行（asset.list 行 / asset.read 的共有字段）。
    fn asset() -> Value {
        json!({
            "assetId": ASSET_ID,
            "versionId": VERSION_ID,
            "mediaType": "model/gltf-binary",
            "contentHash": HASH,
            "byteLength": "1048576",
            "source": {"displayName": SOURCE},
            "license": {"identifier": RIGHTS},
        })
    }

    /// 与 attach 六字段完全一致的资源行。
    fn row() -> Value {
        json!({
            "id": ASSET_ID,
            "version": VERSION_ID,
            "mediaType": "model/gltf-binary",
            "sha256": HASH,
            "bytes": 1048576,
            "license": {"source": SOURCE, "rights": RIGHTS},
        })
    }

    fn body(resources: Value) -> Value {
        json!({"resources": resources})
    }

    /// 以基准行为模板替换顶层字段，构造变体。
    fn variant(base: &Value, key: &str, value: Value) -> Value {
        let mut row = base.clone();
        row.as_object_mut().unwrap().insert(key.into(), value);
        row
    }

    /// 以基准行为模板替换 license 内字段，构造变体。
    fn license_variant(base: &Value, key: &str, value: Value) -> Value {
        let mut row = base.clone();
        row.as_object_mut()
            .unwrap()
            .get_mut("license")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(key.into(), value);
        row
    }

    #[test]
    fn missing_when_no_row_with_same_id() {
        assert_eq!(relation(&body(json!([])), &asset()), Relation::Missing);
        let other = variant(&row(), "id", json!(OTHER_ID));
        assert_eq!(relation(&body(json!([other])), &asset()), Relation::Missing);
    }

    #[test]
    fn registered_when_unique_row_matches_six_fields() {
        assert_eq!(
            relation(&body(json!([row()])), &asset()),
            Relation::Registered
        );
        // 与其他 id 的行共存时，唯一同 id 行仍然判定 Registered。
        let other = variant(&row(), "id", json!(OTHER_ID));
        assert_eq!(
            relation(&body(json!([other, row()])), &asset()),
            Relation::Registered
        );
    }

    #[test]
    fn conflict_on_duplicate_same_id() {
        // 两行同 id 即重复冲突，即使两行内容完全一致也不覆盖。
        assert_eq!(
            relation(&body(json!([row(), row()])), &asset()),
            Relation::Conflict
        );
        let drifted = variant(
            &row(),
            "sha256",
            json!("sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
        );
        assert_eq!(
            relation(&body(json!([row(), drifted])), &asset()),
            Relation::Conflict
        );
    }

    #[test]
    fn conflict_on_any_field_mismatch() {
        let base = row();
        let cases = [
            ("version", json!("00000000-0000-4000-8000-000000000001")),
            (
                "sha256",
                json!("sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
            ),
            ("bytes", json!(1048577)),
            // attach 把 bytes 写成 JSON 数字，字符串形式的字节数不算匹配。
            ("bytes", json!("1048576")),
            ("mediaType", json!("application/octet-stream")),
            ("license", json!("CC-BY-4.0")),
        ];
        for (key, value) in cases {
            let row = variant(&base, key, value);
            assert_eq!(
                relation(&body(json!([row])), &asset()),
                Relation::Conflict,
                "field {key}"
            );
        }
    }

    #[test]
    fn conflict_on_license_mismatch() {
        for (key, value) in [("source", json!("Other")), ("rights", json!("MIT"))] {
            let row = license_variant(&row(), key, value);
            assert_eq!(
                relation(&body(json!([row])), &asset()),
                Relation::Conflict,
                "license {key}"
            );
        }
        // license 出现第三个键同样视为不一致。
        let extra = license_variant(&row(), "url", json!("extra"));
        assert_eq!(
            relation(&body(json!([extra])), &asset()),
            Relation::Conflict
        );
    }

    #[test]
    fn conflict_on_same_id_row_extra_fields() {
        // 同 id 行出现第七个键即视为结构不一致，即使六字段值全部一致也不覆盖。
        let extra = variant(&row(), "note", json!("extra"));
        assert_eq!(
            relation(&body(json!([extra])), &asset()),
            Relation::Conflict
        );
    }

    #[test]
    fn conflict_on_non_canonical_resource_row_ids() {
        // 大写形式的同 id 不再被当作异 id 行漏判 Missing，必须按冲突拒绝。
        let upper_same = variant(&row(), "id", json!("3F6B5C8E-1A2D-4E9B-8C7D-2F4A6B8D0E1F"));
        assert_eq!(
            relation(&body(json!([upper_same])), &asset()),
            Relation::Conflict
        );
        // 无关行的 id 同样要求规范 UUID：大写、紧凑式、垃圾串都按冲突。
        let upper_other = variant(&row(), "id", json!("9A8B7C6D-5E4F-4A3B-2C1D-0E9F8A7B6C5D"));
        assert_eq!(
            relation(&body(json!([upper_other])), &asset()),
            Relation::Conflict
        );
        let compact_other = variant(&row(), "id", json!("9a8b7c6d5e4f4a3b2c1d0e9f8a7b6c5d"));
        assert_eq!(
            relation(&body(json!([compact_other])), &asset()),
            Relation::Conflict
        );
        let junk_other = variant(&row(), "id", json!("not-a-uuid"));
        assert_eq!(
            relation(&body(json!([junk_other])), &asset()),
            Relation::Conflict
        );
        // 合法规范异 id 维持原行为：只算无关行，判定为 Missing；且异 id 行
        // 不检查六键结构，带额外字段同样维持 Missing。
        let other = variant(&row(), "id", json!(OTHER_ID));
        assert_eq!(relation(&body(json!([other])), &asset()), Relation::Missing);
        let other_extra = variant(&other, "note", json!("extra"));
        assert_eq!(
            relation(&body(json!([other_extra])), &asset()),
            Relation::Missing
        );
    }

    #[test]
    fn conflict_on_invalid_asset_input() {
        let base = asset();
        let cases = [
            // 非规范形式：大写、无连字符紧凑式、URN 前缀、垃圾串。
            ("assetId", json!("3F6B5C8E-1A2D-4E9B-8C7D-2F4A6B8D0E1F")),
            ("assetId", json!("3f6b5c8e1a2d4e9b8c7d2f4a6b8d0e1f")),
            ("assetId", json!("not-a-uuid")),
            (
                "versionId",
                json!("urn:uuid:3f6b5c8e-1a2d-4e9b-8c7d-2f4a6b8d0e1f"),
            ),
            // 非零 UUID 要求：nil 拒绝。
            ("assetId", json!("00000000-0000-0000-0000-000000000000")),
            ("versionId", json!("00000000-0000-0000-0000-000000000000")),
            // mediaType 必须精确等于 model/gltf-binary。
            ("mediaType", json!("model/gltf+json")),
            // contentHash：前缀大写、十六进制大写、长度不足。
            (
                "contentHash",
                json!("SHA256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"),
            ),
            (
                "contentHash",
                json!("sha256:0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef"),
            ),
            ("contentHash", json!("sha256:0123456789abcdef")),
            // byteLength：前导零、下界外、上界外、非字符串、溢出、非数字字符。
            ("byteLength", json!("01048576")),
            ("byteLength", json!("0")),
            ("byteLength", json!("4194305")),
            ("byteLength", json!(1048576)),
            ("byteLength", json!("18446744073709551616")),
            ("byteLength", json!("abc")),
        ];
        for (key, value) in cases {
            let asset = variant(&base, key, value);
            // 非法资产无论数组里有没有同 id 行，都是冲突。
            assert_eq!(
                relation(&body(json!([])), &asset),
                Relation::Conflict,
                "field {key}"
            );
            assert_eq!(
                relation(&body(json!([row()])), &asset),
                Relation::Conflict,
                "field {key} with same-id row"
            );
        }
    }

    #[test]
    fn conflict_on_incomplete_or_malformed_asset() {
        let mut missing_hash = asset();
        missing_hash.as_object_mut().unwrap().remove("contentHash");
        assert_eq!(
            relation(&body(json!([])), &missing_hash),
            Relation::Conflict
        );

        let mut missing_source = asset();
        missing_source.as_object_mut().unwrap().remove("source");
        assert_eq!(
            relation(&body(json!([])), &missing_source),
            Relation::Conflict
        );

        let mut missing_license = asset();
        missing_license.as_object_mut().unwrap().remove("license");
        assert_eq!(
            relation(&body(json!([])), &missing_license),
            Relation::Conflict
        );

        let mut empty_display = asset();
        empty_display["source"]["displayName"] = json!("");
        assert_eq!(
            relation(&body(json!([])), &empty_display),
            Relation::Conflict
        );

        let mut empty_rights = asset();
        empty_rights["license"]["identifier"] = json!("");
        assert_eq!(
            relation(&body(json!([])), &empty_rights),
            Relation::Conflict
        );

        let mut non_string_display = asset();
        non_string_display["source"]["displayName"] = json!(42);
        assert_eq!(
            relation(&body(json!([])), &non_string_display),
            Relation::Conflict
        );

        // 资产输入本身不是对象同样按冲突处理。
        assert_eq!(
            relation(&body(json!([])), &json!("model")),
            Relation::Conflict
        );
    }

    #[test]
    fn conflict_on_invalid_body() {
        let asset = asset();
        // 缺 resources 键、resources 非数组、body 不是对象。
        assert_eq!(relation(&json!({}), &asset), Relation::Conflict);
        assert_eq!(
            relation(&json!({"resources": {}}), &asset),
            Relation::Conflict
        );
        assert_eq!(relation(&json!([]), &asset), Relation::Conflict);
        // 资源行不是对象。
        assert_eq!(
            relation(&body(json!([row(), "junk"])), &asset),
            Relation::Conflict
        );
        // 资源行缺 id 或 id 不是字符串。
        assert_eq!(
            relation(&body(json!([{"version": VERSION_ID}])), &asset),
            Relation::Conflict
        );
        assert_eq!(
            relation(&body(json!([{"id": 42}])), &asset),
            Relation::Conflict
        );
    }
}
