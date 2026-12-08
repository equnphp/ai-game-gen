//! H5 开发包 `file-manifest.json` 的纯内存核对。
//!
//! 与 native/artifact/h5/staging.cpp 的生成合同以及 native/tools/h5/package.py 的
//! final 打包器逐字对齐：清单 JSON 形状、行排序、MIME 表、路径合法性、大小写
//! 别名冲突、总量预算和规范编码全部一致。本模块不做任何文件系统遍历或 IO，
//! 原字节由宿主通过句柄读出后传入。

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::btree_map::Entry as MapEntry;
use std::collections::{BTreeMap, BTreeSet};

/// 与 staging.hpp 的 development_budget 一致：全部 payload 加清单本身的总字节上限。
pub(super) const BUDGET: u64 = 268435456;
/// 与 staging.hpp 的 file_manifest_name 一致：清单在包根目录的固定文件名。
pub(super) const NAME: &str = "file-manifest.json";

/// 冻结的开发目标三元组，与 staging.cpp 写入清单的值相同。
const FORMAT: &str = "gg-h5-file-manifest/1";
const PROFILE_ID: &str = "h5-v1";
const LAYOUT: &str = "gg-h5-static-graph1-dev/1";
/// 与 staging.hpp 的 development_ruleset 一致。
const WEBAUDIO_LAYOUT: &str = "gg-h5-static-graph1-webaudio-pcm-dev/1";
use crate::h5_install::{RULESET, WEBAUDIO_RULESET};

/// 已核对通过的包内容。files 是全部 payload（不含清单自身），directories 父先子后。
#[derive(Clone, Debug)]
pub(super) struct Inventory {
    pub(super) files: Vec<Entry>,
    pub(super) directories: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) path: String,
    pub(super) bytes: u64,
    pub(super) sha256: String,
}

/// 清单 JSON 的精确形状：deny_unknown_fields 拒绝多余字段，serde 拒绝缺字段和错型。
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    files: Vec<Row>,
    format: String,
    #[serde(rename = "targetLayout")]
    target_layout: String,
    #[serde(rename = "targetProfileId")]
    target_profile_id: String,
    #[serde(rename = "targetRulesetHash")]
    target_ruleset_hash: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    bytes: u64,
    mime: String,
    path: String,
    sha256: String,
}

/// 名字登记表中的占用记录：拼写与种类都不得被别名覆盖。
struct Claim {
    spelling: String,
    directory: bool,
}

/// 计算 `sha256:<64 位小写十六进制>`，与 value.cpp 的 Hasher::finish 输出一致。
pub(super) fn digest(bytes: &[u8]) -> String {
    const HEX: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let mut text = String::with_capacity(71);
    text.push_str("sha256:");
    for byte in Sha256::digest(bytes) {
        text.push(HEX[usize::from(byte >> 4)]);
        text.push(HEX[usize::from(byte & 0x0f)]);
    }
    text
}

/// 核对最终清单原字节并还原包内容。`expected_hash` 是宿主记录的清单整体摘要；
/// 摘要不符或任何合同违规都返回 `Err(())`。
pub(super) fn parse(raw: &[u8], expected_hash: &str) -> Result<Inventory, ()> {
    // 先按完整原字节核对 SHA，再做任何结构判断。
    if digest(raw) != expected_hash {
        return Err(());
    }
    let document: Document = serde_json::from_slice(raw).map_err(|_| ())?;
    // final 打包器以 sort_keys、紧凑分隔符和 ensure_ascii=False 编码。重编码逐字节
    // 等价即可同时拒绝多余空白、重复键、乱序键和非规范转义。
    let canonical = serde_json::to_vec(&document).map_err(|_| ())?;
    if canonical != raw {
        return Err(());
    }
    // 两种清单都由已回读的同一原字节摘要进入提交与恢复；布局与规则集必须成对。
    let route = (
        document.target_layout.as_str(),
        document.target_ruleset_hash.as_str(),
    );
    if document.format != FORMAT
        || document.target_profile_id != PROFILE_ID
        || !matches!(
            route,
            (LAYOUT, RULESET) | (WEBAUDIO_LAYOUT, WEBAUDIO_RULESET)
        )
    {
        return Err(());
    }
    // staging 要求至少一个 payload；空集合不可发布。
    if document.files.is_empty() {
        return Err(());
    }

    let mut names: BTreeMap<String, Claim> = BTreeMap::new();
    // 清单自身先以普通文件登记：payload 不得占用、遮蔽该名字或以其为目录前缀。
    if !register(&mut names, NAME) {
        return Err(());
    }
    let mut files = Vec::with_capacity(document.files.len());
    let mut directories = BTreeSet::new();
    let mut previous = String::new();
    let mut payload = 0u64;
    for row in document.files {
        // 行按 path 字节升序严格排列，与 staging 的有序映射和 package.py 的 sorted() 相同。
        if row.path.as_bytes() <= previous.as_bytes() {
            return Err(());
        }
        previous.clear();
        previous.push_str(&row.path);
        if !register(&mut names, &row.path) {
            return Err(());
        }
        // 每行 MIME 必须与扩展名按冻结表精确对应，且扩展名必须受支持。
        if Some(row.mime.as_str()) != mime_of(&row.path) {
            return Err(());
        }
        if !is_content_hash(&row.sha256) {
            return Err(());
        }
        payload = payload.checked_add(row.bytes).ok_or(())?;
        // 目录集合来自路径前缀；BTreeSet 按字节升序输出，父前缀严格先于子项。
        let mut start = 0;
        while let Some(offset) = row.path[start..].find('/') {
            start += offset;
            directories.insert(row.path[..start].to_string());
            start += 1;
        }
        files.push(Entry {
            path: row.path,
            bytes: row.bytes,
            sha256: row.sha256,
        });
    }
    // 总量合同：payload 加清单本身的字节数不得超过开发预算。
    let total = match payload.checked_add(u64::try_from(raw.len()).map_err(|_| ())?) {
        Some(total) => total,
        None => return Err(()),
    };
    if total > BUDGET {
        return Err(());
    }
    Ok(Inventory {
        files,
        directories: directories.into_iter().collect(),
    })
}

/// 按 staging.cpp 的 register_path 逐段登记路径并核冲突。
fn register(names: &mut BTreeMap<String, Claim>, path: &str) -> bool {
    if path.is_empty() || path.len() > 512 {
        return false;
    }
    let mut start = 0;
    loop {
        let slash = path[start..].find('/');
        let (end, directory) = match slash {
            Some(offset) => (start + offset, true),
            None => (path.len(), false),
        };
        if !check_segment(&path[start..end]) {
            return false;
        }
        let prefix = &path[..end];
        let key = prefix.to_ascii_lowercase();
        match names.entry(key) {
            MapEntry::Vacant(slot) => {
                slot.insert(Claim {
                    spelling: prefix.to_string(),
                    directory,
                });
            }
            MapEntry::Occupied(slot) => {
                // 重复声明同一目录合法；禁止大小写别名、同名文件和文件占用目录路径。
                let claim = slot.get();
                if !(directory && claim.directory && claim.spelling == prefix) {
                    return false;
                }
            }
        }
        if !directory {
            return true;
        }
        start = end + 1;
    }
}

/// 逐段核验便携 URL 段：只允许有限的 ASCII 字符，拒绝点号首尾与 Windows 设备名。
fn check_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 || bytes[0] == b'.' || bytes[bytes.len() - 1] == b'.' {
        return false;
    }
    if !bytes
        .iter()
        .all(|byte| matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.'))
    {
        return false;
    }
    let base = segment[..segment.find('.').unwrap_or(segment.len())].to_ascii_lowercase();
    if matches!(base.as_str(), "con" | "prn" | "aux" | "nul") {
        return false;
    }
    // com0-9 与 lpt0-9 这类设备端口名在任意扩展名前都不可用。
    !(base.len() == 4
        && (base.starts_with("com") || base.starts_with("lpt"))
        && base.as_bytes()[3].is_ascii_digit())
}

/// 与 staging.cpp 相同的冻结 MIME 表；按最后一段的最后扩展名（ASCII 折叠）匹配。
fn mime_of(path: &str) -> Option<&'static str> {
    let name = match path.rfind('/') {
        Some(index) => &path[index + 1..],
        None => path,
    };
    let dot = name.rfind('.')?;
    match name[dot..].to_ascii_lowercase().as_str() {
        ".html" => Some("text/html; charset=utf-8"),
        ".js" => Some("text/javascript; charset=utf-8"),
        ".wasm" => Some("application/wasm"),
        ".json" => Some("application/json"),
        ".bin" => Some("application/octet-stream"),
        ".txt" => Some("text/plain; charset=utf-8"),
        _ => None,
    }
}

/// `sha256:` 加 64 位小写十六进制，与 value.cpp 的 content_hash 形状一致。
fn is_content_hash(text: &str) -> bool {
    let Some(hex) = text.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64
        && hex
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h5_release_manifest_requires_matched_layout_and_ruleset() {
        let parse_route = |layout: &str, ruleset: &str| {
            let payload = b"<html></html>";
            let document = Document {
                files: vec![Row {
                    bytes: payload.len() as u64,
                    mime: mime_of("index.html").unwrap().into(),
                    path: "index.html".into(),
                    sha256: digest(payload),
                }],
                format: FORMAT.into(),
                target_layout: layout.into(),
                target_profile_id: PROFILE_ID.into(),
                target_ruleset_hash: ruleset.into(),
            };
            let raw = serde_json::to_vec(&document).unwrap();
            parse(&raw, &digest(&raw))
        };
        // 两档可以提交，错配时即使整份清单重新计算了摘要也必须拒绝。
        assert!(parse_route(LAYOUT, RULESET).is_ok());
        assert!(parse_route(WEBAUDIO_LAYOUT, WEBAUDIO_RULESET).is_ok());
        assert!(parse_route(WEBAUDIO_LAYOUT, RULESET).is_err());
        assert!(parse_route(LAYOUT, WEBAUDIO_RULESET).is_err());
    }
}
