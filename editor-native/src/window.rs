use crate::project::{self, Action, Snapshot, Update};
use crate::{
    map_copy,
    map_workspace::{self, MapContext, ReviewIntent, Workspace},
};
use eframe::egui;
use std::{path::PathBuf, sync::mpsc};

pub fn run(bundle: PathBuf, projects: PathBuf) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 960.0])
            .with_min_inner_size([390.0, 390.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "GameGen",
        options,
        Box::new(move |cc| {
            map_workspace::install_fonts(&cc.egui_ctx);
            let map_copy = map_copy::Copy::for_projects(&projects);
            let projects_root = projects.clone();
            let (commands, updates, worker) =
                project::connect(bundle, projects, cc.egui_ctx.clone());
            let mut app = Editor {
                commands: Some(commands),
                worker: Some(worker),
                updates,
                view: Snapshot::default(),
                available: false,
                busy: false,
                map_inspecting: false,
                map_adopting: false,
                new_name: String::new(),
                read_only: false,
                draft: String::new(),
                notice: String::new(),
                map_notice: None,
                projects_root,
                map_copy,
                map: None,
                assets: None,
                graph: None,
                exports: None,
            };
            app.send(Action::Refresh);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}

struct Editor {
    exports: Option<crate::export_panel::ExportPanel>,
    graph: Option<crate::graph_panel::GraphPanel>,
    assets: Option<crate::asset_panel::AssetPanel>,
    projects_root: PathBuf,
    map_copy: map_copy::Copy,
    map: Option<Workspace>,
    commands: Option<mpsc::Sender<Action>>,
    worker: Option<std::thread::JoinHandle<()>>,
    updates: mpsc::Receiver<Update>,
    view: Snapshot,
    available: bool,
    busy: bool,
    map_inspecting: bool,
    map_adopting: bool,
    new_name: String,
    read_only: bool,
    draft: String,
    notice: String,
    map_notice: Option<String>,
}

impl Editor {
    fn send(&mut self, action: Action) {
        if self.busy {
            return;
        }
        let inspecting = matches!(action, Action::InspectMap { .. });
        let adopting = matches!(action, Action::AdoptMap { .. });
        self.busy = self
            .commands
            .as_ref()
            .is_some_and(|tx| tx.send(action).is_ok());
        self.map_inspecting = self.busy && inspecting;
        self.map_adopting = self.busy && adopting;
        if inspecting {
            self.view.map_observation = None;
            return;
        }
        if !self.busy {
            self.notice = "工程服务已关闭".into();
            if self.map.is_some() {
                self.map_notice = Some(self.notice.clone());
            }
        }
    }
    fn saved_name(&self) -> &str {
        self.view
            .selected
            .as_ref()
            .and_then(|d| d["body"]["name"].as_str())
            .unwrap_or("")
    }
    fn dirty(&self) -> bool {
        self.view.selected.is_some() && self.draft != self.saved_name()
    }
    fn receive(&mut self) {
        while let Ok(update) = self.updates.try_recv() {
            if let Some(panel) = &mut self.exports {
                panel.receive(&update.view, &update.result);
            }
            if let Some(panel) = &mut self.graph {
                panel.receive(&update.view, &update.result);
            }
            if let Some(panel) = &mut self.assets {
                panel.receive(&update.view, &update.result);
            }
            let adopting = std::mem::take(&mut self.map_adopting);
            self.busy = false;
            self.available = update.available;
            self.view = update.view;
            // 只读查询保留编辑内容和最近的写入回执；其结果只更新采用状态。
            if std::mem::take(&mut self.map_inspecting) {
                if let (Some(map), Some(observation)) = (&mut self.map, &self.view.map_observation)
                {
                    map.finish_inspection(observation, &self.view.head);
                }
                continue;
            }
            match update.result {
                Ok(status) => {
                    if adopting && let Some(map) = &mut self.map {
                        map.record_adoption(&status);
                    }
                    self.map_notice = None;
                    self.notice = status;
                    self.draft = self.saved_name().to_owned();
                }
                Err(error) => {
                    self.notice = format!("操作未完成 · {error}");
                    if self.map.is_some() {
                        self.map_notice = Some(self.notice.clone());
                    }
                }
            }
            if let Some(error) = update.refresh_error {
                self.notice = format!("{}  工程视图读取失败 · {error}", self.notice);
                if self.map.is_some() {
                    self.map_notice = Some(self.notice.clone());
                }
            }
        }
    }
    fn projects(&mut self, ui: &mut egui::Ui) {
        ui.heading("工程");
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.label("新工程名称");
            ui.text_edit_singleline(&mut self.new_name);
            let name = self.new_name.trim();
            if ui
                .add_enabled(
                    !name.is_empty() && name.chars().count() <= 80,
                    egui::Button::new("创建工程"),
                )
                .clicked()
            {
                self.send(Action::Create(name.to_owned()));
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("本机工程");
            if ui.button("刷新").clicked() {
                self.send(Action::Refresh);
            }
            ui.checkbox(&mut self.read_only, "只读打开");
        });
        if self.view.folders.is_empty() {
            ui.label("当前工程目录为空。");
        }
        let mut open = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for folder in &self.view.folders {
                if ui.button(folder).clicked() {
                    open = Some(folder.clone());
                }
            }
        });
        if let Some(folder) = open {
            self.send(Action::Open(folder, self.read_only));
        }
    }
    fn documents(&mut self, ui: &mut egui::Ui) {
        ui.heading(&self.view.name);
        ui.label(format!("修订 {}", self.view.head));
        if self.view.read_only {
            ui.label("只读工程");
        }
        ui.separator();
        let mut select = None;
        let clean = !self.dirty();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for doc in &self.view.documents {
                let id = doc["id"].as_str().unwrap_or("");
                let kind = doc["kind"].as_str().unwrap_or("");
                let current = self
                    .view
                    .selected
                    .as_ref()
                    .is_some_and(|d| d["documentId"] == id);
                let label = format!("{}   {}", kind, id.get(..8).unwrap_or(id));
                if ui
                    .add_enabled(clean, egui::Button::selectable(current, label))
                    .on_hover_text(id)
                    .clicked()
                {
                    select = Some(id.to_owned());
                }
            }
        });
        if let Some(id) = select {
            self.send(Action::Select(id));
        }
    }
    fn inspector(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = self.view.selected.as_ref() else {
            ui.label("请选择文档。");
            return;
        };
        ui.heading(doc["body"]["name"].as_str().unwrap_or("文档"));
        ui.weak(format!(
            "{}  ·  v{}",
            doc["kind"].as_str().unwrap_or(""),
            doc["schemaVersion"]
        ));
        ui.separator();
        if doc["body"]["name"].is_string() {
            ui.label("文档名称");
            ui.add_enabled(
                !self.view.read_only,
                egui::TextEdit::singleline(&mut self.draft).desired_width(360.0),
            );
        }
        let body = &doc["body"];
        let rows = body
            .get("entities")
            .or_else(|| body.get("nodes"))
            .and_then(|v| v.as_object());
        if let Some(rows) = rows {
            ui.separator();
            ui.strong(if body.get("entities").is_some() {
                "场景实体"
            } else {
                "图节点"
            });
            if rows.is_empty() {
                ui.label("暂无内容");
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (id, item) in rows {
                    ui.horizontal(|ui| {
                        ui.label(
                            item["name"]
                                .as_str()
                                .or_else(|| item["type"].as_str())
                                .unwrap_or("对象"),
                        );
                        ui.weak(id);
                    });
                }
            });
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // 先结束命令队列，等工作线程关闭工程、释放 Core 后再退出进程。
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.receive();
        if ui.ctx().input(|i| i.viewport().close_requested())
            && ((self.busy && !self.map_inspecting)
                || self.dirty()
                || self
                    .assets
                    .as_ref()
                    .is_some_and(crate::asset_panel::AssetPanel::dirty)
                || self
                    .graph
                    .as_ref()
                    .is_some_and(crate::graph_panel::GraphPanel::dirty)
                || self
                    .exports
                    .as_ref()
                    .is_some_and(crate::export_panel::ExportPanel::dirty)
                || self.map.as_ref().is_some_and(Workspace::blocks_close))
        {
            // 窗口退出前保留未提交草稿，用户可保存或明确放弃。
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = if self.busy {
                "请等待当前操作结束"
            } else {
                "请先保存或放弃当前修改"
            }
            .into();
            if self.map.is_some() {
                self.map_notice = Some(self.notice.clone());
            }
        }
        if let Some(panel) = self.exports.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::export_panel::Intent::Run(action) => self.send(action),
                crate::export_panel::Intent::Back => self.exports = None,
                crate::export_panel::Intent::Stay => {}
            }
            return;
        }
        if let Some(panel) = self.graph.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::graph_panel::Intent::Run(a) => self.send(a),
                crate::graph_panel::Intent::Back => self.graph = None,
                crate::graph_panel::Intent::Stay => {}
            }
            return;
        }
        if let Some(panel) = self.assets.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::asset_panel::Intent::Run(action) => self.send(action),
                crate::asset_panel::Intent::Back => self.assets = None,
                crate::asset_panel::Intent::Stay => {}
            }
            return;
        }
        if let Some(map) = self.map.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    map.show(
                        ui,
                        &mut self.map_copy,
                        MapContext {
                            project: &self.view.name,
                            revision: &self.view.head,
                            notice: self.map_notice.as_deref(),
                            available: self.available && !self.view.read_only,
                            map_registry: self.view.map_registry,
                            observation: self.view.map_observation.as_ref(),
                            inspecting: self.map_inspecting,
                            busy: self.busy && !self.map_inspecting,
                        },
                    )
                })
                .inner;
            match intent {
                ReviewIntent::Back => {
                    self.map = None;
                }
                ReviewIntent::Adopt { scope, draft } => {
                    map.invalidate_inspection();
                    self.send(Action::AdoptMap { scope, draft })
                }
                ReviewIntent::None if !self.busy => {
                    if std::mem::take(&mut map.refresh_requested) {
                        map.invalidate_inspection();
                        self.send(Action::Refresh);
                    } else if let Some((scope, token)) = map.take_inspection(
                        self.view.project_id.as_deref(),
                        self.view.branch_id.as_deref(),
                        &self.view.head,
                    ) {
                        self.send(Action::InspectMap { scope, token });
                        ui.ctx().request_repaint();
                    }
                }
                ReviewIntent::None => {}
            }
            return;
        }
        let open = self.view.project_id.is_some();
        let dirty = self.dirty();
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("GameGen");
                if open {
                    ui.separator();
                    let writable = self.available && !self.busy && !self.view.read_only;
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("xTitle")),
                        )
                        .clicked()
                    {
                        self.view.exports = None;
                        self.exports = Some(Default::default());
                        self.send(Action::ExportCatalog);
                    }
                    let selected_graph = self
                        .view
                        .selected
                        .as_ref()
                        .is_some_and(|d| d["kind"] == "graph" && d["schemaVersion"] == 2);
                    for (key, workflow) in [("gBehavior", false), ("gWorkflow", true)] {
                        if selected_graph && workflow {
                            continue;
                        }
                        let label = if selected_graph {
                            self.map_copy.t("gTitle")
                        } else {
                            self.map_copy.t(key)
                        };
                        if ui
                            .add_enabled(!dirty && !self.busy, egui::Button::new(label))
                            .clicked()
                        {
                            self.graph =
                                Some(crate::graph_panel::GraphPanel::open(&self.view, workflow));
                            self.send(Action::GraphCatalog);
                        }
                    }
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("library")),
                        )
                        .clicked()
                    {
                        self.assets = Some(crate::asset_panel::AssetPanel::default());
                        self.send(Action::Assets);
                    }
                    if let (Some(project), Some(branch)) =
                        (&self.view.project_id, &self.view.branch_id)
                        && ui
                            .add_enabled(
                                !dirty && !self.busy,
                                egui::Button::new(self.map_copy.t("map_title")),
                            )
                            .clicked()
                    {
                        self.map_notice = None;
                        self.map = Some(Workspace::open(
                            self.projects_root.clone(),
                            project.clone(),
                            branch.clone(),
                            self.view.head.clone(),
                            ui.ctx(),
                        ));
                    }
                    if ui
                        .add_enabled(
                            writable && dirty && !self.draft.trim().is_empty(),
                            egui::Button::new("保存"),
                        )
                        .clicked()
                    {
                        self.send(Action::Rename(self.draft.clone()));
                    }
                    if ui
                        .add_enabled(dirty && !self.busy, egui::Button::new("放弃修改"))
                        .clicked()
                    {
                        self.draft = self.saved_name().to_owned();
                    }
                    if ui
                        .add_enabled(
                            writable && !dirty && self.view.undo,
                            egui::Button::new("撤销"),
                        )
                        .clicked()
                    {
                        self.send(Action::Undo);
                    }
                    if ui
                        .add_enabled(
                            writable && !dirty && self.view.redo,
                            egui::Button::new("重做"),
                        )
                        .clicked()
                    {
                        self.send(Action::Redo);
                    }
                    if ui
                        .add_enabled(!dirty && !self.busy, egui::Button::new("刷新"))
                        .clicked()
                    {
                        self.send(Action::Refresh);
                    }
                    if ui
                        .add_enabled(!dirty && !self.busy, egui::Button::new("关闭工程"))
                        .clicked()
                    {
                        self.send(Action::Close);
                    }
                }
                if self.busy {
                    ui.spinner();
                }
            });
        });
        if !self.notice.trim().is_empty() {
            egui::Panel::bottom("status").show(ui, |ui| {
                ui.label(&self.notice);
            });
        }
        if open {
            egui::Panel::left("documents")
                .default_size(270.0)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!self.busy, |ui| self.documents(ui));
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_enabled_ui(self.available && !self.busy, |ui| {
                if open {
                    self.inspector(ui);
                } else {
                    self.projects(ui);
                }
            });
        });
    }
}
