//! APK 导出 worker：把固定快照预检、编译、游戏文件投影与组装串成一个作业。
//! 签名、独立验签与 SAF 发布经独立端口接入（Android 实现另行接线），未接通时停在组装之后并如实报告。
//! 每个阶段的结果写回 ApkJobs；桥上下文只在本次进程内有效，重启后未完成的编译须由调用方重新排队。
use super::{
    assembler::{AssemblyJob, Assembler, AssembleFn, CancelSource, InputFile, InputSource, OutputSlot},
    game_site::{self, Material, RuntimePair, TouchMaterials},
    jobs::{ApkJobs, STAGES},
};
use crate::core_host::{CoreHost, apk_bridge::{ApkBridge, CookedImage}};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// 同代安装提供的已核材料与模块。实现方负责从受控安装索引读取并核对字节，这里只消费。
pub(crate) trait Installation {
    /// ggartifact 的路径与摘要（小写 hex，不带前缀），须与宿主当前装载的组件一致。
    fn artifact_module(&self) -> Result<(PathBuf, String)>;
    /// 外层六字段选项；exportConfigDocumentId 指向冻结的 project.export@2。
    fn options(&self, export_config_id: &str) -> Result<Value>;
    /// ggapk_bind_v2 的八字段绑定。
    fn bridge_binding(&self) -> Result<Value>;
    /// 写入 game-config 的 gg-apk-main-touch-config-binding/1 对象。
    fn config_binding(&self) -> Result<Value>;
    /// v2 Cook 回调：Android 在进程内调用 cooker 库，Windows 走受控 cooker 通道；这里只做转交。
    fn cook(&self, request: &[u8], png: &[u8], metadata: &[u8], settings: &[u8]) -> Result<CookedImage>;
    fn runtime_pair(&self) -> Result<RuntimePairOwned>;
    fn touch_materials(&self) -> Result<TouchMaterialsOwned>;
    /// 已装载的组装器模块；模块在返回的对象存活期间保持加载。
    fn assembler(&self) -> Result<Box<dyn AssemblerModule>>;
}

pub(crate) struct RuntimePairOwned {
    pub javascript: Vec<u8>,
    pub wasm: Vec<u8>,
    pub pair_bytes: Vec<u8>,
    pub profile_hash: String,
    pub build: String,
}
pub(crate) struct TouchMaterialsOwned {
    pub index: Vec<u8>,
    pub config_template: Vec<u8>,
    pub core: Vec<u8>,
    pub host: Vec<u8>,
    pub bootstrap: Vec<u8>,
    pub binding_bytes: Vec<u8>,
    /// 已验文件：(APK 逻辑路径, 原字节, 摘要, 来源角色)。
    pub installed_files: Vec<(String, Vec<u8>, String, String)>,
}
pub(crate) trait AssemblerModule {
    fn entry(&self) -> AssembleFn;
    fn sha256(&self) -> [u8; 32];
    fn build_id(&self) -> String;
}

/// 冻结的导出配置文档：正文原字节须与来源闭包登记的 contentHash 一致。
#[derive(Clone, Debug)]
pub(crate) struct ExportDocument {
    pub id: String,
    pub version_id: String,
    pub bytes: Vec<u8>,
    pub body: Value,
}

struct Compiled {
    execute: Value,
    ready: Value,
    source_result: Vec<u8>,
    manifest: Vec<u8>,
    blocks: Vec<(String, Vec<u8>)>,
    artifact_id: String,
    artifact_bytes: u64,
}


#[derive(Debug, Serialize)]
pub(crate) struct Outcome {
    pub job_id: String,
    /// 已完成的最后一个阶段。
    pub completed_through: &'static str,
    pub projection_hash: Option<String>,
    pub assembly: Option<Value>,
}

pub(crate) struct Worker<'a> {
    pub host: &'a CoreHost,
    pub jobs: &'a mut ApkJobs,
    pub installation: std::sync::Arc<dyn Installation>,
    /// 本次作业的私有槽根（调用方保证独占，且不在任何可写工程目录内）。
    pub slot_root: PathBuf,
    /// 当前打开工程的具体根目录（绝对路径），由调用方给出。
    pub project_root: PathBuf,
    bridge: Option<ApkBridge>,
}

fn need(ok: bool, code: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(code.to_owned()) }
}
fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| "ARTIFACT_CONTRACT_VIOLATION".to_string())
}

impl Worker<'_> {
    pub fn new<'a>(
        host: &'a CoreHost,
        jobs: &'a mut ApkJobs,
        installation: std::sync::Arc<dyn Installation>,
        slot_root: PathBuf,
        project_root: PathBuf,
    ) -> Result<Worker<'a>> {
        need(slot_root.is_absolute() && project_root.is_absolute(), "GRANT_INVALID")?;
        Ok(Worker { host, jobs, installation, slot_root, project_root, bridge: None })
    }

    fn slot(&self, job_id: &str, name: &str) -> PathBuf {
        self.slot_root.join(job_id).join(name)
    }

    /// 从当前阶段状态继续到组装完成。已成功的阶段不重放；未接通的签名及之后阶段保持 PREPARED。
    pub fn advance(&mut self, job_id: &str, export: &ExportDocument) -> Result<Outcome> {
        let row = self.jobs.job(job_id)?;
        let consumer = row.consumer_id.clone().ok_or("NOT_READY")?;
        let prepared = self.jobs.stage(job_id, "prepare")?.state == "SUCCEEDED";
        let compiled_done = self.jobs.stage(job_id, "compile")?.state == "SUCCEEDED";
        // 桥上下文不能跨进程恢复：预检已成功而编译尚未完成时，必须由调用方重新排队后再来。
        need(!prepared || compiled_done || self.bridge.is_some(), "PLAN_STALE")?;
        if !prepared {
            self.prepare(job_id, &row.snapshot, &consumer, export)?;
        }
        let compiled = self.compile(job_id)?;
        let site = self.project(job_id, &compiled, export)?;
        let assembly = self.assemble(job_id, &site)?;
        Ok(Outcome {
            job_id: job_id.to_owned(),
            completed_through: "assemble",
            projection_hash: Some(site.projection_hash),
            assembly: Some(assembly),
        })
    }

    fn prepare(&mut self, job_id: &str, snapshot: &Value, consumer: &str, export: &ExportDocument) -> Result<()> {
        self.jobs.begin(job_id, "prepare", &digest(snapshot.to_string().as_bytes()))?;
        let outcome = self.prepare_inner(job_id, snapshot, consumer, export);
        match outcome {
            Ok(receipt) => {
                self.jobs.finish(job_id, "prepare", &digest(receipt.to_string().as_bytes()), &receipt)?;
            }
            Err(code) => {
                self.bridge = None;
                self.jobs.fail(job_id, "prepare", &json!([{"code": code, "severity": "error"}]), false)?;
                // 失败原因必须传给调用方：阶段已记为失败，不能继续推进。
                return Err(code);
            }
        }
        Ok(())
    }

    fn prepare_inner(&mut self, job_id: &str, snapshot: &Value, consumer: &str, export: &ExportDocument) -> Result<Value> {
        let (module, module_hash) = self.installation.artifact_module()?;
        let options = self.installation.options(&export.id)?;
        let binding = self.installation.bridge_binding()?;
        let artifacts = self.slot(job_id, "artifacts");
        std::fs::create_dir_all(&artifacts).map_err(|_| "SLOT_UNAVAILABLE")?;
        let mut bridge = ApkBridge::open(
            self.host,
            &format!("sha256:{module_hash}"),
            &self.project_root,
            &artifacts,
            snapshot,
            Uuid::parse_str(consumer).map_err(|_| "INVALID_MESSAGE")?,
        )?;
        let installation = self.installation.clone();
        bridge.bind(&binding, move |request, png, metadata, settings, cancelled| {
            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err("CANCELLED".into());
            }
            installation.cook(request, png, metadata, settings)
        })?;
        let request = Uuid::new_v4();
        let reply = bridge.prepare(request, &options)?;
        let value = reply.value.clone();
        self.jobs.record_reply(job_id, &request.to_string(), "bridge.prepare", &digest(&reply.bytes), &value)?;
        need(value["ok"] == true, "PREPARE_REJECTED")?;
        let diagnostics = value["data"]["diagnostics"].as_array().cloned().unwrap_or_default();
        // 公开 Plan 的 diagnostics 有 error 时不可执行：阻断项已带定位，直接失败。
        need(!diagnostics.iter().any(|d| d["severity"] == "error"), "PLAN_HAS_ERRORS")?;
        let plan_id = text(&value["data"], "planId")?.to_owned();
        let plan_hash = text(&value["data"], "planHash")?.to_owned();
        let closure_hash = text(&value["data"], "sourceClosureHash")?.to_owned();
        self.jobs.record_plan(
            job_id,
            &plan_id,
            &plan_hash,
            &json!({"planId": plan_id, "planHash": plan_hash, "sourceClosureHash": closure_hash}),
            &text(&binding, "runtimePairHash")?,
            &plan_id,
            &plan_hash,
        )?;
        self.bridge = Some(bridge);
        Ok(json!({"planId": plan_id, "planHash": plan_hash, "sourceClosureHash": closure_hash, "diagnostics": diagnostics}))
    }

fn compile(&mut self, job_id: &str) -> Result<Compiled> {
        self.jobs.begin(job_id, "compile", &digest(b"compile"))?;
        let outcome = self.compile_inner(job_id);
        match &outcome {
            Ok(compiled) => {
                let receipt = json!({"artifact": compiled.execute["data"]["artifact"], "sourceResultHash": digest(&compiled.source_result)});
                self.jobs.finish(job_id, "compile", &digest(&compiled.source_result), &receipt)?;
            }
            Err(code) => {
                self.bridge = None;
                self.jobs.fail(job_id, "compile", &json!([{"code": code, "severity": "error"}]), false)?;
                return Err(code.clone());
            }
        }
        outcome
    }

    /// 在同一桥上下文里执行已登记的计划，读回工件目录并逐块核对摘要。
    fn compile_inner(&mut self, job_id: &str) -> Result<Compiled> {
        let plan = self.jobs.plan(job_id)?;
        let bridge = self.bridge.as_mut().ok_or("PLAN_STALE")?;
        let request = Uuid::new_v4();
        let reply = bridge.execute(request, &plan.bridge_plan_id, &plan.bridge_plan_hash)?;
        let value = reply.value.clone();
        self.jobs.record_reply(job_id, &request.to_string(), "bridge.execute", &digest(&reply.bytes), &value)?;
        need(value["ok"] == true, "COMPILE_REJECTED")?;
        let artifact = &value["data"]["artifact"];
        let artifact_id = text(artifact, "artifactId")?.to_owned();
        let manifest_hash = text(artifact, "manifestHash")?.to_owned();
        let bytes: u64 = text(artifact, "bytes")?.parse().map_err(|_| "ARTIFACT_CONTRACT_VIOLATION")?;
        let source_hash = text(&value["data"], "sourceResultHash")?.to_owned();
        let root = self.slot(job_id, "artifacts").join(&artifact_id);
        let manifest = std::fs::read(root.join("manifest.json")).map_err(|_| "ARTIFACT_MISSING")?;
        let ready_bytes = std::fs::read(root.join("ready.json")).map_err(|_| "ARTIFACT_MISSING")?;
        let source_result = std::fs::read(root.join("source-result.json")).map_err(|_| "ARTIFACT_MISSING")?;
        need(digest(&manifest) == manifest_hash && digest(&source_result) == source_hash, "ARTIFACT_CORRUPT")?;
        let ready: Value = serde_json::from_slice(&ready_bytes).map_err(|_| "ARTIFACT_CORRUPT")?;
        need(ready["format"] == "gg-artifact-ready-1" && ready["manifestHash"] == manifest_hash
            && ready["sourceResultHash"] == source_hash, "ARTIFACT_CORRUPT")?;
        let manifest_value: Value = serde_json::from_slice(&manifest).map_err(|_| "ARTIFACT_CORRUPT")?;
        let mut blocks = Vec::new();
        let mut total = manifest.len() as u64;
        for block in manifest_value["blocks"].as_array().ok_or("ARTIFACT_CORRUPT")? {
            let hash = text(block, "hash")?;
            let bytes = std::fs::read(root.join("blocks").join(hash.strip_prefix("sha256:").ok_or("ARTIFACT_CORRUPT")?))
                .map_err(|_| "ARTIFACT_MISSING")?;
            need(digest(&bytes) == hash, "ARTIFACT_CORRUPT")?;
            total = total.checked_add(bytes.len() as u64).ok_or("LIMIT_EXCEEDED")?;
            blocks.push((hash.to_owned(), bytes));
        }
        need(total == bytes, "ARTIFACT_CORRUPT")?;
        Ok(Compiled { execute: value, ready, source_result, manifest, blocks, artifact_id, artifact_bytes: bytes })
    }

    fn project(&mut self, job_id: &str, compiled: &Compiled, export: &ExportDocument) -> Result<game_site::GameSite> {
        self.jobs.begin(job_id, "project", &digest(&compiled.source_result))?;
        let outcome = self.project_inner(job_id, compiled, export);
        match &outcome {
            Ok(site) => {
                let receipt = json!({"projectionHash": site.projection_hash, "fileManifestHash": site.file_manifest_hash,
                    "assemblyModelHash": site.assembly_model_hash});
                self.jobs.finish(job_id, "project", &site.projection_hash, &receipt)?;
            }
            Err(code) => {
                self.jobs.fail(job_id, "project", &json!([{"code": code, "severity": "error"}]), false)?;
                return Err(code.clone());
            }
        }
        outcome
    }

    fn project_inner(&mut self, job_id: &str, compiled: &Compiled, export: &ExportDocument) -> Result<game_site::GameSite> {
        let runtime = self.installation.runtime_pair()?;
        let materials = self.installation.touch_materials()?;
        let installed: Vec<(String, Vec<u8>, String, String)> = materials.installed_files.clone();
        let installed_refs: Vec<Material<'_>> = installed.iter()
            .map(|(path, bytes, sha256, role)| Material { path, bytes, sha256, role })
            .collect();
        let plan = self.jobs.plan(job_id)?;
        let binding = self.installation.config_binding()?;
        let pair = RuntimePair {
            javascript: &runtime.javascript,
            wasm: &runtime.wasm,
            pair_bytes: &runtime.pair_bytes,
            profile_hash: &runtime.profile_hash,
            build: &runtime.build,
        };
        let touch = TouchMaterials {
            index: &materials.index,
            config_template: &materials.config_template,
            core: &materials.core,
            host: &materials.host,
            bootstrap: &materials.bootstrap,
            binding_bytes: &materials.binding_bytes,
            installed_files: &installed_refs,
        };
        let site = game_site::build(&game_site::GameSiteInput {
            manifest: &compiled.manifest,
            blocks: &compiled.blocks,
            artifact_id: &compiled.artifact_id,
            artifact_bytes: compiled.artifact_bytes,
            execute: &compiled.execute,
            ready: &compiled.ready,
            source_result: &compiled.source_result,
            snapshot: &self.jobs.job(job_id)?.snapshot,
            export_document_id: &export.id,
            export_version_id: &export.version_id,
            export_document_bytes: &export.bytes,
            source_closure_hash: &plan.source_closure_hash,
            runtime: &pair,
            materials: &touch,
            export_config: &export.body,
            binding: &binding,
            build_type: "debug",
        })?;
        // 投影结果落到本作业的私有槽：模型、预像与全部成员，供组装阶段按逻辑名读取。
        let root = self.slot(job_id, "project");
        std::fs::create_dir_all(&root).map_err(|_| "SLOT_UNAVAILABLE")?;
        std::fs::write(root.join("assembly-input.json"), &site.model).map_err(|_| "SLOT_UNAVAILABLE")?;
        let (_, preimage) = game_site::projection_hash(&site.files, &site.model, &compiled.source_result, &installed_refs)?;
        std::fs::write(root.join("projection.preimage.json"), preimage).map_err(|_| "SLOT_UNAVAILABLE")?;
        Ok(site)
    }

    fn assemble(&mut self, job_id: &str, site: &game_site::GameSite) -> Result<Value> {
        self.jobs.begin(job_id, "assemble", &site.projection_hash)?;
        let outcome = self.assemble_inner(job_id, site);
        match &outcome {
            Ok(receipt) => self.jobs.finish(job_id, "assemble", &receipt["unsignedApkSha256"].as_str().unwrap_or_default(), receipt)?,
            Err(code) => {
                self.jobs.fail(job_id, "assemble", &json!([{"code": code, "severity": "error"}]), false)?;
                return Err(code.clone());
            }
        }
        outcome
    }

    fn assemble_inner(&mut self, job_id: &str, site: &game_site::GameSite) -> Result<Value> {
        let module = self.installation.assembler()?;
        let assembler = Assembler::new(module.entry(), module.sha256(), module.build_id())
            .map_err(|error| error.0.to_owned())?;
        let mut files: BTreeMap<String, Vec<u8>> = site.files.clone();
        // 只有模型列出的壳文件才进入组装器：其余材料只参与投影身份。
        let model: Value = serde_json::from_slice(&site.model).map_err(|_| "APK_GAME_SITE_INVALID")?;
        let listed: Vec<String> = [model["dex"].clone()]
            .into_iter()
            .chain(model["resources"].as_array().cloned().unwrap_or_default())
            .chain(model["assets"].as_array().cloned().unwrap_or_default())
            .filter_map(|row| row["path"].as_str().map(str::to_owned))
            .collect();
        for (path, bytes, _, _) in self.installation.touch_materials()?.installed_files {
            if listed.contains(&path) {
                files.insert(path, bytes);
            }
        }
        let mut source = MapSource { files };
        let attempt = self.jobs.stage(job_id, "assemble")?.attempt;
        let root = self.slot(job_id, &format!("attempt-{attempt}"));
        std::fs::create_dir_all(&root).map_err(|_| "SLOT_UNAVAILABLE")?;
        let mut slot = FileSlot { path: root.join("unsigned.apk"), file: None, accepted: 0 };
        let cancel = NeverCancel;
        let mut input = Source(&mut source);
        let mut job = AssemblyJob {
            model: site.model.clone(),
            model_sha256: <[u8; 32]>::try_from(Sha256::digest(&site.model).as_slice()).map_err(|_| "LIMIT_EXCEEDED")?,
            input: &mut input,
            output: &mut slot,
            cancellation: &cancel,
            input_budget: 268_435_456,
            output_budget: 268_435_456,
        };
        let receipt = assembler.assemble(&mut job).map_err(|failure| failure.host_error.unwrap_or("ASSEMBLY_FAILED").to_owned())?;
        let value = serde_json::to_value(&receipt).map_err(|_| "ARTIFACT_CONTRACT_VIOLATION")?;
        std::fs::write(root.join("assembly-receipt.json"), serde_json::to_vec_pretty(&value).map_err(|_| "LIMIT_EXCEEDED")?)
            .map_err(|_| "SLOT_UNAVAILABLE")?;
        Ok(value)
    }
}

/// 按逻辑名提供已登记文件的只读来源；不按名字打开任何路径。
struct MapSource {
    files: BTreeMap<String, Vec<u8>>,
}
struct Source<'a>(&'a mut MapSource);
impl InputSource for Source<'_> {
    fn open(&mut self, name: &str) -> io::Result<Option<Box<dyn InputFile>>> {
        Ok(self.0.files.get(name).map(|bytes| Box::new(MapFile(bytes.clone())) as Box<dyn InputFile>))
    }
}
struct MapFile(Vec<u8>);
impl InputFile for MapFile {
    fn len(&mut self) -> io::Result<u64> { Ok(self.0.len() as u64) }
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let start = offset.min(self.0.len() as u64) as usize;
        let n = buf.len().min(self.0.len() - start);
        buf[..n].copy_from_slice(&self.0[start..start + n]);
        Ok(n)
    }
}

/// 独占的未签名输出槽：新建、顺序写、关闭，读回时重新打开核对。
struct FileSlot {
    path: PathBuf,
    file: Option<std::fs::File>,
    accepted: u64,
}
impl OutputSlot for FileSlot {
    fn create_new(&mut self) -> io::Result<()> {
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&self.path)?;
        self.file = Some(file);
        self.accepted = 0;
        Ok(())
    }
    fn write(&mut self, buf: &[u8]) -> super::assembler::WriteOutcome {
        use std::io::Write;
        let Some(file) = self.file.as_mut() else {
            return super::assembler::WriteOutcome { accepted: 0, failed: true };
        };
        let mut written = 0usize;
        for chunk in buf.chunks(65_536) {
            match file.write(chunk) {
                Ok(0) => break,
                Ok(n) => written += n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.accepted += written as u64;
                    return super::assembler::WriteOutcome { accepted: written, failed: true };
                }
            }
        }
        self.accepted += written as u64;
        super::assembler::WriteOutcome { accepted: written, failed: false }
    }
    fn close(&mut self) -> io::Result<()> {
        use std::io::Write;
        if let Some(file) = self.file.as_mut() { file.sync_all()?; }
        self.file = None;
        Ok(())
    }
    fn readback(&mut self) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(std::fs::File::open(&self.path)?))
    }
}
struct NeverCancel;
impl CancelSource for NeverCancel {
    fn cancelled(&self) -> bool { false }
}