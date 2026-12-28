//! 预告剪辑画板：片段时间轴、播放头、视频设置与编码状态。
//! 片段来自已保存的试玩；编码组件、编码任务与读回结果取真实状态，不展示示例媒体。
use crate::{
    design::{self, ButtonKind, Tone},
    map_copy, shell::{line, paint_line},
    state_panel::{self, Content, Picked, Status},
    workflow_panel::entries,
};
use eframe::egui::{self, RichText, Stroke};

const MEDIA_BORDER: egui::Color32 = egui::Color32::from_rgb(220, 230, 243);
const FOOT_FILL: egui::Color32 = egui::Color32::from_rgb(249, 251, 255);
const FOOT_INK: egui::Color32 = egui::Color32::from_rgb(66, 90, 119);
const TRACK: egui::Color32 = egui::Color32::from_rgb(213, 217, 223);
/// 禁用原因的文字颜色：与状态画板原因行同一灰蓝，规则要求原因直接可见。
const REASON_INK: egui::Color32 = egui::Color32::from_rgb(106, 123, 147);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encode {
    Idle,
    Running,
    Failed,
    Done,
}

/// 时间轴上的一个片段：标题与在来源录像中的起止时间。
pub(crate) struct Clip {
    pub title: String,
    pub range: String,
}

#[derive(Clone, Copy)]
pub(crate) struct ClipFacts<'a> {
    pub clips: &'a [Clip],
    /// 时间轴总长（秒）。
    pub seconds: u32,
    /// 本机是否有已核验的编码组件。
    pub encoder_available: bool,
    pub encode: Encode,
    /// 播放头处的真实画面；录像读取方尚未解码时为 None。
    pub frame: Option<&'a egui::TextureHandle>,
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipIntent {
    /// 导出本机 MP4，或在中断后只重试视频。
    Export,
    CancelEncode,
    /// 读回通过后加入素材库。
    Adopt,
    /// 查看缺少的编码组件。
    SeeEncoder,
    BackToCapture,
}

#[derive(Default)]
pub(crate) struct ClipPanel {
    order: Vec<usize>,
    position: u32,
    title: String,
    captions: String,
}

fn clock(seconds: u32) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

/// 规则「禁用原因要在画面可见，不只在悬停提示里」：把悬停提示里的同一条原因画在禁用按钮正下方，
/// 字号 12、与按钮间距 6 逻辑像素、颜色 REASON_INK，宽度不够时折行；原有悬停提示保留。
/// 返回原因文字的矩形；布局测试用探针断言位置、字号与文本。
fn disabled_reason(ui: &mut egui::Ui, below: egui::Rect, width: f32, text: &str, probe: &str) -> egui::Rect {
    const FONT: f32 = 12.;
    let widget: egui::WidgetText = RichText::new(text).size(FONT).color(REASON_INK).into();
    let galley = widget.into_galley(ui, Some(egui::TextWrapMode::Wrap), width.max(1.), egui::TextStyle::Body);
    let rect = egui::Rect::from_min_size(egui::pos2(below.left(), below.bottom() + 6.), galley.size());
    // 在流式布局里占住从当前游标到原因底部的高度（不足按 0 处理），后续内容排在原因之后，不与文字重叠。
    let reserved = (rect.bottom() - ui.cursor().min.y).max(0.);
    ui.allocate_exact_size(egui::vec2(width.max(1.), reserved), egui::Sense::hover());
    ui.painter().galley(rect.min, galley, egui::Color32::PLACEHOLDER);
    record(probe, rect);
    record_text(probe, text);
    // 字号按规则固定 12，记录实际值供布局测试断言。
    record_text(&format!("{probe}.font"), &FONT.to_string());
    rect
}

impl ClipPanel {
    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: ClipFacts<'_>) -> Option<ClipIntent> {
        let state = match facts.encode {
            Encode::Running => "encoding",
            Encode::Failed => "failed",
            Encode::Done => "done",
            Encode::Idle if !facts.encoder_available => "missing",
            Encode::Idle => "edit",
        };
        let (tone, title, note) = match state {
            "encoding" => (Tone::Info, "clip.encoding.banner.1", "clip.encoding.note.1"),
            "missing" => (Tone::Warn, "clip.missing.banner.1", "clip.missing.note.1"),
            "failed" => (Tone::Error, "clip.failed.banner.1", "clip.failed.note.1"),
            "done" => (Tone::Ok, "clip.done.banner.1", "clip.done.note.1"),
            _ => (Tone::Info, "clip.edit.banner.1", "clip.edit.note.1"),
        };
        design::banner(ui, tone, copy.t(title), copy.t(note), |_ui| {});
        record_text("clip.state", state);
        if facts.clips.is_empty() && !facts.encoder_available {
            // 既没有片段也没有编码组件：按状态补稿写明媒体来源、编码能力与导出都不可用。
            let rows = vec![
                copy.t("states.clip-empty.row.1").to_owned(),
                copy.t("clip.ui.encoder").to_owned(),
                copy.t("states.clip-empty.row.3").to_owned(),
                copy.t("states.clip-empty.row.4").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.shared.content"), icon: "影片", title: copy.t("states.clip-empty.title").to_owned(),
                note: Some(copy.t("clip.ui.empty").to_owned()), footnote: None, dark: false,
                action: (copy.t("states.clip-empty.action"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("clip.shared.button.5"), false), notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("states.clip-empty.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(ClipIntent::BackToCapture),
                _ => None,
            };
        }
        ui.add_space(6.);
        // 片段数量变化时按来源顺序重排；播放头不超出时间轴。
        if self.order.len() != facts.clips.len() {
            self.order = (0..facts.clips.len()).collect();
        }
        self.position = self.position.min(facts.seconds);
        record_text("clip.position", &clock(self.position));
        let mut intent = None;
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.timeline(ui, copy, &facts)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| intent = self.settings(ui, copy, &facts, state)).response.rect;
                (left_area, right_area)
            }).inner;
        } else {
            self.timeline(ui, copy, &facts);
            ui.add_space(12.);
            intent = self.settings(ui, copy, &facts, state);
        }
        intent
    }

    /// 左栏预告片段：播放头画面、时间轴滑杆与可上下移动的片段列表。
    fn timeline(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: &ClipFacts<'_>) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("clip.shared.heading.1"));
            ui.spacing_mut().item_spacing.y = 12.;
            preview(ui, copy.t("clip.shared.caption.1"), facts.frame);
            rail(ui, facts.seconds, &mut self.position);
            if facts.clips.is_empty() {
                let note = ui.label(RichText::new(copy.t("clip.ui.empty")).size(13.).color(design::MUTED));
                record("clip.empty", note.rect);
            }
            let mut moved = None;
            for (row, index) in self.order.iter().copied().enumerate() {
                let Some(clip) = facts.clips.get(index) else { continue };
                let down = row + 1 < self.order.len();
                let up = row > 0;
                let before = ui.cursor().min;
                design::list_row(ui, &clip.title, Some(&clip.range), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        if up {
                            let response = ui.add(design::tool(copy.t("clip.shared.button.2"), None, false));
                            record_index("clip.up", row, response.rect);
                            if response.clicked() {
                                moved = Some((row, row - 1));
                            }
                        }
                        if down {
                            let response = ui.add(design::tool(copy.t("clip.shared.button.1"), None, false));
                            record_index("clip.down", row, response.rect);
                            if response.clicked() {
                                moved = Some((row, row + 1));
                            }
                        }
                    });
                });
                let after = ui.cursor().min.y - ui.spacing().item_spacing.y;
                record_index("clip.row", row, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), before.y), egui::pos2(ui.max_rect().right(), after)));
                record_text(&format!("clip.row.{row}.title"), &clip.title);
            }
            if let Some((from, to)) = moved {
                self.order.swap(from, to);
            }
        });
        record_panel(ui, top, "clip.timeline");
    }

    /// 右栏视频设置：标题、字幕、音轨与容器信息，以及随编码状态变化的操作。
    fn settings(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: &ClipFacts<'_>, state: &str) -> Option<ClipIntent> {
        let mut intent = None;
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("clip.shared.heading.2"));
            ui.spacing_mut().item_spacing.y = 12.;
            let title = design::field(ui, copy.t("clip.shared.label.1"), &mut self.title);
            record("clip.title", title.rect);
            let captions = design::field(ui, copy.t("clip.shared.label.2"), &mut self.captions);
            record("clip.captions", captions.rect);
            entries(ui, &[
                (copy.t("clip.shared.label.3"), copy.t("clip.shared.value.3")),
                (copy.t("clip.shared.label.4"), "MP4"),
                (copy.t("clip.shared.label.5"), copy.t("clip.shared.note.1")),
            ]);
            // 禁用的主操作与缺组件工具会带出按钮行，原因画在按钮正下方。
            let mut export = None;
            let mut encoder_tool = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                match state {
                    "encoding" => {
                        let response = ui.add(design::button(copy.t("clip.shared.button.3"), Some("停止"), ButtonKind::Danger));
                        record("clip.primary", response.rect);
                        record_text("clip.primary.label", "clip.shared.button.3");
                        record_text("clip.primary.enabled", "true");
                        if response.clicked() {
                            intent = Some(ClipIntent::CancelEncode);
                        }
                    }
                    "done" => {
                        let response = ui.add(design::button(copy.t("clip.done.button.1"), Some("对勾"), ButtonKind::Primary));
                        record("clip.primary", response.rect);
                        record_text("clip.primary.label", "clip.done.button.1");
                        record_text("clip.primary.enabled", "true");
                        if response.clicked() {
                            intent = Some(ClipIntent::Adopt);
                        }
                    }
                    _ => {
                        // 中断后只重试视频；缺编码组件或没有片段时导出不可用并说明原因。
                        let failed = state == "failed";
                        let enabled = if failed { facts.encoder_available && !facts.busy } else { facts.encoder_available && !facts.clips.is_empty() && !facts.busy };
                        let label = if failed { "clip.missing.button.1" } else { "clip.shared.button.5" };
                        let response = ui.add_enabled(enabled, design::button(copy.t(label), Some("影片"), ButtonKind::Primary));
                        record("clip.primary", response.rect);
                        record_text("clip.primary.label", label);
                        record_text("clip.primary.enabled", if enabled { "true" } else { "false" });
                        if !enabled {
                            let reason = if facts.encoder_available { copy.t("clip.ui.empty") } else { copy.t("clip.ui.encoder") };
                            let _ = response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(reason).size(12.)); });
                            // 原因带出按钮行：在按钮正下方直接画出，不只放在悬停提示里。
                            export = Some((response.rect, reason, "clip.export.reason"));
                        }
                        if response.clicked() {
                            intent = Some(ClipIntent::Export);
                        }
                    }
                }
                if state == "missing" {
                    // 原稿里这是切到缺组件状态的评审开关；真实应用里在缺组件状态下打开组件面板。
                    let response = ui.add(design::tool(copy.t("clip.shared.button.6"), Some("组件包"), false));
                    record("clip.encoder", response.rect);
                    encoder_tool = Some(response.rect);
                    if response.clicked() {
                        intent = Some(ClipIntent::SeeEncoder);
                    }
                }
            });
            // 规则「禁用原因要在画面可见」：导出不可用的原因画在按钮正下方；缺组件状态里
            // 按钮行右侧还有查看组件的工具，原因折行宽度限制到它左侧，互不重叠。
            if let Some((rect, reason, probe)) = export {
                let max_right = ui.max_rect().right();
                let width = encoder_tool.map_or(max_right, |tool| (tool.left() - 8.).min(max_right)) - rect.left();
                disabled_reason(ui, rect, width, reason, probe);
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add(design::tool(copy.t("clip.shared.button.7"), Some("相机"), false));
                record("clip.back", response.rect);
                if response.clicked() {
                    intent = Some(ClipIntent::BackToCapture);
                }
            });
        });
        record_panel(ui, top, "clip.settings");
        intent
    }
}

/// 播放头画面（figure.media）：比例 1.9，下方 10px 说明条；没有解码画面时填深色底。
pub(crate) fn preview(ui: &mut egui::Ui, caption: &str, frame: Option<&egui::TextureHandle>) {
    preview_id(ui,caption,frame.map(egui::TextureHandle::id));
}
/// GPU 原生纹理和原缩略图沿用同一预览画板、标题与边距。
pub(crate) fn preview_id(ui:&mut egui::Ui,caption:&str,frame:Option<egui::TextureId>){
    const VIEW: egui::Color32 = egui::Color32::from_rgb(26, 48, 70);
    const CAPTION_LINE: egui::Color32 = egui::Color32::from_rgb(213, 226, 241);
    let width = ui.available_width();
    let inner = width - 2.;
    let view_height = inner / 1.9;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, view_height + 26. + 2.), egui::Sense::hover());
    let painter = ui.painter().clone();
    let content = rect.shrink(1.);
    let view = egui::Rect::from_min_size(content.min, egui::vec2(inner, view_height));
    record("clip.preview", rect);
    match frame {
        Some(image) => {
            painter.image(image, view, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
        }
        None => {
            painter.rect_filled(view, 0, VIEW);
        }
    }
    let caption_rect = egui::Rect::from_min_max(egui::pos2(content.left(), view.bottom()), content.max);
    painter.rect_filled(caption_rect, 0, FOOT_FILL);
    let galley = line(ui, caption, |value| RichText::new(value).size(10.).color(FOOT_INK), inner - 18.);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(caption_rect.left() + 9., caption_rect.top() + 6.), galley.size()), &galley);
    painter.hline(content.x_range(), caption_rect.top(), Stroke::new(1., CAPTION_LINE));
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

/// 时间轴滑杆（.rail）：两端等宽字体的时间码，中间是可拖动的滑杆；强调色取主色。
fn rail(ui: &mut egui::Ui, seconds: u32, position: &mut u32) {
    let width = ui.available_width();
    let mono = |value: &str| RichText::new(value).size(11.).color(design::INK);
    let start = line(ui, "00:00", mono, 64.);
    let end = line(ui, &clock(seconds), mono, 64.);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 35.), egui::Sense::click_and_drag());
    let content = rect.shrink2(egui::vec2(10., 10.));
    let track = egui::Rect::from_min_max(
        egui::pos2(content.left() + start.size().x + 6., content.center().y - 2.),
        egui::pos2(content.right() - end.size().x - 6., content.center().y + 2.),
    );
    let painter = ui.painter().clone();
    paint_line(&painter, egui::Rect::from_min_size(content.min, start.size()), &start);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(content.right() - end.size().x, content.top()), end.size()), &end);
    record("clip.rail", rect);
    if track.width() <= 0. {
        return;
    }
    let fraction = if seconds == 0 { 0. } else { *position as f32 / seconds as f32 };
    let thumb = egui::pos2(track.left() + track.width() * fraction, track.center().y);
    painter.rect_filled(track, 2, TRACK);
    painter.rect_filled(egui::Rect::from_min_max(track.min, egui::pos2(thumb.x, track.bottom())), 2, design::BLUE);
    painter.circle_filled(thumb, 8., design::PAPER);
    painter.circle_stroke(thumb, 7.5, Stroke::new(1., TRACK));
    if response.dragged() || response.clicked() {
        // 命中测试用的指针位置比真实指针晚一帧，拖动时读原始指针位置。
        if let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) {
            let ratio = ((pointer.x - track.left()) / track.width()).clamp(0., 1.);
            *position = (ratio * seconds as f32).round() as u32;
        }
    }
    response.widget_info(|| egui::WidgetInfo::slider(true, fraction as f64, clock(*position)));
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<ClipIntent>> = const { std::cell::RefCell::new(None) };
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

    fn clips() -> Vec<Clip> {
        vec![
            Clip { title: "01 \u{b7} Lighthouse exterior".to_owned(), range: "00:02\u{2013}00:11".to_owned() },
            Clip { title: "02 \u{b7} Gate unlock".to_owned(), range: "00:11\u{2013}00:26".to_owned() },
        ]
    }

    fn facts<'a>(clips: &'a [Clip], encoder: bool, encode: Encode) -> ClipFacts<'a> {
        ClipFacts { clips, seconds: 24, encoder_available: encoder, encode, frame: None, busy: false }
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

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut ClipPanel, facts: ClipFacts<'_>, events: Vec<egui::Event>) {
        ctx.run_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        }, |ctx| ctx.root_ui(|ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(design::CANVAS))
                .show(ui, |ui| {
                    INTENT.with_borrow_mut(|slot| *slot = panel.show(ui, map_copy::Copy::for_test(0), facts));
                });
        })).drop_without_applying_deltas();
    }

    fn take() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        (PROBES.with_borrow_mut(std::mem::take), TEXTS.with_borrow_mut(std::mem::take))
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧；意图在补帧之前读取。
    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut ClipPanel, facts: ClipFacts<'_>, target: egui::Pos2) {
        draw(ctx, size, panel, facts, vec![egui::Event::PointerMoved(target)]);
        take();
        draw(ctx, size, panel, facts, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        take();
        draw(ctx, size, panel, facts, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        take();
    }

    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut ClipPanel, facts: ClipFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        draw(ctx, size, panel, facts, Vec::new());
        take()
    }

    #[test]
    fn missing_encoder_disables_export() {
        // 没有片段也没有编码组件：按状态补稿写明媒体来源、编码能力与导出都不可用；左栏入口去封面与截图。
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::Vec2 { x: 1440., y: 960. };
        let mut panel = ClipPanel::default();
        let facts = facts(&[], false, Encode::Idle);
        let (probes, texts) = settle(&ctx, size, &mut panel, facts);
        assert_eq!(text(&texts, "clip.state"), "missing");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("clip.row.")), "没有片段时不画示例片段");
        let (state, state_texts) = state_panel::take_probes();
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "导出本机 MP4 不可用");
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.1" && value.contains("encoder")), "原因行里写明编码组件不可用");
        // 画出状态画板的分支登记画板标题键。
        assert_eq!(crate::shell::take_board_page(), Some("states.clip-empty.page"));
        click(&ctx, size, &mut panel, facts, rect(&state, "state.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(ClipIntent::BackToCapture));
    }
    #[test]
    fn export_disabled_reason_is_visible_below_the_button() {
        // 规则「禁用原因要在画面可见」：没有片段可导出时，同一条原因画在导出按钮正下方
        // （间距 6、字号 12），不再只放在悬停提示里；此场景有编码组件、无片段，不走空态画板。
        let clips: Vec<Clip> = Vec::new();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = ClipPanel::default();
        let facts = facts(&clips, true, Encode::Idle);
        let (probes, texts) = settle(&ctx, size, &mut panel, facts);
        assert_eq!(text(&texts, "clip.state"), "edit");
        assert_eq!(text(&texts, "clip.primary.enabled"), "false");
        let button = rect(&probes, "clip.primary");
        let reason = rect(&probes, "clip.export.reason");
        near(reason.top() - button.bottom(), 6., "原因与按钮间距 6");
        assert_eq!(reason.left(), button.left(), "原因与按钮左对齐");
        assert_eq!(text(&texts, "clip.export.reason"), map_copy::Copy::for_test(0).t("clip.ui.empty"), "原因文本与悬停提示一致");
        assert_eq!(text(&texts, "clip.export.reason.font"), "12", "禁用原因字号 12");
        assert!(reason.bottom() > button.bottom(), "原因出现在按钮下方");
    }
    #[test]
    fn edit_state_lists_clips_and_reorders() {
        let clips = clips();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = ClipPanel::default();
        let facts = facts(&clips, true, Encode::Idle);
        let (probes, texts) = settle(&ctx, size, &mut panel, facts);
        assert_eq!(text(&texts, "clip.state"), "edit");
        assert_eq!(text(&texts, "clip.row.0.title"), clips[0].title);
        assert_eq!(text(&texts, "clip.row.1.title"), clips[1].title);
        near(rect(&probes, "clip.row.0").height(), 54., "片段行高");
        assert!(probes.iter().any(|(key, _)| key == "clip.down.0") && !probes.iter().any(|(key, _)| key == "clip.up.0"), "首行只有下移");
        assert!(probes.iter().any(|(key, _)| key == "clip.up.1") && !probes.iter().any(|(key, _)| key == "clip.down.1"), "末行只有上移");
        let view = rect(&probes, "clip.preview");
        near(view.width() / (view.height() - 28.), 1.9, "预览画面比例");
        assert!(probes.iter().any(|(key, _)| key == "clip.title") && probes.iter().any(|(key, _)| key == "clip.captions"), "有标题与字幕输入");
        assert_eq!(text(&texts, "clip.primary.enabled"), "true");
        near(rect(&probes, "clip.settings").left() - rect(&probes, "clip.timeline").right(), 14., "栏间");
        click(&ctx, size, &mut panel, facts, rect(&probes, "clip.down.0").center());
        let (probes, texts) = settle(&ctx, size, &mut panel, facts);
        assert_eq!(text(&texts, "clip.row.0.title"), clips[1].title, "下移后两段交换");
        click(&ctx, size, &mut panel, facts, rect(&probes, "clip.up.1").center());
        let (_, texts) = settle(&ctx, size, &mut panel, facts);
        assert_eq!(text(&texts, "clip.row.0.title"), clips[0].title, "上移后恢复顺序");
    }

    #[test]
    fn rail_moves_the_playhead() {
        let clips = clips();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = ClipPanel::default();
        let facts = facts(&clips, true, Encode::Idle);
        let (probes, texts) = settle(&ctx, size, &mut panel, facts);
        assert_eq!(text(&texts, "clip.position"), "00:00");
        let rail = rect(&probes, "clip.rail");
        // 拖到轨道四分之三处：两端各留约 76px 的时间码与间距。
        let start = egui::pos2(rail.left() + 90., rail.center().y);
        let end = egui::pos2(rail.right() - 90., rail.center().y);
        let target = start + (end - start) * 0.75;
        draw(&ctx, size, &mut panel, facts, vec![egui::Event::PointerMoved(start)]);
        draw(&ctx, size, &mut panel, facts, vec![
            egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        draw(&ctx, size, &mut panel, facts, vec![egui::Event::PointerMoved(target)]);
        draw(&ctx, size, &mut panel, facts, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        take();
        let (_, texts) = settle(&ctx, size, &mut panel, facts);
        let position = text(&texts, "clip.position");
        let seconds = position[..2].parse::<u32>().unwrap() * 60 + position[3..].parse::<u32>().unwrap();
        assert!((14..=22).contains(&seconds), "播放头跟随拖动：{position}");
    }

    #[test]
    fn encoding_and_done_states() {
        let clips = clips();
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = ClipPanel::default();
        let (probes, texts) = settle(&ctx, size, &mut panel, facts(&clips, true, Encode::Running));
        assert_eq!(text(&texts, "clip.state"), "encoding");
        assert_eq!(text(&texts, "clip.primary.label"), "clip.shared.button.3");
        click(&ctx, size, &mut panel, facts(&clips, true, Encode::Running), rect(&probes, "clip.primary").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(ClipIntent::CancelEncode));
        let (probes, texts) = settle(&ctx, size, &mut panel, facts(&clips, true, Encode::Done));
        assert_eq!(text(&texts, "clip.state"), "done");
        assert_eq!(text(&texts, "clip.primary.label"), "clip.done.button.1");
        click(&ctx, size, &mut panel, facts(&clips, true, Encode::Done), rect(&probes, "clip.primary").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(ClipIntent::Adopt));
        let (_, texts) = settle(&ctx, size, &mut panel, facts(&clips, true, Encode::Failed));
        assert_eq!(text(&texts, "clip.state"), "failed");
        assert_eq!(text(&texts, "clip.primary.label"), "clip.missing.button.1", "中断后只重试视频");
    }

    #[test]
    fn phone_stacks_settings_below_timeline() {
        let clips = clips();
        let mut panel = ClipPanel::default();
        let (probes, _) = settle(&egui::Context::default(), egui::vec2(390., 844.), &mut panel, facts(&clips, true, Encode::Idle));
        let timeline = rect(&probes, "clip.timeline");
        let settings = rect(&probes, "clip.settings");
        near(timeline.width(), 390., "片段面板整行宽");
        assert!(settings.top() >= timeline.bottom() + 11., "设置面板排在片段之后");
    }
}
    #[test]
    fn clock_formats_minutes_and_seconds() {
        // 0 到 59 秒保持在第一分钟；60 秒进位；3599 秒是最后一分钟。
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(59), "00:59");
        assert_eq!(clock(60), "01:00");
        assert_eq!(clock(125), "02:05");
        assert_eq!(clock(3599), "59:59");
    }

