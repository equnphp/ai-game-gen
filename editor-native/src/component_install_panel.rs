use crate::map_copy::Copy;
use crate::opencode_install::{
    InstallPlan, InstalledComponent, OpencodeStore, SelectionAction, SelectionPlan,
    SelectionReceipt,
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

enum Review {
    Install(PathBuf, InstallPlan),
    Select(SelectionPlan),
}
enum Task {
    Read,
    Inspect(PathBuf),
    Select(SelectionAction),
    Confirm(Review),
}
struct ResultView {
    versions: Vec<InstalledComponent>,
    selected: Option<SelectionReceipt>,
    review: Option<Review>,
}
#[derive(Default)]
pub(super) struct Panel {
    rx: Option<mpsc::Receiver<Result<ResultView, String>>>,
    state: Option<ResultView>,
    attempted: bool,
    error: String,
}
impl Panel {
    fn run(&mut self, ui: &egui::Ui, root: &Path, task: Task) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.attempted = true;
        self.error.clear();
        let ctx = ui.ctx().clone();
        let root = root.to_owned();
        std::thread::spawn(move || {
            let result = (|| {
                let store = OpencodeStore::open(&root)?;
                let review = match task {
                    Task::Read => None,
                    Task::Inspect(path) => {
                        let plan = store.plan_install(&path)?;
                        Some(Review::Install(path, plan))
                    }
                    Task::Select(action) => Some(Review::Select(store.plan_selection(action)?)),
                    Task::Confirm(Review::Install(path, plan)) => {
                        store.install(&path, &plan, &plan.plan_hash)?;
                        None
                    }
                    Task::Confirm(Review::Select(plan)) => {
                        // 当前版本只管理本机已安装组件，没有可运行的服务槽。启用服务时须由槽提供真实静止回执。
                        store.apply_selection(&plan, &plan.plan_hash, true)?;
                        None
                    }
                };
                Ok(ResultView {
                    versions: store.list_installed()?,
                    selected: store.selection()?,
                    review,
                })
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        c: Copy,
        root: &Path,
        path: &str,
        matched: bool,
    ) {
        if !self.attempted {
            self.run(ui, root, Task::Read);
        }
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok(state)) => {
                    self.state = Some(state);
                    self.rx = None;
                }
                Ok(Err(e)) => {
                    self.error = e;
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = "OPENCODE_STORE_UNAVAILABLE".into();
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    return;
                }
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        let mut next = None;
        if let Some(state) = &mut self.state {
            // 归档路径变化使原审阅失效。最终确认始终绑定当时显示给用户的计划摘要。
            if matches!(&state.review,Some(Review::Install(old,_)) if old!=Path::new(path) || !matched)
            {
                state.review = None;
            }
            if let Some(review) = &state.review {
                let (label, hash) = match review {
                    Review::Install(_, plan) => (c.t("ocInstall"), &plan.plan_hash),
                    Review::Select(plan) => (
                        c.t(match plan.action {
                            SelectionAction::Activate(_) => "ocSelect",
                            SelectionAction::Rollback(_) => "ocRollback",
                            SelectionAction::Disable => "ocDisable",
                        }),
                        &plan.plan_hash,
                    ),
                };
                ui.separator();
                ui.strong(label);
                ui.monospace(hash);
                ui.horizontal(|ui| {
                    if ui.button(c.t("aConfirm")).clicked() {
                        next = state.review.take().map(Task::Confirm);
                    }
                    if ui.button(c.t("aCancel")).clicked() {
                        state.review = None;
                    }
                });
            } else {
                ui.separator();
                if matched && ui.button(c.t("ocInstall")).clicked() {
                    next = Some(Task::Inspect(path.into()));
                }
                let current = state
                    .selected
                    .as_ref()
                    .and_then(|s| s.selected_version_hash.as_ref());
                let previous = state
                    .selected
                    .as_ref()
                    .and_then(|s| s.previous_version_hash.as_ref());
                for version in &state.versions {
                    ui.label(format!(
                        "OpenCode {} · {}",
                        version.version, version.platform
                    ));
                    ui.monospace(&version.version_hash);
                    if Some(&version.version_hash) == current {
                        ui.label(c.t("ocSelected"));
                        if ui.button(c.t("ocDisable")).clicked() {
                            next = Some(Task::Select(SelectionAction::Disable));
                        }
                    } else {
                        let rollback = Some(&version.version_hash) == previous;
                        if ui
                            .button(c.t(if rollback { "ocRollback" } else { "ocSelect" }))
                            .clicked()
                        {
                            next = Some(Task::Select(if rollback {
                                SelectionAction::Rollback(version.version_hash.clone())
                            } else {
                                SelectionAction::Activate(version.version_hash.clone())
                            }));
                        }
                    }
                }
            }
        }
        if let Some(task) = next {
            self.run(ui, root, task);
        }
    }
}
