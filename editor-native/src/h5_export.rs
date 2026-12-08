//! Windows x64 工作线程上的 H5 开发导出。编辑、授权、固定源和外部提交分别持有自己的所有权。
#[path = "h5_export/routes.rs"]
mod routes;
#[path = "h5_export/site_payload.rs"]
mod site_payload;
#[path = "h5_export/slot.rs"]
mod slot;
#[path = "h5_export/webaudio_site.rs"]
mod webaudio_site;

use crate::{
    core_host::{
        CoreHost,
        h5_bridge::{Bridge, Cancellation, Reply},
    },
    h5_install::{Installation, PUBLIC_E, hash},
    h5_output::{
        ClaimedGrant, CommitEvent, DirectoryId, EffectTarget, GrantScope, OutputError,
        OutputGrants, OutputReceipt,
    },
    h5_receipt,
    h5_save::{DeviceJobs, Disposition, DraftChoice, FixedJob, JobState, Source},
};
pub(crate) use routes::Route;
pub(crate) use routes::Selection;
use serde_json::{Value, json};
use slot::Slot;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::{Uuid, Version};

type Result<T> = std::result::Result<T, String>;
const PLAN_AGE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum Progress {
    Preparing,
    Prepared,
    Compiling,
    Packaging,
    Publishing,
    Complete,
}

#[derive(Default)]
struct Signals {
    cancelled: AtomicBool,
    stage: AtomicU8,
    bridge: Mutex<Option<Cancellation>>,
}

#[derive(Default, Clone)]
pub(crate) struct CancelHandle(Arc<Signals>);

impl CancelHandle {
    pub(crate) fn request(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        if let Some(bridge) = self
            .0
            .bridge
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            bridge.cancel();
        }
    }

    pub(crate) fn progress(&self) -> Progress {
        match self.0.stage.load(Ordering::Acquire) {
            1 => Progress::Prepared,
            2 => Progress::Compiling,
            3 => Progress::Packaging,
            4 => Progress::Publishing,
            5 => Progress::Complete,
            _ => Progress::Preparing,
        }
    }

    fn update(&self, stage: Progress) {
        self.0.stage.store(stage as u8, Ordering::Release);
    }
    fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    fn check(&self) -> Result<()> {
        if self.cancelled() {
            Err("CANCELLED".into())
        } else {
            Ok(())
        }
    }

    fn track(&self, bridge: &Bridge) -> CancelTrack {
        let mut active = self.0.bridge.lock().unwrap_or_else(|e| e.into_inner());
        let next = bridge.cancellation();
        if self.cancelled() {
            next.cancel();
        }
        *active = Some(next);
        CancelTrack(self.clone())
    }
}

struct CancelTrack(CancelHandle);
impl Drop for CancelTrack {
    fn drop(&mut self) {
        self.0
            .0
            .bridge
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
}

pub(crate) struct Prepare<'a> {
    pub(crate) directory: &'a str,
    pub(crate) project_id: &'a str,
    pub(crate) branch_id: &'a str,
    pub(crate) expected_revision: &'a str,
    pub(crate) config_id: &'a str,
    pub(crate) selection: Option<&'a Selection>,
    pub(crate) grant_token: &'a str,
    pub(crate) owner_hwnd: isize,
    pub(crate) generation: &'a str,
    pub(crate) grants: Arc<OutputGrants>,
    pub(crate) draft: DraftChoice,
    pub(crate) capture_request_id: Uuid,
    pub(crate) prepare_request_id: Uuid,
}

#[derive(Clone)]
pub(crate) struct Prepared {
    pub(crate) job_id: String,
    pub(crate) plan_id: String,
    pub(crate) plan_hash: String,
    pub(crate) snapshot: Value,
    pub(crate) config_version: String,
    pub(crate) route_id: &'static str,
    pub(crate) diagnostics: Vec<Value>,
}

impl Prepared {
    pub(crate) fn ready(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

pub(crate) struct Completed {
    pub(crate) job_id: String,
    pub(crate) receipt: OutputReceipt,
    pub(crate) route_id: &'static str,
}

pub(crate) struct Recovery<'a> {
    pub(crate) directory: &'a str,
    pub(crate) scope: GrantScope<'a>,
    pub(crate) owner_hwnd: isize,
    pub(crate) grant_token: &'a str,
    pub(crate) grants: &'a OutputGrants,
    pub(crate) job_id: &'a str,
}

struct Pending {
    prepared: Prepared,
    capture_request_id: Uuid,
    prepare_request_id: Uuid,
    grant_generation: String,
    grant_token: String,
    draft: DraftChoice,
    owner_hwnd: isize,
    options: Value,
    selection: Option<Selection>,
    expires_from: Instant,
    prepare_reply: Reply,
    jobs_source: Source,
    job: FixedJob,
    bridge: Bridge,
    installation: Installation,
    grants: Arc<OutputGrants>,
    claim: ClaimedGrant,
}

pub(crate) struct ExportWorker {
    projects: PathBuf,
    jobs: DeviceJobs,
    pending: Option<Pending>,
}

fn bad() -> String {
    "H5_ARTIFACT_CONTRACT_VIOLATION".into()
}

fn output(error: OutputError) -> String {
    // 保留用户可分辨的取消与已存在目标。普通 I/O 错误不回传私有路径。
    match error {
        OutputError::Conflict => "OUTPUT_CONFLICT",
        OutputError::Cancelled => "CANCELLED",
        _ => error.code(),
    }
    .into()
}

fn valid(condition: bool) -> Result<()> {
    if condition { Ok(()) } else { Err(bad()) }
}

fn text(value: &Value) -> Result<&str> {
    value.as_str().ok_or_else(bad)
}

fn uuid_text(value: &str) -> bool {
    Uuid::parse_str(value)
        .is_ok_and(|id| id.get_version() == Some(Version::Random) && id.to_string() == value)
}

fn hash_text(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|v| v.strip_prefix("sha256:"))
        .is_some_and(|v| {
            v.len() == 64
                && v.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}

fn exact(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)))
}

fn digest_json(value: &Value) -> Result<Vec<u8>> {
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    serde_json::to_vec(&sorted).map_err(|_| bad())
}

fn data(reply: &Reply, fields: &[&str]) -> Result<()> {
    if reply.value["ok"] == false {
        let code = reply.value["error"]["code"].as_str().filter(|code| {
            !code.is_empty()
                && code.len() <= 96
                && code
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        });
        return Err(code.unwrap_or("BRIDGE_FAILURE").into());
    }
    valid(
        reply.value["ok"] == true
            && exact(
                &reply.value,
                &["protocolVersion", "requestId", "ok", "data"],
            )
            && exact(&reply.value["data"], fields),
    )
}

fn prepared_reply(
    reply: &Reply,
    job: &FixedJob,
    options: &Value,
    installation: &Installation,
) -> Result<(String, Vec<Value>)> {
    data(
        reply,
        &[
            "compilerBuild",
            "diagnostics",
            "options",
            "planHash",
            "planId",
            "snapshot",
            "sourceClosure",
            "sourceClosureHash",
        ],
    )?;
    let r = &reply.value["data"];
    let closure = &r["sourceClosure"];
    valid(
        r["compilerBuild"] == installation.binding["compilerBuild"]
            && r["snapshot"] == job.snapshot
            && r["options"] == *options
            && uuid_text(text(&r["planId"])?)
            && hash_text(&r["planHash"])
            && r["sourceClosureHash"] == hash(&digest_json(closure)?)
            && exact(
                closure,
                &[
                    "assets",
                    "documents",
                    "entrySceneId",
                    "exportConfigDocumentId",
                    "format",
                    "settingsId",
                    "snapshot",
                ],
            )
            && closure["format"]
                == if installation.audio_compile_row.is_some() {
                    "gg-h5-webaudio-source-input/1"
                } else {
                    "gg-h5-fixed-source/1"
                }
            && closure["snapshot"] == job.snapshot
            && closure["exportConfigDocumentId"] == options["exportConfigDocumentId"]
            && uuid_text(text(&closure["entrySceneId"])?)
            && uuid_text(text(&closure["settingsId"])?)
            && closure["assets"].as_array().is_some_and(|assets| {
                if installation.audio_compile_row.is_some() {
                    assets.len() <= 2048
                } else {
                    assets.is_empty()
                }
            }),
    )?;
    let docs = closure["documents"]
        .as_array()
        .filter(|d| d.len() <= 20_000)
        .ok_or_else(bad)?;
    let mut configuration = None;
    for doc in docs {
        // 只将固定源清单中有契约的文档身份传给 Python，无工程内容或宿主字段。
        valid(
            exact(
                doc,
                &[
                    "documentId",
                    "versionId",
                    "kind",
                    "schemaVersion",
                    "contentHash",
                    "roles",
                ],
            ) && uuid_text(text(&doc["documentId"])?)
                && uuid_text(text(&doc["versionId"])?)
                && hash_text(&doc["contentHash"])
                && doc["schemaVersion"].as_u64().is_some()
                && doc["kind"].as_str().is_some()
                && doc["roles"]
                    .as_array()
                    .is_some_and(|r| r.iter().all(Value::is_string)),
        )?;
        if doc["documentId"] == options["exportConfigDocumentId"] {
            valid(
                configuration.is_none()
                    && doc["kind"] == "project.export"
                    && doc["schemaVersion"] == 2
                    && doc["roles"] == json!(["export_config"]),
            )?;
            configuration = Some(text(&doc["versionId"])?.to_owned());
        }
    }
    let diagnostics = r["diagnostics"]
        .as_array()
        .filter(|d| d.len() <= 4096)
        .ok_or_else(bad)?;
    for item in diagnostics {
        valid(
            exact(
                item,
                &[
                    "code",
                    "severity",
                    "documentId",
                    "path",
                    "sourceIds",
                    "messageKey",
                    "args",
                ],
            ) && item["severity"] == "error"
                && item["code"].as_str().is_some()
                && uuid_text(text(&item["documentId"])?)
                && (item["path"].is_null()
                    || item["path"].as_str().is_some_and(|p| p.starts_with('/'))),
        )?;
    }
    Ok((configuration.ok_or_else(bad)?, diagnostics.clone()))
}

impl ExportWorker {
    pub(crate) fn open(host: &CoreHost, projects: &Path) -> Result<Self> {
        let projects = std::path::absolute(projects).map_err(|_| "PROJECT_ROOT_INVALID")?;
        Ok(Self {
            jobs: DeviceJobs::open(host, &projects)?,
            projects,
            pending: None,
        })
    }

    pub(crate) fn protected_roots(&self) -> Result<Vec<PathBuf>> {
        let root = self.jobs.artifact_root();
        let jobs = root.parent().ok_or("JOB_STORE_ERROR")?;
        let exe = std::env::current_exe().map_err(|_| "H5_INSTALLATION_INVALID")?;
        let program = exe.parent().ok_or("H5_INSTALLATION_INVALID")?;
        Ok(vec![
            self.projects.clone(),
            jobs.to_owned(),
            program.to_owned(),
        ])
    }

    pub(crate) fn capabilities(
        &self,
        host: &mut CoreHost,
        directory: &str,
        project: &str,
        branch: &str,
        revision: &str,
        config: &str,
    ) -> Result<Value> {
        // bind 只核对实际工程与分支，不登记 retain、作业或授权。
        let _source = self.jobs.bind(host, directory, project, branch)?;
        routes::Scope::read(host, project, branch, revision, config)?.capabilities(host)
    }

    pub(crate) fn status(&self, job_id: &str) -> Result<JobState> {
        self.jobs.read(job_id)
    }

    pub(crate) fn reconcile(
        &mut self,
        host: &mut CoreHost,
        directory: &str,
        project_id: &str,
        branch_id: &str,
    ) -> Result<()> {
        if self.pending.is_some() {
            return Err("BUSY".into());
        }
        let source = self.jobs.bind(host, directory, project_id, branch_id)?;
        self.jobs.reconcile(host, &source)
    }

    pub(crate) fn prepare(
        &mut self,
        host: &mut CoreHost,
        input: Prepare<'_>,
        cancel: &CancelHandle,
    ) -> Result<Prepared> {
        cancel.check()?;
        let route = input.selection.map_or(Ok(Route::Base), Selection::route)?;
        let options = json!({"targetProfileId":"h5-v1","targetRulesetHash":route.ruleset(),"exportConfigDocumentId":input.config_id,
            "buildType":"debug","includeSourceMaps":false,"signingCredentialRef":null});
        let grant_scope = GrantScope {
            generation: input.generation,
            project_id: input.project_id,
            branch_id: input.branch_id,
        };
        if let Some(pending) = &self.pending {
            if pending.prepare_request_id != input.prepare_request_id {
                return Err("BUSY".into());
            }
            if pending.capture_request_id != input.capture_request_id
                || pending.options != options
                || pending.selection.as_ref() != input.selection
                || pending.prepared.snapshot["projectId"] != input.project_id
                || pending.prepared.snapshot["branchId"] != input.branch_id
                || pending.prepared.snapshot["headRevision"] != input.expected_revision
                || pending.grant_generation != input.generation
                || pending.owner_hwnd != input.owner_hwnd
                || pending.grant_token != input.grant_token
                || pending.draft != input.draft
                || pending.jobs_source.project_dir != self.projects.join(input.directory)
                || !Arc::ptr_eq(&pending.grants, &input.grants)
            {
                return Err("IDEMPOTENCY_CONFLICT".into());
            }
            input
                .grants
                .claim(
                    input.grant_token,
                    grant_scope,
                    input.owner_hwnd,
                    &pending.prepared.plan_id,
                )
                .map_err(output)?;
            return Ok(pending.prepared.clone());
        }

        cancel.update(Progress::Preparing);
        if !uuid_text(input.config_id) {
            return Err("INVALID_MESSAGE".into());
        }
        let installation = route.load(host)?;
        let source = self
            .jobs
            .bind(host, input.directory, input.project_id, input.branch_id)?;
        let config = if let Some(selection) = input.selection {
            let config = routes::Scope::read(
                host,
                input.project_id,
                input.branch_id,
                input.expected_revision,
                input.config_id,
            )?;
            if selection.selection_hash != config.selection_hash(route, &installation)? {
                return Err("H5_ROUTE_SELECTION_STALE".into());
            }
            Some(config)
        } else {
            None
        };
        let plan_id = Uuid::new_v4().to_string();
        let claim = input
            .grants
            .claim(input.grant_token, grant_scope, input.owner_hwnd, &plan_id)
            .map_err(output)?;
        let capture = (|| {
            self.jobs.reconcile(host, &source)?;
            cancel.check()?;
            self.jobs.capture(
                host,
                &source,
                input.capture_request_id,
                input.expected_revision,
                input.draft.clone(),
            )
        })();
        let captured = match capture {
            Ok(captured) => captured,
            Err(error) => {
                input.grants.revoke_claim(&claim);
                return Err(error);
            }
        };
        if captured.snapshot["schemaCatalogHash"] != PUBLIC_E || cancel.cancelled() {
            input.grants.revoke_claim(&claim);
            self.jobs.cancel_capture(host, &source, &captured)?;
            return Err(if cancel.cancelled() {
                "CANCELLED"
            } else {
                "PROFILE_UNAVAILABLE"
            }
            .into());
        }
        let job = match self.jobs.prepare(
            host,
            &source,
            &captured,
            input.prepare_request_id,
            &options,
            claim.scope_hash(),
            route,
            input.selection,
        ) {
            Ok(job) => job,
            Err(error) => {
                input.grants.revoke_claim(&claim);
                // retain 结果未知时，原始意图仍附在作业上，留待原请求对账。
                let _ = self.jobs.cancel_capture(host, &source, &captured);
                return Err(error);
            }
        };
        let attached = self.prepare_bridge(
            host,
            &source,
            &job,
            &options,
            &plan_id,
            &claim,
            &installation,
            route,
            input.selection,
            config.as_ref(),
            cancel,
        );
        let (bridge, reply, prepared) = match attached {
            Ok(ready) => ready,
            Err(error) => {
                input.grants.revoke_claim(&claim);
                self.jobs.finish(
                    host,
                    &source,
                    &job,
                    if cancel.cancelled() {
                        Disposition::Cancelled
                    } else {
                        Disposition::Failed
                    },
                )?;
                return Err(error);
            }
        };
        self.pending = Some(Pending {
            prepared: prepared.clone(),
            capture_request_id: input.capture_request_id,
            prepare_request_id: input.prepare_request_id,
            grant_generation: input.generation.into(),
            owner_hwnd: input.owner_hwnd,
            grant_token: input.grant_token.into(),
            draft: input.draft,
            options,
            selection: input.selection.cloned(),
            expires_from: Instant::now(),
            prepare_reply: reply,
            jobs_source: source,
            job,
            bridge,
            installation,
            grants: input.grants,
            claim,
        });
        cancel.update(Progress::Prepared);
        Ok(prepared)
    }

    fn prepare_bridge(
        &mut self,
        host: &CoreHost,
        source: &Source,
        job: &FixedJob,
        options: &Value,
        plan_id: &str,
        claim: &ClaimedGrant,
        installation: &Installation,
        route: Route,
        selection: Option<&Selection>,
        config: Option<&routes::Scope>,
        cancel: &CancelHandle,
    ) -> Result<(Bridge, Reply, Prepared)> {
        let module = text(&installation.binding["compilerModule"]["sha256"])?;
        self.jobs.hold_bridge(source, job)?;
        let mut bridge = Bridge::open(
            host,
            module,
            &source.project_dir,
            &self.jobs.artifact_root(),
            &job.snapshot,
            Uuid::parse_str(&job.consumer_id).map_err(|_| bad())?,
        )?;
        if let Some(row) = &installation.audio_compile_row {
            let binding = json!({"routeId":row["routeId"],"targetRulesetHash":row["targetRulesetHash"],
                "installationProjectionHash":installation.projection_hash(),"buildBindingHash":hash(&installation.binding_bytes),
                "compilerBuild":row["compilerBuild"],"profileHash":row["runtimeProfileHash"],"cookerBuild":row["cookerBuild"]});
            let cooker = installation.read_wav_cooker()?;
            let artifact_root = self.jobs.artifact_root();
            let job_id = job.job_id.clone();
            bridge.bind_webaudio(&binding, move |request, wav, metadata, cancelled| {
                Slot::cook_webaudio(
                    &artifact_root,
                    &job_id,
                    &cooker,
                    request,
                    wav,
                    metadata,
                    cancelled,
                )
            })?;
        }
        let _track = cancel.track(&bridge);
        cancel.check()?;
        let reply = bridge.prepare(Uuid::new_v4(), options)?;
        cancel.check()?;
        let (config_version, diagnostics) = prepared_reply(&reply, job, options, installation)?;
        let data = &reply.value["data"];
        if let Some(config) = config {
            if config.version_id != config_version
                || data["sourceClosure"]["entrySceneId"] != config.entry_scene_id
            {
                return Err("EXPORT_VIEW_STALE".into());
            }
        }
        let generation = json!({"projectionHash":installation.projection_hash(),"launchPolicy":installation.launch_policy(),
            "packagerModule":installation.binding["packagerModule"],"packagerBuildHash":installation.binding["packagerBuildHash"],
            "bindingHash":hash(&installation.binding_bytes)});
        let component_set_hash = hash(&digest_json(&generation)?);
        let mut plan = json!({"schema":"gg-native-h5-plan/1","route":route.id(),"planId":plan_id,"jobId":job.job_id,
            "kind":"game_export","snapshot":job.snapshot,"profileId":"h5-v1","options":options,
            "sourceClosureHash":data["sourceClosureHash"],"sourceClosure":data["sourceClosure"],"configVersion":config_version,
            "componentSetHash":component_set_hash,"binding":installation.binding,"installation":generation,
            "bridgePlanId":data["planId"],"bridgePlanHash":data["planHash"],"diagnostics":diagnostics,
            "outputScopeHash":claim.scope_hash(),"target":claim.target_projection(),"inputCapability":"desktop-keyboard",
            "stages":["prepare","compile","package","publish"]});
        if let Some(selection) = selection {
            plan["h5Selection"] = json!(selection);
        }
        let plan_hash = self.jobs.freeze_plan(source, job, &plan)?;
        let prepared = Prepared {
            job_id: job.job_id.clone(),
            plan_id: plan_id.into(),
            plan_hash,
            snapshot: job.snapshot.clone(),
            config_version,
            route_id: route.id(),
            diagnostics,
        };
        Ok((bridge, reply, prepared))
    }

    pub(crate) fn cancel(&mut self, host: &mut CoreHost, plan_id: &str) -> Result<()> {
        if self
            .pending
            .as_ref()
            .is_none_or(|p| p.prepared.plan_id != plan_id)
        {
            return Err("NOT_READY".into());
        }
        let Pending {
            bridge,
            jobs_source,
            job,
            grants,
            claim,
            ..
        } = self.pending.take().ok_or("NOT_READY")?;
        drop(bridge);
        grants.revoke_claim(&claim);
        self.jobs
            .finish(host, &jobs_source, &job, Disposition::Cancelled)
    }

    pub(crate) fn close(&mut self, host: &mut CoreHost) -> Result<()> {
        if let Some(Pending {
            bridge,
            jobs_source,
            job,
            grants,
            claim,
            ..
        }) = self.pending.take()
        {
            drop(bridge);
            grants.revoke_claim(&claim);
            self.jobs
                .finish(host, &jobs_source, &job, Disposition::Cancelled)?;
        }
        Ok(())
    }

    pub(crate) fn start(
        &mut self,
        host: &mut CoreHost,
        plan_id: &str,
        plan_hash: &str,
        cancel: &CancelHandle,
    ) -> Result<Completed> {
        let Some(pending) = self.pending.as_ref() else {
            let state = self.jobs.plan_status(plan_id, plan_hash)?;
            if state.state == "SUCCEEDED" {
                let evidence = state.publish_evidence.ok_or("JOB_STORE_CORRUPT")?;
                let receipt = OutputReceipt {
                    target: serde_json::from_value(evidence["target"].clone())
                        .map_err(|_| bad())?,
                    directory_id: serde_json::from_value(evidence["directoryId"].clone())
                        .map_err(|_| bad())?,
                    manifest_hash: text(&evidence["manifestHash"])?.into(),
                };
                return Ok(Completed {
                    job_id: state.job_id,
                    receipt,
                    route_id: state.route_id,
                });
            }
            return Err(match state.publish_state.as_deref() {
                Some("unknown" | "submitting") => "RESULT_UNKNOWN",
                Some("conflict") => "OUTPUT_CONFLICT",
                _ => "NOT_READY",
            }
            .into());
        };
        if pending.prepared.plan_id != plan_id || pending.prepared.plan_hash != plan_hash {
            return Err("PLAN_STALE".into());
        }
        if !pending.prepared.ready() {
            return Err("NOT_READY".into());
        }
        self.jobs.live(host, &pending.jobs_source)?;
        if pending.expires_from.elapsed() >= PLAN_AGE {
            self.jobs.expire_plan(&pending.job.job_id)?;
            self.cancel(host, plan_id)?;
            return Err("PLAN_STALE".into());
        }
        if cancel.cancelled() {
            self.cancel(host, plan_id)?;
            return Err("CANCELLED".into());
        }

        let Pending {
            jobs_source,
            job,
            bridge,
            installation,
            grants,
            claim,
            prepare_reply,
            options,
            prepared,
            ..
        } = self.pending.take().ok_or("NOT_READY")?;
        let running = self.run(
            host,
            &jobs_source,
            &job,
            bridge,
            &installation,
            &grants,
            &claim,
            &prepare_reply,
            &options,
            plan_id,
            plan_hash,
            cancel,
        );
        grants.revoke_claim(&claim);
        // run 拥有 bridge，已等待 native 与隔离 worker 结束后才释放 Core 的 artifact owner。
        let disposition = match &running {
            Ok(_) => Disposition::Succeeded,
            Err(error) if error == "CANCELLED" || cancel.cancelled() => Disposition::Cancelled,
            Err(_) => Disposition::Failed,
        };
        let finalized = self.jobs.finish(host, &jobs_source, &job, disposition);
        if let Err(error) = finalized {
            // 已回读且已持久的成功回执仍代表成功。消费者释放按旧请求另外对账。
            if running.is_err() || !self.completed_effect(&job.job_id) {
                return Err(error);
            }
        }
        cancel.update(Progress::Complete);
        running.map(|receipt| Completed {
            job_id: job.job_id,
            receipt,
            route_id: prepared.route_id,
        })
    }

    fn run(
        &mut self,
        host: &CoreHost,
        source: &Source,
        job: &FixedJob,
        mut bridge: Bridge,
        installation: &Installation,
        grants: &OutputGrants,
        claim: &ClaimedGrant,
        prepare: &Reply,
        options: &Value,
        plan_id: &str,
        plan_hash: &str,
        cancel: &CancelHandle,
    ) -> Result<OutputReceipt> {
        let route = Route::from_ruleset(text(&options["targetRulesetHash"])?)?;
        let active = route.load(host).map_err(|_| "PLAN_STALE")?;
        if active.binding_bytes != installation.binding_bytes
            || active.root != installation.root
            || active.projection_hash() != installation.projection_hash()
            || active.launch_policy() != installation.launch_policy()
        {
            return Err("PLAN_STALE".into());
        }
        drop(active);
        let mut output_lease = grants.start(claim).map_err(output)?;
        self.jobs.start_plan(source, job, plan_id, plan_hash)?;
        cancel.update(Progress::Compiling);
        let data_prepare = &prepare.value["data"];
        let execute = {
            let _track = cancel.track(&bridge);
            cancel.check()?;
            bridge.execute(
                Uuid::new_v4(),
                text(&data_prepare["planId"])?,
                text(&data_prepare["planHash"])?,
            )?
        };
        drop(bridge);
        cancel.check()?;
        if route == Route::WebAudio {
            data(&execute, &["artifact", "diagnostics", "sourceResultHash"])?;
            valid(hash_text(&execute.value["data"]["sourceResultHash"]))?;
        } else {
            data(&execute, &["artifact", "diagnostics"])?;
        }
        valid(execute.value["data"]["diagnostics"] == json!([]))?;
        let artifact = &execute.value["data"]["artifact"];
        let artifact_root = self.jobs.artifact_root();
        let mut slot = Slot::new(&artifact_root, &job.job_id)?;
        let blocks = slot.stage_artifact(
            &artifact_root,
            artifact,
            &data_prepare["compilerBuild"],
            &job.snapshot["schemaCatalogHash"],
            installation
                .audio_compile_row
                .as_ref()
                .map(|row| &row["runtimeProfileHash"]),
            execute.value["data"].get("sourceResultHash"),
        )?;
        self.jobs
            .compiled(source, job, artifact, &blocks, slot.attempt())?;

        cancel.update(Progress::Packaging);
        let proof_hash = slot.package(
            installation,
            artifact,
            &blocks,
            prepare,
            &execute,
            &cancel.0.cancelled,
        )?;
        cancel.check()?;
        let site = slot.site();
        let manifest_hash = if route == Route::WebAudio {
            webaudio_site::verify(
                &site,
                &slot.staged_artifact(artifact)?,
                installation,
                artifact,
            )?
        } else {
            let config_version = data_prepare["sourceClosure"]["documents"]
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .find(|d| d["documentId"] == options["exportConfigDocumentId"])
                .ok_or_else(bad)?["versionId"]
                .clone();
            let expected = json!({"snapshot.schemaCatalogHash":job.snapshot["schemaCatalogHash"],"manifestHash":job.snapshot["manifestHash"],
            "exportConfigVersion":config_version,"sourceClosureHash":data_prepare["sourceClosureHash"],
            "compilerBuild":data_prepare["compilerBuild"],"packagerBuildHash":installation.binding["packagerBuildHash"],
            "runtimePairHash":installation.binding["runtimePairDescriptorHash"],"targetRulesetHash":route.ruleset(),
            "resolvedOptionsHash":hash(&digest_json(options)?),"resolvedOptions":options,"artifactManifestHash":artifact["manifestHash"],
            "planHash":data_prepare["planHash"],"prepareReplySha256":hash(&prepare.bytes),"executeReplySha256":hash(&execute.bytes)});
            let verified = h5_receipt::verify_site(&site, &expected, &installation.binding_bytes)
                .map_err(|_| "H5_SITE_INTEGRITY")?;
            site_payload::verify(
                &site,
                installation,
                artifact,
                &blocks,
                &verified.files,
                &proof_hash,
            )?;
            verified.file_manifest_sha256
        };
        self.jobs.packaged(source, job, &manifest_hash, (route == Route::WebAudio).then(||
            json!({"routeId":route.id(),"planHash":plan_hash,"fileManifestHash":manifest_hash,
                "compileProofHash":proof_hash,"sourceResultHash":execute.value["data"]["sourceResultHash"],
                "artifactManifestHash":artifact["manifestHash"],"attemptId":slot.attempt()})))?;
        cancel.check()?;

        cancel.update(Progress::Publishing);
        let result = output_lease.publish(
            &site,
            &manifest_hash,
            || cancel.cancelled(),
            |event| {
                match event {
                    CommitEvent::Planned {
                        target,
                        manifest_hash,
                    } => self.jobs.publish_prepared(
                        source,
                        job,
                        &json!({"target":target,"manifestHash":manifest_hash}),
                    ),
                    CommitEvent::Submitting {
                        target,
                        staged_id,
                        manifest_hash,
                    } => self.jobs.publish_submitting(
                        source,
                        job,
                        &json!({"target":target,"manifestHash":manifest_hash,"stagedId":staged_id}),
                    ),
                    CommitEvent::Known(receipt) => {
                        self.jobs.publish_known(source, job, &receipt.projection())
                    }
                }
                .map_err(|_| OutputError::Journal)
            },
        );
        if matches!(result, Err(OutputError::Conflict)) {
            self.jobs.publish_conflict(source, job)?;
        }
        if result.is_err()
            && self
                .jobs
                .read(&job.job_id)
                .is_ok_and(|s| matches!(s.publish_state.as_deref(), Some("submitting" | "unknown")))
        {
            slot.retain();
        }
        result.map_err(output)
    }

    pub(crate) fn list_recovery(
        &mut self,
        host: &mut CoreHost,
        directory: &str,
        project_id: &str,
        branch_id: &str,
    ) -> Result<Vec<JobState>> {
        if self.pending.is_some() {
            return Err("BUSY".into());
        }
        let source = self.jobs.bind(host, directory, project_id, branch_id)?;
        self.jobs.reconcile(host, &source)?;
        self.jobs.list_recovery(&source)
    }

    pub(crate) fn abandon_recovery(
        &mut self,
        host: &mut CoreHost,
        directory: &str,
        project_id: &str,
        branch_id: &str,
        job_id: &str,
    ) -> Result<()> {
        if self.pending.is_some() {
            return Err("BUSY".into());
        }
        let source = self.jobs.bind(host, directory, project_id, branch_id)?;
        self.jobs.reconcile(host, &source)?;
        self.jobs.abandon_recovery(host, &source, job_id)?;
        if let Ok(Some(attempt)) = self.jobs.work_attempt(job_id) {
            let _ = Slot::discard_reconciled(&self.jobs.artifact_root(), job_id, &attempt);
        }
        Ok(())
    }

    fn completed_effect(&self, job_id: &str) -> bool {
        self.jobs.read(job_id).is_ok_and(|state| {
            state.state == "SUCCEEDED" && state.publish_state.as_deref() == Some("known")
        })
    }

    pub(crate) fn recover(
        &mut self,
        host: &mut CoreHost,
        input: Recovery<'_>,
    ) -> Result<Completed> {
        if self.pending.is_some() {
            return Err("BUSY".into());
        }
        let source = self.jobs.bind(
            host,
            input.directory,
            input.scope.project_id,
            input.scope.branch_id,
        )?;
        self.jobs.reconcile(host, &source)?;
        let prior = self.jobs.read(input.job_id)?;
        if prior.publish_state.as_deref() != Some("unknown") {
            return Err("NOT_READY".into());
        }
        let evidence = prior.publish_evidence.ok_or("RESULT_UNKNOWN")?;
        let target: EffectTarget =
            serde_json::from_value(evidence["target"].clone()).map_err(|_| "RESULT_UNKNOWN")?;
        let staged: DirectoryId =
            serde_json::from_value(evidence["stagedId"].clone()).map_err(|_| "RESULT_UNKNOWN")?;
        let manifest_hash = text(&evidence["manifestHash"])?;
        let receipt = input
            .grants
            .recover(
                input.grant_token,
                input.scope,
                input.owner_hwnd,
                &target,
                &staged,
                manifest_hash,
            )
            .map_err(output)?;
        if let Err(error) =
            self.jobs
                .recover_publication(host, &source, input.job_id, &receipt.projection())
        {
            if !self.completed_effect(input.job_id) {
                return Err(error);
            }
        }
        if let Ok(Some(attempt)) = self.jobs.work_attempt(input.job_id) {
            let _ = Slot::discard_reconciled(&self.jobs.artifact_root(), input.job_id, &attempt);
        }
        Ok(Completed {
            job_id: input.job_id.into(),
            receipt,
            route_id: prior.route_id,
        })
    }
}
