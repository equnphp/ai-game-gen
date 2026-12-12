use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX: usize = 268_435_456;
const RULE: &str = "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046";
const PROFILE: &str = "gg-wasm32-apk-main-touch-dev-1";

// 每个材料的来源角色由调用方从已核安装记录传入；本模块只消费字节。
pub(crate) struct Material<'a> {
    pub path: &'a str,
    pub bytes: &'a [u8],
    pub sha256: &'a str,
    pub role: &'a str,
}
pub(crate) struct RuntimePair<'a> {
    pub javascript: &'a [u8], pub wasm: &'a [u8],
    pub pair_bytes: &'a [u8], pub profile_hash: &'a str, pub build: &'a str,
}
pub(crate) struct TouchMaterials<'a> {
    pub index: &'a [u8], pub config_template: &'a [u8],
    pub core: &'a [u8], pub host: &'a [u8], pub bootstrap: &'a [u8],
    pub binding_bytes: &'a [u8],
    pub installed_files: &'a [Material<'a>],
}
pub(crate) struct GameSiteInput<'a> {
    pub manifest: &'a [u8], pub blocks: &'a [(String, Vec<u8>)],
    pub artifact_id: &'a str, pub artifact_bytes: u64,
    pub execute: &'a Value, pub ready: &'a Value, pub source_result: &'a [u8],
    pub snapshot: &'a Value, pub export_document_id: &'a str,
    pub export_version_id: &'a str, pub export_document_bytes: &'a [u8],
    pub source_closure_hash: &'a str,
    pub runtime: &'a RuntimePair<'a>, pub materials: &'a TouchMaterials<'a>,
    pub export_config: &'a Value, pub binding: &'a Value, pub build_type: &'a str,
}
pub(crate) struct GameSite {
    pub model: Vec<u8>, pub files: BTreeMap<String, Vec<u8>>, pub config: Value,
    pub projection_hash: String, pub file_manifest_hash: String, pub assembly_model_hash: String,
}

fn err() -> String { "APK_GAME_SITE_INVALID".into() }
fn hash(data: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(data)) }
fn json_bytes(value: &Value) -> Result<Vec<u8>, String> { serde_json::to_vec(value).map_err(|_| err()) }
fn obj<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> { v.get(key).and_then(Value::as_str).ok_or_else(err) }
fn hash_valid(v: &str) -> bool {
    v.strip_prefix("sha256:").is_some_and(|s| s.len()==64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
fn descriptor(path: &str, bytes: &[u8]) -> Value { json!({"path":path,"bytes":bytes.len(),"sha256":hash(bytes)}) }
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.len()==keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn mime(path: &str) -> &'static str {
    if path.ends_with(".html") { "text/html" } else if path.ends_with(".js") { "text/javascript" }
    else if path.ends_with(".wasm") { "application/wasm" } else if path.ends_with(".json") { "application/json" }
    else { "application/octet-stream" }
}
fn add(files: &mut BTreeMap<String, Vec<u8>>, path: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || files.insert(path.to_owned(), bytes.to_vec()).is_some() { return Err(err()); }
    Ok(())
}

// 返回规范预像供作业槽持久化；只能以组装模型实际成员和真实原字节计算身份。
pub(crate) fn projection_hash(files: &BTreeMap<String, Vec<u8>>, assembly_model: &[u8],
    source_result: &[u8], installed: &[Material<'_>]) -> Result<(String, Vec<u8>), String> {
    let model: Value = serde_json::from_slice(assembly_model).map_err(|_| err())?;
    let mut entries = vec![model.get("dex").ok_or_else(err)?];
    for key in ["resources", "assets"] {
        entries.extend(model.get(key).and_then(Value::as_array).ok_or_else(err)?);
    }
    if !(10..=65_533).contains(&entries.len()) { return Err(err()); }
    // 游戏投影和安装材料必须分别从各自的授权来源读取。
    if files.keys().any(|path| !path.starts_with("assets/game/")) { return Err(err()); }
    let mut paths: BTreeMap<String, (String, bool)> = BTreeMap::new();
    let mut rows: BTreeMap<String, Value> = BTreeMap::new();
    let mut game_count = 0usize;
    let mut total = 0usize;
    for row in entries {
        if !exact(row, &["path", "bytes", "sha256"]) { return Err(err()); }
        let path = obj(row, "path")?;
        let len = row["bytes"].as_u64().ok_or_else(err)?;
        let claimed = obj(row, "sha256")?;
        if path.is_empty() || path.len() > 512 || !path.is_ascii() || !hash_valid(claimed) { return Err(err()); }
        // 与组装器一致，对每级前缀检查大小写别名、设备名及文件目录冲突。
        let parts: Vec<_> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let stem = part.split('.').next().unwrap_or("").to_ascii_lowercase();
            if part.is_empty() || part.len() > 255 || part.starts_with('.') || part.ends_with('.') ||
                !part.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)) ||
                ["con", "prn", "aux", "nul"].contains(&stem.as_str()) ||
                (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit()) {
                return Err(err());
            }
            let prefix = parts[..=i].join("/");
            let folded = prefix.to_ascii_lowercase();
            let directory = i + 1 != parts.len();
            if let Some((original, is_dir)) = paths.get(&folded) {
                if !directory || !*is_dir || original != &prefix { return Err(err()); }
            } else { paths.insert(folded, (prefix, directory)); }
        }
        let actual: &[u8] = if let Some(data) = files.get(path) {
            game_count += 1;
            data
        } else {
            let mut matches = installed.iter().filter(|m| m.path == path);
            let material = matches.next().ok_or_else(err)?;
            if matches.next().is_some() || material.sha256 != claimed { return Err(err()); }
            material.bytes
        };
        if actual.len() as u64 != len || hash(actual) != claimed { return Err(err()); }
        total = total.checked_add(actual.len()).ok_or_else(err)?;
        if total > MAX || rows.insert(path.to_owned(), descriptor(path, actual)).is_some() { return Err(err()); }
    }
    if game_count != files.len() || !rows.contains_key("classes.dex") ||
        !rows.contains_key("assets/game/index.html") { return Err(err()); }
    let manifest = files.get("assets/game/file-manifest.json").ok_or_else(err)?;
    if rows.get("assets/game/file-manifest.json").and_then(|v| v["sha256"].as_str()) != Some(hash(manifest).as_str()) { return Err(err()); }
    let preimage = json_bytes(&json!({"schema":"gg-apk-game-projection/1",
        "sourceResultHash":hash(source_result),"fileManifestHash":hash(manifest),
        "assemblyModelHash":hash(assembly_model),"files":rows.into_values().collect::<Vec<_>>() }))?;
    Ok((hash(&preimage), preimage))
}

fn android_text(v: &str) -> bool {
    !v.is_empty() && !v.trim().is_empty() && v.encode_utf16().count() <= 32767 && !v.chars().any(|c| c.is_control())
}
fn package_name(v: &str) -> bool {
    v.len() <= 127 && v.split('.').count() >= 2 && v.split('.').all(|part| {
        let mut b=part.bytes(); b.next().is_some_and(|c| c.is_ascii_alphabetic()) && b.all(|c| c.is_ascii_alphanumeric() || c==b'_')
    })
}
fn quote(s: &str) -> Result<String, String> { serde_json::to_string(s).map_err(|_| err()) }

// 编译来源、运行资源和实际启用的精灵引用必须是同一组资产，不接受多余或缺失行。
pub(super) fn validate_sprite_assets(source: &Value, manifest: &Value) -> Result<(), String> {
    let rows = source["assets"].as_array().ok_or_else(err)?;
    let declared = manifest["assets"].as_array().ok_or_else(err)?;
    let entities = manifest["scene"]["entities"].as_object().ok_or_else(err)?;
    let mut referenced = BTreeSet::new();
    for entity in entities.values() {
        let components = entity["components"].as_object().ok_or_else(err)?;
        for component in components.values() {
            if component["type"] == "sprite2d" && component["enabled"] == true {
                referenced.insert(obj(&component["data"]["asset"], "id")?.to_owned());
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut previous: Option<&str> = None;
    for row in rows {
        let value = &row["source"];
        if !exact(value, &["assetId", "assetVersionId", "sourceHash", "sourceBytes", "metadataHash", "metadataBytes", "mediaType"]) { return Err(err()); }
        let id = obj(value, "assetId")?;
        let size = obj(value, "sourceBytes")?;
        let canonical_size = size.parse::<u64>().ok().filter(|n| (1..=67_108_864).contains(n)).is_some_and(|n| n.to_string()==size);
        if id.is_empty() || previous.is_some_and(|p| p.as_bytes() >= id.as_bytes()) || !canonical_size ||
            !hash_valid(obj(value,"sourceHash")?) || !hash_valid(obj(value,"metadataHash")?) ||
            obj(value,"assetVersionId")?.is_empty() || value["mediaType"] != "image/png" { return Err(err()); }
        previous = Some(id);
        seen.insert(id.to_owned());
        let matches: Vec<_> = declared.iter().filter(|v|v["assetId"] == id).collect();
        if matches.len()!=1 { return Err(err()); }
        let entry = matches[0];
        if entry["assetVersionId"] != value["assetVersionId"] || entry["sourceBlobHash"] != value["sourceHash"] ||
            entry["sourceMetadataHash"] != value["metadataHash"] || entry["bytes"] != value["sourceBytes"] ||
            entry["mediaType"] != value["mediaType"] || entry["blockHash"] != value["sourceHash"] { return Err(err()); }
    }
    if seen != referenced || declared.len() != seen.len() { return Err(err()); }
    Ok(())
}

pub(crate) fn build(input: &GameSiteInput<'_>) -> Result<GameSite, String> {
    if input.build_type != "debug" { return Err("APK_BUILD_TYPE_UNSUPPORTED".into()); }
    let data = input.execute.get("data").ok_or_else(err)?;
    let artifact = data.get("artifact").ok_or_else(err)?;
    let manifest_hash = hash(input.manifest);
    let source_hash = hash(input.source_result);
    if input.execute.get("ok") != Some(&json!(true)) || obj(data,"sourceResultHash")? != source_hash ||
        input.ready.get("format") != Some(&json!("gg-artifact-ready-1")) ||
        input.ready.get("manifestHash") != Some(&json!(manifest_hash)) ||
        input.ready.get("sourceResultHash") != Some(&json!(source_hash)) ||
        artifact.get("artifactId") != Some(&json!(input.artifact_id)) ||
        artifact.get("contentHash") != Some(&json!(manifest_hash)) ||
        artifact.get("manifestHash") != Some(&json!(manifest_hash)) ||
        artifact.get("kind") != Some(&json!("runtime_bundle")) ||
        artifact.get("bytes") != Some(&json!(input.artifact_bytes.to_string())) { return Err(err()); }
    let source: Value = serde_json::from_slice(input.source_result).map_err(|_|err())?;
    let manifest: Value = serde_json::from_slice(input.manifest).map_err(|_|err())?;
    if source.get("format") != Some(&json!("gg-apk-fixed-source/1")) || source.get("snapshot") != Some(input.snapshot) ||
        source.get("exportConfigDocumentId") != Some(&json!(input.export_document_id)) ||
        source.get("sourceClosureHash") != Some(&json!(input.source_closure_hash)) ||
        source.get("routeId") != Some(&json!("gg-apk-webview-main-touch.dev.1")) ||
        source.get("targetRulesetHash") != Some(&json!(RULE)) ||
        source.get("runtimeBuild") != Some(&json!(input.runtime.build)) ||
        source.get("runtimePairHash") != Some(&json!(hash(input.runtime.pair_bytes))) ||
        manifest.get("runtimeProfileId") != Some(&json!(PROFILE)) ||
        manifest.get("runtimeProfileHash") != Some(&json!(input.runtime.profile_hash)) ||
        manifest.get("compilerBuild") != source.get("compilerBuild") ||
        manifest.get("bundleFormat") != Some(&json!("gg-runtime-bundle-1.2")) { return Err(err()); }
    validate_sprite_assets(&source, &manifest)?;
    // 来源闭包登记的版本和摘要必须指向本次投影实际使用的正文原字节。
    let export_body: Value=serde_json::from_slice(input.export_document_bytes).map_err(|_|err())?;
    if &export_body != input.export_config || json_bytes(&export_body)? != input.export_document_bytes { return Err(err()); }
    let source_docs=source["documents"].as_array().ok_or_else(err)?;
    let source_exports:Vec<_>=source_docs.iter().filter(|d|d["documentId"]==input.export_document_id).collect();
    if source_exports.len()!=1 || source_exports[0]["kind"]!="project.export" || source_exports[0]["schemaVersion"]!=2 ||
        source_exports[0]["versionId"]!=input.export_version_id || source_exports[0]["contentHash"]!=hash(input.export_document_bytes) ||
        !source_exports[0]["roles"].as_array().is_some_and(|r|r.contains(&json!("export_config"))) { return Err(err()); }
    let pair: Value = serde_json::from_slice(input.runtime.pair_bytes).map_err(|_|err())?;
    if pair.get("profileId") != Some(&json!(PROFILE)) || pair.get("profileHash") != Some(&json!(input.runtime.profile_hash)) ||
        pair.get("runtimeBuild") != Some(&json!(input.runtime.build)) || !hash_valid(input.runtime.profile_hash) { return Err(err()); }
    let pair_files=pair["files"].as_array().ok_or_else(err)?;
    for (name,bytes) in [("game-runtime.js",input.runtime.javascript),("game-runtime.wasm",input.runtime.wasm)] {
        let matches: Vec<_> = pair_files.iter().filter(|row| row["name"]==name).collect();
        let digest=hash(bytes);
        if matches.len()!=1 || matches[0]["bytes"] != bytes.len() ||
            matches[0]["sha256"].as_str() != digest.strip_prefix("sha256:") { return Err(err()); }
    }
    let binding=input.binding;
    let keys=["schema","targetRulesetHash","runtimeProfileId","runtimeProfileHash","runtimeBuild","runtimePairHash","bridgeId","bridgeVersion","generation","touchHostBindingSha256"];
    if !exact(binding,&keys) || binding["schema"] != "gg-apk-main-touch-config-binding/1" || binding["targetRulesetHash"] != RULE ||
        binding["runtimeProfileId"] != PROFILE || binding["runtimeProfileHash"] != input.runtime.profile_hash ||
        binding["runtimeBuild"] != input.runtime.build || binding["runtimePairHash"] != hash(input.runtime.pair_bytes) ||
        binding["bridgeId"] != "gg-game-touch/1" || binding["bridgeVersion"] != 1 ||
        !binding["generation"].as_str().is_some_and(|s| !s.is_empty()) ||
        !binding["touchHostBindingSha256"].as_str().is_some_and(hash_valid) { return Err(err()); }
    let install:Value=serde_json::from_slice(input.materials.binding_bytes).map_err(|_|err())?;
    if binding["touchHostBindingSha256"]!=hash(input.materials.binding_bytes) ||
        install["schema"]!="gg-apk-main-touch-host-binding/1" || install["componentId"]!="apk-webview-offline/1" ||
        ["targetRulesetHash","runtimeProfileId","runtimeProfileHash","runtimeBuild","runtimePairHash","bridgeId","bridgeVersion","generation"]
            .iter().any(|key|install[*key]!=binding[*key]) ||
        install["scriptOrder"]!=json!(["runtime/game-runtime.js","host/apk-touch-core.js","host/apk-touch-host.js","host/apk-player-bootstrap.js"]) { return Err(err()); }
    for (key,path,bytes,mime_type) in [
        ("runtimePair","provenance/apk-game-runtime.pair.json",input.runtime.pair_bytes,None),
        ("touchCore","assets/game/host/apk-touch-core.js",input.materials.core,Some("text/javascript")),
        ("touchHost","assets/game/host/apk-touch-host.js",input.materials.host,Some("text/javascript")),
        ("bootstrapEntry","assets/game/index.html",input.materials.index,Some("text/html")),
        ("bootstrapScript","assets/game/host/apk-player-bootstrap.js",input.materials.bootstrap,Some("text/javascript"))] {
        let row=&install[key];
        if row["path"]!=path || row["bytes"]!=bytes.len() || row["sha256"]!=hash(bytes) ||
            mime_type.is_some_and(|mime|row["mime"]!=mime) { return Err(err()); }
    }

    let body=input.export_config;
    if body["target"] != "apk" || body["profileId"] != "apk-webview-v1" { return Err(err()); }
    let identity=&body["identity"];
    let package=obj(identity,"packageId")?; let version=obj(identity,"versionName")?;
    let label=obj(body,"appDisplayName")?; let orientation=obj(&body["display"],"orientation")?;
    let code=identity["versionCode"].as_u64().ok_or_else(err)?;
    if !package_name(package) || !android_text(version) || version.chars().count()>4096 ||
        !android_text(label) || label.chars().count()>80 || !(1..=2_147_483_647).contains(&code) ||
        !["auto","portrait","landscape"].contains(&orientation) { return Err(err()); }

    let mut listed=BTreeMap::new(); let mut total=0usize;
    for (h,bytes) in input.blocks {
        if !hash_valid(h) || hash(bytes)!=*h || bytes.is_empty() || listed.insert(h.as_str(),bytes).is_some() { return Err(err()); }
        total=total.checked_add(bytes.len()).ok_or_else(err)?;
    }
    if total.checked_add(input.manifest.len()).ok_or_else(err)? as u64 != input.artifact_bytes { return Err(err()); }
    let declared=manifest["blocks"].as_array().ok_or_else(err)?;
    if declared.len()!=listed.len() { return Err(err()); }
    let mut block_desc=Vec::new(); let mut seen=BTreeSet::new();
    let mut files=BTreeMap::new();
    for block in declared {
        let h=obj(block,"hash")?; let bytes=listed.get(h).ok_or_else(err)?;
        if !seen.insert(h) || obj(block,"bytes")? != bytes.len().to_string() ||
            !["graph_ir","asset","texture_pixels"].contains(&obj(block,"purpose")?) { return Err(err()); }
        let path=format!("data/blocks/{}.bin",h.strip_prefix("sha256:").ok_or_else(err)?);
        block_desc.push(descriptor(&path,bytes)); add(&mut files,&format!("assets/game/{path}"),bytes)?;
    }
    block_desc.sort_by_key(|v| v["path"].as_str().unwrap_or("").to_owned());
    let ready=json_bytes(input.ready)?;
    let mats=input.materials;
    for (p,b) in [("index.html",mats.index),("host/apk-touch-core.js",mats.core),
        ("host/apk-touch-host.js",mats.host),("host/apk-player-bootstrap.js",mats.bootstrap),
        ("runtime/game-runtime.js",input.runtime.javascript),("runtime/game-runtime.wasm",input.runtime.wasm),
        ("data/runtime-bundle.json",input.manifest),("data/compile-ready.json",ready.as_slice())] {
        add(&mut files,&format!("assets/game/{p}"),b)?;
    }
    let mut template=std::str::from_utf8(mats.config_template).map_err(|_|err())?.to_owned();
    // 文件读取使用数值长度，RuntimePort 的 ArtifactRef.bytes 则是十进制字符串。
    let numeric=[("wasmBytes",input.runtime.wasm.len() as u64),("manifestBytes",input.manifest.len() as u64)];
    for (key,value) in numeric { template=template.replace(&format!("\"{{{{{key}}}}}\""),&value.to_string()); }
    let wasm_hash=hash(input.runtime.wasm);
    let pair_hash=hash(input.runtime.pair_bytes);
    let replacements=[("artifactId",input.artifact_id),("artifactBytes",obj(artifact,"bytes")?),("manifestHash",manifest_hash.as_str()),
        ("runtimeProfileHash",input.runtime.profile_hash),("runtimeBuild",input.runtime.build),
        ("wasmSha256",wasm_hash.as_str()),("runtimePairHash",pair_hash.as_str()),
        ("generation",obj(binding,"generation")?),("touchHostBindingSha256",obj(binding,"touchHostBindingSha256")?)];
    for (key,value) in replacements { template=template.replace(&format!("\"{{{{{key}}}}}\""),&quote(value)?); }
    let block_json=json_bytes(&json!(block_desc))?; let block_text=std::str::from_utf8(&block_json).map_err(|_|err())?;
    template=template.replace("{{blocks}}",&block_text[1..block_text.len()-1]);
    if template.contains("{{") { return Err(err()); }
    let config: Value=serde_json::from_str(&template).map_err(|_|err())?;
    if config["touchHost"] != *binding || !exact(&config,&["schema","targetProfileId","artifact","runtime","wasm","manifest","blocks","touchHost"]) { return Err(err()); }
    add(&mut files,"assets/game/game-config.json",&json_bytes(&config)?)?;
    let rows: Vec<_>=files.iter().map(|(p,b)| json!({"path":p.strip_prefix("assets/game/").unwrap_or(""),"bytes":b.len(),"sha256":hash(b),"mime":mime(p)})).collect();
    let inventory=json_bytes(&json!({"files":rows}))?;
    if inventory.len()>1024*1024 { return Err("APK_GAME_INVENTORY_SIZE".into()); }
    let file_manifest_hash=hash(&inventory);
    add(&mut files,"assets/game/file-manifest.json",&inventory)?;
    let mut dex=None; let mut resources=Vec::new(); let mut extra=Vec::new(); let mut names=BTreeSet::new();
    let mut has_rule=false;
    let required=["res/drawable/player_icon_mark.xml","res/mipmap-anydpi-v26/player_icon.xml","res/mipmap-mdpi-v4/player_icon.png","res/mipmap-hdpi-v4/player_icon.png","res/mipmap-xhdpi-v4/player_icon.png","res/mipmap-xxhdpi-v4/player_icon.png","res/mipmap-xxxhdpi-v4/player_icon.png"];
    let mut all_bytes=files.values().try_fold(0usize,|a,b|a.checked_add(b.len()).ok_or_else(err))?;
    for m in mats.installed_files {
        if m.role.is_empty() || m.bytes.is_empty() || hash(m.bytes)!=m.sha256 || !names.insert(m.path) { return Err(err()); }
        let d=descriptor(m.path,m.bytes);
        if m.path=="classes.dex" && m.role=="playerDex" { dex=Some(d); }
        else if required.contains(&m.path) && m.role=="resourceModel" { resources.push(d); }
        else if m.path.starts_with("assets/licenses/") && m.role=="licenses" { extra.push(d); }
        else if m.role=="targetRuleset" && m.sha256==RULE { has_rule=true; }
        else if matches!((m.path,m.role),
            ("assets/game/index.html","bootstrap") |
            ("assets/game/host/apk-player-bootstrap.js","bootstrap") |
            ("templates/apk-main-touch-game-config.template.json","bootstrap") |
            ("assets/game/host/apk-touch-core.js","touchHost") |
            ("assets/game/host/apk-touch-host.js","touchHost") |
            ("provenance/apk-touch-host.binding.json","touchHost") |
            ("assets/game/runtime/game-runtime.js","runtimeJS") |
            ("assets/game/runtime/game-runtime.wasm","runtimeWasm") |
            ("provenance/apk-game-runtime.pair.json","runtimePair")) { }
        else { return Err(err()); }
        if m.path!="classes.dex" && !required.contains(&m.path) && !m.path.starts_with("assets/licenses/") { continue; }
        all_bytes=all_bytes.checked_add(m.bytes.len()).ok_or_else(err)?;
    }
    if all_bytes>MAX || resources.len()!=7 || dex.is_none() || extra.is_empty() || !has_rule { return Err(err()); }
    for (path,bytes,role) in [("assets/game/index.html",mats.index,"bootstrap"),
        ("assets/game/host/apk-touch-core.js",mats.core,"touchHost"),("assets/game/host/apk-touch-host.js",mats.host,"touchHost"),
        ("assets/game/host/apk-player-bootstrap.js",mats.bootstrap,"bootstrap"),
        ("assets/game/runtime/game-runtime.js",input.runtime.javascript,"runtimeJS"),("assets/game/runtime/game-runtime.wasm",input.runtime.wasm,"runtimeWasm"),
        ("provenance/apk-game-runtime.pair.json",input.runtime.pair_bytes,"runtimePair"),
        ("provenance/apk-touch-host.binding.json",mats.binding_bytes,"touchHost"),
        ("templates/apk-main-touch-game-config.template.json",mats.config_template,"bootstrap")] {
        let matches:Vec<_>=mats.installed_files.iter().filter(|m|m.path==path).collect();
        if matches.len()!=1 || matches[0].bytes!=bytes || matches[0].role!=role { return Err(err()); }
    }
    resources.sort_by_key(|v|v["path"].as_str().unwrap_or("").to_owned());
    let mut assets: Vec<_>=files.iter().map(|(p,b)|descriptor(p,b)).collect(); assets.extend(extra);
    assets.sort_by_key(|v|v["path"].as_str().unwrap_or("").to_owned());
    let model=json_bytes(&json!({"schema":"gg-android-player-assembly-input/1","manifest":{"applicationId":package,"versionCode":code,"versionName":version,"label":label,"orientation":orientation,"debuggable":true},"dex":dex.ok_or_else(err)?,"resources":resources,"assets":assets}))?;
    let assembly_model_hash=hash(&model); let projection_hash=projection_hash(&files,&model,input.source_result,mats.installed_files)?.0;
    Ok(GameSite {model,files,config,projection_hash,file_manifest_hash,assembly_model_hash})
}
