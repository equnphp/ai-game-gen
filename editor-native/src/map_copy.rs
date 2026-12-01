// 地图文案随程序内嵌；用户语言从旧版编辑器配置只读继承。
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::Path,
    sync::OnceLock,
};

const LOCALES: [&str; 7] = ["en", "zh-Hans", "zh-Hant", "ja", "ko", "es", "fr"];
const PROFILE_LIMIT: u64 = 8192;
type Strings = BTreeMap<String, [String; LOCALES.len()]>;
static STRINGS: OnceLock<Strings> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Copy {
    locale: usize,
}

impl Copy {
    pub fn for_projects(projects: &Path) -> Self {
        let locale = projects
            .parent()
            .and_then(|root| load_locale(&root.join("editor-profile/editor-locale-v1.json")))
            .unwrap_or(0);
        Self { locale }
    }

    pub fn t(&self, key: &str) -> &str {
        let strings = STRINGS.get_or_init(|| {
            serde_json::from_str(include_str!("map_locales/copy.json"))
                .expect("embedded map copy must be valid JSON")
        });
        strings.get(key).map_or("", |row| row[self.locale].as_str())
    }
}

// 沿用 v1 去除 checksum 后的紧凑 JSON 摘要；配置无效时回退到英文。
fn load_locale(path: &Path) -> Option<usize> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > PROFILE_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(PROFILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > PROFILE_LIMIT {
        return None;
    }
    let mut value: Value = serde_json::from_slice(&bytes).ok()?;
    if value["schemaVersion"] != 1 {
        return None;
    }
    let checksum = value.as_object_mut()?.remove("checksum")?;
    let payload = serde_json::to_vec(&value).ok()?;
    if checksum.as_str()? != format!("{:x}", Sha256::digest(&payload)) {
        return None;
    }
    let locale = value["locale"].as_str()?;
    LOCALES.iter().position(|supported| *supported == locale)
}
