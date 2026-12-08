//! 校验 prepare 来源与 execute 来源结果的关系；调用者仍须验证固定安装和全部块。
use crate::{Result, array, hash_text, io, keys, require, text, uuid};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn decimal(value: &Value) -> Result<u64> {
    let raw = text(value)?;
    let number = raw.parse::<u64>().map_err(|_| "WEBAUDIO_INVALID_LENGTH")?;
    require(
        number > 0 && number.to_string() == raw,
        "WEBAUDIO_INVALID_LENGTH",
    )?;
    Ok(number)
}

fn add_resident_bytes(current: u64, next: u64) -> Result<u64> {
    let total = current.checked_add(next).ok_or("WEBAUDIO_PCM_BUDGET")?;
    require(total <= 64 * crate::MIB, "WEBAUDIO_PCM_BUDGET")?;
    Ok(total)
}

pub(crate) struct ArtifactEvidence {
    pub payload: io::Files,
    pub bundle: Value,
    pub source_result: Vec<u8>,
    pub reference: Value,
}

// 这些值必须由宿主已核实的同一任务及安装代次提供，不能从 proof 自身反推信任。
pub(crate) struct VerifiedIdentity<'a> {
    pub job: &'a str,
    pub attempt: &'a str,
    pub projection_hash: &'a str,
    pub binding_hash: &'a str,
    pub compiler_build: &'a str,
    pub artifact_dll_sha256: &'a str,
    pub cooker_build: &'a str,
    pub profile_hash: &'a str,
    pub runtime_pair_hash: &'a str,
}

pub(crate) fn verify_receipts(
    proof_bytes: &[u8],
    prepare_bytes: &[u8],
    execute_bytes: &[u8],
    artifact: &ArtifactEvidence,
    identity: &VerifiedIdentity<'_>,
) -> Result<()> {
    let proof = io::parse(proof_bytes)?;
    require(
        keys(
            &proof,
            &[
                "schema",
                "jobId",
                "attemptId",
                "prepareRequestId",
                "executeRequestId",
                "prepareReplyHash",
                "executeReplyHash",
                "planId",
                "planHash",
                "artifact",
                "sourceClosureHash",
                "sourceResultHash",
                "installationProjectionHash",
                "buildBindingHash",
                "compilerBuild",
                "artifactDllSha256",
                "cookerBuild",
                "profileHash",
                "irHashes",
                "runtimePairDescriptorHash",
                "pcmBlockHashes",
            ],
        ) && proof["schema"] == "gg-h5-webaudio-installed-compile-proof/1"
            && io::canonical(&proof)? == proof_bytes,
        "WEBAUDIO_COMPILE_PROOF",
    )?;
    require(
        uuid(identity.job)
            && uuid(identity.attempt)
            && proof["jobId"] == identity.job
            && proof["attemptId"] == identity.attempt,
        "WEBAUDIO_JOB_IDENTITY",
    )?;
    for digest in [
        identity.projection_hash,
        identity.binding_hash,
        identity.artifact_dll_sha256,
        identity.cooker_build,
        identity.profile_hash,
        identity.runtime_pair_hash,
    ] {
        hash_text(&json!(digest))?;
    }
    require(
        proof["installationProjectionHash"] == identity.projection_hash
            && proof["buildBindingHash"] == identity.binding_hash
            && proof["compilerBuild"] == identity.compiler_build
            && proof["artifactDllSha256"] == identity.artifact_dll_sha256
            && proof["cookerBuild"] == identity.cooker_build
            && proof["profileHash"] == identity.profile_hash
            && proof["runtimePairDescriptorHash"] == identity.runtime_pair_hash
            && artifact.bundle["compilerBuild"] == identity.compiler_build
            && artifact.bundle["runtimeProfileHash"] == identity.profile_hash,
        "WEBAUDIO_INSTALLATION_IDENTITY",
    )?;
    let prepare = io::parse(prepare_bytes)?;
    let execute = io::parse(execute_bytes)?;
    for reply in [&prepare, &execute] {
        require(
            keys(reply, &["data", "ok", "protocolVersion", "requestId"])
                && reply["ok"] == true
                && reply["protocolVersion"] == "1.0"
                && uuid(text(&reply["requestId"])?),
            "WEBAUDIO_ABI_REPLY",
        )?;
    }
    require(
        prepare["requestId"] != execute["requestId"]
            && proof["prepareRequestId"] == prepare["requestId"]
            && proof["executeRequestId"] == execute["requestId"]
            && proof["prepareReplyHash"] == io::digest(prepare_bytes)
            && proof["executeReplyHash"] == io::digest(execute_bytes),
        "WEBAUDIO_ABI_REPLY",
    )?;
    let p = &prepare["data"];
    let e = &execute["data"];
    require(
        keys(
            p,
            &[
                "planId",
                "planHash",
                "snapshot",
                "options",
                "sourceClosure",
                "sourceClosureHash",
                "compilerBuild",
                "diagnostics",
            ],
        ) && keys(e, &["artifact", "diagnostics", "sourceResultHash"])
            && p["diagnostics"] == json!([])
            && e["diagnostics"] == json!([])
            && uuid(text(&p["planId"])?)
            && p["compilerBuild"] == identity.compiler_build
            && p["snapshot"] == p["sourceClosure"]["snapshot"]
            && p["sourceClosure"]["entrySceneId"] == artifact.bundle["entrySceneId"]
            && p["sourceClosureHash"] == io::digest(&io::canonical(&p["sourceClosure"])?),
        "WEBAUDIO_PREPARE",
    )?;
    let options = &p["options"];
    require(
        *options
            == json!({"targetProfileId":"h5-v1", "buildType":"debug", "targetRulesetHash":"sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074",
        "includeSourceMaps":false, "signingCredentialRef":null, "exportConfigDocumentId":p["sourceClosure"]["exportConfigDocumentId"]}),
        "WEBAUDIO_OPTIONS",
    )?;
    let plan = json!({"planVersion":2, "route":"gg-h5-graph1-webaudio-pcm.dev.1", "planId":p["planId"], "snapshot":p["snapshot"],
        "options":options, "sourceClosureHash":p["sourceClosureHash"], "installationProjectionHash":identity.projection_hash,
        "buildBindingHash":identity.binding_hash, "diagnostics":p["diagnostics"]});
    require(
        p["planHash"] == io::digest(&io::canonical(&plan)?)
            && proof["planId"] == p["planId"]
            && proof["planHash"] == p["planHash"]
            && proof["sourceClosureHash"] == p["sourceClosureHash"]
            && e["artifact"] == artifact.reference
            && proof["artifact"] == artifact.reference
            && e["sourceResultHash"] == io::digest(&artifact.source_result)
            && proof["sourceResultHash"] == e["sourceResultHash"],
        "WEBAUDIO_PROOF_BINDING",
    )?;
    let source_result = verify_source_projection(&p["sourceClosure"], &artifact.source_result)?;
    verify_audio_closure(artifact, &source_result)?;
    verify_graph_closure(artifact, &p["sourceClosure"], identity.compiler_build)?;
    for (purpose, field) in [("graph_ir", "irHashes"), ("audio_pcm", "pcmBlockHashes")] {
        let mut hashes = BTreeSet::new();
        for row in array(&artifact.bundle["blocks"])? {
            if row["purpose"] == purpose {
                hashes.insert(hash_text(&row["hash"])?.to_owned());
            }
        }
        require(
            proof[field] == json!(hashes.into_iter().collect::<Vec<_>>()),
            "WEBAUDIO_PROOF_BLOCKS",
        )?;
    }
    Ok(())
}

fn verify_graph_closure(artifact: &ArtifactEvidence, source: &Value, compiler: &str) -> Result<()> {
    let mut documents = BTreeMap::new();
    for row in array(&source["documents"])? {
        documents.insert(text(&row["documentId"])?, row);
    }
    for (field, kind, role) in [
        ("settingsId", "project.settings", "settings"),
        ("exportConfigDocumentId", "project.export", "export_config"),
        ("entrySceneId", "scene", "entry_scene"),
    ] {
        let doc = documents
            .get(text(&source[field])?)
            .ok_or("WEBAUDIO_SOURCE_DOCUMENT")?;
        require(
            doc["kind"] == kind
                && doc["schemaVersion"] == 2
                && array(&doc["roles"])?.iter().any(|value| value == role),
            "WEBAUDIO_SOURCE_DOCUMENT",
        )?;
    }
    let mut blocks = BTreeSet::new();
    for row in array(&artifact.bundle["blocks"])? {
        if row["purpose"] == "graph_ir" {
            blocks.insert(hash_text(&row["hash"])?.to_owned());
        }
    }
    let mut used = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut audio_play = false;
    for graph in array(&artifact.bundle["graphs"])? {
        let id = text(&graph["documentId"])?;
        let sha = hash_text(&graph["graphIRHash"])?;
        let doc = documents.get(id).ok_or("WEBAUDIO_GRAPH_SOURCE")?;
        require(
            uuid(id)
                && ids.insert(id)
                && blocks.contains(sha)
                && used.insert(sha.to_owned())
                && doc["kind"] == "graph"
                && doc["schemaVersion"] == 1
                && doc["versionId"] == graph["sourceVersion"]
                && graph["irVersion"] == 1
                && graph["irRevision"] == 2
                && graph["sourceSchemaVersion"] == 1,
            "WEBAUDIO_GRAPH_SOURCE",
        )?;
        require(
            array(&doc["roles"])?
                .iter()
                .any(|role| role == "behavior_graph"),
            "WEBAUDIO_GRAPH_SOURCE",
        )?;
        let data = artifact
            .payload
            .get(&format!("data/blocks/{}.bin", &sha[7..]))
            .ok_or("WEBAUDIO_GRAPH_SOURCE")?;
        let mut ir = io::parse(data)?;
        require(
            ir["documentId"] == id
                && ir["sourceVersion"] == graph["sourceVersion"]
                && ir["irVersion"] == 1
                && ir["irRevision"] == 2
                && ir["compilerBuild"] == compiler
                && ir["catalogHash"] == crate::CATALOG
                && ir["runtimeProfile"] == "gg-wasm32-graph1-webaudio-pcm-dev-1",
            "WEBAUDIO_GRAPH_SOURCE",
        )?;
        for instruction in array(&ir["code"])? {
            if instruction["op"] == "AUDIO_PLAY" {
                audio_play = true;
            }
        }
        let object = ir.as_object_mut().ok_or("WEBAUDIO_GRAPH_SOURCE")?;
        require(
            object.remove("sourceMap").is_some()
                && object.remove("sourceVersion").is_some()
                && graph["irExecutionHash"] == io::digest(&io::canonical(&ir)?),
            "WEBAUDIO_GRAPH_HASH",
        )?;
    }
    let source_graphs: BTreeSet<_> = documents
        .iter()
        .filter(|(_, row)| {
            row["roles"]
                .as_array()
                .is_some_and(|roles| roles.iter().any(|role| role == "behavior_graph"))
        })
        .map(|(id, _)| *id)
        .collect();
    require(
        used == blocks && ids == source_graphs,
        "WEBAUDIO_UNUSED_GRAPH_BLOCK",
    )?;
    let input_maps = artifact.bundle["inputMaps"]
        .as_object()
        .ok_or("WEBAUDIO_INPUT_MAP")?;
    let input_ids: BTreeSet<_> = input_maps.keys().map(String::as_str).collect();
    let source_inputs: BTreeSet<_> = documents
        .iter()
        .filter(|(_, row)| {
            row["roles"]
                .as_array()
                .is_some_and(|roles| roles.iter().any(|role| role == "input_map"))
        })
        .map(|(id, _)| *id)
        .collect();
    require(input_ids == source_inputs, "WEBAUDIO_INPUT_MAP")?;
    for id in &input_ids {
        let row = documents.get(id).ok_or("WEBAUDIO_INPUT_MAP")?;
        require(
            row["kind"] == "input.map" && row["schemaVersion"] == 1,
            "WEBAUDIO_INPUT_MAP",
        )?;
    }
    let mut scene_graphs = BTreeSet::new();
    let mut scene_inputs = BTreeSet::new();
    let entities = artifact.bundle["scene"]["entities"]
        .as_object()
        .ok_or("WEBAUDIO_GRAPH_SOURCE")?;
    for entity in entities.values() {
        for component in entity["components"]
            .as_object()
            .ok_or("WEBAUDIO_GRAPH_SOURCE")?
            .values()
        {
            if component["type"] == "graph.behavior" && component["enabled"] == true {
                let id = text(&component["data"]["graphId"])?;
                let graph = array(&artifact.bundle["graphs"])?
                    .iter()
                    .find(|row| row["documentId"] == id)
                    .ok_or("WEBAUDIO_GRAPH_SOURCE")?;
                require(
                    component["data"]["graphIRHash"] == graph["graphIRHash"],
                    "WEBAUDIO_GRAPH_SOURCE",
                )?;
                scene_graphs.insert(id);
            }
            if component["type"] == "input.controller" {
                let id = text(&component["data"]["map"]["id"])?;
                require(
                    component["data"]["map"]["kind"] == "document"
                        && component["data"]["map"]["type"] == "input.map",
                    "WEBAUDIO_INPUT_MAP",
                )?;
                scene_inputs.insert(id);
            }
        }
    }
    require(
        scene_graphs == ids && scene_inputs == input_ids,
        "WEBAUDIO_GRAPH_SOURCE",
    )?;
    let mut capabilities = BTreeSet::from(["audio.io.v1", "host.io.1.1"]);
    if !ids.is_empty() {
        capabilities.insert("graph1.base.v1");
    }
    if audio_play {
        capabilities.insert("audio.source.play.v1");
    }
    require(
        artifact.bundle["requiredCapabilities"]
            == json!(capabilities.into_iter().collect::<Vec<_>>()),
        "WEBAUDIO_CAPABILITIES",
    )
}

// WAV、descriptor 与所有 PCM 分块都须属于同一来源，最终 PCM 摘要按块序累积。
fn verify_audio_closure(artifact: &ArtifactEvidence, source_result: &Value) -> Result<()> {
    let mut blocks = BTreeMap::new();
    for row in array(&artifact.bundle["blocks"])? {
        blocks.insert(text(&row["hash"])?, row);
    }
    let mut assets = BTreeMap::new();
    for row in array(&artifact.bundle["assets"])? {
        let id = text(&row["assetId"])?;
        require(assets.insert(id, row).is_none(), "WEBAUDIO_DUPLICATE_ASSET")?;
    }
    let mut buffers = BTreeMap::new();
    let mut cooks = BTreeMap::new();
    for row in array(&artifact.bundle["audio"]["buffers"])? {
        require(keys(row, &["bufferKey", "descriptor"]), "WEBAUDIO_BUFFER")?;
        let key = hash_text(&row["bufferKey"])?;
        require(
            key == io::digest(&io::canonical(&row["descriptor"])?).as_str()
                && buffers.insert(key, &row["descriptor"]).is_none(),
            "WEBAUDIO_BUFFER",
        )?;
        let cook = hash_text(&row["descriptor"]["cookKey"])?;
        require(
            cooks.insert(cook, key).is_none(),
            "WEBAUDIO_COOK_NONDETERMINISTIC",
        )?;
    }
    let results = array(&source_result["assets"])?;
    require(
        !results.is_empty() && results.len() == assets.len() && results.len() == buffers.len(),
        "WEBAUDIO_AUDIO_CLOSURE",
    )?;
    let mut used = BTreeSet::new();
    let mut resident_bytes = 0u64;
    for row in results {
        let source = &row["source"];
        let asset = assets
            .get(text(&source["assetId"])?)
            .ok_or("WEBAUDIO_SOURCE_ASSET")?;
        let descriptor = buffers
            .get(text(&row["bufferKey"])?)
            .ok_or("WEBAUDIO_BUFFER")?;
        let original = hash_text(&source["sourceHash"])?;
        require(
            asset["assetVersionId"] == source["assetVersionId"]
                && asset["sourceBlobHash"] == original
                && asset["blockHash"] == original
                && asset["sourceMetadataHash"] == source["metadataHash"]
                && asset["bytes"] == source["sourceBytes"]
                && asset["mediaType"] == "audio/wav"
                && asset["cookProfileId"] == "gg-audio-pcm-1"
                && blocks
                    .get(original)
                    .is_some_and(|v| v["purpose"] == "asset")
                && descriptor["sourceAssetId"] == source["assetId"]
                && descriptor["sourceAssetVersionId"] == source["assetVersionId"]
                && descriptor["sourceBlobHash"] == original
                && descriptor["sourceMetadataHash"] == source["metadataHash"]
                && descriptor["descriptorVersion"] == "gg-audio-pcm-1"
                && descriptor["format"] == "f32le_interleaved"
                && descriptor["cookKey"] == row["cookKey"]
                && descriptor["stream"] == false
                && descriptor["clipDocumentId"].is_null()
                && descriptor["intro"].is_null()
                && descriptor["loop"].is_null(),
            "WEBAUDIO_SOURCE_BINDING",
        )?;
        used.insert(original.to_owned());
        let channels = descriptor["channels"]
            .as_u64()
            .ok_or("WEBAUDIO_PCM_FORMAT")?;
        let rate = descriptor["sampleRateHz"]
            .as_u64()
            .ok_or("WEBAUDIO_PCM_FORMAT")?;
        require(
            (channels == 1 || channels == 2) && (8000..=96000).contains(&rate),
            "WEBAUDIO_PCM_FORMAT",
        )?;
        let frames = decimal(&descriptor["once"]["frames"])?;
        require(
            descriptor["loopPolicy"]
                == json!({"regionStartFrame":"0", "regionEndFrame":frames.to_string(),
            "crossfadeFrames":"0", "fullClipLoop":true})
                && descriptor["envelope"] == json!({"fadeInFrames":"0", "fadeOutFrames":"0"}),
            "WEBAUDIO_PCM_LOOP_LAYOUT",
        )?;
        let mut frame_offset = 0u64;
        let mut hasher = Sha256::new();
        let mut pcm_bytes = 0u64;
        for chunk in array(&descriptor["once"]["chunks"])? {
            require(
                keys(chunk, &["block", "firstFrame", "frameCount"])
                    && keys(&chunk["block"], &["bytes", "hash"]),
                "WEBAUDIO_PCM_CHUNK",
            )?;
            let raw_first = text(&chunk["firstFrame"])?;
            let first = raw_first.parse::<u64>().map_err(|_| "WEBAUDIO_PCM_CHUNK")?;
            let count = chunk["frameCount"].as_u64().ok_or("WEBAUDIO_PCM_CHUNK")?;
            let len = decimal(&chunk["block"]["bytes"])?;
            let hash = hash_text(&chunk["block"]["hash"])?;
            require(
                first.to_string() == raw_first
                    && first == frame_offset
                    && count > 0
                    && frames
                        .checked_sub(frame_offset)
                        .is_some_and(|remaining| count == remaining.min(16384))
                    && count.checked_mul(channels * 4) == Some(len)
                    && blocks.get(hash).is_some_and(|v| {
                        v["purpose"] == "audio_pcm" && v["bytes"] == chunk["block"]["bytes"]
                    }),
                "WEBAUDIO_PCM_CHUNK",
            )?;
            let data = artifact
                .payload
                .get(&format!("data/blocks/{}.bin", &hash[7..]))
                .ok_or("WEBAUDIO_PCM_CHUNK")?;
            require(
                data.chunks_exact(4)
                    .all(|v| f32::from_le_bytes(v.try_into().unwrap()).is_finite()),
                "WEBAUDIO_PCM_FORMAT",
            )?;
            hasher.update(data);
            pcm_bytes = pcm_bytes.checked_add(len).ok_or("WEBAUDIO_PCM_CHUNK")?;
            frame_offset = frame_offset
                .checked_add(count)
                .ok_or("WEBAUDIO_PCM_CHUNK")?;
            used.insert(hash.to_owned());
        }
        require(
            frame_offset == frames
                && decimal(&row["pcmBytes"])? == pcm_bytes
                && row["pcmSha256"] == format!("sha256:{:x}", hasher.finalize()),
            "WEBAUDIO_PCM_MISMATCH",
        )?;
        resident_bytes = add_resident_bytes(resident_bytes, pcm_bytes)?;
    }
    let mut source_ids = BTreeSet::new();
    let mut bound_buffers = BTreeSet::new();
    for row in array(&artifact.bundle["audio"]["sources"])? {
        require(
            keys(
                row,
                &[
                    "entityId",
                    "componentId",
                    "bufferKey",
                    "busId",
                    "volume",
                    "loop",
                    "playOnStart",
                    "spatial",
                    "nativeTransport",
                ],
            ),
            "WEBAUDIO_SOURCE_BINDING",
        )?;
        let entity = text(&row["entityId"])?;
        let component = text(&row["componentId"])?;
        require(
            uuid(entity) && uuid(component) && source_ids.insert((entity, component)),
            "WEBAUDIO_SOURCE_BINDING",
        )?;
        let original = &artifact.bundle["scene"]["entities"][entity]["components"][component];
        let data = &original["data"];
        let descriptor = buffers
            .get(text(&row["bufferKey"])?)
            .ok_or("WEBAUDIO_SOURCE_BINDING")?;
        bound_buffers.insert(text(&row["bufferKey"])?);
        if row["loop"] == true {
            require(
                descriptor["loopPolicy"]["fullClipLoop"] == true,
                "WEBAUDIO_PCM_LOOP_LAYOUT",
            )?;
        }
        require(
            original["type"] == "audio.source"
                && original["schemaVersion"] == 1
                && original["enabled"] == true
                && original["id"] == component
                && data["clip"]["kind"] == "asset"
                && data["clip"]["type"] == "audio"
                && data["clip"]["scopeDocumentId"].is_null()
                && data["clip"]["id"] == descriptor["sourceAssetId"]
                && row["busId"] == data["bus"]
                && row["volume"] == data["volume"]
                && row["loop"] == data["loop"]
                && row["playOnStart"] == data["playOnStart"]
                && row["spatial"] == data["spatial"]
                && row["nativeTransport"].is_null(),
            "WEBAUDIO_SOURCE_BINDING",
        )?;
    }
    let entities = artifact.bundle["scene"]["entities"]
        .as_object()
        .ok_or("WEBAUDIO_SOURCE_BINDING")?;
    for (entity_id, entity) in entities {
        let components = entity["components"]
            .as_object()
            .ok_or("WEBAUDIO_SOURCE_BINDING")?;
        for (component_id, component) in components {
            if component["enabled"] == true {
                require(
                    matches!(
                        text(&component["type"])?,
                        "audio.source" | "camera2d" | "graph.behavior" | "input.controller"
                    ),
                    "WEBAUDIO_UNSUPPORTED_COMPONENT",
                )?;
            }
            if component["type"] == "audio.source" && component["enabled"] == true {
                require(
                    source_ids.contains(&(entity_id.as_str(), component_id.as_str())),
                    "WEBAUDIO_SOURCE_BINDING",
                )?;
            }
        }
    }
    require(!source_ids.is_empty(), "WEBAUDIO_SOURCE_BINDING")?;
    require(
        bound_buffers == buffers.keys().copied().collect(),
        "WEBAUDIO_PCM_BUFFER_UNBOUND",
    )?;
    for (sha, row) in blocks {
        if row["purpose"] != "graph_ir" {
            require(used.contains(sha), "WEBAUDIO_UNUSED_BLOCK")?;
        }
    }
    Ok(())
}

// 独立回读 ready、来源结果和每个块；此检查不代替原始回执或安装绑定。
pub(crate) fn read_artifact(
    slot: &Path,
    root: &Path,
    expected_profile: &str,
) -> Result<ArtifactEvidence> {
    let artifact_id = root
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("WEBAUDIO_ARTIFACT_ID")?;
    require(uuid(artifact_id), "WEBAUDIO_ARTIFACT_ID")?;
    hash_text(&json!(expected_profile))?;
    let manifest = io::read(slot, &root.join("manifest.json"), 8 * crate::MIB)?;
    let ready = io::parse(&io::read(slot, &root.join("ready.json"), crate::MIB)?)?;
    let source_result = io::read(slot, &root.join("source-result.json"), 8 * crate::MIB)?;
    let result = io::parse(&source_result)?;
    let manifest_hash = io::digest(&manifest);
    require(
        keys(&ready, &["format", "manifestHash", "sourceResultHash"])
            && ready["format"] == "gg-artifact-ready-1"
            && ready["manifestHash"] == manifest_hash
            && ready["sourceResultHash"] == io::digest(&source_result)
            && result["format"] == "gg-h5-webaudio-source-result/1"
            && io::canonical(&result)? == source_result,
        "WEBAUDIO_ARTIFACT_READY",
    )?;
    let bundle = io::parse(&manifest)?;
    require(
        bundle["bundleFormat"] == "gg-runtime-bundle-1.2"
            && bundle["runtimeProfileId"] == "gg-wasm32-graph1-webaudio-pcm-dev-1"
            && bundle["runtimeProfileHash"] == expected_profile
            && bundle["schemaCatalogHash"] == crate::PUBLIC_E
            && bundle["catalogHash"] == crate::CATALOG
            && bundle["capabilitySet"] == "scene2-media-physics-1"
            && bundle["unitsVersion"] == "gg-plane-down-radian-runtime-1"
            && bundle["scene"]["documentId"] == bundle["entrySceneId"]
            && bundle["render"]["textures"] == json!([])
            && bundle["render"]["bindings"] == json!([])
            && bundle["physics"]["materials"] == json!([])
            && bundle["physics"]["categoryPairs"] == json!([])
            && bundle["audio"]["profileId"] == "gg-audio-io-1"
            && bundle["audio"]["masterBusId"] == "master"
            && bundle["audio"]["buses"] == json!([])
            && bundle["audio"]["listenerEntityId"].is_null(),
        "WEBAUDIO_BUNDLE_IDENTITY",
    )?;
    let rows = array(&bundle["blocks"])?;
    require(
        !rows.is_empty() && rows.len() <= 2048,
        "WEBAUDIO_BLOCK_COUNT",
    )?;
    let mut payload = io::Files::from([("data/runtime-bundle.json".into(), manifest)]);
    let mut expected = BTreeSet::from([
        "manifest.json".to_owned(),
        "ready.json".to_owned(),
        "source-result.json".to_owned(),
    ]);
    let mut total = 0u64;
    for row in rows {
        require(
            keys(row, &["bytes", "hash", "mediaType", "purpose"]),
            "WEBAUDIO_BLOCK_ROW",
        )?;
        let sha = hash_text(&row["hash"])?;
        let len = decimal(&row["bytes"])?;
        let role = (text(&row["purpose"])?, text(&row["mediaType"])?);
        require(
            matches!(
                role,
                ("graph_ir", "application/vnd.gamegen.ir+json")
                    | ("asset", "audio/wav")
                    | ("audio_pcm", "application/octet-stream")
            ) && len <= 64 * crate::MIB,
            "WEBAUDIO_BLOCK_ROW",
        )?;
        total = total.checked_add(len).ok_or("WEBAUDIO_BLOCK_BUDGET")?;
        require(total <= 128 * crate::MIB, "WEBAUDIO_BLOCK_BUDGET")?;
        let name = format!("blocks/{}", &sha[7..]);
        require(expected.insert(name.clone()), "WEBAUDIO_DUPLICATE_BLOCK")?;
        let bytes = io::read(slot, &root.join(&name), len)?;
        require(
            bytes.len() as u64 == len && io::digest(&bytes) == sha,
            "WEBAUDIO_BLOCK_MISMATCH",
        )?;
        payload.insert(format!("data/blocks/{}.bin", &sha[7..]), bytes);
    }
    require(
        io::tree(slot, root)? == (expected, BTreeSet::from(["blocks".into()])),
        "WEBAUDIO_ARTIFACT_CLOSURE",
    )?;
    let bytes = (payload["data/runtime-bundle.json"].len() as u64)
        .checked_add(total)
        .ok_or("WEBAUDIO_BLOCK_BUDGET")?;
    Ok(ArtifactEvidence {
        payload,
        bundle,
        source_result,
        reference: json!({"artifactId":artifact_id,
        "kind":"runtime_bundle", "manifestHash":manifest_hash, "contentHash":manifest_hash, "bytes":bytes.to_string()}),
    })
}

// 同一记录必须按冻结输入形状排序，避免投影时丢弃额外声明或合并不同来源。
pub(crate) fn verify_source_projection(input: &Value, result_bytes: &[u8]) -> Result<Value> {
    let fields = [
        "format",
        "snapshot",
        "settingsId",
        "exportConfigDocumentId",
        "entrySceneId",
        "documents",
        "assets",
    ];
    require(
        keys(input, &fields) && input["format"] == "gg-h5-webaudio-source-input/1",
        "WEBAUDIO_SOURCE_INPUT",
    )?;
    for key in ["settingsId", "exportConfigDocumentId", "entrySceneId"] {
        require(uuid(text(&input[key])?), "WEBAUDIO_SOURCE_ID")?;
    }
    let snapshot = &input["snapshot"];
    require(
        keys(
            snapshot,
            &[
                "projectId",
                "branchId",
                "snapshotId",
                "headRevision",
                "manifestHash",
                "schemaCatalogHash",
            ],
        ),
        "WEBAUDIO_SNAPSHOT",
    )?;
    for key in ["projectId", "branchId", "snapshotId"] {
        require(uuid(text(&snapshot[key])?), "WEBAUDIO_SNAPSHOT")?;
    }
    hash_text(&snapshot["manifestHash"])?;
    require(
        snapshot["schemaCatalogHash"] == crate::PUBLIC_E,
        "WEBAUDIO_SNAPSHOT",
    )?;
    let revision = text(&snapshot["headRevision"])?;
    let n = revision.parse::<u64>().map_err(|_| "WEBAUDIO_SNAPSHOT")?;
    require(n.to_string() == revision, "WEBAUDIO_SNAPSHOT")?;
    let mut previous = "";
    for row in array(&input["documents"])? {
        require(
            keys(
                row,
                &[
                    "documentId",
                    "kind",
                    "schemaVersion",
                    "versionId",
                    "contentHash",
                    "roles",
                ],
            ),
            "WEBAUDIO_SOURCE_DOCUMENT",
        )?;
        let id = text(&row["documentId"])?;
        require(
            uuid(id) && id > previous && uuid(text(&row["versionId"])?),
            "WEBAUDIO_SOURCE_DOCUMENT",
        )?;
        hash_text(&row["contentHash"])?;
        require(
            !text(&row["kind"])?.is_empty() && row["schemaVersion"].as_u64().is_some_and(|v| v > 0),
            "WEBAUDIO_SOURCE_DOCUMENT",
        )?;
        let mut role_previous = "";
        for role in array(&row["roles"])? {
            let role = text(role)?;
            require(
                !role.is_empty() && role > role_previous,
                "WEBAUDIO_SOURCE_DOCUMENT",
            )?;
            role_previous = role;
        }
        previous = id;
    }
    previous = "";
    for source in array(&input["assets"])? {
        require(
            keys(
                source,
                &[
                    "assetId",
                    "assetVersionId",
                    "sourceHash",
                    "sourceBytes",
                    "metadataHash",
                    "mediaType",
                ],
            ),
            "WEBAUDIO_SOURCE_ASSET",
        )?;
        let id = text(&source["assetId"])?;
        require(
            uuid(id)
                && id > previous
                && uuid(text(&source["assetVersionId"])?)
                && source["mediaType"] == "audio/wav",
            "WEBAUDIO_SOURCE_ASSET",
        )?;
        hash_text(&source["sourceHash"])?;
        hash_text(&source["metadataHash"])?;
        decimal(&source["sourceBytes"])?;
        previous = id;
    }
    let result = io::parse(result_bytes)?;
    require(
        keys(&result, &fields)
            && result["format"] == "gg-h5-webaudio-source-result/1"
            && io::canonical(&result)? == result_bytes,
        "WEBAUDIO_SOURCE_RESULT",
    )?;
    let mut projection = result.clone();
    let mut assets = Vec::new();
    for row in array(&result["assets"])? {
        require(
            keys(
                row,
                &["source", "bufferKey", "cookKey", "pcmSha256", "pcmBytes"],
            ),
            "WEBAUDIO_SOURCE_RESULT",
        )?;
        hash_text(&row["bufferKey"])?;
        hash_text(&row["cookKey"])?;
        hash_text(&row["pcmSha256"])?;
        decimal(&row["pcmBytes"])?;
        assets.push(row["source"].clone());
    }
    projection["format"] = json!("gg-h5-webaudio-source-input/1");
    projection["assets"] = json!(assets);
    require(projection == *input, "WEBAUDIO_SOURCE_PROJECTION_MISMATCH")?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_resident_budget_counts_all_buffers() {
        let first = add_resident_bytes(0, 40 * crate::MIB).unwrap();
        assert!(add_resident_bytes(first, 24 * crate::MIB).is_ok());
        assert!(add_resident_bytes(first, 24 * crate::MIB + 1).is_err());
    }

    #[test]
    fn synthetic_graph_ir_identity_and_tampering() {
        let settings = "00000000-0000-4000-8000-000000000001";
        let export = "00000000-0000-4000-8000-000000000002";
        let scene = "00000000-0000-4000-8000-000000000003";
        let graph = "00000000-0000-4000-8000-000000000004";
        let version = "00000000-0000-4000-8000-000000000005";
        let compiler = format!("gg-compiler-1-{}", "1".repeat(64));
        let source = json!({"settingsId":settings,"exportConfigDocumentId":export,"entrySceneId":scene,"documents":[
            {"documentId":settings,"kind":"project.settings","schemaVersion":2,"roles":["settings"]},
            {"documentId":export,"kind":"project.export","schemaVersion":2,"roles":["export_config"]},
            {"documentId":scene,"kind":"scene","schemaVersion":2,"roles":["entry_scene"]},
            {"documentId":graph,"kind":"graph","schemaVersion":1,"versionId":version,"roles":["behavior_graph"]}]});
        let mut ir = json!({"documentId":graph,"sourceVersion":version,"sourceMap":{},"irVersion":1,"irRevision":2,
            "compilerBuild":compiler,"catalogHash":crate::CATALOG,"runtimeProfile":"gg-wasm32-graph1-webaudio-pcm-dev-1","code":[]});
        let raw = io::canonical(&ir).unwrap();
        let sha = io::digest(&raw);
        ir.as_object_mut().unwrap().remove("sourceMap");
        ir.as_object_mut().unwrap().remove("sourceVersion");
        let execution = io::digest(&io::canonical(&ir).unwrap());
        let bundle = json!({"inputMaps":{},"scene":{"entities":{"entity":{"components":{"component":{
            "type":"graph.behavior","enabled":true,"data":{"graphId":graph,"graphIRHash":sha}}}}}},
            "requiredCapabilities":["audio.io.v1","graph1.base.v1","host.io.1.1"],"blocks":[{"purpose":"graph_ir","hash":sha}],"graphs":[{"documentId":graph,"sourceVersion":version,
            "graphIRHash":sha,"irExecutionHash":execution,"irVersion":1,"irRevision":2,"sourceSchemaVersion":1}]});
        let mut artifact = ArtifactEvidence {
            payload: io::Files::from([(format!("data/blocks/{}.bin", &sha[7..]), raw)]),
            bundle,
            source_result: vec![],
            reference: json!({}),
        };
        assert!(verify_graph_closure(&artifact, &source, &compiler).is_ok());
        let mut wrong_roles = source.clone();
        wrong_roles["documents"][3]["roles"] = json!(["other"]);
        assert!(verify_graph_closure(&artifact, &wrong_roles, &compiler).is_err());
        artifact.bundle["requiredCapabilities"] = json!(["audio.io.v1", "host.io.1.1"]);
        assert!(verify_graph_closure(&artifact, &source, &compiler).is_err());
        artifact.bundle["requiredCapabilities"] =
            json!(["audio.io.v1", "graph1.base.v1", "host.io.1.1"]);
        artifact.bundle["graphs"][0]["sourceVersion"] = json!(settings);
        assert!(verify_graph_closure(&artifact, &source, &compiler).is_err());
    }

    #[test]
    #[ignore = "仅在明确指定真实私有 source-result 时运行"]
    fn actual_result_projection_and_tampering() {
        let path = std::env::var_os("GG_H5_EVIDENCE_FIXTURE").expect("缺少实际 source-result 路径");
        let raw = std::fs::read(path).expect("读取 source-result 失败");
        let result = io::parse(&raw).unwrap();
        let mut input = result.clone();
        input["format"] = json!("gg-h5-webaudio-source-input/1");
        input["assets"] = json!(
            array(&result["assets"])
                .unwrap()
                .iter()
                .map(|row| row["source"].clone())
                .collect::<Vec<_>>()
        );
        assert!(verify_source_projection(&input, &raw).is_ok());
        let mut changed = input.clone();
        changed["assets"][0]["sourceHash"] = json!(format!("sha256:{}", "0".repeat(64)));
        assert!(verify_source_projection(&changed, &raw).is_err());
        let mut extra = result.clone();
        extra["assets"][0]["unregistered"] = json!(true);
        assert!(verify_source_projection(&input, &io::canonical(&extra).unwrap()).is_err());
    }

    #[test]
    #[ignore = "仅在明确指定真实工件及其同代 pair 时运行"]
    fn actual_artifact_blocks_and_profile() {
        let slot = std::env::var_os("GG_H5_EVIDENCE_SLOT").expect("缺少工作槽");
        let root = std::env::var_os("GG_H5_EVIDENCE_ARTIFACT_ROOT").expect("缺少工件");
        let pair = std::env::var_os("GG_H5_EVIDENCE_PAIR").expect("缺少配对描述");
        let pair = io::parse(&std::fs::read(pair).unwrap()).unwrap();
        let pair_profile = text(&pair["profileHash"]).unwrap();
        let manifest =
            io::parse(&std::fs::read(Path::new(&root).join("manifest.json")).unwrap()).unwrap();
        let artifact_profile = text(&manifest["runtimeProfileHash"]).unwrap();
        // 测试环境可能正更新 pair；其异代拒绝与工件物理块校验分别断言。
        if pair_profile != artifact_profile {
            assert!(read_artifact(Path::new(&slot), Path::new(&root), pair_profile).is_err());
            eprintln!("pair 已更新，已验证异代组合被拒绝；不声称同代通过");
        }
        let evidence = read_artifact(Path::new(&slot), Path::new(&root), artifact_profile).unwrap();
        assert_eq!(evidence.bundle["runtimeProfileHash"], artifact_profile);
        assert_eq!(
            evidence.reference["manifestHash"],
            io::digest(&evidence.payload["data/runtime-bundle.json"])
        );
        assert!(
            read_artifact(
                Path::new(&slot),
                Path::new(&root),
                &format!("sha256:{}", "0".repeat(64))
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "仅在明确指定冻结的真实 pair 和 inventory 时运行"]
    fn actual_runtime_pair_members() {
        let pair_path = std::path::PathBuf::from(std::env::var_os("GG_H5_EVIDENCE_PAIR").unwrap());
        let directory = pair_path.parent().unwrap();
        let pair = io::parse(&std::fs::read(&pair_path).unwrap()).unwrap();
        let inventory =
            io::parse(&std::fs::read(directory.join("generated/runtime-inventory.json")).unwrap())
                .unwrap();
        let identity_hash = io::digest(&io::canonical(&inventory["identity"]).unwrap());
        assert_eq!(pair["profileHash"], identity_hash);
        assert_eq!(inventory["profileHash"], pair["profileHash"]);
        assert_eq!(inventory["runtimeBuild"], pair["runtimeBuild"]);
        for (row, name) in array(&pair["files"])
            .unwrap()
            .iter()
            .zip(["game-runtime.js", "game-runtime.wasm"])
        {
            let bytes = std::fs::read(directory.join(name)).unwrap();
            assert_eq!(row["name"], name);
            assert_eq!(row["bytes"], bytes.len());
            assert_eq!(text(&row["sha256"]).unwrap(), &io::digest(&bytes)[7..]);
        }
    }

    #[test]
    #[ignore = "真实 ABI 探针回执与工件；诊断绑定不是正式安装 proof"]
    fn actual_abi_replies_match_source_and_artifact() {
        let slot = std::path::PathBuf::from(std::env::var_os("GG_H5_ABI_SLOT").unwrap());
        let root = std::path::PathBuf::from(std::env::var_os("GG_H5_ABI_ARTIFACT").unwrap());
        let prepare_raw = std::fs::read(std::env::var_os("GG_H5_ABI_PREPARE").unwrap()).unwrap();
        let execute_raw = std::fs::read(std::env::var_os("GG_H5_ABI_EXECUTE").unwrap()).unwrap();
        let prepare = io::parse(&prepare_raw).unwrap();
        let execute = io::parse(&execute_raw).unwrap();
        let pair_path = std::path::PathBuf::from(std::env::var_os("GG_H5_ABI_PAIR").unwrap());
        let pair = io::parse(&std::fs::read(&pair_path).unwrap()).unwrap();
        let pair_dir = pair_path.parent().unwrap();
        assert_eq!(array(&pair["files"]).unwrap().len(), 2);
        for (row, name) in array(&pair["files"])
            .unwrap()
            .iter()
            .zip(["game-runtime.js", "game-runtime.wasm"])
        {
            let bytes = std::fs::read(pair_dir.join(name)).unwrap();
            assert_eq!(row["name"], name);
            assert_eq!(row["bytes"], bytes.len());
            assert_eq!(text(&row["sha256"]).unwrap(), &io::digest(&bytes)[7..]);
        }
        let artifact = read_artifact(&slot, &root, text(&pair["profileHash"]).unwrap()).unwrap();
        assert_eq!(prepare["ok"], true);
        assert_eq!(execute["ok"], true);
        for reply in [&prepare, &execute] {
            assert!(keys(reply, &["data", "ok", "protocolVersion", "requestId"]));
            assert_eq!(reply["protocolVersion"], "1.0");
            assert!(uuid(text(&reply["requestId"]).unwrap()));
        }
        assert_ne!(prepare["requestId"], execute["requestId"]);
        assert_eq!(prepare["data"]["diagnostics"], json!([]));
        assert_eq!(execute["data"]["diagnostics"], json!([]));
        let source = &prepare["data"]["sourceClosure"];
        assert_eq!(
            prepare["data"]["sourceClosureHash"],
            io::digest(&io::canonical(source).unwrap())
        );
        let result = verify_source_projection(source, &artifact.source_result).unwrap();
        assert_eq!(
            execute["data"]["sourceResultHash"],
            io::digest(&artifact.source_result)
        );
        assert_eq!(execute["data"]["artifact"], artifact.reference);
        verify_audio_closure(&artifact, &result).unwrap();
        verify_graph_closure(
            &artifact,
            source,
            text(&prepare["data"]["compilerBuild"]).unwrap(),
        )
        .unwrap();
        // 探针的绑定锚及本段 proof 均为合成数据，只用于核对真实回执的协议关系。
        let projection_hash = io::digest(b"diagnostic installation anchor");
        let binding_hash = io::digest(b"diagnostic binding");
        let report = io::parse(&std::fs::read(slot.join("direct-dll-report.json")).unwrap()).unwrap();
        let dll_hash = io::digest(&std::fs::read(std::env::var_os("GG_H5_ABI_DLL").unwrap()).unwrap());
        let pair_hash = io::digest(&std::fs::read(&pair_path).unwrap());
        let identity = VerifiedIdentity { job:"00000000-0000-4000-8000-000000000001", attempt:"00000000-0000-4000-8000-000000000002",
            projection_hash:&projection_hash, binding_hash:&binding_hash, compiler_build:text(&report["compiler"]).unwrap(),
            artifact_dll_sha256:&dll_hash, cooker_build:text(&report["cookerBuild"]).unwrap(),
            profile_hash:text(&pair["profileHash"]).unwrap(), runtime_pair_hash:&pair_hash };
        let hashes = |purpose| array(&artifact.bundle["blocks"]).unwrap().iter().filter(|row| row["purpose"] == purpose)
            .map(|row| row["hash"].as_str().unwrap().to_owned()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
        let proof = json!({"schema":"gg-h5-webaudio-installed-compile-proof/1","jobId":identity.job,"attemptId":identity.attempt,
            "prepareRequestId":prepare["requestId"],"executeRequestId":execute["requestId"],"prepareReplyHash":io::digest(&prepare_raw),
            "executeReplyHash":io::digest(&execute_raw),"planId":prepare["data"]["planId"],"planHash":prepare["data"]["planHash"],
            "artifact":artifact.reference,"sourceClosureHash":prepare["data"]["sourceClosureHash"],"sourceResultHash":execute["data"]["sourceResultHash"],
            "installationProjectionHash":projection_hash,"buildBindingHash":binding_hash,"compilerBuild":identity.compiler_build,
            "artifactDllSha256":dll_hash,"cookerBuild":identity.cooker_build,"profileHash":identity.profile_hash,
            "irHashes":hashes("graph_ir"),"runtimePairDescriptorHash":pair_hash,"pcmBlockHashes":hashes("audio_pcm")});
        verify_receipts(&io::canonical(&proof).unwrap(), &prepare_raw, &execute_raw, &artifact, &identity).unwrap();
    }

    #[test]
    #[ignore = "以真实音频工件派生合成负例"]
    fn synthetic_rejects_loop_without_layout_and_unused_buffer() {
        let slot = std::path::PathBuf::from(std::env::var_os("GG_H5_EVIDENCE_SLOT").unwrap());
        let root =
            std::path::PathBuf::from(std::env::var_os("GG_H5_EVIDENCE_ARTIFACT_ROOT").unwrap());
        let manifest = io::parse(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
        let profile = text(&manifest["runtimeProfileHash"]).unwrap();
        let mut artifact = read_artifact(&slot, &root, profile).unwrap();
        let mut result = io::parse(&artifact.source_result).unwrap();
        let mut descriptor = artifact.bundle["audio"]["buffers"][0]["descriptor"].clone();
        descriptor["loopPolicy"]["fullClipLoop"] = json!(false);
        let key = io::digest(&io::canonical(&descriptor).unwrap());
        artifact.bundle["audio"]["buffers"][0]["descriptor"] = descriptor;
        artifact.bundle["audio"]["buffers"][0]["bufferKey"] = json!(key);
        artifact.bundle["audio"]["sources"][0]["bufferKey"] = json!(key);
        artifact.bundle["audio"]["sources"][0]["loop"] = json!(true);
        result["assets"][0]["bufferKey"] = json!(key);
        let entity = text(&artifact.bundle["audio"]["sources"][0]["entityId"])
            .unwrap()
            .to_owned();
        let component = text(&artifact.bundle["audio"]["sources"][0]["componentId"])
            .unwrap()
            .to_owned();
        artifact.bundle["scene"]["entities"][&entity]["components"][&component]["data"]["loop"] =
            json!(true);
        assert!(
            matches!(verify_audio_closure(&artifact, &result), Err(ref e) if e == "WEBAUDIO_PCM_LOOP_LAYOUT")
        );

        let mut artifact = read_artifact(&slot, &root, profile).unwrap();
        let mut result = io::parse(&artifact.source_result).unwrap();
        let extra_id = "00000000-0000-4000-8000-000000000009";
        let mut asset = artifact.bundle["assets"][0].clone();
        asset["assetId"] = json!(extra_id);
        let mut extra = result["assets"][0].clone();
        extra["source"]["assetId"] = json!(extra_id);
        let mut descriptor = artifact.bundle["audio"]["buffers"][0]["descriptor"].clone();
        descriptor["sourceAssetId"] = json!(extra_id);
        let other_cook = format!("sha256:{}", "9".repeat(64));
        descriptor["cookKey"] = json!(other_cook);
        extra["cookKey"] = json!(other_cook);
        let key = io::digest(&io::canonical(&descriptor).unwrap());
        extra["bufferKey"] = json!(key);
        artifact.bundle["assets"]
            .as_array_mut()
            .unwrap()
            .push(asset);
        artifact.bundle["audio"]["buffers"]
            .as_array_mut()
            .unwrap()
            .push(json!({"bufferKey":key,"descriptor":descriptor}));
        result["assets"].as_array_mut().unwrap().push(extra);
        assert!(
            matches!(verify_audio_closure(&artifact, &result), Err(ref e) if e == "WEBAUDIO_PCM_BUFFER_UNBOUND")
        );
    }

    #[test]
    #[ignore = "以真实工件和合成回执验证绑定逻辑；不代表真实宿主 proof"]
    fn synthetic_receipts_over_actual_artifact() {
        let slot = std::env::var_os("GG_H5_EVIDENCE_SLOT").unwrap();
        let root = std::env::var_os("GG_H5_EVIDENCE_ARTIFACT_ROOT").unwrap();
        let raw_manifest = std::fs::read(Path::new(&root).join("manifest.json")).unwrap();
        let manifest = io::parse(&raw_manifest).unwrap();
        let profile = text(&manifest["runtimeProfileHash"]).unwrap();
        let mut artifact = read_artifact(Path::new(&slot), Path::new(&root), profile).unwrap();
        let result = io::parse(&artifact.source_result).unwrap();
        let mut source = result.clone();
        source["format"] = json!("gg-h5-webaudio-source-input/1");
        source["assets"] = json!(
            array(&result["assets"])
                .unwrap()
                .iter()
                .map(|row| row["source"].clone())
                .collect::<Vec<_>>()
        );
        let sha = format!("sha256:{}", "1".repeat(64));
        let ident = VerifiedIdentity {
            job: "00000000-0000-4000-8000-000000000001",
            attempt: "00000000-0000-4000-8000-000000000002",
            projection_hash: &sha,
            binding_hash: &sha,
            compiler_build: text(&manifest["compilerBuild"]).unwrap(),
            artifact_dll_sha256: &sha,
            cooker_build: &sha,
            profile_hash: profile,
            runtime_pair_hash: &sha,
        };
        let plan_id = "00000000-0000-4000-8000-000000000003";
        let prepare_id = "00000000-0000-4000-8000-000000000004";
        let execute_id = "00000000-0000-4000-8000-000000000005";
        let options = json!({"targetProfileId":"h5-v1", "buildType":"debug", "targetRulesetHash":"sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074",
            "includeSourceMaps":false,"signingCredentialRef":null,"exportConfigDocumentId":source["exportConfigDocumentId"]});
        let closure_hash = io::digest(&io::canonical(&source).unwrap());
        let plan = json!({"planVersion":2,"route":"gg-h5-graph1-webaudio-pcm.dev.1","planId":plan_id,"snapshot":source["snapshot"],
            "options":options,"sourceClosureHash":closure_hash,"installationProjectionHash":sha,"buildBindingHash":sha,"diagnostics":[]});
        let plan_hash = io::digest(&io::canonical(&plan).unwrap());
        let prepare = io::canonical(&json!({"protocolVersion":"1.0","requestId":prepare_id,"ok":true,"data":{
            "planId":plan_id,"planHash":plan_hash,"snapshot":source["snapshot"],"options":options,"sourceClosure":source,
            "sourceClosureHash":closure_hash,"compilerBuild":ident.compiler_build,"diagnostics":[]}})).unwrap();
        let source_hash = io::digest(&artifact.source_result);
        let execute = io::canonical(
            &json!({"protocolVersion":"1.0","requestId":execute_id,"ok":true,"data":{
            "artifact":artifact.reference,"diagnostics":[],"sourceResultHash":source_hash}}),
        )
        .unwrap();
        let hashes = |purpose| {
            array(&manifest["blocks"])
                .unwrap()
                .iter()
                .filter(|row| row["purpose"] == purpose)
                .map(|row| row["hash"].as_str().unwrap().to_owned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
        };
        let mut proof = json!({"schema":"gg-h5-webaudio-installed-compile-proof/1","jobId":ident.job,"attemptId":ident.attempt,
            "prepareRequestId":prepare_id,"executeRequestId":execute_id,"prepareReplyHash":io::digest(&prepare),"executeReplyHash":io::digest(&execute),
            "planId":plan_id,"planHash":plan_hash,"artifact":artifact.reference,"sourceClosureHash":closure_hash,"sourceResultHash":source_hash,
            "installationProjectionHash":sha,"buildBindingHash":sha,"compilerBuild":ident.compiler_build,"artifactDllSha256":sha,
            "cookerBuild":sha,"profileHash":profile,"irHashes":hashes("graph_ir"),"runtimePairDescriptorHash":sha,"pcmBlockHashes":hashes("audio_pcm")});
        assert!(
            verify_receipts(
                &io::canonical(&proof).unwrap(),
                &prepare,
                &execute,
                &artifact,
                &ident
            )
            .is_ok()
        );
        let pcm_hash = text(
            &manifest["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["purpose"] == "audio_pcm")
                .unwrap()["hash"],
        )
        .unwrap();
        let pcm = artifact
            .payload
            .get_mut(&format!("data/blocks/{}.bin", &pcm_hash[7..]))
            .unwrap();
        pcm[0] ^= 1;
        assert!(
            verify_receipts(
                &io::canonical(&proof).unwrap(),
                &prepare,
                &execute,
                &artifact,
                &ident
            )
            .is_err()
        );
        artifact
            .payload
            .get_mut(&format!("data/blocks/{}.bin", &pcm_hash[7..]))
            .unwrap()[0] ^= 1;
        proof["executeReplyHash"] = json!(format!("sha256:{}", "0".repeat(64)));
        assert!(
            verify_receipts(
                &io::canonical(&proof).unwrap(),
                &prepare,
                &execute,
                &artifact,
                &ident
            )
            .is_err()
        );
    }
}
