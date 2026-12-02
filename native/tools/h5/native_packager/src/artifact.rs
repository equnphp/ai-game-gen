//! 读取真实 ggh5 输出与同次 prepare/execute 回执。

use crate::{
    CATALOG, MIB, PAIR, PROFILE, PROFILE_HASH, PUBLIC_E, RULESET, Result, array, hash_text, io,
    keys, require, text, uuid,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(crate) struct Artifact {
    pub(crate) files: io::Files,
    pub(crate) bundle: Value,
    pub(crate) reference: Value,
    pub(crate) block_hashes: BTreeSet<String>,
}

pub(crate) fn load(slot: &Path, root: &Path, compiler: &str) -> Result<Artifact> {
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("INVALID_ARTIFACT_ID")?;
    require(uuid(name), "INVALID_ARTIFACT_ID")?;
    let manifest = io::read(slot, &root.join("manifest.json"), 8 * MIB)?;
    let ready = io::read(slot, &root.join("ready.json"), 65536)?;
    let manifest_hash = io::digest(&manifest);
    require(
        io::parse(&ready)? == json!({"format":"gg-artifact-ready-1","manifestHash":manifest_hash}),
        "ARTIFACT_NOT_READY",
    )?;
    let bundle = io::parse(&manifest)?;
    require(
        keys(
            &bundle,
            &[
                "bundleFormat",
                "capabilitySet",
                "unitsVersion",
                "compilerBuild",
                "catalogHash",
                "schemaCatalogHash",
                "runtimeProfileId",
                "runtimeProfileHash",
                "fixedStepHz",
                "entrySceneId",
                "scene",
                "inputMaps",
                "graphs",
                "assets",
                "blocks",
            ],
        ) && bundle["bundleFormat"] == "gg-runtime-bundle-1"
            && bundle["capabilitySet"] == "scene2-graph1-first-path-1"
            && bundle["unitsVersion"] == "gg-plane-down-radian-runtime-1"
            && bundle["catalogHash"] == CATALOG
            && bundle["schemaCatalogHash"] == PUBLIC_E
            && bundle["runtimeProfileId"] == PROFILE
            && bundle["runtimeProfileHash"] == PROFILE_HASH
            && bundle["compilerBuild"] == compiler
            && bundle["assets"] == json!([]),
        "UNSUPPORTED_BUNDLE",
    )?;
    require(
        bundle["fixedStepHz"]
            .as_u64()
            .is_some_and(|value| (1..=240).contains(&value))
            && uuid(text(&bundle["entrySceneId"])?)
            && bundle["scene"]["documentId"] == bundle["entrySceneId"]
            && bundle["inputMaps"].is_object(),
        "INVALID_BUNDLE_SCENE",
    )?;
    let blocks_value = array(&bundle["blocks"])?;
    let graph_value = array(&bundle["graphs"])?;
    require(
        blocks_value.len() <= 2048 && graph_value.len() == blocks_value.len(),
        "INVALID_BUNDLE_BLOCK_COUNT",
    )?;
    let mut blocks = BTreeMap::new();
    let mut total = 0;
    for block in blocks_value {
        let sha = hash_text(&block["hash"])?;
        let len = text(&block["bytes"])?;
        let bytes = len.parse::<u64>().map_err(|_| "INVALID_IR_LENGTH")?;
        require(
            keys(block, &["hash", "bytes", "mediaType", "purpose"])
                && block["purpose"] == "graph_ir"
                && block["mediaType"] == "application/vnd.gamegen.ir+json"
                && (1..=MIB).contains(&bytes)
                && bytes.to_string() == len
                && blocks.insert(sha, bytes).is_none(),
            "INVALID_IR_BLOCK",
        )?;
        total += bytes;
    }
    require(total <= 64 * MIB, "IR_BUDGET")?;
    let mut graph_by_hash = BTreeMap::new();
    let mut graph_ids = BTreeSet::new();
    for graph in graph_value {
        let sha = hash_text(&graph["graphIRHash"])?;
        let id = text(&graph["documentId"])?;
        hash_text(&graph["irExecutionHash"])?;
        require(
            keys(
                graph,
                &[
                    "documentId",
                    "sourceVersion",
                    "graphIRHash",
                    "irExecutionHash",
                ],
            ) && uuid(id)
                && uuid(text(&graph["sourceVersion"])?)
                && graph_ids.insert(id)
                && blocks.contains_key(sha)
                && graph_by_hash.insert(sha, graph).is_none(),
            "INVALID_GRAPH_IR_BINDING",
        )?;
    }
    let (disk_files, disk_dirs) = io::tree(slot, root)?;
    let expected: BTreeSet<_> = ["manifest.json".into(), "ready.json".into()]
        .into_iter()
        .chain(blocks.keys().map(|sha| format!("blocks/{}", &sha[7..])))
        .collect();
    require(
        disk_files == expected && disk_dirs == BTreeSet::from(["blocks".into()]),
        "ARTIFACT_BLOCK_FILES_MISMATCH",
    )?;

    let reference = json!({"artifactId":name,"kind":"runtime_bundle","manifestHash":manifest_hash,"contentHash":manifest_hash,
        "bytes":(manifest.len() as u64 + total).to_string()});
    let mut files = io::Files::from([
        ("data/runtime-bundle.json".into(), manifest),
        ("data/compile-ready.json".into(), ready),
    ]);
    for (sha, len) in &blocks {
        let hex = &sha[7..];
        let raw = io::read(slot, &root.join("blocks").join(hex), *len)?;
        require(
            raw.len() as u64 == *len && io::digest(&raw) == *sha,
            "IR_BLOCK_DIGEST_MISMATCH",
        )?;
        let ir = io::parse(&raw)?;
        let graph = graph_by_hash[sha];
        require(
            ir["irVersion"] == 1
                && ir["irRevision"] == 2
                && ir["compilerBuild"] == compiler
                && ir["catalogHash"] == CATALOG
                && ir["runtimeProfile"] == PROFILE
                && ir["documentId"] == graph["documentId"]
                && ir["sourceVersion"] == graph["sourceVersion"],
            "IR_IDENTITY_MISMATCH",
        )?;
        files.insert(format!("data/blocks/{hex}.bin"), raw);
    }
    let block_hashes = blocks.keys().map(|sha| (*sha).to_owned()).collect();
    Ok(Artifact {
        files,
        bundle,
        reference,
        block_hashes,
    })
}

pub(crate) fn partitions(
    artifact: &Artifact,
    prepare_raw: &[u8],
    execute_raw: &[u8],
    pkg_hash: &str,
) -> Result<Value> {
    let prepare = io::parse(prepare_raw)?;
    let execute = io::parse(execute_raw)?;
    for reply in [&prepare, &execute] {
        require(
            keys(reply, &["data", "ok", "protocolVersion", "requestId"])
                && reply["ok"] == true
                && reply["protocolVersion"] == "1.0"
                && uuid(text(&reply["requestId"])?)
                && reply["data"]["diagnostics"] == json!([]),
            "INVALID_ABI_REPLY",
        )?;
    }
    require(
        execute["data"]["artifact"] == artifact.reference
            && prepare["requestId"] != execute["requestId"],
        "EXECUTE_ARTIFACT_MISMATCH",
    )?;
    let prepared = &prepare["data"];
    let bundle = &artifact.bundle;
    let (snapshot, source, options) = (
        &prepared["snapshot"],
        &prepared["sourceClosure"],
        &prepared["options"],
    );
    hash_text(&snapshot["manifestHash"])?;
    require(
        keys(
            snapshot,
            &[
                "branchId",
                "headRevision",
                "manifestHash",
                "projectId",
                "schemaCatalogHash",
                "snapshotId",
            ],
        ) && ["branchId", "projectId", "snapshotId"]
            .into_iter()
            .all(|key| snapshot[key].as_str().is_some_and(uuid))
            && snapshot == &source["snapshot"]
            && snapshot["schemaCatalogHash"] == bundle["schemaCatalogHash"]
            && source["format"] == "gg-h5-fixed-source/1"
            && source["entrySceneId"] == bundle["entrySceneId"]
            && source["assets"] == json!([])
            && prepared["compilerBuild"] == bundle["compilerBuild"]
            && prepared["sourceClosureHash"] == io::digest(&io::canonical(source)?),
        "SOURCE_CLOSURE_MISMATCH",
    )?;
    let config_id = text(&source["exportConfigDocumentId"])?;
    require(
        uuid(config_id)
            && *options
                == json!({"exportConfigDocumentId":config_id,"buildType":"debug","includeSourceMaps":false,
        "signingCredentialRef":null,"targetProfileId":"h5-v1","targetRulesetHash":RULESET}),
        "OPTIONS_MISMATCH",
    )?;
    let mut documents = BTreeMap::new();
    for document in array(&source["documents"])? {
        let id = text(&document["documentId"])?;
        hash_text(&document["contentHash"])?;
        require(
            uuid(id)
                && uuid(text(&document["versionId"])?)
                && documents.insert(id, document).is_none(),
            "SOURCE_DOCUMENT_MISMATCH",
        )?;
    }
    let config = documents.get(config_id).ok_or("MISSING_EXPORT_CONFIG")?;
    require(
        config["kind"] == "project.export"
            && config["schemaVersion"] == 2
            && config["roles"] == json!(["export_config"]),
        "INVALID_EXPORT_CONFIG",
    )?;
    for graph in array(&bundle["graphs"])? {
        let document = documents
            .get(text(&graph["documentId"])?)
            .ok_or("GRAPH_SOURCE_MISSING")?;
        require(
            document["kind"] == "graph"
                && document["schemaVersion"] == 1
                && document["versionId"] == graph["sourceVersion"],
            "GRAPH_SOURCE_MISMATCH",
        )?;
    }
    let lowering = json!({"entrySceneId":bundle["entrySceneId"],"compilerBuild":bundle["compilerBuild"],"catalogHash":bundle["catalogHash"],
        "runtimeProfileId":bundle["runtimeProfileId"],"runtimeProfileHash":bundle["runtimeProfileHash"]});
    let plan = json!({"planVersion":1,"route":"gg-h5-graph1-source-2a.dev.1","planId":prepared["planId"],"snapshot":snapshot,
        "options":options,"lowering":lowering,"diagnostics":[],"sourceClosureHash":prepared["sourceClosureHash"]});
    require(
        uuid(text(&prepared["planId"])?)
            && prepared["planHash"] == io::digest(&io::canonical(&plan)?),
        "PREPARE_PLAN_MISMATCH",
    )?;
    Ok(
        json!({"snapshot.schemaCatalogHash":snapshot["schemaCatalogHash"],"manifestHash":snapshot["manifestHash"],
        "exportConfigVersion":config["versionId"],"sourceClosureHash":prepared["sourceClosureHash"],"compilerBuild":bundle["compilerBuild"],
        "packagerBuildHash":pkg_hash,"runtimePairHash":PAIR,"targetRulesetHash":RULESET,"resolvedOptionsHash":io::digest(&io::canonical(options)?),
        "resolvedOptions":options,"artifactManifestHash":artifact.reference["manifestHash"],"planHash":prepared["planHash"],
        "prepareReplySha256":io::digest(prepare_raw),"executeReplySha256":io::digest(execute_raw)}),
    )
}
