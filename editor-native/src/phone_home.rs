//! Android 竖屏 SUR-ST-001。系统绘制状态栏和手势栏，内容坐标使用逻辑点。
use super::{Editor, Target};
use crate::project::Action;
use egui::{self, Align2, Color32, FontId, Rect, RichText, Stroke, StrokeKind, pos2, vec2};

const INK: Color32 = Color32::from_rgb(23, 43, 77);
const MUTED: Color32 = Color32::from_rgb(106, 123, 147);
const BORDER: Color32 = Color32::from_rgb(226, 233, 242);
const BLUE: Color32 = Color32::from_rgb(36, 107, 238);
const CANVAS: Color32 = Color32::from_rgb(245, 247, 251);

fn glyph(ui: &egui::Ui, texture: egui::TextureId, index: usize, center: egui::Pos2, tint: Color32) {
    let u = index as f32 / 8.;
    ui.painter().image(
        texture,
        Rect::from_center_size(center, vec2(24., 24.)),
        Rect::from_min_max(pos2(u, 0.), pos2(u + 0.125, 1.)),
        tint,
    );
}

fn icon_button(
    ui: &mut egui::Ui,
    glyphs: egui::TextureId,
    index: usize,
    name: &str,
    enabled: bool,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(44., 44.), egui::Sense::click());
        glyph(
            ui,
            glyphs,
            index,
            rect.center(),
            if enabled { INK } else { MUTED },
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
        response.on_hover_text(name).clicked()
    })
    .inner
}

impl Editor {
    pub(super) fn phone_home(&mut self, ui: &mut egui::Ui) {
        let c = self.map_copy;
        let glyphs = self
            .phone_icons
            .get_or_insert_with(|| {
                let mask = include_bytes!("map_assets/手机工作台导航.alpha");
                let pixels = mask.iter().map(|a| Color32::from_white_alpha(*a)).collect();
                ui.ctx().load_texture(
                    "phone-project-navigation",
                    egui::ColorImage::new([192, 24], pixels),
                    egui::TextureOptions::LINEAR,
                )
            })
            .id();
        let selected = self
            .view
            .projects
            .iter()
            .find(|p| p.directory == self.project_choice);
        let can_open = selected.is_some_and(|p| p.issue.is_none()) && self.available && !self.busy;
        let title = selected.map_or("GameGen", |p| p.title.as_str()).to_owned();
        let mut route = None;
        let mut more_projects = false;
        egui::Panel::top("phone-header")
            .exact_size(70.)
            .frame(egui::Frame::NONE.fill(Color32::WHITE).inner_margin(6))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if icon_button(ui, glyphs, 0, c.t("aBack"), self.home_details || self.show_project_create) {
                        self.home_details = false;
                        self.show_project_create = false;
                    }
                    ui.label(RichText::new(title).size(17.).strong().color(INK));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, glyphs, 2, c.t("pPreferences"), !self.busy) {
                            self.components = Some(Default::default());
                        }
                        if icon_button(ui, glyphs, 1, c.t("hTitle"), can_open) {
                            route = Some(Target::Versions);
                        }
                    });
                });
            });
        egui::Panel::bottom("phone-destinations")
            .exact_size(48.)
            .frame(egui::Frame::NONE.fill(Color32::WHITE))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                let width = ui.available_width() / 5.;
                ui.horizontal(|ui| {
                    for (index, label) in ["navChat", "mScene", "navGraph", "navAssets", "mMore"]
                        .into_iter()
                        .enumerate()
                    {
                        let enabled = index == 4 || ((1..=3).contains(&index) && can_open);
                        let tint = if index == 4 { BLUE } else { MUTED };
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(width, 48.), egui::Sense::click());
                        glyph(
                            ui,
                            glyphs,
                            index + 3,
                            pos2(rect.center().x, rect.top() + 22.),
                            tint,
                        );
                        ui.painter().text(
                            pos2(rect.center().x, rect.top() + 39.),
                            Align2::CENTER_CENTER,
                            c.t(label),
                            FontId::proportional(11.),
                            tint,
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                enabled,
                                index == 4,
                                c.t(label),
                            )
                        });
                        if enabled && response.clicked() {
                            match index {
                                1 => route = Some(Target::Project),
                                2 => route = Some(Target::Graph),
                                3 => route = Some(Target::Assets),
                                4 => self.home_details = !self.home_details,
                                _ => {}
                            }
                        }
                    }
                });
            });
        if !self.home_details && !self.show_project_create {
            egui::Panel::bottom("phone-open")
                .frame(egui::Frame::NONE.fill(CANVAS).inner_margin(egui::Margin {
                    left: 16, right: 16, top: 16, bottom: 24,
                }))
                .show(ui, |ui| {
                    let create = self.view.projects.is_empty();
                    let response = ui.add_enabled(
                        (create && self.available && !self.busy) || can_open,
                        egui::Button::new((
                            egui::Atom::grow(),
                            RichText::new(c.t(if create { "pCreate" } else { "pOpen" }))
                                .color(Color32::WHITE),
                            egui::Atom::grow(),
                        ))
                        .fill(BLUE)
                        .corner_radius(9)
                        .min_size(vec2(ui.available_width(), 44.)),
                    );
                    if response.clicked() {
                        if create {
                            self.show_project_create = true;
                        } else {
                            route = Some(Target::Project);
                        }
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(CANVAS).inner_margin(egui::Margin::symmetric(16, 10)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("phone-project-body")
                    .show(ui, |ui| {
                        if self.home_details || self.show_project_create {
                            self.projects(ui);
                            return;
                        }
                        ui.label(RichText::new(c.t("pDesk")).size(20.).strong().color(INK));
                        ui.label(RichText::new(c.t("pSubtitle")).size(11.).color(MUTED));
                        ui.add_space(16.);
                        egui::Frame::new()
                            .fill(Color32::WHITE)
                            .corner_radius(11)
                            .inner_margin(14)
                            .stroke(Stroke::new(1., BORDER))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new(c.t("pRecent")).strong().size(14.).color(INK),
                                );
                                ui.label(RichText::new(c.t("mRecentHint")).size(11.).color(MUTED));
                                ui.add_space(12.);
                                let query = self.search_projects.to_lowercase();
                                let mut rows = self
                                    .view
                                    .projects
                                    .iter()
                                    .filter(|r| {
                                        r.title.to_lowercase().contains(&query)
                                            || r.directory.to_lowercase().contains(&query)
                                    })
                                    .collect::<Vec<_>>();
                                rows.sort_by(|a, b| {
                                    if self.sort_by_name {
                                        a.title.cmp(&b.title)
                                    } else {
                                        b.modified.cmp(&a.modified)
                                    }
                                    .then_with(|| a.directory.cmp(&b.directory))
                                });
                                egui::ScrollArea::vertical()
                                    .id_salt("phone-recent-cards")
                                    .max_height(199.)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if rows.is_empty() {
                                            ui.weak(c.t(if query.is_empty() {
                                                "pEmpty"
                                            } else {
                                                "pNoMatches"
                                            }));
                                        }
                                        ui.spacing_mut().item_spacing = vec2(12., 12.);
                                        for (row_index, pair) in rows.chunks(2).enumerate() {
                                            ui.columns(2, |cols| {
                                                for (col, p) in pair.iter().enumerate() {
                                                    let ui = &mut cols[col];
                                                    let variant = (row_index * 2 + col) % 3;
                                                    let active = self.project_choice == p.directory;
                                                    let (r, response) = ui.allocate_exact_size(
                                                        vec2(ui.available_width(), 118.),
                                                        egui::Sense::click(),
                                                    );
                                                    ui.painter().rect(
                                                        r,
                                                        9,
                                                        Color32::WHITE,
                                                        Stroke::new(
                                                            1.,
                                                            if active { BLUE } else { BORDER },
                                                        ),
                                                        StrokeKind::Inside,
                                                    );
                                                    let thumb = Rect::from_min_size(
                                                        r.min + vec2(8., 8.),
                                                        vec2((r.width() - 16.).max(1.), 66.),
                                                    );
                                                    let (bg, ink) = [
                                                        (Color32::from_rgb(223, 237, 240), BLUE),
                                                        (
                                                            Color32::from_rgb(229, 240, 231),
                                                            Color32::from_rgb(0, 134, 110),
                                                        ),
                                                        (
                                                            Color32::from_rgb(237, 240, 250),
                                                            Color32::from_rgb(121, 98, 212),
                                                        ),
                                                    ][variant];
                                                    ui.painter().rect_filled(thumb, 5, bg);
                                                    ui.painter().image(
                                                        self.home_icons[8 + variant].id(),
                                                        Rect::from_center_size(
                                                            thumb.center(),
                                                            vec2(34., 34.),
                                                        ),
                                                        Rect::from_min_max(
                                                            pos2(0., 0.),
                                                            pos2(1., 1.),
                                                        ),
                                                        ink,
                                                    );
                                                    ui.painter().with_clip_rect(r.shrink(8.)).text(
                                                        r.min + vec2(12., 97.),
                                                        Align2::LEFT_CENTER,
                                                        &p.title,
                                                        FontId::proportional(12.),
                                                        INK,
                                                    );
                                                    response.widget_info(|| {
                                                        egui::WidgetInfo::selected(
                                                            egui::Role::Button,
                                                            true,
                                                            active,
                                                            &p.title,
                                                        )
                                                    });
                                                    if response.clicked() {
                                                        self.project_choice = p.directory.clone();
                                                    }
                                                }
                                            });
                                        }
                                        if self.view.more_projects
                                            && ui.button(c.t("pMore")).clicked()
                                        {
                                            more_projects = true;
                                        }
                                    });
                            });
                        ui.add_space(12.);
                        egui::Frame::new()
                            .fill(Color32::WHITE)
                            .corner_radius(9)
                            .inner_margin(8)
                            .stroke(Stroke::new(1., BORDER))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.strong(c.t("mProperties"));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.link(c.t("pAllProperties")).clicked() {
                                                self.home_details = true;
                                            }
                                            if ui.link(c.t("pCreate")).clicked() {
                                                self.show_project_create = true;
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(9.);
                        ui.label(RichText::new(c.t("pSearch")).size(12.).color(MUTED));
                        ui.add_sized(
                            [ui.available_width(), 40.],
                            crate::editor_text::field(
                                egui::TextEdit::singleline(&mut self.search_projects),
                                false,
                            ),
                        );
                        if !self.notice.is_empty() {
                            ui.weak(&self.notice);
                        }
                    });
            });
        if let Some(target) = route {
            self.home_target = Some(target);
            self.open_project(self.project_choice.clone(), self.read_only);
        } else if more_projects {
            self.send(Action::MoreProjects);
        }
    }
}
