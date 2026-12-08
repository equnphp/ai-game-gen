//! WebAudio 公开站点的独立回读；只信任已经绑定的安装和当前槽内工件。
use super::{Result, digest_json, exact, hash_text, slot, uuid_text};
use crate::core_host::parse_bound_json;
use crate::h5_install::{Installation, PUBLIC_E, WEBAUDIO_RULESET, hash, lock_dir};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::windows::fs::MetadataExt,
    path::Path,
};

const MIB: usize = 1024 * 1024;
const LIMIT: usize = 256 * MIB;
const PROFILE: &str = "gg-wasm32-graph1-webaudio-pcm-dev-1";
const LAYOUT: &str = "gg-h5-static-graph1-webaudio-pcm-dev/1";

fn bad() -> String {
    "H5_SITE_INTEGRITY".into()
}
fn check(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(bad()) }
}
fn string(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(bad)
}
fn list(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().ok_or_else(bad)
}
fn parse(raw: &[u8]) -> Result<Value> {
    let value: Value = serde_json::from_slice(raw).map_err(|_| bad())?;
    // 规范重编码也拒绝重复键，避免解析器之间对同一文件产生不同解释。
    check(digest_json(&value)? == raw)?;
    Ok(value)
}
fn canonical(v: Value) -> Result<Vec<u8>> {
    digest_json(&v)
}
fn descriptor(path: &str, bytes: &[u8]) -> Value {
    json!({"path":path,"bytes":bytes.len(),"sha256":hash(bytes)})
}
fn mime(name: &str) -> Result<&'static str> {
    match name.rsplit_once('.').map(|(_, s)| s) {
        Some("html") => Ok("text/html; charset=utf-8"),
        Some("js") => Ok("text/javascript; charset=utf-8"),
        Some("json") => Ok("application/json"),
        Some("wasm") => Ok("application/wasm"),
        Some("bin") => Ok("application/octet-stream"),
        Some("txt") => Ok("text/plain; charset=utf-8"),
        _ => Err(bad()),
    }
}
fn put(files: &mut BTreeMap<String, Vec<u8>>, name: &str, bytes: Vec<u8>) -> Result<()> {
    check(files.insert(name.to_owned(), bytes).is_none())
}
fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && path.split('/').all(|part| {
            let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            !part.is_empty()
                && !part.ends_with('.')
                && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit())
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c))
        })
}

// 保持目录句柄直到核验结束，并拒绝重解析点及清单外的空目录。
fn tree(
    root: &Path,
    dir: &Path,
    expected: &BTreeMap<String, Vec<u8>>,
    seen: &mut BTreeSet<String>,
) -> Result<()> {
    let _guard = lock_dir(dir)?;
    for item in fs::read_dir(dir).map_err(|_| bad())? {
        let path = item.map_err(|_| bad())?.path();
        let name = path
            .strip_prefix(root)
            .map_err(|_| bad())?
            .to_str()
            .ok_or_else(bad)?
            .replace('\\', "/");
        check(safe_path(&name))?;
        let meta = fs::symlink_metadata(&path).map_err(|_| bad())?;
        check(meta.file_attributes() & 0x400 == 0)?;
        if meta.is_dir() {
            let prefix = format!("{name}/");
            check(expected.keys().any(|key| key.starts_with(&prefix)))?;
            tree(root, &path, expected, seen)?;
        } else {
            let wanted = expected.get(&name).ok_or_else(bad)?;
            check(
                meta.is_file() && seen.insert(name) && slot::read(&path, wanted.len())? == *wanted,
            )?;
        }
    }
    Ok(())
}

/// 核对安装素材、工件闭包、公开投影和完整输出树后返回清单原字节摘要。
pub(super) fn verify(
    site: &Path,
    staged_artifact: &Path,
    installed: &Installation,
    artifact: &Value,
) -> Result<String> {
    let _stage = lock_dir(staged_artifact)?;
    let _stage_blocks = lock_dir(&staged_artifact.join("blocks"))?;
    let raw_bundle = slot::read(&staged_artifact.join("manifest.json"), 8 * MIB)?;
    let bundle = parse_bound_json(&raw_bundle, 8 * MIB)?;
    let manifest_hash = hash(&raw_bundle);
    check(
        exact(
            artifact,
            &["artifactId", "kind", "manifestHash", "contentHash", "bytes"],
        ) && uuid_text(string(&artifact["artifactId"])?)
            && artifact["kind"] == "runtime_bundle"
            && artifact["manifestHash"] == manifest_hash
            && artifact["contentHash"] == manifest_hash
            && bundle["bundleFormat"] == "gg-runtime-bundle-1.2"
            && bundle["schemaCatalogHash"] == PUBLIC_E
            && bundle["runtimeProfileId"] == PROFILE,
    )?;
    let ready = slot::read(&staged_artifact.join("ready.json"), 65536)?;
    let ready = parse_bound_json(&ready, 65536)?;
    let source_result = slot::read(&staged_artifact.join("source-result.json"), 8 * MIB)?;
    let source = parse(&source_result)?;
    check(
        exact(&ready, &["format", "manifestHash", "sourceResultHash"])
            && ready["format"] == "gg-artifact-ready-1"
            && ready["manifestHash"] == manifest_hash
            && ready["sourceResultHash"] == hash(&source_result)
            && source["format"] == "gg-h5-webaudio-source-result/1",
    )?;
    let mut files = BTreeMap::new();
    put(&mut files, "data/runtime-bundle.json", raw_bundle.clone())?;
    let mut block_rows = Vec::new();
    let mut total = raw_bundle.len();
    let mut stage_names = BTreeSet::new();
    let blocks = list(&bundle["blocks"])?;
    check(!blocks.is_empty() && blocks.len() <= 2048)?;
    for row in blocks {
        check(exact(row, &["hash", "bytes", "purpose", "mediaType"]) && hash_text(&row["hash"]))?;
        let digest = string(&row["hash"])?;
        let length_text = string(&row["bytes"])?;
        let len = length_text.parse::<usize>().map_err(|_| bad())?;
        check(
            len > 0
                && len <= 64 * MIB
                && len.to_string() == length_text
                && matches!(
                    (row["purpose"].as_str(), row["mediaType"].as_str()),
                    (Some("graph_ir"), Some("application/vnd.gamegen.ir+json"))
                        | (Some("asset"), Some("audio/wav"))
                        | (Some("audio_pcm"), Some("application/octet-stream"))
                ),
        )?;
        let leaf = &digest[7..];
        check(stage_names.insert(leaf.to_owned()))?;
        let raw = slot::read(&staged_artifact.join("blocks").join(leaf), len)?;
        check(raw.len() == len && hash(&raw) == digest)?;
        total = total
            .checked_add(len)
            .filter(|n| *n <= LIMIT)
            .ok_or_else(bad)?;
        let path = format!("data/blocks/{leaf}.bin");
        block_rows.push(descriptor(&path, &raw));
        put(&mut files, &path, raw)?;
    }
    check(artifact["bytes"] == total.to_string())?;
    let mut found = BTreeSet::new();
    for item in fs::read_dir(staged_artifact.join("blocks")).map_err(|_| bad())? {
        let item = item.map_err(|_| bad())?;
        let name = item.file_name().into_string().map_err(|_| bad())?;
        let meta = fs::symlink_metadata(item.path()).map_err(|_| bad())?;
        check(meta.is_file() && meta.file_attributes() & 0x400 == 0 && found.insert(name))?;
    }
    check(found == stage_names)?;

    // 四份玩家材料和 WASM 都从同一已核安装句柄重读，不以站点自身清单为信任锚。
    for (target, source) in [
        (
            "index.html",
            "tool/artifact/h5/webaudio-host.template/index.template.html",
        ),
        ("runtime/game-runtime.js", "runtime/game-runtime.js"),
        (
            "runtime/h5-webaudio-bootstrap.js",
            "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
        ),
        (
            "runtime/webaudio-host.core.js",
            "tool/game/webaudio-host/webaudio-host.core.js",
        ),
        ("runtime/game-runtime.wasm", "runtime/game-runtime.wasm"),
    ] {
        put(
            &mut files,
            target,
            installed.read_file(source, 64 * MIB as u64)?,
        )?;
    }
    check(files["runtime/game-runtime.wasm"].starts_with(b"\0asm\x01\0\0\0"))?;
    let rules = installed.read_file(&installed.projection.ruleset, MIB as u64)?;
    check(hash(&rules) == WEBAUDIO_RULESET)?;
    put(&mut files, "provenance/target-ruleset.json", rules)?;
    let route_raw = installed.read_file(&installed.projection.route_registration, MIB as u64)?;
    let route: Value = serde_json::from_slice(&route_raw).map_err(|_| bad())?;
    check(
        hash(&route_raw)
            == installed.binding["routeRegistrationHash"]
                .as_str()
                .ok_or_else(bad)?
            && route["routeRowSchema"]["targetRulesetHash"] == WEBAUDIO_RULESET,
    )?;
    put(
        &mut files,
        "provenance/route-registration.json",
        canonical(route["routeRowSchema"].clone())?,
    )?;
    let pair_raw = installed.read_file("runtime/game-runtime.pair.json", MIB as u64)?;
    let pair: Value = serde_json::from_slice(&pair_raw).map_err(|_| bad())?;
    check(
        hash(&pair_raw)
            == installed.binding["runtimePairDescriptorHash"]
                .as_str()
                .ok_or_else(bad)?
            && pair["schema"] == "gg-game-runtime-pair-1"
            && pair["abi"] == "1.1"
            && pair["profileId"] == PROFILE
            && pair["variant"] == "development"
            && bundle["runtimeProfileHash"] == pair["profileHash"],
    )?;
    let pair_files = list(&pair["files"])?;
    check(pair_files.len() == 2)?;
    for (row, name) in pair_files
        .iter()
        .zip(["game-runtime.js", "game-runtime.wasm"])
    {
        let bytes = &files[&format!("runtime/{name}")];
        check(
            exact(row, &["name", "bytes", "sha256"])
                && row["name"] == name
                && row["bytes"] == bytes.len()
                && row["sha256"] == &hash(bytes)[7..],
        )?;
    }
    put(
        &mut files,
        "provenance/runtime-pair.json",
        canonical(json!({"schema":pair["schema"],"abi":pair["abi"],
        "profileId":pair["profileId"],"profileHash":pair["profileHash"],"runtimeBuild":pair["runtimeBuild"],
        "variant":pair["variant"],"files":pair["files"]}))?,
    )?;

    // notice 清单由站点给出候选，整体必须命中安装绑定，再逐项从受信句柄读取。
    let notice_raw = slot::read(&site.join("licenses/notice-index.json"), 8 * MIB)?;
    let notice = parse(&notice_raw)?;
    let binding = &installed.binding["licenseSet"];
    check(
        *binding
            == json!({"logicalName":"licenses/notice-index.json","bytes":notice_raw.len(),"sha256":hash(&notice_raw)})
            && exact(&notice, &["schema", "files"])
            && notice["schema"] == "gg-h5-notice-index/1",
    )?;
    let mut license_total = 0usize;
    let mut previous = String::new();
    for row in list(&notice["files"])? {
        check(exact(row, &["path", "bytes", "sha256"]))?;
        let path = string(&row["path"])?;
        check(
            safe_path(path)
                && path.starts_with("licenses/")
                && path.ends_with(".txt")
                && path > previous.as_str(),
        )?;
        previous = path.to_owned();
        let raw = installed.read_file(path, 8 * MIB as u64)?;
        license_total = license_total
            .checked_add(raw.len())
            .filter(|n| *n <= 8 * MIB)
            .ok_or_else(bad)?;
        check(
            std::str::from_utf8(&raw).is_ok_and(|s| !s.trim().is_empty())
                && *row == descriptor(path, &raw),
        )?;
        put(&mut files, path, raw)?;
    }
    check(
        files.contains_key("licenses/gamegen-player.txt")
            && files.contains_key("licenses/webaudio-runtime-glue.txt"),
    )?;
    put(&mut files, "licenses/notice-index.json", notice_raw)?;
    let mut scripts = Vec::new();
    for (path, role) in [
        ("runtime/game-runtime.js", "wasm_factory_glue"),
        ("runtime/h5-webaudio-bootstrap.js", "player_bootstrap"),
        ("runtime/webaudio-host.core.js", "web_audio_adapter"),
    ] {
        let data = &files[path];
        scripts.push(json!({"path":path,"bytes":data.len().to_string(),"sha256":hash(data),"role":role,"licenseRef":"licenses/notice-index.json"}));
    }
    // 使用与编译期一致的已绑定配置 Schema，随后按完整闭合形状重建配置。
    let schema = installed.read_file(
        "tool/artifact/h5/webaudio-host.template/game-config.schema.json",
        MIB as u64,
    )?;
    check(
        schema
            == include_bytes!(
                "../../../native/artifact/h5/webaudio-host.template/game-config.schema.json"
            ),
    )?;
    check(hash_text(&pair["profileHash"]) && !string(&pair["runtimeBuild"])?.is_empty())?;
    let config = json!({"schema":"gg-h5-webaudio-development-config/1","targetProfileId":"h5-v1",
        "artifact":artifact,"runtime":{"profileId":PROFILE,"profileHash":pair["profileHash"],"runtimeBuild":pair["runtimeBuild"]},
        "wasm":descriptor("runtime/game-runtime.wasm", &files["runtime/game-runtime.wasm"]),
        "manifest":descriptor("data/runtime-bundle.json", &raw_bundle),"blocks":block_rows,"javascript":scripts});
    put(&mut files, "game-config.json", canonical(config)?)?;
    put(
        &mut files,
        "development-receipt.json",
        canonical(json!({"schema":"gg-h5-webaudio-development-receipt/1",
        "scope":"development_only","targetRulesetHash":WEBAUDIO_RULESET,"artifactManifestHash":manifest_hash,
        "runtimePairHash":hash(&pair_raw),"sourceLicenseVerified":false,"browserVerification":"not_run",
        "runtimeVerification":"not_run","release_permitted":false}))?,
    )?;
    let mut rows = Vec::new();
    let mut aliases = BTreeSet::new();
    let mut output_size = 0usize;
    for (path, raw) in &files {
        check(safe_path(path) && aliases.insert(path.to_ascii_lowercase()))?;
        output_size = output_size
            .checked_add(raw.len())
            .filter(|n| *n <= LIMIT)
            .ok_or_else(bad)?;
        let mut row = descriptor(path, raw);
        row["mime"] = json!(mime(path)?);
        rows.push(row);
    }
    let manifest = canonical(
        json!({"format":"gg-h5-file-manifest/1","targetProfileId":"h5-v1",
        "targetLayout":LAYOUT,"targetRulesetHash":WEBAUDIO_RULESET,"files":rows}),
    )?;
    check(
        output_size
            .checked_add(manifest.len())
            .is_some_and(|n| n <= LIMIT),
    )?;
    let result = hash(&manifest);
    put(&mut files, "file-manifest.json", manifest)?;
    let mut seen = BTreeSet::new();
    tree(site, site, &files, &mut seen)?;
    check(seen.len() == files.len())?;
    Ok(result)
}
