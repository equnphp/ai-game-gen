//! 独立核验真实 H5 开发作业站点目录（native/tools/h5/package.py 的冻结输出）。
//! 只依据受控打包器的文件清单、开发回执和绑定证据判定：清单形状、排序、MIME、
//! 路径规则和预算全部沿用打包器定义；错误一律以 Err(中文原因) 返回，不产生任何
//! 可发布结果。成功返回的清单摘要与文件列表（含清单自身）供调用方做最终独立回读。

use crate::core_host::open_selected_file;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path};

// 与打包器一致的冻结身份哈希（native/tools/h5/package.py）。
const TARGET_RULESET_HASH: &str =
    "sha256:3fa6272466d4624013a8f24cb57f9ebd815a5ecddd379bd8a624e1c6282f81f5";
const RUNTIME_PAIR_HASH: &str =
    "sha256:cc429578f1c568bdfcf32b90d8a6e588a70be922780488cbceab3ec04b603471";
const ROUTE_REGISTRATION_HASH: &str =
    "sha256:bada6b6234e71e44da2fc83db78ba76fd8c4d3b5997d5bd97610014db6d01a0d";
const PUBLIC_REGISTRY: &str =
    "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
const TARGET_PROFILE_ID: &str = "h5-v1";
const TARGET_LAYOUT: &str = "gg-h5-static-graph1-dev/1";
const FILE_MANIFEST: &str = "file-manifest.json";
const RECEIPT_FILE: &str = "development-receipt.json";
const BINDING_FILE: &str = "provenance/h5-build-binding.json";
const PACKAGER_INPUTS_FILE: &str = "provenance/packager-build-inputs.json";
// 与打包器一致的 256 MiB 开发预算，含清单自身字节。
const DEVELOPMENT_BUDGET: u64 = 268_435_456;
// 回执与绑定证据都是小体积规范 JSON，超出即视为异常站点。
const JSON_READ_LIMIT: u64 = 1024 * 1024;

// 开发回执的冻结字段集合（打包器 encode 的完整顶层键）。
const RECEIPT_KEYS: [&str; 14] = [
    "artifactManifestHash",
    "browserVerification",
    "componentInstallationBinding",
    "compilerBuild",
    "packagerBuildHash",
    "packagerBuildInputs",
    "partitions",
    "release_permitted",
    "runtimePairHash",
    "runtimeVerification",
    "schema",
    "scope",
    "sourceLicenseVerified",
    "targetRulesetHash",
];

// 绑定证据的冻结字段集合（打包器 encode 的完整顶层键）。
const BINDING_KEYS: [&str; 16] = [
    "acceptedSnapshotRegistries",
    "browserHost",
    "channel",
    "compilerBuild",
    "compilerBuildInputs",
    "compilerModule",
    "hostPlatform",
    "licenseSet",
    "packagerBuildHash",
    "packagerBuildInputs",
    "packagerModule",
    "routeRegistrationHash",
    "runtimePairDescriptorHash",
    "schema",
    "siteTemplate",
    "targetRulesetHash",
];

// 分区中与回执顶层字段一一对应、必须一致的关键字段。
const PARTITION_BOUND_FIELDS: [&str; 5] = [
    "compilerBuild",
    "packagerBuildHash",
    "runtimePairHash",
    "targetRulesetHash",
    "artifactManifestHash",
];

/// 独立回读结果：清单摘要与相对 root 排序的 (路径, 字节数, "sha256:..." 摘要)。
/// 列表包含 file-manifest.json 自身，便于调用方做最终独立回读。
pub struct VerifiedSite {
    pub file_manifest_sha256: String,
    pub files: Vec<(String, u64, String)>,
}

// 内部清单行。
struct Row {
    path: String,
    bytes: u64,
    sha256: String,
}

/// 核验一个由受控打包器发布的 H5 开发站点目录。
/// `expected_partitions` 是同一 job 的可信 H5 ABI 分区；`expected_binding_bytes`
/// 是可信的原始 provenance/h5-build-binding.json 字节。任何不一致都以 Err 返回。
pub fn verify_site(
    root: &std::path::Path,
    expected_partitions: &serde_json::Value,
    expected_binding_bytes: &[u8],
) -> Result<VerifiedSite, String> {
    // 站点根必须是受控工作槽：绝对路径、无穿越、无设备别名、无 symlink/reparse。
    validate_root(root)?;

    // 清单必须真实存在于站点根，字节可完整回读且读取期间稳定。
    let (manifest_len, manifest_sha, buffered) =
        read_verified(root, FILE_MANIFEST, DEVELOPMENT_BUDGET, true)?;
    let manifest_bytes = buffered.ok_or("文件清单字节缺失")?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|_| "file-manifest.json 不是有效 JSON".to_owned())?;
    canonical_bytes(&manifest, &manifest_bytes, "文件清单")?;
    let rows = parse_manifest(&manifest)?;

    // 实际总字节（含清单）不得超过冻结的 256 MiB 开发预算，先于任何文件读取拒绝超额。
    let mut total = manifest_len;
    for row in &rows {
        total = total.checked_add(row.bytes).ok_or("站点总字节数溢出")?;
    }
    if total > DEVELOPMENT_BUDGET {
        return Err(format!(
            "站点实际总字节 {total} 超出开发预算 {DEVELOPMENT_BUDGET}"
        ));
    }

    // 清单必须点名回执与绑定证据，缺一即拒绝。
    if !rows.iter().any(|row| row.path == RECEIPT_FILE) {
        return Err("站点清单缺少 development-receipt.json".into());
    }
    if !rows.iter().any(|row| row.path == BINDING_FILE) {
        return Err("站点清单缺少 provenance/h5-build-binding.json".into());
    }

    // 受控工作槽内的实际目录树必须与清单完全一致：无缺失、无额外文件、无额外目录。
    let (expected_files, expected_dirs) = expected_layout(&rows)?;
    let mut walked_files = BTreeSet::new();
    let mut walked_dirs = BTreeSet::new();
    walk_site(
        root,
        "",
        &expected_files,
        &expected_dirs,
        &mut walked_files,
        &mut walked_dirs,
    )?;
    if walked_files != expected_files {
        let missing = expected_files.difference(&walked_files).count();
        let extra = walked_files.difference(&expected_files).count();
        return Err(format!(
            "站点实际文件与清单不一致：缺失 {missing} 个、多出 {extra} 个"
        ));
    }
    if walked_dirs != expected_dirs {
        return Err("站点实际目录结构与清单不符".into());
    }

    // 逐文件从受控句柄流式读取：实际长度、sha256: 前缀摘要与读取期间稳定性全部核对。
    // 回执与绑定证据额外保留字节用于解析；站点绑定描述符的摘要就地捕获。
    const NEEDED: [&str; 4] = [
        "game.js",
        "index.html",
        "licenses/notice-index.json",
        PACKAGER_INPUTS_FILE,
    ];
    let mut digests: BTreeMap<&str, (u64, String)> = BTreeMap::new();
    let mut receipt_bytes = None;
    let mut binding_bytes = None;
    for row in &rows {
        let collect = matches!(row.path.as_str(), RECEIPT_FILE | BINDING_FILE);
        if collect && row.bytes > JSON_READ_LIMIT {
            return Err(format!("站点回执 JSON 超出读取上限: {}", row.path));
        }
        let (read_len, sha256, buffered) = read_verified(root, &row.path, row.bytes, collect)?;
        if read_len != row.bytes {
            return Err(format!("站点文件读取长度与清单不符: {}", row.path));
        }
        if sha256 != row.sha256 {
            return Err(format!("站点文件 sha256 与清单不符: {}", row.path));
        }
        match row.path.as_str() {
            RECEIPT_FILE => receipt_bytes = buffered,
            BINDING_FILE => binding_bytes = buffered,
            _ => {}
        }
        if let Some(found) = NEEDED.iter().find(|name| **name == row.path) {
            digests.insert(*found, (row.bytes, sha256));
        }
    }

    // 开发回执：规范编码、冻结形状、开发通道字段与 componentInstallationBinding。
    let receipt_bytes = receipt_bytes.ok_or("站点缺少 development-receipt.json 字节")?;
    let receipt: Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|_| "development-receipt.json 不是有效 JSON".to_owned())?;
    canonical_bytes(&receipt, &receipt_bytes, "开发回执")?;
    let receipt_map = exact_keys(&receipt, &RECEIPT_KEYS, "开发回执")?;
    if text_field(receipt_map, "schema", "开发回执")? != "gg-h5-development-receipt/1" {
        return Err("开发回执 schema 不是冻结的开发回执格式".into());
    }
    if text_field(receipt_map, "scope", "开发回执")? != "development_only" {
        return Err("开发回执 scope 不是 development_only".into());
    }
    if receipt_map
        .get("release_permitted")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return Err("开发回执不允许声明可发布".into());
    }
    if receipt_map
        .get("sourceLicenseVerified")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return Err("开发回执不允许声明源码许可已核验".into());
    }
    if text_field(receipt_map, "browserVerification", "开发回执")? != "not_run"
        || text_field(receipt_map, "runtimeVerification", "开发回执")? != "not_run"
    {
        return Err("开发回执的浏览器或运行时核验状态异常".into());
    }
    let binding_state = text_field(receipt_map, "componentInstallationBinding", "开发回执")?;
    if binding_state != "development_verified" {
        return Err(format!(
            "开发回执 componentInstallationBinding 不是 development_verified: {binding_state}"
        ));
    }
    if text_field(receipt_map, "targetRulesetHash", "开发回执")? != TARGET_RULESET_HASH {
        return Err("开发回执 targetRulesetHash 与冻结规则不一致".into());
    }
    if text_field(receipt_map, "runtimePairHash", "开发回执")? != RUNTIME_PAIR_HASH {
        return Err("开发回执 runtimePairHash 与冻结运行时对不一致".into());
    }
    if text_field(receipt_map, "packagerBuildInputs", "开发回执")? != PACKAGER_INPUTS_FILE {
        return Err("开发回执 packagerBuildInputs 指向异常".into());
    }
    let compiler_build = text_field(receipt_map, "compilerBuild", "开发回执")?;
    if !is_compiler_build(compiler_build) {
        return Err("开发回执 compilerBuild 不是合法的编译器身份".into());
    }
    let receipt_manifest_hash = text_field(receipt_map, "artifactManifestHash", "开发回执")?;
    let receipt_packager_hash = text_field(receipt_map, "packagerBuildHash", "开发回执")?;
    if !is_hash_field(receipt_manifest_hash) || !is_hash_field(receipt_packager_hash) {
        return Err("开发回执摘要字段缺少 sha256: 前缀或不是 64 位十六进制".into());
    }
    let inputs = digests
        .get(PACKAGER_INPUTS_FILE)
        .ok_or("站点缺少 provenance/packager-build-inputs.json 的实际摘要")?;
    if receipt_packager_hash != inputs.1 {
        return Err("开发回执 packagerBuildHash 与站点实际打包器输入摘要不一致".into());
    }

    // partitions 精确相等绑定本次 job；关键顶层字段必须与分区一一对应且一致。
    let partitions = receipt_map
        .get("partitions")
        .ok_or("开发回执缺少 partitions")?;
    if !partitions.is_object() {
        return Err("开发回执 partitions 必须是对象".into());
    }
    if partitions != expected_partitions {
        return Err("开发回执 partitions 与本 job 可信输入不相等，绑定失败".into());
    }
    let partition_map = partitions
        .as_object()
        .ok_or("开发回执 partitions 必须是对象")?;
    for key in PARTITION_BOUND_FIELDS {
        if partition_map.get(key) != receipt_map.get(key) {
            return Err(format!("开发回执顶层字段 {key} 与 partitions 不一致"));
        }
    }

    // 绑定证据：原始字节必须与可信输入完全相同，再核对冻结身份与站点实际文件。
    if expected_binding_bytes.is_empty() {
        return Err("可信绑定输入为空".into());
    }
    let binding_bytes = binding_bytes.ok_or("站点缺少 provenance/h5-build-binding.json 字节")?;
    if binding_bytes.as_slice() != expected_binding_bytes {
        return Err("provenance/h5-build-binding.json 原始字节与可信输入不同".into());
    }
    let binding: Value = serde_json::from_slice(&binding_bytes)
        .map_err(|_| "provenance/h5-build-binding.json 不是有效 JSON".to_owned())?;
    canonical_bytes(&binding, &binding_bytes, "绑定证据")?;
    let binding_map = exact_keys(&binding, &BINDING_KEYS, "绑定证据")?;
    if text_field(binding_map, "schema", "绑定证据")? != "gg-h5-build-binding/1" {
        return Err("绑定证据 schema 不是 gg-h5-build-binding/1".into());
    }
    if text_field(binding_map, "channel", "绑定证据")? != "development" {
        return Err("绑定证据 channel 不是 development".into());
    }
    if text_field(binding_map, "hostPlatform", "绑定证据")? != "windows-x64" {
        return Err("绑定证据 hostPlatform 不是 windows-x64".into());
    }
    if text_field(binding_map, "routeRegistrationHash", "绑定证据")? != ROUTE_REGISTRATION_HASH
        || text_field(binding_map, "targetRulesetHash", "绑定证据")? != TARGET_RULESET_HASH
        || text_field(binding_map, "runtimePairDescriptorHash", "绑定证据")? != RUNTIME_PAIR_HASH
    {
        return Err("绑定证据的冻结身份哈希与开发通道不一致".into());
    }
    let registries = binding_map
        .get("acceptedSnapshotRegistries")
        .and_then(Value::as_array)
        .ok_or("绑定证据缺少 acceptedSnapshotRegistries")?;
    if registries.len() != 1 || registries[0].as_str() != Some(PUBLIC_REGISTRY) {
        return Err("绑定证据的快照注册表与公开 E 不一致".into());
    }
    if text_field(binding_map, "compilerBuild", "绑定证据")? != compiler_build {
        return Err("绑定证据 compilerBuild 与开发回执不一致".into());
    }
    let binding_packager_hash = text_field(binding_map, "packagerBuildHash", "绑定证据")?;
    if !is_hash_field(binding_packager_hash) || binding_packager_hash != receipt_packager_hash {
        return Err("绑定证据 packagerBuildHash 与开发回执不一致".into());
    }
    check_site_descriptor(
        binding_map.get("packagerBuildInputs"),
        PACKAGER_INPUTS_FILE,
        inputs,
        "绑定打包器输入",
    )?;
    let browser_host = digests
        .get("game.js")
        .ok_or("站点缺少 game.js 的实际摘要")?;
    check_site_descriptor(
        binding_map.get("browserHost"),
        "game.js",
        browser_host,
        "绑定浏览器宿主",
    )?;
    let site_template = digests
        .get("index.html")
        .ok_or("站点缺少 index.html 的实际摘要")?;
    check_site_descriptor(
        binding_map.get("siteTemplate"),
        "index.html",
        site_template,
        "绑定站点模板",
    )?;
    let license_set = digests
        .get("licenses/notice-index.json")
        .ok_or("站点缺少 licenses/notice-index.json 的实际摘要")?;
    check_site_descriptor(
        binding_map.get("licenseSet"),
        "licenses/notice-index.json",
        license_set,
        "绑定许可索引",
    )?;

    // 成功：返回清单摘要与相对 root 排序的完整文件列表（含清单自身）。
    let mut files: Vec<(String, u64, String)> = rows
        .iter()
        .map(|row| (row.path.clone(), row.bytes, row.sha256.clone()))
        .collect();
    files.push((FILE_MANIFEST.to_owned(), manifest_len, manifest_sha.clone()));
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(VerifiedSite {
        file_manifest_sha256: manifest_sha,
        files,
    })
}

// 站点根校验：绝对本机磁盘路径，逐级真实目录，拒绝穿越与设备别名单段。
fn validate_root(root: &Path) -> Result<(), String> {
    if !root.is_absolute() {
        return Err("站点根目录必须是绝对路径".into());
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let disk = match root.components().next() {
            Some(Component::Prefix(prefix)) => {
                matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            }
            _ => false,
        };
        if !disk {
            return Err("站点根目录必须位于本机固定磁盘驱动器".into());
        }
    }
    for component in root.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {}
            Component::CurDir | Component::ParentDir => {
                return Err("站点根路径包含父目录或当前目录穿越".into());
            }
            Component::Normal(name) => {
                let Some(name) = name.to_str() else {
                    return Err("站点根路径包含非 UTF-8 名称".into());
                };
                check_root_segment(name)?;
            }
        }
    }
    // 从盘符到站点根逐级核对：每一级都必须是真实目录，禁止 symlink/reparse 重定向。
    for ancestor in root.ancestors() {
        let meta = std::fs::symlink_metadata(ancestor)
            .map_err(|_| format!("站点根路径不可达: {}", ancestor.display()))?;
        let mut redirected = meta.file_type().is_symlink();
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            redirected |= meta.file_attributes() & 0x400 != 0;
        }
        if redirected || !meta.is_dir() {
            return Err(format!(
                "站点根路径被 symlink/reparse 重定向或不是真实目录: {}",
                ancestor.display()
            ));
        }
    }
    Ok(())
}

// 根路径单段安全：拒绝设备名与 com/lpt 数字别名，禁止盘内 colon 与 NUL。
fn check_root_segment(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 255 || name.contains(':') || name.contains('\0') {
        return Err("站点根路径包含不安全的单段名称".into());
    }
    let base = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let aliased = matches!(base.as_str(), "con" | "prn" | "aux" | "nul")
        || (base.len() == 4
            && (base.starts_with("com") || base.starts_with("lpt"))
            && base.as_bytes()[3].is_ascii_digit());
    if aliased {
        return Err(format!("站点根路径包含设备别名段: {name}"));
    }
    Ok(())
}

// H5 相对路径校验，与打包器 check_path 完全一致。
fn check_h5_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 512 {
        return Err(format!("H5 路径长度超出冻结规则: {path}"));
    }
    for segment in path.split('/') {
        let base = segment.split('.').next().unwrap_or("").to_ascii_lowercase();
        let aliased = matches!(base.as_str(), "con" | "prn" | "aux" | "nul")
            || (base.len() == 4
                && (base.starts_with("com") || base.starts_with("lpt"))
                && base.as_bytes()[3].is_ascii_digit());
        let portable = !segment.is_empty()
            && segment.len() <= 255
            && segment
                .bytes()
                .all(|b| matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.'))
            && !segment.starts_with('.')
            && !segment.ends_with('.');
        if !portable || aliased {
            return Err(format!("H5 路径段不安全或超出冻结规则: {path}"));
        }
    }
    Ok(())
}

// MIME 与冻结映射一致；扩展名取自最后一段的最后一个点并按小写比较。
fn extension_of(path: &str) -> Result<String, String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(dot) => Ok(name[dot..].to_ascii_lowercase()),
        None => Err(format!("站点文件缺少受支持的扩展名: {path}")),
    }
}

fn site_mime(extension: &str) -> Result<&'static str, String> {
    match extension {
        ".html" => Ok("text/html; charset=utf-8"),
        ".js" => Ok("text/javascript; charset=utf-8"),
        ".wasm" => Ok("application/wasm"),
        ".json" => Ok("application/json"),
        ".bin" => Ok("application/octet-stream"),
        ".txt" => Ok("text/plain; charset=utf-8"),
        _ => Err(format!("站点文件类型超出目标规则: {extension}")),
    }
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_hash_field(value: &str) -> bool {
    value.len() == 71 && value.starts_with("sha256:") && is_hex64(&value[7..])
}

fn is_compiler_build(value: &str) -> bool {
    value.len() == 78 && value.starts_with("gg-compiler-1-") && is_hex64(&value[14..])
}

// 回执、清单与绑定证据都是打包器 encode 的规范紧凑 JSON；
// 重新编码必须与原字节一致，从而拒绝重复键、多余空白或乱序键。
fn canonical_bytes(value: &Value, raw: &[u8], what: &str) -> Result<(), String> {
    let encoded = serde_json::to_vec(value).map_err(|_| format!("{what} 无法规范化编码"))?;
    if encoded != raw {
        return Err(format!("{what} 不是冻结打包器的规范紧凑编码"));
    }
    Ok(())
}

// 冻结形状：字段集合必须与打包器写出的完全一致，不许多也不许少。
fn exact_keys<'a>(
    value: &'a Value,
    expected: &[&str],
    what: &str,
) -> Result<&'a Map<String, Value>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| format!("{what} 必须是 JSON 对象"))?;
    let matches = map.len() == expected.len() && expected.iter().all(|key| map.contains_key(*key));
    if !matches {
        return Err(format!("{what} 字段集合与冻结回执形状不符"));
    }
    Ok(map)
}

fn text_field<'a>(map: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, String> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what} 缺少字符串字段 {key}"))
}

// 解析清单本体：冻结格式、逐行路径/长度/摘要/MIME、严格排序与大小写别名核对。
fn parse_manifest(manifest: &Value) -> Result<Vec<Row>, String> {
    const MANIFEST_KEYS: [&str; 5] = [
        "files",
        "format",
        "targetLayout",
        "targetProfileId",
        "targetRulesetHash",
    ];
    const ROW_KEYS: [&str; 4] = ["bytes", "mime", "path", "sha256"];
    let map = exact_keys(manifest, &MANIFEST_KEYS, "文件清单")?;
    if text_field(map, "format", "文件清单")? != "gg-h5-file-manifest/1" {
        return Err("文件清单 format 不是冻结的清单格式".into());
    }
    if text_field(map, "targetProfileId", "文件清单")? != TARGET_PROFILE_ID {
        return Err("文件清单 targetProfileId 与冻结目标不一致".into());
    }
    if text_field(map, "targetLayout", "文件清单")? != TARGET_LAYOUT {
        return Err("文件清单 targetLayout 与冻结目标布局不一致".into());
    }
    if text_field(map, "targetRulesetHash", "文件清单")? != TARGET_RULESET_HASH {
        return Err("文件清单 targetRulesetHash 与冻结规则不一致".into());
    }
    let rows_value = map
        .get("files")
        .and_then(Value::as_array)
        .ok_or("文件清单缺少 files 数组")?;
    if rows_value.is_empty() {
        return Err("文件清单不包含任何文件行".into());
    }
    let mut rows = Vec::with_capacity(rows_value.len());
    for row in rows_value {
        let row_map = exact_keys(row, &ROW_KEYS, "清单行")?;
        let path = text_field(row_map, "path", "清单行")?;
        check_h5_path(path)?;
        let bytes = row_map
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or("清单行 bytes 必须是非负整数")?;
        let sha256 = text_field(row_map, "sha256", "清单行")?;
        if !is_hash_field(sha256) {
            return Err(format!(
                "清单行 sha256 缺少 sha256: 前缀或不是 64 位十六进制: {path}"
            ));
        }
        let mime = text_field(row_map, "mime", "清单行")?;
        if mime != site_mime(&extension_of(path)?)? {
            return Err(format!("清单行 mime 与扩展名不符: {path}"));
        }
        rows.push(Row {
            path: path.to_owned(),
            bytes,
            sha256: sha256.to_owned(),
        });
    }
    // 打包器按路径排序写行；严格递增同时排除乱序与重复登记。
    for pair in rows.windows(2) {
        if pair[0].path >= pair[1].path {
            return Err("清单行未按路径严格递增（存在乱序或重复）".into());
        }
    }
    // 大小写别名、同名文件和文件占用目录路径都与打包器一致地拒绝；
    // 清单自身路径预登记为文件，任何清单行都不得占用该名字。
    let mut spellings: BTreeMap<String, (String, bool)> = BTreeMap::new();
    spellings.insert(FILE_MANIFEST.to_owned(), (FILE_MANIFEST.to_owned(), false));
    for row in &rows {
        let parts: Vec<&str> = row.path.split('/').collect();
        for depth in 1..=parts.len() {
            let name = parts[..depth].join("/");
            let folder = depth < parts.len();
            match spellings.entry(name.to_ascii_lowercase()) {
                Entry::Occupied(existing) => {
                    if existing.get() != &(name, folder) {
                        return Err(format!("清单路径大小写别名或目录/文件冲突: {}", row.path));
                    }
                    if !folder && existing.key().as_str() == FILE_MANIFEST {
                        return Err(format!("清单行与清单自身路径冲突: {}", row.path));
                    }
                }
                Entry::Vacant(slot) => {
                    slot.insert((name, folder));
                }
            }
        }
    }
    Ok(rows)
}

// 清单声明的完整布局：文件集（含清单自身）与全部严格前缀目录。
fn expected_layout(rows: &[Row]) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let mut files = BTreeSet::new();
    files.insert(FILE_MANIFEST.to_owned());
    let mut dirs = BTreeSet::new();
    for row in rows {
        if !files.insert(row.path.clone()) {
            return Err(format!("清单重复登记同一文件: {}", row.path));
        }
        let parts: Vec<&str> = row.path.split('/').collect();
        for depth in 1..parts.len() {
            dirs.insert(parts[..depth].join("/"));
        }
    }
    Ok((files, dirs))
}

// 枚举受控工作槽的实际目录树；不跟随任何 symlink/reparse，收集相对 POSIX 路径。
fn walk_site(
    directory: &Path,
    prefix: &str,
    allowed_files: &BTreeSet<String>,
    allowed_dirs: &BTreeSet<String>,
    files: &mut BTreeSet<String>,
    dirs: &mut BTreeSet<String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|_| format!("站点目录不可枚举: {}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|_| format!("站点目录项不可读: {}", directory.display()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err("站点内出现非 UTF-8 文件名".into());
        };
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        let path = directory.join(name);
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|_| format!("站点条目不可定位: {relative}"))?;
        let mut redirected = meta.file_type().is_symlink();
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            redirected |= meta.file_attributes() & 0x400 != 0;
        }
        if redirected {
            return Err(format!("站点内出现 symlink/reparse 条目: {relative}"));
        }
        if meta.is_dir() {
            // 未登记的目录在递归前拒绝，遍历深度受已校验清单路径约束。
            if !allowed_dirs.contains(&relative) {
                return Err(format!("站点包含额外目录 {relative}"));
            }
            dirs.insert(relative.clone());
            walk_site(&path, &relative, allowed_files, allowed_dirs, files, dirs)?;
        } else if meta.is_file() {
            if !allowed_files.contains(&relative) {
                return Err(format!("站点包含额外文件 {relative}"));
            }
            files.insert(relative);
        } else {
            return Err(format!("站点内出现非常规条目: {relative}"));
        }
    }
    Ok(())
}

// 通过 core_host 的受控只读打开路径，返回句柄与打开时元数据。
fn open_for_check(
    root: &Path,
    relative: &str,
) -> Result<(std::fs::File, std::fs::Metadata), String> {
    let file = open_selected_file(&root.join(relative))
        .map_err(|fault| format!("无法安全打开站点文件 {relative}: {fault}"))?;
    let before = file
        .metadata()
        .map_err(|_| format!("站点文件元数据不可用: {relative}"))?;
    if !before.is_file() {
        return Err(format!("站点条目不是实际文件: {relative}"));
    }
    Ok((file, before))
}

// 从同一受控句柄流式读取并计算摘要；限读 cap+1 字节以发现读取期间增长，
// 读后复核长度和修改时间，防止校验字节与站点文件错位。
fn read_verified(
    root: &Path,
    relative: &str,
    cap: u64,
    collect: bool,
) -> Result<(u64, String, Option<Vec<u8>>), String> {
    let (mut file, before) = open_for_check(root, relative)?;
    let (total, sha256, buffered) = {
        let mut reader = file.by_ref().take(cap.saturating_add(1));
        let mut checksum = Sha256::new();
        let mut total = 0_u64;
        let mut collected = if collect { Some(Vec::new()) } else { None };
        let mut block = [0_u8; 64 * 1024];
        loop {
            let read = reader
                .read(&mut block)
                .map_err(|_| format!("站点文件读取失败: {relative}"))?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > cap {
                return Err(format!("站点文件超出读取上限: {relative}"));
            }
            checksum.update(&block[..read]);
            if let Some(bytes) = collected.as_mut() {
                bytes.extend_from_slice(&block[..read]);
            }
        }
        (
            total,
            format!("sha256:{:x}", checksum.finalize()),
            collected,
        )
    };
    let after = file
        .metadata()
        .map_err(|_| format!("站点文件元数据不可用: {relative}"))?;
    if after.len() != total || before.modified().ok() != after.modified().ok() {
        return Err(format!("站点文件在校验期间被改动: {relative}"));
    }
    Ok((total, sha256, buffered))
}

// 绑定证据中的站点文件描述符（logicalName/bytes/sha256）必须与实际文件一致。
fn check_site_descriptor(
    value: Option<&Value>,
    name: &str,
    actual: &(u64, String),
    what: &str,
) -> Result<(), String> {
    const DESCRIPTOR_KEYS: [&str; 3] = ["bytes", "logicalName", "sha256"];
    let value = value.ok_or_else(|| format!("{what} 缺少站点描述符"))?;
    let map = exact_keys(value, &DESCRIPTOR_KEYS, what)?;
    if text_field(map, "logicalName", what)? != name {
        return Err(format!("{what} 描述的逻辑名应为 {name}"));
    }
    let bytes = map
        .get("bytes")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{what} 描述的 bytes 无效"))?;
    if bytes != actual.0 || text_field(map, "sha256", what)? != actual.1 {
        return Err(format!("{what} 描述与站点实际文件不一致: {name}"));
    }
    Ok(())
}
