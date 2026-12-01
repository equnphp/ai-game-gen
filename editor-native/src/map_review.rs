use super::{Read, Workspace, new_id};
use crate::{
    map_adoption::{AdoptionState, Observation},
    map_copy::{Copy, LANGUAGES},
    map_draft_store::Scope,
    map_preview,
    text_map::{Binding, Draft, EXAMPLE, Preview, Tile},
};
use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Pos2, Rect, RichText, Stroke, StrokeKind, pos2, vec2,
};
use std::sync::Arc;

const INK: Color32 = Color32::from_rgb(23, 43, 77);
const MUTED: Color32 = Color32::from_rgb(106, 123, 147);
const BLUE: Color32 = Color32::from_rgb(36, 107, 238);
const BLUE_SOFT: Color32 = Color32::from_rgb(237, 244, 255);
const BG: Color32 = Color32::from_rgb(245, 247, 251);
const BORDER: Color32 = Color32::from_rgb(226, 233, 242);
const GREEN: Color32 = Color32::from_rgb(22, 129, 107);
const GREEN_SOFT: Color32 = Color32::from_rgb(232, 246, 240);

const NAV: [&str; 6] = [
    "navProject",
    "navChat",
    "navMap",
    "navGraph",
    "navAssets",
    "navExport",
];
const ICONS: [(&str, usize, &[u8]); 8] = [
    ("品牌节点", 21, include_bytes!("map_assets/品牌节点.alpha")),
    ("项目", 19, include_bytes!("map_assets/项目.alpha")),
    ("对话", 19, include_bytes!("map_assets/对话.alpha")),
    ("地图", 19, include_bytes!("map_assets/地图.alpha")),
    ("工作流", 19, include_bytes!("map_assets/工作流.alpha")),
    ("资源", 19, include_bytes!("map_assets/资源.alpha")),
    (
        "发布与导出",
        19,
        include_bytes!("map_assets/发布与导出.alpha"),
    ),
    ("语言", 19, include_bytes!("map_assets/语言.alpha")),
];

pub struct MapContext<'a> {
    pub project: &'a str,
    pub revision: &'a str,
    pub notice: Option<&'a str>,
    pub available: bool,
    pub map_registry: bool,
    pub observation: Option<&'a Observation>,
    pub inspecting: bool,
    pub busy: bool,
}

pub enum ReviewIntent {
    None,
    Back,
    Adopt { scope: Scope, draft: Draft },
}

// 使用系统已安装的字体；字体文件保留在操作系统内。
pub fn install_fonts(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let root = std::env::var_os("WINDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let mut definitions = egui::FontDefinitions::default();
        let fallback = definitions
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        for (locale, family) in [
            ("latin", "segoeui"),
            ("zh", "msyh"),
            ("ja", "YuGoth"),
            ("ko", "malgun"),
        ] {
            let files = match family {
                "msyh" => ["msyh.ttc", "msyhbd.ttc"],
                "YuGoth" => ["YuGothR.ttc", "YuGothB.ttc"],
                "malgun" => ["malgun.ttf", "malgunbd.ttf"],
                _ => ["segoeui.ttf", "segoeuib.ttf"],
            };
            for (index, file) in files.into_iter().enumerate() {
                if let Ok(bytes) = std::fs::read(root.join("Fonts").join(file)) {
                    definitions.font_data.insert(
                        format!("map-{locale}-{index}"),
                        Arc::new(egui::FontData::from_owned(bytes)),
                    );
                }
            }
        }
        for locale in ["latin", "zh", "ja", "ko"] {
            for weight in 0..=1 {
                let names = [locale, "latin", "zh", "ja", "ko"]
                    .into_iter()
                    .map(|name| format!("map-{name}-{weight}"))
                    .filter(|name| definitions.font_data.contains_key(name))
                    .fold(Vec::new(), |mut names, name| {
                        if !names.contains(&name) {
                            names.push(name);
                        }
                        names
                    });
                definitions.families.insert(
                    FontFamily::Name(format!("map-{locale}-{weight}").into()),
                    names.into_iter().chain(fallback.iter().cloned()).collect(),
                );
            }
        }
        ctx.set_fonts(definitions);
    }
    #[cfg(not(windows))]
    let _ = ctx;
}

fn font(copy: Copy, size: f32, strong: bool) -> FontId {
    if cfg!(windows) {
        let language = match copy.locale() {
            1 | 2 => "zh",
            3 => "ja",
            4 => "ko",
            _ => "latin",
        };
        FontId::new(
            size,
            FontFamily::Name(format!("map-{language}-{}", usize::from(strong)).into()),
        )
    } else {
        FontId::proportional(size)
    }
}

#[derive(Clone, Copy)]
struct Page {
    origin: Pos2,
    width: f32,
    height: f32,
    rail: f32,
}

impl Page {
    fn rect(self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.origin + vec2(x, y), vec2(w, h))
    }
    fn text(
        self,
        ui: &egui::Ui,
        copy: Copy,
        x: f32,
        baseline: f32,
        text: &str,
        size: f32,
        strong: bool,
        color: Color32,
    ) {
        ui.painter().text(
            self.origin + vec2(x, baseline - size),
            Align2::LEFT_TOP,
            text,
            font(copy, size, strong),
            color,
        );
    }
}

fn card(ui: &egui::Ui, rect: Rect, radius: u8, fill: Color32) {
    ui.painter().rect(
        rect,
        radius,
        fill,
        Stroke::new(1.0, BORDER),
        StrokeKind::Inside,
    );
}

fn button(
    ui: &mut egui::Ui,
    copy: Copy,
    area: Rect,
    label: &str,
    enabled: bool,
    style: ButtonStyle,
) -> egui::Response {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("review_button", label))
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(area));
    if !enabled {
        child.disable();
    }
    let (fill, border, color) = match style {
        ButtonStyle::Link => (Color32::TRANSPARENT, Stroke::NONE, BLUE),
        ButtonStyle::Plain => (Color32::WHITE, Stroke::new(1.0, BORDER), INK),
        ButtonStyle::Primary if enabled => (BLUE, Stroke::NONE, Color32::WHITE),
        ButtonStyle::Primary => (BLUE_SOFT, Stroke::NONE, MUTED),
    };
    child.add_sized(
        area.size(),
        egui::Button::new(
            RichText::new(label)
                .font(font(copy, 13.0, false))
                .color(color),
        )
        .corner_radius(8)
        .fill(fill)
        .stroke(border),
    )
}

enum ButtonStyle {
    Link,
    Plain,
    Primary,
}

impl Workspace {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        locale: &mut Copy,
        facts: MapContext<'_>,
    ) -> ReviewIntent {
        self.receive(facts.revision);
        ui.style_mut().visuals = egui::Visuals::light();
        let copy = *locale;
        if self.icons.is_empty() {
            self.icons = ICONS
                .iter()
                .map(|&(name, size, alpha)| {
                    let pixels = alpha
                        .iter()
                        .map(|&a| Color32::from_white_alpha(a))
                        .collect();
                    ui.ctx().load_texture(
                        name,
                        egui::ColorImage::new([size, size], pixels),
                        egui::TextureOptions::LINEAR,
                    )
                })
                .collect();
        }
        let area = ui.max_rect();
        let page = Page {
            origin: area.min,
            width: area.width(),
            height: area.height(),
            rail: if area.width() >= 1056.0 { 184.0 } else { 0.0 },
        };
        ui.painter().rect_filled(area, 0, BG);
        let mut intent = self.header(ui, page, copy, &facts);
        let content = Rect::from_min_max(pos2(area.min.x + page.rail, area.min.y + 68.0), area.max);
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(content));
        body.set_clip_rect(content);
        egui::ScrollArea::vertical()
            .id_salt("map_review_canvas")
            .auto_shrink([false; 2])
            .show(&mut body, |ui| {
                let origin = ui.min_rect().min - vec2(page.rail, 68.0);
                let scroll_page = Page { origin, ..page };
                let compact = page.width < 780.0;
                let height = if compact { 1240.0 } else { 850.0 }
                    + if self.details || self.legend_open {
                        260.0
                    } else {
                        0.0
                    };
                ui.set_min_size(vec2(content.width() - 1.0, height - 68.0));
                let next = self.review(ui, scroll_page, copy, &facts, compact);
                if !matches!(next, ReviewIntent::None) {
                    intent = next;
                }
            });
        if self.language_menu {
            egui::Area::new(egui::Id::unique("map_language_menu"))
                .order(egui::Order::Foreground)
                .fixed_pos(page.origin + vec2((page.width - 224.0).max(8.0), 58.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        for (index, name) in LANGUAGES.into_iter().enumerate() {
                            if ui
                                .selectable_label(locale.locale() == index, name)
                                .clicked()
                            {
                                self.language_menu = false;
                                if let Err(error) = locale.select(index, &self.root) {
                                    self.error = Some(("save_failed", error));
                                }
                            }
                        }
                    });
                });
        }
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.language_menu = false;
            self.confirm = false;
        }
        intent
    }

    fn header(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        copy: Copy,
        facts: &MapContext<'_>,
    ) -> ReviewIntent {
        let pane = page.rect(page.rail, 0.0, page.width - page.rail, 68.0);
        card(ui, pane, 0, Color32::WHITE);
        let mut back = false;
        if page.rail > 0.0 {
            card(
                ui,
                page.rect(0.0, 0.0, 184.0, page.height),
                0,
                Color32::WHITE,
            );
            ui.painter()
                .rect_filled(page.rect(20.0, 21.0, 33.0, 33.0), 9, BLUE);
            self.icon(ui, 0, page.rect(26.0, 27.0, 21.0, 21.0), Color32::WHITE);
            page.text(ui, copy, 64.0, 44.0, "GameGen", 20.0, true, INK);
            for (index, name) in NAV.into_iter().enumerate() {
                let y = 109.0 + 53.0 * index as f32;
                let area = page.rect(12.0, y, 160.0, 44.0);
                if index == 2 {
                    ui.painter().rect_filled(area, 8, BLUE_SOFT);
                }
                let color = if index == 2 { BLUE } else { MUTED };
                self.icon(ui, index + 1, page.rect(24.0, y + 12.0, 19.0, 19.0), color);
                page.text(
                    ui,
                    copy,
                    52.0,
                    y + 20.0,
                    copy.t(name),
                    12.0,
                    index == 2,
                    if index == 2 { BLUE } else { INK },
                );
                if index == 0 && !self.blocks_close() && !facts.busy {
                    back = ui
                        .interact(
                            area,
                            ui.scope_id().with("map_projects"),
                            egui::Sense::click(),
                        )
                        .clicked();
                }
            }
        }
        page.text(
            ui,
            copy,
            page.rail + 24.0,
            40.0,
            facts.project,
            14.0,
            true,
            INK,
        );
        if page.width >= 780.0 {
            let x = page.rail + 183.0;
            ui.painter()
                .rect_filled(page.rect(x, 21.0, 185.0, 25.0), 6, GREEN_SOFT);
            page.text(
                ui,
                copy,
                x + 9.0,
                38.0,
                &format!("r{} · {}", facts.revision, copy.t("map_local")),
                11.0,
                false,
                GREEN,
            );
        }
        let x = (page.width - 229.0).max(page.rail + 115.0);
        self.icon(ui, 7, page.rect(x, 25.0, 19.0, 19.0), BLUE);
        if button(
            ui,
            copy,
            page.rect(x + 22.0, 19.0, 90.0, 32.0),
            copy.t("language"),
            true,
            ButtonStyle::Link,
        )
        .clicked()
        {
            self.language_menu = !self.language_menu;
        }
        if back {
            ReviewIntent::Back
        } else {
            ReviewIntent::None
        }
    }

    fn icon(&self, ui: &egui::Ui, index: usize, area: Rect, tint: Color32) {
        ui.painter().image(
            self.icons[index].id(),
            area,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
    }

    fn review(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        copy: Copy,
        facts: &MapContext<'_>,
        compact: bool,
    ) -> ReviewIntent {
        let left = page.rail + if compact { 16.0 } else { 24.0 };
        let width = page.width - left - if compact { 16.0 } else { 24.0 };
        let side = if compact {
            width
        } else {
            (width * (412.0 / 1208.0)).clamp(250.0, 412.0)
        };
        let work = if compact { width } else { width - side - 18.0 };
        let action_x = if compact { left } else { left + work + 18.0 };
        let status_y = if compact { 572.0 } else { 174.0 };
        let map_y = if compact { 743.0 } else { 264.0 };
        let layout_w = if compact {
            0.0
        } else {
            (work * (268.0 / 778.0)).clamp(170.0, 268.0)
        };
        let busy = facts.busy || self.job.is_some();

        page.text(ui, copy, left, 112.0, copy.t("mapTitle"), 24.0, true, INK);
        if button(
            ui,
            copy,
            page.rect(left - 8.0, 120.0, 99.0, 29.0),
            copy.t("back"),
            !self.blocks_close() && !facts.busy,
            ButtonStyle::Link,
        )
        .clicked()
        {
            return ReviewIntent::Back;
        }
        if compact {
            self.source(
                ui,
                page.rect(left, map_y + 245.0, work, 215.0),
                copy,
                busy,
                true,
            );
            self.preview(ui, page, copy, left, map_y, work, 180.0, busy);
        } else {
            self.source(
                ui,
                page.rect(left, map_y, layout_w, 435.0),
                copy,
                busy,
                false,
            );
            self.preview(
                ui,
                page,
                copy,
                left + layout_w + 15.0,
                map_y,
                work - layout_w - 15.0,
                315.0,
                busy,
            );
        }
        if self.details
            || self.legend_open
            || self.error.is_some()
            || facts.notice.is_some()
            || self.receipt(facts).is_some()
        {
            let y = if compact { 1218.0 } else { 715.0 };
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("map_diagnostics")
                    .max_rect(page.rect(left, y, work, 260.0)),
            );
            self.diagnostics(&mut child, copy, facts);
            ui.expand_to_include_rect(child.min_rect());
        }
        self.stages(ui, page, copy, facts, left, status_y, work, compact);
        self.actions(ui, page, copy, facts, action_x, side)
    }

    fn stages(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        copy: Copy,
        facts: &MapContext<'_>,
        x: f32,
        y: f32,
        width: f32,
        compact: bool,
    ) {
        let columns = if compact { 2 } else { 4 };
        let w = (width - (columns as f32 - 1.0) * 8.0) / columns as f32;
        let saved = self.saved_token();
        let (adoption, original, current, retry) = match saved {
            None => ("pending", None, false, false),
            Some(_) if facts.busy || facts.inspecting || self.refresh_requested => {
                ("map_checking_adoption", None, false, false)
            }
            Some(token) => match self.adoption_state(facts.revision, facts.observation) {
                Some(AdoptionState::Current { revision }) => {
                    ("adopted", Some(revision.as_str()), true, false)
                }
                Some(AdoptionState::Changed { revision }) => (
                    "map_adoption_changed",
                    Some(revision.as_str()),
                    false,
                    false,
                ),
                Some(AdoptionState::Absent { revision }) => {
                    ("map_adoption_absent", Some(revision.as_str()), false, false)
                }
                Some(AdoptionState::Existing) => ("map_adoption_existing", None, false, false),
                Some(AdoptionState::Never) => ("map_adoption_never", None, false, false),
                Some(AdoptionState::Unavailable) => ("map_adoption_unavailable", None, false, true),
                None if facts.revision.is_empty()
                    || self.inspection_matches(token, facts.revision) =>
                {
                    ("map_adoption_unavailable", None, false, true)
                }
                None => ("map_checking_adoption", None, false, false),
            },
        };
        let entries = [
            (
                "stageDraft",
                if saved.is_some() {
                    "saved"
                } else if self.dirty() {
                    "unsaved"
                } else {
                    "pending"
                },
                saved.is_some(),
            ),
            ("stageAdopt", adoption, current),
            ("stagePlay", "pending", false),
            ("stageExport", "pending", false),
        ];
        for (i, (name, value, ready)) in entries.into_iter().enumerate() {
            let x = x + (i % columns) as f32 * (w + 8.0);
            let y = y + (i / columns) as f32 * 83.0;
            card(ui, page.rect(x, y, w, 76.0), 8, Color32::WHITE);
            page.text(
                ui,
                copy,
                x + 10.0,
                y + 20.0,
                copy.t(name),
                10.0,
                false,
                MUTED,
            );
            ui.painter().circle_filled(
                page.origin + vec2(x + 15.0, y + 42.0),
                4.0,
                if ready { GREEN } else { BORDER },
            );
            if i == 1
                && let Some(revision) = original
            {
                ui.put(
                    page.rect(x + 25.0, y + 32.0, w - 35.0, 19.0),
                    egui::Label::new(
                        RichText::new(revision)
                            .font(font(copy, 10.0, false))
                            .color(MUTED),
                    )
                    .truncate()
                    .halign(egui::Align::Min),
                )
                .on_hover_text(revision);
            }
            if i == 1 && retry {
                if button(
                    ui,
                    copy,
                    page.rect(x + 3.0, y + 48.0, w - 6.0, 24.0),
                    copy.t(value),
                    true,
                    ButtonStyle::Link,
                )
                .on_hover_text(copy.t("map_retry_adoption"))
                .clicked()
                {
                    self.invalidate_inspection();
                    self.refresh_requested = true;
                }
            } else if i == 1 && value != "pending" {
                ui.put(
                    page.rect(x + 10.0, y + 50.0, w - 20.0, 22.0),
                    egui::Label::new(
                        RichText::new(copy.t(value))
                            .font(font(copy, 11.0, false))
                            .color(INK),
                    )
                    .truncate()
                    .halign(egui::Align::Min),
                )
                .on_hover_text(copy.t(value));
            } else {
                page.text(
                    ui,
                    copy,
                    x + 10.0,
                    y + 65.0,
                    copy.t(value),
                    11.0,
                    false,
                    INK,
                );
            }
        }
    }

    fn can_adopt(&self, facts: &MapContext<'_>) -> bool {
        !facts.busy
            && !facts.inspecting
            && !self.refresh_requested
            && facts.available
            && facts.map_registry
            && self.parsed.issue.is_none()
            && self.form.base_revision == facts.revision
            && self.adoption_state(facts.revision, facts.observation) == Some(&AdoptionState::Never)
    }

    fn receipt(&self, facts: &MapContext<'_>) -> Option<&str> {
        let (token, message) = self.receipt.as_ref()?;
        // 写入回执用于补充文字，当前状态始终以同一版本的后台核对为准。
        if !facts.busy
            && !facts.inspecting
            && !self.refresh_requested
            && self.saved_token() == Some(token.as_str())
            && matches!(
                self.adoption_state(facts.revision, facts.observation),
                Some(AdoptionState::Current { .. })
            )
        {
            Some(message)
        } else {
            None
        }
    }

    fn conditional_diagnostics(&self) -> bool {
        self.details && self.parsed.route == Some("route_conditional")
    }

    fn actions(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        copy: Copy,
        facts: &MapContext<'_>,
        x: f32,
        width: f32,
    ) -> ReviewIntent {
        let conditional = self.conditional_diagnostics();
        let shift = if conditional { 21.0 } else { 0.0 };
        card(
            ui,
            page.rect(x, 174.0, width, 381.0 + shift),
            12,
            Color32::WHITE,
        );
        let busy = self.job.is_some() || facts.busy;
        let adopt = self.can_adopt(facts);
        page.text(
            ui,
            copy,
            x + 17.0,
            196.0,
            copy.t("recommended"),
            11.0,
            true,
            BLUE,
        );
        page.text(
            ui,
            copy,
            x + 17.0,
            235.0,
            copy.t(if conditional {
                "conditional"
            } else {
                "preview"
            }),
            22.0,
            true,
            INK,
        );
        let description = if conditional {
            copy.t("conditionalBody")
        } else if !self.readable {
            copy.t("map_loading")
        } else if let Some(issue) = &self.parsed.issue {
            copy.t(issue.key)
        } else {
            copy.t("previewBody")
        };
        let mut body = egui::text::LayoutJob::simple(
            description.to_owned(),
            font(copy, 13.0, false),
            MUTED,
            width - 35.0,
        );
        if conditional {
            for section in &mut body.sections {
                section.format.line_height = Some(21.0);
            }
        }
        let text = ui.fonts_mut(|fonts| fonts.layout_job(body));
        ui.painter()
            .galley(page.origin + vec2(x + 17.0, 267.0), text, MUTED);
        let target = |y| page.rect(x + 16.0, y + shift, width - 32.0, 44.0);
        if conditional {
            button(
                ui,
                copy,
                target(325.0),
                copy.t("openGraph"),
                false,
                ButtonStyle::Primary,
            )
            .on_disabled_hover_text(copy.t("map_graph_unavailable"));
            button(
                ui,
                copy,
                target(379.0),
                copy.t("verify"),
                false,
                ButtonStyle::Plain,
            )
            .on_disabled_hover_text(copy.t("map_play_unavailable"));
        } else {
            let label = if adopt { "adoptScope" } else { "useLevel" };
            if button(
                ui,
                copy,
                target(325.0),
                copy.t(label),
                adopt,
                ButtonStyle::Primary,
            )
            .on_disabled_hover_text(copy.t("map_level_unavailable"))
            .clicked()
            {
                self.confirm = true;
            }
            if button(
                ui,
                copy,
                target(379.0),
                copy.t("saveDraft"),
                !busy && self.readable && self.dirty(),
                ButtonStyle::Plain,
            )
            .clicked()
            {
                self.dispatch(Read::Save, ui.ctx());
            }
        }
        if button(
            ui,
            copy,
            target(433.0),
            copy.t("advanced"),
            true,
            ButtonStyle::Plain,
        )
        .clicked()
        {
            self.details = !self.details;
            ui.ctx().request_repaint();
        }
        page.text(
            ui,
            copy,
            x + 17.0,
            519.0 + shift,
            copy.t(if busy { "map_loading" } else { "map_kept" }),
            11.0,
            false,
            MUTED,
        );
        if !self.confirm {
            return ReviewIntent::None;
        }
        let mut intent = ReviewIntent::None;
        egui::Window::new(copy.t("adoptScope"))
            .id(egui::Id::unique("confirm_map_scope"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .default_width(365.0)
            .show(ui.ctx(), |ui| {
                ui.label(copy.t("map_scope_notice"));
                ui.add_enabled(false, egui::Button::new(copy.t("useLevel")));
                ui.horizontal_wrapped(|ui| {
                    if ui.button(copy.t("map_cancel")).clicked() {
                        self.confirm = false;
                    }
                    if ui
                        .add_enabled(adopt, egui::Button::new(copy.t("useMap")))
                        .clicked()
                    {
                        intent = ReviewIntent::Adopt {
                            scope: self.scope.clone(),
                            draft: self.form.clone(),
                        };
                        self.confirm = false;
                    }
                });
            });
        intent
    }

    fn source(&mut self, ui: &mut egui::Ui, area: Rect, copy: Copy, busy: bool, compact: bool) {
        card(ui, area, 12, Color32::WHITE);
        let local = Page {
            origin: area.min,
            width: area.width(),
            height: area.height(),
            rail: 0.0,
        };
        local.text(ui, copy, 15.0, 29.0, copy.t("mapSource"), 15.0, true, INK);
        let text_rect = local.rect(
            17.0,
            if compact { 48.0 } else { 64.0 },
            area.width() - 34.0,
            if compact { 105.0 } else { 270.0 },
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
        child.set_clip_rect(ui.clip_rect().intersect(text_rect));
        if busy || !self.readable {
            child.disable();
        }
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| {
            let mut job = egui::text::LayoutJob::simple(
                text.as_str().to_owned(),
                FontId::monospace(if compact { 14.0 } else { 17.0 }),
                MUTED,
                f32::INFINITY,
            );
            for section in &mut job.sections {
                section.format.line_height = Some(if compact { 18.0 } else { 29.0 });
            }
            ui.fonts_mut(|fonts| fonts.layout_job(job))
        };
        let focus = if !busy && self.readable {
            self.focus_cell.take()
        } else {
            None
        };
        let response = egui::ScrollArea::both()
            .id_salt("map_source_scroll")
            .max_height(text_rect.height())
            .show(&mut child, |ui| {
                let id = ui.make_persistent_id("text_map_source");
                let mut edit = egui::TextEdit::multiline(&mut self.form.source)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .desired_rows(if compact { 5 } else { 8 })
                    .desired_width(text_rect.width())
                    .layouter(&mut layouter)
                    .show(ui);
                if let Some((x, y)) = focus {
                    // 按原文字符计数，缺列时停在该行末尾，换行符仍计入后续行的偏移。
                    let mut lines = self.form.source.split_inclusive('\n');
                    let line_start = lines
                        .by_ref()
                        .take(y)
                        .map(|line| line.chars().count())
                        .sum::<usize>();
                    let columns = lines
                        .next()
                        .unwrap_or_default()
                        .trim_end_matches(['\r', '\n'])
                        .chars()
                        .count();
                    let cursor = egui::text::CCursor::new(line_start + x.min(columns));
                    edit.state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                    edit.state.store(ui.ctx(), id);
                    edit.response.request_focus();
                    ui.scroll_to_rect(
                        edit.galley
                            .pos_from_cursor(cursor)
                            .translate(edit.galley_pos.to_vec2()),
                        Some(egui::Align::Center),
                    );
                }
                edit.response
            })
            .inner;
        if focus.is_some() {
            ui.scroll_to_rect(text_rect, None);
        }
        if response.changed() {
            self.parsed = Preview::read(&self.form);
        }
        if self.form.source.is_empty()
            && button(
                ui,
                copy,
                local.rect(17.0, 52.0, area.width() - 34.0, 44.0),
                copy.t("example"),
                !busy && self.readable,
                ButtonStyle::Plain,
            )
            .clicked()
        {
            if !self
                .form
                .legend
                .iter()
                .any(|binding| binding.tile == Tile::Key || binding.symbol == "K")
            {
                self.form.legend.push(Binding {
                    symbol: "K".into(),
                    tile: Tile::Key,
                });
            }
            self.form.source = EXAMPLE.to_owned();
            self.form.selected = Some((6, 3));
            self.parsed = Preview::read(&self.form);
        }
        let legend_y = if compact { 150.0 } else { 331.0 };
        if button(
            ui,
            copy,
            local.rect(8.0, legend_y, (area.width() - 16.0).min(174.0), 44.0),
            copy.t("map_legend"),
            true,
            ButtonStyle::Link,
        )
        .clicked()
        {
            self.legend_open = !self.legend_open;
        }
        let symbols = self
            .form
            .legend
            .iter()
            .filter(|item| !matches!(item.tile, Tile::Floor | Tile::Wall))
            .map(|item| item.symbol.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        local.text(
            ui,
            copy,
            17.0,
            area.height() - 38.0,
            &symbols,
            12.0,
            false,
            MUTED,
        );
    }

    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        copy: Copy,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        busy: bool,
    ) {
        if let Some((col, row)) = map_preview::grid(
            ui,
            page.rect(x, y, width, height),
            &self.parsed,
            self.form.selected,
            self.form.isometric,
        ) {
            if !busy {
                self.form.selected = Some((col, row));
            }
        }
        if let Some(issue) = &self.parsed.issue {
            if let Some((col, row)) = issue.cell {
                let label = format!(
                    "{} {} · {} {}",
                    copy.t("line"),
                    row + 1,
                    copy.t("column"),
                    col + 1
                );
                if button(
                    ui,
                    copy,
                    page.rect(x + 12.0, y + 14.0, width - 24.0, 44.0),
                    &label,
                    !busy,
                    ButtonStyle::Link,
                )
                .clicked()
                {
                    self.focus_cell = Some((col, row));
                    ui.ctx().request_repaint();
                }
            } else if let Some(index) = issue.binding
                && let Some(binding) = self.form.legend.get(index)
            {
                let label = format!(
                    "{} · {} {}",
                    copy.t(binding.tile.key()),
                    copy.t("map_legend_item"),
                    index + 1
                );
                if button(
                    ui,
                    copy,
                    page.rect(x + 12.0, y + 14.0, width - 24.0, 44.0),
                    &label,
                    !busy && self.readable,
                    ButtonStyle::Link,
                )
                .on_hover_text(copy.t(issue.key))
                .clicked()
                {
                    self.legend_open = true;
                    self.focus_binding = Some(index);
                    ui.ctx().request_repaint();
                }
            } else {
                page.text(
                    ui,
                    copy,
                    x + 16.0,
                    y + 31.0,
                    copy.t(issue.key),
                    12.0,
                    false,
                    MUTED,
                );
            }
        } else {
            let symbols = self
                .form
                .legend
                .iter()
                .filter(|item| !matches!(item.tile, Tile::Floor | Tile::Wall))
                .map(|item| item.symbol.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            page.text(
                ui,
                copy,
                x + 13.0,
                y + height - 9.0,
                &symbols,
                10.0,
                false,
                MUTED,
            );
        }
        let bottom = y + height + 15.0;
        let box_height = if height == 315.0 { 105.0 } else { 54.0 };
        card(
            ui,
            page.rect(x, bottom, width, box_height),
            10,
            Color32::WHITE,
        );
        page.text(
            ui,
            copy,
            x + 16.0,
            bottom + 26.0,
            copy.t("map_position"),
            11.0,
            false,
            MUTED,
        );
        if let Some((col, row)) = self.form.selected {
            if let Some(tile) = self.parsed.rows.get(row).and_then(|r| r.get(col)) {
                let label = format!("{} · Ground · ({col},{row})", copy.t(tile.key()));
                if button(
                    ui,
                    copy,
                    page.rect(x + 10.0, bottom + 28.0, (width * 0.55).min(245.0), 43.0),
                    &label,
                    !busy,
                    ButtonStyle::Link,
                )
                .clicked()
                {
                    self.focus_cell = Some((col, row));
                    ui.ctx().request_repaint();
                }
            }
        }
        let label = copy.t(if self.form.isometric {
            "isometric"
        } else {
            "orthographic"
        });
        if button(
            ui,
            copy,
            page.rect(x + width - 111.0, bottom + 7.0, 100.0, 37.0),
            label,
            !busy && self.parsed.issue.is_none(),
            ButtonStyle::Plain,
        )
        .on_hover_text(copy.t(if self.form.isometric {
            "orthographic"
        } else {
            "isometric"
        }))
        .clicked()
        {
            self.form.isometric = !self.form.isometric;
        }
    }

    fn diagnostics(&mut self, ui: &mut egui::Ui, copy: Copy, facts: &MapContext<'_>) {
        if let Some((key, message)) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, copy.t(key));
            ui.label(message);
        }
        if let Some(message) = facts.notice {
            ui.label(message);
        }
        let idle = self.job.is_none() && !facts.busy;
        if self.legend_open {
            ui.label(RichText::new(copy.t("map_legend")).font(font(copy, 15.0, true)));
            let issue = self.parsed.issue.as_ref().and_then(|issue| issue.binding);
            let focus = if idle {
                self.focus_binding.take()
            } else {
                None
            };
            ui.horizontal_wrapped(|ui| {
                let mut changed = false;
                for (index, binding) in self.form.legend.iter_mut().enumerate() {
                    let label = ui.label(
                        RichText::new(copy.t(binding.tile.key()))
                            .font(font(copy, 12.0, false))
                            .color(if issue == Some(index) {
                                ui.visuals().error_fg_color
                            } else {
                                INK
                            }),
                    );
                    let id = ui.make_persistent_id(("map_legend_entry", index));
                    let mut edit = egui::TextEdit::singleline(&mut binding.symbol)
                        .id(id)
                        .desired_width(40.0)
                        .interactive(idle && self.readable)
                        .show(ui);
                    edit.response.response = edit.response.response.labelled_by(label.id);
                    if focus == Some(index) {
                        // 选中原图例字符，可直接替换，保存仍走同一份草稿。
                        let end = egui::text::CCursor::new(binding.symbol.chars().count());
                        edit.state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                end,
                            )));
                        edit.state.store(ui.ctx(), id);
                        edit.response.request_focus();
                        edit.response.scroll_to_me(Some(egui::Align::Center));
                    }
                    changed |= edit.response.changed();
                }
                if changed {
                    self.parsed = Preview::read(&self.form);
                    ui.ctx().request_repaint();
                }
            });
        }
        if let Some(message) = self.receipt(facts) {
            ui.label(message);
        }
        if !self.details {
            return;
        }
        ui.add_space(8.0);
        ui.label(format!(
            "{} {} · {} {}",
            copy.t("old_revision"),
            self.form.base_revision,
            copy.t("revision"),
            facts.revision
        ));
        if self.form.base_revision != facts.revision {
            ui.colored_label(ui.visuals().warn_fg_color, copy.t("base_changed"));
        }
        if let Some(route) = self.parsed.route {
            ui.label(RichText::new(copy.t(route)).font(font(copy, 13.0, false)));
        }
        if self.conditional_diagnostics() {
            ui.horizontal_wrapped(|ui| {
                for &(col, row) in &self.parsed.path {
                    let tile = self.parsed.rows[row][col];
                    if !matches!(tile, Tile::Door | Tile::Chest | Tile::Key | Tile::Exit) {
                        continue;
                    }
                    let label = format!("{} · Ground · ({col},{row})", copy.t(tile.key()));
                    if ui.add_enabled(idle, egui::Button::new(label)).clicked() {
                        self.form.selected = Some((col, row));
                        self.focus_cell = Some((col, row));
                        ui.ctx().request_repaint();
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.can_adopt(facts),
                        egui::Button::new(copy.t("adoptScope")),
                    )
                    .clicked()
                {
                    self.confirm = true;
                    ui.ctx().request_repaint();
                }
                if ui
                    .add_enabled(
                        idle && self.readable && self.dirty(),
                        egui::Button::new(copy.t("saveDraft")),
                    )
                    .clicked()
                {
                    self.dispatch(Read::Save, ui.ctx());
                }
            });
        }
        if !facts.map_registry {
            ui.label(copy.t("map_scope_unavailable"));
        }
        let dirty = self.dirty();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(idle && dirty, egui::Button::new(copy.t("discard")))
                .clicked()
            {
                self.replace(self.clean.clone(), self.token.clone());
            }
            if ui
                .add_enabled(idle && !dirty, egui::Button::new(copy.t("reload")))
                .clicked()
            {
                self.refresh_requested = true;
                self.dispatch(
                    if self.token.is_some() {
                        Read::ById(self.scope.draft.clone())
                    } else {
                        Read::Latest
                    },
                    ui.ctx(),
                );
            }
            if ui
                .add_enabled(
                    idle && !dirty && self.readable,
                    egui::Button::new(copy.t("new_draft")),
                )
                .clicked()
            {
                self.scope.draft = new_id();
                self.replace(Draft::new(facts.revision.to_owned()), None);
            }
            ui.add_enabled_ui(idle && !dirty, |ui| {
                let mut chosen = None;
                egui::ComboBox::from_id_salt("map_drafts")
                    .selected_text(copy.t("drafts"))
                    .show_ui(ui, |ui| {
                        for id in &self.choices {
                            if ui.selectable_label(id == &self.scope.draft, id).clicked() {
                                chosen = Some(id.clone());
                            }
                        }
                    });
                if let Some(id) = chosen {
                    self.refresh_requested = true;
                    self.dispatch(Read::ById(id), ui.ctx());
                }
            });
        });
        ui.weak(copy.t("grid_scope"));
    }
}
