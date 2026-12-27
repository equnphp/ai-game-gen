//! 编辑器的探索玩法配方与玩家共用。包中只放确定性生成参数，不带工程路径、聊天或受限 GLB。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    #[serde(rename = "2d")]
    Flat,
    #[serde(rename = "2.5d")]
    Iso,
    #[serde(rename = "3d")]
    Third,
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Spec {
    pub name: String,
    pub seed: u32,
    pub radius: u16,
    pub goal: u8,
    pub view: View,
    // 旧配方严格保留五字段。显式 null 不能冒充缺省字段进入历史目录。
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_weather"
    )]
    pub weather: Option<crate::weather::Settings>,
}
fn read_weather<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<crate::weather::Settings>, D::Error> {
    crate::weather::Settings::deserialize(d).map(Some)
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
pub(crate) type Result<T> = std::result::Result<T, &'static str>;
pub(crate) const BAD: &str = "WORLD_INVALID";
pub(crate) const STORAGE: &str = "WORLD_STORAGE";
pub(crate) const LIMIT: usize = 4096;
impl Spec {
    pub fn check(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.name.trim() != self.name
            || self.name.chars().any(char::is_control)
            || self.name.chars().count() > 80
            || !(16..=512).contains(&self.radius)
            || !(1..=128).contains(&self.goal)
            || self.weather.is_some_and(|w| !w.valid())
        {
            return Err(BAD);
        }
        Ok(())
    }
    pub fn format(&self) -> &'static str {
        if self.weather.is_some() {
            "gg-world-player/2"
        } else {
            "gg-world-player/1"
        }
    }
    pub fn hash(&self) -> String {
        digest(&canonical(
            &serde_json::json!({"format":self.format(),"mode":"explore","world":self}),
        ))
    }
    pub fn bound(&self) -> i32 {
        i32::from(self.radius)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Package {
    format: String,
    mode: String,
    snapshot: String,
    pub locale: usize,
    pub world: Spec,
    content_hash: String,
}
// 不依赖 serde_json 是否启用了 preserve_order，所有层级固定为键升序。
fn canonical(value: &serde_json::Value) -> Vec<u8> {
    let mut v = value.clone();
    v.sort_all_objects();
    serde_json::to_vec(&v).expect("closed world values")
}
impl Package {
    fn new(world: Spec, locale: usize) -> Result<Self> {
        world.check()?;
        if locale >= 7 {
            return Err(BAD);
        }
        let snapshot = world.hash();
        // 为离线玩家确定独立的配方版本。内容摘要另绑定格式、玩法和语言。
        let content_hash = digest(&canonical(
            &serde_json::json!({"format":world.format(),"mode":"explore","snapshot":snapshot,"locale":locale,"world":&world}),
        ));
        Ok(Self {
            format: world.format().into(),
            mode: "explore".into(),
            snapshot,
            locale,
            world,
            content_hash,
        })
    }
    pub fn encode(world: Spec, locale: usize) -> Result<Vec<u8>> {
        Ok(canonical(
            &serde_json::to_value(Self::new(world, locale)?).map_err(|_| BAD)?,
        ))
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > LIMIT {
            return Err(BAD);
        }
        let p: Self = serde_json::from_slice(bytes).map_err(|_| BAD)?;
        let expected = Self::new(p.world.clone(), p.locale)?;
        if bytes != Self::encode(p.world.clone(), p.locale)?
            || p.format != expected.format
            || p.mode != expected.mode
            || p.snapshot != expected.snapshot
            || p.content_hash != expected.content_hash
        {
            return Err(BAD);
        }
        Ok(p)
    }
}
// 文件名只由调用方给出的固定类别与本地计算的十六进制摘要组成。
pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    let info = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(STORAGE),
        Ok(v) => v,
    };
    if !info.is_file() || info.len() > LIMIT as u64 {
        return Err(STORAGE);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| STORAGE)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| STORAGE)?;
    if bytes.len() > LIMIT {
        return Err(STORAGE);
    }
    Ok(Some(bytes))
}
pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    if bytes.len() > LIMIT || path.is_symlink() {
        return Err(STORAGE);
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = fs::File::create_new(&tmp).map_err(|_| STORAGE)?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(target_os = "android")]
        fs::File::open(path.parent().unwrap())?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|_| STORAGE)
}
#[cfg(test)]
pub(crate) fn fixture() -> Spec {
    Spec {
        name: "雾林".into(),
        seed: 7138,
        radius: 128,
        goal: 5,
        view: View::Third,
        weather: None,
    }
}
#[test]
fn three_projections_are_part_of_the_snapshot() {
    for view in [View::Flat, View::Iso, View::Third] {
        let mut world = fixture();
        world.view = view;
        let b = Package::encode(world.clone(), 6).unwrap();
        assert_eq!(Package::decode(&b).unwrap().world, world);
        let mut p: serde_json::Value = serde_json::from_slice(&b).unwrap();
        for (key, value) in [
            ("locale", serde_json::json!(0)),
            ("mode", serde_json::json!("combat")),
            ("raw", serde_json::json!(0)),
        ] {
            let mut changed = p.clone();
            changed[key] = value;
            assert!(Package::decode(&serde_json::to_vec(&changed).unwrap()).is_err());
        }
        p["world"]["seed"] = serde_json::json!(0);
        assert!(Package::decode(&serde_json::to_vec(&p).unwrap()).is_err());
    }
}
#[test]
fn weather_world_versions_are_closed_and_do_not_alias() {
    let mut spec = fixture();
    let legacy = spec.hash();
    let old = Package::encode(spec.clone(), 0).unwrap();
    let base: serde_json::Value = serde_json::from_slice(&old).unwrap();
    assert_eq!(base["format"], "gg-world-player/1");
    assert!(base["world"].get("weather").is_none());
    spec.weather = Some(crate::weather::Settings {
        mode: 4,
        wind: -90,
        period: 45,
        strength: 92,
        lightning: true,
    });
    let bytes = Package::encode(spec.clone(), 0).unwrap();
    let new = Package::decode(&bytes).unwrap();
    assert_eq!(new.format, "gg-world-player/2");
    assert_ne!(legacy, new.snapshot);
    assert_eq!(spec, new.world);
    let value = serde_json::to_value(new).unwrap();
    let mut changed = value.clone();
    changed["world"]["weather"]["wind"] = serde_json::json!(-89);
    assert!(Package::decode(&canonical(&changed)).is_err());
    for (mut bad, version) in [(base, "gg-world-player/2"), (value, "gg-world-player/1")] {
        bad["format"] = serde_json::json!(version);
        assert!(Package::decode(&canonical(&bad)).is_err());
        bad["world"]["weather"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Spec>(bad["world"].clone()).is_err());
    }
    eprintln!(
        "GG_WEATHER_PACKAGE {}",
        std::str::from_utf8(&bytes).unwrap()
    );
}
#[test]
fn bounds_are_checked_before_world_allocation() {
    let mut w = fixture();
    w.goal = 129;
    assert!(Package::encode(w.clone(), 1).is_err());
    w.goal = 1;
    w.radius = 0;
    assert!(Package::encode(w.clone(), 1).is_err());
    w.radius = 512;
    assert!(Package::encode(w.clone(), 7).is_err());
    assert!(Package::decode(&vec![b' '; LIMIT + 1]).is_err());
}
