//! 窗口线程选择外部目录。作业线程独占 Core、固定快照和持久化状态。
use crate::{
    core_host::CoreHost,
    h5_export::{
        CancelHandle, Completed, ExportWorker, Prepare, Prepared, Progress, Recovery, Route,
        Selection,
    },
    h5_output::{GrantScope, OutputGrants},
    h5_save::{DraftChoice, JobState},
    map_copy::Copy,
    project::{Action, Snapshot},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Default)]
pub(crate) struct State {
    roots: Vec<PathBuf>,
    reason: String,
    plan: Option<Prepared>,
    receipt: Option<(String, String, &'static str)>,
    recovery: Vec<JobState>,
    capabilities: Option<CapabilityView>,
}

#[derive(Clone)]
struct CapabilityView {
    project: String,
    branch: String,
    revision: String,
    config: String,
    result: Result<serde_json::Value, String>,
}

impl CapabilityView {
    fn matches(&self, view: &Snapshot, config: &str) -> bool {
        view.project_id.as_deref() == Some(self.project.as_str())
            && view.branch_id.as_deref() == Some(self.branch.as_str())
            && view.head == self.revision
            && config == self.config
    }
}

pub(crate) enum Command {
    Inspect(String),
    Prepare {
        config: String,
        selection: Option<Selection>,
        grant: Grant,
        cancel: CancelHandle,
    },
    Start {
        id: String,
        hash: String,
        cancel: CancelHandle,
    },
    Cancel(String),
    Recover {
        id: String,
        grant: Grant,
    },
    Abandon(String),
}

pub(crate) struct Grant {
    table: Arc<OutputGrants>,
    token: String,
    generation: String,
    owner: isize,
    project: String,
    branch: String,
    revision: String,
}

pub(crate) fn inspect(
    service: &mut Option<ExportWorker>,
    host: &mut CoreHost,
    root: &Path,
    view: &mut Snapshot,
) {
    view.h5.capabilities = None;
    let result = (|| {
        if service.is_none() {
            *service = Some(ExportWorker::open(host, root)?);
        }
        let worker = service.as_mut().ok_or("H5_COMPONENT_REQUIRED")?;
        let p = view.project_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        let b = view.branch_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        if view.h5.plan.is_none() {
            worker.reconcile(host, &view.directory, p, b)?;
            view.h5.recovery = worker.list_recovery(host, &view.directory, p, b)?;
        }
        worker.protected_roots()
    })();
    match result {
        Ok(roots) => {
            view.h5.roots = roots;
            view.h5.reason.clear();
        }
        Err(e) => {
            view.h5.roots.clear();
            view.h5.reason = e;
        }
    }
}

pub(crate) fn execute(
    worker: &mut ExportWorker,
    host: &mut CoreHost,
    view: &mut Snapshot,
    action: Command,
) -> Result<String, String> {
    let p = view.project_id.as_deref().ok_or("PROJECT_REQUIRED")?;
    let b = view.branch_id.as_deref().ok_or("PROJECT_REQUIRED")?;
    let validate = |g: &Grant| {
        if view.read_only || g.project != p || g.branch != b || g.revision != view.head {
            Err("EXPORT_VIEW_STALE".to_owned())
        } else {
            Ok(())
        }
    };
    fn receipt(view: &mut State, done: Completed) {
        view.receipt = Some((done.job_id, done.receipt.manifest_hash, done.route_id));
        view.plan = None;
    }
    fn refresh_after_route_error(view: &mut State, code: &str) {
        if matches!(
            code,
            "PLAN_STALE"
                | "EXPORT_VIEW_STALE"
                | "H5_ROUTE_SELECTION_STALE"
                | "H5_COMPONENT_REQUIRED"
                | "H5_INSTALLATION_INVALID"
        ) {
            view.capabilities = None;
        }
    }
    match action {
        Command::Inspect(config) => {
            let result = worker.capabilities(host, &view.directory, p, b, &view.head, &config);
            view.h5.capabilities = Some(CapabilityView {
                project: p.into(),
                branch: b.into(),
                revision: view.head.clone(),
                config,
                result,
            });
        }
        Command::Prepare {
            config,
            selection,
            grant,
            cancel,
        } => {
            validate(&grant)?;
            view.h5.receipt = None;
            // 导出按钮仅在全部编辑已保存时启用。选目录在捕获之前，取消选择不会留作业。
            let result = worker.prepare(
                host,
                Prepare {
                    directory: &view.directory,
                    project_id: p,
                    branch_id: b,
                    expected_revision: &grant.revision,
                    config_id: &config,
                    selection: selection.as_ref(),
                    grant_token: &grant.token,
                    owner_hwnd: grant.owner,
                    generation: &grant.generation,
                    grants: grant.table,
                    draft: DraftChoice::Committed {
                        draft_set_id: Uuid::new_v4(),
                        generation: 0,
                        commit_request_ids: vec![],
                    },
                    capture_request_id: Uuid::new_v4(),
                    prepare_request_id: Uuid::new_v4(),
                },
                &cancel,
            );
            match result {
                Ok(plan) => view.h5.plan = Some(plan),
                Err(code) => {
                    refresh_after_route_error(&mut view.h5, &code);
                    return Err(code);
                }
            }
        }
        Command::Start { id, hash, cancel } => {
            let job = view.h5.plan.as_ref().ok_or("NOT_READY")?.job_id.clone();
            match worker.start(host, &id, &hash, &cancel) {
                Ok(done) => receipt(&mut view.h5, done),
                Err(e) => {
                    refresh_after_route_error(&mut view.h5, &e);
                    if worker.status(&job).is_ok_and(|s| s.state != "PREPARED") {
                        view.h5.plan = None;
                        view.h5.recovery = worker.list_recovery(host, &view.directory, p, b)?;
                    }
                    return Err(e);
                }
            }
        }
        Command::Cancel(id) => {
            worker.cancel(host, &id)?;
            view.h5.plan = None;
        }
        Command::Recover { id, grant } => {
            validate(&grant)?;
            let done = worker.recover(
                host,
                Recovery {
                    directory: &view.directory,
                    scope: GrantScope {
                        project_id: p,
                        branch_id: b,
                        generation: &grant.generation,
                    },
                    owner_hwnd: grant.owner,
                    grant_token: &grant.token,
                    grants: &grant.table,
                    job_id: &id,
                },
            )?;
            receipt(&mut view.h5, done);
            view.h5.recovery = worker.list_recovery(host, &view.directory, p, b)?;
        }
        Command::Abandon(id) => {
            worker.abandon_recovery(host, &view.directory, p, b, &id)?;
            view.h5.recovery = worker.list_recovery(host, &view.directory, p, b)?;
        }
    }
    Ok(String::new())
}

pub(crate) struct Panel {
    grants: Arc<OutputGrants>,
    generation: String,
    owner: isize,
    leaf: String,
    destination: PathBuf,
    cancel: CancelHandle,
    message: String,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            grants: Arc::new(OutputGrants::new()),
            generation: Uuid::new_v4().to_string(),
            owner: 0,
            leaf: "GameGen-H5".into(),
            destination: PathBuf::new(),
            cancel: CancelHandle::default(),
            message: String::new(),
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel.request();
        self.grants.revoke_owner(self.owner, &self.generation);
    }
}
impl Panel {
    pub(crate) fn active(view: &Snapshot) -> bool {
        view.h5.plan.is_some()
    }

    fn select(&mut self, view: &Snapshot, leaf: &str) -> Result<Option<Grant>, String> {
        let p = view.project_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        let b = view.branch_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        let roots = view
            .h5
            .roots
            .iter()
            .map(PathBuf::as_path)
            .collect::<Vec<_>>();
        let scope = GrantScope {
            generation: &self.generation,
            project_id: p,
            branch_id: b,
        };
        let selection = self
            .grants
            .select(self.owner, scope, leaf, &roots)
            .map_err(|e| e.code().to_owned())?;
        Ok(selection.map(|s| {
            self.destination = s.display_path;
            Grant {
                table: self.grants.clone(),
                token: s.output_grant,
                generation: self.generation.clone(),
                owner: self.owner,
                project: p.into(),
                branch: b.into(),
                revision: view.head.clone(),
            }
        }))
    }
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        copy: Copy,
        view: &Snapshot,
        config: Option<&str>,
        busy: bool,
        hwnd: isize,
    ) -> Option<Action> {
        self.owner = hwnd;
        let mut action = None;
        ui.separator();
        if let Some((_, hash, _)) = &view.h5.receipt {
            ui.strong(copy.t("h5Created"));
            ui.monospace(hash);
        }
        if !self.message.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.message);
        }
        if busy {
            let key = match self.cancel.progress() {
                Progress::Preparing | Progress::Prepared => "h5Prepare",
                Progress::Compiling => "h5Compiling",
                Progress::Packaging => "h5Packaging",
                Progress::Publishing => "h5Publishing",
                Progress::Complete => "h5Created",
            };
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(copy.t(key));
                if ui.button(copy.t("aCancel")).clicked() {
                    self.cancel.request();
                }
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(150));
            return None;
        }
        if let Some(plan) = &view.h5.plan {
            ui.strong(copy.t("h5Review"));
            ui.label(self.destination.to_string_lossy().as_ref());
            ui.label(format!(
                "{} {}",
                copy.t("pRevision"),
                plan.snapshot["headRevision"].as_str().unwrap_or("")
            ));
            ui.monospace(&plan.config_version);
            for d in &plan.diagnostics {
                ui.label(d["code"].as_str().unwrap_or("ARTIFACT_DIAGNOSTIC"));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(plan.ready(), egui::Button::new(copy.t("h5Build")))
                    .clicked()
                {
                    self.cancel = CancelHandle::default();
                    action = Some(Command::Start {
                        id: plan.plan_id.clone(),
                        hash: plan.plan_hash.clone(),
                        cancel: self.cancel.clone(),
                    });
                }
                if ui.button(copy.t("aCancel")).clicked() {
                    action = Some(Command::Cancel(plan.plan_id.clone()));
                }
            });
            return action.map(Action::H5);
        }
        if !view.h5.reason.is_empty() {
            ui.weak(copy.t("h5Component"))
                .on_hover_text(&view.h5.reason);
            return None;
        }
        for job in &view.h5.recovery {
            ui.label(format!("{} · {}", copy.t("h5Recover"), job.job_id));
            if let Some(leaf) = job
                .publish_evidence
                .as_ref()
                .and_then(|e| e["target"]["leaf"].as_str())
                && matches!(
                    job.publish_state.as_deref(),
                    Some("submitting" | "unknown" | "known")
                )
                && ui.button(copy.t("h5Choose")).clicked()
            {
                match self.select(view, leaf) {
                    Ok(Some(grant)) => {
                        action = Some(Command::Recover {
                            id: job.job_id.clone(),
                            grant,
                        })
                    }
                    Ok(None) => {}
                    Err(e) => self.message = e,
                }
            } else if job.recovery == "awaiting_grant"
                && matches!(job.publish_state.as_deref(), None | Some("prepared"))
                && ui.button(copy.t("aCancel")).clicked()
            {
                action = Some(Command::Abandon(job.job_id.clone()));
            }
        }
        // 使用已确认画板上的原按钮和原因区域。新版档位控件交付后再呈现第二条路线。
        let mut primary_available = false;
        if let Some(config) = config.filter(|_| !view.read_only) {
            match view
                .h5
                .capabilities
                .as_ref()
                .filter(|state| state.matches(view, config))
            {
                None if action.is_none() => {
                    return Some(Action::H5(Command::Inspect(config.to_owned())));
                }
                Some(state) => match &state.result {
                    Ok(reply) => {
                        let primary = &reply["routes"][0];
                        primary_available = primary["routeId"] == Route::Base.id()
                            && primary["status"] == "available";
                        if let Some(reason) = primary["reasonCode"].as_str() {
                            ui.weak(copy.t("h5Component")).on_hover_text(reason);
                        }
                    }
                    Err(code) => {
                        ui.weak(copy.t("h5Component")).on_hover_text(code);
                    }
                },
                None => {}
            }
        }
        ui.label(copy.t("h5Folder"));
        ui.text_edit_singleline(&mut self.leaf);
        if ui
            .add_enabled(
                primary_available && !self.leaf.is_empty(),
                egui::Button::new(copy.t("h5Choose")),
            )
            .clicked()
        {
            self.message.clear();
            let leaf = self.leaf.clone();
            match self.select(view, &leaf) {
                Ok(Some(grant)) => {
                    self.cancel = CancelHandle::default();
                    action = Some(Command::Prepare {
                        config: config.unwrap().into(),
                        selection: None,
                        grant,
                        cancel: self.cancel.clone(),
                    });
                }
                Ok(None) => {}
                Err(e) => self.message = e,
            }
        }
        action.map(Action::H5)
    }
}
