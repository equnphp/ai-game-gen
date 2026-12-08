//! WebAudio 私有安装的同代绑定核验；不将这些材料发布到玩家站点。
use crate::{CATALOG, MIB, PUBLIC_E, Result, array, hash_text, io, keys, require, text};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

const PROFILE: &str = "gg-wasm32-graph1-webaudio-pcm-dev-1";
const ROUTE: &str = "sha256:6d77859a94e1a37096e17dd868fc8468dce5583ff21c205db64c8ebe5ea316e8";
const RULESET: &str = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
const POLICY: &str = "sha256:51c6b009b9303bfc34a15ba0096baad020332626f43089515fc2221f282bd834";
const PROJECTION: &str = "h5-native-export-installation.json";
const ACTION: [&str; 14] = [
    "bin/gg-h5-packager.exe",
    "--pack-h5-webaudio-v1",
    "--installation",
    "${installation}",
    "--artifact",
    "${artifact}",
    "--compile-proof",
    "${compileProof}",
    "--prepare-reply",
    "${prepareReply}",
    "--execute-reply",
    "${executeReply}",
    "--output",
    "${output}",
];

pub(crate) struct Bound {
    pub files: io::Files,
    pub projection: Value,
    pub binding: Value,
    pub projection_hash: String,
    pub binding_hash: String,
    pub compiler: String,
    pub artifact_sha: String,
    pub cooker_build: String,
    pub profile_hash: String,
    pub runtime_build: String,
    pub pair_hash: String,
}
fn get<'a>(files: &'a io::Files, name: &str) -> Result<&'a [u8]> {
    files
        .get(name)
        .map(Vec::as_slice)
        .ok_or_else(|| "WEBAUDIO_INSTALLATION_FILE_MISSING".into())
}
fn canonical(raw: &[u8]) -> Result<Value> {
    let value = io::parse(raw)?;
    require(io::canonical(&value)? == raw, "WEBAUDIO_NONCANONICAL_JSON")?;
    Ok(value)
}
fn pe(data: &[u8]) -> bool {
    let Some(bytes) = data.get(60..64) else {
        return false;
    };
    let pos = u32::from_le_bytes(bytes.try_into().unwrap_or([0; 4])) as usize;
    data.starts_with(b"MZ")
        && pos >= 64
        && data.get(pos..pos.saturating_add(6)) == Some(b"PE\0\0\x64\x86")
        && data.get(pos.saturating_add(24)..pos.saturating_add(26)) == Some(b"\x0b\x02")
}
fn record(name: &str, data: &[u8]) -> Value {
    json!({"relativeFile":name,"bytes":data.len().to_string(),"sha256":io::digest(data)})
}
fn checked_descriptor(value: &Value, name: &str, bytes: &[u8]) -> Result<()> {
    require(
        value == &io::descriptor("logicalName", name, bytes),
        "WEBAUDIO_BINDING_FILE_MISMATCH",
    )
}

// 工具路径是受控构建的逻辑标签；LPAC worker 不把它当作本机文件路径打开。
fn validate_build_tools(value: &Value) -> Result<()> {
    let mut names = BTreeSet::new();
    for row in array(value)? {
        require(
            keys(row, &["name", "path", "bytes", "sha256", "version"]),
            "INVALID_BUILD_TOOL_ROW",
        )?;
        let name = text(&row["name"])?;
        let path = text(&row["path"])?;
        require(
            matches!(name, "cargo" | "rustc" | "link")
                && names.insert(name)
                && path == format!("tools/{name}.exe")
                && row["bytes"].as_u64().is_some_and(|v| v > 0)
                && !text(&row["version"])?.is_empty(),
            "INVALID_BUILD_TOOL_ROW",
        )?;
        io::safe_relative(path, true)?;
        hash_text(&row["sha256"])?;
    }
    require(
        names == BTreeSet::from(["cargo", "rustc", "link"]),
        "INVALID_BUILD_TOOL_ROW",
    )
}

pub(crate) fn load(slot: &Path, root: &Path) -> Result<Bound> {
    let raw = io::read(slot, &root.join(PROJECTION), 2 * MIB)?;
    let projection = canonical(&raw)?;
    require(
        keys(
            &projection,
            &[
                "schema",
                "channel",
                "hostPlatform",
                "nativeSelectionSha256",
                "nativeInstallationSha256",
                "launchPolicy",
                "action",
                "files",
                "buildBinding",
                "packagerBuildInputs",
                "nativeSelectionRoot",
                "toolRoot",
                "runtime",
                "licenses",
                "ruleset",
                "routeRegistration",
                "registryPreimage",
                "entry",
                "cookerEntry",
                "compileProfileRegistry",
            ],
        ) && projection["schema"] == "gg-h5-native-export-installation/5"
            && projection["channel"] == "development"
            && projection["hostPlatform"] == "windows-x64"
            && projection["launchPolicy"] == "windows-native-lpac-zero-v1"
            && projection["action"] == "native-webaudio-bound-prepare-execute-v1"
            && projection["nativeSelectionRoot"] == "native-selection"
            && projection["toolRoot"] == "tool"
            && projection["runtime"] == "runtime"
            && projection["licenses"] == "licenses"
            && projection["buildBinding"] == "provenance/h5-build-binding.json"
            && projection["packagerBuildInputs"] == "provenance/packager-build-inputs.json"
            && projection["ruleset"] == "provenance/target-ruleset.json"
            && projection["routeRegistration"] == "provenance/route-registration.json"
            && projection["registryPreimage"] == "provenance/public-registry.preimage.json"
            && projection["entry"] == "bin/gg-h5-packager.exe"
            && projection["cookerEntry"] == "tools/wav-cooker.exe"
            && projection["compileProfileRegistry"] == "provenance/webaudio-compile-profile.json",
        "INVALID_WEBAUDIO_INSTALLATION",
    )?;
    hash_text(&projection["nativeSelectionSha256"])?;
    hash_text(&projection["nativeInstallationSha256"])?;
    let rows = array(&projection["files"])?;
    require(
        (1..=1200).contains(&rows.len()),
        "INVALID_WEBAUDIO_INSTALLATION",
    )?;
    let mut files = io::Files::new();
    let mut previous = "";
    let mut total = 0u64;
    for row in rows {
        let name = text(&row["path"])?;
        let size = row["bytes"].as_u64().ok_or("INVALID_INSTALLATION_LENGTH")?;
        require(
            keys(row, &["path", "bytes", "sha256"])
                && name > previous
                && name != PROJECTION
                && size <= 64 * MIB,
            "INVALID_WEBAUDIO_INSTALLATION",
        )?;
        io::safe_relative(name, true)?;
        hash_text(&row["sha256"])?;
        previous = name;
        total = total.checked_add(size).ok_or("INSTALLATION_BUDGET")?;
        require(total <= 192 * MIB, "INSTALLATION_BUDGET")?;
        let bytes = io::read(slot, &root.join(name), size)?;
        require(
            row == &io::descriptor("path", name, &bytes),
            "INSTALLATION_FILE_DIGEST_MISMATCH",
        )?;
        files.insert(name.to_owned(), bytes);
    }
    let names: BTreeSet<_> = files.keys().cloned().chain([PROJECTION.into()]).collect();
    let dirs = io::aliases(names.iter().map(String::as_str), true)?;
    require(
        io::tree(slot, root)? == (names, dirs),
        "INSTALLATION_CLOSURE_MISMATCH",
    )?;
    let binding_raw = get(&files, "provenance/h5-build-binding.json")?;
    let binding = canonical(binding_raw)?;
    let binding_hash = io::digest(binding_raw);
    require(
        keys(
            &binding,
            &[
                "schema",
                "routeRegistrationHash",
                "targetRulesetHash",
                "acceptedSnapshotRegistries",
                "compilerBuild",
                "compilerBuildInputs",
                "compilerModule",
                "packagerBuildHash",
                "packagerBuildInputs",
                "packagerModule",
                "browserHost",
                "siteTemplate",
                "licenseSet",
                "runtimePairDescriptorHash",
                "channel",
                "hostPlatform",
                "cookerModule",
                "compileProfileRegistry",
                "playerJavascriptPolicyHash",
            ],
        ) && binding["schema"] == "gg-h5-build-binding/3"
            && binding["channel"] == "development"
            && binding["hostPlatform"] == "windows-x64"
            && binding["routeRegistrationHash"] == ROUTE
            && binding["targetRulesetHash"] == RULESET
            && binding["playerJavascriptPolicyHash"] == POLICY
            && binding["acceptedSnapshotRegistries"] == json!([PUBLIC_E]),
        "INVALID_WEBAUDIO_BINDING",
    )?;
    for (path, sha) in [
        ("provenance/route-registration.json", ROUTE),
        ("provenance/target-ruleset.json", RULESET),
        ("provenance/player-javascript-policy.json", POLICY),
        ("provenance/public-registry.preimage.json", PUBLIC_E),
    ] {
        require(
            io::digest(get(&files, path)?) == sha,
            "WEBAUDIO_CONTRACT_HASH_MISMATCH",
        )?;
    }
    let exe = get(&files, "bin/gg-h5-packager.exe")?;
    let running = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|_| "PACKAGER_MODULE_UNAVAILABLE")?;
    require(
        pe(exe) && io::read(slot, &running, 64 * MIB)? == exe,
        "PACKAGER_MODULE_MISMATCH",
    )?;
    checked_descriptor(&binding["packagerModule"], "bin/gg-h5-packager.exe", exe)?;
    let build_raw = get(&files, "provenance/packager-build-inputs.json")?;
    let build = canonical(build_raw)?;
    require(
        keys(
            &build,
            &[
                "format",
                "routeRegistrationHash",
                "sourceFiles",
                "tools",
                "actions",
            ],
        ) && build["format"] == "gg-h5-native-packager-inputs/1"
            && build["routeRegistrationHash"] == ROUTE
            && !array(&build["tools"])?.is_empty()
            && build["actions"] == json!([{"tool":"gg-h5-packager","argv":ACTION}])
            && binding["packagerBuildHash"] == io::digest(build_raw),
        "PACKAGER_INPUTS_MISMATCH",
    )?;
    checked_descriptor(
        &binding["packagerBuildInputs"],
        "provenance/packager-build-inputs.json",
        build_raw,
    )?;
    let sources = array(&build["sourceFiles"])?;
    let mut before = "";
    for row in sources {
        let name = text(&row["path"])?;
        require(
            keys(row, &["path", "bytes", "sha256"]) && name > before && row["bytes"].is_u64(),
            "INVALID_BUILD_SOURCE_ROW",
        )?;
        io::safe_relative(name, true)?;
        hash_text(&row["sha256"])?;
        before = name;
    }
    // 构建期材料只验证收据结构；安装内材料在下方逐项与原字节比对。
    io::aliases(
        sources
            .iter()
            .map(|row| row["path"].as_str().unwrap_or_default()),
        true,
    )?;
    validate_build_tools(&build["tools"])?;
    let source = |name: &str, data: &[u8]| -> Result<()> {
        require(
            sources
                .binary_search_by(|row| row["path"].as_str().unwrap_or_default().cmp(name))
                .is_ok_and(|i| sources[i] == io::descriptor("path", name, data)),
            "PACKAGER_SOURCE_MISMATCH",
        )
    };
    let cooker = get(&files, "tools/wav-cooker.exe")?;
    require(pe(cooker), "WEBAUDIO_COOKER_INVALID")?;
    let cooker_build = io::digest(cooker);
    checked_descriptor(&binding["cookerModule"], "tools/wav-cooker.exe", cooker)?;
    let registry_raw = get(&files, "provenance/webaudio-compile-profile.json")?;
    let registry = canonical(registry_raw)?;
    checked_descriptor(
        &binding["compileProfileRegistry"],
        "provenance/webaudio-compile-profile.json",
        registry_raw,
    )?;
    require(
        keys(&registry, &["format", "rows"])
            && registry["format"] == "gg-h5-webaudio-compile-profile-registry/1"
            && array(&registry["rows"])?.len() == 1,
        "WEBAUDIO_COMPILE_PROFILE_MISMATCH",
    )?;
    let row = &registry["rows"][0];
    require(
        keys(
            row,
            &[
                "format",
                "hostPlatform",
                "channel",
                "operation",
                "targetProfileId",
                "buildType",
                "routeId",
                "runtimeProfileId",
                "targetRulesetHash",
                "snapshotRegistry",
                "compileProfileId",
                "catalogHash",
                "bundleFormat",
                "irRevision",
                "requiredCapabilities",
                "compilerBuild",
                "compilerModuleHash",
                "cookerBuild",
                "runtimeProfileHash",
                "runtimePairDescriptorHash",
                "routeRegistrationHash",
            ],
        ) && row["format"] == "gg-h5-webaudio-install-row/1"
            && row["hostPlatform"] == "windows-x64"
            && row["channel"] == "development"
            && row["operation"] == "game_export"
            && row["targetProfileId"] == "h5-v1"
            && row["buildType"] == "debug"
            && row["routeId"] == "gg-h5-graph1-webaudio-pcm.dev.1"
            && row["runtimeProfileId"] == PROFILE
            && row["targetRulesetHash"] == RULESET
            && row["snapshotRegistry"] == PUBLIC_E
            && row["compileProfileId"] == "graph1-ir1.2"
            && row["catalogHash"] == CATALOG
            && row["bundleFormat"] == "gg-runtime-bundle-1.2"
            && row["irRevision"] == "1.2"
            && row["requiredCapabilities"] == json!(["audio.io.v1", "host.io.1.1"])
            && row["cookerBuild"] == cooker_build
            && row["routeRegistrationHash"] == ROUTE,
        "WEBAUDIO_COMPILE_PROFILE_MISMATCH",
    )?;
    let pair_raw = get(&files, "runtime/game-runtime.pair.json")?;
    let pair = io::parse(pair_raw)?;
    let pair_hash = io::digest(pair_raw);
    let inv_raw = get(&files, "runtime/generated/runtime-inventory.json")?;
    let inv = io::parse(inv_raw)?;
    let profile_hash = io::digest(&io::canonical(&inv["identity"])?);
    let runtime_build = text(&inv["runtimeBuild"])?.to_owned();
    // 同代哈希不仅覆盖 profile 名，还必须覆盖实际 cooker 与正式玩家材料。
    require(
        inv["identity"]["audioDevelopmentInputs"]["wavCooker"]
            == json!({"bytes":cooker.len(),"sha256":&cooker_build[7..]})
            && inv["identity"]["profile"]["visibleWebAudioDevelopment"]["targetRulesetHash"]
                == RULESET
            && inv["identity"]["profile"]["visibleWebAudioDevelopment"]["playerJavascriptPolicyHash"]
                == POLICY,
        "WEBAUDIO_INVENTORY_INPUT_MISMATCH",
    )?;
    for (installed, logical) in [
        (
            "tool/game/webaudio-host/webaudio-host.core.js",
            "game/webaudio-host/webaudio-host.core.js",
        ),
        (
            "tool/artifact/h5/webaudio-host.template/index.template.html",
            "artifact/h5/webaudio-host.template/index.template.html",
        ),
        (
            "tool/artifact/h5/webaudio-host.template/game-config.schema.json",
            "artifact/h5/webaudio-host.template/game-config.schema.json",
        ),
        (
            "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
            "artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
        ),
        (
            "provenance/target-ruleset.json",
            "artifact/h5/webaudio-ruleset.preimage.json",
        ),
        (
            "provenance/player-javascript-policy.json",
            "artifact/h5/webaudio-javascript-policy.json",
        ),
    ] {
        let data = get(&files, installed)?;
        require(
            inv["identity"]["audioDevelopmentInputs"]["hostInputs"][logical]
                == json!({"bytes":data.len(),"sha256":&io::digest(data)[7..]}),
            "WEBAUDIO_INVENTORY_INPUT_MISMATCH",
        )?;
    }
    require(
        inv["profileId"] == PROFILE
            && inv["profileHash"] == profile_hash
            && inv["identity"]["profile"]["profileId"] == PROFILE
            && inv["identity"]["variant"] == "development"
            && runtime_build == format!("gg-game-abi1.1-{}", &profile_hash[7..23])
            && pair["schema"] == "gg-game-runtime-pair-1"
            && pair["abi"] == "1.1"
            && pair["profileId"] == PROFILE
            && pair["profileHash"] == profile_hash
            && pair["runtimeBuild"] == runtime_build
            && pair["variant"] == "development"
            && array(&pair["files"])?.len() == 2
            && binding["runtimePairDescriptorHash"] == pair_hash
            && row["runtimePairDescriptorHash"] == pair_hash
            && row["runtimeProfileHash"] == profile_hash,
        "WEBAUDIO_RUNTIME_PAIR_MISMATCH",
    )?;
    for (i, name) in ["game-runtime.js", "game-runtime.wasm"].iter().enumerate() {
        let data = get(&files, &format!("runtime/{name}"))?;
        require(
            pair["files"][i]
                == json!({"name":name,"bytes":data.len(),"sha256":&io::digest(data)[7..]}),
            "WEBAUDIO_RUNTIME_FILE_MISMATCH",
        )?;
    }
    let wasm = get(&files, "runtime/game-runtime.wasm")?;
    let factory = get(&files, "runtime/game-runtime.js")?;
    // pair 描述与机器文件之外，还核 WASM 编入的运行档及浏览器 factory 入口。
    require(
        wasm.starts_with(b"\0asm\x01\0\0\0")
            && wasm
                .windows(64)
                .any(|part| part == &profile_hash.as_bytes()[7..])
            && factory
                .windows(b"var GameGenRuntimeFactory".len())
                .any(|part| part == b"var GameGenRuntimeFactory")
            && !factory.starts_with(crate::GLUE_PREFIX),
        "WEBAUDIO_RUNTIME_FILE_MISMATCH",
    )?;
    let active_raw = get(&files, "native-selection/active-component.json")?;
    let active = io::parse(active_raw)?;
    require(
        io::digest(active_raw) == text(&projection["nativeSelectionSha256"])?
            && active["schema"] == "gg-native-component-selection-1",
        "NATIVE_SELECTION_HASH_MISMATCH",
    )?;
    let selected = text(&active["relativeRoot"])?;
    io::safe_relative(selected, true)?;
    let suffix = selected
        .strip_prefix("components/")
        .ok_or("INVALID_NATIVE_SELECTION")?;
    require(
        suffix.len() == 81
            && suffix.as_bytes()[64] == b'-'
            && suffix
                .bytes()
                .enumerate()
                .all(|(i, b)| i == 64 || b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "INVALID_NATIVE_SELECTION",
    )?;
    let prefix = format!("native-selection/{selected}/");
    let native = |name: &str| -> Result<&[u8]> { get(&files, &format!("{prefix}{name}")) };
    let install_raw = native("component-installation.json")?;
    let install = io::parse(install_raw)?;
    require(
        io::digest(install_raw) == text(&projection["nativeInstallationSha256"])?
            && active["installation"] == record("component-installation.json", install_raw)
            && install["schema"] == "gg-local-component-installation-1",
        "NATIVE_INSTALLATION_HASH_MISMATCH",
    )?;
    let mut registered = BTreeSet::new();
    for item in array(&install["files"])? {
        let name = text(&item["relativeFile"])?;
        io::safe_relative(name, true)?;
        require(
            registered.insert(name) && item == &record(name, native(name)?),
            "NATIVE_INSTALLATION_FILE_MISMATCH",
        )?;
    }
    let rec = |name: &str| -> Result<Value> {
        require(registered.contains(name), "NATIVE_FILE_UNREGISTERED")?;
        Ok(record(name, native(name)?))
    };
    let inputs_raw = native("compiler-build-inputs.json")?;
    let inputs = io::parse(inputs_raw)?;
    let inputs_hash = io::digest(&io::canonical(&inputs)?);
    let compiler = format!("gg-compiler-1-{}", &inputs_hash[7..]);
    let meta = io::parse(native("compiler-component.json")?)?;
    let verified = io::parse(native("compiler-build-verified.json")?)?;
    let bundle = io::parse(native("native-runtime-bundle.json")?)?;
    let mut libraries = Vec::new();
    let mut roles = Vec::new();
    for (role, name) in [
        ("CORE", "ggcore.dll"),
        ("ARTIFACT", "ggartifact.dll"),
        ("SQLITE", "gg_sqlite3.dll"),
    ] {
        let mut item = rec(name)?;
        require(pe(native(name)?), "NATIVE_FILE_WRONG_MACHINE")?;
        libraries.push(item.clone());
        item["id"] = json!(role);
        item["dependencies"] = if role == "SQLITE" {
            json!([])
        } else {
            json!(["SQLITE"])
        };
        roles.push(item);
    }
    let artifact = native("ggartifact.dll")?;
    let artifact_sha = io::digest(artifact);
    require(
        artifact
            .windows(compiler.len())
            .any(|x| x == compiler.as_bytes())
            && inputs["schema"] == "gg-compiler-build-inputs-1"
            && inputs["catalogHash"] == CATALOG
            && inputs["configuration"]["platform"] == "windows-x64"
            && verified["schema"] == "gg-compiler-build-verified-1"
            && verified["kind"] == "build_consistency"
            && verified["compilerBuild"] == compiler
            && verified["compilerBuildInputsHash"] == inputs_hash
            && verified["files"] == json!(libraries)
            && bundle["manifestVersion"] == "gg-native-runtime-bundle-2"
            && bundle["platform"] == "windows-x64"
            && bundle["libraries"] == json!(roles)
            && meta["metadataVersion"] == "gg-compiler-component-1"
            && meta["platform"] == "windows-x64"
            && meta["artifactAbi"] == "1.0"
            && meta["artifactJsonProtocols"] == json!(["1.0"])
            && meta["nativeBuildId"] == bundle["buildId"]
            && meta["nativeBundle"] == rec("native-runtime-bundle.json")?
            && meta["artifactLibrary"] == libraries[1]
            && meta["compilerBuild"] == compiler
            && meta["compilerBuildInputsHash"] == inputs_hash
            && meta["compilerBuildInputs"] == rec("compiler-build-inputs.json")?
            && binding["compilerBuild"] == compiler
            && row["compilerBuild"] == compiler
            && row["compilerModuleHash"] == artifact_sha,
        "NATIVE_BUILD_IDENTITY_MISMATCH",
    )?;
    checked_descriptor(
        &binding["compilerBuildInputs"],
        "compiler-build-inputs.json",
        inputs_raw,
    )?;
    checked_descriptor(&binding["compilerModule"], "ggartifact.dll", artifact)?;
    let profiles = array(&meta["runtimeProfiles"])?;
    let matched: Vec<_> = profiles
        .iter()
        .filter(|p| p["runtimeProfileId"] == PROFILE)
        .collect();
    require(matched.len() == 1, "NATIVE_RUNTIME_PROFILE_MISMATCH")?;
    let profile = matched[0];
    require(
        profile["runtimeProfileHash"] == profile_hash
            && profile["runtimeBuild"] == runtime_build
            && profile["variant"] == "development"
            && profile["runtimeAbi"] == "1.1"
            && profile["runtimePortProtocol"] == "1.1"
            && profile["bundleFormat"] == "gg-runtime-bundle-1.2"
            && profile["irVersion"] == 1
            && profile["irRevision"] == 2,
        "NATIVE_RUNTIME_PROFILE_MISMATCH",
    )?;
    for (field, path) in [
        (
            "runtimeInventory",
            "runtime/generated/runtime-inventory.json",
        ),
        ("runtimePairReceipt", "runtime/game-runtime.pair.json"),
        ("runtimeJs", "runtime/game-runtime.js"),
        ("runtimeWasm", "runtime/game-runtime.wasm"),
    ] {
        let relative = text(&profile[field]["relativeFile"])?;
        require(
            profile[field] == rec(relative)? && native(relative)? == get(&files, path)?,
            "NATIVE_RUNTIME_FILE_MISMATCH",
        )?;
    }
    for (install_path, source_path) in [
        ("runtime/game-runtime.js", "runtime/game-runtime.js"),
        ("runtime/game-runtime.wasm", "runtime/game-runtime.wasm"),
        (
            "runtime/game-runtime.pair.json",
            "runtime/game-runtime.pair.json",
        ),
        (
            "runtime/generated/runtime-inventory.json",
            "runtime/runtime-inventory.json",
        ),
        (
            "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
            "artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
        ),
        (
            "tool/artifact/h5/webaudio-host.template/index.template.html",
            "artifact/h5/webaudio-host.template/index.template.html",
        ),
        (
            "tool/artifact/h5/webaudio-host.template/game-config.schema.json",
            "artifact/h5/webaudio-host.template/game-config.schema.json",
        ),
        (
            "tool/game/webaudio-host/webaudio-host.core.js",
            "game/webaudio-host/webaudio-host.core.js",
        ),
        (
            "provenance/player-javascript-policy.json",
            "provenance/player-javascript-policy.json",
        ),
        (
            "provenance/route-registration.json",
            "provenance/route-registration.json",
        ),
        (
            "provenance/target-ruleset.json",
            "provenance/target-ruleset.json",
        ),
        (
            "provenance/webaudio-compile-profile.json",
            "provenance/webaudio-compile-profile.json",
        ),
    ] {
        source(source_path, get(&files, install_path)?)?;
    }
    let mut notices = Vec::new();
    let mut notice_total = 0usize;
    for (name, data) in &files {
        if name.starts_with("licenses/") {
            require(
                name.ends_with(".txt")
                    && std::str::from_utf8(data).is_ok_and(|v| !v.trim().is_empty()),
                "INVALID_NOTICE",
            )?;
            notice_total = notice_total
                .checked_add(data.len())
                .ok_or("NOTICES_BUDGET")?;
            require(notice_total <= 8 * MIB as usize, "NOTICES_BUDGET")?;
            notices.push(io::descriptor("path", name, data));
            source(name, data)?;
        }
    }
    require(
        files.contains_key("licenses/gamegen-player.txt")
            && files.contains_key("licenses/webaudio-runtime-glue.txt"),
        "NOTICES_MISSING",
    )?;
    let index = io::canonical(&json!({"schema":"gg-h5-notice-index/1","files":notices}))?;
    source("licenses/notice-index.json", &index)?;
    checked_descriptor(&binding["licenseSet"], "licenses/notice-index.json", &index)?;
    checked_descriptor(
        &binding["browserHost"],
        "runtime/h5-webaudio-bootstrap.js",
        get(
            &files,
            "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
        )?,
    )?;
    checked_descriptor(
        &binding["siteTemplate"],
        "index.html",
        get(
            &files,
            "tool/artifact/h5/webaudio-host.template/index.template.html",
        )?,
    )?;
    Ok(Bound {
        files,
        projection,
        binding,
        projection_hash: io::digest(&raw),
        binding_hash,
        compiler,
        artifact_sha,
        cooker_build,
        profile_hash,
        runtime_build,
        pair_hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn build_tools_are_closed_unique_logical_rows() {
        let sha = format!("sha256:{}", "a".repeat(64));
        let row = |name: &str| json!({"name":name,"path":format!("tools/{name}.exe"),"bytes":1,"sha256":sha,"version":"fixture"});
        let mut tools = json!([row("cargo"), row("rustc"), row("link")]);
        assert!(validate_build_tools(&tools).is_ok());
        tools[1]["path"] = json!("tools/cargo.exe");
        assert!(validate_build_tools(&tools).is_err());
        assert!(validate_build_tools(&json!([row("cargo"), row("cargo"), row("link")])).is_err());
    }
}
