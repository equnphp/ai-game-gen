//! 合成许可和构建收据的私有安装夹具；仅供单元测试，不可作为发行证据。
use crate::{io, webaudio_install};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const PROFILE: &str = "gg-wasm32-graph1-webaudio-pcm-dev-1";
const ROUTE: &str = "sha256:6d77859a94e1a37096e17dd868fc8468dce5583ff21c205db64c8ebe5ea316e8";
const RULESET: &str = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
const POLICY: &str = "sha256:51c6b009b9303bfc34a15ba0096baad020332626f43089515fc2221f282bd834";

fn bytes(path: impl AsRef<Path>) -> Vec<u8> {
    fs::read(path).unwrap()
}
fn put(map: &mut io::Files, to: &str, from: impl AsRef<Path>) {
    map.insert(to.into(), bytes(from));
}
fn recurse(map: &mut io::Files, root: &Path, dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            recurse(map, root, &path);
        } else {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            map.insert(format!("native-selection/{rel}"), bytes(path));
        }
    }
}
fn ld(name: &str, data: &[u8]) -> Value {
    io::descriptor("logicalName", name, data)
}
fn fixture(slot: &Path, case: &str, double: bool, old: bool, tamper: bool) {
    construct_installation(slot,case,double,old,tamper,None);
}

fn construct_installation(slot: &Path, case: &str, double: bool, old: bool, tamper: bool, worker: Option<&Path>) -> PathBuf {
    let native =
        fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")).unwrap();
    let repo = native.parent().unwrap();
    let component = native.join("out/nwa-6869a02b/combined");
    let active_raw = bytes(component.join("active-component.json"));
    let active = io::parse(&active_raw).unwrap();
    let generation = component.join(active["relativeRoot"].as_str().unwrap());
    let meta = io::parse(&bytes(generation.join("compiler-component.json"))).unwrap();
    let profile = meta["runtimeProfiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["runtimeProfileId"] == PROFILE)
        .unwrap();
    let runtime =
        |key: &str| bytes(generation.join(profile[key]["relativeFile"].as_str().unwrap()));
    let pair = runtime("runtimePairReceipt");
    let inventory = runtime("runtimeInventory");
    let compiler = meta["compilerBuild"].as_str().unwrap();
    let artifact = bytes(generation.join("ggartifact.dll"));
    let cooker =
        bytes(native.join("out/h5-native-component-release/tools/wav-cooker/wav-cooker.exe"));
    let pair_hash = io::digest(&pair);
    let cooker_hash = io::digest(&cooker);
    let artifact_hash = io::digest(&artifact);
    let schema = io::parse(&bytes(repo.join(
        "architecture/full-local-v1/packages/h5-webaudio-native-export.1/route-registration.json",
    )))
    .unwrap();
    let mut row = schema["routeRowSchema"].clone();
    row["compilerBuild"] = json!(compiler);
    row["compilerModuleHash"] = json!(artifact_hash);
    row["cookerBuild"] = json!(cooker_hash);
    row["runtimeProfileHash"] = profile["runtimeProfileHash"].clone();
    row["runtimePairDescriptorHash"] = json!(pair_hash);
    row["routeRegistrationHash"] = json!(ROUTE);
    let rows = if double {
        json!([row, row])
    } else {
        json!([row])
    };
    let registry =
        io::canonical(&json!({"format":"gg-h5-webaudio-compile-profile-registry/1","rows":rows}))
            .unwrap();
    let mut files = io::Files::new();
    recurse(&mut files, &component, &component);
    files.insert(
        "bin/gg-h5-packager.exe".into(),
        bytes(worker.map(Path::to_path_buf).unwrap_or_else(|| std::env::current_exe().unwrap())),
    );
    files.insert("tools/wav-cooker.exe".into(), cooker);
    files.insert("runtime/game-runtime.js".into(), runtime("runtimeJs"));
    files.insert("runtime/game-runtime.wasm".into(), runtime("runtimeWasm"));
    files.insert("runtime/game-runtime.pair.json".into(), pair);
    files.insert("runtime/generated/runtime-inventory.json".into(), inventory);
    for (to, from) in [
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
            "tool/game/webaudio-host/webaudio-host.core.js",
            "game/webaudio-host/webaudio-host.core.js",
        ),
        (
            "provenance/target-ruleset.json",
            "artifact/h5/webaudio-ruleset.preimage.json",
        ),
        (
            "provenance/player-javascript-policy.json",
            "artifact/h5/webaudio-javascript-policy.json",
        ),
        (
            "provenance/public-registry.preimage.json",
            "out/h5-native-export-v3-final/provenance/public-registry.preimage.json",
        ),
    ] {
        put(&mut files, to, native.join(from));
    }
    put(&mut files,"provenance/route-registration.json",repo.join("architecture/full-local-v1/packages/h5-webaudio-native-export.1/route-registration.json"));
    files.insert("provenance/webaudio-compile-profile.json".into(), registry);
    files.insert(
        "licenses/gamegen-player.txt".into(),
        b"synthetic test notice only".to_vec(),
    );
    files.insert(
        "licenses/webaudio-runtime-glue.txt".into(),
        b"synthetic test notice only".to_vec(),
    );
    let notices: Vec<_> = files
        .iter()
        .filter(|(k, _)| k.starts_with("licenses/"))
        .map(|(k, v)| io::descriptor("path", k, v))
        .collect();
    let notice_index =
        io::canonical(&json!({"schema":"gg-h5-notice-index/1","files":notices})).unwrap();
    let mut source = BTreeMap::new();
    for (installed, logical) in [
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
        ("licenses/gamegen-player.txt", "licenses/gamegen-player.txt"),
        (
            "licenses/webaudio-runtime-glue.txt",
            "licenses/webaudio-runtime-glue.txt",
        ),
    ] {
        source.insert(
            logical.to_owned(),
            io::descriptor("path", logical, &files[installed]),
        );
    }
    source.insert(
        "licenses/notice-index.json".into(),
        io::descriptor("path", "licenses/notice-index.json", &notice_index),
    );
    let sha = format!("sha256:{}", "0".repeat(64));
    let tools:Vec<_>=["cargo","rustc","link"].iter().map(|n|json!({"name":n,"path":format!("tools/{n}.exe"),"bytes":1,"sha256":sha,"version":"synthetic"})).collect();
    let actions = json!([{"tool":"gg-h5-packager","argv":["bin/gg-h5-packager.exe","--pack-h5-webaudio-v1","--installation","${installation}","--artifact","${artifact}","--compile-proof","${compileProof}","--prepare-reply","${prepareReply}","--execute-reply","${executeReply}","--output","${output}"]}]);
    let build=io::canonical(&json!({"format":"gg-h5-native-packager-inputs/1","routeRegistrationHash":ROUTE,"sourceFiles":source.into_values().collect::<Vec<_>>(),"tools":tools,"actions":actions})).unwrap();
    let inputs = bytes(generation.join("compiler-build-inputs.json"));
    let binding=io::canonical(&json!({"schema":"gg-h5-build-binding/3","routeRegistrationHash":ROUTE,"targetRulesetHash":RULESET,"acceptedSnapshotRegistries":[crate::PUBLIC_E],
        "compilerBuild":compiler,"compilerBuildInputs":ld("compiler-build-inputs.json",&inputs),"compilerModule":ld("ggartifact.dll",&artifact),
        "packagerBuildHash":io::digest(&build),"packagerBuildInputs":ld("provenance/packager-build-inputs.json",&build),
        "packagerModule":ld("bin/gg-h5-packager.exe",&files["bin/gg-h5-packager.exe"]),
        "browserHost":ld("runtime/h5-webaudio-bootstrap.js",&files["tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js"]),
        "siteTemplate":ld("index.html",&files["tool/artifact/h5/webaudio-host.template/index.template.html"]),"licenseSet":ld("licenses/notice-index.json",&notice_index),
        "runtimePairDescriptorHash":pair_hash,"channel":"development","hostPlatform":"windows-x64",
        "cookerModule":ld("tools/wav-cooker.exe",&files["tools/wav-cooker.exe"]),"compileProfileRegistry":ld("provenance/webaudio-compile-profile.json",&files["provenance/webaudio-compile-profile.json"]),"playerJavascriptPolicyHash":POLICY})).unwrap();
    files.insert("provenance/packager-build-inputs.json".into(), build);
    files.insert("provenance/h5-build-binding.json".into(), binding);
    let descriptors: Vec<_> = files
        .iter()
        .map(|(k, v)| io::descriptor("path", k, v))
        .collect();
    let projection = json!({"schema":if old {"gg-h5-native-export-installation/3"} else {"gg-h5-native-export-installation/5"},"channel":"development","hostPlatform":"windows-x64",
      "nativeSelectionSha256":io::digest(&active_raw),"nativeInstallationSha256":active["installation"]["sha256"],"launchPolicy":"windows-native-lpac-zero-v1",
      "action":"native-webaudio-bound-prepare-execute-v1","files":descriptors,"buildBinding":"provenance/h5-build-binding.json","packagerBuildInputs":"provenance/packager-build-inputs.json",
      "nativeSelectionRoot":"native-selection","toolRoot":"tool","runtime":"runtime","licenses":"licenses","ruleset":"provenance/target-ruleset.json",
      "routeRegistration":"provenance/route-registration.json","registryPreimage":"provenance/public-registry.preimage.json","entry":"bin/gg-h5-packager.exe",
      "cookerEntry":"tools/wav-cooker.exe","compileProfileRegistry":"provenance/webaudio-compile-profile.json"});
    let target = slot.join(case);
    fs::create_dir_all(&target).unwrap();
    for (name, data) in files {
        let path = target.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fs::write(
        target.join("h5-native-export-installation.json"),
        io::canonical(&projection).unwrap(),
    )
    .unwrap();
    if tamper {
        fs::write(target.join("licenses/gamegen-player.txt"), b"tampered").unwrap();
    }
    if worker.is_some() { return target; }
    let result = webaudio_install::load(slot, &target);
    if !double && !old && !tamper {
        assert!(
            result.is_ok(),
            "valid synthetic installation: {:?}",
            result.err()
        );
    } else {
        let expected = if double {
            "WEBAUDIO_COMPILE_PROFILE_MISMATCH"
        } else if old {
            "INVALID_WEBAUDIO_INSTALLATION"
        } else {
            "INSTALLATION_FILE_DIGEST_MISMATCH"
        };
        assert!(
            matches!(result, Err(ref error) if error == expected),
            "unexpected rejection for {case}"
        );
    }
    target
}

#[test]
#[ignore = "仅显式指定独立构建槽时运行；许可与收据为合成数据"]
fn synthetic_installation_closure_and_rejections() {
    let slot = fs::canonicalize(PathBuf::from(
        std::env::var_os("GG_H5_SYNTHETIC_SLOT_ROOT").expect("缺少隔离构建槽"),
    ))
    .unwrap();
    let running = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
    assert!(running.starts_with(&slot), "测试进程必须位于隔离构建槽");
    let root = slot.join(format!("synthetic-install-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fixture(
        &slot,
        root.file_name().unwrap().to_str().unwrap(),
        false,
        false,
        false,
    );
    fixture(
        &slot,
        &format!("{}-dual", root.file_name().unwrap().to_str().unwrap()),
        true,
        false,
        false,
    );
    fixture(
        &slot,
        &format!("{}-old", root.file_name().unwrap().to_str().unwrap()),
        false,
        true,
        false,
    );
    fixture(
        &slot,
        &format!("{}-tampered", root.file_name().unwrap().to_str().unwrap()),
        false,
        false,
        true,
    );
}

fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let dest = target.join(entry.file_name());
        if path.is_dir() { copy_tree(&path, &dest); } else { fs::copy(path, dest).unwrap(); }
    }
}

// 回执与许可故意合成；只验证私有 worker 数据边界，不形成正式发行证明。
fn worker_case(base: &Path, job: &str, attempt: &str, binary: &Path, actual: &Path, bad: bool) {
    let slot = base.join("h5-work").join(job).join(attempt);
    fs::create_dir_all(slot.join("inputs")).unwrap();
    fs::create_dir_all(slot.join("out")).unwrap();
    let install = construct_installation(&slot, "inputs/installation", false, false, false, Some(binary));
    let projection_raw = bytes(install.join("h5-native-export-installation.json"));
    let binding_raw = bytes(install.join("provenance/h5-build-binding.json"));
    let binding = io::parse(&binding_raw).unwrap();
    let registry = io::parse(&bytes(install.join("provenance/webaudio-compile-profile.json"))).unwrap();
    let row = &registry["rows"][0];
    let artifact_id = actual.file_name().unwrap().to_str().unwrap();
    let target = slot.join("inputs").join(artifact_id);
    copy_tree(actual, &target);
    let manifest_raw = bytes(target.join("manifest.json"));
    let manifest = io::parse(&manifest_raw).unwrap();
    let result_raw = bytes(target.join("source-result.json"));
    let result = io::parse(&result_raw).unwrap();
    let mut source = result.clone();
    source["format"] = json!("gg-h5-webaudio-source-input/1");
    source["assets"] = json!(result["assets"].as_array().unwrap().iter().map(|entry|entry["source"].clone()).collect::<Vec<_>>());
    let source_hash=io::digest(&io::canonical(&source).unwrap());
    let manifest_hash=io::digest(&manifest_raw);
    let total=manifest["blocks"].as_array().unwrap().iter().map(|block|block["bytes"].as_str().unwrap().parse::<u64>().unwrap()).sum::<u64>() + manifest_raw.len() as u64;
    let reference=json!({"artifactId":artifact_id,"kind":"runtime_bundle","manifestHash":manifest_hash,"contentHash":manifest_hash,"bytes":total.to_string()});
    let options=json!({"targetProfileId":"h5-v1","buildType":"debug","targetRulesetHash":RULESET,
        "includeSourceMaps":false,"signingCredentialRef":null,"exportConfigDocumentId":source["exportConfigDocumentId"]});
    let plan_id="00000000-0000-4000-8000-000000000031";
    let prepare_id="00000000-0000-4000-8000-000000000032";
    let execute_id="00000000-0000-4000-8000-000000000033";
    let projection_hash=io::digest(&projection_raw); let binding_hash=io::digest(&binding_raw);
    let plan=json!({"planVersion":2,"route":"gg-h5-graph1-webaudio-pcm.dev.1","planId":plan_id,"snapshot":source["snapshot"],
        "options":options,"sourceClosureHash":source_hash,"installationProjectionHash":projection_hash,"buildBindingHash":binding_hash,"diagnostics":[]});
    let plan_hash=io::digest(&io::canonical(&plan).unwrap());
    let prepare=io::canonical(&json!({"protocolVersion":"1.0","requestId":prepare_id,"ok":true,"data":{
        "planId":plan_id,"planHash":plan_hash,"snapshot":source["snapshot"],"options":options,"sourceClosure":source,
        "sourceClosureHash":source_hash,"compilerBuild":binding["compilerBuild"],"diagnostics":[]}})).unwrap();
    let result_hash=io::digest(&result_raw);
    let execute=io::canonical(&json!({"protocolVersion":"1.0","requestId":execute_id,"ok":true,"data":{
        "artifact":reference,"diagnostics":[],"sourceResultHash":result_hash}})).unwrap();
    let hashes=|purpose:&str| manifest["blocks"].as_array().unwrap().iter().filter(|block|block["purpose"]==purpose)
        .map(|block|block["hash"].as_str().unwrap().to_owned()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let proof=json!({"schema":"gg-h5-webaudio-installed-compile-proof/1","jobId":job,"attemptId":attempt,
        "prepareRequestId":prepare_id,"executeRequestId":execute_id,"prepareReplyHash":io::digest(&prepare),
        "executeReplyHash":if bad { format!("sha256:{}", "0".repeat(64)) } else {io::digest(&execute)},
        "planId":plan_id,"planHash":plan_hash,"artifact":reference,"sourceClosureHash":source_hash,"sourceResultHash":result_hash,
        "installationProjectionHash":projection_hash,"buildBindingHash":binding_hash,"compilerBuild":binding["compilerBuild"],
        "artifactDllSha256":binding["compilerModule"]["sha256"],"cookerBuild":binding["cookerModule"]["sha256"],
        "profileHash":row["runtimeProfileHash"],"irHashes":hashes("graph_ir"),"runtimePairDescriptorHash":binding["runtimePairDescriptorHash"],"pcmBlockHashes":hashes("audio_pcm")});
    let proof_path=slot.join("inputs/proof.json"); let prepare_path=slot.join("inputs/prepare.json"); let execute_path=slot.join("inputs/execute.json");
    fs::write(&proof_path,io::canonical(&proof).unwrap()).unwrap(); fs::write(&prepare_path,prepare).unwrap(); fs::write(&execute_path,execute).unwrap();
    let output=slot.join("out/site"); let exe=install.join("bin/gg-h5-packager.exe");
    let child=std::process::Command::new(&exe).env("GG_H5_PRIVATE_WORKER_SLOT", &slot)
        .arg("--pack-h5-webaudio-v1").arg("--installation").arg(&install).arg("--artifact").arg(&target)
        .arg("--compile-proof").arg(&proof_path).arg("--prepare-reply").arg(&prepare_path)
        .arg("--execute-reply").arg(&execute_path).arg("--output").arg(&output).output().unwrap();
    if bad { assert!(!child.status.success() && !output.exists(),"tampered proof published a site"); return; }
    assert!(child.status.success(),"synthetic worker failed: {}",String::from_utf8_lossy(&child.stderr));
    let config=io::parse(&bytes(output.join("game-config.json"))).unwrap();
    assert_eq!(config["schema"],"gg-h5-webaudio-development-config/1");
    assert_eq!(config["blocks"].as_array().unwrap().len(),3);
    for block in config["blocks"].as_array().unwrap() {assert!(output.join(block["path"].as_str().unwrap()).is_file());}
    let index=io::parse(&bytes(output.join("file-manifest.json"))).unwrap();
    for entry in index["files"].as_array().unwrap() {
        let name=entry["path"].as_str().unwrap();
        assert!(!["proof", "ready", "source-result", "prepare-reply", "execute-reply", "build-binding"].iter().any(|private|name.contains(private)),"private file in site: {name}");
    }
}

#[test]
#[ignore = "合成许可与合成回执的完整 worker 自测，不是发行证明"]
fn synthetic_worker_success_and_tampered_proof() {
    let base=fs::canonicalize(std::env::var_os("GG_H5_SYNTHETIC_SLOT_ROOT").unwrap()).unwrap();
    let binary=PathBuf::from(std::env::var_os("GG_H5_PACKAGER_EXE").unwrap());
    let actual=PathBuf::from(std::env::var_os("GG_H5_ABI_ARTIFACT").unwrap());
    let job=format!("00000000-0000-4000-8000-{:012x}",std::process::id());
    worker_case(&base,&job,"00000000-0000-4000-8000-000000000041",&binary,&actual,false);
    worker_case(&base,&job,"00000000-0000-4000-8000-000000000042",&binary,&actual,true);
}
