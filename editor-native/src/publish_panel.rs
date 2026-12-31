//! 发布与导出画板：发布目标、各目标的核对行与出包状态。
//! 出包、中断与上传待核实来自真实任务回执；当前版本未提供的操作禁用并说明原因。
use crate::{
    capture_panel::check,
    design::{self, ButtonKind, Tone},
    icons, map_copy, shell::{line, paint_line},
    state_panel::{self, Content, Picked, Status},
    workflow_panel::{access, entries, head},
};
use eframe::egui::{self, RichText, Stroke};

const TARGET_ON_FILL: egui::Color32 = egui::Color32::from_rgb(237, 244, 255);
const TARGET_ON_BORDER: egui::Color32 = egui::Color32::from_rgb(196, 216, 248);
const TARGET_ON_INK: egui::Color32 = egui::Color32::from_rgb(22, 76, 165);
const TARGET_HOVER: egui::Color32 = egui::Color32::from_rgb(240, 245, 252);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    H5,
    Apk,
    Mac,
    Wechat,
    Douyin,
    Writer,
}

impl Target {
    const ALL: [Target; 6] = [Target::H5, Target::Apk, Target::Mac, Target::Wechat, Target::Douyin, Target::Writer];

    fn id(self) -> &'static str {
        match self {
            Self::H5 => "h5",
            Self::Apk => "apk",
            Self::Mac => "mac",
            Self::Wechat => "wechat",
            Self::Douyin => "douyin",
            Self::Writer => "writer",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::H5 => "地球",
            Self::Apk => "手机",
            Self::Mac => "显示器",
            Self::Wechat | Self::Douyin => "叠层",
            Self::Writer => "文件夹",
        }
    }
}

/// 真实任务回执给出的出包状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Build {
    NotRun,
    Interrupted,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy)]
pub(crate) struct PublishFacts<'a> {
    pub build: Build,
    /// 已保存版本号，例如 r17。
    pub revision: &'a str,
    /// 固定工程快照标识，例如 demo-2。
    pub snapshot: &'a str,
    /// 触发上传待核实的原平台请求；没有时为空。
    pub request: &'a str,
    /// 当前版本是否提供该工程类型的目标检查与出包。
    pub build_available: bool,
    pub upload_available: bool,
    pub busy: bool,
}

/// 重传要等平台上传的回执接入；结果未核实前按钮保持禁用。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PublishIntent {
    Check,
    Build,
    PreviewQuality,
    LocateWorkflow,
    CheckUpload,
    UploadAgain,
    /// 去封面与截图页准备宣传素材。
    PromotionalMedia,
    /// 查看所选目标的组件要求。
    ViewComponents,
}

#[derive(Default)]
pub(crate) struct PublishPanel {
    target: Option<Target>,
    quality: bool,
    mac_arm: bool,
    mac_intel: bool,
    details_open: bool,
}

impl PublishPanel {
    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: PublishFacts<'_>) -> Option<PublishIntent> {
        let target = self.target.unwrap_or(Target::H5);
        let state = match facts.build {
            Build::Blocked => "block",
            Build::Interrupted => "cancel",
            Build::Unknown => "unknown",
            Build::NotRun if self.quality => "quality",
            Build::NotRun => match target {
                Target::Mac => "mac",
                Target::Writer => "writer",
                _ => "check",
            },
        };
        let (tone, title, note) = match state {
            "block" => (Tone::Error, "publish.block.banner.1", "publish.block.note.1"),
            "cancel" => (Tone::Warn, "publish.cancel.banner.1", "publish.cancel.note.1"),
            "unknown" => (Tone::Warn, "publish.unknown.banner.1", "publish.unknown.note.1"),
            "quality" => (Tone::Info, "publish.quality.banner.1", "publish.quality.note.1"),
            "mac" => (Tone::Info, "publish.mac.banner.1", "publish.mac.note.1"),
            "writer" => (Tone::Info, "publish.writer.banner.1", "publish.writer.note.1"),
            _ => (Tone::Info, "publish.check.banner.1", "publish.check.note.1"),
        };
        let mut intent = None;
        design::banner(ui, tone, copy.t(title), copy.t(note), |ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            match state {
                "block" => {
                    let button = design::button(copy.t("publish.block.action.1"), Some("节点"), ButtonKind::Primary);
                    let response = ui.add(button);
                    record("publish.banner.action.1", response.rect);
                    if response.clicked() {
                        intent = Some(PublishIntent::LocateWorkflow);
                    }
                }
                "unknown" => {
                    let first = design::button(copy.t("publish.unknown.action.1"), Some("历史"), ButtonKind::Primary);
                    let response = ui.add_enabled(facts.upload_available && !facts.busy, first);
                    record("publish.banner.action.1", response.rect);
                    record_text("publish.check_upload.enabled", enabled(facts.upload_available && !facts.busy));
                    if response.clicked() {
                        intent = Some(PublishIntent::CheckUpload);
                    }
                    // 结果未核实前不开放重传，按钮保留原稿的禁用态。
                    let again = design::button(copy.t("publish.unknown.action.2"), None, ButtonKind::Default);
                    let response = ui.add_enabled(false, again);
                    record("publish.banner.action.2", response.rect);
                    record_text("publish.upload_again.enabled", "false");
                }
                _ => {}
            }
        });
        record_text("publish.state", state);
        record_text("publish.target", target.id());
        // 当前版本既不出包也不上传时，按状态补稿逐条写明目标检查、生成成品与平台上传都尚未提供。
        let unavailable = !facts.build_available && !facts.upload_available && facts.build == Build::NotRun;
        record_text("publish.unavailable", if unavailable { "true" } else { "false" });
        if unavailable {
            let rows = vec![
                copy.t("publish.ui.build.not_run").to_owned(),
                copy.t("publish.ui.unavailable.check").to_owned(),
                copy.t("publish.ui.unavailable.build").to_owned(),
                copy.t("publish.ui.unavailable.upload").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.publish-unavailable.content"), icon: "地球", title: copy.t("publish.ui.unavailable.build").to_owned(),
                note: None, footnote: None, dark: false,
                action: (copy.t("states.publish-unavailable.action"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("publish.writer.action.2"), false), notes: Vec::new(),
            };
            crate::shell::set_board_page("states.publish-unavailable.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(PublishIntent::ViewComponents),
                _ => None,
            };
        }
        ui.add_space(6.);
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.targets(ui, copy, target)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| intent = intent.or_else(|| self.detail(ui, copy, target, state, facts))).response.rect;
                (left_area, right_area)
            }).inner;
        } else {
            self.targets(ui, copy, target);
            ui.add_space(12.);
            intent = intent.or_else(|| self.detail(ui, copy, target, state, facts));
        }
        intent
    }

    /// 左栏发布目标：六个目标竖排，行间 4；切换目标即离开画质预览。
    fn targets(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, selected: Target) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("publish.shared.heading.1"));
            ui.spacing_mut().item_spacing.y = 4.;
            let mut chosen = None;
            for (index, target) in Target::ALL.into_iter().enumerate() {
                let name = copy.t(&format!("publish.target.{}.target.1", target.id()));
                let pill_text = copy.t(&format!("publish.target.{}.pill.1", target.id()));
                if target_row(ui, target, name, pill_text, target == selected, index) {
                    chosen = Some(target);
                }
            }
            if let Some(target) = chosen {
                self.target = Some(target);
                self.quality = false;
            }
        });
        record_panel(ui, top, "publish.targets");
    }

    /// 右栏目标详情：标题、核对行、状态附加信息、操作、环境说明与宣传素材入口。
    fn detail(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        target: Target,
        state: &str,
        facts: PublishFacts<'_>,
    ) -> Option<PublishIntent> {
        let mut intent = None;
        let top = ui.cursor().min;
        let id = target.id();
        let text = |suffix: &str| copy.t(&format!("publish.target.{id}.{suffix}"));
        let mut row_index = 0usize;
        // 核对行（.listrow）：标题加说明，右侧是待独立核对标签，行底 1px 分隔线。
        let mut row = |ui: &mut egui::Ui, title: &str, note: Option<String>| {
            let before = ui.cursor().min;
            design::list_row(ui, title, note.as_deref(), |ui| {
                design::pill(ui, copy.t("publish.shared.pill.1"), Tone::Neutral);
            });
            let after = ui.cursor().min.y - ui.spacing().item_spacing.y;
            record_index("publish.row", row_index, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), before.y), egui::pos2(ui.max_rect().right(), after)));
            record_text(&format!("publish.row.{row_index}.title"), title);
            record_text(&format!("publish.row.{row_index}.note"), note.as_deref().unwrap_or(""));
            row_index += 1;
        };
        // 固定快照在出包准备时才生成；没有快照标识时只显示已保存版本。
        let snapshot = if facts.snapshot.is_empty() {
            facts.revision.to_owned()
        } else {
            copy.t("publish.ui.snapshot").replace("{0}", facts.revision).replace("{1}", facts.snapshot)
        };
        let build_note = match facts.build {
            Build::NotRun => copy.t("publish.ui.build.not_run"),
            Build::Interrupted => copy.t("publish.ui.build.interrupted"),
            Build::Blocked => copy.t("publish.ui.build.blocked"),
            Build::Unknown => copy.t("publish.unknown.banner.1"),
        }
        .to_owned();
        design::panel(ui, |ui| {
            head(ui, text("target.1"), |_ui| {});
            record_text("publish.detail.title", text("target.1"));
            ui.spacing_mut().item_spacing.y = 12.;
            match target {
                Target::H5 | Target::Apk => {
                    // 非远程目标：快照、本地出包、目标端试玩；前两行的值取真实回执。
                    row(ui, text("row.1.label"), Some(snapshot.clone()));
                    row(ui, text("row.2.label"), Some(build_note.clone()));
                    row(ui, text("row.3.label"), Some(text("row.3.note").to_owned()));
                }
                Target::Mac | Target::Writer => {
                    for index in 1..=3 {
                        let title = text(&format!("row.{index}.label"));
                        if target == Target::Mac && index == 3 {
                            break;
                        }
                        row(ui, title, Some(text(&format!("row.{index}.note")).to_owned()));
                    }
                }
                _ => {
                    for index in 1..=3 {
                        row(ui, text(&format!("row.{index}.label")), Some(text(&format!("row.{index}.note")).to_owned()));
                    }
                }
            }
            if target == Target::Mac {
                arch_options(ui, copy, &mut self.mac_arm, &mut self.mac_intel);
            }
            if state == "unknown" || state == "quality" {
                let request = if facts.request.is_empty() { "\u{2014}" } else { facts.request };
                let rows: Vec<(&str, &str)> = if state == "unknown" {
                    vec![
                        (copy.t("publish.unknown.label.1"), request),
                        (copy.t("publish.unknown.label.2"), facts.revision),
                        (copy.t("publish.unknown.label.3"), copy.t("publish.unknown.value.3")),
                    ]
                } else {
                    vec![
                        (copy.t("publish.quality.label.1"), copy.t("publish.quality.value.1")),
                        (copy.t("publish.quality.label.2"), copy.t("publish.quality.value.2")),
                    ]
                };
                let before = ui.cursor().min;
                entries(ui, &rows);
                let after = ui.cursor().min.y - ui.spacing().item_spacing.y;
                record("publish.entries", egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), before.y), egui::pos2(ui.max_rect().right(), after)));
                record_text("publish.entries.rows", &rows.len().to_string());
            }
            let ready = facts.build_available && !facts.busy;
            // 操作：可编辑工程目标、阻断与上传待核实用“查看兼容报告 / 生成成品”，其余用“检查此目标 / 预览画质建议”。
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let compatibility = target == Target::Writer || state == "block" || state == "unknown";
                let (first, second, first_icon, second_icon): (String, String, Option<&str>, Option<&str>) = if compatibility {
                    ("publish.writer.action.1".to_owned(), "publish.writer.action.2".to_owned(), None, None)
                } else {
                    (format!("publish.{state}.action.1"), format!("publish.{state}.action.2"), Some("\u{5bf9}\u{53e5}"), Some("\u{773c}\u{775b}"))
                };
                let (first_kind, second_kind) = if compatibility {
                    (ButtonKind::Default, ButtonKind::Primary)
                } else {
                    (ButtonKind::Primary, ButtonKind::Default)
                };
                let first_response = ui.add_enabled(ready, design::button(copy.t(&first), first_icon, first_kind));
                record("publish.action.1", first_response.rect);
                record_text("publish.action.1.label", &first);
                record_text("publish.action.1.enabled", enabled(ready));
                if !ready {
                    let _ = first_response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(copy.t("publish.ui.unavailable.check")).size(12.)); });
                }
                if first_response.clicked() {
                    intent = Some(PublishIntent::Check);
                }
                // 画质建议只做本地预览，不依赖出包能力。
                let second_enabled = if compatibility { ready } else { true };
                let second_response = ui.add_enabled(second_enabled, design::button(copy.t(&second), second_icon, second_kind));
                record("publish.action.2", second_response.rect);
                record_text("publish.action.2.label", &second);
                record_text("publish.action.2.enabled", enabled(second_enabled));
                if compatibility {
                    if !ready {
                        let _ = second_response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(copy.t("publish.ui.unavailable.build")).size(12.)); });
                    }
                    if second_response.clicked() {
                        intent = Some(PublishIntent::Build);
                    }
                } else if second_response.clicked() {
                    // 画质建议只做本地预览，不改工程设置。
                    self.quality = true;
                    intent = Some(PublishIntent::PreviewQuality);
                }
            });
            ui.add_space(4.);
            access(ui, copy.t("publish.shared.heading.2"), copy.t("publish.shared.note.1"), &mut self.details_open);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add(design::tool(copy.t("publish.shared.button.1"), Some("\u{76f8}\u{673a}"), false));
                record("publish.media", response.rect);
                if response.clicked() {
                    intent = Some(PublishIntent::PromotionalMedia);
                }
            });
        });
        record_panel(ui, top, "publish.detail");
        intent
    }
}

/// 目标行（.target）：19px 图标、加粗名称、右侧状态标签，行高 40；选中项底色 #edf4ff、描边 #c4d8f8。
fn target_row(ui: &mut egui::Ui, target: Target, name: &str, pill_text: &str, pressed: bool, index: usize) -> bool {
    let height = if cfg!(target_os = "android") { 44. } else { 40. };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let painter = ui.painter().clone();
    let fill = if pressed {
        Some(TARGET_ON_FILL)
    } else if response.hovered() {
        Some(TARGET_HOVER)
    } else {
        None
    };
    if let Some(fill) = fill {
        painter.rect_filled(rect, 7, fill);
    }
    let border = if pressed { TARGET_ON_BORDER } else { egui::Color32::TRANSPARENT };
    painter.rect_stroke(rect, 7, Stroke::new(1., border), egui::StrokeKind::Inside);
    let ink = if pressed { TARGET_ON_INK } else { design::INK };
    icons::paint(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 9., rect.center().y - 9.5), egui::vec2(19., 19.)), target.icon(), ink);
    let title = line(ui, name, |value| RichText::new(value).size(13.).strong().color(ink), 200.);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 36., rect.center().y - title.size().y / 2.), title.size()), &title);
    let side = egui::Rect::from_min_max(egui::pos2(rect.left() + 36. + title.size().x + 8., rect.top()), egui::pos2(rect.right() - 9., rect.bottom()));
    let mut pill_rect = None;
    let mut tail = ui.new_child(
        egui::UiBuilder::new().max_rect(side).layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    tail.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_width(side.width());
        pill_rect = Some(design::pill(ui, pill_text, Tone::Neutral).rect);
    });
    record_index("publish.entry", index, rect);
    if let Some(pill_rect) = pill_rect {
        record_index("publish.entry.pill", index, pill_rect);
    }
    record_text(&format!("publish.entry.{index}.pressed"), if pressed { "true" } else { "false" });
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, pressed, name));
    response.clicked()
}

/// Mac 架构选项（fieldset.arch-options）：图例压在上边框，内含两个复选框与一行说明。
fn arch_options(ui: &mut egui::Ui, copy: map_copy::Copy, arm: &mut bool, intel: &mut bool) {
    let width = ui.available_width();
    let legend = copy.t("publish.target.mac.legend.1");
    let note = copy.t("publish.target.mac.option.note.1");
    let arm_label = format!("{} / arm64", copy.t("publish.target.mac.option.1"));
    let intel_label = copy.t("publish.ui.mac.intel").to_owned();
    let check_height = if cfg!(target_os = "android") { 44. } else { 18. };
    let inner = 6. + check_height * 2. + 6. + 19.5 + 6. + 10.;
    let total = 19.5 + inner;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, total), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 3, design::PAPER);
    painter.rect_stroke(rect, 3, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
    // 图例盖住上边框：先在文字下方补面板底色。
    let galley = line(ui, legend, |value| RichText::new(value).size(13.).color(design::INK), width - 32.);
    let legend_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 12., rect.top() + 1.), egui::vec2(galley.size().x + 4., galley.size().y));
    painter.rect_filled(legend_rect.expand2(egui::vec2(0., 1.)), 0, design::PAPER);
    paint_line(&painter, egui::Rect::from_min_size(legend_rect.min + egui::vec2(2., 0.), galley.size()), &galley);
    let body = egui::Rect::from_min_size(egui::pos2(rect.left() + 9., rect.top() + 19.5), egui::vec2(width - 18., inner));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
    child.spacing_mut().item_spacing.y = 6.;
    check(&mut child, &arm_label, arm, "publish.arch.arm");
    check(&mut child, &intel_label, intel, "publish.arch.intel");
    child.add_space(2.);
    child.label(RichText::new(note).size(13.).color(design::MUTED));
    record("publish.arch", rect);
}

fn enabled(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<PublishIntent>> = const { std::cell::RefCell::new(None) };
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

    fn facts(build: Build) -> PublishFacts<'static> {
        PublishFacts { build, revision: "r17", snapshot: "demo-2", request: "", build_available: true, upload_available: true, busy: false }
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

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut PublishPanel, facts: PublishFacts<'_>, events: Vec<egui::Event>) {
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

    fn render(size: egui::Vec2, panel: &mut PublishPanel, facts: PublishFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        let ctx = egui::Context::default();
        style(&ctx);
        draw(&ctx, size, panel, facts, Vec::new());
        take()
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧，再补一帧读取状态；意图在补帧前读取。
    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut PublishPanel, facts: PublishFacts<'_>, target: egui::Pos2) {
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

    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut PublishPanel, facts: PublishFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        draw(ctx, size, panel, facts, Vec::new());
        take()
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn desktop_lists_targets_and_h5_rows() {
        // 1440×960：六个目标竖排、行高 40、行间 4；H5 三行取真实快照与出包状态。
        let mut panel = PublishPanel::default();
        let (probes, texts) = render(egui::vec2(1440., 960.), &mut panel, facts(Build::NotRun));
        assert_eq!(text(&texts, "publish.state"), "check");
        assert_eq!(text(&texts, "publish.target"), "h5");
        for index in 0..6 {
            near(rect(&probes, &format!("publish.entry.{index}")).height(), 40., "目标行高");
            assert!(rect(&probes, &format!("publish.entry.pill.{index}")).height() >= 21.4, "目标行带状态标签");
        }
        near(rect(&probes, "publish.entry.1").top() - rect(&probes, "publish.entry.0").bottom(), 4., "目标行间");
        assert_eq!(text(&texts, "publish.entry.0.pressed"), "true");
        assert_eq!(text(&texts, "publish.entry.1.pressed"), "false");
        assert_eq!(text(&texts, "publish.detail.title"), "H5 web game");
        assert_eq!(text(&texts, "publish.row.0.title"), "Fixed project snapshot");
        assert_eq!(text(&texts, "publish.row.0.note"), "r17 / demo-2");
        assert_eq!(text(&texts, "publish.row.1.title"), "Local build and artifact readback");
        assert_eq!(text(&texts, "publish.row.1.note"), "Not built yet");
        assert_eq!(text(&texts, "publish.row.2.title"), "Run on the target");
        assert!(probes.iter().any(|(key, _)| key == "publish.row.2"), "H5 有三行核对项");
        assert!(!probes.iter().any(|(key, _)| key == "publish.row.3"), "H5 没有第四行");
        assert!(probes.iter().all(|(key, _)| key != "publish.arch"), "H5 没有 Mac 架构选项");
        near(rect(&probes, "publish.detail").left() - rect(&probes, "publish.targets").right(), 14., "栏间");
        assert_eq!(text(&texts, "publish.action.1.label"), "publish.check.action.1");
        assert_eq!(text(&texts, "publish.action.1.enabled"), "true");
        assert!(probes.iter().any(|(key, _)| key == "publish.media"), "有宣传素材入口");
    }

    #[test]
    fn switching_target_updates_rows() {
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = PublishPanel::default();
        draw(&ctx, size, &mut panel, facts(Build::NotRun), Vec::new());
        let (probes, _) = take();
        click(&ctx, size, &mut panel, facts(Build::NotRun), rect(&probes, "publish.entry.1").center());
        let (probes, texts) = settle(&ctx, size, &mut panel, facts(Build::NotRun));
        assert_eq!(text(&texts, "publish.target"), "apk");
        assert_eq!(text(&texts, "publish.detail.title"), "Android game APK");
        assert_eq!(text(&texts, "publish.row.2.note"), "Touch, safe areas, sleep and offline recovery");
        click(&ctx, size, &mut panel, facts(Build::NotRun), rect(&probes, "publish.entry.2").center());
        let (probes, texts) = settle(&ctx, size, &mut panel, facts(Build::NotRun));
        assert_eq!(text(&texts, "publish.target"), "mac");
        assert_eq!(text(&texts, "publish.state"), "mac");
        assert!(probes.iter().any(|(key, _)| key == "publish.arch"), "macOS 目标有架构选项");
        click(&ctx, size, &mut panel, facts(Build::NotRun), rect(&probes, "publish.entry.5").center());
        let (_, texts) = settle(&ctx, size, &mut panel, facts(Build::NotRun));
        assert_eq!(text(&texts, "publish.row.0.title"), "Cocos Creator");
        assert_eq!(text(&texts, "publish.row.1.title"), "LayaAir");
        assert_eq!(text(&texts, "publish.row.2.title"), "Godot");
        assert_eq!(text(&texts, "publish.action.1.label"), "publish.writer.action.1");
        assert_eq!(text(&texts, "publish.action.2.label"), "publish.writer.action.2");
    }

    #[test]
    fn blocked_state_offers_locate_workflow() {
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = PublishPanel::default();
        let (probes, texts) = render(size, &mut panel, facts(Build::Blocked));
        assert_eq!(text(&texts, "publish.state"), "block");
        assert_eq!(text(&texts, "publish.row.1.note"), "Blocked by required gameplay");
        click(&ctx, size, &mut panel, facts(Build::Blocked), rect(&probes, "publish.banner.action.1").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(PublishIntent::LocateWorkflow));
    }

    #[test]
    fn interrupted_and_unknown_states() {
        let mut panel = PublishPanel::default();
        let (probes, texts) = render(egui::vec2(1440., 960.), &mut panel, facts(Build::Interrupted));
        assert_eq!(text(&texts, "publish.state"), "cancel");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("publish.banner.action")), "中断状态没有额外操作");
        let mut unknown = facts(Build::Unknown);
        unknown.request = "demo-upload-042";
        let (probes, texts) = render(egui::vec2(1440., 960.), &mut panel, unknown);
        assert_eq!(text(&texts, "publish.state"), "unknown");
        assert!(probes.iter().any(|(key, _)| key == "publish.banner.action.1"), "上传待核实有查询入口");
        assert!(probes.iter().any(|(key, _)| key == "publish.banner.action.2"), "重传按钮保留");
        assert_eq!(text(&texts, "publish.upload_again.enabled"), "false", "结果未核实前不开放重传");
        assert_eq!(text(&texts, "publish.check_upload.enabled"), "true");
        assert_eq!(text(&texts, "publish.entries.rows"), "3", "上传待核实显示三条来源信息");
    }

    #[test]
    fn unavailable_actions_stay_disabled() {
        // 当前版本既不出包也不上传：按状态补稿逐条写明，生成成品禁用，左栏入口查看目标要求。
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = PublishPanel::default();
        let unavailable = PublishFacts { build_available: false, upload_available: false, ..facts(Build::NotRun) };
        let (probes, texts) = render(size, &mut panel, unavailable);
        assert_eq!(text(&texts, "publish.unavailable"), "true");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("publish.entry")), "能力未提供时不画目标列表");
        let (state, state_texts) = state_panel::take_probes();
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "生成成品不可用");
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.2" && value.ends_with("yet.")), "原因行写明出包尚未提供");
        let button = rect(&state, "state.button");
        click(&ctx, size, &mut panel, unavailable, button.center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), None, "未提供的出包不会发出意图");
        click(&ctx, size, &mut panel, unavailable, rect(&state, "state.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(PublishIntent::ViewComponents));
    }
    #[test]
    fn quality_preview_switches_state_and_resets_on_target() {
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = PublishPanel::default();
        draw(&ctx, size, &mut panel, facts(Build::NotRun), Vec::new());
        let (probes, _) = take();
        click(&ctx, size, &mut panel, facts(Build::NotRun), rect(&probes, "publish.action.2").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(PublishIntent::PreviewQuality));
        let (probes, texts) = settle(&ctx, size, &mut panel, facts(Build::NotRun));
        assert_eq!(text(&texts, "publish.state"), "quality");
        assert_eq!(text(&texts, "publish.entries.rows"), "2", "画质预览显示表现建议与玩法契约");
        click(&ctx, size, &mut panel, facts(Build::NotRun), rect(&probes, "publish.entry.3").center());
        let (_, texts) = settle(&ctx, size, &mut panel, facts(Build::NotRun));
        assert_eq!(text(&texts, "publish.state"), "check", "切换目标即离开画质预览");
    }

    #[test]
    fn phone_stacks_detail_below_targets() {
        let mut panel = PublishPanel::default();
        let (probes, _) = render(egui::vec2(390., 844.), &mut panel, facts(Build::NotRun));
        let targets = rect(&probes, "publish.targets");
        let detail = rect(&probes, "publish.detail");
        near(targets.width(), 390., "目标面板整行宽");
        assert!(detail.top() >= targets.bottom() + 11., "详情排在目标之后");
    }

    #[test]
    fn promotional_media_opens_capture() {
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = PublishPanel::default();
        draw(&ctx, size, &mut panel, facts(Build::NotRun), Vec::new());
        let (probes, _) = take();
        click(&ctx, size, &mut panel, facts(Build::NotRun), rect(&probes, "publish.media").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(PublishIntent::PromotionalMedia));
    }
}
    #[test]
    fn target_all_maps_fixed_ids_and_icons() {
        // 六个目标顺序、id 和图标都固定；两个小游戏共用叠层图标是设计稿要求。
        let expected = [
            (Target::H5, "h5", "地球"),
            (Target::Apk, "apk", "手机"),
            (Target::Mac, "mac", "显示器"),
            (Target::Wechat, "wechat", "叠层"),
            (Target::Douyin, "douyin", "叠层"),
            (Target::Writer, "writer", "文件夹"),
        ];
        assert_eq!(Target::ALL.len(), expected.len());
        for (target, id, icon) in expected {
            assert_eq!(target.id(), id);
            assert_eq!(target.icon(), icon);
        }
        let mut ids: Vec<_> = Target::ALL.map(Target::id).to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Target::ALL.len());

        // enabled 是给 DOM/无障碍标签用的固定布尔文本。
        assert_eq!(enabled(true), "true");
        assert_eq!(enabled(false), "false");
    }

