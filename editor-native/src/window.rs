use crate::project::{self, Action, Snapshot, Update};
use crate::{
    map_copy,
    map_workspace::{self, MapContext, ReviewIntent, Workspace},
};
use eframe::egui;
use std::{path::PathBuf, sync::mpsc};

#[cfg(not(target_os = "android"))]
pub fn run(bundle: PathBuf, projects: PathBuf) -> Result<(), String> {
    open(
        bundle,
        projects,
        eframe::NativeOptions {
            viewport: window_chrome::viewport(),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        },
    )
}

pub(crate) fn open(
    bundle: PathBuf,
    projects: PathBuf,
    options: eframe::NativeOptions,
) -> Result<(), String> {
    eframe::run_native(
        "GameGen",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "android")]
            crate::android_entry::attach_window(&cc.egui_ctx);
            map_workspace::install_fonts(&cc.egui_ctx);
            let map_copy = map_copy::Copy::for_projects(&projects);
            cc.egui_ctx.set_theme(egui::Theme::Light);
            apply_theme(&cc.egui_ctx, map_copy);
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
                project_create: Default::default(),
                illustrations: Default::default(),
                show_project_create: false,
                pending_open: None,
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
                versions: None,
                title_glyphs: window_chrome::load_glyphs(&cc.egui_ctx),
                home_icons: Vec::new(),
                #[cfg(target_os = "android")]
                phone_icons: None,
                home_target: None,
                components: None,
                search_projects: String::new(),
                sort_by_name: false,
                home_details: false,
                project_choice: String::new(),
            };
            app.send(Action::Refresh);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}

#[path = "project_home.rs"]
mod project_home;
#[path = "project_create.rs"]
mod project_create;
#[path = "window_chrome.rs"]
mod window_chrome;
struct Editor {
    versions: Option<crate::versions::Panel>,
    title_glyphs: egui::TextureHandle,
    home_icons: Vec<egui::TextureHandle>,
    #[cfg(target_os = "android")]
    phone_icons: Option<egui::TextureHandle>,
    home_target: Option<project_home::Target>,
    components: Option<crate::component_panel::Panel>,
    search_projects: String,
    sort_by_name: bool,
    home_details: bool,
    project_choice: String,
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
    project_create: project_create::Form,
    illustrations: project_create::Illustrations,
    show_project_create: bool,
    /// 已发出打开请求、尚未收到回执的工程目录，用来把 Core 的只读拒绝落到对应提示。
    pending_open: Option<String>,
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
            self.notice = self.map_copy.t("pService").into();
            if self.map.is_some() {
                self.map_notice = Some(self.notice.clone());
            }
        }
    }
    fn open_versions(&mut self) {
        self.view.history = Default::default();
        self.view.version_diff = None;
        self.versions = Some(Default::default());
        self.send(Action::Versions(crate::versions::Page::First));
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
            if let Some(panel) = &mut self.versions {
                panel.receive(&update.view, &update.result);
            }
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
            if update.result.is_err() {
                self.home_target = None;
            }
            // 读写打开被格式原因拒绝时，保留原工程并进入新建页的「此工程只能读取」状态。
            if let (Some(directory), Err(error)) = (self.pending_open.take(), &update.result) {
                let (read_only, unsupported) = (
                    error.contains("FORMAT_UPGRADE_REQUIRED"),
                    error.contains("UNSUPPORTED_FORMAT") || error.contains("SNAPSHOT_FORMAT_UNSUPPORTED"),
                );
                if read_only || unsupported {
                    self.project_create = Default::default();
                    self.project_create.legacy = Some(project_create::LegacyProject {
                        directory,
                        can_read: read_only,
                    });
                    self.show_project_create = true;
                    self.home_details = false;
                }
            }
            self.available = update.available;
            self.view = update.view;
            if self.show_project_create && update.result.is_ok() && self.view.project_id.is_some() {
                self.show_project_create = false;
                self.home_details = false;
                self.project_create = Default::default();
            }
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
                    self.notice = format!("{} · {error}", self.map_copy.t("pError"));
                    if self.map.is_some() {
                        self.map_notice = Some(self.notice.clone());
                    }
                }
            }
            if let Some(error) = update.refresh_error {
                self.notice = format!(
                    "{}  {} · {error}",
                    self.notice,
                    self.map_copy.t("pRefreshError")
                );
                if self.map.is_some() {
                    self.map_notice = Some(self.notice.clone());
                }
            }
        }
    }
    fn projects(&mut self, ui: &mut egui::Ui) {
        if self.show_project_create {
            self.project_creation(ui);
            return;
        }
        let c = self.map_copy;
        ui.horizontal(|ui| {
            ui.heading(c.t("pDesk"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(c.t("pCreate")).clicked() {
                    self.show_project_create = true;
                }
                if ui
                    .add_sized([128., 34.], egui::Button::new(c.t("pAllProperties")))
                    .clicked()
                {
                    self.home_details = !self.home_details;
                }
            });
        });
        ui.add_space(4.);
        ui.weak(c.t("pSubtitle"));
        ui.add_space(2.);
        let mut open = None;
        let list = |this: &mut Self, ui: &mut egui::Ui, open: &mut Option<String>| {
            let search = this.search_projects.to_lowercase();
            let mut results = this
                .view
                .projects
                .iter()
                .filter(|p| {
                    p.title.to_lowercase().contains(&search)
                        || p.directory.to_lowercase().contains(&search)
                })
                .collect::<Vec<_>>();
            results.sort_by(|a, b| {
                if !this.sort_by_name && a.modified != b.modified {
                    return b.modified.cmp(&a.modified);
                }
                a.title
                    .cmp(&b.title)
                    .then_with(|| a.directory.cmp(&b.directory))
            });
            ui.label(
                egui::RichText::new(c.t(if this.sort_by_name {
                    "pLocal"
                } else {
                    "pRecent"
                }))
                .size(16.)
                .strong(),
            );
            ui.weak(c.t("pFind"));
            ui.add_space(12.);
            if results.is_empty() {
                ui.label(c.t(if search.is_empty() {
                    "pEmpty"
                } else {
                    "pNoMatches"
                }));
                if search.is_empty() && ui.button(c.t("pCreate")).clicked() {
                    this.show_project_create = true;
                }
            }
            egui::ScrollArea::vertical()
                .id_salt("projects-grid")
                .max_height((ui.available_height() - 60.).max(96.))
                .show(ui, |ui| {
                    let columns = if ui.available_width() >= 660. {
                        3
                    } else if ui.available_width() >= 410. {
                        2
                    } else {
                        1
                    };
                    let colors = [
                        egui::Color32::from_rgb(223, 237, 240),
                        egui::Color32::from_rgb(229, 240, 231),
                        egui::Color32::from_rgb(237, 240, 250),
                    ];
                    for (index, batch) in results.chunks(columns).enumerate() {
                        ui.columns(columns, |cols| {
                            for (i, row) in batch.iter().enumerate() {
                                let col = &mut cols[i];
                                let thumb = colors[(index * columns + i) % colors.len()];
                                let selected = row.directory == this.project_choice;
                                let surface = egui::Frame::new()
                                    .fill(egui::Color32::WHITE)
                                    .stroke(egui::Stroke::new(
                                        1.,
                                        if selected {
                                            egui::Color32::from_rgb(36, 107, 238)
                                        } else {
                                            egui::Color32::from_rgb(226, 233, 242)
                                        },
                                    ))
                                    .corner_radius(9)
                                    .inner_margin(8);
                                let frame = surface.show(col, |ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width(), 66.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(rect, 5, thumb);
                                    let variant = (index * columns + i) % 3;
                                    if let Some(icon) = this.home_icons.get(8 + variant) {
                                        ui.painter().image(
                                            icon.id(),
                                            egui::Rect::from_center_size(
                                                rect.center(),
                                                egui::vec2(32., 32.),
                                            ),
                                            egui::Rect::from_min_max(
                                                egui::pos2(0., 0.),
                                                egui::pos2(1., 1.),
                                            ),
                                            [
                                                egui::Color32::from_rgb(36, 107, 238),
                                                egui::Color32::from_rgb(0, 134, 110),
                                                egui::Color32::from_rgb(121, 98, 212),
                                            ][variant],
                                        );
                                    }
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(&row.title).size(13.))
                                            .truncate(),
                                    );
                                });
                                let response = col
                                    .interact(
                                        frame.response.rect,
                                        col.scope_id().with(&row.directory),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_text(&row.directory);
                                response.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::Button,
                                        true,
                                        selected,
                                        &row.title,
                                    )
                                });
                                if response.clicked() {
                                    this.project_choice = row.directory.clone();
                                }
                                if response.double_clicked() {
                                    *open = Some(row.directory.clone());
                                }
                            }
                        });
                    }
                });
            if this.view.more_projects && ui.button(c.t("pMore")).clicked() {
                this.send(Action::MoreProjects);
            }
        };
        ui.add_space(16.);
        let details = |this: &mut Self, ui: &mut egui::Ui, open: &mut Option<String>| {
            egui::Frame::new()
                .fill(egui::Color32::WHITE)
                .inner_margin(16)
                .corner_radius(12)
                .stroke(egui::Stroke::new(
                    1.,
                    egui::Color32::from_rgb(226, 233, 242),
                ))
                .show(ui, |ui| {
                    ui.set_min_height(if ui.available_width() > 230. {
                        652.
                    } else {
                        0.
                    });
                    ui.strong(c.t("pProperties"));
                    ui.weak(c.t("pDesk"));
                    ui.separator();
                    ui.add_space(8.);
                    ui.label(c.t("pSearch"));
                    ui.add_sized(
                        [ui.available_width(), 40.],
                        crate::editor_text::field(
                            egui::TextEdit::singleline(&mut this.search_projects)
                                .desired_width(ui.available_width()),
                            false,
                        ),
                    );
                    ui.add_space(12.);
                    ui.label(c.t("pSort"));
                    egui::ComboBox::from_id_salt("projects-sort")
                        .width(ui.available_width())
                        .selected_text(c.t(if this.sort_by_name {
                            "pDocName"
                        } else {
                            "pModified"
                        }))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut this.sort_by_name, false, c.t("pModified"));
                            ui.selectable_value(&mut this.sort_by_name, true, c.t("pDocName"));
                        });
                    ui.add_space(12.);
                    ui.label(c.t("pLocation"));
                    ui.label(
                        egui::RichText::new(this.projects_root.display().to_string()).size(12.),
                    );
                    ui.add_space(12.);
                    ui.label(c.t("pSelected"));
                    let chosen = this
                        .view
                        .projects
                        .iter()
                        .find(|p| p.directory == this.project_choice)
                        .map_or(c.t("pPick"), |p| p.title.as_str());
                    egui::ComboBox::from_id_salt("project-picker")
                        .width(ui.available_width())
                        .selected_text(chosen)
                        .show_ui(ui, |ui| {
                            for row in &this.view.projects {
                                ui.selectable_value(
                                    &mut this.project_choice,
                                    row.directory.clone(),
                                    &row.title,
                                );
                            }
                        });
                    if let Some(p) = this
                        .view
                        .projects
                        .iter()
                        .find(|p| p.directory == this.project_choice)
                    {
                        if let Some(rev) = &p.revision {
                            ui.label(format!("{} {rev}", c.t("pRevision")));
                        }
                        if let Some(e) = &p.issue {
                            ui.colored_label(ui.visuals().error_fg_color, e);
                        }
                    }
                    ui.add_space(12.);
                    ui.checkbox(&mut this.read_only, c.t("pReadonly"));
                    ui.add_space(if ui.available_width() > 230. {
                        110.
                    } else {
                        12.
                    });
                    let width = ui.available_width();
                    if ui
                        .add_sized([width, 36.], egui::Button::new(c.t("pAllProperties")))
                        .clicked()
                    {
                        this.home_details = !this.home_details;
                    }
                    if ui
                        .add_enabled(
                            !this.project_choice.is_empty(),
                            egui::Button::new(
                                egui::RichText::new(c.t("pOpen")).color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(36, 107, 238))
                            .min_size(egui::vec2(width, 38.)),
                        )
                        .clicked()
                    {
                        *open = Some(this.project_choice.clone());
                    }
                });
            if this.home_details {
                egui::Window::new(c.t("pAllProperties"))
                    .collapsible(false)
                    .show(ui.ctx(), |ui| {
                        if ui.button(c.t("aReload")).clicked() {
                            this.send(Action::Refresh);
                        }
                        if ui.button(c.t("pCreate")).clicked() {
                            this.show_project_create = true;
                            this.home_details = false;
                        }
                        if ui.button(c.t("aBack")).clicked() {
                            this.home_details = false;
                        }
                    });
            }
        };
        if ui.available_width() > 760. {
            let width = (ui.available_width() - 312.).max(380.);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    egui::Frame::new()
                        .fill(egui::Color32::WHITE)
                        .corner_radius(12)
                        .inner_margin(18)
                        .stroke(egui::Stroke::new(
                            1.,
                            egui::Color32::from_rgb(226, 233, 242),
                        ))
                        .show(ui, |ui| {
                            ui.set_width(width - 38.);
                            ui.set_min_height((ui.available_height() - 74.).clamp(280., 582.));
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                list(self, ui, &mut open)
                            });
                        });
                    ui.add_space(16.);
                    egui::Frame::new()
                        .fill(egui::Color32::WHITE)
                        .inner_margin(16)
                        .corner_radius(9)
                        .stroke(egui::Stroke::new(
                            1.,
                            egui::Color32::from_rgb(226, 233, 242),
                        ))
                        .show(ui, |ui| {
                            ui.set_width(width - 34.);
                            ui.horizontal(|ui| {
                                if let Some(icon) = self.home_icons.get(13) {
                                    ui.add(
                                        egui::Image::new((icon.id(), egui::vec2(18., 18.)))
                                            .tint(egui::Color32::from_rgb(36, 107, 238)),
                                    );
                                }
                                ui.label(c.t("pSubtitle"));
                            });
                            ui.weak(c.t("pLocalHint"));
                        });
                });
                ui.add_space(8.);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 2.).max(220.));
                    details(self, ui, &mut open);
                });
            });
        } else {
            list(self, ui, &mut open);
            ui.add_space(12.);
            details(self, ui, &mut open);
        }
        if let Some(directory) = open {
            self.open_project(directory, self.read_only);
        }
    }
    /// 打开请求记下目录；Core 以格式原因拒绝时新建页才能指出是哪个工程只能读取。
    fn open_project(&mut self, directory: String, read_only: bool) {
        if !self.busy {
            self.pending_open = Some(directory.clone());
        }
        self.send(Action::Open(directory, read_only));
    }
    fn documents(&mut self, ui: &mut egui::Ui) {
        ui.heading(&self.view.name);
        ui.label(format!(
            "{} {}",
            self.map_copy.t("pRevision"),
            self.view.head
        ));
        if self.view.read_only {
            ui.label(self.map_copy.t("pProtected"));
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
            ui.label(self.map_copy.t("pPickDoc"));
            return;
        };
        ui.heading(
            doc["body"]["name"]
                .as_str()
                .unwrap_or(self.map_copy.t("pDocument")),
        );
        ui.weak(format!(
            "{}  ·  v{}",
            doc["kind"].as_str().unwrap_or(""),
            doc["schemaVersion"]
        ));
        ui.separator();
        if doc["body"]["name"].is_string() {
            ui.label(self.map_copy.t("pDocName"));
            ui.add_enabled(
                !self.view.read_only,
                crate::editor_text::field(
                    egui::TextEdit::singleline(&mut self.draft).desired_width(360.0),
                    false,
                ),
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
                self.map_copy.t("pEntities")
            } else {
                self.map_copy.t("pNodes")
            });
            if rows.is_empty() {
                ui.label(self.map_copy.t("pNoObjects"));
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (id, item) in rows {
                    ui.horizontal(|ui| {
                        ui.label(
                            item["name"]
                                .as_str()
                                .or_else(|| item["type"].as_str())
                                .unwrap_or(self.map_copy.t("pObject")),
                        );
                        ui.weak(id);
                    });
                }
            });
        }
    }
}

fn apply_theme(ctx: &egui::Context, copy: map_copy::Copy) {
    #[cfg(target_os = "android")]
    crate::android_fonts::apply(ctx, copy.locale());
    // 区域字体来自操作系统；按钮和正文沿用设计中的字级和间距。
    let family = if cfg!(windows) {
        let name = match copy.locale() {
            1 | 2 => "zh",
            3 => "ja",
            4 => "ko",
            _ => "latin",
        };
        egui::FontFamily::Name(format!("map-{name}-0").into())
    } else {
        egui::FontFamily::Proportional
    };
    ctx.global_style_mut(|style| {
        for (key, size) in [
            (egui::TextStyle::Heading, 23.),
            (egui::TextStyle::Body, 13.),
            (egui::TextStyle::Button, 13.),
            (egui::TextStyle::Small, 11.),
        ] {
            style
                .text_styles
                .insert(key, egui::FontId::new(size, family.clone()));
        }
        style.spacing.item_spacing = egui::vec2(8., 8.);
        style.visuals.widgets.inactive.bg_stroke =
            egui::Stroke::new(1., egui::Color32::from_rgb(226, 233, 242));
        style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
        style.spacing.button_padding = egui::vec2(12., 6.);
        style.visuals.panel_fill = egui::Color32::from_rgb(245, 247, 251);
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(237, 244, 255);
        style.visuals.selection.stroke.color = egui::Color32::from_rgb(36, 107, 238);
        style.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_rgb(23, 43, 77);
    });
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("theme-locale"), copy.locale()));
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
        if ui
            .ctx()
            .data(|d| d.get_temp::<usize>(egui::Id::unique("theme-locale")))
            != Some(self.map_copy.locale())
        {
            apply_theme(ui.ctx(), self.map_copy);
        }
        let protected = (self.busy && !self.map_inspecting)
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
            || self.map.as_ref().is_some_and(Workspace::blocks_close);
        #[cfg(target_os = "android")]
        if crate::android_entry::take_back()
            || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack))
        {
            if self
                .exports
                .as_mut()
                .is_some_and(|panel| panel.dismiss_overlay())
            {
                ui.ctx().request_repaint();
            } else if protected {
                self.notice = self
                    .map_copy
                    .t(if self.busy { "pBusy" } else { "pDirty" })
                    .into();
            } else if self.components.take().is_some()
                || self.versions.take().is_some()
                || self.graph.take().is_some()
                || self.assets.take().is_some()
                || self.exports.take().is_some()
                || self.map.take().is_some()
            {
                ui.ctx().request_repaint();
            } else if self.view.project_id.is_some() {
                self.send(Action::Close);
            } else if self.show_project_create {
                self.show_project_create = false;
                ui.ctx().request_repaint();
            } else if self.home_details {
                self.home_details = false;
            } else {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if ui.ctx().input(|i| i.viewport().close_requested()) && protected {
            // 窗口退出前保留未提交草稿，用户可保存或明确放弃。
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = if self.busy {
                self.map_copy.t("pBusy")
            } else {
                self.map_copy.t("pDirty")
            }
            .into();
            if self.map.is_some() {
                self.map_notice = Some(self.notice.clone());
            }
        }
        // 所有编辑页共用一个顶层窗口，工程切换和返回工作台都沿用实际窗口状态。
        let project_title = self
            .view
            .project_id
            .as_ref()
            .map(|_| self.view.name.as_str());
        window_chrome::show(ui, self.map_copy, project_title, &self.title_glyphs);
        if let Some(panel) = self.versions.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::versions::Intent::Run(a) => self.send(a),
                crate::versions::Intent::Back => self.versions = None,
                crate::versions::Intent::Stay => {}
            }
            return;
        }
        if let Some(panel) = self.components.as_mut() {
            if egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| panel.show(ui, self.map_copy, &self.projects_root))
                .inner
            {
                self.components = None;
            }
            return;
        }
        if let Some(panel) = self.exports.as_mut() {
            #[cfg(all(windows, target_arch = "x86_64"))]
            let hwnd = {
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                match _frame.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => 0,
                }
            };
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(
                        ui,
                        self.map_copy,
                        &self.view,
                        self.busy,
                        #[cfg(all(windows, target_arch = "x86_64"))]
                        hwnd,
                    )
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
        if !open {
            self.show_home(ui);
            return;
        }
        if let Some(target) = self.home_target.take() {
            self.navigate(target, ui.ctx());
            ui.ctx().request_repaint();
        }
        let dirty = self.dirty();
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("GameGen");
                egui::ComboBox::from_id_salt("editor-language")
                    .selected_text(map_copy::LANGUAGES[self.map_copy.locale()])
                    .show_ui(ui, |ui| {
                        for (i, label) in map_copy::LANGUAGES.iter().enumerate() {
                            if ui
                                .selectable_label(i == self.map_copy.locale(), *label)
                                .clicked()
                                && let Err(e) = self.map_copy.select(i, &self.projects_root)
                            {
                                self.notice = e;
                            }
                        }
                    });
                if ui
                    .add_enabled(
                        !dirty && !self.busy,
                        egui::Button::new(self.map_copy.t("sComponents")),
                    )
                    .clicked()
                {
                    self.components = Some(Default::default());
                }
                if open {
                    ui.separator();
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("hTitle")),
                        )
                        .clicked()
                    {
                        self.open_versions();
                    }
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
                            egui::Button::new(self.map_copy.t("aSave")),
                        )
                        .clicked()
                    {
                        self.send(Action::Rename(self.draft.clone()));
                    }
                    if ui
                        .add_enabled(
                            dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("aDiscard")),
                        )
                        .clicked()
                    {
                        self.draft = self.saved_name().to_owned();
                    }
                    if ui
                        .add_enabled(
                            writable && !dirty && self.view.undo,
                            egui::Button::new(self.map_copy.t("aUndo")),
                        )
                        .clicked()
                    {
                        self.send(Action::Undo);
                    }
                    if ui
                        .add_enabled(
                            writable && !dirty && self.view.redo,
                            egui::Button::new(self.map_copy.t("aRedo")),
                        )
                        .clicked()
                    {
                        self.send(Action::Redo);
                    }
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("aReload")),
                        )
                        .clicked()
                    {
                        self.send(Action::Refresh);
                    }
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("pClose")),
                        )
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
