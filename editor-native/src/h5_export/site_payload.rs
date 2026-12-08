use super::{Result, digest_json, exact, hash_text, slot};
use crate::{
    core_host::parse_bound_json,
    h5_install::{Installation, PUBLIC_E, hash},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const MIB: usize = 1024 * 1024;
const MANIFEST: &str = "data/runtime-bundle.json";
const WASM: &str = "runtime/game-runtime.wasm";

fn invalid() -> String {
    "H5_SITE_INTEGRITY".into()
}

struct Inventory<'a> {
    rows: BTreeMap<&'a str, (u64, &'a str)>,
    seen: BTreeSet<String>,
}

impl<'a> Inventory<'a> {
    fn new(rows: &'a [(String, u64, String)]) -> Result<Self> {
        let map = rows
            .iter()
            .map(|(p, n, h)| (p.as_str(), (*n, h.as_str())))
            .collect::<BTreeMap<_, _>>();
        if map.len() != rows.len() {
            return Err(invalid());
        }
        Ok(Self {
            rows: map,
            seen: BTreeSet::new(),
        })
    }
    fn require(&mut self, path: &str) -> Result<(u64, &'a str)> {
        if !self.seen.insert(path.into()) {
            return Err(invalid());
        }
        self.rows.get(path).copied().ok_or_else(invalid)
    }
    fn bytes(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        let (len, digest) = self.require(path)?;
        if len != bytes.len() as u64 || hash(bytes) != digest {
            return Err(invalid());
        }
        Ok(())
    }
    fn descriptor(&self, path: &str) -> Result<Value> {
        let (n, h) = self.rows.get(path).ok_or_else(invalid)?;
        Ok(json!({"path":path,"bytes":n,"sha256":h}))
    }
}

/// 文件清单自身来自 worker。把它列出的数据与此次 ABI 输出及可信安装逐个交叉核对。
pub(super) fn verify(
    site: &Path,
    installation: &Installation,
    artifact: &Value,
    blocks: &[crate::h5_save::CompiledBlock],
    files: &[(String, u64, String)],
    compile_proof_hash: &str,
) -> Result<()> {
    let mut inventory = Inventory::new(files)?;
    let paths = &installation.projection;
    let inputs = slot::read(&installation.root.join(&paths.packager_build_inputs), MIB)
        .map_err(|_| invalid())?;
    if installation.binding["packagerBuildHash"] != hash(&inputs) {
        return Err(invalid());
    }
    let inputs_json = parse_bound_json(&inputs, MIB).map_err(|_| invalid())?;
    let source_files = inputs_json["sourceFiles"].as_array().ok_or_else(invalid)?;
    let mut runtime_paths = BTreeSet::new();
    for source in source_files {
        let path = source["path"].as_str().ok_or_else(invalid)?;
        let output = match path {
            "tools/h5/index.template.html" => "index.html",
            "artifact/h5/browser-host.template" => "game.js",
            p if p.starts_with("runtime/") || p.starts_with("licenses/") => p,
            "provenance/route-registration.json" | "provenance/target-ruleset.json" => path,
            _ => continue,
        };
        let (n, h) = inventory.require(output)?;
        if source["bytes"] != n || source["sha256"] != h {
            return Err(invalid());
        }
        if output.starts_with("runtime/") {
            runtime_paths.insert(output);
        }
    }
    if runtime_paths
        != BTreeSet::from([
            "runtime/game-runtime.js",
            "runtime/game-runtime.wasm",
            "runtime/game-runtime.pair.json",
            "runtime/runtime-inventory.json",
        ])
    {
        return Err(invalid());
    }
    for path in [
        "index.html",
        "game.js",
        "licenses/notice-index.json",
        "provenance/route-registration.json",
        "provenance/target-ruleset.json",
    ] {
        if !inventory.seen.contains(path) {
            return Err(invalid());
        }
    }
    inventory.bytes("provenance/packager-build-inputs.json", &inputs)?;
    let pair_bytes = slot::read(
        &installation
            .root
            .join(&paths.runtime)
            .join("game-runtime.pair.json"),
        65536,
    )
    .map_err(|_| invalid())?;
    if installation.binding["runtimePairDescriptorHash"] != hash(&pair_bytes) {
        return Err(invalid());
    }
    let pair = parse_bound_json(&pair_bytes, 65536).map_err(|_| invalid())?;
    let runtime = slot::read(
        &installation
            .root
            .join(&paths.runtime)
            .join("game-runtime.js"),
        32 * MIB,
    )
    .map_err(|_| invalid())?;
    let mut browser =
        b"(function (root) {\n'use strict';\nconst module = {exports: {}};\n".to_vec();
    browser.extend(runtime);
    browser.extend(b"\nObject.defineProperty(root, 'GameGenCreateRuntime', {value: module.exports});\n})(globalThis);\n");
    inventory.bytes("runtime/browser-runtime.js", &browser)?;

    let (manifest_bytes, manifest_hash) = inventory.require(MANIFEST)?;
    if artifact["manifestHash"] != manifest_hash
        || artifact["bytes"]
            != (manifest_bytes + blocks.iter().map(|p| p.bytes).sum::<u64>()).to_string()
    {
        return Err(invalid());
    }
    inventory.bytes(
        "data/compile-ready.json",
        &digest_json(&json!({"format":"gg-artifact-ready-1","manifestHash":manifest_hash}))?,
    )?;
    let mut descriptors = Vec::with_capacity(blocks.len());
    for block in blocks {
        let hash = &block.digest;
        let n = &block.bytes;
        let leaf = hash.strip_prefix("sha256:").ok_or_else(invalid)?;
        let path = format!("data/blocks/{leaf}.bin");
        let (size, actual) = inventory.require(&path)?;
        if size != *n || actual != hash {
            return Err(invalid());
        }
        descriptors.push(inventory.descriptor(&path)?);
    }
    let config = json!({"schema":"gg-h5-development-config/1","targetProfileId":"h5-v1","artifact":artifact,
        "runtime":{"profileId":pair["profileId"],"profileHash":pair["profileHash"],"runtimeBuild":pair["runtimeBuild"]},
        "wasm":inventory.descriptor(WASM)?,"manifest":inventory.descriptor(MANIFEST)?,"blocks":descriptors});
    inventory.bytes("game-config.json", &digest_json(&config)?)?;

    inventory.require("provenance/h5-binding-evidence.json")?;
    let evidence = slot::read(&site.join("provenance/h5-binding-evidence.json"), MIB)
        .map_err(|_| invalid())?;
    let evidence = parse_bound_json(&evidence, MIB).map_err(|_| invalid())?;
    if !exact(
        &evidence,
        &[
            "schema",
            "nativeBuildId",
            "nativeBundle",
            "nativeLibraries",
            "compilerVerified",
            "installationSha256",
            "registryPreimageSha256",
            "compileProofSha256",
            "artifactManifestHash",
            "scope",
        ],
    ) || evidence["schema"] != "gg-h5-development-binding-evidence/1"
        || evidence["scope"] != "development_only"
        || evidence["artifactManifestHash"] != manifest_hash
        || evidence["registryPreimageSha256"] != PUBLIC_E
        || evidence["compileProofSha256"] != compile_proof_hash
        || !hash_text(&evidence["installationSha256"])
    {
        return Err(invalid());
    }
    let active = slot::read(
        &installation
            .root
            .join(&paths.native_selection_root)
            .join("active-component.json"),
        65536,
    )
    .map_err(|_| invalid())?;
    let active = parse_bound_json(&active, 65536).map_err(|_| invalid())?;
    let root = active["relativeRoot"].as_str().ok_or_else(invalid)?;
    let component = installation
        .root
        .join(&paths.native_selection_root)
        .join(root);
    let native =
        slot::read(&component.join("native-runtime-bundle.json"), 65536).map_err(|_| invalid())?;
    let bundle = parse_bound_json(&native, 65536).map_err(|_| invalid())?;
    let compiler =
        slot::read(&component.join("compiler-component.json"), MIB).map_err(|_| invalid())?;
    let compiler = parse_bound_json(&compiler, MIB).map_err(|_| invalid())?;
    let verifier =
        slot::read(&component.join("compiler-build-verified.json"), MIB).map_err(|_| invalid())?;
    let libraries = bundle["libraries"].as_array().ok_or_else(invalid)?;
    let mut records = Vec::with_capacity(3);
    for role in ["CORE", "ARTIFACT", "SQLITE"] {
        let row = libraries
            .iter()
            .find(|row| row["id"] == role)
            .ok_or_else(invalid)?;
        records.push(
            json!({"relativeFile":row["relativeFile"],"bytes":row["bytes"],"sha256":row["sha256"]}),
        );
    }
    if evidence["installationSha256"] != active["installation"]["sha256"]
        || evidence["nativeBuildId"] != bundle["buildId"]
        || evidence["nativeBundle"] != compiler["nativeBundle"]
        || evidence["nativeLibraries"] != json!(records)
        || evidence["compilerVerified"]
            != json!({"relativeFile":"compiler-build-verified.json",
            "bytes":verifier.len().to_string(),"sha256":hash(&verifier)})
    {
        return Err(invalid());
    }

    // 这三份已由独立 receipt verifier 按原字节与冻结分区核验。
    for path in [
        "file-manifest.json",
        "development-receipt.json",
        "provenance/h5-build-binding.json",
    ] {
        inventory.require(path)?;
    }
    if inventory.rows.len() != inventory.seen.len() {
        return Err(invalid());
    }
    Ok(())
}
