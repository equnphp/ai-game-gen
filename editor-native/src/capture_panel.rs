//! 封面与截图画板：取景、画幅与来源、采用前审阅。
//! 画面与帧列表来自真实试玩录像；没有合格画面时显示空态，不用示意图冒充录制结果。
use crate::{
    design::{self, ButtonKind, Tone},
    map_copy, shell::{line, paint_line}, state_panel::{self, Content, Picked, Status},
    workflow_panel::entries,
};
use eframe::egui::{self, RichText, Stroke};

const MEDIA_BORDER: egui::Color32 = egui::Color32::from_rgb(220, 230, 243);
const FOOT_FILL: egui::Color32 = egui::Color32::from_rgb(249, 251, 255);
const FOOT_INK: egui::Color32 = egui::Color32::from_rgb(66, 90, 119);
const SEG_FILL: egui::Color32 = egui::Color32::from_rgb(243, 246, 250);
const SEG_INK: egui::Color32 = egui::Color32::from_rgb(83, 105, 129);
const SEG_ON_INK: egui::Color32 = egui::Color32::from_rgb(25, 79, 174);
const FILM_FILL: egui::Color32 = egui::Color32::from_rgb(245, 248, 252);
const FRAME_FILL: egui::Color32 = egui::Color32::from_rgb(225, 234, 249);
const FRAME_BORDER: egui::Color32 = egui::Color32::from_rgb(199, 218, 239);
const FRAME_ON: egui::Color32 = egui::Color32::from_rgb(25, 79, 174);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureState {
    Crop,
    Empty,
    Stale,
    Adopt,
}

impl CaptureState {
    fn id(self) -> &'static str {
        match self {
            Self::Crop => "crop",
            Self::Empty => "empty",
            Self::Stale => "stale",
            Self::Adopt => "adopt",
        }
    }
}

/// 一段可用于截取的真实试玩录像：来源标识与可选帧的时间点。
pub(crate) struct Footage {
    /// 已保存试玩的标识文本，例如运行编号与版本。
    pub run: String,
    /// 可选帧的时间点，按播放顺序。
    pub frames: Vec<String>,
    /// 当前选中帧的解码画面；录像读取方尚未解码时为 None。
    pub image: Option<egui::TextureHandle>,
}

#[derive(Clone, Copy)]
pub(crate) struct CaptureFacts<'a> {
    /// 当前选中的真实录像；没有合格画面时为 None。
    pub footage: Option<&'a Footage>,
    /// 项目已有封面，且工程版本在封面生成后前进过。
    pub cover_stale: bool,
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureIntent {
    /// 前往试玩记录选择一段录像。
    GoToRuns,
    /// 把审阅过的画面采用为项目封面。
    Adopt,
    /// 去预告剪辑。
    EditTrailer,
}

#[derive(Default)]
pub(crate) struct CapturePanel {
    wide: bool,
    safe_areas: bool,
    hud: bool,
    frame: usize,
    previewing: bool,
}

impl CapturePanel {
    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: CaptureFacts<'_>) -> Option<CaptureIntent> {
        let state = if facts.footage.is_none() {
            CaptureState::Empty
        } else if self.previewing {
            CaptureState::Adopt
        } else if facts.cover_stale {
            CaptureState::Stale
        } else {
            CaptureState::Crop
        };
        let id = state.id();
        let mut intent = None;
        let (tone, title, note) = match state {
            CaptureState::Empty => (Tone::Warn, "capture.empty.banner.1", "capture.empty.note.1"),
            CaptureState::Stale => (Tone::Warn, "capture.stale.banner.1", "capture.stale.note.1"),
            CaptureState::Crop => (Tone::Info, "capture.crop.banner.1", "capture.crop.note.1"),
            CaptureState::Adopt => (Tone::Info, "capture.adopt.banner.1", "capture.adopt.note.1"),
        };
        design::banner(ui, tone, copy.t(title), copy.t(note), |ui| {
            if state == CaptureState::Empty {
                let button = design::button(copy.t("capture.empty.button.1"), None, ButtonKind::Primary);
                let response = ui.add(button);
                record("capture.notice.action", response.rect);
                if response.clicked() {
                    intent = Some(CaptureIntent::GoToRuns);
                }
            }
        });
        if state == CaptureState::Empty {
            // 没有合格画面：按状态补稿写明来源、时间点与裁切设置都在等待媒体，已有封面不会被替换。
            record_text("capture.state", id);
            let rows = vec![
                copy.t("capture.empty.value.1").to_owned(),
                copy.t("states.capture-empty.row.2").replace("{0}", "\u{2014}"),
                copy.t("states.capture-empty.row.3").to_owned(),
                copy.t("states.capture-empty.row.4").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.shared.content"), icon: "相机", title: copy.t("capture.empty.banner.1").to_owned(),
                note: Some(copy.t("capture.empty.note.1").to_owned()), footnote: None, dark: false,
                action: (copy.t("capture.empty.button.1"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("capture.shared.button.1"), false), notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("states.capture-empty.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(CaptureIntent::GoToRuns),
                _ => None,
            };
        }
        record_text("capture.state", id);
        ui.add_space(6.);
        let footage = facts.footage;
        if footage.is_some() && self.frame >= footage.map_or(0, |footage| footage.frames.len()) {
            self.frame = 0;
        }
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.framing(ui, copy, footage)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| intent = intent.or_else(|| self.source(ui, copy, footage, state, facts))).response.rect;
                (left_area, right_area)
            }).inner;
        } else {
            self.framing(ui, copy, footage);
            ui.add_space(12.);
            intent = intent.or_else(|| self.source(ui, copy, footage, state, facts));
        }
        intent
    }

    /// 左栏封面取景：画面、帧条与说明；没有录像时只有本机素材标签。
    fn framing(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, footage: Option<&Footage>) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("capture.shared.heading.1"));
            ui.spacing_mut().item_spacing.y = 12.;
            if let Some(footage) = footage {
                media(ui, copy, footage, self.frame, &mut self.frame, self.hud);
            }
            design::pill(ui, copy.t("capture.shared.pill.1"), Tone::Info);
        });
        record_panel(ui, top, "capture.framing");
    }

    /// 右栏画幅与来源：画幅切换、来源信息、安全区与 HUD 复选、审阅与剪辑入口。
    fn source(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        footage: Option<&Footage>,
        state: CaptureState,
        facts: CaptureFacts<'_>,
    ) -> Option<CaptureIntent> {
        let mut intent = None;
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("capture.shared.heading.2"));
            ui.spacing_mut().item_spacing.y = 12.;
            let mut aspect = usize::from(!self.wide);
            segmented(ui, &[copy.t("capture.shared.option.1"), copy.t("capture.shared.option.2")], &mut aspect);
            self.wide = aspect == 0;
            let run = footage.map(|footage| footage.run.as_str()).unwrap_or(copy.t("capture.empty.value.1"));
            record_text("capture.source.run", run);
            let timecode = footage.and_then(|footage| footage.frames.get(self.frame).map(String::as_str)).unwrap_or("\u{2014}");
            record_text("capture.source.time", timecode);
            entries(ui, &[
                (copy.t("capture.shared.label.1"), run),
                (copy.t("capture.shared.label.2"), timecode),
                (copy.t("capture.shared.label.3"), copy.t("capture.shared.value.3")),
            ]);
            check(ui, copy.t("capture.shared.label.4"), &mut self.safe_areas, "capture.check.safe");
            check(ui, copy.t("capture.shared.label.5"), &mut self.hud, "capture.check.hud");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let (label, enabled) = if state == CaptureState::Adopt {
                    ("capture.adopt.button.1", true)
                } else {
                    ("capture.shared.button.1", footage.is_some())
                };
                let primary = design::button(copy.t(label), Some("对勾"), ButtonKind::Primary);
                let response = ui.add_enabled(enabled && !facts.busy, primary);
                record("capture.primary", response.rect);
                record_text("capture.primary.label", label);
                if response.clicked() {
                    if state == CaptureState::Adopt {
                        intent = Some(CaptureIntent::Adopt);
                    } else {
                        self.previewing = true;
                    }
                }
                let trailer = design::button(copy.t("capture.shared.button.2"), Some("影片"), ButtonKind::Default);
                let response = ui.add(trailer);
                record("capture.trailer", response.rect);
                if response.clicked() {
                    intent = Some(CaptureIntent::EditTrailer);
                }
            });
        });
        record_panel(ui, top, "capture.source");
        intent
    }
}

/// 取景框（figure.media）：画面比例 1.9、每行 5 个时间点的帧条、10px 说明条，外框 1px 圆角 9。
/// 没有解码画面时填深色底；真实画面由录像读取方提供纹理。
fn media(ui: &mut egui::Ui, copy: map_copy::Copy, footage: &Footage, selected: usize, chosen: &mut usize, hud: bool) {
    const VIEW: egui::Color32 = egui::Color32::from_rgb(26, 48, 70);
    const CAPTION_LINE: egui::Color32 = egui::Color32::from_rgb(213, 226, 241);
    let width = ui.available_width();
    let inner = width - 2.;
    let view_height = inner / 1.9;
    let frame_height = if cfg!(target_os = "android") { 44. } else { 34. };
    let rows = footage.frames.len().div_ceil(5).max(1);
    let film_height = 16. + rows as f32 * frame_height + (rows - 1) as f32 * 5.;
    let total = view_height + film_height + 26.;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, total + 2.), egui::Sense::hover());
    let painter = ui.painter().clone();
    record("capture.media", rect);
    let content = rect.shrink(1.);
    let view = egui::Rect::from_min_size(content.min, egui::vec2(inner, view_height));
    record("capture.view", view);
    match &footage.image {
        Some(image) => {
            painter.image(image.id(), view, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
        }
        None => {
            painter.rect_filled(view, 0, VIEW);
        }
    };
    let film = egui::Rect::from_min_max(egui::pos2(content.left(), view.bottom()), egui::pos2(content.right(), view.bottom() + film_height));
    painter.rect_filled(film, 0, FILM_FILL);
    let cell = (inner - 16. - 20.) / 5.;
    for (index, timecode) in footage.frames.iter().enumerate() {
        let frame = egui::Rect::from_min_size(
            egui::pos2(film.left() + 8. + (index % 5) as f32 * (cell + 5.), film.top() + 8. + (index / 5) as f32 * (frame_height + 5.)),
            egui::vec2(cell, frame_height),
        );
        let pressed = index == selected;
        let fill = if pressed { FRAME_ON } else { FRAME_FILL };
        let ink = if pressed { design::PAPER } else { design::INK };
        painter.rect_filled(frame, 5, fill);
        painter.rect_stroke(frame, 5, Stroke::new(1., if pressed { FRAME_ON } else { FRAME_BORDER }), egui::StrokeKind::Inside);
        let galley = line(ui, timecode, |value| RichText::new(value).size(13.).color(ink), cell - 10.);
        paint_line(&painter, egui::Rect::from_center_size(frame.center(), galley.size()), &galley);
        record_index("capture.frame", index, frame);
        let response = ui.interact(frame, ui.scope_id().with(("capture.frame", index)), egui::Sense::click());
        let name = timecode.as_str();
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, pressed, name));
        if response.clicked() {
            *chosen = index;
        }
    }
    let caption = egui::Rect::from_min_max(egui::pos2(content.left(), film.bottom()), content.max);
    let hud_text = if hud { copy.t("capture.hud.on.caption.1") } else { copy.t("capture.hud.off.caption.1") };
    let text = format!("{} \u{b7} {}", copy.t("capture.shared.caption.1"), hud_text);
    let galley = line(ui, &text, |value| RichText::new(value).size(10.).color(FOOT_INK), inner - 18.);
    record("capture.caption", caption);
    record_text("capture.caption.text", &text);
    painter.rect_filled(caption, 0, FOOT_FILL);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(caption.left() + 9., caption.top() + 6.), galley.size()), &galley);
    painter.hline(content.x_range(), caption.top(), Stroke::new(1., CAPTION_LINE));
    // 圆角：四角先用面板底色盖住，再补回对应区域的底色，最后描一圈边框。
    for (corner, color) in [(rect.left_top(), VIEW), (rect.right_top(), VIEW), (rect.left_bottom(), FOOT_FILL), (rect.right_bottom(), FOOT_FILL)] {
        let center = corner + egui::vec2(
            if corner.x == rect.left() { 9. } else { -9. },
            if corner.y == rect.top() { 9. } else { -9. },
        );
        painter.rect_filled(egui::Rect::from_two_pos(corner, center), 0, design::PAPER);
        painter.with_clip_rect(rect).circle_filled(center, 9., color);
    }
    painter.rect_stroke(rect, 9, Stroke::new(1., MEDIA_BORDER), egui::StrokeKind::Inside);
}

/// 分段切换（.seg）：内边距 3、选项间距 3、圆角 8；选项最小高 27、内边距 4 8、圆角 5，选中项白底带阴影。
pub(crate) fn segmented(ui: &mut egui::Ui, options: &[&str], chosen: &mut usize) {
    let cell_height = if cfg!(target_os = "android") { 44. } else { 27. };
    let galleys: Vec<_> = options.iter().map(|text| line(ui, text, |value| RichText::new(value).size(13.).color(SEG_INK), 160.)).collect();
    let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x + 16.).collect();
    let width = widths.iter().sum::<f32>() + 3. * (options.len() - 1) as f32 + 8.;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, cell_height + 8.), egui::Sense::hover());
    let painter = ui.painter().clone();
    record("capture.segmented", rect);
    painter.rect_filled(rect, 8, SEG_FILL);
    painter.rect_stroke(rect, 8, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
    let mut x = rect.left() + 4.;
    for (index, galley) in galleys.iter().enumerate() {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 4.), egui::vec2(widths[index], cell_height));
        let pressed = index == *chosen;
        let galley = if pressed {
            let shadow = egui::Shape::Rect(
                egui::epaint::RectShape::new(cell, 6, egui::Color32::from_rgba_premultiplied(36, 61, 89, 32), Stroke::NONE, egui::StrokeKind::Inside)
                    .with_blur_width(3.),
            );
            painter.add(shadow);
            painter.rect_filled(cell, 5, design::PAPER);
            line(ui, options[index], |value| RichText::new(value).size(13.).strong().color(SEG_ON_INK), 160.)
        } else {
            galley.clone()
        };
        paint_line(&painter, egui::Rect::from_center_size(cell.center(), galley.size()), &galley);
        record_index("capture.aspect", index, cell);
        let response = ui.interact(cell, ui.scope_id().with(("capture.aspect", index)), egui::Sense::click());
        let name = options[index];
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, pressed, name));
        if response.clicked() {
            *chosen = index;
        }
        x += widths[index] + 3.;
    }
}

/// 复选框（.checks label）：12px 文字，左侧 13px 方框，勾选时用主色填充并画白色对勾。
pub(crate) fn check(ui: &mut egui::Ui, label: &str, value: &mut bool, probe: &str) -> egui::Response {
    const CHECK_BORDER: egui::Color32 = egui::Color32::from_rgb(118, 118, 118);
    let width = ui.available_width();
    let height = if cfg!(target_os = "android") { 44. } else { 18. };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let painter = ui.painter().clone();
    let center_y = rect.center().y;
    let box_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 6.5, center_y), egui::vec2(13., 13.));
    let border = if *value { design::BLUE } else { CHECK_BORDER };
    painter.rect_filled(box_rect, 2, if *value { design::BLUE } else { design::PAPER });
    painter.rect_stroke(box_rect, 2, Stroke::new(1., border), egui::StrokeKind::Inside);
    if *value {
        let origin = box_rect.min;
        painter.add(egui::Shape::line(
            vec![origin + egui::vec2(2.5, 6.5), origin + egui::vec2(5., 9.), origin + egui::vec2(10., 3.5)],
            Stroke::new(2., design::PAPER),
        ));
    }
    let galley = line(ui, label, |value| RichText::new(value).size(12.).color(design::INK), width - 20.);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 20., center_y - galley.size().y / 2.), galley.size()), &galley);
    record(probe, rect);
    record_text(&format!("{probe}.value"), if *value { "on" } else { "off" });
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *value, label));
    if response.clicked() {
        *value = !*value;
    }
    response
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<CaptureIntent>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn record(name: &str, rect: egui::Rect) {
    PROBES.with_borrow_mut(|probes| probes.push((name.to_owned(), rect)));
}

#[cfg(test)]
fn record_index(name: &str, index: usize, rect: egui::Rect) {
    record(&format!("{name}.{index}"), rect);
}

#[cfg(test)]
fn record_text(name: &str, value: &str) {
    TEXTS.with_borrow_mut(|texts| texts.push((name.to_owned(), value.to_owned())));
}

#[cfg(test)]
fn record_panel(ui: &egui::Ui, top: egui::Pos2, name: &str) {
    let bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
    record(name, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), top.y), egui::pos2(ui.max_rect().right(), bottom)));
}

#[cfg(not(test))]
fn record(_name: &str, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_index(_name: &str, _index: usize, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_text(_name: &str, _value: &str) {}

#[cfg(not(test))]
fn record_panel(_ui: &egui::Ui, _top: egui::Pos2, _name: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn footage() -> Footage {
        Footage {
            run: "Run #042 / r16".to_owned(),
            frames: ["00:03", "00:08", "00:12", "00:17", "00:21", "00:26"].map(str::to_owned).to_vec(),
            image: None,
        }
    }

    fn rect<'a>(probes: &'a [(String, egui::Rect)], name: &str) -> egui::Rect {
        probes.iter().rev().find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}；已有 {:?}", probes.iter().map(|(key, _)| key).collect::<Vec<_>>())).1
    }

    fn text<'a>(texts: &'a [(String, String)], name: &str) -> &'a str {
        texts.iter().rev().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("缺少文本探针 {name}"))
    }

    fn near(actual: f32, expected: f32, what: &str) {
        assert!((actual - expected).abs() < 0.6, "{what}: {actual} ≠ {expected}");
    }

    fn style(ctx: &egui::Context) {
        ctx.global_style_mut(|style| {
            for kind in [egui::TextStyle::Heading, egui::TextStyle::Body, egui::TextStyle::Button, egui::TextStyle::Small] {
                style.text_styles.insert(kind, egui::FontId::new(13., egui::FontFamily::Proportional));
            }
            style.spacing.item_spacing = egui::vec2(8., 8.);
        });
    }

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut CapturePanel, footage: Option<&Footage>, stale: bool, events: Vec<egui::Event>) {
        ctx.run_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        }, |ctx| ctx.root_ui(|ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(design::CANVAS))
                .show(ui, |ui| {
                    let facts = CaptureFacts { footage, cover_stale: stale, busy: false };
                    INTENT.with_borrow_mut(|slot| *slot = panel.show(ui, map_copy::Copy::for_test(0), facts));
                });
        })).drop_without_applying_deltas();
    }

    fn take() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        (PROBES.with_borrow_mut(std::mem::take), TEXTS.with_borrow_mut(std::mem::take))
    }

    fn render(size: egui::Vec2, panel: &mut CapturePanel, footage: Option<&Footage>, stale: bool) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        let ctx = egui::Context::default();
        style(&ctx);
        draw(&ctx, size, panel, footage, stale, Vec::new());
        take()
    }

    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut CapturePanel, footage: Option<&Footage>, target: egui::Pos2) {
        // 命中测试按上一帧的指针位置计算：先单独移动一帧，再按下、松开，与真实操作一致。
        draw(ctx, size, panel, footage, false, vec![egui::Event::PointerMoved(target)]);
        take();
        draw(ctx, size, panel, footage, false, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        take();
        draw(ctx, size, panel, footage, false, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
    }

    /// 状态在松开那一帧的点击处理之后才改变；意图要在补帧之前读取，状态在补帧之后读取。
    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut CapturePanel, footage: Option<&Footage>) {
        draw(ctx, size, panel, footage, false, Vec::new());
    }

    #[test]
    fn empty_state_has_no_media_and_disabled_review() {
        // 没有合格画面：按状态补稿写明来源、时间点与裁切设置都在等待媒体；左栏入口去试玩记录。
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = CapturePanel::default();
        settle(&ctx, size, &mut panel, None);
        let (probes, texts) = take();
        assert_eq!(text(&texts, "capture.state"), "empty");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("capture.media") && !key.starts_with("capture.frame")), "没有录像时不画取景框");
        let (state, state_texts) = state_panel::take_probes();
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "没有录像时审阅按钮不可用");
        assert!(state_texts.iter().any(|(key, _)| key == "state.row.1"), "时间点一行显示为空");
        // 画出状态画板的分支登记画板标题键。
        assert_eq!(crate::shell::take_board_page(), Some("states.capture-empty.page"));
        click(&ctx, size, &mut panel, None, rect(&state, "state.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(CaptureIntent::GoToRuns));
    }
    #[test]
    fn footage_shows_media_frames_and_caption() {
        let footage = footage();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = CapturePanel::default();
        let (probes, texts) = render(size, &mut panel, Some(&footage), false);
        assert_eq!(text(&texts, "capture.state"), "crop");
        let media = rect(&probes, "capture.media");
        let view = rect(&probes, "capture.view");
        near(view.height(), view.width() / 1.9, "画面比例 1.9");
        near(media.width() - view.width(), 2., "取景框描边");
        let first = rect(&probes, "capture.frame.0");
        let sixth = rect(&probes, "capture.frame.5");
        near(first.height(), if cfg!(target_os = "android") { 44. } else { 34. }, "帧高");
        assert!(sixth.top() > first.bottom(), "第 6 帧换到第二行");
        near(sixth.left(), first.left(), "第二行从第一列开始");
        near(rect(&probes, "capture.caption").height(), 26., "说明条高");
        assert!(text(&texts, "capture.caption.text").ends_with("Game HUD excluded"));
        assert_eq!(text(&texts, "capture.source.run"), "Run #042 / r16");
        assert_eq!(text(&texts, "capture.source.time"), "00:03");
        near(rect(&probes, "capture.source").left() - rect(&probes, "capture.framing").right(), 14., "栏间");
        click(&ctx, size, &mut panel, Some(&footage), rect(&probes, "capture.frame.3").center());
        settle(&ctx, size, &mut panel, Some(&footage));
        let (fresh, texts) = take();
        assert_eq!(text(&texts, "capture.source.time"), "00:17");
        click(&ctx, size, &mut panel, Some(&footage), rect(&fresh, "capture.aspect.1").center());
        click(&ctx, size, &mut panel, Some(&footage), rect(&fresh, "capture.check.hud").center());
        settle(&ctx, size, &mut panel, Some(&footage));
        let (_, texts) = take();
        assert!(text(&texts, "capture.caption.text").ends_with("Keep game HUD selected"));
    }

    #[test]
    fn review_then_adopt() {
        let footage = footage();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = CapturePanel::default();
        draw(&ctx, size, &mut panel, Some(&footage), false, Vec::new());
        let (probes, _) = take();
        click(&ctx, size, &mut panel, Some(&footage), rect(&probes, "capture.primary").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), None, "进入审阅不直接采用");
        settle(&ctx, size, &mut panel, Some(&footage));
        let (fresh, texts) = take();
        assert_eq!(text(&texts, "capture.state"), "adopt");
        assert_eq!(text(&texts, "capture.primary.label"), "capture.adopt.button.1");
        click(&ctx, size, &mut panel, Some(&footage), rect(&fresh, "capture.primary").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(CaptureIntent::Adopt));
    }

    #[test]
    fn stale_cover_is_kept_until_recapture() {
        let footage = footage();
        let mut panel = CapturePanel::default();
        let (probes, texts) = render(egui::vec2(1440., 960.), &mut panel, Some(&footage), true);
        assert_eq!(text(&texts, "capture.state"), "stale");
        assert!(probes.iter().all(|(key, _)| key != "capture.notice.action"), "旧封面状态没有额外操作");
    }

    #[test]
    fn phone_stacks_source_below_framing() {
        let footage = footage();
        let mut panel = CapturePanel::default();
        let (probes, _) = render(egui::vec2(390., 844.), &mut panel, Some(&footage), false);
        let framing = rect(&probes, "capture.framing");
        let source = rect(&probes, "capture.source");
        near(framing.width(), 390., "取景面板整行宽");
        assert!(source.top() >= framing.bottom() + 11., "来源面板排在取景之后");
    }

    #[test]
    fn trailer_button_opens_clip() {
        let footage = footage();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = CapturePanel::default();
        draw(&ctx, size, &mut panel, Some(&footage), false, Vec::new());
        let (probes, _) = take();
        click(&ctx, size, &mut panel, Some(&footage), rect(&probes, "capture.trailer").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(CaptureIntent::EditTrailer));
    }

}
