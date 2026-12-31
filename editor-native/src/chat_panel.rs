//! 设计稿 `authoring-3d-ui-20261206-draft.1` 的「对话创作」画板：对话记录、继续对话与作用范围。
//! 数值取自样式表 .split、.stack、.chat-user、.chat-assistant、.field、.kv、.timeline 与 .pill。
//! 只有最后一条助手消息带状态标签和操作；对话正文由调用方提供，界面文案一律取自 locale。
use crate::{
    design::{self, ButtonKind, Tone},
    map_copy,
    shell::{line, paint_line},
};
use eframe::egui::{self, Color32, RichText, Stroke};
use std::sync::Arc;

const USER_FILL: Color32 = Color32::from_rgb(233, 241, 254);
const USER_INK: Color32 = Color32::from_rgb(35, 78, 135);
const CARD_BORDER: Color32 = Color32::from_rgb(219, 230, 244);
const STEP_INK: Color32 = Color32::from_rgb(54, 95, 155);
const STEP_BORDER: Color32 = Color32::from_rgb(205, 221, 241);
const STEP_FILL: Color32 = Color32::from_rgb(239, 245, 255);
const INPUT_BORDER: Color32 = Color32::from_rgb(212, 224, 238);

#[allow(dead_code, reason = "其余阶段由 A1 后端事件到达后设置，当前只到达 Offline")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ChatPhase {
    Consult,
    Scope,
    Plan,
    Clarify,
    Quote,
    Unknown,
    /// 尚无可用的模型服务；这是默认状态，也是目前唯一能由真实后端到达的状态。
    #[default]
    Offline,
}

#[allow(dead_code, reason = "决定由窗口逐个接入 A1 后端与各画板")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChatIntent {
    Send(String),
    OpenTemplate,
    OpenTuning,
    OpenWorkflow,
    OpenSceneProposal,
    Choose(bool),
    ReviewPayload,
    ConfirmPaid,
    CheckOriginalTask,
    ShowPlan,
    OpenCandidates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Speaker {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChatMessage {
    pub speaker: Speaker,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage {
    pub title: String,
    pub detail: String,
    pub status: String,
    pub tone: Tone,
}

#[allow(dead_code, reason = "只读咨询接入后使用 TemplateOnly")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadScope {
    TemplateOnly,
    Project,
}

#[derive(Clone, Copy)]
pub(crate) struct ChatFacts<'a> {
    pub saved_revision: &'a str,
    pub stages: &'a [Stage],
    pub confirm_enabled: bool,
    /// 模型审阅与关卡审阅共享容器，但不能复用错误的操作名称。
    pub model_review: Option<&'static str>,
    pub busy: bool,
    pub read_scope: ReadScope,
}

#[derive(Default)]
pub(crate) struct ChatPanel {
    phase: ChatPhase,
    input: String,
}

impl ChatPhase {
    /// 状态标签的文案键与语气；需要用户确认的三类用 warn。
    fn pill(self) -> (&'static str, Tone) {
        match self {
            Self::Consult => ("chat.state.consult", Tone::Info),
            Self::Scope => ("chat.scope.pending", Tone::Info),
            Self::Plan => ("chat.plan.pending", Tone::Info),
            Self::Clarify => ("chat.clarify.pending", Tone::Warn),
            Self::Quote => ("chat.quote.pill.1", Tone::Warn),
            Self::Unknown => ("chat.unknown.pending", Tone::Warn),
            Self::Offline => ("chat.offline.pending", Tone::Info),
        }
    }
}

/// 按可用宽度折行的文本。
fn wrapped(ui: &egui::Ui, text: &str, style: impl Fn(&str) -> RichText, width: f32) -> Arc<egui::Galley> {
    let widget: egui::WidgetText = style(text).into();
    widget.into_galley(ui, Some(egui::TextWrapMode::Wrap), width.max(1.), egui::TextStyle::Body)
}

/// 触控或鼠标下的按钮高度：手机 44，桌面 36。
fn action_height() -> f32 {
    if cfg!(target_os = "android") {
        44.
    } else {
        36.
    }
}

/// 用户消息：右对齐的气泡，最大宽度 90%，内边距 10px 12px，圆角 11/11/3/11。
fn bubble(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    let style = |value: &str| RichText::new(value).size(13.).color(USER_INK);
    let galley = wrapped(ui, text, style, width * 0.9 - 24.);
    let size = egui::vec2(galley.size().x + 24., galley.size().y + 20.);
    let (row, _) = ui.allocate_exact_size(egui::vec2(width, size.y), egui::Sense::hover());
    let rect = egui::Rect::from_min_size(egui::pos2(row.right() - size.x, row.top()), size);
    record("chat.user", rect);
    let painter = ui.painter();
    let corners = egui::CornerRadius { nw: 11, ne: 11, sw: 11, se: 3 };
    painter.rect_filled(rect, corners, USER_FILL);
    record("chat.user.text", egui::Rect::from_min_size(rect.min + egui::vec2(12., 10.), galley.size()));
    painter.galley(rect.min + egui::vec2(12., 10.), galley, Color32::PLACEHOLDER);
}

fn action(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<&str>,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    let button = design::button(label, icon, kind).on(design::PAPER).min_size(egui::vec2(0., action_height()));
    let response = ui.add_enabled(enabled, button);
    record("chat.action", response.rect);
    response
}

/// 最后一条助手消息的操作行（.actions 间距 8），返回用户这次的决定。
fn actions(ui: &mut egui::Ui, copy: map_copy::Copy, phase: ChatPhase, facts: ChatFacts<'_>) -> Option<ChatIntent> {
    let enabled = !facts.busy;
    let mut intent = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let mut on = |response: egui::Response, value: ChatIntent| {
            if response.clicked() {
                intent = Some(value);
            }
        };
        match phase {
            ChatPhase::Consult => {
                let key=if facts.stages.is_empty() {"chat.consult.open"} else {"shell.nav.scene"};
                let button = action(ui, copy.t(key), Some("叠层"), ButtonKind::Default, enabled);
                on(button, ChatIntent::OpenTemplate);
            }
            ChatPhase::Scope => {
                let button = action(ui, copy.t("chat.scope.playtest"), Some("播放"), ButtonKind::Primary, enabled);
                on(button, ChatIntent::OpenTuning);
                let button = action(ui, copy.t("chat.scope.locate"), Some("节点"), ButtonKind::Default, enabled);
                on(button, ChatIntent::OpenWorkflow);
            }
            ChatPhase::Plan => {
                let button = action(ui, facts.model_review.unwrap_or_else(||copy.t("chat.plan.review")),
                    if facts.model_review.is_some(){None}else{Some("地图")}, ButtonKind::Primary, enabled);
                on(button, ChatIntent::OpenSceneProposal);
            }
            ChatPhase::Clarify => {
                let button = action(ui, copy.t("chat.clarify.require"), None, ButtonKind::Primary, enabled);
                on(button, ChatIntent::Choose(true));
                let button = action(ui, copy.t("chat.clarify.allow"), None, ButtonKind::Default, enabled);
                on(button, ChatIntent::Choose(false));
            }
            ChatPhase::Quote => {
                let button = action(ui, copy.t("chat.quote.review"), None, ButtonKind::Default, enabled);
                on(button, ChatIntent::ReviewPayload);
                // 付费生成只有在调用方确认授权与报价之后才可点。
                let confirm = enabled && facts.confirm_enabled;
                let button = action(ui, copy.t("chat.quote.confirm"), None, ButtonKind::Primary, confirm);
                record_flag("chat.confirm.enabled", button.enabled());
            }
            ChatPhase::Unknown => {
                let button = action(ui, copy.t("chat.unknown.check"), Some("历史"), ButtonKind::Primary, enabled);
                on(button, ChatIntent::CheckOriginalTask);
                let button = action(ui, copy.t("chat.unknown.restart"), None, ButtonKind::Default, false);
                record_flag("chat.restart.enabled", button.enabled());
            }
            ChatPhase::Offline => {
                let button = action(ui, copy.t("chat.offline.manual"), Some("节点"), ButtonKind::Primary, enabled);
                on(button, ChatIntent::OpenWorkflow);
            }
        }
    });
    intent
}

/// 助手消息卡片：白底、1px #dbe6f4、内边距 12、圆角 3/11/11/11，卡片内元素间距 12。
/// 只有最后一条助手消息带状态标签与操作行。
fn card(
    ui: &mut egui::Ui,
    copy: map_copy::Copy,
    text: &str,
    tail: Option<(ChatPhase, ChatFacts<'_>)>,
    intent: &mut Option<ChatIntent>,
) {
    let area = egui::Frame::new()
        .fill(design::PAPER)
        .stroke(Stroke::new(1., CARD_BORDER))
        .corner_radius(egui::CornerRadius { nw: 3, ne: 11, sw: 11, se: 11 })
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            if let Some((phase, facts)) = tail {
                let (key, tone) = if !facts.stages.is_empty() {
                    if phase==ChatPhase::Plan {("chat.state.plan", Tone::Info)} else {("scene.state.edit",Tone::Ok)}
                } else {phase.pill()};
                let response = design::pill(ui, copy.t(key), tone);
                record("chat.pill", response.rect);
                record_text("chat.pill.key", key);
                record_text("chat.pill.tone", tone_name(tone));
                ui.add_space(12.);
            }
            let style = |value: &str| RichText::new(value).size(13.).color(design::INK);
            let galley = wrapped(ui, text, style, ui.available_width());
            let (body, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), galley.size().y), egui::Sense::hover());
            record("chat.assistant.text", body);
            ui.painter().galley(body.min, galley, Color32::PLACEHOLDER);
            if let Some((phase, facts)) = tail {
                ui.add_space(12.);
                *intent = actions(ui, copy, phase, facts);
            }
        });
    record("chat.assistant", area.response.rect);
}

/// 作用范围（.kv）：标签列至少 80px，列间 12，行间 6。
fn facts_box(ui: &mut egui::Ui, copy: map_copy::Copy, facts: ChatFacts<'_>) {
    let read = match facts.read_scope {
        ReadScope::TemplateOnly => "chat.scope.read.consult",
        ReadScope::Project => "chat.scope.read.project",
    };
    let saved = copy.t("chat.scope.status.saved").replace("{0}", facts.saved_revision);
    let rows = [
        (copy.t("chat.scope.read"), copy.t(read).to_owned()),
        (copy.t("chat.scope.status"), saved),
        (copy.t("chat.scope.external"), copy.t("chat.scope.external.note").to_owned()),
    ];
    let width = ui.available_width();
    let label_style = |value: &str| RichText::new(value).size(11.).color(design::MUTED);
    let labels: Vec<_> = rows.iter().map(|(label, _)| line(ui, label, label_style, width)).collect();
    let column = labels.iter().map(|galley| galley.size().x).fold(80., f32::max);
    let value_style = |value: &str| RichText::new(value).size(13.).color(design::INK);
    let values: Vec<_> = rows
        .iter()
        .map(|(_, value)| wrapped(ui, value, value_style, (width - column - 12.).max(1.)))
        .collect();
    ui.spacing_mut().item_spacing.y = 0.;
    for index in 0..rows.len() {
        let height = 16.5f32.max(values[index].size().y);
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        record_index("chat.kv", index, row);
        let painter = ui.painter();
        paint_line(painter, egui::Rect::from_min_size(row.min, egui::vec2(column, height)), &labels[index]);
        let value_box = egui::Rect::from_min_size(
            egui::pos2(row.left() + column + 12., row.top()),
            egui::vec2(width - column - 12., height),
        );
        paint_line(painter, value_box, &values[index]);
        if index + 1 < rows.len() {
            ui.add_space(6.);
        }
    }
}

/// 分阶段制作（.timeline）：每行左侧序号圆点 21px，标题与说明两行，状态标签靠右。
fn timeline(ui: &mut egui::Ui, stages: &[Stage]) {
    ui.spacing_mut().item_spacing.y = 0.;
    let width = ui.available_width();
    for (index, stage) in stages.iter().enumerate() {
        let last = index + 1 == stages.len();
        let height = 9. + 36f32.max(21.) + if last { 3. } else { 9. };
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        record_index("chat.step", index, row);
        let painter = ui.painter().clone();
        let center = egui::pos2(row.left() + 10.5, row.top() + 9. + 10.5);
        painter.circle_filled(center, 10.5, STEP_FILL);
        painter.circle_stroke(center, 10., Stroke::new(1., STEP_BORDER));
        let number = line(ui, &(index + 1).to_string(), |value| RichText::new(value).size(11.).color(STEP_INK), 21.);
        painter.galley(center - number.size() / 2., number, Color32::PLACEHOLDER);
        let text_left = row.left() + 21. + 12.;
        let text_width = (row.right() - text_left - 110.).max(1.);
        let title = line(ui, &stage.title, |value| RichText::new(value).size(13.).strong().color(design::INK), text_width);
        let title_box = egui::Rect::from_min_size(egui::pos2(text_left, row.top() + 9.), egui::vec2(text_width, 19.5));
        paint_line(&painter, title_box, &title);
        let detail = line(ui, &stage.detail, |value| RichText::new(value).size(11.).color(design::MUTED), text_width);
        let detail_box = egui::Rect::from_min_size(egui::pos2(text_left, row.top() + 9. + 19.5), egui::vec2(text_width, 16.5));
        paint_line(&painter, detail_box, &detail);
        // 状态标签贴右；在独立的右侧起排子区里排版，宽度随文字。
        let pill_rect = egui::Rect::from_min_max(
            egui::pos2(text_left + text_width + 12., row.top() + 9.),
            egui::pos2(row.right(), row.top() + 9. + 22.),
        );
        let mut pill_ui = ui.new_child(
            egui::UiBuilder::new().max_rect(pill_rect).layout(egui::Layout::right_to_left(egui::Align::Min)),
        );
        pill_ui.spacing_mut().item_spacing = egui::vec2(0., 0.);
        let response = design::pill(&mut pill_ui, &stage.status, stage.tone);
        record_index("chat.step.pill", index, response.rect);
        if !last {
            painter.hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1., design::LINE));
        }
    }
}

fn tone_name(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "neutral",
        Tone::Ok => "ok",
        Tone::Warn => "warn",
        Tone::Error => "error",
        Tone::Info => "info",
    }
}

impl ChatPanel {
    #[cfg(target_os="android")]
    pub(crate) fn take_input(&mut self) -> String { std::mem::take(&mut self.input) }
    pub(crate) fn phase(&self) -> ChatPhase {
        self.phase
    }

    #[allow(dead_code, reason = "A1 后端接入后由窗口调用")]
    pub(crate) fn set_phase(&mut self, phase: ChatPhase) {
        self.phase = phase;
    }

    #[allow(dead_code, reason = "预填输入由后续交互使用")]
    pub(crate) fn set_input(&mut self, text: String) {
        self.input = text;
    }

    /// 空输入返回 None；否则返回 Send(去除首尾空白后的文本) 并清空输入。
    pub(crate) fn try_send(&mut self) -> Option<ChatIntent> {
        let text = self.input.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        self.input.clear();
        Some(ChatIntent::Send(text))
    }

    /// 绘制整页并返回用户这次的决定；messages 最后一条应是助手消息。
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        messages: &[ChatMessage],
        facts: ChatFacts<'_>,
    ) -> Option<ChatIntent> {
        let mut intent = None;
        let width = ui.available_width();
        let last = messages.iter().rposition(|message| message.speaker == Speaker::Assistant);
        if width >= 525. {
            // 桌面两栏：左 1.35 份、右 0.9 份且不窄于 240px，栏间 14。
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            let full = ui.available_height();
            let areas = ui
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.;
                    let l = ui.allocate_ui_with_layout(
                        egui::vec2(left, full),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| intent = self.conversation(ui, copy, messages, facts, last, true),
                    );
                    let mut side = None;
                    let r = ui.allocate_ui_with_layout(
                        egui::vec2(right, full),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| side = self.scope(ui, copy, facts),
                    );
                    let chosen = intent.take();
                    intent = chosen.or(side);
                    (l.response.rect, r.response.rect)
                })
                .inner;
            record("chat.split.left", areas.0);
            record("chat.split.right", areas.1);
        } else {
            // 原稿在 525px 以下把两栏合并为单栏，右栏内容排在对话之后。
            intent = self.conversation(ui, copy, messages, facts, last, false);
            ui.add_space(4.);
            intent = intent.or_else(|| self.scope(ui, copy, facts));
        }
        let submit = ui.input(|i| i.key_pressed(egui::Key::Enter) && (i.modifiers.ctrl || i.modifiers.command));
        if intent.is_none() && submit {
            intent = self.try_send();
        }
        intent
    }

    /// 对话记录与「继续对话」面板。记录较多时在记录区内滚动，面板保持在下方。
    fn conversation(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        messages: &[ChatMessage],
        facts: ChatFacts<'_>,
        last: Option<usize>,
        scroll: bool,
    ) -> Option<ChatIntent> {
        let mut intent = None;
        let phase = self.phase;
        let draw = |ui: &mut egui::Ui, intent: &mut Option<ChatIntent>| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (index, message) in messages.iter().enumerate() {
                if index > 0 {
                    ui.add_space(12.);
                }
                match message.speaker {
                    Speaker::User => bubble(ui, &message.text),
                    Speaker::Assistant => {
                        let tail = (Some(index) == last).then_some((phase, facts));
                        card(ui, copy, &message.text, tail, intent);
                    }
                }
            }
        };
        if scroll {
            let budget = (ui.available_height() - 200.).max(120.);
            let area = egui::ScrollArea::vertical()
                .id_salt("chat-transcript")
                .max_height(budget)
                .stick_to_bottom(true)
                .show(ui, |ui| draw(ui, &mut intent));
            record("chat.transcript", area.inner_rect);
        } else {
            draw(ui, &mut intent);
        }
        ui.add_space(12.);
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("chat.continue.title"));
            self.composer(ui, copy, facts, &mut intent);
        });
        intent
    }

    /// 「继续对话」面板的输入区：标签、两行输入框与发送。
    fn composer(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: ChatFacts<'_>, intent: &mut Option<ChatIntent>) {
        ui.spacing_mut().item_spacing.y = 4.;
        let label = ui.label(RichText::new(copy.t("chat.input.label")).size(12.).strong().color(design::INK));
        let mut focused = false;
        let response = egui::Frame::new()
            .fill(design::PAPER)
            .stroke(Stroke::new(1., INPUT_BORDER))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(8, 8))
            .show(ui, |ui| {
                // 两行、行高 19.5 的输入区固定为 39 px；加上下内边距与描边后边框盒为 57 px。
                let edit = egui::TextEdit::multiline(&mut self.input)
                    .desired_rows(2)
                    .frame(egui::Frame::NONE)
                    .font(egui::TextStyle::Body)
                    .hint_text(copy.t("chat.input.placeholder"));
                let response = ui
                    // Android 的组合文字和选区由系统输入法回传，聊天框必须使用同一多行输入桥。
                    .add_sized([ui.available_width(), 39.], crate::editor_text::field(edit, true))
                    .labelled_by(label.id);
                focused = response.has_focus();
            })
            .response;
        record("chat.input", response.rect);
        if focused {
            ui.painter().rect_stroke(response.rect.expand(2.), 9, Stroke::new(2., design::BLUE), egui::StrokeKind::Inside);
        }
        ui.add_space(4.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            let empty = self.input.trim().is_empty();
            let button = design::button(copy.t("chat.send"), Some("箭头"), ButtonKind::Primary)
                .on(design::PAPER)
                .min_size(egui::vec2(0., action_height()));
            let response = ui.add_enabled(!empty && !facts.busy, button);
            record("chat.send", response.rect);
            record_flag("chat.send.enabled", response.enabled());
            if response.clicked() {
                *intent = self.try_send();
            }
        });
    }

    /// 右栏：作用范围，或分阶段制作的时间线。
    fn scope(&self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: ChatFacts<'_>) -> Option<ChatIntent> {
        let mut intent = None;
        let plan = self.phase == ChatPhase::Plan;
        record_flag("chat.scope.plan", plan);
        let top = ui.cursor().min;
        let width = ui.available_width();
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t(if plan { "chat.plan.title" } else { "chat.scope.title" }));
            if plan {
                timeline(ui, facts.stages);
            } else {
                facts_box(ui, copy, facts);
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let full = ui.add(design::button(copy.t("chat.plan.full"), None, ButtonKind::Text));
                    if full.clicked() {
                        intent = Some(ChatIntent::ShowPlan);
                    }
                    let candidates = ui.add(design::button(copy.t("chat.plan.candidates"), None, ButtonKind::Text));
                    if candidates.clicked() {
                        intent = Some(ChatIntent::OpenCandidates);
                    }
                });
            }
        });
        let bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
        record("chat.scope", egui::Rect::from_min_max(top, egui::pos2(top.x + width, bottom)));
        intent
    }
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static FLAGS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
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
fn record_flag(name: &str, value: bool) {
    FLAGS.with_borrow_mut(|flags| flags.push((name.to_owned(), value.to_string())));
}

#[cfg(test)]
fn record_text(name: &str, value: &str) {
    FLAGS.with_borrow_mut(|flags| flags.push((name.to_owned(), value.to_owned())));
}

#[cfg(not(test))]
fn record(_name: &str, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_index(_name: &str, _index: usize, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_flag(_name: &str, _value: bool) {}

#[cfg(not(test))]
fn record_text(_name: &str, _value: &str) {}

#[cfg(test)]
fn take_all() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
    (PROBES.with_borrow_mut(std::mem::take), FLAGS.with_borrow_mut(std::mem::take))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(actual: f32, expected: f32, what: &str) {
        assert!((actual - expected).abs() < 0.6, "{what}: {actual} ≠ {expected}");
    }

    fn rect(probes: &[(String, egui::Rect)], name: &str) -> egui::Rect {
        probes
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}"))
            .1
    }

    fn flag(flags: &[(String, String)], name: &str) -> String {
        flags
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map_or(String::new(), |(_, value)| value.clone())
    }

    fn stages() -> Vec<Stage> {
        ["Design", "Assets", "Level", "Playtest"]
            .into_iter()
            .map(|title| Stage {
                title: title.into(),
                detail: format!("{title} detail"),
                status: "To review".into(),
                tone: Tone::Info,
            })
            .collect()
    }

    struct Rendered {
        probes: Vec<(String, egui::Rect)>,
        flags: Vec<(String, String)>,
    }

    fn render(size: egui::Vec2, phase: ChatPhase, confirm: bool, input: &str) -> Rendered {
        render_with_stages(size, phase, confirm, input, stages())
    }

    fn render_with_stages(size: egui::Vec2, phase: ChatPhase, confirm: bool, input: &str, stages: Vec<Stage>) -> Rendered {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| {
            for kind in [egui::TextStyle::Heading, egui::TextStyle::Body, egui::TextStyle::Button] {
                style.text_styles.insert(kind, egui::FontId::new(13., egui::FontFamily::Proportional));
            }
            style.spacing.item_spacing = egui::vec2(8., 8.);
        });
        let copy = map_copy::Copy::for_test(0);
        let messages = [
            ChatMessage { speaker: Speaker::User, text: "Slow the guard by the gate".into() },
            ChatMessage { speaker: Speaker::Assistant, text: copy.t("chat.offline.assistant.1").into() },
        ];
        let facts = ChatFacts {
            saved_revision: "r17",
            stages: &stages,
            confirm_enabled: confirm,
            model_review: None,
            busy: false,
            read_scope: ReadScope::Project,
        };
        let mut intent = None;
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                        let mut panel = ChatPanel::default();
                        panel.set_phase(phase);
                        panel.set_input(input.to_owned());
                        intent = panel.show(ui, copy, &messages, facts);
                    });
                });
            },
        )
        .drop_without_applying_deltas();
        let (probes, flags) = take_all();
        let _ = intent;
        Rendered { probes, flags }
    }

    #[test]
    fn desktop_scope_layout_follows_the_stylesheet() {
        let view = render(egui::vec2(1440., 960.), ChatPhase::Scope, false, "");
        let left = rect(&view.probes, "chat.split.left");
        let right = rect(&view.probes, "chat.split.right");
        near(left.width(), (1440. - 14.) * 1.35 / 2.25, "左栏宽");
        near(right.width(), (1440. - 14.) * 0.9 / 2.25, "右栏宽");
        near(right.left() - left.right(), 14., "栏间");
        let user = rect(&view.probes, "chat.user");
        let user_text = rect(&view.probes, "chat.user.text");
        near(user.right(), left.right(), "气泡右对齐");
        near(user.height() - user_text.height(), 20., "气泡上下内边距");
        near(user.width() - user_text.width(), 24., "气泡左右内边距");
        let card = rect(&view.probes, "chat.assistant");
        let body = rect(&view.probes, "chat.assistant.text");
        let pill = rect(&view.probes, "chat.pill");
        let actions = rect(&view.probes, "chat.action");
        near(card.left(), left.left(), "卡片左");
        near(card.right(), left.right(), "卡片右");
        // 边框盒：1px 描边加 12px 内边距。
        near(pill.left() - card.left(), 13., "卡片内边距");
        near(pill.top() - card.top(), 13., "卡片上内边距");
        near(body.top() - pill.bottom(), 12., "标签与正文间距");
        near(actions.top() - body.bottom(), 12., "正文与操作间距");
        near(card.bottom() - actions.bottom(), 13., "卡片下内边距");
        near(pill.height(), 22., "状态标签高");
        near(actions.height(), action_height(), "操作按钮高");
        let send = rect(&view.probes, "chat.send");
        near(send.height(), action_height(), "发送按钮高");
        assert_eq!(flag(&view.flags, "chat.send.enabled"), "false", "空输入时发送禁用");
        let input = rect(&view.probes, "chat.input");
        near(input.height(), 57., "输入框边框盒高");
        // 面板是栅格单元里的块级元素，占满右栏。
        near(right.width() - rect(&view.probes, "chat.scope").width(), 0., "右栏面板宽");
        let first = rect(&view.probes, "chat.kv.0");
        let second = rect(&view.probes, "chat.kv.1");
        near(second.top() - first.bottom(), 6., "作用范围行距");
        assert!(first.height() >= 16., "作用范围行高");
        assert_eq!(flag(&view.flags, "chat.pill.tone"), "ok");
    }

    #[test]
    fn phases_with_stages_show_scene_edit_except_plan() {
        // 有真实阶段数据时按设计展示场景编辑状态，计划阶段保留计划标签。
        for (phase, tone, key) in [
            (ChatPhase::Consult, "ok", "scene.state.edit"),
            (ChatPhase::Scope, "ok", "scene.state.edit"),
            (ChatPhase::Plan, "info", "chat.state.plan"),
            (ChatPhase::Clarify, "ok", "scene.state.edit"),
            (ChatPhase::Quote, "ok", "scene.state.edit"),
            (ChatPhase::Unknown, "ok", "scene.state.edit"),
            (ChatPhase::Offline, "ok", "scene.state.edit"),
        ] {
            let view = render(egui::vec2(1440., 960.), phase, false, "");
            assert_eq!(flag(&view.flags, "chat.pill.tone"), tone, "{phase:?}");
            assert_eq!(flag(&view.flags, "chat.pill.key"), key, "{phase:?}");
            assert_eq!(flag(&view.flags, "chat.scope.plan"), (phase == ChatPhase::Plan).to_string());
        }
        let quote = render(egui::vec2(1440., 960.), ChatPhase::Quote, false, "");
        assert_eq!(flag(&quote.flags, "chat.confirm.enabled"), "false", "未授权时付费生成禁用");
        let quote = render(egui::vec2(1440., 960.), ChatPhase::Quote, true, "");
        assert_eq!(flag(&quote.flags, "chat.confirm.enabled"), "true", "授权后付费生成可点");
        let unknown = render(egui::vec2(1440., 960.), ChatPhase::Unknown, true, "");
        assert_eq!(flag(&unknown.flags, "chat.restart.enabled"), "false", "重新发起始终禁用");
        let plan = render(egui::vec2(1440., 960.), ChatPhase::Plan, false, "");
        for index in 0..4 {
            let step = rect(&plan.probes, &format!("chat.step.{index}"));
            let pill = rect(&plan.probes, &format!("chat.step.pill.{index}"));
            let expected = if index < 3 { 54. } else { 48. };
            near(step.height(), expected, "阶段行高");
            near(pill.top() - step.top(), 9., "阶段标签上边距");
            near(step.right() - pill.right(), 0., "阶段标签靠右");
            if index > 0 {
                let previous = rect(&plan.probes, &format!("chat.step.{}", index - 1));
                near(step.top(), previous.bottom(), "阶段行相连");
            }
        }
    }

    #[test]
    fn phase_pill_without_stages_uses_phase_tones() {
        for (phase, tone, key) in [
            (ChatPhase::Consult, "info", "chat.state.consult"),
            (ChatPhase::Scope, "info", "chat.scope.pending"),
            (ChatPhase::Plan, "info", "chat.plan.pending"),
            (ChatPhase::Clarify, "warn", "chat.clarify.pending"),
            (ChatPhase::Quote, "warn", "chat.quote.pill.1"),
            (ChatPhase::Unknown, "warn", "chat.unknown.pending"),
            (ChatPhase::Offline, "info", "chat.offline.pending"),
        ] {
            let view = render_with_stages(egui::vec2(1440., 960.), phase, false, "", Vec::new());
            assert_eq!(flag(&view.flags, "chat.pill.tone"), tone, "{phase:?}");
            assert_eq!(flag(&view.flags, "chat.pill.key"), key, "{phase:?}");
            assert_eq!(flag(&view.flags, "chat.scope.plan"), (phase == ChatPhase::Plan).to_string());
        }
    }
    #[test]
    fn sending_requires_text_and_clears_the_input() {
        let mut panel = ChatPanel::default();
        assert_eq!(panel.phase(), ChatPhase::Offline);
        assert_eq!(panel.try_send(), None, "空输入不发送");
        panel.set_input("  slow the guard  ".into());
        assert_eq!(panel.try_send(), Some(ChatIntent::Send("slow the guard".into())));
        assert_eq!(panel.try_send(), None, "发送后输入已清空");
        let view = render(egui::vec2(1440., 960.), ChatPhase::Offline, false, "ready");
        assert_eq!(flag(&view.flags, "chat.send.enabled"), "true", "有输入时发送可用");
    }

    #[test]
    fn narrow_layout_stacks_the_columns() {
        let view = render(egui::vec2(390., 844.), ChatPhase::Scope, false, "");
        assert!(view.probes.iter().all(|(key, _)| key != "chat.split.left"), "窄屏不分栏");
        let scope = rect(&view.probes, "chat.scope");
        let composer_panel = rect(&view.probes, "chat.input");
        assert!(scope.top() > composer_panel.bottom(), "右栏内容排在对话之后");
    }
}