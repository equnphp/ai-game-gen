//! WebAudio 固定工作槽入口：私有材料核对完成后才允许发布站点。
use crate::{
    MIB, Paths, Result, io, require, text, webaudio_evidence, webaudio_install, webaudio_site,
};
use serde_json::Value;
use std::path::Path;

const RULESET: &str = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
const LAYOUT: &str = "gg-h5-static-graph1-webaudio-pcm-dev/1";

pub(crate) fn run(paths: &Paths) -> Result<Value> {
    let bound = webaudio_install::load(&paths.slot, &paths.installation)?;
    // 宿主工作槽层级为 h5-work/<job>/<attempt>；不得从待验证 proof 自取任务身份。
    let attempt = paths
        .slot
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("WEBAUDIO_SLOT_IDENTITY")?;
    let job = paths
        .slot
        .parent()
        .and_then(Path::file_name)
        .and_then(|v| v.to_str())
        .ok_or("WEBAUDIO_SLOT_IDENTITY")?;
    let artifact =
        webaudio_evidence::read_artifact(&paths.slot, &paths.artifact, &bound.profile_hash)?;
    let proof = io::read(&paths.slot, &paths.proof, MIB)?;
    let prepare = io::read(&paths.slot, &paths.prepare, 8 * MIB)?;
    let execute = io::read(&paths.slot, &paths.execute, 8 * MIB)?;
    let identity = webaudio_evidence::VerifiedIdentity {
        job,
        attempt,
        projection_hash: &bound.projection_hash,
        binding_hash: &bound.binding_hash,
        compiler_build: &bound.compiler,
        artifact_dll_sha256: &bound.artifact_sha,
        cooker_build: &bound.cooker_build,
        profile_hash: &bound.profile_hash,
        runtime_pair_hash: &bound.pair_hash,
    };
    webaudio_evidence::verify_receipts(&proof, &prepare, &execute, &artifact, &identity)?;
    let file = |name: &str| {
        bound
            .files
            .get(name)
            .cloned()
            .ok_or_else(|| "INSTALLATION_REQUIRED_FILE_MISSING".to_owned())
    };
    let licenses = bound
        .files
        .iter()
        .filter(|(name, _)| name.starts_with("licenses/"))
        .map(|(name, bytes)| (name.clone(), bytes.clone()))
        .collect();
    let materials = webaudio_site::Materials {
        index: file("tool/artifact/h5/webaudio-host.template/index.template.html")?,
        factory: file("runtime/game-runtime.js")?,
        adapter: file("tool/game/webaudio-host/webaudio-host.core.js")?,
        bootstrap: file("tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js")?,
        wasm: file("runtime/game-runtime.wasm")?,
        licenses,
        route: file("provenance/route-registration.json")?,
        ruleset: file("provenance/target-ruleset.json")?,
        pair: file("runtime/game-runtime.pair.json")?,
    };
    let output = webaudio_site::compose(
        materials,
        artifact.reference,
        &artifact.bundle,
        artifact.payload,
        &bound.profile_hash,
        &bound.runtime_build,
    )?;
    // 构建期依赖由受控构建核实；本进程只核固定收据和安装内实物。
    require(
        text(&bound.projection["schema"])? == "gg-h5-native-export-installation/5"
            && text(&bound.binding["schema"])? == "gg-h5-build-binding/3",
        "INVALID_WEBAUDIO_INSTALLATION",
    )?;
    io::write_site_bound(&paths.slot, &paths.output, &output, RULESET, LAYOUT)
}
