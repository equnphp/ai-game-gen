use super::{Result, digest_json, exact, hash_text, uuid_text};
use crate::{
    core_host::{open_selected_file, parse_bound_json},
    h5_install::{Installation, hash, lock_dir},
    h5_process,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
use uuid::Uuid;

const MIB: usize = 1024 * 1024;
const ACTION: [(&str, &str); 12] = [
    ("--tool-root", "${toolRoot}"),
    ("--runtime", "${runtime}"),
    ("--artifact", "${artifact}"),
    ("--licenses", "${licenses}"),
    ("--ruleset", "${ruleset}"),
    ("--route-registration", "${routeRegistration}"),
    ("--output", "${output}"),
    ("--component-root", "${componentRoot}"),
    ("--registry-preimage", "${registryPreimage}"),
    ("--compile-proof", "${compileProof}"),
    ("--prepare-reply", "${prepareReply}"),
    ("--execute-reply", "${executeReply}"),
];

const NATIVE_ACTION: [(&str, &str); 6] = [
    ("--installation", "${installation}"),
    ("--artifact", "${artifact}"),
    ("--compile-proof", "${compileProof}"),
    ("--prepare-reply", "${prepareReply}"),
    ("--execute-reply", "${executeReply}"),
    ("--output", "${output}"),
];
const NATIVE_ENTRY: &str = "bin/gg-h5-packager.exe";
const NATIVE_MODE: &str = "--pack-h5-v1";
const NATIVE_LAUNCH: &str = "windows-native-lpac-zero-v1";
const PYTHON_LAUNCH: &str = "windows-private-cpython-isolated-v1";

fn io_error(_: std::io::Error) -> String {
    "H5_WORK_SLOT_UNAVAILABLE".into()
}
fn bad() -> String {
    "H5_ARTIFACT_INTEGRITY".into()
}

pub(super) fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = open_selected_file(path)?;
    let len = file.metadata().map_err(io_error)?.len();
    if len > limit as u64 {
        return Err("LIMIT_EXCEEDED".into());
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 != len {
        return Err(bad());
    }
    Ok(bytes)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create_new(path).map_err(io_error)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(io_error)
}

fn members(root: &Path, at_most: usize) -> Result<BTreeSet<OsString>> {
    let mut result = BTreeSet::new();
    for item in fs::read_dir(root).map_err(io_error)? {
        result.insert(item.map_err(io_error)?.file_name());
        if result.len() > at_most {
            return Err(bad());
        }
    }
    Ok(result)
}

pub(super) struct Slot {
    path: PathBuf,
    parent: Option<File>,
    _root: File,
    attempt: String,
    retained: bool,
}

impl Slot {
    pub(super) fn new(artifact_root: &Path, job: &str) -> Result<Self> {
        if !uuid_text(job) {
            return Err("INVALID_MESSAGE".into());
        }
        let root = artifact_root
            .parent()
            .ok_or("H5_WORK_SLOT_UNAVAILABLE")?
            .join("h5-work");
        match fs::create_dir(&root) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(io_error(e)),
        }
        let root_lease = lock_dir(&root)?;
        let parent = root.join(job);
        match fs::create_dir(&parent) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(io_error(e)),
        }
        let lease = lock_dir(&parent)?;
        let attempt = Uuid::new_v4().to_string();
        let path = parent.join(&attempt);
        fs::create_dir(&path).map_err(io_error)?;
        let slot = Self {
            path,
            parent: Some(lease),
            _root: root_lease,
            attempt,
            retained: false,
        };
        fs::create_dir(slot.inputs()).map_err(io_error)?;
        Ok(slot)
    }

    pub(super) fn attempt(&self) -> &str {
        &self.attempt
    }

    pub(super) fn discard_reconciled(artifact_root: &Path, job: &str, attempt: &str) -> Result<()> {
        if !uuid_text(job) || !uuid_text(attempt) {
            return Err("INVALID_MESSAGE".into());
        }
        let root = artifact_root
            .parent()
            .ok_or("H5_WORK_SLOT_UNAVAILABLE")?
            .join("h5-work");
        let _root = lock_dir(&root)?;
        let parent = root.join(job);
        let path = parent.join(attempt);
        // 作业与 attempt 都取已校验日志。缺失表示工作槽已被清理。
        if !path.try_exists().map_err(io_error)? {
            return Ok(());
        }
        let lease = lock_dir(&parent)?;
        let attempt_lease = lock_dir(&path)?;
        drop(attempt_lease);
        fs::remove_dir_all(&path).map_err(io_error)?;
        drop(lease);
        let _ = fs::remove_dir(&parent);
        Ok(())
    }

    fn inputs(&self) -> PathBuf {
        self.path.join("inputs")
    }
    pub(super) fn site(&self) -> PathBuf {
        self.path.join("out").join("site")
    }
    pub(super) fn retain(&mut self) {
        self.retained = true;
    }

    pub(super) fn stage_artifact(
        &self,
        root: &Path,
        artifact: &Value,
        compiler: &Value,
        registry: &Value,
    ) -> Result<Vec<(String, u64)>> {
        let id = artifact["artifactId"]
            .as_str()
            .filter(|v| uuid_text(v))
            .ok_or_else(bad)?;
        let artifact = &artifact;
        if !exact(
            artifact,
            &["artifactId", "kind", "manifestHash", "contentHash", "bytes"],
        ) || artifact["kind"] != "runtime_bundle"
            || !hash_text(&artifact["manifestHash"])
            || artifact["manifestHash"] != artifact["contentHash"]
        {
            return Err(bad());
        }
        let root = root.join(id);
        let _root = lock_dir(&root)?;
        if members(&root, 3)?
            != [
                OsString::from("blocks"),
                OsString::from("manifest.json"),
                OsString::from("ready.json"),
            ]
            .into_iter()
            .collect()
        {
            return Err(bad());
        }
        let blocks_path = root.join("blocks");
        let _blocks = lock_dir(&blocks_path)?;
        let manifest = read(&root.join("manifest.json"), 8 * MIB)?;
        let marker = read(&root.join("ready.json"), 65536)?;
        if artifact["manifestHash"] != hash(&manifest)
            || parse_bound_json(&marker, 65536)?
                != json!({"format":"gg-artifact-ready-1","manifestHash":artifact["manifestHash"]})
        {
            return Err(bad());
        }
        let bundle = parse_bound_json(&manifest, 8 * MIB)?;
        if bundle["bundleFormat"] != "gg-runtime-bundle-1"
            || bundle["compilerBuild"] != *compiler
            || bundle["schemaCatalogHash"] != *registry
        {
            return Err(bad());
        }
        let blocks = bundle["blocks"]
            .as_array()
            .filter(|v| v.len() <= 20_000)
            .ok_or_else(bad)?;
        let mut expected = BTreeMap::new();
        let mut total = 0;
        for block in blocks {
            if !exact(block, &["hash", "bytes", "purpose", "mediaType"])
                || !hash_text(&block["hash"])
                || block["purpose"] != "graph_ir"
                || block["mediaType"] != "application/vnd.gamegen.ir+json"
            {
                return Err(bad());
            }
            let digest = block["hash"].as_str().ok_or_else(bad)?;
            let n = block["bytes"]
                .as_str()
                .and_then(|s| s.parse::<usize>().ok().filter(|n| n.to_string() == s))
                .filter(|n| (1..=MIB).contains(n))
                .ok_or_else(bad)?;
            if expected.insert(digest, n).is_some() {
                return Err(bad());
            }
            total += n;
            if total > 64 * MIB {
                return Err("LIMIT_EXCEEDED".into());
            }
        }
        if members(&blocks_path, blocks.len())?
            != expected.keys().map(|h| OsString::from(&h[7..])).collect()
            || artifact["bytes"] != (manifest.len() + total).to_string()
        {
            return Err(bad());
        }
        let stage = self.inputs().join(id);
        let block_stage = stage.join("blocks");
        fs::create_dir(&stage)
            .and_then(|()| fs::create_dir(&block_stage))
            .map_err(io_error)?;
        write(&stage.join("manifest.json"), &manifest)?;
        write(&stage.join("ready.json"), &marker)?;
        let mut verified = Vec::with_capacity(blocks.len());
        for (digest, n) in expected {
            let leaf = &digest[7..];
            let bytes = read(&blocks_path.join(leaf), n)?;
            if bytes.len() != n || hash(&bytes) != digest {
                return Err(bad());
            }
            write(&block_stage.join(leaf), &bytes)?;
            verified.push((digest.to_owned(), n as u64));
        }
        Ok(verified)
    }

    pub(super) fn package(
        &self,
        installation: &Installation,
        artifact: &Value,
        blocks: &[(String, u64)],
        prepare: &[u8],
        execute: &[u8],
        cancelled: &AtomicBool,
    ) -> Result<String> {
        let inputs = self.inputs();
        let install = inputs.join("installation");
        installation.copy_into(&install)?;
        let paths = &installation.projection;
        let build_inputs = read(&install.join(&paths.packager_build_inputs), MIB)?;
        let contract = parse_bound_json(&build_inputs, MIB)?;
        let proof = json!({"artifactDllSha256":installation.binding["compilerModule"]["sha256"],
            "manifestHash":artifact["manifestHash"],"irHashes":blocks.iter().map(|b|&b.0).collect::<Vec<_>>()});
        let proof_path = inputs.join("compile-proof.json");
        let prepare_path = inputs.join("prepare-reply.json");
        let execute_path = inputs.join("execute-reply.json");
        let proof_bytes = digest_json(&proof)?;
        write(&proof_path, &proof_bytes)?;
        write(&prepare_path, prepare)?;
        write(&execute_path, execute)?;

        let artifact_root = inputs.join(artifact["artifactId"].as_str().ok_or_else(bad)?);
        let worker = match installation.launch_policy() {
            NATIVE_LAUNCH => {
                let mut expected = vec![NATIVE_ENTRY, NATIVE_MODE];
                for (flag, placeholder) in NATIVE_ACTION {
                    expected.extend([flag, placeholder]);
                }
                if !exact(
                    &contract,
                    &[
                        "format",
                        "routeRegistrationHash",
                        "sourceFiles",
                        "tools",
                        "actions",
                    ],
                ) || contract["format"] != "gg-h5-native-packager-inputs/1"
                    || contract["actions"] != json!([{"tool":"gg-h5-packager","argv":expected}])
                    || paths.entry != NATIVE_ENTRY
                    || paths.interpreter.is_some()
                    || contract["routeRegistrationHash"]
                        != installation.binding["routeRegistrationHash"]
                {
                    return Err("H5_INSTALLATION_INVALID".into());
                }
                let entry = install.join(&paths.entry);
                let resolved = [
                    install.clone(),
                    artifact_root,
                    proof_path,
                    prepare_path,
                    execute_path,
                    self.site(),
                ];
                let mut argv = vec![OsString::from(NATIVE_MODE)];
                for ((flag, _), path) in NATIVE_ACTION.into_iter().zip(resolved) {
                    argv.extend([OsString::from(flag), path.into_os_string()]);
                }
                h5_process::run_native(
                    &self.path,
                    &install,
                    &entry,
                    &argv,
                    Duration::from_secs(180),
                    cancelled,
                )?
            }
            PYTHON_LAUNCH => {
                let version = contract["tools"]
                    .as_array()
                    .and_then(|tools| {
                        let python = tools
                            .iter()
                            .filter(|tool| tool["name"] == "python")
                            .collect::<Vec<_>>();
                        (python.len() == 1).then(|| python[0])
                    })
                    .ok_or("H5_INSTALLATION_INVALID")?;
                let interpreter = install.join(
                    paths
                        .interpreter
                        .as_deref()
                        .ok_or("H5_INSTALLATION_INVALID")?,
                );
                let executable = read(&interpreter, 64 * MIB)?;
                if !interpreter
                    .file_name()
                    .and_then(OsStr::to_str)
                    .is_some_and(|name| version["path"] == name)
                    || version["sha256"] != hash(&executable)
                    || version["bytes"] != executable.len() as u64
                    || version["implementation"] != "cpython"
                    || !version["version"]
                        .as_str()
                        .is_some_and(|v| v.ends_with("64 bit (AMD64)]"))
                {
                    return Err("H5_INSTALLATION_INVALID".into());
                }
                let mut expected = vec!["tools/h5/package.py"];
                for (flag, placeholder) in ACTION {
                    expected.extend([flag, placeholder]);
                }
                let accepted = contract["actions"].as_array().is_some_and(|actions| {
                    actions
                        .iter()
                        .filter(|a| a["tool"] == "python" && a["argv"] == json!(expected))
                        .count()
                        == 1
                });
                if !accepted {
                    return Err("H5_INSTALLATION_INVALID".into());
                }

                let resolved = [
                    install.join(&paths.tool_root),
                    install.join(&paths.runtime),
                    artifact_root,
                    install.join(&paths.licenses),
                    install.join(&paths.ruleset),
                    install.join(&paths.route_registration),
                    self.site(),
                    install.join(&paths.native_selection_root),
                    install.join(&paths.registry_preimage),
                    proof_path,
                    prepare_path,
                    execute_path,
                ];
                let mut argv = vec![install.join(&paths.entry).into_os_string()];
                for ((flag, _), path) in ACTION.into_iter().zip(resolved) {
                    argv.extend([OsString::from(flag), path.into_os_string()]);
                }
                // worker 的诊断不直接显示或写入工程。失败码由本地作业显示。
                h5_process::run(
                    &self.path,
                    &install,
                    &interpreter,
                    &argv,
                    Duration::from_secs(180),
                    cancelled,
                )?
            }
            _ => return Err("PROFILE_UNAVAILABLE".into()),
        };
        if worker.exit_code != 0 {
            return Err(if worker.exit_code == 0xc000_0022 {
                "H5_WORKER_ACCESS_DENIED"
            } else {
                "H5_PACKAGER_FAILED"
            }
            .into());
        }
        Ok(hash(&proof_bytes))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.retained {
            // 仅回收本次排他创建的 attempt，绝不遍历用户目录或其他作业。
            let _ = fs::remove_dir_all(&self.path);
            drop(self.parent.take());
            if let Some(parent) = self.path.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
    }
}
