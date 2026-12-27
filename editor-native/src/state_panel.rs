//! 状态补稿的共用版式（authoring-ui-clarifications-20261207-draft.2 的状态画板）。
//! 左栏「当前内容」放插图块、说明和一个主操作；右栏「状态与下一步」放状态标签、逐条原因、
//! 一个整宽按钮和两行说明。禁用原因直接写在行里，不依赖悬停提示。
use crate::{
    design::{self, Tone},
    icons, shell::{line, paint_line},
};
use eframe::egui::{self, RichText, Stroke};

const ILLUSTRATION_FILL: egui::Color32 = egui::Color32::from_rgb(246, 249, 253);
const ROW_FILL: egui::Color32 = egui::Color32::from_rgb(247, 249, 253);
const DISABLED_FILL: egui::Color32 = egui::Color32::from_rgb(237, 240, 245);
const DISABLED_INK: egui::Color32 = egui::Color32::from_rgb(140, 154, 172);
const STATUS_INK: egui::Color32 = egui::Color32::from_rgb(106, 123, 147);
const NOTE_INK: egui::Color32 = egui::Color32::from_rgb(97, 116, 141);
const ICON_INK: egui::Color32 = egui::Color32::from_rgb(164, 180, 200);
const DARK_BLOCK: egui::Color32 = egui::Color32::from_rgb(20, 43, 62);
const DARK_ICON: egui::Color32 = egui::Color32::from_rgb(152, 175, 196);
const DARK_TITLE: egui::Color32 = egui::Color32::from_rgb(226, 237, 246);
const DARK_NOTE: egui::Color32 = egui::Color32::from_rgb(175, 196, 214);

#[derive(Clone)]
pub(crate) struct Content<'a> {
    pub heading: &'a str,
    pub icon: &'a str,
    pub title: String,
    /// 插图块里的说明；设计评审专用的说明在生产页面不传。
    pub note: Option<String>,
    /// 插图块下方的说明；没有时不占高度。
    pub footnote: Option<String>,
    /// 插图块用深色视口底（场景空态）或浅色底。
    pub dark: bool,
    /// 左栏主操作：文字与是否可用。
    pub action: (&'a str, bool),
}

#[derive(Clone)]
pub(crate) struct Status<'a> {
    pub heading: &'a str,
    pub pill: (&'a str, Tone),
    pub rows: Vec<String>,
    /// 右栏整宽按钮：文字与是否可用。
    pub button: (&'a str, bool),
    /// 右栏底部说明；设计评审专用的两行规范在生产页面不传。
    pub notes: Vec<String>,
}

/// 用户这次点了哪个按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Picked {
    Action,
    Button,
}

// 画板里的固定纵向节奏（相对各栏顶部的像素）：标题 20/21.6，插图块距标题 20.4、高 404，
// 其下说明距块 31，主按钮距说明 71.5、高 44，底边距 44；右栏标签距标题 10.4、高 26，原因行距标签 24。
const PAD: f32 = 20.;
const BLOCK_TOP: f32 = 62.;
const BLOCK_HEIGHT: f32 = 404.;
const FOOTNOTE_GAP: f32 = 31.;
const ACTION_GAP: f32 = 71.5;
const BUTTON_HEIGHT: f32 = 44.;
const BOTTOM: f32 = 44.;
const PILL_TOP: f32 = 52.;
const PILL_HEIGHT: f32 = 26.;
const ROWS_TOP: f32 = 102.;
const ROW_HEIGHT: f32 = 68.;
const ROW_GAP: f32 = 12.;
const STATUS_BOTTOM: f32 = 68.;
const NOTE_LINE: f32 = 21.;
const NOTES_GAP: f32 = 21.;

fn wrapped(ui: &egui::Ui, text: &str, size: f32, color: egui::Color32, strong: bool, width: f32) -> std::sync::Arc<egui::Galley> {
    let rich = RichText::new(text).size(size).color(color);
    let widget: egui::WidgetText = if strong { rich.strong() } else { rich }.into();
    widget.into_galley(ui, Some(egui::TextWrapMode::Wrap), width.max(1.), egui::TextStyle::Body)
}

/// 左栏内容高度：插图块固定高，说明随折行增长。
fn content_height(ui: &egui::Ui, content: &Content<'_>, width: f32) -> f32 {
    BLOCK_TOP + BLOCK_HEIGHT + action_offset(ui, content, width) + BUTTON_HEIGHT + BOTTOM
}

// 主按钮相对插图块底边的距离：有说明时按画板的两个间距，没有说明时留 48。
fn action_offset(ui: &egui::Ui, content: &Content<'_>, width: f32) -> f32 {
    match &content.footnote {
        Some(footnote) => {
            let galley = wrapped(ui, footnote, 13., STATUS_INK, false, width - PAD * 2. - 40.);
            FOOTNOTE_GAP + galley.size().y + ACTION_GAP
        }
        None => 48.,
    }
}

/// 右栏最小内容高度：原因行随折行增长，按钮与两行说明贴在底部。
fn status_height(ui: &egui::Ui, status: &Status<'_>, width: f32) -> f32 {
    let mut rows = ROW_GAP;
    for text in &status.rows {
        let galley = wrapped(ui, text, 13., STATUS_INK, false, width - PAD * 2. - 32.);
        rows += ROW_HEIGHT.max(24. + galley.size().y) + ROW_GAP;
    }
    let notes = status.notes.iter().map(|_| NOTE_LINE).sum::<f32>();
    ROWS_TOP + rows + 24. + BUTTON_HEIGHT + if notes > 0. { NOTES_GAP + notes } else { 0. } + STATUS_BOTTOM
}

/// 固定尺寸的主按钮：圆角 8、高 44，文字 13px 加粗、左内边距 16；禁用时用灰底灰字并保留点击区域。
fn flat_button(ui: &mut egui::Ui, rect: egui::Rect, label: &str, enabled: bool, probe: &str) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(("state.button", probe)),
        if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let painter = ui.painter();
    let (fill, ink) = if enabled { (design::BLUE, design::PAPER) } else { (DISABLED_FILL, DISABLED_INK) };
    painter.rect_filled(rect, 8, fill);
    let galley = line(ui, label, |value| RichText::new(value).size(13.).strong().color(ink), rect.width() - 32.);
    let text = egui::Rect::from_min_size(egui::pos2(rect.left() + 16., rect.center().y - galley.size().y / 2.), galley.size());
    paint_line(painter, text, &galley);
    record(probe, rect);
    record_text(&format!("{probe}.enabled"), if enabled { "true" } else { "false" });
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, false, label));
    response.clicked()
}

fn content_panel(ui: &mut egui::Ui, content: &Content<'_>, height: f32) -> bool {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 12, design::PAPER);
    painter.rect_stroke(rect, 12, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
    let inner = rect.shrink(PAD);
    let heading = line(ui, content.heading, |value| RichText::new(value).size(16.).strong().color(design::INK), inner.width());
    paint_line(&painter, egui::Rect::from_min_size(inner.min, heading.size()), &heading);
    // 插图块：类型图标 40px 在上方居中，标题与说明左对齐缩进 40。
    let block = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + BLOCK_TOP), egui::vec2(inner.width(), BLOCK_HEIGHT));
    // 浅色块是普通空态；深色块表示场景视口里没有对象，文字换成浅色。
    let (block_fill, block_border, title_ink, note_ink, icon_ink) = if content.dark {
        (DARK_BLOCK, design::LINE, DARK_TITLE, DARK_NOTE, DARK_ICON)
    } else {
        (ILLUSTRATION_FILL, design::LINE, design::INK, NOTE_INK, ICON_INK)
    };
    painter.rect_filled(block, 10, block_fill);
    if block_border != egui::Color32::TRANSPARENT {
        painter.rect_stroke(block, 10, Stroke::new(1., block_border), egui::StrokeKind::Inside);
    }
    icons::paint(&painter, egui::Rect::from_min_size(egui::pos2(block.center().x - 20., block.top() + 73.), egui::vec2(40., 40.)), content.icon, icon_ink);
    let text_width = block.width() - 80.;
    let title = wrapped(ui, &content.title, 21., title_ink, true, text_width);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(block.left() + 40., block.top() + 143.), title.size()), &title);
    if let Some(note) = &content.note {
        let note = wrapped(ui, note, 14., note_ink, false, text_width);
        // 单行沿用画板基线；窄屏或长译文换行后，从标题的实际底边开始排说明。
        let note_y = (block.top() + 184.).max(block.top() + 143. + title.size().y + 12.);
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(block.left() + 40., note_y), note.size()), &note);
    }
    record("state.block", block);
    record_text("state.title", &content.title);
    if let Some(footnote) = &content.footnote {
        let footnote = wrapped(ui, footnote, 13., STATUS_INK, false, inner.width() - 40.);
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(inner.left() + 20., block.bottom() + FOOTNOTE_GAP), footnote.size()), &footnote);
    }
    let action = egui::Rect::from_min_size(
        egui::pos2(inner.left() + 20., block.bottom() + action_offset(ui, content, width)), egui::vec2(200., BUTTON_HEIGHT));
    flat_button(ui, action, content.action.0, content.action.1, "state.action")
}

fn status_panel(ui: &mut egui::Ui, status: &Status<'_>, height: f32) -> bool {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 12, design::PAPER);
    painter.rect_stroke(rect, 12, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
    let inner = rect.shrink(PAD);
    let heading = line(ui, status.heading, |value| RichText::new(value).size(16.).strong().color(design::INK), inner.width());
    paint_line(&painter, egui::Rect::from_min_size(inner.min, heading.size()), &heading);
    let pill_rect = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + PILL_TOP), egui::vec2(inner.width(), PILL_HEIGHT));
    let mut pill_row = ui.new_child(egui::UiBuilder::new().max_rect(pill_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let pill = design::pill(&mut pill_row, status.pill.0, status.pill.1);
    record("state.pill", pill.rect);
    let mut y = rect.top() + ROWS_TOP;
    for (index, text) in status.rows.iter().enumerate() {
        let galley = wrapped(ui, text, 13., STATUS_INK, false, inner.width() - 32.);
        let row = egui::Rect::from_min_size(egui::pos2(inner.left(), y), egui::vec2(inner.width(), ROW_HEIGHT.max(24. + galley.size().y)));
        painter.rect_filled(row, 8, ROW_FILL);
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(row.left() + 16., row.top() + 12.), galley.size()), &galley);
        record_index("state.row", index, row);
        record_text(&format!("state.row.{index}"), text);
        y = row.bottom() + ROW_GAP;
    }
    // 按钮与两行说明贴在底部：说明底边距 68，按钮在说明上方 21。
    let notes_bottom = rect.bottom() - STATUS_BOTTOM;
    let count = status.notes.len();
    let notes_height = NOTE_LINE * count as f32 + if count > 0 { NOTES_GAP } else { 0. };
    let style = |value: &str| RichText::new(value).size(12.).color(STATUS_INK);
    for (index, note) in status.notes.iter().enumerate() {
        let galley = line(ui, note, style, inner.width());
        let note_top = notes_bottom - NOTE_LINE * (count - index) as f32;
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(inner.left(), note_top), galley.size()), &galley);
    }
    let button = egui::Rect::from_min_max(egui::pos2(inner.left(), notes_bottom - notes_height - BUTTON_HEIGHT), egui::pos2(inner.right(), notes_bottom - notes_height));
    flat_button(ui, button, status.button.0, status.button.1, "state.button")
}

/// 绘制状态画板：宽度 525 以上为左右两栏（802 : 396，栏间 18），否则上下堆叠。
pub(crate) fn show(ui: &mut egui::Ui, content: Content<'_>, status: Status<'_>) -> Option<Picked> {
    let width = ui.available_width();
    let mut picked = None;
    if width >= 525. {
        let right = ((width - 18.) * 396. / 1198.).max(240.);
        let left = width - 18. - right;
        let height = content_height(ui, &content, left).max(status_height(ui, &status, right));
        let areas = ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 18.;
            let left_area = ui.allocate_ui_with_layout(egui::vec2(left, height), egui::Layout::top_down(egui::Align::Min),
                |ui| { if content_panel(ui, &content, height) { picked = Some(Picked::Action); } }).response.rect;
            let right_area = ui.allocate_ui_with_layout(egui::vec2(right, height), egui::Layout::top_down(egui::Align::Min),
                |ui| { if status_panel(ui, &status, height) { picked = Some(Picked::Button); } }).response.rect;
            (left_area, right_area)
        }).inner;
        record("state.content", areas.0);
        record("state.status", areas.1);
    } else {
        let content_top = ui.cursor().min;
        if content_panel(ui, &content, content_height(ui, &content, width)) {
            picked = Some(Picked::Action);
        }
        record("state.content", egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), content_top.y), egui::pos2(ui.max_rect().right(), ui.cursor().min.y)));
        ui.add_space(18.);
        let status_top = ui.cursor().min;
        if picked.is_none() && status_panel(ui, &status, status_height(ui, &status, width)) {
            picked = Some(Picked::Button);
        }
        record("state.status", egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), status_top.y), egui::pos2(ui.max_rect().right(), ui.cursor().min.y)));
    }
    picked
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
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
pub(crate) fn take_probes() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
    (PROBES.with_borrow_mut(std::mem::take), TEXTS.with_borrow_mut(std::mem::take))
}

#[cfg(not(test))]
fn record(_name: &str, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_index(_name: &str, _index: usize, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_text(_name: &str, _value: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(action: bool) -> Content<'static> {
        Content { heading: "Current content", icon: "检查点", title: "This scene has no tunable parameter".to_owned(),
            note: Some("No example guard or speed is prefilled.".to_owned()),
            footnote: Some("Object, saved value, range and unit come from the actual scene.".to_owned()),
            dark: false,
            action: ("Back to scene", action) }
    }

    fn status(rows: &[&str], button: bool) -> Status<'static> {
        Status { heading: "Status and next step", pill: ("Not yet available", Tone::Warn),
            rows: rows.iter().map(|row| (*row).to_owned()).collect(), button: ("Play with these values", button),
            notes: vec!["Reasons are visible without hovering.".to_owned(), "Availability follows actual capability.".to_owned()] }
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

    fn draw(ctx: &egui::Context, size: egui::Vec2, action: bool, button: bool, events: Vec<egui::Event>) -> Option<Picked> {
        let rows = ["Variant: saved revision / playtest draft", "Playtest: not provided in this version",
            "Adopt selected parameters: no parameter available", "Draft is kept when leaving"];
        let mut picked = None;
        ctx.run_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        }, |ctx| ctx.root_ui(|ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(design::CANVAS))
                .show(ui, |ui| { picked = show(ui, content(action), status(&rows, button)); });
        })).drop_without_applying_deltas();
        picked
    }

    fn take() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        (PROBES.with_borrow_mut(std::mem::take), TEXTS.with_borrow_mut(std::mem::take))
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧。
    fn click(ctx: &egui::Context, size: egui::Vec2, action: bool, button: bool, target: egui::Pos2) -> Option<Picked> {
        draw(ctx, size, action, button, vec![egui::Event::PointerMoved(target)]);
        take();
        draw(ctx, size, action, button, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        take();
        draw(ctx, size, action, button, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ])
    }

    #[test]
    fn desktop_columns_follow_the_state_board() {
        // 1216 宽的桌面内容区：左栏 802、右栏 396、栏间 18，两栏等高；插图块 404、原因行 68、按钮 44。
        let ctx = egui::Context::default();
        style(&ctx);
        assert_eq!(draw(&ctx, egui::vec2(1216., 900.), true, false, Vec::new()), None);
        let (probes, texts) = take();
        let left = rect(&probes, "state.content");
        let right = rect(&probes, "state.status");
        near(left.width(), 802., "左栏宽");
        near(right.width(), 396., "右栏宽");
        near(right.left() - left.right(), 18., "栏间");
        near(left.height(), right.height(), "两栏等高");
        near(rect(&probes, "state.block").height(), 404., "插图块高");
        near(rect(&probes, "state.row.0").height(), 68., "原因行高");
        near(rect(&probes, "state.row.1").top() - rect(&probes, "state.row.0").bottom(), 12., "原因行间");
        near(rect(&probes, "state.action").height(), 44., "左栏按钮高");
        near(rect(&probes, "state.button").height(), 44., "右栏按钮高");
        near(rect(&probes, "state.button").width(), right.width() - 40., "右栏按钮整宽");
        near(right.bottom() - rect(&probes, "state.button").bottom(), 68. + 42. + 21., "右栏按钮贴在说明上方");
        assert_eq!(text(&texts, "state.button.enabled"), "false", "原因行说明了不可用时按钮禁用");
        assert_eq!(text(&texts, "state.row.1"), "Playtest: not provided in this version");
    }

    #[test]
    fn narrow_stacks_status_below_content() {
        let ctx = egui::Context::default();
        style(&ctx);
        draw(&ctx, egui::vec2(390., 1400.), true, true, Vec::new());
        let (probes, _) = take();
        let left = rect(&probes, "state.content");
        let right = rect(&probes, "state.status");
        near(left.width(), 390., "窄屏左栏整行宽");
        near(right.width(), 390., "窄屏右栏整行宽");
        assert!(right.top() >= left.bottom() + 17., "右栏排在左栏之后");
    }

    #[test]
    fn only_enabled_buttons_respond() {
        let ctx = egui::Context::default();
        style(&ctx);
        draw(&ctx, egui::vec2(1216., 900.), true, false, Vec::new());
        let (probes, _) = take();
        assert_eq!(click(&ctx, egui::vec2(1216., 900.), true, false, rect(&probes, "state.action").center()), Some(Picked::Action));
        assert_eq!(click(&ctx, egui::vec2(1216., 900.), true, false, rect(&probes, "state.button").center()), None);
        draw(&ctx, egui::vec2(1216., 900.), false, true, Vec::new());
        let (probes, _) = take();
        assert_eq!(click(&ctx, egui::vec2(1216., 900.), false, true, rect(&probes, "state.action").center()), None);
        assert_eq!(click(&ctx, egui::vec2(1216., 900.), false, true, rect(&probes, "state.button").center()), Some(Picked::Button));
    }
}
