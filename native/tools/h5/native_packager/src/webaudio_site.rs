//! 仅组装已由安装与工件验证器确认的公开文件；私有回执与证明不得进入返回值。
use crate::{CATALOG, PUBLIC_E, Result, array, hash_text, io, keys, require, text, uuid};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const PROFILE: &str = "gg-wasm32-graph1-webaudio-pcm-dev-1";
const RULESET: &str = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
const ROUTE: &str = "gg-h5-graph1-webaudio-pcm.dev.1";

pub(crate) struct Materials {
    pub index: Vec<u8>,
    pub factory: Vec<u8>,
    pub adapter: Vec<u8>,
    pub bootstrap: Vec<u8>,
    pub wasm: Vec<u8>,
    // 安装验证器只传入 licenses/ 下已核实的实际许可文本。
    pub licenses: io::Files,
    pub route: Vec<u8>,
    pub ruleset: Vec<u8>,
    pub pair: Vec<u8>,
}

pub(crate) fn compose(
    materials: Materials,
    artifact: Value,
    bundle: &Value,
    payload: io::Files,
    profile_hash: &str,
    runtime_build: &str,
) -> Result<io::Files> {
    hash_text(&json!(profile_hash))?;
    require(!runtime_build.is_empty(), "WEBAUDIO_RUNTIME_BUILD")?;
    require(
        materials.index.as_slice()
            == include_bytes!("../../../../artifact/h5/webaudio-host.template/index.template.html")
            && !materials.factory.is_empty()
            && !materials.adapter.is_empty()
            && !materials.bootstrap.is_empty()
            && materials.wasm.starts_with(b"\0asm\x01\0\0\0"),
        "WEBAUDIO_SITE_MATERIAL_INVALID",
    )?;
    require(
        io::digest(&materials.ruleset) == RULESET,
        "WEBAUDIO_RULESET_MISMATCH",
    )?;
    let rules = io::parse(&materials.ruleset)?;
    let route = io::parse(&materials.route)?;
    require(
        rules["routeId"] == ROUTE
            && rules["runtimeProfileId"] == PROFILE
            && route["format"] == "gg-h5-webaudio-route-registration/1"
            && route["routeRowSchema"]["routeId"] == ROUTE
            && route["routeRowSchema"]["targetRulesetHash"] == RULESET,
        "WEBAUDIO_ROUTE_MISMATCH",
    )?;
    let pair = io::parse(&materials.pair)?;
    let pair_rows = array(&pair["files"])?;
    require(
        pair["schema"] == "gg-game-runtime-pair-1"
            && pair["abi"] == "1.1"
            && pair["profileId"] == PROFILE
            && pair["profileHash"] == profile_hash
            && pair["runtimeBuild"] == runtime_build
            && pair["variant"] == "development"
            && pair_rows.len() == 2,
        "WEBAUDIO_PAIR_MISMATCH",
    )?;
    for (row, (name, bytes)) in pair_rows.iter().zip([
        ("game-runtime.js", materials.factory.as_slice()),
        ("game-runtime.wasm", materials.wasm.as_slice()),
    ]) {
        require(
            keys(row, &["name", "bytes", "sha256"])
                && row["name"] == name
                && row["bytes"] == bytes.len()
                && text(&row["sha256"])? == &io::digest(bytes)[7..],
            "WEBAUDIO_PAIR_FILE_MISMATCH",
        )?;
    }
    let manifest = payload
        .get("data/runtime-bundle.json")
        .ok_or("WEBAUDIO_MANIFEST_MISSING")?;
    require(
        io::parse(manifest)? == *bundle
            && bundle["bundleFormat"] == "gg-runtime-bundle-1.2"
            && bundle["schemaCatalogHash"] == PUBLIC_E
            && bundle["catalogHash"] == CATALOG
            && bundle["runtimeProfileId"] == PROFILE
            && bundle["runtimeProfileHash"] == profile_hash,
        "WEBAUDIO_BUNDLE_MISMATCH",
    )?;
    let digest = io::digest(manifest);
    require(
        keys(
            &artifact,
            &["artifactId", "kind", "manifestHash", "contentHash", "bytes"],
        ) && uuid(text(&artifact["artifactId"])?)
            && artifact["kind"] == "runtime_bundle"
            && artifact["manifestHash"] == digest
            && artifact["contentHash"] == digest,
        "WEBAUDIO_ARTIFACT_MISMATCH",
    )?;
    let mut expected = BTreeSet::from(["data/runtime-bundle.json".to_owned()]);
    let mut blocks = Vec::new();
    let mut bytes_total = manifest.len() as u64;
    for row in array(&bundle["blocks"])? {
        let sha = hash_text(&row["hash"])?;
        let raw_length = text(&row["bytes"])?;
        let length = raw_length
            .parse::<u64>()
            .map_err(|_| "WEBAUDIO_BLOCK_LENGTH")?;
        let name = format!("data/blocks/{}.bin", &sha[7..]);
        let bytes = payload.get(&name).ok_or("WEBAUDIO_BLOCK_MISSING")?;
        require(
            length > 0
                && length.to_string() == raw_length
                && length == bytes.len() as u64
                && io::digest(bytes) == sha
                && expected.insert(name.clone()),
            "WEBAUDIO_BLOCK_MISMATCH",
        )?;
        bytes_total = bytes_total
            .checked_add(length)
            .ok_or("WEBAUDIO_BLOCK_BUDGET")?;
        blocks.push(io::descriptor("path", &name, bytes));
    }
    require(
        !blocks.is_empty()
            && bytes_total.to_string() == text(&artifact["bytes"])?
            && payload.keys().cloned().collect::<BTreeSet<_>>() == expected,
        "WEBAUDIO_PAYLOAD_CLOSURE",
    )?;

    // 许可清单由实际提供的文本构造，拒绝其他路径和预先伪造的清单。
    let mut license_rows = Vec::new();
    let mut license_bytes = 0usize;
    for (name, bytes) in &materials.licenses {
        io::safe_relative(name, false)?;
        require(
            name.starts_with("licenses/")
                && name.ends_with(".txt")
                && std::str::from_utf8(bytes).is_ok_and(|s| !s.trim().is_empty()),
            "WEBAUDIO_LICENSE_INVALID",
        )?;
        license_bytes = license_bytes
            .checked_add(bytes.len())
            .ok_or("WEBAUDIO_LICENSE_BUDGET")?;
        require(license_bytes <= 8 * 1024 * 1024, "WEBAUDIO_LICENSE_BUDGET")?;
        license_rows.push(io::descriptor("path", name, bytes));
    }
    require(
        materials
            .licenses
            .contains_key("licenses/gamegen-player.txt")
            && materials
                .licenses
                .contains_key("licenses/webaudio-runtime-glue.txt"),
        "WEBAUDIO_LICENSE_MISSING",
    )?;
    let mut files = payload;
    files.extend(materials.licenses);
    files.insert(
        "licenses/notice-index.json".into(),
        io::canonical(&json!({
            "schema":"gg-h5-notice-index/1", "files":license_rows
        }))?,
    );
    files.insert("index.html".into(), materials.index);
    files.insert("runtime/game-runtime.js".into(), materials.factory);
    files.insert(
        "runtime/h5-webaudio-bootstrap.js".into(),
        materials.bootstrap,
    );
    files.insert("runtime/webaudio-host.core.js".into(), materials.adapter);
    files.insert("runtime/game-runtime.wasm".into(), materials.wasm);
    let mut scripts = Vec::new();
    for (path, role) in [
        ("runtime/game-runtime.js", "wasm_factory_glue"),
        ("runtime/h5-webaudio-bootstrap.js", "player_bootstrap"),
        ("runtime/webaudio-host.core.js", "web_audio_adapter"),
    ] {
        let data = &files[path];
        scripts.push(
            json!({"path":path,"bytes":data.len().to_string(),"sha256":io::digest(data),
            "role":role,"licenseRef":"licenses/notice-index.json"}),
        );
    }
    let config = json!({"schema":"gg-h5-webaudio-development-config/1", "targetProfileId":"h5-v1",
        "artifact":artifact,"runtime":{"profileId":PROFILE,"profileHash":profile_hash,"runtimeBuild":runtime_build},
        "wasm":io::descriptor("path","runtime/game-runtime.wasm",&files["runtime/game-runtime.wasm"]),
        "manifest":io::descriptor("path","data/runtime-bundle.json",&files["data/runtime-bundle.json"]),
        "blocks":blocks,"javascript":scripts});
    files.insert("game-config.json".into(), io::canonical(&config)?);
    files.insert("provenance/target-ruleset.json".into(), materials.ruleset);
    // 只输出核准路由行的静态字段，不公开安装投影或实际私有构建绑定。
    files.insert(
        "provenance/route-registration.json".into(),
        io::canonical(&route["routeRowSchema"])?,
    );
    files.insert(
        "provenance/runtime-pair.json".into(),
        io::canonical(&json!({
            "schema":pair["schema"],"abi":pair["abi"],"profileId":pair["profileId"],
            "profileHash":pair["profileHash"],"runtimeBuild":pair["runtimeBuild"],
            "variant":pair["variant"],"files":pair["files"]
        }))?,
    );
    files.insert("development-receipt.json".into(), io::canonical(&json!({
        "schema":"gg-h5-webaudio-development-receipt/1","scope":"development_only",
        "targetRulesetHash":RULESET,"artifactManifestHash":config["artifact"]["manifestHash"],
        "runtimePairHash":io::digest(&materials.pair),"sourceLicenseVerified":false,
        "browserVerification":"not_run","runtimeVerification":"not_run","release_permitted":false
    }))?);
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 合成输入只检验组装边界，不代表真实安装、来源许可或发布。
    fn fixture() -> (Materials, Value, Value, io::Files, String, String) {
        let ruleset = br#"{"audio":{"maxResidentBytes":67108864,"maxSourceRateHz":96000,"maxVoices":64,"minSourceRateHz":8000,"pcmFormat":"f32le","recipe":"gg-audio-pcm-1","sourceComponent":"audio.source@1","sourceMime":"audio/wav","stream":false},"buildType":"debug","bundleFormat":"gg-runtime-bundle-1.2","catalogHash":"sha256:1ddae6e7ee72d35c22dacfcffbd4313e2be1fc529a74b2f32e9ccc672f8cdf59","compileProfileId":"graph1-ir1.2","format":"gg-target-ruleset-webaudio-dev/1","includeSourceMaps":false,"instructionCapabilities":["audio.source.play.v1","graph1.base.v1"],"irRevision":"1.2","layout":"gg-h5-static-graph1-webaudio-pcm-dev/1","operation":"game_export","physics":false,"playerJavascriptPolicyHash":"sha256:51c6b009b9303bfc34a15ba0096baad020332626f43089515fc2221f282bd834","renderer":false,"requiredCapabilities":["audio.io.v1","host.io.1.1"],"routeId":"gg-h5-graph1-webaudio-pcm.dev.1","runtimeProfileId":"gg-wasm32-graph1-webaudio-pcm-dev-1","signingCredentialRef":null,"snapshotRegistry":"sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec","targetProfileId":"h5-v1"}"#.to_vec();
        let factory = b"synthetic factory".to_vec();
        let wasm = b"\0asm\x01\0\0\0".to_vec();
        let profile_hash = format!("sha256:{}", "a".repeat(64));
        let runtime_build = "synthetic-runtime".to_owned();
        let pair = json!({"schema":"gg-game-runtime-pair-1","abi":"1.1","profileId":PROFILE,
        "profileHash":profile_hash,"runtimeBuild":runtime_build,"variant":"development","files":[
            {"name":"game-runtime.js","bytes":factory.len(),"sha256":&io::digest(&factory)[7..]},
            {"name":"game-runtime.wasm","bytes":wasm.len(),"sha256":&io::digest(&wasm)[7..]}
        ]});
        let route = json!({"format":"gg-h5-webaudio-route-registration/1","routeRowSchema":{
            "routeId":ROUTE,"targetRulesetHash":RULESET}});
        let bytes = b"synthetic audio block".to_vec();
        let sha = io::digest(&bytes);
        let bundle = json!({"bundleFormat":"gg-runtime-bundle-1.2","schemaCatalogHash":PUBLIC_E,
            "catalogHash":CATALOG,"runtimeProfileId":PROFILE,"runtimeProfileHash":profile_hash,
            "blocks":[{"hash":sha,"bytes":bytes.len().to_string(),"purpose":"audio_pcm",
                "mediaType":"application/octet-stream"}]});
        let manifest = io::canonical(&bundle).unwrap();
        let manifest_hash = io::digest(&manifest);
        let artifact = json!({"artifactId":"00000000-0000-4000-8000-000000000001","kind":"runtime_bundle",
            "manifestHash":manifest_hash,"contentHash":manifest_hash,
            "bytes":(manifest.len()+bytes.len()).to_string()});
        let payload = io::Files::from([
            ("data/runtime-bundle.json".into(), manifest),
            (format!("data/blocks/{}.bin", &sha[7..]), bytes),
        ]);
        let materials = Materials {
            index: include_bytes!(
                "../../../../artifact/h5/webaudio-host.template/index.template.html"
            )
            .to_vec(),
            factory,
            adapter: b"synthetic adapter".to_vec(),
            bootstrap: b"synthetic bootstrap".to_vec(),
            wasm,
            licenses: io::Files::from([
                (
                    "licenses/gamegen-player.txt".into(),
                    b"synthetic notice".to_vec(),
                ),
                (
                    "licenses/webaudio-runtime-glue.txt".into(),
                    b"synthetic runtime notice".to_vec(),
                ),
            ]),
            route: io::canonical(&route).unwrap(),
            ruleset,
            pair: io::canonical(&pair).unwrap(),
        };
        (
            materials,
            artifact,
            bundle,
            payload,
            profile_hash,
            runtime_build,
        )
    }

    #[test]
    fn synthetic_public_site_has_ordered_scripts_and_no_private_evidence() {
        let (materials, artifact, bundle, payload, profile_hash, runtime_build) = fixture();
        let files = compose(
            materials,
            artifact,
            &bundle,
            payload,
            &profile_hash,
            &runtime_build,
        )
        .unwrap();
        let config = io::parse(&files["game-config.json"]).unwrap();
        assert_eq!(config["schema"], "gg-h5-webaudio-development-config/1");
        assert_eq!(config["runtime"]["profileHash"], profile_hash);
        let scripts = config["javascript"].as_array().unwrap();
        for (row, (path, role)) in scripts.iter().zip([
            ("runtime/game-runtime.js", "wasm_factory_glue"),
            ("runtime/h5-webaudio-bootstrap.js", "player_bootstrap"),
            ("runtime/webaudio-host.core.js", "web_audio_adapter"),
        ]) {
            assert_eq!(row["path"], path);
            assert_eq!(row["role"], role);
            assert_eq!(row["bytes"], files[path].len().to_string());
            assert_eq!(row["sha256"], io::digest(&files[path]));
            assert_eq!(row["licenseRef"], "licenses/notice-index.json");
        }
        assert!(files.contains_key("licenses/notice-index.json"));
        assert!(!files.keys().any(|name| name.contains("proof")
            || name.contains("ready")
            || name.contains("source-result")
            || name.contains("build-binding")));
    }

    #[test]
    fn synthetic_private_evidence_injection_is_rejected() {
        let (materials, artifact, bundle, mut payload, profile_hash, runtime_build) = fixture();
        payload.insert("data/ready.json".into(), b"private".to_vec());
        assert!(
            compose(
                materials,
                artifact,
                &bundle,
                payload,
                &profile_hash,
                &runtime_build
            )
            .is_err()
        );
    }

    #[test]
    fn synthetic_wrong_block_digest_is_rejected() {
        let (materials, artifact, bundle, mut payload, profile_hash, runtime_build) = fixture();
        let key = payload
            .keys()
            .find(|name| name.starts_with("data/blocks/"))
            .unwrap()
            .clone();
        payload.get_mut(&key).unwrap()[0] ^= 1;
        assert!(
            compose(
                materials,
                artifact,
                &bundle,
                payload,
                &profile_hash,
                &runtime_build
            )
            .is_err()
        );
    }

    #[test]
    fn synthetic_missing_required_notice_is_rejected() {
        let (mut materials, artifact, bundle, payload, profile_hash, runtime_build) = fixture();
        materials
            .licenses
            .remove("licenses/webaudio-runtime-glue.txt");
        assert!(
            compose(
                materials,
                artifact,
                &bundle,
                payload,
                &profile_hash,
                &runtime_build
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "真实工件和 pair 配合合成许可仅用于单元验证，不能发布"]
    fn actual_payload_pair_with_synthetic_notices() {
        let slot = std::path::PathBuf::from(std::env::var_os("GG_H5_EVIDENCE_SLOT").unwrap());
        let root =
            std::path::PathBuf::from(std::env::var_os("GG_H5_EVIDENCE_ARTIFACT_ROOT").unwrap());
        let pair_path = std::path::PathBuf::from(std::env::var_os("GG_H5_EVIDENCE_PAIR").unwrap());
        let pair_dir = pair_path.parent().unwrap();
        let pair_raw = std::fs::read(&pair_path).unwrap();
        let pair = io::parse(&pair_raw).unwrap();
        let profile_hash = text(&pair["profileHash"]).unwrap();
        let runtime_build = text(&pair["runtimeBuild"]).unwrap();
        let artifact = crate::webaudio_evidence::read_artifact(&slot, &root, profile_hash).unwrap();
        let native = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let materials = Materials {
            index: std::fs::read(
                native.join("artifact/h5/webaudio-host.template/index.template.html"),
            )
            .unwrap(),
            factory: std::fs::read(pair_dir.join("game-runtime.js")).unwrap(),
            adapter: std::fs::read(native.join("game/webaudio-host/webaudio-host.core.js"))
                .unwrap(),
            bootstrap: std::fs::read(
                native.join("artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js"),
            )
            .unwrap(),
            wasm: std::fs::read(pair_dir.join("game-runtime.wasm")).unwrap(),
            licenses: io::Files::from([
                (
                    "licenses/gamegen-player.txt".into(),
                    b"synthetic notice".to_vec(),
                ),
                (
                    "licenses/webaudio-runtime-glue.txt".into(),
                    b"synthetic notice".to_vec(),
                ),
            ]),
            route: std::fs::read(std::env::var_os("GG_H5_EVIDENCE_ROUTE").unwrap()).unwrap(),
            ruleset: std::fs::read(native.join("artifact/h5/webaudio-ruleset.preimage.json"))
                .unwrap(),
            pair: pair_raw,
        };
        let files = compose(
            materials,
            artifact.reference,
            &artifact.bundle,
            artifact.payload,
            profile_hash,
            runtime_build,
        )
        .unwrap();
        let config = io::parse(&files["game-config.json"]).unwrap();
        assert_eq!(array(&config["blocks"]).unwrap().len(), 3);
        assert!(!files.keys().any(|name| name.contains("proof")
            || name.contains("ready")
            || name.contains("source-result")
            || name.contains("build-binding")));
    }
}
