//! 项目工作台使用 Core 返回的项目名、修订及目录，侧栏跳转打开当前所选工程。
use super::{Action, Editor, Workspace, map_copy, map_workspace};
use eframe::egui::{self, Color32, RichText};
#[cfg(target_os = "android")]
#[path = "phone_home.rs"]
pub(super) mod phone_home;

#[derive(Clone, Copy)]
pub(super) enum Target {
    Project,
    Map,
    Graph,
    Assets,
    Export,
    Versions,
}

impl Editor {
    pub(super) fn navigate(&mut self, target: Target, ctx: &egui::Context) {
        #[cfg(target_os = "android")]
        if self.project_dimension() == "3D"
            && let Some(place) = match target {
                Target::Assets => Some(crate::shell::Place::Imports),
                Target::Graph => Some(crate::shell::Place::Workflow),
                Target::Export => Some(crate::shell::Place::Publish),
                _ => None,
            }
        {
            // 手机工作台的快捷入口与工作区导航打开同一张 3D 画板。
            self.go(place, ctx);
            return;
        }
        match target {
            Target::Project => {}
            Target::Versions => self.open_versions(),
            Target::Assets => {
                self.assets = Some(Default::default());
                self.send(Action::Assets);
            }
            Target::Graph => {
                self.graph = Some(crate::graph_panel::GraphPanel::open(&self.view, true));
                self.send(Action::GraphCatalog);
            }
            Target::Export => {
                self.view.exports = None;
                self.exports = Some(Default::default());
                self.send(Action::ExportCatalog);
            }
            Target::Map => {
                if let (Some(p), Some(b)) = (&self.view.project_id, &self.view.branch_id) {
                    self.map_notice = None;
                    self.map = Some(Workspace::open(
                        self.projects_root.clone(),
                        p.clone(),
                        b.clone(),
                        self.view.head.clone(),
                        ctx,
                    ));
                }
            }
        }
    }
    pub(super) fn show_home(&mut self, ui: &mut egui::Ui) {
        if self.home_icons.is_empty() {
            self.home_icons = map_workspace::ICONS
                .iter()
                .map(|&(name, size, pixels)| {
                    let image = egui::ColorImage::new(
                        [size, size],
                        pixels
                            .iter()
                            .map(|a| Color32::from_white_alpha(*a))
                            .collect(),
                    );
                    ui.ctx()
                        .load_texture(name, image, egui::TextureOptions::LINEAR)
                })
                .collect();
        }
        #[cfg(target_os = "android")]
        if ui.available_width() < ui.available_height() {
            self.phone_home(ui);
            return;
        }
        let copy = self.map_copy;
        let wide = ui.available_width() >= 1056.;
        let mut next = None;
        if wide {
            egui::Panel::left("project-navigation")
                .exact_size(184.)
                .resizable(false)
                .frame(egui::Frame::new().fill(Color32::WHITE).inner_margin(12))
                .show(ui, |ui| {
                    ui.add_space(10.);
                    ui.horizontal(|ui| {
                        ui.add_space(0.);
                        egui::Frame::new()
                            .fill(Color32::from_rgb(36, 107, 238))
                            .corner_radius(9)
                            .inner_margin(6)
                            .show(ui, |ui| {
                                ui.add(egui::Image::new((
                                    self.home_icons[0].id(),
                                    egui::vec2(21., 21.),
                                )));
                            });
                        ui.label(RichText::new("GameGen").size(20.).strong());
                    });
                    ui.add_space(10.);
                    ui.label(
                        RichText::new("AIMETA · GAME STUDIO")
                            .size(10.)
                            .strong()
                            .color(Color32::from_rgb(106, 123, 147)),
                    );
                    ui.add_space(16.);
                    for (index, key, target) in [
                        (1, "navProject", Target::Project),
                        (3, "navMap", Target::Map),
                        (4, "navGraph", Target::Graph),
                        (5, "navAssets", Target::Assets),
                        (6, "navExport", Target::Export),
                    ] {
                        let selected = matches!(target, Target::Project);
                        let enabled = !self.busy && (selected || !self.project_choice.is_empty());
                        let image =
                            egui::Image::new((self.home_icons[index].id(), egui::vec2(19., 19.)))
                                .tint(if selected {
                                    Color32::from_rgb(36, 107, 238)
                                } else {
                                    Color32::from_rgb(106, 123, 147)
                                });
                        let button = egui::Button::image_and_text(image, copy.t(key))
                            .selected(selected)
                            .frame(selected)
                            .min_size(egui::vec2(160., 39.));
                        if ui.add_enabled(enabled, button).clicked() && !selected {
                            next = Some(target);
                        }
                    }
                    ui.separator();
                    ui.weak(copy.t("pWorkspace"));
                    if ui
                        .add_enabled(
                            !self.busy && !self.project_choice.is_empty(),
                            egui::Button::image_and_text(
                                egui::Image::new((self.home_icons[11].id(), egui::vec2(19., 19.)))
                                    .tint(Color32::from_rgb(106, 123, 147)),
                                copy.t("hTitle"),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        next = Some(Target::Versions);
                    }
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        if ui
                            .add(
                                egui::Button::image_and_text(
                                    egui::Image::new((
                                        self.home_icons[14].id(),
                                        egui::vec2(19., 19.),
                                    ))
                                    .tint(Color32::from_rgb(106, 123, 147)),
                                    copy.t("pPreferences"),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.components = Some(Default::default());
                        }
                    });
                });
        }
        egui::Panel::top("project-toolbar")
            .exact_size(if wide { 68. } else { 54. })
            .frame(egui::Frame::new().fill(Color32::WHITE).inner_margin(12))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if !wide {
                        ui.strong("GameGen");
                        ui.separator();
                    }
                    ui.add(
                        egui::Image::new((self.home_icons[12].id(), egui::vec2(18., 18.)))
                            .tint(Color32::from_rgb(106, 123, 147)),
                    );
                    if let Some(row) = self
                        .view
                        .projects
                        .iter()
                        .find(|p| p.directory == self.project_choice)
                    {
                        ui.strong(&row.title);
                        ui.label("/");
                    }
                    ui.strong(copy.t("navProject"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if wide
                            && ui
                                .add_enabled(
                                    !self.busy && !self.project_choice.is_empty(),
                                    egui::Button::new(
                                        RichText::new(copy.t("navExport")).color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(36, 107, 238))
                                    .min_size(egui::vec2(124., 38.)),
                                )
                                .clicked()
                        {
                            next = Some(Target::Export);
                        }
                        egui::ComboBox::from_id_salt("project-language")
                            .selected_text(map_copy::LANGUAGES[copy.locale()])
                            .show_ui(ui, |ui| {
                                for (i, name) in map_copy::LANGUAGES.iter().enumerate() {
                                    if ui.selectable_label(i == copy.locale(), *name).clicked()
                                        && let Err(e) = self.map_copy.select(i, &self.projects_root)
                                    {
                                        self.notice = e;
                                    }
                                }
                            });
                        if !wide && ui.button(copy.t("sComponents")).clicked() {
                            self.components = Some(Default::default());
                        }
                        if self.busy {
                            ui.spinner();
                        }
                    });
                });
            });
        if !self.notice.is_empty() {
            egui::Panel::bottom("project-result").show(ui, |ui| {
                ui.label(&self.notice);
            });
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(245, 247, 251))
                    .inner_margin(if wide { 24 } else { 12 }),
            )
            .show(ui, |ui| {
                ui.add_enabled_ui(self.available && !self.busy, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("project-body")
                        .auto_shrink([false; 2])
                        .show(ui, |ui| self.projects(ui));
                });
            });
        if let Some(target) = next {
            self.home_target = Some(target);
            self.open_project(self.project_choice.clone(), self.read_only);
        }
    }
}
