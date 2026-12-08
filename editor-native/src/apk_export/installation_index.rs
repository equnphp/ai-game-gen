//! Android 主触点安装清单：冻结机器字段和外键在读取材料前核验。
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const LIMIT: u64 = 9_007_199_254_740_991;
const INSTALLATION_SCHEMA: &str = r###"{"$schema":"https://json-schema.org/draft/2020-12/schema","$id":"urn:gamegen:apk:offline-installation:1:android-main-touch","title":"gg-apk-offline-installation/1 Android arm64 main-touch development","type":"object","additionalProperties":false,"required":["schema","componentId","hostPlatform","channel","generation","routeId","targetRulesetHash","acceptedSnapshotRegistries","runtimeProfileId","runtimeProfileHash","runtimeBuild","runtimePairHash","roles","files"],"properties":{"schema":{"const":"gg-apk-offline-installation/1"},"componentId":{"const":"apk-webview-offline/1"},"hostPlatform":{"const":"android-arm64"},"channel":{"const":"development"},"generation":{"type":"string","pattern":"^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$","not":{"pattern":"\\.\\."}},"routeId":{"const":"gg-apk-webview-main-touch.dev.1"},"targetRulesetHash":{"const":"sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046"},"acceptedSnapshotRegistries":{"const":["sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec"]},"runtimeProfileId":{"const":"gg-wasm32-apk-main-touch-dev-1"},"runtimeProfileHash":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"runtimeBuild":{"type":"string","pattern":"^gg-game-abi1\\.1-[0-9a-f]{16}$"},"runtimePairHash":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"roles":{"type":"object","additionalProperties":false,"required":["sourceReader","gameCompiler","assembler","cooker","signerAdapter","verifier","playerDex","manifestModel","resourceModel","defaultIcons","bootstrap","touchHost","runtimeJS","runtimeWasm","runtimePair","targetRuleset","licenses"],"properties":{"sourceReader":{"type":"object","additionalProperties":false,"required":["modulePath","abi","protocol","build"],"properties":{"modulePath":{"const":"lib/arm64-v8a/libggcore.so"},"abi":{"const":"1.0"},"protocol":{"const":"1.1"},"build":{"type":"string","pattern":"^gg-native-[0-9a-f]{64}$"}}},"gameCompiler":{"type":"object","additionalProperties":false,"required":["modulePath","build","bind","submit"],"properties":{"modulePath":{"const":"lib/arm64-v8a/libggartifact.so"},"build":{"type":"string","pattern":"^gg-compiler-1-[0-9a-f]{64}$"},"bind":{"const":"ggapk_bind_v2"},"submit":{"const":"ggapk_submit_v1"}}},"assembler":{"$ref":"#/$defs/assembler"},"cooker":{"type":"object","additionalProperties":false,"required":["bindingPath","buildInputsPath","producerPath","cookerBuild"],"properties":{"bindingPath":{"const":"provenance/apk-png-cooker.binding.json"},"buildInputsPath":{"const":"provenance/apk-png-cooker.build-inputs.json"},"producerPath":{"const":"lib/arm64-v8a/libgamegen_editor_native.so"},"cookerBuild":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"}}},"signerAdapter":{"type":"object","additionalProperties":false,"required":["abi","entry","build","dexFiles"],"properties":{"abi":{"const":"gg-apk-android-signer/1"},"entry":{"const":"com.aimeta.gamegen.signer.AndroidApkSigner"},"build":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"dexFiles":{"type":"array","items":{"type":"string","pattern":"^editor-code/classes(?:[2-9]|[1-9][0-9]+)?\\.dex$"},"minItems":1,"maxItems":64,"uniqueItems":true}}},"verifier":{"type":"object","additionalProperties":false,"required":["abi","entry","build","dexFiles"],"properties":{"abi":{"const":"gg-apk-android-verifier/1"},"entry":{"const":"com.aimeta.gamegen.signer.ApkV2Signer"},"build":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"dexFiles":{"type":"array","items":{"type":"string","pattern":"^editor-code/classes(?:[2-9]|[1-9][0-9]+)?\\.dex$"},"minItems":1,"maxItems":64,"uniqueItems":true}}},"playerDex":{"type":"object","additionalProperties":false,"required":["path"],"properties":{"path":{"const":"classes.dex"}}},"manifestModel":{"type":"object","additionalProperties":false,"required":["path"],"properties":{"path":{"const":"templates/manifest-model.json"}}},"resourceModel":{"type":"object","additionalProperties":false,"required":["files"],"properties":{"files":{"const":["res/drawable/player_icon_mark.xml","res/mipmap-anydpi-v26/player_icon.xml","res/mipmap-hdpi-v4/player_icon.png","res/mipmap-mdpi-v4/player_icon.png","res/mipmap-xhdpi-v4/player_icon.png","res/mipmap-xxhdpi-v4/player_icon.png","res/mipmap-xxxhdpi-v4/player_icon.png"]}}},"defaultIcons":{"type":"object","additionalProperties":false,"required":["files"],"properties":{"files":{"const":["res/drawable/player_icon_mark.xml","res/mipmap-anydpi-v26/player_icon.xml","res/mipmap-hdpi-v4/player_icon.png","res/mipmap-mdpi-v4/player_icon.png","res/mipmap-xhdpi-v4/player_icon.png","res/mipmap-xxhdpi-v4/player_icon.png","res/mipmap-xxxhdpi-v4/player_icon.png"]}}},"bootstrap":{"type":"object","additionalProperties":false,"required":["entryPath","scriptPath","configTemplatePath"],"properties":{"entryPath":{"const":"assets/game/index.html"},"scriptPath":{"const":"assets/game/host/apk-player-bootstrap.js"},"configTemplatePath":{"const":"templates/apk-main-touch-game-config.template.json"}}},"touchHost":{"type":"object","additionalProperties":false,"required":["bindingPath","files"],"properties":{"bindingPath":{"const":"provenance/apk-touch-host.binding.json"},"files":{"const":["assets/game/host/apk-touch-core.js","assets/game/host/apk-touch-host.js"]}}},"runtimeJS":{"type":"object","additionalProperties":false,"required":["path"],"properties":{"path":{"const":"assets/game/runtime/game-runtime.js"}}},"runtimeWasm":{"type":"object","additionalProperties":false,"required":["path"],"properties":{"path":{"const":"assets/game/runtime/game-runtime.wasm"}}},"runtimePair":{"type":"object","additionalProperties":false,"required":["path"],"properties":{"path":{"const":"provenance/apk-game-runtime.pair.json"}}},"targetRuleset":{"type":"object","additionalProperties":false,"required":["path"],"properties":{"path":{"const":"provenance/ruleset.json"}}},"licenses":{"type":"object","additionalProperties":false,"required":["playerFiles","installationFiles"],"properties":{"playerFiles":{"type":"array","items":{"type":"string","maxLength":512,"pattern":"^assets/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"},"minItems":1,"maxItems":256,"uniqueItems":true},"installationFiles":{"type":"array","items":{"type":"string","maxLength":512,"pattern":"^provenance/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"},"minItems":0,"maxItems":256,"uniqueItems":true}}}}},"files":{"type":"array","items":{"oneOf":[{"$ref":"#/$defs/assetFile"},{"$ref":"#/$defs/nativeFile"},{"$ref":"#/$defs/editorDexFile"}]},"minItems":28,"maxItems":1024,"uniqueItems":true,"allOf":[{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"assets/game/host/apk-player-bootstrap.js"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"assets/game/host/apk-touch-core.js"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"assets/game/host/apk-touch-host.js"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"assets/game/index.html"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"assets/game/runtime/game-runtime.js"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"assets/game/runtime/game-runtime.wasm"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"classes.dex"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"provenance/apk-assembler.build-inputs.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"provenance/apk-game-runtime.pair.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"provenance/apk-png-cooker.binding.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"provenance/apk-png-cooker.build-inputs.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"provenance/apk-touch-host.binding.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"provenance/ruleset.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/drawable/player_icon_mark.xml"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/mipmap-anydpi-v26/player_icon.xml"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/mipmap-hdpi-v4/player_icon.png"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/mipmap-mdpi-v4/player_icon.png"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/mipmap-xhdpi-v4/player_icon.png"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/mipmap-xxhdpi-v4/player_icon.png"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"res/mipmap-xxxhdpi-v4/player_icon.png"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"templates/apk-main-touch-game-config.template.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"templates/manifest-model.json"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"lib/arm64-v8a/libggcore.so"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"lib/arm64-v8a/libggartifact.so"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"lib/arm64-v8a/libgg_android_player_assembler.so"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"const":"lib/arm64-v8a/libgamegen_editor_native.so"}}},"minContains":1,"maxContains":1},{"contains":{"type":"object","required":["storage"],"properties":{"storage":{"const":"editor_dex"}}},"minContains":1},{"contains":{"type":"object","required":["path"],"properties":{"path":{"pattern":"^assets/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"}}},"minContains":1}]}},"$defs":{"sha256":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"license":{"type":"object","additionalProperties":false,"required":["id","noticePath"],"properties":{"id":{"type":"string","minLength":1,"maxLength":256},"noticePath":{"type":"string","maxLength":512,"anyOf":[{"pattern":"^assets/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"},{"pattern":"^provenance/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"}]}}},"assembler":{"type":"object","properties":{"logicalName":{"const":"apk-unsigned-assembler"},"abi":{"const":"gg_android_player_private/1"},"build":{"type":"string","pattern":"^gg-apk-asm-1-[0-9a-f]{64}$"},"modulePath":{"const":"lib/arm64-v8a/libgg_android_player_assembler.so"},"modelSchema":{"const":"gg-android-player-assembly-input/1"},"receiptSchema":{"const":"gg-android-player-assembly-receipt/1"},"contractSha256":{"$ref":"#/$defs/sha256"},"headerSha256":{"$ref":"#/$defs/sha256"}},"required":["logicalName","abi","build","modulePath","modelSchema","receiptSchema","contractSha256","headerSha256"],"additionalProperties":false},"assetFile":{"type":"object","additionalProperties":false,"required":["path","storage","bytes","sha256","provider","license"],"properties":{"path":{"type":"string","maxLength":512,"anyOf":[{"enum":["assets/game/host/apk-player-bootstrap.js","assets/game/host/apk-touch-core.js","assets/game/host/apk-touch-host.js","assets/game/index.html","assets/game/runtime/game-runtime.js","assets/game/runtime/game-runtime.wasm","classes.dex","provenance/apk-assembler.build-inputs.json","provenance/apk-game-runtime.pair.json","provenance/apk-png-cooker.binding.json","provenance/apk-png-cooker.build-inputs.json","provenance/apk-touch-host.binding.json","provenance/ruleset.json","res/drawable/player_icon_mark.xml","res/mipmap-anydpi-v26/player_icon.xml","res/mipmap-hdpi-v4/player_icon.png","res/mipmap-mdpi-v4/player_icon.png","res/mipmap-xhdpi-v4/player_icon.png","res/mipmap-xxhdpi-v4/player_icon.png","res/mipmap-xxxhdpi-v4/player_icon.png","templates/apk-main-touch-game-config.template.json","templates/manifest-model.json"]},{"pattern":"^assets/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"},{"pattern":"^provenance/licenses/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?(?:/[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?)*$"}]},"storage":{"const":"apk_asset"},"bytes":{"type":"integer","minimum":1,"maximum":9007199254740991},"sha256":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"provider":{"type":"string","pattern":"^[a-z][a-z0-9_.-]{0,127}$"},"license":{"$ref":"#/$defs/license"}}},"nativeFile":{"type":"object","additionalProperties":false,"required":["path","storage","bytes","sha256","provider","license"],"properties":{"path":{"enum":["lib/arm64-v8a/libggcore.so","lib/arm64-v8a/libggartifact.so","lib/arm64-v8a/libgg_android_player_assembler.so","lib/arm64-v8a/libgamegen_editor_native.so"]},"storage":{"const":"native_library"},"bytes":{"type":"integer","minimum":1,"maximum":9007199254740991},"sha256":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"provider":{"type":"string","pattern":"^[a-z][a-z0-9_.-]{0,127}$"},"license":{"$ref":"#/$defs/license"}}},"editorDexFile":{"type":"object","additionalProperties":false,"required":["path","storage","bytes","sha256","provider","license"],"properties":{"path":{"type":"string","pattern":"^editor-code/classes(?:[2-9]|[1-9][0-9]+)?\\.dex$"},"storage":{"const":"editor_dex"},"bytes":{"type":"integer","minimum":1,"maximum":9007199254740991},"sha256":{"type":"string","pattern":"^sha256:[0-9a-f]{64}$"},"provider":{"type":"string","pattern":"^[a-z][a-z0-9_.-]{0,127}$"},"license":{"$ref":"#/$defs/license"}}}}}"###;
const ROLES: &[&str] = &["sourceReader", "gameCompiler", "assembler", "cooker", "verifier", "signerAdapter", "playerDex", "manifestModel", "resourceModel", "defaultIcons", "bootstrap", "touchHost", "runtimeJS", "runtimeWasm", "runtimePair", "targetRuleset", "licenses"];
fn invalid() -> String { "APK_INSTALLATION_INVALID".into() }
fn hash(data: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(data)) }
fn is_hash(s: &str) -> bool { s.strip_prefix("sha256:").is_some_and(|v| v.len()==64 && v.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))) }
fn closed(v: &Value, keys: &[&str]) -> bool { v.as_object().is_some_and(|m| m.len()==keys.len() && keys.iter().all(|k|m.contains_key(*k))) }
fn text<'a>(v: &'a Value,k: &str) -> Result<&'a str,String> { v.get(k).and_then(Value::as_str).ok_or_else(invalid) }

#[derive(Clone, Debug)]
pub(crate) struct FileRecord {
    pub path: String, pub storage: String, pub bytes: u64, pub sha256: String, pub provider: Value, pub license: Value,
}
#[derive(Clone, Debug)]
pub(crate) struct Current {
    pub generation: String, pub asset_path: String, pub bytes: u64, pub sha256: String,
}
#[derive(Clone, Debug)]
pub(crate) struct InstallationIndex {
    pub generation: String, pub value: Value, pub roles: BTreeMap<String, Value>,
    pub files: BTreeMap<String, FileRecord>,
}

/// 使用严格 JSON 解析，拒绝重复键；只允许固定代次的索引路径。
pub(crate) fn parse_current(data: &[u8]) -> Result<Current,String> {
    let v = crate::core_host::parse_bound_json(data, 1_048_576).map_err(|_|invalid())?;
    if !closed(&v,&["schema","generation","installation"]) || v["schema"]!="gg-android-bundled-apk-export-index/1" { return Err(invalid()); }
    let generation=text(&v,"generation")?;
    if generation.is_empty() || generation.contains("..") || generation.len()>64 || !generation.as_bytes()[0].is_ascii_alphanumeric() ||
        !generation.bytes().all(|b|b.is_ascii_alphanumeric() || b"_.-".contains(&b)) { return Err(invalid()); }
    let d=&v["installation"];
    if !closed(d,&["assetPath","bytes","sha256"]) { return Err(invalid()); }
    let asset_path=text(d,"assetPath")?;
    let bytes=d["bytes"].as_u64().ok_or_else(invalid)?;
    let sha256=text(d,"sha256")?;
    if asset_path!=format!("apk-export/generations/{generation}/installation.json") || bytes==0 || bytes>8_388_608 || !is_hash(sha256) { return Err(invalid()); }
    Ok(Current{generation:generation.into(),asset_path:asset_path.into(),bytes,sha256:sha256.into()})
}

/// 校验完整前缀，避免大小写别名、设备名和文件/目录冲突。
fn register_path(path: &str, prefixes: &mut BTreeMap<String,(String,bool)>) -> Result<(),String> {
    if path.len()>512 || !path.is_ascii() { return Err(invalid()); }
    let parts: Vec<_>=path.split('/').collect();
    for (i,p) in parts.iter().enumerate() {
        let stem=p.split('.').next().unwrap_or("").to_ascii_lowercase();
        if p.is_empty() || p.len()>255 || p.starts_with('.') || p.ends_with('.') ||
            !p.bytes().all(|c|c.is_ascii_alphanumeric() || b"_.-".contains(&c)) ||
            ["con","prn","aux","nul"].contains(&stem.as_str()) ||
            (stem.len()==4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit()) { return Err(invalid()); }
        let prefix=parts[..=i].join("/"); let key=prefix.to_ascii_lowercase(); let dir=i+1<parts.len();
        match prefixes.get(&key) { Some((existing,was_dir)) if !dir || !was_dir || existing!=&prefix => return Err(invalid()),
            Some(_) => (), None => {prefixes.insert(key,(prefix,dir));} }
    }
    Ok(())
}

// 仅实现此冻结 Schema 使用的模式；未知模式返回 false，不静默放宽。
fn pattern_ok(pattern: &str, s: &str) -> bool {
    let digits = |x: &str, n: usize| x.len() == n && x.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    match pattern {
        "\\.\\." => s.contains(".."),
        "^sha256:[0-9a-f]{64}$" => s.strip_prefix("sha256:").is_some_and(|x| digits(x,64)),
        "^gg-apk-asm-1-[0-9a-f]{64}$" => s.strip_prefix("gg-apk-asm-1-").is_some_and(|x| digits(x,64)),
        "^gg-compiler-1-[0-9a-f]{64}$" => s.strip_prefix("gg-compiler-1-").is_some_and(|x| digits(x,64)),
        "^gg-native-[0-9a-f]{64}$" => s.strip_prefix("gg-native-").is_some_and(|x| digits(x,64)),
        "^gg-game-abi1\\.1-[0-9a-f]{16}$" => s.strip_prefix("gg-game-abi1.1-").is_some_and(|x| digits(x,16)),
        "^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$" => !s.is_empty() && s.len()<=64 && s.as_bytes()[0].is_ascii_alphanumeric() && s.bytes().all(|x|x.is_ascii_alphanumeric() || b"_.-".contains(&x)),
        "^[a-z][a-z0-9_.-]{0,127}$" => !s.is_empty() && s.len()<=128 && s.as_bytes()[0].is_ascii_lowercase() && s.bytes().all(|x|x.is_ascii_lowercase() || x.is_ascii_digit() || b"_.-".contains(&x)),
        "^editor-code/classes(?:[2-9]|[1-9][0-9]+)?\\.dex$" => s.strip_prefix("editor-code/classes").and_then(|x| x.strip_suffix(".dex")).is_some_and(|x| x.is_empty() || (x.len()==1 && (b'2'..=b'9').contains(&x.as_bytes()[0])) || (x.len()>=2 && (b'1'..=b'9').contains(&x.as_bytes()[0]) && x.bytes().all(|c|c.is_ascii_digit()))),
        p if p.starts_with("^assets/licenses/") || p.starts_with("^provenance/licenses/") => {
            let prefix = if p.starts_with("^assets/") {"assets/licenses/"} else {"provenance/licenses/"};
            s.strip_prefix(prefix).is_some_and(|x| !x.is_empty() && register_path(x,&mut BTreeMap::new()).is_ok())
        },
        _ => false,
    }
}

// 此执行器只用于内嵌、冻结的本合同，不将外部 Schema 当作可信代码。
fn schema_ok(schema: &Value, value: &Value, root: &Value) -> bool {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        return reference.strip_prefix("#/").and_then(|p| root.pointer(&format!("/{p}"))).is_some_and(|s| schema_ok(s,value,root));
    }
    // 冻结规则中的 not 用于拒绝连续点，不能被运行时校验忽略。
    if schema.get("not").is_some_and(|sub| schema_ok(sub,value,root)) { return false; }
    if let Some(expected) = schema.get("const") { if expected != value { return false; } }
    if let Some(options) = schema.get("enum").and_then(Value::as_array) { if !options.contains(value) { return false; } }
    if let Some(kind) = schema.get("type").and_then(Value::as_str) {
        if !match kind { "object"=>value.is_object(), "array"=>value.is_array(), "string"=>value.is_string(), "integer"=>value.as_u64().is_some(), _=>false } { return false; }
    }
    if let Some(s) = value.as_str() {
        let count=s.chars().count() as u64;
        if schema.get("minLength").and_then(Value::as_u64).is_some_and(|n|count<n) || schema.get("maxLength").and_then(Value::as_u64).is_some_and(|n|count>n) { return false; }
        if let Some(p)=schema.get("pattern").and_then(Value::as_str) { if !pattern_ok(p,s) { return false; } }
    }
    if let Some(n) = value.as_u64() {
        if schema.get("minimum").and_then(Value::as_u64).is_some_and(|min|n<min) || schema.get("maximum").and_then(Value::as_u64).is_some_and(|max|n>max) { return false; }
    }
    if let Some(m)=value.as_object() {
        if schema.get("required").and_then(Value::as_array).is_some_and(|a|a.iter().any(|k|k.as_str().is_none_or(|k|!m.contains_key(k)))) { return false; }
        if let Some(props)=schema.get("properties").and_then(Value::as_object) {
            if schema.get("additionalProperties") == Some(&Value::Bool(false)) && m.keys().any(|k|!props.contains_key(k)) { return false; }
            for (key,sub) in props { if let Some(v)=m.get(key) { if !schema_ok(sub,v,root) { return false; } } }
        }
    }
    if let Some(a)=value.as_array() {
        if schema.get("minItems").and_then(Value::as_u64).is_some_and(|n|(a.len() as u64)<n) || schema.get("maxItems").and_then(Value::as_u64).is_some_and(|n|(a.len() as u64)>n) { return false; }
        if schema.get("uniqueItems") == Some(&Value::Bool(true)) { let mut seen=BTreeSet::new(); if a.iter().any(|v|!seen.insert(v.to_string())) { return false; } }
        if let Some(item)=schema.get("items") { if a.iter().any(|v|!schema_ok(item,v,root)) { return false; } }
        if let Some(item)=schema.get("contains") {
            let n=a.iter().filter(|v|schema_ok(item,v,root)).count() as u64;
            if n<schema.get("minContains").and_then(Value::as_u64).unwrap_or(1) || schema.get("maxContains").and_then(Value::as_u64).is_some_and(|max|n>max) { return false; }
        }
    }
    for (key,minimum,maximum) in [("allOf",usize::MAX,usize::MAX),("anyOf",1,usize::MAX),("oneOf",1,1)] {
        if let Some(variants)=schema.get(key).and_then(Value::as_array) {
            let n=variants.iter().filter(|s|schema_ok(s,value,root)).count();
            if (key=="allOf" && n!=variants.len()) || (key!="allOf" && (n<minimum || n>maximum)) { return false; }
        }
    }
    true
}

/// 原字节摘要、冻结 Schema 与外键必须同时通过，才返回安装投影。
pub(crate) fn parse_installation(current: &Current, data: &[u8]) -> Result<InstallationIndex,String> {
    // 即使 Current 由调用方直接构造，也不能绕过代次路径约束。
    if current.generation.contains("..") { return Err(invalid()); }
    if data.len() as u64!=current.bytes || hash(data)!=current.sha256 { return Err("APK_INSTALLATION_HASH_MISMATCH".into()); }
    let v=crate::core_host::parse_bound_json(data, 8_388_608).map_err(|_|invalid())?;
    let schema:Value=serde_json::from_str(INSTALLATION_SCHEMA).map_err(|_|invalid())?;
    if !schema_ok(&schema,&v,&schema) || v["generation"]!=current.generation { return Err(invalid()); }
    let roles=v["roles"].as_object().ok_or_else(invalid)?;
    if ROLES.iter().any(|r| roles.get(*r).is_none_or(|v| v.is_null())) { return Err("APK_INSTALLATION_ROLE_MISSING".into()); }
    let rows=v["files"].as_array().ok_or_else(invalid)?;
    if rows.len()<28 || rows.len()>1024 { return Err(invalid()); }
    let mut paths=BTreeMap::new(); let mut files=BTreeMap::new();
    let mut previous:Option<&str>=None;
    for row in rows {
        let path=text(row,"path")?;
        if previous.is_some_and(|p|p.as_bytes()>=path.as_bytes()) { return Err(invalid()); }
        previous=Some(path); register_path(path,&mut paths)?;
        let bytes=row["bytes"].as_u64().ok_or_else(invalid)?; let sha256=text(row,"sha256")?;
        if bytes==0 || bytes>LIMIT || !is_hash(sha256) { return Err(invalid()); }
        files.insert(path.into(),FileRecord{path:path.into(),storage:text(row,"storage")?.into(),bytes,sha256:sha256.into(),provider:row["provider"].clone(),license:row["license"].clone()});
    }
    // 角色的字段均是精确文件外键，固定组装证据也纳入闭包。
    let mut referenced=BTreeSet::from(["provenance/apk-assembler.build-inputs.json".to_owned()]);
    for (role,entry) in roles {
        let fields=entry.as_object().ok_or_else(invalid)?;
        for (key,val) in fields {
            if ["path","modulePath","bindingPath","buildInputsPath","producerPath","entryPath","scriptPath","configTemplatePath"].contains(&key.as_str()) {
                let path=val.as_str().ok_or_else(invalid)?;
                if !files.contains_key(path) { return Err(invalid()); } referenced.insert(path.to_owned());
            } else if ["files","dexFiles","playerFiles","installationFiles"].contains(&key.as_str()) {
                let array=val.as_array().ok_or_else(invalid)?; let mut prev:Option<&str>=None;
                for value in array { let path=value.as_str().ok_or_else(invalid)?;
                    if !files.contains_key(path) || prev.is_some_and(|p|p.as_bytes()>=path.as_bytes()) { return Err(invalid()); }
                    prev=Some(path); referenced.insert(path.to_owned());
                }
            }
        }
        if ["signerAdapter","verifier"].contains(&role.as_str()) {
            let paths=entry["dexFiles"].as_array().ok_or_else(invalid)?;
            let mut dex=Vec::new();
            for p in paths { let file=files.get(p.as_str().ok_or_else(invalid)?).ok_or_else(invalid)?;
                if file.storage!="editor_dex" { return Err(invalid()); }
                dex.push(serde_json::json!({"path":file.path,"bytes":file.bytes,"sha256":file.sha256})); }
            let preimage=serde_json::json!({"abi":entry["abi"],"entry":entry["entry"],"dexFiles":dex});
            if entry["build"]!=hash(&serde_json::to_vec(&preimage).map_err(|_|invalid())?) { return Err(invalid()); }
        }
    }
    if referenced.len()!=files.len() || referenced.iter().any(|path|!files.contains_key(path)) { return Err(invalid()); }
    let notices:BTreeSet<&str>=roles["licenses"]["playerFiles"].as_array().ok_or_else(invalid)?.iter().chain(roles["licenses"]["installationFiles"].as_array().ok_or_else(invalid)?.iter()).filter_map(Value::as_str).collect();
    if files.values().any(|row| !row.license["noticePath"].as_str().is_some_and(|p|notices.contains(p))) { return Err(invalid()); }
    let pair=files.get("provenance/apk-game-runtime.pair.json").ok_or_else(invalid)?;
    let rules=files.get("provenance/ruleset.json").ok_or_else(invalid)?;
    if v["runtimePairHash"]!=pair.sha256 || v["targetRulesetHash"]!=rules.sha256 { return Err(invalid()); }
    Ok(InstallationIndex{generation:current.generation.clone(),value:v.clone(),roles:roles.iter().map(|(k,v)|(k.clone(),v.clone())).collect(),files})
}

impl InstallationIndex {
    /// 调用方按逻辑名提供受信读取器；本解析器不拼接或打开任何路径。
    pub(crate) fn verify_files<F>(&self, mut read: F) -> Result<(),String>
    where F: FnMut(&str) -> Result<Vec<u8>,String> {
        for row in self.files.values() {
            let bytes=read(&row.path).map_err(|_|"APK_INSTALLATION_MISSING".to_owned())?;
            if bytes.len() as u64!=row.bytes || hash(&bytes)!=row.sha256 { return Err("APK_INSTALLATION_HASH_MISMATCH".into()); }
        }
        Ok(())
    }
    pub(crate) fn required_roles() -> BTreeSet<&'static str> { ROLES.iter().copied().collect() }
}
