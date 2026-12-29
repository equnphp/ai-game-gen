//! 新建工程，对应设计稿 create 画板的 mode、assist、legacy 三态。
//! 对话建议的游戏空间只用于预选卡片；用户点「选择空白场景」并收到 Core 创建回执后才建档。
use crate::{
    design::{self, ButtonKind, Tone},
    icons,
    project::AuthoringMode,
};
use super::{Action, Editor};
use eframe::egui::{self, Color32, Stroke};

const CARD_BORDER: Color32 = Color32::from_rgb(215, 228, 243);
const CARD_SELECTED_BORDER: Color32 = Color32::from_rgb(115, 159, 233);
const CARD_SELECTED_INK: Color32 = Color32::from_rgb(21, 79, 173);
const CARD_SELECTED_FILL: Color32 = Color32::from_rgb(241, 246, 255);
const CARD_SELECTED_RING: Color32 = Color32::from_rgb(170, 198, 243);
const MEDIA_BORDER: Color32 = Color32::from_rgb(220, 230, 243);
const MEDIA_FOOT: Color32 = Color32::from_rgb(249, 251, 255);
const MEDIA_FOOT_INK: Color32 = Color32::from_rgb(66, 90, 119);
const MEDIA_FOOT_LINE: Color32 = Color32::from_rgb(213, 226, 241);

/// 打开旧工程被 Core 以格式原因拒绝时登记的目录；新建页据此显示「此工程只能读取」。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct LegacyProject {
    pub directory: String,
    /// 只有确认过只读入口可用的工程才允许再以只读打开。
    pub can_read: bool,
}

#[derive(Default)]
pub(super) struct Form {
    pub name: String,
    pub space: AuthoringMode,
    /// 对话给出的空间建议；只预选卡片，不替用户建档。
    pub suggestion: Option<AuthoringMode>,
    pub legacy: Option<LegacyProject>,
}

/// 新建页一次绘制的输入。页面不直接持有窗口状态，便于在无窗口环境核对布局。
pub(super) struct CreatePage<'a> {
    pub form: &'a mut Form,
    /// None 表示当前 Core 没有回答新建能力查询。
    pub modes: Option<[crate::project::ModeCapability; 3]>,
    pub available: bool,
    pub busy: bool,
    pub notice: &'a str,
    pub copy: crate::map_copy::Copy,
    pub illustrations: &'a mut Illustrations,
    intent: Option<Intent>,
    /// 基础自测使用的布局探针：记录关键控件的实际矩形，不参与绘制。
    #[cfg(test)]
    probe: Vec<(&'static str, egui::Rect)>,
}

/// 用户在新建页做出的、需要窗口状态处理的决定。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Intent {
    Leave,
    OpenReadOnly(String),
    Create(String, AuthoringMode),
}

/// 随包插图按需解码一次；解码失败时页面退回占位说明，不中断新建流程。
#[derive(Default)]
pub(super) struct Illustrations {
    harbor: Option<(egui::TextureHandle, [usize; 2])>,
}

impl Illustrations {
    fn harbor(&mut self, ctx: &egui::Context) -> Option<(egui::TextureId, [usize; 2])> {
        if self.harbor.is_none() {
            let image = crate::png::decode(include_bytes!("illustrations/雾港信标.png")).ok()?;
            let size = image.size;
            self.harbor = Some((
                ctx.load_texture("雾港信标", image, egui::TextureOptions::LINEAR),
                size,
            ));
        }
        self.harbor
            .as_ref()
            .map(|(texture, size)| (texture.id(), *size))
    }
}

fn icon(mode: AuthoringMode) -> &'static str {
    match mode {
        AuthoringMode::Flat => "网格",
        AuthoringMode::Isometric => "叠层",
        AuthoringMode::ThreeDimensional => "立方体",
    }
}

fn title(copy: crate::map_copy::Copy, mode: AuthoringMode) -> &'static str {
    match mode {
        AuthoringMode::Flat => "2D",
        AuthoringMode::ThreeDimensional => "3D",
        AuthoringMode::Isometric => copy.t("project.mode.iso"),
    }
}

fn details(copy: crate::map_copy::Copy, mode: AuthoringMode) -> &'static str {
    copy.t(match mode {
        AuthoringMode::Flat => "project.mode.flat.details",
        AuthoringMode::Isometric => "project.mode.iso.details",
        AuthoringMode::ThreeDimensional => "project.mode.3d.details",
    })
}

/// Core 尚未回答新建能力查询时，只保留旧的 2D 入口。
fn creatable(modes: Option<&[crate::project::ModeCapability; 3]>, mode: AuthoringMode) -> bool {
    match modes {
        Some(modes) => modes[mode.index()].available,
        None => mode == AuthoringMode::Flat,
    }
}

/// 空间卡片：25 px 图标、13 px 标题、11 px 说明，最小高度 110 px。返回是否被点击及其矩形。
fn space_card(
    ui: &mut egui::Ui,
    copy: crate::map_copy::Copy,
    mode: AuthoringMode,
    selected: bool,
) -> (bool, egui::Rect) {
    let ink = if selected { CARD_SELECTED_INK } else { design::INK };
    let name = title(copy, mode);
    let response = egui::Frame::new()
        .fill(if selected { CARD_SELECTED_FILL } else { design::PAPER })
        .stroke(Stroke::new(
            1.,
            if selected { CARD_SELECTED_BORDER } else { CARD_BORDER },
        ))
        .corner_radius(10)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(86.);
            ui.spacing_mut().item_spacing.y = 5.;
            icons::show(ui, 25., icon(mode), ink);
            ui.label(egui::RichText::new(name).size(13.).strong().color(ink));
            ui.label(egui::RichText::new(details(copy, mode)).size(11.).color(design::MUTED));
        })
        .response
        .interact(egui::Sense::click());
    if selected {
        ui.painter().rect_stroke(
            response.rect.shrink(1.),
            9,
            Stroke::new(1., CARD_SELECTED_RING),
            egui::StrokeKind::Inside,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
    });
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            10,
            Stroke::new(2., design::BLUE),
            egui::StrokeKind::Outside,
        );
    }
    (response.clicked(), response.rect)
}

/// 把插图按 cover 铺进圆角矩形：沿圆角边界做扇形剖分，每个顶点带自己的贴图坐标，四角随之裁切。
/// radii 依次是左上、右上、右下、左下的半径，视口下沿接说明条时用 0 保持平直。
fn cover_image(
    painter: &egui::Painter,
    rect: egui::Rect,
    texture: egui::TextureId,
    size: [usize; 2],
    radii: [f32; 4],
) {
    let uv = crate::png::cover_uv(size, rect);
    let map = |point: egui::Pos2| {
        let at = (point - rect.min) / rect.size();
        egui::pos2(uv.min.x + at.x * uv.width(), uv.min.y + at.y * uv.height())
    };
    let corners = [
        (rect.left_top() + egui::vec2(radii[0], radii[0]), radii[0], 180.),
        (rect.right_top() + egui::vec2(-radii[1], radii[1]), radii[1], -90.),
        (rect.right_bottom() + egui::vec2(-radii[2], -radii[2]), radii[2], 0.),
        (rect.left_bottom() + egui::vec2(radii[3], -radii[3]), radii[3], 90.),
    ];
    let mut mesh = egui::epaint::Mesh::with_texture(texture);
    mesh.vertices.push(egui::epaint::Vertex {
        pos: rect.center(),
        uv: map(rect.center()),
        color: design::PAPER,
    });
    let mut ring = Vec::new();
    for (center, radius, from) in corners {
        for step in 0..=6 {
            let angle = (from + step as f32 * 15.) * std::f32::consts::PI / 180.;
            ring.push(center + egui::vec2(angle.cos(), angle.sin()) * radius);
        }
    }
    for point in ring {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: point,
            uv: map(point),
            color: design::PAPER,
        });
    }
    let count = (mesh.vertices.len() - 1) as u32;
    for index in 0..count {
        mesh.add_triangle(0, 1 + index, 1 + (index + 1) % count);
    }
    painter.add(egui::Shape::mesh(mesh));
}

impl Editor {
    pub(super) fn project_creation(&mut self, ui: &mut egui::Ui) {
        // 从工程列表进入时自带工作区栏；在已打开工程的工作区里由外壳提供标题栏。
        let intent = self.create_page(ui, true);
        match intent {
            Some(Intent::Leave) => self.show_project_create = false,
            Some(Intent::OpenReadOnly(directory)) => self.open_project(directory, true),
            Some(Intent::Create(name, mode)) => self.start_create(name, mode),
            None => {}
        }
    }

    /// 绘制新建页并返回用户决定。chrome 为假时不重复绘制工作区栏。
    pub(super) fn create_page(&mut self, ui: &mut egui::Ui, chrome: bool) -> Option<Intent> {
        let mut page = CreatePage::new(
            &mut self.project_create,
            self.view.create_modes.clone(),
            self.available,
            self.busy,
            &self.notice,
            self.map_copy,
            &mut self.illustrations,
        );
        page.show(ui, chrome)
    }

    /// 已有工程打开时先关闭再创建：Core 一次只持有一个工程，创建意图排队到关闭回执之后。
    pub(super) fn start_create(&mut self, name: String, mode: AuthoringMode) {
        if self.view.project_id.is_some() {
            self.queued_create = Some((name, mode));
            self.send(Action::Close);
        } else {
            self.send(Action::Create(name, mode));
        }
    }
}

impl<'a> CreatePage<'a> {
    fn new(
        form: &'a mut Form,
        modes: Option<[crate::project::ModeCapability; 3]>,
        available: bool,
        busy: bool,
        notice: &'a str,
        copy: crate::map_copy::Copy,
        illustrations: &'a mut Illustrations,
    ) -> Self {
        Self {
            form,
            modes,
            available,
            busy,
            notice,
            copy,
            illustrations,
            intent: None,
            #[cfg(test)]
            probe: Vec::new(),
        }
    }

    /// 绘制整页并返回用户这次做出的决定；桌面两栏、窄屏上下排列。
    pub(super) fn show(&mut self, ui: &mut egui::Ui, chrome: bool) -> Option<Intent> {
        self.intent = None;
        #[cfg(test)]
        self.probe.clear();
        let copy = self.copy;
        let phone = cfg!(target_os = "android");
        let intent = &mut self.intent;
        if chrome && !phone {
            let bar = design::workspace_bar(
                ui,
                &format!("GameGen Studio / {}", copy.t("create.state.mode")),
                copy.t("create.title"),
                |ui| {
                    if ui
                        .add(design::button(copy.t("aBack"), None, ButtonKind::Text))
                        .clicked()
                    {
                        *intent = Some(Intent::Leave);
                    }
                },
            );
            self.record("bar", bar.response.rect);
        }
        if self.intent.is_some() {
            return self.intent.take();
        }
        egui::Frame::new()
            .fill(design::CANVAS)
            .inner_margin(if phone { 8 } else { 17 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height());
                let width = ui.available_width();
                // 原稿在 525 px 以下把两栏合并为单栏。
                if width >= 525. {
                    // 桌面两栏：左 1.35 份、右 0.9 份且不窄于 240 px，栏间 14 px。
                    let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
                    let left = width - 14. - right;
                    let height = ui.available_height();
                    let areas = ui
                        .horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.;
                            let form = ui.allocate_ui_with_layout(
                                egui::vec2(left, height),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| self.creation_form(ui),
                            );
                            let more = ui.allocate_ui_with_layout(
                                egui::vec2(right, height),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| self.continue_panel(ui),
                            );
                            (form.response.rect, more.response.rect)
                        })
                        .inner;
                    self.record("panel.form", areas.0);
                    self.record("panel.continue", areas.1);
                } else {
                    let (form, more) = egui::ScrollArea::vertical()
                        .id_salt("project-create-narrow")
                        .max_height(ui.available_height())
                        .show(ui, |ui| {
                            let top = ui.cursor().min;
                            self.creation_form(ui);
                            let form = egui::Rect::from_min_max(top, ui.min_rect().max);
                            ui.add_space(4.);
                            let top = ui.cursor().min;
                            self.continue_panel(ui);
                            let more = egui::Rect::from_min_max(top, ui.min_rect().max);
                            (form, more)
                        })
                        .inner;
                    self.record("panel.form", form);
                    self.record("panel.continue", more);
                }
            });
        self.intent.take()
    }

    /// 左栏：对话建议或旧工程提示在上，下面是空间卡片、名称与创建操作。
    fn creation_form(&mut self, ui: &mut egui::Ui) {
        let copy = self.copy;
        let phone = cfg!(target_os = "android");
        if self.form.suggestion.is_some() {
            design::banner(
                ui,
                Tone::Info,
                copy.t("project.mode.assist.title"),
                copy.t("project.mode.assist.body"),
                |_| {},
            );
            ui.add_space(4.);
        }
        if let Some(legacy) = self.form.legacy.clone() {
            let mut read_only = false;
            let mut start_new = false;
            design::banner(
                ui,
                Tone::Warn,
                copy.t("project.mode.legacy.title"),
                copy.t("project.mode.legacy.body"),
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        if ui
                            .add_enabled(
                                legacy.can_read,
                                design::button(
                                    copy.t("project.mode.legacy.open"),
                                    Some("锁"),
                                    ButtonKind::Default,
                                ),
                            )
                            .clicked()
                        {
                            read_only = true;
                        }
                        if ui
                            .add(design::button(
                                copy.t("project.mode.legacy.new"),
                                None,
                                ButtonKind::Text,
                            ))
                            .clicked()
                        {
                            start_new = true;
                        }
                    });
                },
            );
            ui.add_space(4.);
            if start_new {
                self.form.legacy = None;
            } else if read_only {
                self.intent = Some(Intent::OpenReadOnly(legacy.directory.clone()));
                return;
            }
        }
        let modes = self.modes.clone();
        let mut chosen = None;
        let mut create = None;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("project.mode.title"));
            ui.spacing_mut().item_spacing.x = 10.;
            let selected = self.form.space;
            let mut cards = [(false, egui::Rect::NOTHING); 3];
            if ui.available_width() >= 480. {
                ui.columns(3, |columns| {
                    let mut slots = cards.iter_mut();
                    for (column, mode) in columns.iter_mut().zip(AuthoringMode::ALL) {
                        *slots.next().expect("三张卡片对应三种空间") =
                            space_card(column, copy, mode, selected == mode);
                    }
                });
            } else {
                ui.spacing_mut().item_spacing.y = 10.;
                let mut slots = cards.iter_mut();
                for mode in AuthoringMode::ALL {
                    *slots.next().expect("三张卡片对应三种空间") =
                        space_card(ui, copy, mode, selected == mode);
                }
            }
            for (mode, (clicked, _)) in AuthoringMode::ALL.into_iter().zip(cards) {
                if clicked {
                    chosen = Some(mode);
                }
            }
            ui.spacing_mut().item_spacing.x = 8.;
            ui.spacing_mut().item_spacing.y = 8.;
            ui.add_space(4.);
            let input = design::field(ui, copy.t("project.mode.name"), &mut self.form.name);
            self.record("field.name", input.rect);
            let supported = creatable(modes.as_ref(), self.form.space);
            if !supported {
                ui.add_space(4.);
                ui.label(
                    egui::RichText::new(copy.t("project.mode.unavailable"))
                        .size(12.)
                        .color(design::MUTED),
                );
            }
            ui.add_space(4.);
            let name = self.form.name.trim().to_owned();
            let legacy = self.form.legacy.is_some();
            let height = if phone { 44. } else { 36. };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let enabled =
                    supported && !legacy && self.available && !self.busy && !name.is_empty();
                let blank = ui.add_enabled(
                    enabled,
                    design::button(copy.t("project.mode.blank"), Some("加号"), ButtonKind::Primary)
                        .on(design::PAPER)
                        .min_size(egui::vec2(0., height)),
                );
                self.record("button.blank", blank.rect);
                if blank.clicked() {
                    create = Some(name.clone());
                }
                let templates = ui.add_enabled(
                    false,
                    design::button(
                        copy.t("project.mode.templates"),
                        Some("播放"),
                        ButtonKind::Default,
                    )
                    .on(design::PAPER)
                    .min_size(egui::vec2(0., height)),
                );
                self.record("button.templates", templates.rect);
                templates.on_hover_ui(|ui| {
                    ui.label(copy.t("project.mode.templates.unavailable"));
                });
            });
            ui.add_space(4.);
            ui.label(
                egui::RichText::new(copy.t("project.mode.templates.unavailable"))
                    .size(11.)
                    .color(design::MUTED),
            );
            if !self.notice.is_empty() {
                ui.add_space(4.);
                ui.label(egui::RichText::new(self.notice).size(12.).color(design::RED));
            }
        });
        if let Some(mode) = chosen {
            self.form.space = mode;
        }
        if let Some(name) = create {
            self.intent = Some(Intent::Create(name, self.form.space));
        }
    }

    /// 右栏：说明手工、对话与混合创作共用同一工程，配随包示例插图与首次引导。
    fn continue_panel(&mut self, ui: &mut egui::Ui) {
        let copy = self.copy;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("create.continue.title"));
            design::section_note(ui, copy.t("create.continue.note"));
            ui.add_space(9.);
            let width = ui.available_width();
            let origin = ui.cursor().min;
            let viewport = egui::Rect::from_min_size(origin, egui::vec2(width, width / 1.9));
            // 说明条：10 px 字 × 1.5 行高，加上下各 5 px 内边距。
            let foot_height = 25.;
            let media = egui::Rect::from_min_size(origin, egui::vec2(width, viewport.height() + foot_height));
            self.record("media", media);
            ui.allocate_rect(media, egui::Sense::hover());
            let painter = ui.painter().with_clip_rect(media);
            painter.rect_filled(media, 9, design::DECK);
            match self.illustrations.harbor(ui.ctx()) {
                Some((texture, size)) => cover_image(&painter, viewport, texture, size, [9., 9., 0., 0.]),
                None => {
                    painter.text(
                        viewport.center(),
                        egui::Align2::CENTER_CENTER,
                        copy.t("create.illustration.missing"),
                        egui::FontId::proportional(11.),
                        Color32::from_rgb(209, 227, 251),
                    );
                }
            }
            painter.hline(media.x_range(), viewport.bottom(), Stroke::new(1., MEDIA_FOOT_LINE));
            let foot = egui::Rect::from_min_max(egui::pos2(media.left(), viewport.bottom() + 1.), media.max);
            painter.rect_filled(foot, 9, MEDIA_FOOT);
            // 说明条只圆下沿：补齐两个上角，使其与视口下沿平直相接。
            for x in [foot.left(), foot.right() - 9.] {
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x, foot.top()), egui::vec2(9., 9.)),
                    0,
                    MEDIA_FOOT,
                );
            }
            painter.text(
                egui::pos2(media.left() + 9., viewport.bottom() + 5.),
                egui::Align2::LEFT_TOP,
                copy.t("create.illustration.caption"),
                egui::FontId::proportional(10.),
                MEDIA_FOOT_INK,
            );
            painter.rect_stroke(media, 9, Stroke::new(1., MEDIA_BORDER), egui::StrokeKind::Inside);
            ui.add_space(4.);
            design::list_row(ui, copy.t("create.guide.title"), Some(copy.t("create.guide.note")), |_ui| {});
        });
    }

    #[cfg(test)]
    fn record(&mut self, name: &'static str, rect: egui::Rect) {
        self.probe.push((name, rect));
    }

    #[cfg(not(test))]
    fn record(&mut self, _name: &'static str, _rect: egui::Rect) {}

    #[cfg(test)]
    pub(super) fn probe(&self) -> &[(&'static str, egui::Rect)] {
        &self.probe
    }
}

/// 基础自测的布局探针：只收集矩形，不改变任何绘制。
#[cfg(test)]
mod tests {
    use super::*;

    fn render(size: egui::Vec2, modes: Option<[crate::project::ModeCapability; 3]>) -> (Vec<(&'static str, egui::Rect)>, Option<Intent>) {
        let ctx = egui::Context::default();
        crate::map_workspace::install_fonts(&ctx);
        super::super::apply_theme(&ctx, crate::map_copy::Copy::for_test(1));
        let mut intent = None;
        let mut rects = Vec::new();
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let mut form = Form::default();
                        let mut illustrations = Illustrations::default();
                        let mut page = CreatePage::new(
                            &mut form,
                            modes.clone(),
                            true,
                            false,
                            "",
                            crate::map_copy::Copy::for_test(1),
                            &mut illustrations,
                        );
                        intent = page.show(ui, true);
                        rects = page.probe().to_vec();
                    });
            }),
        )
        .drop_without_applying_deltas();
        (rects, intent)
    }

    fn rect<'a>(rects: &'a [(&'static str, egui::Rect)], name: &str) -> egui::Rect {
        rects
            .iter()
            .find(|(key, _)| *key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}"))
            .1
    }

    // 宿主决定工具栏、边距和触控尺寸；Android 平板不会因为横屏变成桌面宿主。
    #[cfg(target_os = "android")]
    fn android_form(width: f32, height: f32) -> (egui::Rect, egui::Rect) {
        let (rects, intent) = render(egui::vec2(width, height), None);
        assert_eq!(intent, None);
        assert!(rects.iter().all(|(key, _)| *key != "bar"));
        let form = rect(&rects, "panel.form");
        assert!((form.left() - 8.).abs() < 0.6 && (form.top() - 8.).abs() < 0.6, "{form:?}");
        for name in ["button.blank", "button.templates"] {
            let button = rect(&rects, name);
            assert!((button.height() - 44.).abs() < 0.6, "{name} {button:?}");
        }
        assert!((rect(&rects, "field.name").height() - 36.).abs() < 0.6);
        (form, rect(&rects, "panel.continue"))
    }

    #[cfg(target_os = "android")]
    #[test]
    fn android_wide_layout_keeps_touch_controls_and_two_columns() {
        let (form, more) = android_form(1440., 960.);
        let inner = 1440. - 16. - 14.;
        assert!((form.width() - inner * 0.6).abs() < 0.6, "{form:?}");
        assert!((more.left() - form.right() - 14.).abs() < 0.6);
        assert!((more.width() - inner * 0.4).abs() < 0.6, "{more:?}");
    }

    #[cfg(target_os = "android")]
    #[test]
    fn android_phone_layout_stacks_panels_with_mobile_insets() {
        let (form, more) = android_form(390., 844.);
        assert!((form.width() - (390. - 16.)).abs() < 0.6);
        assert!(more.top() >= form.bottom(), "{form:?} {more:?}");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn desktop_layout_follows_the_design_grid() {
        // 设计稿桌面画幅 1440×960：工作区栏 74 px，内边距 17 px，两栏 1.35 : 0.9、栏间 14 px。
        let (rects, intent) = render(egui::vec2(1440., 960.), None);
        assert_eq!(intent, None);
        let bar = rect(&rects, "bar");
        let form = rect(&rects, "panel.form");
        let more = rect(&rects, "panel.continue");
        assert!((bar.height() - 74.).abs() < 0.6, "工作区栏高度 {bar:?}；全部探针 {rects:?}");
        assert!((form.min.x - 17.).abs() < 0.6, "左栏起点 {:?}", form);
        assert!((form.min.y - 91.).abs() < 0.6, "左栏顶点 {:?}", form);
        let left = (1440. - 34. - 14.) * 1.35 / 2.25;
        assert!((form.width() - left).abs() < 0.6, "左栏宽度 {} vs {left}", form.width());
        assert!((more.min.x - (17. + left + 14.)).abs() < 0.6, "右栏起点 {:?}", more);
        assert!((more.width() - (1440. - 34. - 14.) * 0.9 / 2.25).abs() < 0.6, "右栏宽度 {}", more.width());
        let media = rect(&rects, "media");
        // 面板按边框盒计算：去掉两侧 1 px 描边与 14 px 内边距。
        assert!((media.width() - (more.width() - 30.)).abs() < 0.6, "插图宽度 {}", media.width());
        assert!((media.height() - (media.width() / 1.9 + 25.)).abs() < 0.6, "插图高度 {}", media.height());
        // 输入框与按钮的最小高度都是 36 px。
        assert!((rect(&rects, "field.name").height() - 36.).abs() < 0.6, "输入框高度 {}；全部探针 {rects:?}", rect(&rects, "field.name").height());
        assert!((rect(&rects, "button.blank").height() - 36.).abs() < 0.6, "按钮高度 {rects:?}");
        assert!((rect(&rects, "button.templates").height() - 36.).abs() < 0.6, "模板按钮高度");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn narrow_layout_stacks_and_reports_intent() {
        // 设计稿在 525 px 以下合并为单栏；桌面窄窗保留 17 px 内边距，卡片占满栏宽。
        let (rects, _) = render(egui::vec2(390., 844.), None);
        let form = rect(&rects, "panel.form");
        let more = rect(&rects, "panel.continue");
        assert!((form.width() - (390. - 34.)).abs() < 0.6, "单栏宽度 {}", form.width());
        assert!(more.min.y > form.min.y, "右栏内容排在左栏之后");
    }
}