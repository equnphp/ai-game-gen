//! 设计稿 `authoring-3d-ui-20261206-draft.1` 的共用视觉组件。
//! 颜色、圆角、内边距和字级逐项取自原稿样式表；页面只负责组合，不各自散落数值。
// 组件库按整份设计稿实现；尚未接入的画板会继续使用这些颜色与控件。
#![allow(dead_code, reason = "后续画板按同一组件库继续接入")]
use crate::{editor_text, icons};
use eframe::egui::{self, Color32, RichText, Stroke};

pub(crate) const INK: Color32 = Color32::from_rgb(23, 43, 77);
pub(crate) const MUTED: Color32 = Color32::from_rgb(83, 105, 132);
pub(crate) const LINE: Color32 = Color32::from_rgb(226, 233, 242);
pub(crate) const PAPER: Color32 = Color32::from_rgb(255, 255, 255);
pub(crate) const CANVAS: Color32 = Color32::from_rgb(245, 247, 251);
pub(crate) const BLUE: Color32 = Color32::from_rgb(36, 107, 238);
pub(crate) const LINK: Color32 = Color32::from_rgb(32, 90, 205);
pub(crate) const SOFT: Color32 = Color32::from_rgb(237, 244, 255);
pub(crate) const GREEN: Color32 = Color32::from_rgb(19, 112, 94);
pub(crate) const WARNING: Color32 = Color32::from_rgb(135, 84, 16);
pub(crate) const RED: Color32 = Color32::from_rgb(177, 47, 74);
/// 深蓝灰工作背景，用于视口与示例画面。
pub(crate) const DECK: Color32 = Color32::from_rgb(26, 48, 70);

const INPUT_BORDER: Color32 = Color32::from_rgb(212, 224, 238);
const BUTTON_HOVER_BORDER: Color32 = Color32::from_rgb(145, 175, 230);
const BUTTON_HOVER_FILL: Color32 = Color32::from_rgb(242, 247, 255);
const BUTTON_PRIMARY: Color32 = Color32::from_rgb(34, 95, 210);
const BUTTON_PRIMARY_HOVER: Color32 = Color32::from_rgb(25, 79, 172);
const BUTTON_TEXT: Color32 = Color32::from_rgb(25, 79, 180);
const BUTTON_DANGER: Color32 = Color32::from_rgb(155, 43, 66);

/// 状态语气同时决定颜色和前置图标，避免只靠红绿表达状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Neutral,
    Ok,
    Warn,
    Error,
    Info,
}

impl Tone {
    fn colors(self) -> (Color32, Color32, Color32) {
        match self {
            Self::Neutral => (
                Color32::from_rgb(77, 100, 127),
                Color32::from_rgb(244, 247, 251),
                Color32::from_rgb(220, 230, 242),
            ),
            Self::Ok => (
                GREEN,
                Color32::from_rgb(235, 248, 243),
                Color32::from_rgb(211, 239, 230),
            ),
            Self::Warn => (
                WARNING,
                Color32::from_rgb(255, 247, 233),
                Color32::from_rgb(244, 228, 194),
            ),
            Self::Error => (
                RED,
                Color32::from_rgb(255, 240, 243),
                Color32::from_rgb(244, 214, 222),
            ),
            Self::Info => (
                Color32::from_rgb(34, 88, 175),
                Color32::from_rgb(237, 244, 255),
                Color32::from_rgb(216, 230, 255),
            ),
        }
    }
    fn banner(self) -> (Color32, Color32, Color32) {
        match self {
            Self::Neutral | Self::Info => (
                Color32::from_rgb(32, 75, 136),
                Color32::from_rgb(237, 244, 255),
                Color32::from_rgb(204, 222, 247),
            ),
            Self::Ok => (
                Color32::from_rgb(20, 98, 79),
                Color32::from_rgb(236, 247, 242),
                Color32::from_rgb(207, 232, 223),
            ),
            Self::Warn => (
                Color32::from_rgb(118, 71, 5),
                Color32::from_rgb(255, 248, 232),
                Color32::from_rgb(239, 219, 168),
            ),
            Self::Error => (
                Color32::from_rgb(144, 32, 60),
                Color32::from_rgb(255, 240, 244),
                Color32::from_rgb(239, 208, 218),
            ),
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::Neutral | Self::Info => "信息",
            Self::Ok => "对勾",
            Self::Warn | Self::Error => "警告",
        }
    }
}

fn blend(from: Color32, to: Color32, t: f32) -> Color32 {
    let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
    )
}

/// 带前置圆点的状态标签，对应样式表 .pill。
pub(crate) fn pill(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
    let (color, fill, border) = tone.colors();
    // 标签是行内元素：高度固定为内容行，不随所在面板的可用高度拉伸。
    ui.scope(|ui| {
        ui.set_max_height(22.);
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1., border))
            .corner_radius(5)
            .inner_margin(egui::Margin::symmetric(7, 2))
            .show(ui, |ui| {
                // border-box 下最小高度 22：去掉上下内边距 4 与描边 2，内容至少 16。
                ui.set_min_height(16.);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(5., 5.), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 2.5, color);
                    ui.label(RichText::new(text).size(11.).color(color));
                })
            })
    })
    .response
}

/// 标题加说明的提示条，可带一行操作，对应样式表 .banner。
pub(crate) fn banner<R>(
    ui: &mut egui::Ui,
    tone: Tone,
    title: &str,
    body: &str,
    actions: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let (color, fill, border) = tone.banner();
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1., border))
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 9.;
                ui.add_space(2.);
                icons::show(ui, 17., tone.icon(), color);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.;
                    ui.label(RichText::new(title).size(13.).strong().color(color));
                    ui.label(RichText::new(body).size(12.).color(color));
                    ui.add_space(8.);
                    actions(ui)
                })
                .inner
            })
            .inner
        })
        .inner
}

/// 白底描边面板，对应样式表 .panel。
pub(crate) fn panel<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(PAPER)
        .stroke(Stroke::new(1., LINE))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(14, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner
}

/// 面板标题 16 px，下方留 10 px。
pub(crate) fn panel_heading(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(16.).strong().color(INK));
    ui.add_space(2.);
}

/// 面板内一行说明之后的 12 px 间距（egui 默认行距 8）。
pub(crate) fn gap(ui: &mut egui::Ui, amount: f32) {
    ui.add_space(amount - 8.);
}

/// 面板内的辅助说明，12 px 次要色。
pub(crate) fn section_note(ui: &mut egui::Ui, text: &str) {
    ui.add_space(3.);
    ui.label(RichText::new(text).size(12.).color(MUTED));
}

/// 标题、可选副标题与右侧内容的列表行，行高随内容计算，行底 1 px 分隔。
pub(crate) fn list_row<R>(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: Option<&str>,
    trailing: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let height = 37.5 + if subtitle.is_some() { 16.5 } else { 0. };
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 12.;
    row.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        ui.label(RichText::new(title).size(13.).color(INK));
        if let Some(subtitle) = subtitle {
            ui.label(RichText::new(subtitle).size(11.).color(MUTED));
        }
    });
    let width = row.available_width();
    let result = row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_max_width(width);
        trailing(ui)
    });
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1., LINE));
    result.inner
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Default,
    Primary,
    Text,
    Danger,
}

/// 图标加文字的按钮，对应样式表 .btn；`tool` 为真时改用 .tool 的紧凑规格。
/// 悬停、禁用和焦点样式按原稿逐项绘制，不依赖主题的默认按钮外观。
pub(crate) struct Button<'a> {
    text: &'a str,
    icon: Option<&'a str>,
    kind: ButtonKind,
    tool: bool,
    pressed: bool,
    min_size: egui::Vec2,
    background: Color32,
}

/// 图标加文字的按钮，最小高度 36 px、圆角 8 px。
pub(crate) fn button<'a>(text: &'a str, icon: Option<&'a str>, kind: ButtonKind) -> Button<'a> {
    Button {
        text,
        icon,
        kind,
        tool: false,
        pressed: false,
        min_size: egui::Vec2::ZERO,
        background: PAPER,
    }
}

/// 紧凑工具按钮，11 px 字、最小高度 31 px，对应样式表 .tool。
pub(crate) fn tool<'a>(text: &'a str, icon: Option<&'a str>, pressed: bool) -> Button<'a> {
    Button {
        text,
        icon,
        kind: ButtonKind::Default,
        tool: true,
        pressed,
        min_size: egui::Vec2::ZERO,
        background: PAPER,
    }
}

impl Button<'_> {
    pub(crate) fn min_size(mut self, size: egui::Vec2) -> Self {
        self.min_size = size;
        self
    }
    /// 禁用态按 0.58 不透明度向所在背景过渡，需要知道按钮下面是什么颜色。
    pub(crate) fn on(mut self, background: Color32) -> Self {
        self.background = background;
        self
    }
}

impl egui::Widget for Button<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let enabled = ui.is_enabled();
        let mut font = ui
            .style()
            .text_styles
            .get(&egui::TextStyle::Button)
            .cloned()
            .unwrap_or_default();
        font.size = if self.tool { 11. } else { 13. };
        let galley = ui.painter().layout(
            self.text.to_owned(),
            font,
            Color32::PLACEHOLDER,
            f32::INFINITY,
        );
        let icon_size = if self.tool { 14. } else { 17. };
        let (pad_x, pad_y) = if self.tool { (8., 4.) } else { (11., 6.) };
        let lead = if self.icon.is_some() { icon_size + 7. } else { 0. };
        let content = egui::vec2(
            lead + galley.size().x,
            icon_size.max(galley.size().y),
        );
        let min_height = if self.tool { 31. } else { 36. };
        let size = egui::vec2(
            (content.x + 2. * pad_x).max(self.min_size.x),
            (content.y + 2. * pad_y).max(min_height).max(self.min_size.y),
        );
        let (rect, response) = ui.allocate_exact_size(
            size,
            if enabled { egui::Sense::click() } else { egui::Sense::hover() },
        );
        let hovered = enabled && response.hovered();
        let (mut ink, mut fill, mut border) = match self.kind {
            ButtonKind::Default => {
                let ink = if self.pressed {
                    Color32::from_rgb(24, 79, 174)
                } else if self.tool {
                    Color32::from_rgb(67, 81, 99)
                } else {
                    INK
                };
                let fill = if self.pressed {
                    Color32::from_rgb(233, 241, 255)
                } else if self.tool && hovered {
                    Color32::from_rgb(240, 245, 252)
                } else if hovered {
                    BUTTON_HOVER_FILL
                } else {
                    PAPER
                };
                let border = if self.pressed {
                    Color32::from_rgb(183, 205, 247)
                } else if !self.tool && hovered {
                    BUTTON_HOVER_BORDER
                } else {
                    INPUT_BORDER
                };
                (ink, fill, border)
            }
            ButtonKind::Primary => (
                PAPER,
                if hovered { BUTTON_PRIMARY_HOVER } else { BUTTON_PRIMARY },
                if hovered { BUTTON_PRIMARY_HOVER } else { BUTTON_PRIMARY },
            ),
            ButtonKind::Text => (BUTTON_TEXT, Color32::TRANSPARENT, Color32::TRANSPARENT),
            ButtonKind::Danger => (
                BUTTON_DANGER,
                if hovered { BUTTON_HOVER_FILL } else { PAPER },
                if hovered { BUTTON_HOVER_BORDER } else { INPUT_BORDER },
            ),
        };
        if !enabled {
            // 禁用态 0.58 不透明度：各颜色向所在背景过渡。
            ink = blend(self.background, ink, 0.58);
            fill = blend(self.background, fill, 0.58);
            border = blend(self.background, border, 0.58);
        }
        let painter = ui.painter();
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, 8, fill);
        }
        if border != Color32::TRANSPARENT {
            painter.rect_stroke(rect, 8, Stroke::new(1., border), egui::StrokeKind::Inside);
        }
        let start = rect.center() - content / 2.;
        if let Some(icon) = self.icon {
            icons::paint(
                &painter,
                egui::Rect::from_min_size(
                    start + egui::vec2(0., (content.y - icon_size) / 2.),
                    egui::vec2(icon_size, icon_size),
                ),
                icon,
                ink,
            );
        }
        painter.galley(start + egui::vec2(lead, (content.y - galley.size().y) / 2.), galley, ink);
        if response.has_focus() {
            painter.rect_stroke(
                rect.expand(2.),
                10,
                Stroke::new(2., BLUE),
                egui::StrokeKind::Inside,
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, enabled, self.pressed, self.text)
        });
        response
    }
}

/// 标签在上、输入框在下的字段；输入框圆角 7 px、描边 #d4e0ee、获得焦点时显示 2 px 蓝色焦点环。
pub(crate) fn field(ui: &mut egui::Ui, label: &str, text: &mut String) -> egui::Response {
    ui.spacing_mut().item_spacing.y = 4.;
    let label = ui.label(RichText::new(label).size(12.).strong().color(INK));
    let mut focused = false;
    let response = egui::Frame::new()
        .fill(PAPER)
        .stroke(Stroke::new(1., INPUT_BORDER))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // 边框盒 36 px：上下各 1 px 描边，内容区固定 34 px，文字垂直居中，不随字体行高变化。
            let edit = egui::TextEdit::singleline(text)
                .desired_width(ui.available_width())
                .frame(egui::Frame::NONE)
                .font(egui::TextStyle::Body)
                .align(egui::Align2::LEFT_CENTER);
            let response = ui
                .add_sized([ui.available_width(), 34.], editor_text::field(edit, false))
                .labelled_by(label.id);
            focused = response.has_focus();
            response
        })
        .response;
    if focused {
        ui.painter().rect_stroke(
            response.rect.expand(2.),
            9,
            Stroke::new(2., BLUE),
            egui::StrokeKind::Inside,
        );
    }
    response
}

/// 工作区标题栏：小字路径在上、24 px 标题在下，右侧放当前页操作。
/// 桌面为 12 px 内边距、11 px 路径、3 px 间距与 24 px 标题；手机为 8 px 内边距与 19 px 标题。
pub(crate) fn workspace_bar<R>(
    ui: &mut egui::Ui,
    path: &str,
    title: &str,
    actions: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    bar(ui, path, title, false, actions)
}

/// 状态画板的抬头：只显示 24 px 画板标题，不显示路径行；画板状态写在页面自己的状态区。
/// 「原有工程与业务语义保留」是设计评审注释，不进入正式界面。
pub(crate) fn workspace_bar_board<R>(
    ui: &mut egui::Ui,
    title: &str,
    actions: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    bar(ui, "", title, true, actions)
}

fn bar<R>(
    ui: &mut egui::Ui,
    small: &str,
    title: &str,
    note_below: bool,
    actions: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let phone = cfg!(target_os = "android");
    let (height, inset) = if phone { (60., 10.) } else { (74., 19.) };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1., LINE));
    let inner = egui::Rect::from_min_max(
        rect.min + egui::vec2(inset, 12.),
        rect.max - egui::vec2(inset, 12.),
    );
    #[cfg(gg_android_fps)]
    if phone {
        // 移动端先量右侧操作区。标题只占剩余宽度，不能让动作栏从零宽矩形向外扩张。
        let mut buttons=ui.new_child(egui::UiBuilder::new().max_rect(inner)
            .layout(egui::Layout::right_to_left(egui::Align::Center)));
        buttons.spacing_mut().item_spacing.x=8.;
        let value=actions(&mut buttons);
        let mut names=inner;
        names.max.x=(buttons.min_rect().left()-8.).max(names.left());
        if names.width()>0. {
            let mut area=ui.new_child(egui::UiBuilder::new().max_rect(names)
                .layout(egui::Layout::top_down(egui::Align::Min)));
            area.set_clip_rect(area.clip_rect().intersect(rect).intersect(names.expand(2.)));
            area.spacing_mut().item_spacing.y=2.;
            if !note_below {
                area.add(egui::Label::new(RichText::new(small).size(11.).color(MUTED)).truncate());
            }
            area.add(egui::Label::new(RichText::new(title).size(19.).strong().color(INK)).truncate());
        }
        ui.add_space(-ui.spacing().item_spacing.y);
        return egui::InnerResponse::new(value,response);
    }
    let mut bar = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    bar.spacing_mut().item_spacing.x = 10.;
    let width = bar.available_width();
    bar.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 3.;
        if !note_below {
            ui.label(RichText::new(small).size(11.).color(MUTED));
        }
        ui.label(
            RichText::new(title)
                .size(if phone { 19. } else { 24. })
                .strong()
                .color(INK),
        );
    });
    let width = bar.available_width();
    let result = bar.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_max_width(width);
        actions(ui)
    });
    // 标题栏与下方工作区直接相接，不保留控件之间的行距。
    ui.add_space(-ui.spacing().item_spacing.y);
    egui::InnerResponse::new(result.inner, response)
}