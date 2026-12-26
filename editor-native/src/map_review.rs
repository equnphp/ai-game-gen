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
#[cfg(windows)]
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
pub(crate) const ICONS: [(&str, usize, &[u8]); 16] = [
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
    ("场景", 32, include_bytes!("map_assets/场景.alpha")),
    ("图层", 32, include_bytes!("map_assets/图层.alpha")),
    (
        "工作流节点",
        32,
        include_bytes!("map_assets/工作流节点.alpha"),
    ),
    ("历史记录", 19, include_bytes!("map_assets/历史记录.alpha")),
    ("文件夹", 19, include_bytes!("map_assets/文件夹.alpha")),
    ("信息", 19, include_bytes!("map_assets/信息.alpha")),
    ("设置", 19, include_bytes!("map_assets/设置.alpha")),
    ("隐私保护", 19, include_bytes!("map_assets/隐私保护.alpha")),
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
    Navigate(crate::shell::Place),
    Play {
        source: Observation,
        reply: std::sync::mpsc::Sender<Result<crate::map_adoption::playback::Terrain, String>>,
    },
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

fn cell_label(copy: Copy, (col, row): (usize, usize)) -> String {
    format!(
        "{} {} · {} {}",
        copy.t("line"),
        row + 1,
        copy.t("column"),
        col + 1
    )
}

fn exit_result_key(route: &str) -> &'static str {
    match route {
        "route_static" => "map_exit_static",
        "route_conditional" => "map_exit_conditional",
        "route_closed" => "map_exit_closed",
        _ => "pending",
    }
}

fn diagnostic_locations(
    ui: &mut egui::Ui,
    id: (&str, &str),
    copy: Copy,
    count: usize,
    enabled: bool,
    mut row: impl FnMut(usize) -> ((usize, usize), String, bool),
) -> Option<(usize, usize)> {
    const ROW_HEIGHT: f32 = 44.0;
    const LIST_HEIGHT: f32 = 192.0;
    // 只布局可见条目。滚动仍可访问全部出口与途经对象。
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(LIST_HEIGHT)
        .min_scrolled_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_HEIGHT, count, |ui, rows| {
            let mut picked = None;
            for index in rows {
                let (cell, label, selected) = row(index);
                let button = egui::Button::selectable(
                    selected,
                    RichText::new(&label).font(font(copy, 13.0, false)),
                )
                .min_size(vec2(ui.available_width(), ROW_HEIGHT))
                .corner_radius(8)
                .wrap();
                if ui
                    .add_enabled(enabled, button)
                    .on_hover_text(label)
                    .clicked()
                {
                    picked = Some(cell);
                }
            }
            picked
        })
        .inner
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
        let phone = page.width < 780. && page.height >= 300.;
        let top = if phone { 58. } else { 68. };
        let content = Rect::from_min_max(
            pos2(area.min.x + page.rail, area.min.y + top),
            area.max - vec2(0., if phone { 58. } else { 0. }),
        );
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(content));
        body.set_clip_rect(content);
        egui::ScrollArea::vertical()
            .id_salt("map_review_canvas")
            .auto_shrink([false; 2])
            .show(&mut body, |ui| {
                let origin = ui.min_rect().min - vec2(page.rail, if phone { 85. } else { 68. });
                let scroll_page = Page { origin, ..page };
                let compact = page.width < 780.0;
                let height = if compact { 1376.0 } else { 850.0 }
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

    // 手机稿 002。系统状态栏和手势条由 Android 提供，画板仅绘制安全区内的控件。
    fn phone_header(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        copy: Copy,
        facts: &MapContext<'_>,
    ) -> ReviewIntent {
        use crate::shell::Place;
        let can_leave = !self.blocks_close() && !facts.busy && !self.confirm;
        let header = page.rect(0., 0., page.width, 58.);
        let bottom = page.height - 58.;
        let bar = page.rect(0., bottom, page.width, 58.);
        for r in [header, bar] {
            ui.painter().rect_filled(r, 0, Color32::WHITE);
        }
        for y in [header.bottom(), bar.top()] {
            ui.painter()
                .hline(header.x_range(), y, Stroke::new(1., BORDER));
        }
        let mut intent = ReviewIntent::None;
        let back = page.rect(6., 5., 44., 44.);
        let c = back.center();
        let stroke = Stroke::new(1.56, if can_leave { MUTED } else { BORDER });
        // 采用设计图标 back 的 24 单位路径，保留 44 单位触控区。
        ui.painter()
            .line_segment([c + vec2(7.33, 0.), c - vec2(6.42, 0.)], stroke);
        ui.painter().add(egui::Shape::line(
            vec![
                c + vec2(-1.83, -5.5),
                c - vec2(7.33, 0.),
                c + vec2(-1.83, 5.5),
            ],
            stroke,
        ));
        if ui
            .interact(back, ui.scope_id().with("map_back"), egui::Sense::click())
            .on_hover_text(copy.t("back"))
            .clicked()
            && can_leave
        {
            intent = ReviewIntent::Back;
        }
        let title = page.rect(51., 5., (page.width - 111.).max(1.), 44.);
        ui.painter()
            .with_clip_rect(title.intersect(ui.clip_rect()))
            .text(
                title.left_center(),
                Align2::LEFT_CENTER,
                facts.project,
                font(copy, 17., true),
                INK,
            );
        let lang = page.rect(page.width - 53., 5., 44., 44.);
        self.icon(
            ui,
            7,
            Rect::from_center_size(lang.center(), vec2(22., 22.)),
            BLUE,
        );
        if ui
            .interact(lang, ui.scope_id().with("map_lang"), egui::Sense::click())
            .on_hover_text(copy.t("language"))
            .clicked()
        {
            self.language_menu = !self.language_menu;
        }
        let places = [
            Place::Chat,
            Place::Scene,
            Place::Workflow,
            Place::Imports,
            Place::Publish,
        ];
        let w = page.width / 5.;
        for (i, place) in places.into_iter().enumerate() {
            let rect = page.rect(i as f32 * w, bottom, w, 58.);
            let x = rect.center().x;
            let label = copy.t(NAV[i + 1]);
            self.icon(
                ui,
                i + 2,
                Rect::from_center_size(pos2(x, rect.top() + 20.), vec2(20., 20.)),
                MUTED,
            );
            let mut job =
                egui::text::LayoutJob::simple(label.into(), font(copy, 9., false), MUTED, w - 6.);
            job.wrap.max_rows = 1;
            let text = ui.fonts_mut(|f| f.layout_job(job));
            ui.painter()
                .galley(pos2(x - text.size().x * 0.5, rect.top() + 35.), text, MUTED);
            if ui
                .interact(
                    rect,
                    ui.scope_id().with(("map_nav", i)),
                    egui::Sense::click(),
                )
                .on_hover_text(label)
                .clicked()
            {
                if i == 1 {
                    self.center_preview = true;
                } else if can_leave {
                    intent = ReviewIntent::Navigate(place);
                }
            }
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
        if page.width < 780. && page.height >= 300. {
            return self.phone_header(ui, page, copy, facts);
        }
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
        let status_y = if compact { 583.0 } else { 174.0 };
        let map_y = if compact { 757.0 } else { 264.0 };
        let compact_target_space = if compact && self.parsed.exits.len() > 1 {
            56.0
        } else {
            0.0
        };
        let layout_w = if compact {
            0.0
        } else {
            (work * (268.0 / 778.0)).clamp(170.0, 268.0)
        };
        let busy = facts.busy || self.job.is_some();

        page.text(
            ui,
            copy,
            left,
            if compact { 116. } else { 112. },
            copy.t("mapTitle"),
            if compact { 21. } else { 24. },
            true,
            INK,
        );
        if !(compact && page.height >= 300.)
            && button(
                ui,
                copy,
                page.rect(left - 8.0, 123.0, width.min(180.0), 44.0),
                copy.t("back"),
                !self.blocks_close() && !facts.busy,
                ButtonStyle::Link,
            )
            .clicked()
        {
            return ReviewIntent::Back;
        }
        let walk = if compact {
            let source = page.rect(left, map_y + 357.0 + compact_target_space, work, 227.0);
            self.source(ui, source, copy, busy, true);
            ui.expand_to_include_rect(source);
            if std::mem::take(&mut self.center_preview) {
                ui.scroll_to_rect(
                    page.rect(left, map_y, work, 350.),
                    Some(egui::Align::Center),
                );
            }
            self.preview(ui, page, copy, left, map_y, work, 233.0, busy, facts)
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
                facts,
            )
        };
        if self.details
            || self.legend_open
            || self.error.is_some()
            || facts.notice.is_some()
            || self.receipt(facts).is_some()
        {
            let y = if compact {
                1352.0 + compact_target_space
            } else {
                715.0
            };
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("map_diagnostics")
                    .max_rect(page.rect(left, y, work, 260.0)),
            );
            self.diagnostics(&mut child, copy, facts);
            ui.expand_to_include_rect(child.min_rect());
        }
        self.stages(ui, page, copy, facts, left, status_y, work, compact);
        let intent = self.actions(ui, page, copy, facts, action_x, side);
        walk.unwrap_or(intent)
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
            let y = y + (i / columns) as f32 * 84.0;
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
            if i == 2 && let Some(play) = &self.walking {
                // 这里只显示本局的即时反馈，不能把一次到达当成整关通过或已保存的验收结论。
                let status = play.label(copy.locale());
                ui.put(
                    page.rect(x + 10.0, y + 50.0, w - 20.0, 22.0),
                    egui::Label::new(RichText::new(status).font(font(copy, 11.0, false)).color(INK))
                        .truncate().halign(egui::Align::Min),
                ).on_hover_text(status);
            } else if i == 1 && retry {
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
        // 全图可能没有完整通路，当前目标仍然可以有条件路线。
        self.details
            && map_preview::active_exit(&self.parsed)
                .is_some_and(|exit| exit.route == "route_conditional")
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
        let phone = page.width < 780. && page.height >= 300.;
        let shift = if conditional { 21. } else { 0. } + if phone { 12. } else { 0. };
        card(
            ui,
            page.rect(
                x,
                if phone { 165. } else { 174. },
                width,
                if phone { 390.0 + shift } else { 381.0 + shift },
            ),
            12,
            Color32::WHITE,
        );
        let busy = self.job.is_some() || facts.busy;
        let adopt = self.can_adopt(facts);
        page.text(
            ui,
            copy,
            x + 17.0,
            if phone { 187. } else { 196. },
            copy.t("recommended"),
            11.0,
            true,
            BLUE,
        );
        page.text(
            ui,
            copy,
            x + 17.0,
            if phone { 226. } else { 235. },
            copy.t(if conditional {
                "conditional"
            } else {
                "preview"
            }),
            if phone { 20. } else { 22. },
            true,
            INK,
        );
        let description = if conditional {
            copy.t(if self.parsed.exits.len() > 1 {
                "map_active_exit_conditional_body"
            } else {
                "conditionalBody"
            })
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
        if conditional || phone {
            for section in &mut body.sections {
                section.format.line_height = Some(21.0);
            }
        }
        let text = ui.fonts_mut(|fonts| fonts.layout_job(body));
        ui.painter().galley(
            page.origin + vec2(x + 17.0, if phone { 252. } else { 267. }),
            text,
            MUTED,
        );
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
        if phone {
            ui.painter().hline(
                (page.origin.x + x + 16.)..=(page.origin.x + x + width - 16.),
                page.origin.y + 495. + shift,
                Stroke::new(1., BORDER),
            );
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
                let mut edit = crate::editor_text::show(
                    ui,
                    egui::TextEdit::multiline(&mut self.form.source)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .desired_rows(if compact { 5 } else { 8 })
                        .desired_width(text_rect.width())
                        .layouter(&mut layouter),
                    true,
                );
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
        #[cfg(target_os = "android")]
        if response.has_focus()
            && (response.gained_focus() || !ui.clip_rect().contains_rect(text_rect))
        {
            // 文本区域内部的滚动只能移动文字，键盘避让需要移动外层地图页面。
            ui.scroll_to_rect_animation(
                text_rect,
                Some(egui::Align::Center),
                egui::style::ScrollAnimation::none(),
            );
        }
        if response.changed() {
            // 重新分析时按当前草稿恢复已选出口，或重新评定最严重的目标。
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
        let legend_y = if compact { 154.0 } else { 331.0 };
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
            if compact {
                area.height() - 13.0
            } else {
                area.height() - 38.0
            },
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
        facts: &MapContext<'_>,
    ) -> Option<ReviewIntent> {
        // 旧版地形、回执和新草稿不能混读。已采用的版本需要真正读取快照，失配不静默回退。
        let state = self.adoption_state(facts.revision, facts.observation);
        let current = facts.observation.filter(|_| matches!(state, Some(AdoptionState::Current { .. })));
        self.receive_terrain(current);
        let mut intent = None;
        let busy = busy || self.terrain_reply.is_some();
        if self
            .walking
            .as_ref()
            .is_some_and(|w| !w.matches(&self.parsed, self.form.isometric, &self.scope.draft, current))
        {
            self.walking = None;
        }
        let i = copy.locale();
        map_preview::grid(
            ui,
            page.rect(x, y, width, height),
            &mut self.parsed,
            &mut self.form.selected,
            self.form.isometric,
            !busy,
            self.walking.as_mut(),
        );
        if let Some(issue) = &self.parsed.issue {
            if let Some((col, row)) = issue.cell {
                let label = cell_label(copy, (col, row));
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
            let symbols = if let Some(w) = &self.walking {
                if w.from_project() {
                    format!("r{} · {}", facts.revision, w.label(i))
                } else {
                    w.label(i).to_owned()
                }
            } else {
                self.form
                    .legend
                    .iter()
                    .filter(|item| !matches!(item.tile, Tile::Floor | Tile::Wall))
                    .map(|item| item.symbol.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            page.text(
                ui,
                copy,
                x + 13.0,
                y + height - 14.0,
                &symbols,
                10.0,
                false,
                MUTED,
            );
        }
        let bottom = y + height + 15.0;
        let target = (self.parsed.exits.len() > 1)
            .then(|| map_preview::active_exit(&self.parsed))
            .flatten();
        let compact = height != 315.0;
        let box_height = if !compact {
            105.0
        } else if target.is_some() {
            141.0
        } else {
            94.0
        };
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
        if self.parsed.issue.is_none() {
            let label = if self.walking.is_some() {
                ["Stop", "停止", "停止", "停止", "중지", "Parar", "Arrêt"][i]
            } else {
                "RPG"
            };
            if button(
                ui,
                copy,
                if compact {
                    page.rect(x + width - 111., bottom + 46., 100., 44.)
                } else {
                    page.rect(x + width - 80., y + height - 46., 76., 44.)
                },
                label,
                !busy && !facts.inspecting && !self.refresh_requested
                    && (self.walking.is_some() || (current.is_some() && facts.available)
                        || self.saved_token().is_none() || matches!(state, Some(AdoptionState::Never))),
                ButtonStyle::Plain,
            )
            .clicked() && self.walking.take().is_none() {
                if let Some(source) = current {
                    let (reply, rx) = std::sync::mpsc::channel();
                    self.terrain_reply = Some(rx);
                    intent = Some(ReviewIntent::Play { source: source.clone(), reply });
                } else {
                    self.walking = super::map_walk::Play::start(
                        &self.parsed, self.form.isometric, &self.scope.draft, None,
                    );
                }
                ui.ctx().request_repaint();
            }
        }
        // RPG 位置卡跟随角色。结束时恢复作者选区，不把人物移动误记为编辑。
        let position = self
            .walking
            .as_ref()
            .map(|w| w.actor.cell())
            .or(self.form.selected);
        if let Some((col, row)) = position {
            if let Some(tile) = self.parsed.rows.get(row).and_then(|r| r.get(col)) {
                let label = if compact {
                    format!("{} · ({col},{row})", copy.t(tile.key()))
                } else {
                    format!("{} · {}", copy.t(tile.key()), cell_label(copy, (col, row)))
                };
                if button(
                    ui,
                    copy,
                    page.rect(
                        x + 10.0,
                        bottom + if compact { 41. } else { 28. },
                        if compact {
                            (width - 124.).max(44.)
                        } else {
                            (width * 0.55).min(245.)
                        },
                        44.,
                    ),
                    &label,
                    !busy,
                    ButtonStyle::Link,
                )
                .on_hover_text(&label)
                .clicked()
                {
                    self.focus_cell = Some((col, row));
                    ui.ctx().request_repaint();
                }
            }
        }
        if let Some(exit) = target {
            let label = format!(
                "{} · {} · {}",
                copy.t("map_active_exit"),
                copy.t(exit_result_key(exit.route)),
                cell_label(copy, exit.cell),
            );
            ui.painter().circle_filled(
                page.origin + vec2(x + 18.0, bottom + if compact { 97.0 } else { 76.0 }),
                3.0,
                map_preview::exit_color(exit.route),
            );
            ui.put(
                page.rect(
                    x + 26.0,
                    bottom + if compact { 88.0 } else { 67.0 },
                    width - 42.0,
                    if compact { 48.0 } else { 32.0 },
                ),
                egui::Label::new(
                    RichText::new(&label)
                        .font(font(copy, 11.0, false))
                        .color(INK),
                )
                .wrap()
                .halign(egui::Align::Min),
            )
            .on_hover_text(label);
        }
        let label = copy.t(if self.form.isometric {
            "isometric"
        } else {
            "orthographic"
        });
        if button(
            ui,
            copy,
            page.rect(x + width - 111.0, bottom + 2.0, 100.0, 44.0),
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
        intent
    }

    fn locate_cell(&mut self, cell: (usize, usize), ctx: &egui::Context) {
        self.form.selected = Some(cell);
        self.parsed.select_exit(cell);
        self.focus_cell = Some(cell);
        ctx.request_repaint();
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
                    let mut edit = crate::editor_text::show(
                        ui,
                        egui::TextEdit::singleline(&mut binding.symbol)
                            .id(id)
                            .desired_width(40.0)
                            .interactive(idle && self.readable),
                        false,
                    );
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
        let multi_exit = self.parsed.exits.len() > 1;
        if let Some(route) = self.parsed.route {
            if multi_exit {
                ui.label(RichText::new(copy.t("map_all_exits")).font(font(copy, 13.0, true)));
            }
            ui.label(RichText::new(copy.t(route)).font(font(copy, 13.0, false)));
        }
        if multi_exit {
            ui.add_space(8.0);
            ui.label(RichText::new(copy.t("map_exit_diagnostics")).font(font(copy, 13.0, true)));
            let picked = diagnostic_locations(
                ui,
                ("map_exit_diagnostics", &self.scope.draft),
                copy,
                self.parsed.exits.len(),
                idle,
                |index| {
                    let exit = &self.parsed.exits[index];
                    let label = format!(
                        "{} · {}",
                        cell_label(copy, exit.cell),
                        copy.t(exit_result_key(exit.route)),
                    );
                    (exit.cell, label, self.parsed.active_exit == Some(exit.cell))
                },
            );
            if let Some(cell) = picked {
                self.locate_cell(cell, ui.ctx());
            }
        }
        if self.conditional_diagnostics() {
            let waypoints: Vec<_> = self
                .parsed
                .path
                .iter()
                .copied()
                .filter_map(|cell @ (col, row)| {
                    let tile = self.parsed.rows[row][col];
                    (matches!(tile, Tile::Door | Tile::Chest | Tile::Key)
                        || Some(cell) == self.parsed.active_exit)
                        .then_some((cell, tile))
                })
                .collect();
            let waypoint = |index| {
                let (cell, tile): (_, Tile) = waypoints[index];
                let label = format!(
                    "{} · Ground · {}",
                    copy.t(tile.key()),
                    cell_label(copy, cell)
                );
                (cell, label, self.form.selected == Some(cell))
            };
            let picked = if waypoints.len() > 6 {
                diagnostic_locations(
                    ui,
                    ("map_route_waypoints", &self.scope.draft),
                    copy,
                    waypoints.len(),
                    idle,
                    waypoint,
                )
            } else {
                ui.horizontal_wrapped(|ui| {
                    let mut picked = None;
                    for index in 0..waypoints.len() {
                        let (cell, label, selected) = waypoint(index);
                        if ui
                            .add_enabled(
                                idle,
                                egui::Button::selectable(
                                    selected,
                                    RichText::new(label).font(font(copy, 13.0, false)),
                                )
                                .corner_radius(8),
                            )
                            .clicked()
                        {
                            picked = Some(cell);
                        }
                    }
                    picked
                })
                .inner
            };
            if let Some(cell) = picked {
                self.locate_cell(cell, ui.ctx());
            }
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
