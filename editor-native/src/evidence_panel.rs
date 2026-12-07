//! 试玩与复验画板：运行记录的时间线、来源与适用范围。
//! 记录来自真实试玩与回放；没有记录时显示空态，不展示示例路线。
use crate::{
    design::{self, ButtonKind, Tone},
    map_copy, shell::{line, paint_line},
    state_panel::{self, Content, Picked, Status},
    workflow_panel::{access, entries, head},
};
use eframe::egui::{self, RichText, Stroke};

const BADGE_FILL: egui::Color32 = egui::Color32::from_rgb(239, 245, 255);
const BADGE_BORDER: egui::Color32 = egui::Color32::from_rgb(205, 221, 241);
const BADGE_INK: egui::Color32 = egui::Color32::from_rgb(54, 95, 155);
/// 禁用原因的文字颜色：与状态画板原因行同一灰蓝，规则要求原因直接可见。
const REASON_INK: egui::Color32 = egui::Color32::from_rgb(106, 123, 147);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepStatus {
    Observed,
    FirstMismatch,
    NotRun,
}

/// 路线上的一个步骤：预期动作与实际观察。
pub(crate) struct Step {
    pub title: String,
    pub observation: String,
    pub status: StepStatus,
}

/// 一次真实试玩或回放的记录。
pub(crate) struct Run {
    pub steps: Vec<Step>,
    pub evidence: String,
    pub snapshot: String,
    pub input: String,
    pub initial: String,
    /// 事实字段（默认 false）：复验记录里同一实际运行的必需事件齐全且先后正确时才置真。
    /// 查询失败、权限不足或结果未知必须保持 false——这类记录不能当成「已观察」，
    /// 不得进入「路线事件已观察」画板。由调用方在真实记录具备时置真；调用方尚未接入真实记录。
    pub route_observed: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct EvidenceFacts<'a> {
    /// 当前查看的运行记录；没有记录时为 None。
    pub run: Option<&'a Run>,
    /// 记录之后被改动的规则名称；没有时为 None。
    pub stale: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EvidenceIntent {
    /// 去工作流页定位首个偏差对应的节点。
    LocateWorkflow,
    /// 去试玩调参页开始记录。
    Tune,
    /// 去封面与截图页从可用运行选帧。
    Capture,
    /// 去发布页检查目标。
    InspectTarget,
    /// 按原输入复验；隔离试玩接入前只进入准备状态。
    #[allow(dead_code)]
    Replay,
}

#[derive(Default)]
pub(crate) struct EvidencePanel {
    replay_prepared: bool,
    details_open: bool,
    /// 「已观察」画板里点了「查看原运行记录」后，展开的原运行记录视图保持可见。
    record_open: bool,
}

impl EvidencePanel {
    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: EvidenceFacts<'_>) -> Option<EvidenceIntent> {
        let mut intent = None;
        let mismatch = facts.run.and_then(|run| run.steps.iter().position(|step| step.status == StepStatus::FirstMismatch));
        // 「已观察」只能来自真实事实：记录里同一实际运行的必需事件齐全且先后正确（route_observed）。
        // 事实为假时结果未知，不能当成「已观察」，按待核实提示显示。
        let route_observed = facts.run.map(|run| run.route_observed).unwrap_or(false);
        // 过期记录点复验后进入准备状态，所以准备状态排在过期之前。
        let state = match (facts.run, facts.stale, self.replay_prepared) {
            (None, _, _) => "empty",
            (_, _, true) => "rerun",
            (_, Some(_), _) => "stale",
            (_, _, _) if mismatch.is_some() => "failed",
            (_, _, _) if route_observed => "observed",
            _ => "unknown",
        };
        if state == "empty" {
            self.replay_prepared = false;
        }
        // 离开「已观察」时收起展开的原运行记录。
        if state != "observed" {
            self.record_open = false;
        }
        let subject = facts.run.and_then(|run| run.steps.get(mismatch.unwrap_or(0))).map(|step| step.title.as_str()).unwrap_or("");
        let rule = copy.t("evidence.ui.rule").replace("{0}", facts.stale.unwrap_or(""));
        let (tone, title, note, action) = match state {
            "stale" => (
                Tone::Warn,
                copy.t("evidence.stale.banner.1").replace("{0}", &rule),
                copy.t("evidence.stale.note.1").to_owned(),
                Some(("evidence.stale.action.1", EvidenceIntent::Replay)),
            ),
            "rerun" => (
                Tone::Info,
                copy.t("evidence.rerun.banner.1").to_owned(),
                copy.t("evidence.rerun.note.1").to_owned(),
                Some(("evidence.rerun.action.1", EvidenceIntent::Replay)),
            ),
            "failed" => (
                Tone::Error,
                copy.t("evidence.failed.banner.1").replace("{0}", subject),
                copy.t("evidence.failed.note.1").to_owned(),
                Some(("evidence.failed.action.1", EvidenceIntent::LocateWorkflow)),
            ),
            // 结果未知（查询失败、权限不足或未核实）：不能当成「已观察」，按待核实提示显示，不发操作。
            _ => (
                Tone::Warn,
                copy.t("evidence.unknown.banner.1").to_owned(),
                copy.t("evidence.unknown.note.1").to_owned(),
                None,
            ),
        };
        record_text("evidence.state", state);
        if facts.run.is_none() {
            // 尚无运行记录：按状态补稿说明原运行、输入与种子都未记录，隔离复验当前版本尚未提供。
            let none = copy.t("evidence.ui.none");
            let rows = vec![
                copy.t("states.evidence-empty.row.1").replace("{0}", none),
                copy.t("states.evidence-empty.row.2").replace("{0}", none),
                copy.t("evidence.ui.replay.unavailable").to_owned(),
                copy.t("states.evidence-empty.row.4").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.shared.content"), icon: "历史", title: copy.t("evidence.ui.empty.banner.1").to_owned(),
                note: Some(copy.t("states.evidence-empty.note").to_owned()), footnote: None, dark: false,
                action: (copy.t("evidence.ui.empty.action.1"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("evidence.stale.action.1"), false), notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("evidence.ui.empty.banner.1");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(EvidenceIntent::Tune),
                _ => None,
            };
        }
        if state == "observed" {
            // 完整路线事件已被真实运行观察：按状态画板显示。进入条件是事实字段，
            // 查询失败、权限不足或未知结果不会走到这里。
            let rows = vec![
                copy.t("states.evidence-observed.row.1").to_owned(),
                copy.t("states.evidence-observed.row.2").to_owned(),
                copy.t("states.evidence-observed.row.3").to_owned(),
                copy.t("states.evidence-observed.row.4").to_owned(),
                // 隔离复验接入前不可用：原因直接写在原因行里，不只放在悬停提示。
                copy.t("evidence.ui.replay.unavailable").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.evidence-observed.content"), icon: "历史", title: copy.t("evidence.ui.observed.banner.1").to_owned(),
                note: Some(copy.t("evidence.ui.observed.note.1").to_owned()), footnote: None, dark: false,
                action: (copy.t("states.evidence-observed.action"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("evidence.shared.pill.1"), Tone::Ok), rows,
                button: (copy.t("evidence.stale.action.1"), false), notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("states.evidence-observed.page");
            if state_panel::show(ui, content, status) == Some(Picked::Action) {
                // 「查看原运行记录」：在画板下方展开原运行记录（横幅、时间线与来源）。
                self.record_open = true;
            }
            if self.record_open {
                ui.add_space(18.);
                design::banner(ui, Tone::Ok, copy.t("evidence.ui.observed.banner.1"), copy.t("evidence.ui.observed.note.1"), |_ui| {});
                ui.add_space(6.);
                self.record_view(ui, copy, facts, state, &mut intent);
            }
            return intent;
        }
        let mut prepared = false;
        design::banner(ui, tone, &title, &note, |ui| {
            let Some((label, kind)) = action else { return };
            // 隔离复验接入前，「开始隔离复验」只保留禁用态并说明原因。
            let isolated = state == "rerun";
            let response = ui.add_enabled(!isolated, design::button(copy.t(label), Some("箭头"), ButtonKind::Primary));
            record("evidence.band.action", response.rect);
            record_text("evidence.band.action.enabled", if isolated { "false" } else { "true" });
            if isolated {
                let _ = response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(copy.t("evidence.ui.replay.unavailable")).size(12.)); });
                // 规则「禁用原因要在画面可见」：同一条原因画在按钮正下方（字号 12、间距 6），悬停提示保留。
                disabled_reason(ui, response.rect, ui.max_rect().right() - response.rect.left(), copy.t("evidence.ui.replay.unavailable"), "evidence.replay.reason");
            }
            if response.clicked() {
                if kind == EvidenceIntent::Replay {
                    prepared = true;
                } else {
                    intent = Some(kind);
                }
            }
        });
        if prepared {
            self.replay_prepared = true;
        }
        ui.add_space(6.);
        self.record_view(ui, copy, facts, state, &mut intent);
        intent
    }

    /// 原运行记录视图：左栏时间线与右栏来源，桌面两栏（宽度 525 以下上下堆叠）。
    fn record_view(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: EvidenceFacts<'_>, state: &str, intent: &mut Option<EvidenceIntent>) {
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.timeline(ui, copy, facts, &mut *intent)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.source(ui, copy, facts, state, &mut *intent)).response.rect;
                (left_area, right_area)
            }).inner;
        } else {
            self.timeline(ui, copy, facts, &mut *intent);
            ui.add_space(12.);
            self.source(ui, copy, facts, state, &mut *intent);
        }
    }

    /// 左栏路线证据：带序号的时间线、复验与选帧入口，面板下方是历史记录标签。
    fn timeline(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: EvidenceFacts<'_>, intent: &mut Option<EvidenceIntent>) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            head(ui, copy.t("evidence.shared.heading.1"), |_ui| {});
            ui.spacing_mut().item_spacing.y = 12.;
            match facts.run {
                None => {
                    let note = ui.label(RichText::new(copy.t("evidence.ui.empty.note.1")).size(13.).color(design::MUTED));
                    record("evidence.empty", note.rect);
                }
                Some(run) => {
                    for (index, step) in run.steps.iter().enumerate() {
                        step_row(ui, index, step, copy);
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add_enabled(facts.run.is_some(), design::button(copy.t("evidence.shared.button.1"), Some("旋转"), ButtonKind::Default));
                record("evidence.replay", response.rect);
                record_text("evidence.replay.enabled", if facts.run.is_some() { "true" } else { "false" });
                if response.clicked() {
                    // 同输入复验先进入准备状态；真正开始隔离复验要等试玩运行时接入。
                    self.replay_prepared = true;
                }
                let response = ui.add_enabled(facts.run.is_some(), design::button(copy.t("evidence.shared.button.2"), Some("相机"), ButtonKind::Default));
                record("evidence.capture", response.rect);
                record_text("evidence.capture.enabled", if facts.run.is_some() { "true" } else { "false" });
                if response.clicked() {
                    *intent = Some(EvidenceIntent::Capture);
                }
            });
        });
        record_panel(ui, top, "evidence.timeline");
        design::pill(ui, copy.t("evidence.shared.pill.4"), Tone::Info);
    }

    /// 右栏来源与适用范围：证据种类、快照、输入与种子、起始条件、真实状态，以及其他证据类型说明。
    fn source(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: EvidenceFacts<'_>, state: &str, intent: &mut Option<EvidenceIntent>) {
        let top = ui.cursor().min;
        let none = copy.t("evidence.ui.none");
        let state_title = match state {
            "empty" => none,
            "stale" => copy.t("evidence.state.stale.title"),
            "rerun" => copy.t("evidence.state.rerun.title"),
            "failed" => copy.t("evidence.state.failed.title"),
            // 结果未知：真实状态一行如实写「待核实」，不标成已观察。
            "unknown" => copy.t("evidence.state.unknown.title"),
            _ => copy.t("evidence.shared.pill.1"),
        };
        design::panel(ui, |ui| {
            head(ui, copy.t("evidence.shared.heading.2"), |_ui| {});
            ui.spacing_mut().item_spacing.y = 12.;
            let run = facts.run;
            entries(ui, &[
                (copy.t("evidence.shared.label.1"), run.map(|run| run.evidence.as_str()).unwrap_or(none)),
                (copy.t("evidence.shared.label.2"), run.map(|run| run.snapshot.as_str()).unwrap_or(none)),
                (copy.t("evidence.shared.label.3"), run.map(|run| run.input.as_str()).unwrap_or(none)),
                (copy.t("evidence.shared.label.4"), run.map(|run| run.initial.as_str()).unwrap_or(none)),
                (copy.t("evidence.shared.label.5"), state_title),
            ]);
            ui.add_space(4.);
            access(ui, copy.t("evidence.shared.access.1"), copy.t("evidence.shared.access.2"), &mut self.details_open);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add(design::tool(copy.t("evidence.shared.button.3"), None, false));
                record("evidence.target", response.rect);
                if response.clicked() {
                    *intent = Some(EvidenceIntent::InspectTarget);
                }
            });
        });
        record_panel(ui, top, "evidence.source");
    }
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

/// 时间线的一步（.timeline .listrow）：左侧 21px 序号圆，标题与观察说明，右侧状态标签，行底 1px 分隔。
fn step_row(ui: &mut egui::Ui, index: usize, step: &Step, copy: map_copy::Copy) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 54.), egui::Sense::hover());
    let painter = ui.painter().clone();
    let badge = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 9.), egui::vec2(21., 21.));
    painter.circle_filled(badge.center(), 10.5, BADGE_FILL);
    painter.circle_stroke(badge.center(), 10.5, Stroke::new(1., BADGE_BORDER));
    let number = line(ui, &(index + 1).to_string(), |value| RichText::new(value).size(11.).color(BADGE_INK), 30.);
    paint_line(&painter, egui::Rect::from_center_size(badge.center(), number.size()), &number);
    let text_width = rect.width() - 33. - 110.;
    let title = line(ui, &step.title, |value| RichText::new(value).size(13.).color(design::INK), text_width);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 33., rect.top() + 9.), title.size()), &title);
    let note = line(ui, &step.observation, |value| RichText::new(value).size(11.).color(design::MUTED), text_width);
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 33., rect.top() + 28.5), note.size()), &note);
    let (pill, tone) = match step.status {
        StepStatus::Observed => ("evidence.shared.pill.1", Tone::Ok),
        StepStatus::FirstMismatch => ("evidence.shared.pill.2", Tone::Error),
        StepStatus::NotRun => ("evidence.shared.pill.3", Tone::Neutral),
    };
    let side = egui::Rect::from_min_max(egui::pos2(rect.right() - 110., rect.top() + 9.), egui::pos2(rect.right(), rect.top() + 31.));
    let mut pill_rect = None;
    let mut tail = ui.new_child(
        egui::UiBuilder::new().max_rect(side).layout(egui::Layout::right_to_left(egui::Align::Min)),
    );
    tail.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.set_width(side.width());
        pill_rect = Some(design::pill(ui, copy.t(pill), tone).rect);
    });
    record_index("evidence.step", index, rect);
    if let Some(pill_rect) = pill_rect {
        record_index("evidence.step.pill", index, pill_rect);
    }
    record_text(&format!("evidence.step.{index}.title"), &step.title);
    record_text(&format!("evidence.step.{index}.pill"), pill);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1., design::LINE));
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<EvidenceIntent>> = const { std::cell::RefCell::new(None) };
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

    const SIZE: egui::Vec2 = egui::vec2(1440., 960.);

    fn run(first_mismatch: bool, route_observed: bool) -> Run {
        let second = if first_mismatch { StepStatus::FirstMismatch } else { StepStatus::Observed };
        Run {
            steps: vec![
                Step { title: "Pick up the brass key".to_owned(), observation: "Expected: gain key".to_owned(), status: StepStatus::Observed },
                Step { title: "Open the signal gate".to_owned(), observation: "Expected: unlock".to_owned(), status: second },
                Step { title: "Reach the exit checkpoint".to_owned(), observation: "Not reached".to_owned(), status: if first_mismatch { StepStatus::NotRun } else { StepStatus::Observed } },
            ],
            evidence: "Isolated playtest".to_owned(),
            snapshot: "r16 / demo-1".to_owned(),
            input: "dock-reference / 042".to_owned(),
            initial: "Lower Dock checkpoint".to_owned(),
            // 事实字段：只有调用方核对过真实记录（必需事件齐全且先后正确）才为真。
            route_observed,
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

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut EvidencePanel, facts: EvidenceFacts<'_>, events: Vec<egui::Event>) {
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

    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut EvidencePanel, facts: EvidenceFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        draw(ctx, size, panel, facts, Vec::new());
        take()
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧；意图在补帧之前读取。
    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut EvidencePanel, facts: EvidenceFacts<'_>, target: egui::Pos2) {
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

    #[test]
    fn empty_state_offers_tuning_and_target_check() {
        // 没有运行记录：按状态补稿写明原运行与输入未记录、隔离复验尚未提供，左栏入口去试玩调参。
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = EvidencePanel::default();
        let facts = EvidenceFacts::default();
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "evidence.state"), "empty");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("evidence.step.")), "没有记录时不画示例路线");
        let (state, state_texts) = state_panel::take_probes();
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.0" && value.contains("Not recorded")), "原运行一行如实显示未记录");
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "没有记录时复验不可用");
        // 画出状态画板的分支登记画板标题键。
        assert_eq!(crate::shell::take_board_page(), Some("evidence.ui.empty.banner.1"));
        click(&ctx, SIZE, &mut panel, facts, rect(&state, "state.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(EvidenceIntent::Tune));
    }
    #[test]
    fn failed_run_marks_the_first_mismatch() {
        let run = run(true, false);
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = EvidencePanel::default();
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, EvidenceFacts { run: Some(&run), stale: None });
        assert_eq!(text(&texts, "evidence.state"), "failed");
        assert_eq!(text(&texts, "evidence.step.0.pill"), "evidence.shared.pill.1");
        assert_eq!(text(&texts, "evidence.step.1.pill"), "evidence.shared.pill.2");
        assert_eq!(text(&texts, "evidence.step.2.pill"), "evidence.shared.pill.3");
        assert_eq!(text(&texts, "evidence.step.1.title"), "Open the signal gate");
        for index in 0..3 {
            near(rect(&probes, &format!("evidence.step.{index}")).height(), 54., "时间线行高");
            let pill = rect(&probes, &format!("evidence.step.pill.{index}"));
            assert!(pill.width() > 30., "每步带状态标签");
        }
        assert!(!probes.iter().any(|(key, _)| key == "evidence.step.3"));
        click(&ctx, SIZE, &mut panel, EvidenceFacts { run: Some(&run), stale: None }, rect(&probes, "evidence.band.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(EvidenceIntent::LocateWorkflow));
    }

    #[test]
    fn stale_evidence_prepares_a_replay() {
        // 记录之后规则改动：进入过期状态；复验只进入准备，开始隔离复验在接入前禁用，
        // 禁用原因直接画在按钮正下方（间距 6、字号 12），不只放在悬停提示里。
        let run = run(true, false);
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = EvidencePanel::default();
        let facts = EvidenceFacts { run: Some(&run), stale: Some("Gate") };
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "evidence.state"), "stale");
        assert_eq!(crate::shell::take_board_page(), None, "过期状态不是状态画板，不登记抬头");
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "evidence.band.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), None, "准备复验不发出意图");
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "evidence.state"), "rerun");
        assert_eq!(text(&texts, "evidence.band.action.enabled"), "false", "隔离复验接入前不能开始");
        assert!(probes.iter().any(|(key, _)| key == "evidence.band.action"), "保留禁用的开始按钮");
        // 禁用原因直接可见：文本与悬停提示一致，位于按钮下方、间距 6、字号 12。
        let button = rect(&probes, "evidence.band.action");
        let reason = rect(&probes, "evidence.replay.reason");
        near(reason.top() - button.bottom(), 6., "原因与按钮间距 6");
        assert_eq!(reason.left(), button.left(), "原因与按钮左对齐");
        assert_eq!(text(&texts, "evidence.replay.reason"), map_copy::Copy::for_test(0).t("evidence.ui.replay.unavailable"));
        assert_eq!(text(&texts, "evidence.replay.reason.font"), "12", "禁用原因字号 12");
        assert_eq!(crate::shell::take_board_page(), None, "复验准备状态不登记画板抬头");
    }

    #[test]
    fn observed_board_requires_the_recorded_route_fact() {
        // 桌面 1440×960：事实字段为真（同一实际运行的必需事件齐全且先后正确）才进入「已观察」画板。
        let run = run(false, true);
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = EvidencePanel::default();
        let facts = EvidenceFacts { run: Some(&run), stale: None };
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "evidence.state"), "observed");
        // 画板登记标题键；画板两栏、写明已观察标签与隔离复验禁用原因。
        assert_eq!(crate::shell::take_board_page(), Some("states.evidence-observed.page"));
        let (state, state_texts) = state_panel::take_probes();
        assert!(state.iter().any(|(key, _)| key == "state.content"), "桌面画板分两栏");
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.0" && value.contains("route events")), "证据一行写明路线事件");
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.4" && value.contains("isolated replays")), "原因行写明隔离复验尚未提供");
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "隔离复验接入前不能开始");
        // 原运行记录不会自动展开。
        assert!(probes.iter().all(|(key, _)| key != "evidence.timeline"), "画板状态下不画时间线");
        // 「查看原运行记录」在画板下方展开记录；展开不发导航意图。
        click(&ctx, SIZE, &mut panel, facts, rect(&state, "state.action").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), None);
        // 展开的记录排在画板下方，在 1440×960 之外；用更高的视口让记录里的截图入口落在可点击范围内。
        let tall = egui::vec2(SIZE.x, 1900.);
        draw(&ctx, tall, &mut panel, facts, Vec::new());
        let probes = take().0;
        assert!(probes.iter().any(|(key, _)| key == "evidence.timeline"), "展开原运行记录后显示时间线");
        assert_eq!(crate::shell::take_board_page(), Some("states.evidence-observed.page"), "展开记录时画板仍在，抬头不变");
        click(&ctx, tall, &mut panel, facts, rect(&probes, "evidence.capture").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(EvidenceIntent::Capture));
    }

    #[test]
    fn unknown_results_are_not_claimed_as_observed() {
        // 查询失败、权限不足或结果未知（事实字段为假）不能当成「已观察」：
        // 不进「已观察」画板、不登记画板抬头，按待核实提示显示，记录本身照常可见。
        let run = run(false, false);
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = EvidencePanel::default();
        let facts = EvidenceFacts { run: Some(&run), stale: None };
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "evidence.state"), "unknown");
        assert_eq!(crate::shell::take_board_page(), None, "未知结果不登记画板抬头");
        let (state, _) = state_panel::take_probes();
        assert!(state.is_empty(), "未知结果不画状态画板");
        assert!(probes.iter().any(|(key, _)| key == "evidence.timeline"), "有记录时仍显示时间线");
        assert_eq!(text(&texts, "evidence.capture.enabled"), "true");
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "evidence.capture").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(EvidenceIntent::Capture));
    }

    #[test]
    fn observed_board_stacks_on_narrow_screens() {
        // 窄屏：画板内容栏与状态栏上下堆叠，内容栏整行宽。
        let run = run(false, true);
        let mut panel = EvidencePanel::default();
        let (_probes, texts) = settle(&egui::Context::default(), egui::vec2(390., 844.), &mut panel, EvidenceFacts { run: Some(&run), stale: None });
        assert_eq!(text(&texts, "evidence.state"), "observed");
        assert_eq!(crate::shell::take_board_page(), Some("states.evidence-observed.page"));
        let (state, _) = state_panel::take_probes();
        let content = rect(&state, "state.content");
        let status = rect(&state, "state.status");
        near(content.width(), 390., "内容栏整行宽");
        assert!(status.top() >= content.bottom() + 17., "状态栏排在内容栏之后");
    }

    #[test]
    fn phone_stacks_source_below_timeline() {
        let run = run(true, false);
        let mut panel = EvidencePanel::default();
        let (probes, _) = settle(&egui::Context::default(), egui::vec2(390., 844.), &mut panel, EvidenceFacts { run: Some(&run), stale: None });
        let timeline = rect(&probes, "evidence.timeline");
        let source = rect(&probes, "evidence.source");
        near(timeline.width(), 390., "时间线面板整行宽");
        assert!(source.top() >= timeline.bottom() + 11., "来源面板排在时间线之后");
    }
}
