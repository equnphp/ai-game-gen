//! 独立的 PNG 可视候选。沿用 LPAC 工作槽读写，私有绑定不会被旧安装解析器识别。
use crate::{
    CATALOG, GLUE_PREFIX, GLUE_SUFFIX, MIB, PUBLIC_E, Result, array, hash_text, io, keys, require,
    text, uuid,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const PROFILE: &str = "gg-wasm32-graph1-sprite-png-dev-1";
const RULESET: &str = "sha256:72acd8364be28ee1f0ae8b82b844a15ed9086937c4039edcd7dcca1a7d47519c";
const ROUTE: &str = "gg-h5-graph1-sprite-quad80-png.dev.1";
const LAYOUT: &str = "gg-h5-static-graph1-quad80-dev/1";
const RUNTIME_FILES: [&str; 2] = ["game-runtime.js", "game-runtime.wasm"];
const COMPONENTS: [(&str, u64); 12] = [
    ("bin/gg-h5-packager.exe", 32 * MIB),
    ("tools/compiler.bin", 32 * MIB),
    ("tools/cooker.exe", 16 * MIB),
    ("runtime/game-runtime.js", 8 * MIB),
    ("runtime/game-runtime.wasm", 64 * MIB),
    ("runtime/game-runtime.pair.json", MIB),
    ("runtime/runtime-inventory.json", 2 * MIB),
    ("site/index.html", MIB),
    ("site/sprite-host.template", MIB),
    ("site/quad80-png.template", MIB),
    ("provenance/ruleset.json", MIB),
    ("provenance/route.json", MIB),
];

struct Bound {
    files: io::Files,
    binding: Value,
    pair: Value,
    compiler: String,
}

fn asset_size(value: &Value) -> Result<u64> {
    let raw = text(value)?;
    let parsed = raw.parse::<u64>().map_err(|_| "INVALID_BLOCK_LENGTH")?;
    require(
        parsed > 0 && parsed.to_string() == raw,
        "INVALID_BLOCK_LENGTH",
    )?;
    Ok(parsed)
}

fn load_binding(slot: &Path, root: &Path, pin: &str) -> Result<Bound> {
    let raw = io::read(slot, &root.join("png-candidate-binding.json"), MIB)?;
    require(io::digest(&raw) == pin, "PNG_CANDIDATE_PIN_MISMATCH")?;
    let binding = io::parse(&raw)?;
    require(
        keys(
            &binding,
            &[
                "schema",
                "routeId",
                "targetRulesetHash",
                "compilerBuild",
                "compileProofSha256",
                "files",
            ],
        ) && binding["schema"] == "gg-h5-png-candidate-binding/1"
            && binding["routeId"] == ROUTE
            && binding["targetRulesetHash"] == RULESET
            && io::canonical(&binding)? == raw,
        "INVALID_PNG_CANDIDATE_BINDING",
    )?;
    let compiler = text(&binding["compilerBuild"])?.to_owned();
    let compiler_hash = compiler
        .strip_prefix("gg-compiler-1-")
        .ok_or("INVALID_COMPILER_BUILD")?;
    hash_text(&json!(format!("sha256:{compiler_hash}")))?;
    let mut files = io::Files::new();
    let rows = binding["files"]
        .as_object()
        .ok_or("INVALID_CANDIDATE_FILES")?;
    require(rows.len() == COMPONENTS.len(), "INVALID_CANDIDATE_FILES")?;
    for (name, limit) in COMPONENTS {
        let content = io::read(slot, &root.join(name), limit)?;
        require(
            rows.get(name) == Some(&io::descriptor("path", name, &content)),
            "CANDIDATE_FILE_MISMATCH",
        )?;
        files.insert(name.to_owned(), content);
    }
    let paths: BTreeSet<_> = files
        .keys()
        .cloned()
        .chain(["png-candidate-binding.json".into()])
        .collect();
    let dirs = io::aliases(paths.iter().map(String::as_str), false)?;
    require(
        io::tree(slot, root)? == (paths, dirs),
        "CANDIDATE_INSTALLATION_CLOSURE",
    )?;

    // 运行文件必须是槽内已固定的候选程序。LPAC 外层继续负责持有槽和可执行文件。
    let running = std::env::current_exe().map_err(|_| "RUNNING_PACKAGER_PATH")?;
    require(
        io::read(slot, &running, 32 * MIB)? == files["bin/gg-h5-packager.exe"],
        "PACKAGER_EXECUTABLE_MISMATCH",
    )?;
    require(
        files["tools/compiler.bin"].starts_with(b"MZ")
            && files["tools/compiler.bin"]
                .windows(compiler.len())
                .any(|part| part == compiler.as_bytes()),
        "COMPILER_EXECUTABLE_MISMATCH",
    )?;

    let ruleset = &files["provenance/ruleset.json"];
    require(
        io::digest(ruleset) == RULESET && io::parse(ruleset)?["targetLayout"] == LAYOUT,
        "PNG_RULESET_MISMATCH",
    )?;
    let route = io::parse(&files["provenance/route.json"])?;
    require(
        route["routeId"] == ROUTE
            && route["targetRulesetHash"] == RULESET
            && route["runtimeProfileId"] == PROFILE
            && route["bundleFormat"] == "gg-runtime-bundle-1.2",
        "PNG_ROUTE_REGISTRATION_MISMATCH",
    )?;

    let inventory = io::parse(&files["runtime/runtime-inventory.json"])?;
    let identity = inventory["identity"].clone();
    let profile_hash = io::digest(&io::canonical(&identity)?);
    let runtime_build = format!("gg-game-abi1.1-{}", &profile_hash[7..23]);
    require(
        identity["profile"]["profileId"] == PROFILE
            && identity["profile"]["visiblePngDevelopment"]["targetRulesetHash"] == RULESET
            && identity["variant"] == "development"
            && inventory["profileId"] == PROFILE
            && inventory["profileHash"] == profile_hash
            && inventory["runtimeBuild"] == runtime_build,
        "PNG_RUNTIME_INVENTORY_MISMATCH",
    )?;
    let cooker = &files["tools/cooker.exe"];
    require(
        cooker.starts_with(b"MZ")
            && identity["pngDevelopmentInputs"]["cooker"]
                == json!({"bytes":cooker.len(),"sha256":&io::digest(cooker)[7..]}),
        "PNG_COOKER_MISMATCH",
    )?;
    for (path, source) in [
        (
            "site/sprite-host.template",
            "artifact/h5/sprite-host.template",
        ),
        (
            "site/quad80-png.template",
            "artifact/h5/quad80-png.template",
        ),
    ] {
        require(
            identity["inputs"][source] == &io::digest(&files[path])[7..],
            "PNG_HOST_SOURCE_MISMATCH",
        )?;
    }
    require(
        files["site/index.html"].as_slice()
            == include_bytes!("../../index.png-candidate.template.html"),
        "PNG_SITE_TEMPLATE_MISMATCH",
    )?;
    let pair = io::parse(&files["runtime/game-runtime.pair.json"])?;
    require(
        pair["schema"] == "gg-game-runtime-pair-1"
            && pair["abi"] == "1.1"
            && pair["profileId"] == PROFILE
            && pair["profileHash"] == profile_hash
            && pair["runtimeBuild"] == runtime_build
            && pair["variant"] == "development"
            && array(&pair["files"])?.len() == 2,
        "PNG_RUNTIME_PAIR_MISMATCH",
    )?;
    for (index, name) in RUNTIME_FILES.into_iter().enumerate() {
        let content = &files[&format!("runtime/{name}")];
        let expected =
            json!({"name": name,"bytes":content.len(),"sha256":&io::digest(content)[7..]});
        require(
            pair["files"][index] == expected,
            "PNG_RUNTIME_PAIR_FILE_MISMATCH",
        )?;
    }
    let wasm = &files["runtime/game-runtime.wasm"];
    require(
        wasm.starts_with(b"\0asm\x01\0\0\0")
            && wasm
                .windows(64)
                .any(|part| part == &profile_hash.as_bytes()[7..]),
        "PNG_RUNTIME_WASM_IDENTITY",
    )?;
    Ok(Bound {
        files,
        binding,
        pair,
        compiler,
    })
}

fn checked_block<'a>(
    blocks: &'a BTreeMap<String, Value>,
    hash: &Value,
    purpose: &str,
    mime: &str,
    limit: u64,
) -> Result<(&'a Value, String)> {
    let hash = hash_text(hash)?;
    let block = blocks.get(hash).ok_or("PNG_BLOCK_MISSING")?;
    require(
        block["purpose"] == purpose
            && block["mediaType"] == mime
            && asset_size(&block["bytes"])? <= limit,
        "PNG_BLOCK_ROLE_MISMATCH",
    )?;
    Ok((block, hash.to_owned()))
}

fn verify_graphs(
    bundle: &Value,
    files: &io::Files,
    blocks: &BTreeMap<String, Value>,
    compiler: &str,
    used: &mut BTreeSet<String>,
) -> Result<()> {
    let mut graph_ids = BTreeSet::new();
    for graph in array(&bundle["graphs"])? {
        let (_, sha) = checked_block(
            blocks,
            &graph["graphIRHash"],
            "graph_ir",
            "application/vnd.gamegen.ir+json",
            MIB,
        )?;
        require(
            graph["irVersion"] == 1
                && graph["irRevision"] == 2
                && graph["sourceSchemaVersion"] == 1
                && uuid(text(&graph["documentId"])?)
                && uuid(text(&graph["sourceVersion"])?)
                && graph_ids.insert(text(&graph["documentId"])?),
            "PNG_GRAPH_IDENTITY",
        )?;
        let mut ir = io::parse(&files[&format!("data/blocks/{}.bin", &sha[7..])])?;
        require(
            ir["runtimeProfile"] == PROFILE
                && ir["compilerBuild"] == compiler
                && ir["catalogHash"] == CATALOG
                && ir["irVersion"] == 1
                && ir["irRevision"] == 2
                && ir["documentId"] == graph["documentId"]
                && ir["sourceVersion"] == graph["sourceVersion"],
            "PNG_IR_IDENTITY",
        )?;
        let object = ir.as_object_mut().ok_or("PNG_INVALID_IR")?;
        require(
            object.remove("sourceMap").is_some()
                && object.remove("sourceVersion").is_some()
                && graph["irExecutionHash"] == io::digest(&io::canonical(&ir)?),
            "PNG_IR_EXECUTION_HASH",
        )?;
        require(used.insert(sha), "PNG_DUPLICATE_IR_BLOCK")?;
    }
    Ok(())
}

fn verify_textures(
    bundle: &Value,
    source: &Value,
    blocks: &BTreeMap<String, Value>,
    files: &io::Files,
    used: &mut BTreeSet<String>,
) -> Result<()> {
    let assets = array(&bundle["assets"])?;
    let textures = array(&bundle["render"]["textures"])?;
    let source_assets = array(&source["assets"])?;
    require(
        !assets.is_empty()
            && assets.len() <= 64
            && assets.len() == textures.len()
            && source_assets.len() == assets.len(),
        "PNG_TEXTURE_COUNT",
    )?;
    let mut by_id = BTreeMap::new();
    for asset in assets {
        let id = text(&asset["assetId"])?;
        let (block, sha) =
            checked_block(blocks, &asset["blockHash"], "asset", "image/png", 64 * MIB)?;
        let png = &files[&format!("data/blocks/{}.bin", &sha[7..])];
        require(
            uuid(id)
                && uuid(text(&asset["assetVersionId"])?)
                && hash_text(&asset["sourceMetadataHash"]).is_ok()
                && asset["cookProfileId"] == "gg-image-rgba8-1"
                && asset["mediaType"] == "image/png"
                && asset["sourceBlobHash"] == sha
                && asset["bytes"] == block["bytes"]
                && png.starts_with(b"\x89PNG\r\n\x1a\n")
                && by_id.insert(id, asset).is_none(),
            "PNG_SOURCE_BLOCK_MISMATCH",
        )?;
        used.insert(sha);
    }
    let mut texture_keys = BTreeMap::new();
    let mut asset_ids = BTreeSet::new();
    for texture in textures {
        let key = hash_text(&texture["textureKey"])?;
        let d = &texture["descriptor"];
        let id = text(&d["sourceAssetId"])?;
        let asset = by_id.get(id).ok_or("PNG_TEXTURE_SOURCE_MISSING")?;
        let levels = array(&d["levels"])?;
        let width = d["sourceSize"]["width"]
            .as_u64()
            .filter(|v| (1..=2048).contains(v))
            .ok_or("PNG_TEXTURE_WIDTH")?;
        let height = d["sourceSize"]["height"]
            .as_u64()
            .filter(|v| (1..=2048).contains(v))
            .ok_or("PNG_TEXTURE_HEIGHT")?;
        require(
            io::digest(&io::canonical(d)?) == key
                && d["descriptorVersion"] == "gg-texture-rgba8-1"
                && d["sourceAssetVersionId"] == asset["assetVersionId"]
                && d["sourceBlobHash"] == asset["blockHash"]
                && d["sourceMetadataHash"] == asset["sourceMetadataHash"]
                && d["colorSpace"] == "srgb"
                && d["alphaMode"] == "straight"
                && d["filter"] == "nearest"
                && d["wrap"] == "clamp"
                && d["mipmaps"] == false
                && levels.len() == 1
                && levels[0]["level"] == 0
                && levels[0]["size"] == d["sourceSize"]
                && d["pixelsPerMeter"]
                    .as_f64()
                    .is_some_and(|v| (0.000001..=100000.0).contains(&v))
                && asset_ids.insert(id)
                && texture_keys.insert(key, id).is_none(),
            "PNG_TEXTURE_DESCRIPTOR_MISMATCH",
        )?;
        let (block, sha) = checked_block(
            blocks,
            &levels[0]["block"]["hash"],
            "texture_pixels",
            "application/octet-stream",
            16 * MIB,
        )?;
        require(
            block["bytes"] == levels[0]["block"]["bytes"]
                && asset_size(&block["bytes"])? == width * height * 4,
            "PNG_TEXTURE_PIXELS_MISMATCH",
        )?;
        used.insert(sha);
        let cook = source_assets
            .iter()
            .filter(|entry| entry["source"]["assetId"] == id)
            .collect::<Vec<_>>();
        require(
            cook.len() == 1
                && cook[0]["textureKey"] == key
                && cook[0]["cookKey"] == d["cookKey"]
                && hash_text(&d["cookKey"]).is_ok()
                && cook[0]["textureBlock"] == levels[0]["block"]
                && cook[0]["source"]["sourceHash"] == asset["blockHash"]
                && cook[0]["source"]["assetVersionId"] == asset["assetVersionId"]
                && cook[0]["source"]["metadataHash"] == asset["sourceMetadataHash"],
            "PNG_SOURCE_CLOSURE_MISMATCH",
        )?;
    }
    let mut rendered = BTreeSet::new();
    let mut bindings = BTreeSet::new();
    for row in array(&bundle["render"]["bindings"])? {
        let entity = text(&row["entityId"])?;
        let component = text(&row["componentId"])?;
        let key = text(&row["textureKey"])?;
        let sprite = &bundle["scene"]["entities"][entity]["components"][component];
        require(
            uuid(entity)
                && uuid(component)
                && bindings.insert((entity, component))
                && texture_keys
                    .get(key)
                    .is_some_and(|id| sprite["data"]["asset"]["id"] == *id)
                && sprite["id"] == component
                && sprite["type"] == "sprite2d"
                && sprite["schemaVersion"] == 2
                && sprite["enabled"] == true
                && sprite["data"]["frame"].is_null()
                && sprite["data"]["renderMode"] == "simple"
                && row["renderMode"] == "simple"
                && row["sizeUnits"].is_null(),
            "PNG_SPRITE_BINDING_MISMATCH",
        )?;
        rendered.insert(key);
    }
    let entities = bundle["scene"]["entities"]
        .as_object()
        .ok_or("PNG_INVALID_SCENE")?;
    for (entity, data) in entities {
        let components = data["components"].as_object().ok_or("PNG_INVALID_SCENE")?;
        for (component, value) in components {
            if value["type"] == "sprite2d" && value["enabled"] == true {
                require(
                    bindings.contains(&(entity.as_str(), component.as_str())),
                    "PNG_SPRITE_UNBOUND",
                )?;
            }
        }
    }
    require(
        rendered == texture_keys.keys().copied().collect(),
        "PNG_UNUSED_TEXTURE",
    )
}

fn load_artifact(
    slot: &Path,
    root: &Path,
    bound: &Bound,
    closure: &Value,
) -> Result<(io::Files, Value)> {
    let id = root
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("INVALID_ARTIFACT_ID")?;
    require(uuid(id), "INVALID_ARTIFACT_ID")?;
    let manifest = io::read(slot, &root.join("manifest.json"), 8 * MIB)?;
    let ready = io::read(slot, &root.join("ready.json"), MIB)?;
    let hash = io::digest(&manifest);
    require(
        io::parse(&ready)? == json!({"format":"gg-artifact-ready-1","manifestHash":hash}),
        "ARTIFACT_NOT_READY",
    )?;
    let bundle = io::parse(&manifest)?;
    require(
        bundle["bundleFormat"] == "gg-runtime-bundle-1.2"
            && bundle["capabilitySet"] == "scene2-media-physics-1"
            && bundle["unitsVersion"] == "gg-plane-down-radian-runtime-1"
            && bundle["catalogHash"] == CATALOG
            && bundle["schemaCatalogHash"] == PUBLIC_E
            && bundle["runtimeProfileId"] == PROFILE
            && bundle["runtimeProfileHash"] == bound.pair["profileHash"]
            && bundle["compilerBuild"] == bound.compiler
            && bundle["requiredCapabilities"]
                == json!(["graph1.base.v1", "host.io.1.1", "render.webgl1.quad80.v1"])
            && bundle["render"]["profileId"] == "gg-webgl1-quad80-1"
            && bundle["audio"]["buffers"] == json!([])
            && bundle["audio"]["sources"] == json!([])
            && bundle["audio"]["buses"] == json!([])
            && bundle["physics"]["materials"] == json!([])
            && bundle["physics"]["categoryPairs"] == json!([])
            && bundle["scene"]["documentId"] == bundle["entrySceneId"]
            && closure["entrySceneId"] == bundle["entrySceneId"]
            && closure["format"] == "gg-h5-fixed-source/1"
            && closure["snapshot"]["schemaCatalogHash"] == PUBLIC_E
            && hash_text(&closure["snapshot"]["manifestHash"]).is_ok(),
        "UNSUPPORTED_PNG_BUNDLE",
    )?;
    let manifest_size = manifest.len() as u64;
    let mut files = io::Files::from([
        ("data/runtime-bundle.json".into(), manifest),
        ("data/compile-ready.json".into(), ready),
    ]);
    let mut blocks = BTreeMap::new();
    let mut total = 0;
    let rows = array(&bundle["blocks"])?;
    require((1..=2048).contains(&rows.len()), "PNG_BLOCK_COUNT")?;
    for block in rows {
        let sha = hash_text(&block["hash"])?;
        let len = asset_size(&block["bytes"])?;
        require(
            keys(block, &["hash", "bytes", "purpose", "mediaType"])
                && len <= 64 * MIB
                && blocks.insert(sha.to_owned(), block.clone()).is_none(),
            "PNG_BLOCK_INVALID",
        )?;
        total += len;
        require(total <= 128 * MIB, "PNG_BLOCK_BUDGET")?;
        let hex = &sha[7..];
        let bytes = io::read(slot, &root.join("blocks").join(hex), len)?;
        require(
            bytes.len() as u64 == len && io::digest(&bytes) == sha,
            "PNG_BLOCK_HASH_MISMATCH",
        )?;
        files.insert(format!("data/blocks/{hex}.bin"), bytes);
    }
    let expected: BTreeSet<_> = ["manifest.json".into(), "ready.json".into()]
        .into_iter()
        .chain(blocks.keys().map(|sha| format!("blocks/{}", &sha[7..])))
        .collect();
    require(
        io::tree(slot, root)? == (expected, BTreeSet::from(["blocks".into()])),
        "PNG_ARTIFACT_CLOSURE_MISMATCH",
    )?;
    let mut used = BTreeSet::new();
    verify_graphs(&bundle, &files, &blocks, &bound.compiler, &mut used)?;
    verify_textures(&bundle, closure, &blocks, &files, &mut used)?;
    require(
        used == blocks.keys().cloned().collect(),
        "PNG_UNUSED_ARTIFACT_BLOCK",
    )?;
    Ok((
        files,
        json!({"artifactId":id,"kind":"runtime_bundle","manifestHash":hash,"contentHash":hash,"bytes":(manifest_size+total).to_string()}),
    ))
}

pub(crate) fn run() -> Result<Value> {
    let argv: Vec<_> = std::env::args_os().skip(2).collect();
    let switch = [
        "--installation",
        "--artifact",
        "--compile-proof",
        "--source-closure",
        "--binding-sha256",
        "--output",
    ];
    require(
        argv.len() == switch.len() * 2
            && switch
                .iter()
                .enumerate()
                .all(|(i, flag)| argv[i * 2] == *flag),
        "INVALID_PNG_CANDIDATE_ACTION",
    )?;
    let slot = std::env::var_os("GG_H5_PRIVATE_WORKER_SLOT")
        .map(PathBuf::from)
        .ok_or("MISSING_PRIVATE_WORK_SLOT")?;
    let [installation, artifact, proof, source, output] =
        [1, 3, 5, 7, 11].map(|i| PathBuf::from(&argv[i]));
    let inputs = slot.join("inputs");
    require(
        installation == inputs.join("installation")
            && output == slot.join("out/site")
            && [&artifact, &proof, &source]
                .iter()
                .all(|path| path.starts_with(&inputs) && !path.starts_with(&installation)),
        "PATH_OUTSIDE_PRIVATE_ACTION",
    )?;
    let bound = load_binding(
        &slot,
        &installation,
        argv[9].to_str().ok_or("INVALID_CANDIDATE_PIN")?,
    )?;
    let source_raw = io::read(&slot, &source, 8 * MIB)?;
    let closure = io::parse(&source_raw)?;
    let (mut files, artifact) = load_artifact(&slot, &artifact, &bound, &closure)?;
    let proof_raw = io::read(&slot, &proof, MIB)?;
    let proof = io::parse(&proof_raw)?;
    // 候选证据由上层私有调用绑定，保存实际编译输出及其固定快照闭包。
    require(
        bound.binding["compileProofSha256"] == io::digest(&proof_raw)
            && proof
                == json!({"schema":"gg-h5-png-candidate-compile-proof/1","compilerBuild":bound.compiler,
        "compilerSha256":io::digest(&bound.files["tools/compiler.bin"]),
        "artifactManifestHash":artifact["manifestHash"],"sourceClosureSha256":io::digest(&source_raw),
        "cookerBuild":io::digest(&bound.files["tools/cooker.exe"]),"profileHash":bound.pair["profileHash"]}),
        "PNG_COMPILE_PROOF_MISMATCH",
    )?;

    let wasm = "runtime/game-runtime.wasm";
    let manifest = "data/runtime-bundle.json";
    let common = &bound.files["runtime/game-runtime.js"];
    files.insert(
        "runtime/browser-runtime.js".into(),
        [GLUE_PREFIX, common.as_slice(), GLUE_SUFFIX].concat(),
    );
    for (path, component) in [
        ("index.html", "site/index.html"),
        ("game.js", "site/sprite-host.template"),
        ("quad80-png.js", "site/quad80-png.template"),
        (wasm, wasm),
        ("runtime/game-runtime.js", "runtime/game-runtime.js"),
        (
            "provenance/runtime-inventory.json",
            "runtime/runtime-inventory.json",
        ),
        (
            "provenance/game-runtime.pair.json",
            "runtime/game-runtime.pair.json",
        ),
        ("provenance/target-ruleset.json", "provenance/ruleset.json"),
        (
            "provenance/route-registration.json",
            "provenance/route.json",
        ),
    ] {
        files.insert(path.into(), bound.files[component].clone());
    }
    let blocks: Vec<_> = files
        .iter()
        .filter(|(path, _)| path.starts_with("data/blocks/"))
        .map(|(path, data)| io::descriptor("path", path, data))
        .collect();
    let config = json!({"schema":"gg-h5-development-config/1","targetProfileId":"h5-v1","artifact":artifact,
        "runtime":{"profileId":PROFILE,"profileHash":bound.pair["profileHash"],"runtimeBuild":bound.pair["runtimeBuild"]},
        "wasm":io::descriptor("path",wasm,&files[wasm]), "manifest":io::descriptor("path",manifest,&files[manifest]),"blocks":blocks});
    files.insert("game-config.json".into(), io::canonical(&config)?);
    files.insert(
        "provenance/candidate-binding.json".into(),
        io::canonical(&bound.binding)?,
    );
    files.insert("provenance/source-closure.json".into(), source_raw);
    files.insert("provenance/compile-proof.json".into(), proof_raw);
    files.insert("development-receipt.json".into(),io::canonical(&json!({"schema":"gg-h5-png-candidate-receipt/1",
        "scope":"development_only","routeId":ROUTE,"targetRulesetHash":RULESET, "compilerBuild":bound.compiler,
        "packagerBuildHash":io::digest(&bound.files["bin/gg-h5-packager.exe"]),
        "runtimePairHash":io::digest(&bound.files["runtime/game-runtime.pair.json"]),
        "artifactManifestHash":artifact["manifestHash"],"componentInstallationBinding":"uninstalled",
        "sourceLicenseVerified":false,"browserVerification":"not_run","release_permitted":false}))?);
    io::write_site_bound(&slot, &output, &files, RULESET, LAYOUT)
}
