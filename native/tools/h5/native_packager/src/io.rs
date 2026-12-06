//! 受控工作槽内的读取、规范 JSON、清单与原子私有 staging。

use crate::{RULESET, Result, require};
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, Prefix};

pub(crate) type Files = BTreeMap<String, Vec<u8>>;
const REPARSE: u32 = 0x400;
const OPEN_REPARSE: u32 = 0x0020_0000;
const MANIFEST: &str = "file-manifest.json";

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
pub(crate) fn descriptor(key: &str, name: &str, bytes: &[u8]) -> Value {
    json!({key:name, "bytes":bytes.len(), "sha256":digest(bytes)})
}
pub(crate) fn canonical(json: &Value) -> Result<Vec<u8>> {
    serde_json::to_vec(json).map_err(|_| "INVALID_JSON".into())
}

// serde_json 默认覆盖重复字段。对外部证据使用拒绝重名的递归解析。
struct Unique;
impl<'de> DeserializeSeed<'de> for Unique {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Unique {
    type Value = Value;
    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JSON value without duplicate keys")
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> std::result::Result<Value, E> {
        Ok(json!(value))
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Value, E> {
        Ok(json!(value))
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Value, E> {
        Ok(json!(value))
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("nonfinite number"))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Value, E> {
        Ok(json!(value))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
        let mut rows = Vec::new();
        while let Some(value) = seq.next_element_seed(Unique)? {
            rows.push(value);
        }
        Ok(Value::Array(rows))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.insert(key, map.next_value_seed(Unique)?).is_some() {
                return Err(de::Error::custom("duplicate key"));
            }
        }
        Ok(Value::Object(object))
    }
}
pub(crate) fn parse(bytes: &[u8]) -> Result<Value> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let value = Unique
        .deserialize(&mut reader)
        .map_err(|_| "INVALID_JSON")?;
    reader.end().map_err(|_| "INVALID_JSON")?;
    Ok(value)
}

pub(crate) fn safe_relative(name: &str, allow_plus: bool) -> Result<()> {
    require(
        !name.is_empty() && name.len() <= if allow_plus { 768 } else { 512 },
        "INVALID_RELATIVE_PATH",
    )?;
    for part in name.split('/') {
        let base = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let device = matches!(base.as_str(), "con" | "prn" | "aux" | "nul")
            || (base.len() == 4
                && (base.starts_with("com") || base.starts_with("lpt"))
                && base.as_bytes()[3].is_ascii_digit());
        require(
            !part.is_empty()
                && part.len() <= 255
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !device
                && part.bytes().all(|value| {
                    value.is_ascii_alphanumeric()
                        || b"-_.".contains(&value)
                        || (allow_plus && value == b'+')
                }),
            "INVALID_RELATIVE_PATH",
        )?;
    }
    Ok(())
}

pub(crate) fn folder(slot: &Path, path: &Path) -> Result<()> {
    let fixed_drive = matches!(slot.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)));
    require(
        fixed_drive
            && slot.is_absolute()
            && path.strip_prefix(slot).is_ok()
            && path
                .components()
                .all(|part| !matches!(part, Component::ParentDir | Component::CurDir)),
        "PATH_OUTSIDE_SLOT",
    )?;
    // 槽外祖先由宿主核验并持有。LPAC 只核验发生访问的槽内对象。
    for ancestor in path
        .ancestors()
        .take_while(|ancestor| ancestor.starts_with(slot))
    {
        let meta = fs::symlink_metadata(ancestor).map_err(|_| "SLOT_DIRECTORY_UNAVAILABLE")?;
        require(
            meta.is_dir() && meta.file_attributes() & REPARSE == 0,
            "SLOT_REPARSE_POINT",
        )?;
    }
    Ok(())
}

pub(crate) fn read(slot: &Path, file: &Path, max: u64) -> Result<Vec<u8>> {
    folder(slot, file.parent().ok_or("INPUT_PARENT_MISSING")?)?;
    let raw = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(OPEN_REPARSE)
        .open(file)
        .map_err(|_| "INPUT_OPEN_FAILED")?;
    let identity = file_identity(&raw)?;
    let before = raw.metadata().map_err(|_| "INPUT_METADATA_FAILED")?;
    require(
        before.is_file() && before.file_attributes() & REPARSE == 0 && before.len() <= max,
        "INVALID_INPUT_FILE",
    )?;
    let mut bytes = Vec::new();
    (&raw)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "INPUT_READ_FAILED")?;
    require(
        bytes.len() as u64 == before.len() && file_identity(&raw)? == identity,
        "INPUT_CHANGED",
    )?;
    Ok(bytes)
}

pub(crate) fn tree(slot: &Path, root: &Path) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    folder(slot, root)?;
    let mut files = BTreeSet::new();
    let mut folders = BTreeSet::new();
    let mut pending = vec![(root.to_path_buf(), String::new())];
    while let Some((directory, prefix)) = pending.pop() {
        for entry in fs::read_dir(directory).map_err(|_| "INPUT_DIRECTORY_READ_FAILED")? {
            let entry = entry.map_err(|_| "INPUT_DIRECTORY_READ_FAILED")?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "INVALID_INPUT_PATH")?;
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            safe_relative(&relative, true)?;
            let metadata =
                fs::symlink_metadata(entry.path()).map_err(|_| "INPUT_METADATA_FAILED")?;
            require(
                metadata.file_attributes() & REPARSE == 0,
                "INPUT_REPARSE_POINT",
            )?;
            if metadata.is_dir() {
                folders.insert(relative.clone());
                pending.push((entry.path(), relative));
            } else {
                require(metadata.is_file(), "INVALID_INPUT_FILE")?;
                files.insert(relative);
            }
        }
    }
    Ok((files, folders))
}

pub(crate) fn aliases<'a>(
    names: impl IntoIterator<Item = &'a str>,
    allow_plus: bool,
) -> Result<BTreeSet<String>> {
    let mut spellings = BTreeMap::new();
    let mut directories = BTreeSet::new();
    for name in names {
        safe_relative(name, allow_plus)?;
        for (prefix, directory) in name
            .match_indices('/')
            .map(|(index, _)| (&name[..index], true))
            .chain([(name, false)])
        {
            if let Some(old) = spellings.insert(prefix.to_ascii_lowercase(), (prefix, directory)) {
                require(directory && old == (prefix, true), "PACKAGE_PATH_ALIAS")?;
            }
            if directory {
                directories.insert(prefix.to_owned());
            }
        }
    }
    Ok(directories)
}

fn mime(name: &str) -> Result<&'static str> {
    match name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => Ok("text/html; charset=utf-8"),
        Some("js") => Ok("text/javascript; charset=utf-8"),
        Some("json") => Ok("application/json"),
        Some("wasm") => Ok("application/wasm"),
        Some("bin") => Ok("application/octet-stream"),
        Some("txt") => Ok("text/plain; charset=utf-8"),
        _ => Err("INVALID_H5_FILE_TYPE".into()),
    }
}

pub(crate) fn write_site(slot: &Path, output: &Path, files: &Files) -> Result<Value> {
    write_site_bound(slot, output, files, RULESET, "gg-h5-static-graph1-dev/1")
}

pub(crate) fn write_site_bound(
    slot: &Path,
    output: &Path,
    files: &Files,
    ruleset: &str,
    layout: &str,
) -> Result<Value> {
    let parent = output.parent().ok_or("OUTPUT_PARENT_MISSING")?;
    folder(slot, parent)?;
    require(
        matches!(fs::symlink_metadata(output), Err(error) if error.kind() == std::io::ErrorKind::NotFound),
        "OUTPUT_ALREADY_EXISTS",
    )?;
    let directories = aliases(files.keys().map(String::as_str).chain([MANIFEST]), false)?;
    let mut rows = Vec::new();
    let mut total: usize = 0;
    for (name, data) in files {
        let mut row = descriptor("path", name, data);
        row["mime"] = json!(mime(name)?);
        rows.push(row);
        total = total.checked_add(data.len()).ok_or("PACKAGE_BUDGET")?;
    }
    let manifest = canonical(
        &json!({"format":"gg-h5-file-manifest/1", "targetProfileId":"h5-v1",
        "targetLayout":layout, "targetRulesetHash":ruleset, "files":rows}),
    )?;
    total = total.checked_add(manifest.len()).ok_or("PACKAGE_BUDGET")?;
    require(total <= 268_435_456, "PACKAGE_BUDGET")?;

    // 宿主为每次尝试创建新 out。这个私有兄弟目录排他占用，全部回读后才更名。
    let staging = parent.join(".gg-h5-native-stage");
    fs::create_dir(&staging).map_err(|_| "STAGING_EXISTS_OR_UNAVAILABLE")?;
    let result = (|| {
        for directory in directories {
            fs::create_dir(staging.join(directory)).map_err(|_| "STAGING_DIRECTORY_FAILED")?;
        }
        for (name, content) in files {
            write_checked(slot, &staging.join(name), content)?;
        }
        write_checked(slot, &staging.join(MANIFEST), &manifest)?;
        let from: Vec<u16> = staging.as_os_str().encode_wide().chain([0]).collect();
        let to: Vec<u16> = output.as_os_str().encode_wide().chain([0]).collect();
        require(
            unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 8) } != 0,
            "OUTPUT_NO_REPLACE_FAILED",
        )
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result?;
    Ok(
        json!({"bytes":total,"manifestSha256":digest(&manifest),"scope":"development_only","release_permitted":false}),
    )
}

fn write_checked(slot: &Path, path: &Path, data: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)
        .map_err(|_| "STAGING_FILE_CREATE_FAILED")?;
    file.write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(|_| "STAGING_WRITE_FAILED")?;
    drop(file);
    require(
        read(slot, path, data.len() as u64)? == data,
        "STAGING_READBACK_MISMATCH",
    )
}

#[repr(C)]
struct FileInfo {
    attributes: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    volume: u32,
    size_hi: u32,
    size_lo: u32,
    links: u32,
    index_hi: u32,
    index_lo: u32,
}
fn file_identity(file: &File) -> Result<(u32, u32, u32, u32, u32, [u32; 2])> {
    let mut info: FileInfo = unsafe { std::mem::zeroed() };
    require(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.links == 1
            && info.attributes & REPARSE == 0,
        "INPUT_ALIAS_OR_METADATA_FAILED",
    )?;
    Ok((
        info.volume,
        info.index_hi,
        info.index_lo,
        info.size_hi,
        info.size_lo,
        info.written,
    ))
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut FileInfo) -> i32;
    fn MoveFileExW(source: *const u16, target: *const u16, flags: u32) -> i32;
}
