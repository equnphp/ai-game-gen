//! Windows x64 H5 展站 worker。宿主在零 capability LPAC 中启动并负责最终提交。

mod artifact;
mod installation;
mod io;
mod png_candidate;
mod webaudio;
#[allow(dead_code)]
mod webaudio_evidence;
#[allow(dead_code)]
mod webaudio_install;
#[cfg(test)]
mod webaudio_install_tests;
#[allow(dead_code)]
mod webaudio_site;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

const MIB: u64 = 1024 * 1024;
const PROFILE: &str = "gg-wasm32-scalar-js-eh-2a";
const PROFILE_HASH: &str =
    "sha256:4278b4dffdeeef7f3065478b080386563d0da5392fa09d55f9f9da1f40a14f16";
const RUNTIME_BUILD: &str = "gg-game-abi1.1-4278b4dffdeeef7f";
const PAIR: &str = "sha256:cc429578f1c568bdfcf32b90d8a6e588a70be922780488cbceab3ec04b603471";
const INVENTORY: &str = "sha256:7ca6153a9c2ab812ba42f63e40963bfea6ea53336e6082855c552ac4f76f3d0c";
const RULESET: &str = "sha256:3fa6272466d4624013a8f24cb57f9ebd815a5ecddd379bd8a624e1c6282f81f5";
const ROUTE: &str = "sha256:bada6b6234e71e44da2fc83db78ba76fd8c4d3b5997d5bd97610014db6d01a0d";
const CATALOG: &str = "sha256:1ddae6e7ee72d35c22dacfcffbd4313e2be1fc529a74b2f32e9ccc672f8cdf59";
const PUBLIC_E: &str = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
const ENTRY: &str = "bin/gg-h5-packager.exe";
const ACTION: [&str; 14] = [
    ENTRY,
    "--pack-h5-v1",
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
const GLUE_PREFIX: &[u8] = b"(function (root) {\n'use strict';\nconst module = {exports: {}};\n";
const GLUE_SUFFIX: &[u8] = b"\nObject.defineProperty(root, 'GameGenCreateRuntime', {value: module.exports});\n})(globalThis);\n";

fn require(condition: bool, code: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(code.into()) }
}

fn text(value: &Value) -> Result<&str> {
    value.as_str().ok_or_else(|| "INVALID_STRING".into())
}
fn array(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().ok_or_else(|| "INVALID_ARRAY".into())
}
fn keys(value: &Value, expected: &[&str]) -> bool {
    value.as_object().is_some_and(|obj| {
        obj.len() == expected.len() && expected.iter().all(|key| obj.contains_key(*key))
    })
}

fn hash_text(value: &Value) -> Result<&str> {
    let string = text(value)?;
    require(
        string
            .strip_prefix("sha256:")
            .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(hex_digit)),
        "INVALID_DIGEST",
    )?;
    Ok(string)
}

fn hex_digit(unit: u8) -> bool {
    matches!(unit, b'0'..=b'9' | b'a'..=b'f')
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, unit)| match index {
            8 | 13 | 18 | 23 => unit == b'-',
            14 => unit == b'4',
            19 => matches!(unit, b'8' | b'9' | b'a' | b'b'),
            _ => hex_digit(unit),
        })
}

struct Paths {
    slot: PathBuf,
    installation: PathBuf,
    artifact: PathBuf,
    proof: PathBuf,
    prepare: PathBuf,
    execute: PathBuf,
    output: PathBuf,
}

fn arguments(action: &str) -> Result<Paths> {
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    require(
        argv.len() == ACTION.len() - 1
            && argv[0] == action
            && (0..6).all(|index| argv[1 + index * 2] == ACTION[2 + index * 2]),
        "INVALID_PACKAGER_ACTION",
    )?;
    let slot = std::env::var_os("GG_H5_PRIVATE_WORKER_SLOT")
        .map(PathBuf::from)
        .ok_or("MISSING_PRIVATE_WORK_SLOT")?;
    let paths = Paths {
        slot,
        installation: argv[2].clone().into(),
        artifact: argv[4].clone().into(),
        proof: argv[6].clone().into(),
        prepare: argv[8].clone().into(),
        execute: argv[10].clone().into(),
        output: argv[12].clone().into(),
    };
    let inputs = paths.slot.join("inputs");
    require(
        paths.installation == inputs.join("installation")
            && paths.output == paths.slot.join("out/site")
            && [
                &paths.artifact,
                &paths.proof,
                &paths.prepare,
                &paths.execute,
            ]
            .iter()
            .all(|path| path.starts_with(&inputs) && !path.starts_with(&paths.installation)),
        "PATH_OUTSIDE_PRIVATE_ACTION",
    )?;
    Ok(paths)
}

fn pack(paths: &Paths) -> Result<Value> {
    let mut installation = installation::load(&paths.slot, &paths.installation)?;
    let artifact = artifact::load(&paths.slot, &paths.artifact, &installation.compiler_build)?;
    let proof = io::read(&paths.slot, &paths.proof, MIB)?;
    let proof_value = io::parse(&proof)?;
    require(
        keys(
            &proof_value,
            &["artifactDllSha256", "manifestHash", "irHashes"],
        ) && proof_value["artifactDllSha256"] == installation.artifact_sha
            && proof_value["manifestHash"] == artifact.reference["manifestHash"],
        "COMPILE_PROOF_MISMATCH",
    )?;
    let expected_blocks = array(&proof_value["irHashes"])?;
    let proof_ids: std::collections::BTreeSet<_> = expected_blocks
        .iter()
        .map(hash_text)
        .collect::<Result<_>>()?;
    require(
        proof_ids.len() == expected_blocks.len()
            && proof_ids == artifact.block_hashes.iter().map(String::as_str).collect(),
        "COMPILE_PROOF_BLOCKS_MISMATCH",
    )?;
    let prepare = io::read(&paths.slot, &paths.prepare, MIB)?;
    let execute = io::read(&paths.slot, &paths.execute, MIB)?;
    let partitions =
        artifact::partitions(&artifact, &prepare, &execute, &installation.packager_hash)?;
    let mut evidence = installation.evidence;
    evidence["compileProofSha256"] = json!(io::digest(&proof));
    evidence["artifactManifestHash"] = artifact.reference["manifestHash"].clone();

    let files = &mut installation.files;
    files.extend(artifact.files);
    let common = &files["runtime/game-runtime.js"];
    files.insert(
        "runtime/browser-runtime.js".into(),
        [GLUE_PREFIX, common.as_slice(), GLUE_SUFFIX].concat(),
    );
    let wasm = "runtime/game-runtime.wasm";
    let manifest = "data/runtime-bundle.json";
    let blocks: Vec<_> = files
        .iter()
        .filter(|(name, _)| name.starts_with("data/blocks/"))
        .map(|(name, bytes)| io::descriptor("path", name, bytes))
        .collect();
    let config = json!({"schema":"gg-h5-development-config/1", "targetProfileId":"h5-v1", "artifact": artifact.reference,
        "runtime":{"profileId":PROFILE,"profileHash":PROFILE_HASH,"runtimeBuild":RUNTIME_BUILD},
        "wasm":io::descriptor("path", wasm, &files[wasm]), "manifest":io::descriptor("path", manifest, &files[manifest]), "blocks":blocks});
    files.insert("game-config.json".into(), io::canonical(&config)?);
    files.insert(
        "provenance/h5-binding-evidence.json".into(),
        io::canonical(&evidence)?,
    );
    let receipt = json!({"schema":"gg-h5-development-receipt/1","scope":"development_only","targetRulesetHash":RULESET,
        "runtimePairHash":PAIR,"compilerBuild":installation.compiler_build,"packagerBuildHash":installation.packager_hash,
        "packagerBuildInputs":"provenance/packager-build-inputs.json","artifactManifestHash":config["artifact"]["manifestHash"],
        "sourceLicenseVerified":false,"componentInstallationBinding":"development_verified","partitions":partitions,
        "browserVerification":"not_run","runtimeVerification":"not_run","release_permitted":false});
    files.insert("development-receipt.json".into(), io::canonical(&receipt)?);
    io::write_site(&paths.slot, Path::new(&paths.output), files)
}

fn main() {
    let action = std::env::args_os().nth(1);
    let result = if action
        .as_deref()
        .is_some_and(|value| value == "--pack-h5-png-dev")
    {
        png_candidate::run()
    } else if action
        .as_deref()
        .is_some_and(|value| value == "--pack-h5-webaudio-v1")
    {
        arguments("--pack-h5-webaudio-v1").and_then(|paths| webaudio::run(&paths))
    } else {
        arguments(ACTION[1]).and_then(|paths| pack(&paths))
    };
    match result {
        Ok(result) => println!("{result}"),
        Err(code) => {
            eprintln!("H5_NATIVE_PACKAGER: {code}");
            std::process::exit(1);
        }
    }
}
