//! 固定 PNG 回读像素与内容身份；负例覆盖快照块被改、请求形状非法与 Settings2 被替换。
use super::png_cook::{cook, digest};
use serde_json::Value;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d,
    0x24, 0x00, 0x00, 0x00, 0x14, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xc0,
    0xc0, 0xf0, 0x9f, 0xa1, 0x01, 0x44, 0x82, 0x01, 0x00, 0x36, 0xe0, 0x08, 0x79, 0xb1, 0xc4, 0xf9,
    0xdd, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
const RGBA: [u8; 16] = [255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 255];
const METADATA: &[u8] = br#"{"assetType":"image","importSettings":{"settingsKind":"image.import","settingsVersion":1,"values":{"alphaMode":"straight","colorSpace":"srgb","compression":"lossless","filter":"nearest","maxDimension":null,"mipmaps":false,"pixelsPerMeter":12.5,"wrap":"clamp"}}}"#;
const SETTINGS: &[u8] = br#"{"unitsPerMeter":25}"#;

// 与 C++ 编译器生成的 CookRequest 同形：source、settings、cookerBuild、profileHash。
fn request() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "source": {"assetId": "20000000-0000-4000-8000-000000000002",
            "assetVersionId": "30000000-0000-4000-8000-000000000003",
            "sourceHash": digest(PNG), "sourceBytes": PNG.len().to_string(),
            "metadataHash": digest(METADATA), "metadataBytes": METADATA.len().to_string(), "mediaType": "image/png"},
        "settings": {"documentId": "40000000-0000-4000-8000-000000000004",
            "documentVersionId": "50000000-0000-4000-8000-000000000005", "schemaVersion": 2,
            "hash": digest(SETTINGS), "bytes": SETTINGS.len().to_string()},
        "cookerBuild": digest(b"fixture build"), "profileHash": digest(b"fixture profile")
    }))
    .unwrap()
}

#[test]
fn cooks_fixed_png_and_returns_bound_parts() {
    let first = cook(&request(), PNG, METADATA, SETTINGS).unwrap();
    let second = cook(&request(), PNG, METADATA, SETTINGS).unwrap();
    assert_eq!(first.rgba, RGBA);
    assert_eq!(first.descriptor, second.descriptor);
    assert_eq!(first.preimage, second.preimage);
    let descriptor: Value = serde_json::from_slice(&first.descriptor).unwrap();
    assert_eq!(descriptor["sourceBlobHash"], digest(PNG));
    assert_eq!(descriptor["levels"][0]["block"]["hash"], digest(&RGBA));
    assert_eq!(digest(&first.preimage), descriptor["cookKey"].as_str().unwrap());
}

#[test]
fn rejects_changed_blocks_and_shapes() {
    // 仅改一个数字并保持长度相同：拒绝必须依赖真实摘要。
    let changed = String::from_utf8(METADATA.to_vec()).unwrap().replace("12.5", "12.6");
    assert_eq!(cook(&request(), PNG, changed.as_bytes(), SETTINGS).unwrap_err(), "HASH_MISMATCH");
    assert_eq!(cook(&request(), PNG, METADATA, br#"{"unitsPerMeter":26}"#).unwrap_err(), "HASH_MISMATCH");
    assert_eq!(cook(&request(), PNG, METADATA, &[]).unwrap_err(), "HASH_MISMATCH");
    assert_eq!(cook(b"{", PNG, METADATA, SETTINGS).unwrap_err(), "INVALID_MESSAGE");
    // 未知字段与类型不符都必须拒绝：CookRequest 不接受额外成员。
    let mut extra: Value = serde_json::from_slice(&request()).unwrap();
    extra["extra"] = Value::Bool(true);
    let extra = serde_json::to_vec(&extra).unwrap();
    assert_eq!(cook(&extra, PNG, METADATA, SETTINGS).unwrap_err(), "INVALID_MESSAGE");
    let mut typed: Value = serde_json::from_slice(&request()).unwrap();
    typed["source"]["sourceBytes"] = Value::Number(73.into());
    let typed = serde_json::to_vec(&typed).unwrap();
    assert_eq!(cook(&typed, PNG, METADATA, SETTINGS).unwrap_err(), "INVALID_MESSAGE");
    assert_eq!(cook(br#"{"source":{}}"#, PNG, METADATA, SETTINGS).unwrap_err(), "INVALID_MESSAGE");
    let mut foreign = request();
    let mut value: Value = serde_json::from_slice(&foreign).unwrap();
    value["cookerBuild"] = Value::String("not-a-digest".into());
    foreign = serde_json::to_vec(&value).unwrap();
    assert_eq!(cook(&foreign, PNG, METADATA, SETTINGS).unwrap_err(), "INVALID_COOK_BINDING");
}