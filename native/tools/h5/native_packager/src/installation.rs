//! 按 v3 投影重新校验工作槽安装和构建绑定，再提取玩家包资源。

use crate::{
    ACTION, CATALOG, ENTRY, INVENTORY, MIB, PAIR, PROFILE, PROFILE_HASH, PUBLIC_E, ROUTE, RULESET,
    RUNTIME_BUILD, Result, array, hash_text, io, keys, require, text,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

const PROJECTION: &str = "h5-native-export-installation.json";
const BUILD_INPUTS: &str = "provenance/packager-build-inputs.json";
const BUILD_BINDING: &str = "provenance/h5-build-binding.json";
const INSTALLATION: &str = "component-installation.json";
const ROLES: [(&str, &str); 3] = [
    ("CORE", "ggcore.dll"),
    ("ARTIFACT", "ggartifact.dll"),
    ("SQLITE", "gg_sqlite3.dll"),
];
const NATIVE_PROFILES: [(&str, &str); 4] = [
    ("runtimeInventory", "runtime-inventory.json"),
    ("runtimePairReceipt", "game-runtime.pair.json"),
    ("runtimeJs", "game-runtime.js"),
    ("runtimeWasm", "game-runtime.wasm"),
];

pub(crate) struct Installation {
    pub(crate) compiler_build: String,
    pub(crate) artifact_sha: String,
    pub(crate) packager_hash: String,
    pub(crate) evidence: Value,
    pub(crate) files: io::Files,
}

fn found<'a>(files: &'a io::Files, name: &str) -> Result<&'a [u8]> {
    files
        .get(name)
        .map(Vec::as_slice)
        .ok_or_else(|| "INSTALLATION_REQUIRED_FILE_MISSING".into())
}

pub(crate) fn load(slot: &Path, root: &Path) -> Result<Installation> {
    let projection_raw = io::read(slot, &root.join(PROJECTION), 2 * MIB)?;
    let projection = io::parse(&projection_raw)?;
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
            ],
        ) && projection["schema"] == "gg-h5-native-export-installation/3"
            && projection["channel"] == "development"
            && projection["hostPlatform"] == "windows-x64"
            && projection["launchPolicy"] == "windows-native-lpac-zero-v1"
            && projection["action"] == "native-bound-prepare-execute-v1"
            && projection["entry"] == ENTRY
            && io::canonical(&projection)? == projection_raw,
        "INVALID_V3_INSTALLATION",
    )?;
    let mut installation = io::Files::new();
    let mut total = 0;
    let mut previous = "";
    let rows = array(&projection["files"])?;
    require((1..=1200).contains(&rows.len()), "INSTALLATION_FILE_COUNT")?;
    for row in rows {
        let name = text(&row["path"])?;
        let size = row["bytes"].as_u64().ok_or("INVALID_INSTALLATION_LENGTH")?;
        let sha = hash_text(&row["sha256"])?;
        require(
            keys(row, &["path", "bytes", "sha256"])
                && name > previous
                && name != PROJECTION
                && size <= 64 * MIB,
            "INVALID_INSTALLATION_DESCRIPTOR",
        )?;
        io::safe_relative(name, true)?;
        previous = name;
        total += size;
        require(total <= 192 * MIB, "INSTALLATION_BUDGET")?;
        let bytes = io::read(slot, &root.join(name), size)?;
        require(
            bytes.len() as u64 == size && io::digest(&bytes) == sha,
            "INSTALLATION_FILE_DIGEST_MISMATCH",
        )?;
        installation.insert(name.to_owned(), bytes);
    }
    let names: BTreeSet<_> = installation
        .keys()
        .cloned()
        .chain([PROJECTION.into()])
        .collect();
    let dirs = io::aliases(names.iter().map(String::as_str), true)?;
    require(
        io::tree(slot, root)? == (names, dirs),
        "INSTALLATION_CLOSURE_MISMATCH",
    )?;
    packager(slot, &projection, &installation)
}

fn packager(slot: &Path, projection: &Value, files: &io::Files) -> Result<Installation> {
    let located = |key: &str| found(files, text(&projection[key])?);
    let build_raw = located("packagerBuildInputs")?;
    let build = io::parse(build_raw)?;
    let packager_hash = io::digest(build_raw);
    let build_binding = located("buildBinding")?;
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
            && build["actions"] == json!([{"tool":"gg-h5-packager","argv":ACTION}])
            && !array(&build["tools"])?.is_empty()
            && io::canonical(&build)? == build_raw,
        "PACKAGER_INPUTS_MISMATCH",
    )?;
    let packager_module = found(files, ENTRY)?;
    let actual_module = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|_| "PACKAGER_MODULE_UNAVAILABLE")?;
    let actual_module = io::read(slot, &actual_module, 64 * MIB)?;
    require(
        packager_module == actual_module && is_x64_pe(packager_module),
        "PACKAGER_MODULE_MISMATCH",
    )?;

    let ruleset = located("ruleset")?;
    let route = located("routeRegistration")?;
    let registry = located("registryPreimage")?;
    let mut rules = io::parse(ruleset)?;
    let declared = rules
        .as_object_mut()
        .and_then(|object| object.remove("sha256"))
        .ok_or("RULESET_WITHOUT_DIGEST")?;
    require(
        declared == RULESET
            && io::digest(&io::canonical(&rules)?) == RULESET
            && io::digest(route) == ROUTE
            && io::digest(registry) == PUBLIC_E,
        "ROUTE_OR_RULESET_MISMATCH",
    )?;
    let mut site = player_files(projection, files)?;
    let native = native_view(projection, files, &site)?;
    let expected = json!({"schema":"gg-h5-build-binding/1","routeRegistrationHash":ROUTE,"targetRulesetHash":RULESET,
        "acceptedSnapshotRegistries":[PUBLIC_E],"compilerBuild":native.compiler,"compilerBuildInputs":native.compiler_inputs,
        "compilerModule":native.artifact_module,"packagerBuildHash":packager_hash,
        "packagerBuildInputs":io::descriptor("logicalName",BUILD_INPUTS,build_raw),
        "packagerModule":io::descriptor("logicalName",ENTRY,packager_module),
        "browserHost":io::descriptor("logicalName","game.js",&site["game.js"]),
        "siteTemplate":io::descriptor("logicalName","index.html",&site["index.html"]),
        "licenseSet":io::descriptor("logicalName","licenses/notice-index.json",&site["licenses/notice-index.json"]),
        "runtimePairDescriptorHash":PAIR,"channel":"development","hostPlatform":"windows-x64"});
    require(
        io::canonical(&expected)? == build_binding,
        "PACKAGER_BUILD_BINDING_MISMATCH",
    )?;
    check_site_sources(&build, &site, ruleset, route)?;
    site.extend([
        (BUILD_INPUTS.into(), build_raw.to_vec()),
        (BUILD_BINDING.into(), build_binding.to_vec()),
        ("provenance/target-ruleset.json".into(), ruleset.to_vec()),
        ("provenance/route-registration.json".into(), route.to_vec()),
    ]);
    let evidence = json!({"schema":"gg-h5-development-binding-evidence/1","nativeBuildId":native.build_id,
        "nativeBundle":native.native_bundle,"nativeLibraries":native.native_libraries,"compilerVerified":native.compiler_verified,
        "installationSha256":projection["nativeInstallationSha256"],"registryPreimageSha256":PUBLIC_E,"scope":"development_only"});
    Ok(Installation {
        compiler_build: native.compiler,
        artifact_sha: text(&native.artifact_module["sha256"])?.to_owned(),
        packager_hash,
        evidence,
        files: site,
    })
}

fn player_files(projection: &Value, files: &io::Files) -> Result<io::Files> {
    let tool = text(&projection["toolRoot"])?;
    let runtime = text(&projection["runtime"])?;
    let licenses = text(&projection["licenses"])?;
    let pair = found(files, &format!("{runtime}/game-runtime.pair.json"))?;
    let inventory = found(
        files,
        &format!("{runtime}/generated/runtime-inventory.json"),
    )?;
    require(
        io::digest(pair) == PAIR && io::digest(inventory) == INVENTORY,
        "RUNTIME_PAIR_IDENTITY",
    )?;
    let receipt = io::parse(pair)?;
    let items = array(&receipt["files"])?;
    require(
        receipt["schema"] == "gg-game-runtime-pair-1"
            && receipt["abi"] == "1.1"
            && receipt["profileId"] == PROFILE
            && receipt["profileHash"] == PROFILE_HASH
            && receipt["runtimeBuild"] == RUNTIME_BUILD
            && receipt["variant"] == "development"
            && items.len() == 2,
        "INVALID_RUNTIME_PAIR",
    )?;
    let mut site = io::Files::from([
        ("runtime/game-runtime.pair.json".into(), pair.to_vec()),
        ("runtime/runtime-inventory.json".into(), inventory.to_vec()),
        (
            "game.js".into(),
            found(files, &format!("{tool}/artifact/h5/browser-host.template"))?.to_vec(),
        ),
        (
            "index.html".into(),
            found(files, &format!("{tool}/tools/h5/index.template.html"))?.to_vec(),
        ),
    ]);
    for (item, name) in items.iter().zip(["game-runtime.js", "game-runtime.wasm"]) {
        let data = found(files, &format!("{runtime}/{name}"))?;
        require(
            item["name"] == name
                && item["bytes"] == data.len()
                && text(&item["sha256"])? == &io::digest(data)[7..],
            "RUNTIME_MEMBER_MISMATCH",
        )?;
        site.insert(format!("runtime/{name}"), data.to_vec());
    }
    let mut rows = Vec::new();
    let prefix = format!("{licenses}/");
    let mut total = 0;
    for (name, data) in files {
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        require(
            relative.ends_with(".txt")
                && std::str::from_utf8(data).is_ok_and(|text| !text.trim().is_empty()),
            "INVALID_NOTICE",
        )?;
        total += data.len();
        require(total <= 8 * MIB as usize, "NOTICES_BUDGET")?;
        let output = format!("licenses/{relative}");
        rows.push(io::descriptor("path", &output, data));
        site.insert(output, data.clone());
    }
    require(!rows.is_empty(), "NOTICES_MISSING")?;
    site.insert(
        "licenses/notice-index.json".into(),
        io::canonical(&json!({"schema":"gg-h5-notice-index/1","files":rows}))?,
    );
    Ok(site)
}

fn check_site_sources(build: &Value, site: &io::Files, ruleset: &[u8], route: &[u8]) -> Result<()> {
    let rows = array(&build["sourceFiles"])?;
    let mut previous = "";
    for row in rows {
        let name = text(&row["path"])?;
        require(
            keys(row, &["path", "bytes", "sha256"]) && name > previous && row["bytes"].is_u64(),
            "INVALID_BUILD_SOURCE_ROW",
        )?;
        hash_text(&row["sha256"])?;
        io::safe_relative(name, true)?;
        previous = name;
    }
    let check = |name, bytes| {
        require(
            rows.binary_search_by(|row| row["path"].as_str().unwrap_or_default().cmp(name))
                .is_ok_and(|index| rows[index] == io::descriptor("path", name, bytes)),
            "PACKAGER_SOURCE_MISMATCH",
        )
    };
    for (name, data) in site {
        let logical = match name.as_str() {
            "game.js" => "artifact/h5/browser-host.template",
            "index.html" => "tools/h5/index.template.html",
            _ => name,
        };
        check(logical, data)?;
    }
    check("provenance/target-ruleset.json", ruleset)?;
    check("provenance/route-registration.json", route)?;
    Ok(())
}

struct Native {
    compiler: String,
    compiler_inputs: Value,
    artifact_module: Value,
    native_bundle: Value,
    native_libraries: Vec<Value>,
    compiler_verified: Value,
    build_id: Value,
}

fn native_view(projection: &Value, files: &io::Files, site: &io::Files) -> Result<Native> {
    let root = text(&projection["nativeSelectionRoot"])?;
    let active = found(files, &format!("{root}/active-component.json"))?;
    require(
        io::digest(active) == text(&projection["nativeSelectionSha256"])?,
        "NATIVE_SELECTION_HASH_MISMATCH",
    )?;
    let active = io::parse(active)?;
    let selected = text(&active["relativeRoot"])?;
    io::safe_relative(selected, true)?;
    require(
        active["schema"] == "gg-native-component-selection-1"
            && selected.starts_with("components/")
            && selected.split('/').count() == 2,
        "INVALID_NATIVE_SELECTION",
    )?;
    let selected = format!("{root}/{selected}");
    let bytes = |name: &str| found(files, &format!("{selected}/{name}"));
    let active_install = bytes(INSTALLATION)?;
    require(
        io::digest(active_install) == text(&projection["nativeInstallationSha256"])?
            && active["installation"] == component_record(INSTALLATION, active_install),
        "NATIVE_INSTALLATION_HASH_MISMATCH",
    )?;
    let inventory = io::parse(active_install)?;
    require(
        inventory["schema"] == "gg-local-component-installation-1",
        "INVALID_NATIVE_INVENTORY",
    )?;
    let rows = array(&inventory["files"])?;
    let mut registered = BTreeSet::new();
    for row in rows {
        let name = text(&row["relativeFile"])?;
        io::safe_relative(name, true)?;
        require(
            registered.insert(name) && *row == component_record(name, bytes(name)?),
            "NATIVE_INSTALLATION_FILE_MISMATCH",
        )?;
    }
    let record = |name| -> Result<Value> {
        require(registered.contains(name), "NATIVE_FILE_UNREGISTERED")?;
        Ok(component_record(name, bytes(name)?))
    };
    let inputs_raw = bytes("compiler-build-inputs.json")?;
    let inputs = io::parse(inputs_raw)?;
    let inputs_hash = io::digest(&io::canonical(&inputs)?);
    let compiler = format!("gg-compiler-1-{}", &inputs_hash[7..]);
    let meta = io::parse(bytes("compiler-component.json")?)?;
    let bundle = io::parse(bytes("native-runtime-bundle.json")?)?;
    let verified = io::parse(bytes("compiler-build-verified.json")?)?;
    let mut libraries = Vec::new();
    let mut roles = Vec::new();
    for (role, name) in ROLES {
        let mut row = record(name)?;
        require(is_x64_pe(bytes(name)?), "NATIVE_FILE_WRONG_MACHINE")?;
        libraries.push(row.clone());
        row["id"] = json!(role);
        row["dependencies"] = if role == "SQLITE" {
            json!([])
        } else {
            json!(["SQLITE"])
        };
        roles.push(row);
    }
    let native_bundle = record("native-runtime-bundle.json")?;
    require(
        inputs["schema"] == "gg-compiler-build-inputs-1"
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
            && meta["nativeBuildId"] == bundle["buildId"]
            && meta["nativeBundle"] == native_bundle
            && meta["metadataVersion"] == "gg-compiler-component-1"
            && meta["platform"] == "windows-x64"
            && meta["artifactAbi"] == "1.0"
            && meta["artifactJsonProtocols"] == json!(["1.0"])
            && meta["artifactLibrary"] == libraries[1]
            && meta["compilerBuild"] == compiler
            && meta["compilerBuildInputsHash"] == inputs_hash
            && meta["compilerBuildInputs"] == record("compiler-build-inputs.json")?,
        "NATIVE_BUILD_IDENTITY_MISMATCH",
    )?;
    let profile = select_profile(&meta["runtimeProfiles"])?;
    require(
        profile["runtimeProfileId"] == PROFILE
            && profile["runtimeProfileHash"] == PROFILE_HASH
            && profile["runtimeBuild"] == RUNTIME_BUILD
            && profile["variant"] == "development"
            && profile["runtimeAbi"] == "1.1"
            && profile["runtimePortProtocol"] == "1.1"
            && profile["bundleFormat"] == "gg-runtime-bundle-1"
            && profile["irVersion"] == 1
            && profile["irRevision"] == 2,
        "NATIVE_RUNTIME_PROFILE_MISMATCH",
    )?;
    for (field, name) in NATIVE_PROFILES {
        let relative = text(&profile[field]["relativeFile"])?;
        require(
            profile[field] == record(relative)?
                && bytes(relative)? == &site[&format!("runtime/{name}")],
            "NATIVE_RUNTIME_FILE_MISMATCH",
        )?;
    }
    Ok(Native {
        compiler,
        compiler_inputs: io::descriptor("logicalName", "compiler-build-inputs.json", inputs_raw),
        artifact_module: io::descriptor("logicalName", "ggartifact.dll", bytes("ggartifact.dll")?),
        native_bundle,
        native_libraries: libraries,
        compiler_verified: record("compiler-build-verified.json")?,
        build_id: bundle["buildId"].clone(),
    })
}

// 同一原生组件可以登记多个运行档，但旧路线必须唯一命中原 2a 档。
fn select_profile(profiles: &Value) -> Result<&Value> {
    let matches: Vec<_> = array(profiles)?
        .iter()
        .filter(|row| row["runtimeProfileId"] == PROFILE)
        .collect();
    require(matches.len() == 1, "INVALID_NATIVE_RUNTIME_PROFILE")?;
    Ok(matches[0])
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn only_the_original_profile_must_be_unique() {
        let legacy = json!({"runtimeProfileId":PROFILE,"sentinel":"original"});
        assert_eq!(
            select_profile(&json!([legacy])).unwrap()["sentinel"],
            "original"
        );
        let other = json!({"runtimeProfileId":"gg-wasm32-graph1-webaudio-pcm-dev-1"});
        assert_eq!(
            select_profile(&json!([other, legacy])).unwrap()["sentinel"],
            "original"
        );
        assert!(select_profile(&json!([legacy, legacy])).is_err());
        assert!(select_profile(&json!([other])).is_err());
    }

    #[test]
    #[ignore = "仅在显式指定原 2a 安装夹具时运行"]
    fn original_fixture_native_profile_and_files() {
        let root = std::env::var_os("GG_H5_LEGACY_INSTALLATION_ROOT").expect("缺少旧安装路径");
        let root = std::path::PathBuf::from(root);
        let projection = io::parse(&std::fs::read(root.join(PROJECTION)).unwrap()).unwrap();
        let mut files = io::Files::new();
        for row in array(&projection["files"]).unwrap() {
            let name = text(&row["path"]).unwrap();
            files.insert(name.to_owned(), std::fs::read(root.join(name)).unwrap());
        }
        let site = player_files(&projection, &files).unwrap();
        let native = native_view(&projection, &files, &site).unwrap();
        assert!(native.compiler.starts_with("gg-compiler-1-"));
    }
}

fn component_record(name: &str, data: &[u8]) -> Value {
    json!({"relativeFile":name,"bytes":data.len().to_string(),"sha256":io::digest(data)})
}

fn is_x64_pe(data: &[u8]) -> bool {
    let Some(bytes) = data.get(60..64) else {
        return false;
    };
    let pe = u32::from_le_bytes(bytes.try_into().unwrap_or([0; 4])) as usize;
    data.starts_with(b"MZ")
        && pe >= 64
        && data.get(pe..pe + 6) == Some(b"PE\0\0\x64\x86")
        && data.get(pe + 24..pe + 26) == Some(b"\x0b\x02")
}
