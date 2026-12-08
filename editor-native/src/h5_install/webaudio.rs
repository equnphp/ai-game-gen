//! 核对 /5 投影和绑定的实际同代成员。旧 H5 安装独立走既有字段。
use super::{PUBLIC_E, Projection, WEBAUDIO_RULESET, checked, hash, invalid, relative};
use crate::core_host::parse_bound_json;
use serde_json::{Value, json};

const MIB: u64 = 1024 * 1024;
const PROFILE: &str = "gg-wasm32-graph1-webaudio-pcm-dev-1";
const ROUTE_HASH: &str = "sha256:6d77859a94e1a37096e17dd868fc8468dce5583ff21c205db64c8ebe5ea316e8";
const JS_POLICY: &str = "sha256:51c6b009b9303bfc34a15ba0096baad020332626f43089515fc2221f282bd834";

fn canonical(value: &Value) -> Result<Vec<u8>, String> {
    serde_json::to_vec(value).map_err(|_| invalid())
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

pub(super) fn generation_path(path: &str) -> Result<(), String> {
    checked(
        path.strip_prefix("components/")
            .and_then(|v| v.split_once('-'))
            .is_some_and(|(source, metadata)| hex(source, 64) && hex(metadata, 16)),
    )
}

pub(super) fn projection(value: &Value, bytes: &[u8]) -> Result<(), String> {
    let fixed = [
        ("schema", "gg-h5-native-export-installation/5"),
        ("channel", "development"),
        ("hostPlatform", "windows-x64"),
        ("launchPolicy", "windows-native-lpac-zero-v1"),
        ("action", "native-webaudio-bound-prepare-execute-v1"),
        ("buildBinding", "provenance/h5-build-binding.json"),
        (
            "packagerBuildInputs",
            "provenance/packager-build-inputs.json",
        ),
        ("nativeSelectionRoot", "native-selection"),
        ("toolRoot", "tool"),
        ("runtime", "runtime"),
        ("licenses", "licenses"),
        ("ruleset", "provenance/target-ruleset.json"),
        ("routeRegistration", "provenance/route-registration.json"),
        (
            "registryPreimage",
            "provenance/public-registry.preimage.json",
        ),
        ("entry", "bin/gg-h5-packager.exe"),
        ("cookerEntry", "tools/wav-cooker.exe"),
        (
            "compileProfileRegistry",
            "provenance/webaudio-compile-profile.json",
        ),
    ];
    checked(
        value
            .as_object()
            .is_some_and(|obj| obj.len() == fixed.len() + 3)
            && fixed.iter().all(|(key, expected)| value[*key] == *expected)
            && ["nativeSelectionSha256", "nativeInstallationSha256"]
                .iter()
                .all(|key| {
                    value[*key]
                        .as_str()
                        .and_then(|v| v.strip_prefix("sha256:"))
                        .is_some_and(|v| hex(v, 64))
                })
            && canonical(value)? == bytes,
    )?;
    let files = value["files"]
        .as_array()
        .filter(|x| (1..=1200).contains(&x.len()))
        .ok_or_else(invalid)?;
    let mut previous = "";
    let mut size = 0;
    for file in files {
        let path = file["path"].as_str().ok_or_else(invalid)?;
        let bytes = file["bytes"]
            .as_u64()
            .filter(|n| *n <= 64 * MIB)
            .ok_or_else(invalid)?;
        relative(path)?;
        checked(
            path > previous
                && file["sha256"]
                    .as_str()
                    .and_then(|v| v.strip_prefix("sha256:"))
                    .is_some_and(|v| hex(v, 64)),
        )?;
        previous = path;
        size += bytes;
    }
    checked(size <= 192 * MIB)
}

pub(super) fn binding(
    value: &Value,
    raw: &[u8],
    p: &Projection,
    generation: &str,
    read: &impl Fn(&str, u64) -> Result<Vec<u8>, String>,
) -> Result<Value, String> {
    let cooker = p.cooker_entry.as_deref().ok_or_else(invalid)?;
    let registry = p.compile_profile_registry.as_deref().ok_or_else(invalid)?;
    let members = [
        (
            "compilerBuildInputs",
            format!("{generation}/compiler-build-inputs.json"),
            "compiler-build-inputs.json",
        ),
        (
            "compilerModule",
            format!("{generation}/ggartifact.dll"),
            "ggartifact.dll",
        ),
        (
            "packagerBuildInputs",
            p.packager_build_inputs.clone(),
            p.packager_build_inputs.as_str(),
        ),
        ("packagerModule", p.entry.clone(), p.entry.as_str()),
        ("cookerModule", cooker.to_owned(), cooker),
        ("compileProfileRegistry", registry.to_owned(), registry),
        (
            "browserHost",
            "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js".into(),
            "runtime/h5-webaudio-bootstrap.js",
        ),
        (
            "siteTemplate",
            "tool/artifact/h5/webaudio-host.template/index.template.html".into(),
            "index.html",
        ),
    ];
    checked(
        value.as_object().is_some_and(|obj| obj.len() == 19)
            && canonical(value)? == raw
            && value["schema"] == "gg-h5-build-binding/3"
            && value["channel"] == "development"
            && value["hostPlatform"] == "windows-x64"
            && value["acceptedSnapshotRegistries"] == json!([PUBLIC_E])
            && value["routeRegistrationHash"] == ROUTE_HASH
            && value["targetRulesetHash"] == WEBAUDIO_RULESET
            && value["playerJavascriptPolicyHash"] == JS_POLICY
            && value["compilerBuild"]
                .as_str()
                .and_then(|id| id.strip_prefix("gg-compiler-1-"))
                .is_some_and(|id| hex(id, 64))
            && value["packagerBuildHash"] == value["packagerBuildInputs"]["sha256"],
    )?;
    for (field, path, logical) in members {
        let member = p
            .files
            .iter()
            .find(|row| row.path == path && row.bytes > 0)
            .ok_or_else(invalid)?;
        checked(
            value[field]
                == json!({"logicalName":logical,"bytes":member.bytes,"sha256":member.sha256}),
        )?;
    }
    let notices = p
        .files
        .iter()
        .filter(|row| row.path.starts_with("licenses/") && row.path.ends_with(".txt"));
    let mut notice_bytes = 0;
    let mut rows = Vec::new();
    for entry in notices {
        notice_bytes += entry.bytes;
        checked(notice_bytes <= 8 * MIB)?;
        let raw = read(&entry.path, entry.bytes)?;
        checked(std::str::from_utf8(&raw).is_ok_and(|text| !text.trim().is_empty()))?;
        rows.push(json!({"path":entry.path,"bytes":entry.bytes,"sha256":entry.sha256}));
    }
    checked(
        [
            "licenses/gamegen-player.txt",
            "licenses/webaudio-runtime-glue.txt",
        ]
        .iter()
        .all(|path| rows.iter().any(|r| r["path"] == *path)),
    )?;
    let index = canonical(&json!({"schema":"gg-h5-notice-index/1","files":rows}))?;
    checked(
        value["licenseSet"]
            == json!({"logicalName":"licenses/notice-index.json",
        "bytes":index.len(),"sha256":hash(&index)}),
    )?;
    let route = read(&p.route_registration, MIB)?;
    let rules = read(&p.ruleset, MIB)?;
    let policy = read("provenance/player-javascript-policy.json", MIB)?;
    checked(
        hash(&route) == ROUTE_HASH
            && hash(&rules) == WEBAUDIO_RULESET
            && hash(&policy) == JS_POLICY
            && hash(&read(&p.registry_preimage, MIB)?) == PUBLIC_E,
    )?;
    let registry_raw = read(registry, MIB)?;
    let compiled = parse_bound_json(&registry_raw, MIB as usize)?;
    checked(
        canonical(&compiled)? == registry_raw
            && compiled.as_object().is_some_and(|o| o.len() == 2)
            && compiled["format"] == "gg-h5-webaudio-compile-profile-registry/1",
    )?;
    let rows = compiled["rows"]
        .as_array()
        .filter(|rows| rows.len() == 1)
        .ok_or_else(invalid)?;
    let row = &rows[0];
    let mut expected = parse_bound_json(&route, MIB as usize)?["routeRowSchema"].clone();
    for (key, identity) in [
        ("compilerBuild", &value["compilerBuild"]),
        ("compilerModuleHash", &value["compilerModule"]["sha256"]),
        ("cookerBuild", &value["cookerModule"]["sha256"]),
        ("runtimeProfileHash", &row["runtimeProfileHash"]),
        (
            "runtimePairDescriptorHash",
            &value["runtimePairDescriptorHash"],
        ),
        ("routeRegistrationHash", &value["routeRegistrationHash"]),
    ] {
        expected[key] = identity.clone();
    }
    checked(*row == expected)?;
    let pair_raw = read("runtime/game-runtime.pair.json", MIB)?;
    let pair = parse_bound_json(&pair_raw, MIB as usize)?;
    let inventory = read("runtime/generated/runtime-inventory.json", 4 * MIB)?;
    let inv = parse_bound_json(&inventory, (4 * MIB) as usize)?;
    checked(
        hash(&pair_raw)
            == value["runtimePairDescriptorHash"]
                .as_str()
                .ok_or_else(invalid)?
            && pair["schema"] == "gg-game-runtime-pair-1"
            && pair["abi"] == "1.1"
            && pair["variant"] == "development"
            && pair["profileId"] == PROFILE
            && pair["profileHash"] == row["runtimeProfileHash"]
            && inv["identity"]["variant"] == "development"
            && inv["profileId"] == pair["profileId"]
            && inv["profileHash"] == pair["profileHash"]
            && inv["runtimeBuild"] == pair["runtimeBuild"]
            && inv["profileHash"] == hash(&canonical(&inv["identity"])?)
            && inv["identity"]["audioDevelopmentInputs"]["wavCooker"]["sha256"]
                .as_str()
                .is_some_and(|digest| {
                    row["cookerBuild"]
                        .as_str()
                        .and_then(|v| v.strip_prefix("sha256:"))
                        == Some(digest)
                }),
    )?;
    let records = pair["files"]
        .as_array()
        .filter(|rows| rows.len() == 2)
        .ok_or_else(invalid)?;
    for (record, name) in records.iter().zip(["game-runtime.js", "game-runtime.wasm"]) {
        let path = format!("runtime/{name}");
        let member = p
            .files
            .iter()
            .find(|row| row.path == path)
            .ok_or_else(invalid)?;
        checked(
            record["name"] == name
                && record["bytes"].as_u64() == Some(member.bytes)
                && record["sha256"].as_str() == member.sha256.strip_prefix("sha256:"),
        )?;
    }
    // 原生组件元数据的同档行也须指向这些字节，其他安装档仍由原路径读取。
    let metadata = read(&format!("{generation}/compiler-component.json"), MIB)?;
    let meta = parse_bound_json(&metadata, MIB as usize)?;
    let mut candidates = meta["runtimeProfiles"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .filter(|candidate| candidate["runtimeProfileId"] == PROFILE);
    let native_pair = candidates.next().ok_or_else(invalid)?;
    checked(
        candidates.next().is_none()
            && meta["compilerBuild"] == value["compilerBuild"]
            && meta["artifactLibrary"]["sha256"] == value["compilerModule"]["sha256"]
            && native_pair["runtimeProfileHash"] == pair["profileHash"]
            && native_pair["runtimeBuild"] == pair["runtimeBuild"]
            && native_pair["runtimeAbi"] == "1.1"
            && native_pair["runtimePortProtocol"] == "1.1"
            && native_pair["variant"] == "development"
            && native_pair["bundleFormat"] == "gg-runtime-bundle-1.2"
            && native_pair["irVersion"] == 1
            && native_pair["irRevision"] == 2,
    )?;
    for (key, path) in [
        (
            "runtimeInventory",
            "runtime/generated/runtime-inventory.json",
        ),
        ("runtimePairReceipt", "runtime/game-runtime.pair.json"),
        ("runtimeJs", "runtime/game-runtime.js"),
        ("runtimeWasm", "runtime/game-runtime.wasm"),
    ] {
        let native = &native_pair[key];
        let relative_file = native["relativeFile"].as_str().ok_or_else(invalid)?;
        relative(relative_file)?;
        let registered = format!("{generation}/{relative_file}");
        let selected = p
            .files
            .iter()
            .find(|entry| entry.path == path)
            .ok_or_else(invalid)?;
        let actual = p
            .files
            .iter()
            .find(|entry| entry.path == registered)
            .ok_or_else(invalid)?;
        checked(
            actual.sha256 == selected.sha256
                && actual.bytes == selected.bytes
                && native["sha256"] == actual.sha256
                && native["bytes"] == actual.bytes.to_string(),
        )?;
    }
    Ok(row.clone())
}
