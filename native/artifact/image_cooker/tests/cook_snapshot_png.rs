//! 用固定 PNG 回读像素与内容身份，覆盖透明色、半透明色和自上而下的行序。
use gg_image_cooker::{CookRequest, SettingsBinding, SourceBinding, cook_snapshot_png};
use serde_json::Value;
use sha2::{Digest, Sha256};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d,
    0x24, 0x00, 0x00, 0x00, 0x14, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xc0,
    0xc0, 0xf0, 0x9f, 0xa1, 0x01, 0x44, 0x82, 0x01, 0x00, 0x36, 0xe0, 0x08, 0x79, 0xb1, 0xc4, 0xf9,
    0xdd, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
const RGBA: [u8; 16] = [
    255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 255,
];
const METADATA: &[u8] = br#"{"assetType":"image","importSettings":{"settingsKind":"image.import","settingsVersion":1,"values":{"alphaMode":"straight","colorSpace":"srgb","compression":"lossless","filter":"nearest","maxDimension":null,"mipmaps":false,"pixelsPerMeter":12.5,"wrap":"clamp"}}}"#;
const SETTINGS: &[u8] = br#"{"unitsPerMeter":25}"#;

fn digest(data: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(data))
}

fn request() -> CookRequest {
    CookRequest {
        source: SourceBinding {
            asset_id: "20000000-0000-4000-8000-000000000002".into(),
            asset_version_id: "30000000-0000-4000-8000-000000000003".into(),
            source_hash: digest(PNG),
            source_bytes: PNG.len().to_string(),
            metadata_hash: digest(METADATA),
            metadata_bytes: METADATA.len().to_string(),
            media_type: "image/png".into(),
        },
        settings: SettingsBinding {
            document_id: "40000000-0000-4000-8000-000000000004".into(),
            document_version_id: "50000000-0000-4000-8000-000000000005".into(),
            schema_version: 2,
            hash: digest(SETTINGS),
            bytes: SETTINGS.len().to_string(),
        },
        cooker_build: digest(b"fixture build"),
        profile_hash: digest(b"fixture profile"),
    }
}

#[test]
fn decodes_and_binds_exact_pixels() {
    let req = request();
    let cook = || cook_snapshot_png(&req, PNG, METADATA, SETTINGS).unwrap();
    let first = cook();
    let second = cook();
    assert_eq!(first.image.pixels, RGBA);
    assert_eq!(first.image.pixels, second.image.pixels);
    assert_eq!(first.descriptor, second.descriptor);
    assert_eq!(first.cook_key_preimage, second.cook_key_preimage);
    assert_eq!(first.texture_key, digest(&first.descriptor));
    assert_eq!(first.cook_key, digest(&first.cook_key_preimage));
    let descriptor: Value = serde_json::from_slice(&first.descriptor).unwrap();
    assert_eq!(descriptor["sourceBlobHash"], digest(PNG));
    assert_eq!(
        descriptor["sourceSize"],
        serde_json::json!({"width":2, "height":2})
    );
    assert_eq!(
        descriptor["levels"][0]["block"],
        serde_json::json!({"bytes":"16","hash":digest(&RGBA)})
    );
}

#[test]
fn rejects_changed_snapshot_blocks() {
    let req = request();
    // 仅改一个数字，保持长度相同，确保拒绝依赖真实摘要。
    let changed = String::from_utf8(METADATA.to_vec())
        .unwrap()
        .replace("12.5", "12.6");
    for (metadata, settings) in [
        (changed.as_bytes(), SETTINGS),
        (METADATA, br#"{"unitsPerMeter":26}"#.as_slice()),
    ] {
        assert_eq!(
            cook_snapshot_png(&req, PNG, metadata, settings)
                .unwrap_err()
                .code,
            "HASH_MISMATCH"
        );
    }
}
