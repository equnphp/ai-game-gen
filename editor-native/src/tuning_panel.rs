//! 试玩调参画板：隔离试玩、参数草稿、差异审阅与采用。
//! 参数取自场景文档的真实字段（移动速度）；试改值只在草稿里，采用时经文档事务写回工程。
use crate::{
    capture_panel::{check, segmented},
    clip_panel::preview,
    design::{self, ButtonKind, Tone},
    map_copy, shell::{line, paint_line}, state_panel::{self, Content, Picked, Status},
    workflow_panel::entries,
};
use eframe::egui::{self, RichText, Stroke};

/// 移动速度的可调范围与步长，和 scene3d@1 的 moveSpeed 约束一致（大于 0、不超过 10）。
const MIN: f64 = 0.1;
const MAX: f64 = 10.;
const STEP: f64 = 0.1;
/// 禁用原因的文字颜色：与状态画板原因行同一灰蓝，规则要求原因直接可见。
const REASON_INK: egui::Color32 = egui::Color32::from_rgb(106, 123, 147);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Draft,
    Compare,
    Apply,
    Leave,
}

#[derive(Clone, Copy)]
pub(crate) struct TuningFacts<'a> {
    /// kind 为 scene3d 的文档；尚未加载时为 None。
    pub document: Option<&'a serde_json::Value>,
    pub revision: &'a str,
    /// 最近一次写入的错误码文本。
    pub notice: Option<&'a str>,
    /// 编辑器内是否已提供 3D 试玩。
    pub playtest_available: bool,
    pub writable: bool,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TuningIntent {
    /// 把审阅过的移动速度写回工程。
    Adopt { document: String, value: f64 },
    /// 保留本机草稿并回到场景页。
    Leave,
    /// 去工作流页查看所选对象。
    InspectWorkflow,
}

#[derive(Default)]
pub(crate) struct TuningPanel {
    /// 试改值的输入文本；没有草稿时为 None。
    draft: Option<String>,
    /// 正在查看原版（输入与滑杆只读）。
    saved_variant: bool,
    /// 草稿建立时的文档版本与保存值，用来识别采用前的版本冲突。
    base: Option<(String, f64)>,
    adopt_speed: bool,
    stage: Stage,
}

fn number(value: f64) -> String {
    // 设计稿用一位小数（例如 3.0、3.2）；保存值带两位小数时保留两位，不丢精度。
    if (value * 10. - (value * 10.).round()).abs() < 1e-9 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

fn parse(text: &str) -> Option<f64> {
    text.trim().replace('\u{2212}', "-").parse::<f64>().ok().filter(|value| value.is_finite())
}

fn conflict_code(notice: Option<&str>) -> bool {
    notice.is_some_and(|notice| {
        notice.contains("VERSION_MISMATCH") || notice.contains("REVISION_CONFLICT") || notice.contains("PROPOSAL_EXPIRED")
    })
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

/// 一帧内各栏共用的只读数据。
#[derive(Clone, Copy)]
struct View<'a> {
    document: &'a str,
    subject: &'a str,
    checkpoint: &'a str,
    revision: &'a str,
    saved: f64,
    /// 草稿建立时的保存值。
    base: f64,
    valid: bool,
    state: &'a str,
    writable: bool,
    busy: bool,
    playtest_available: bool,
}

impl TuningPanel {
    /// 采用请求已发出：清掉草稿，下一帧以新的保存值重建。
    pub(crate) fn adopted(&mut self) {
        self.draft = None;
        self.base = None;
        self.adopt_speed = false;
        self.stage = Stage::Draft;
    }

    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: TuningFacts<'_>) -> Option<TuningIntent> {
        let mut intent = None;
        let document = facts.document;
        let version = document.map(|document| document["versionId"].as_str().unwrap_or("")).unwrap_or("");
        let saved = document.and_then(|document| document.pointer("/body/moveSpeed")).and_then(|value| value.as_f64());
        // 移动速度影响角色：场景里有角色时用第一个角色的名字，否则用场景名。
        let subject = document.and_then(|document| {
            document.pointer("/body/objects").and_then(|objects| objects.as_array()).and_then(|objects| {
                objects.iter().find(|object| object["kind"] == "character").and_then(|object| object["name"].as_str())
            })
            .or_else(|| document.pointer("/body/name").and_then(|value| value.as_str()))
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .or_else(|| Some(copy.t("tuning.ui.scene").to_owned()))
        });
        let (Some(saved), Some(subject)) = (saved, subject) else {
            // 文档未加载时只给说明；场景没有可调参数时按状态补稿逐条写明原因。
            record_text("tuning.state", "none");
            if facts.document.is_none() {
                let top = ui.cursor().min;
                design::panel(ui, |ui| {
                    design::panel_heading(ui, copy.t("tuning.title"));
                    design::section_note(ui, copy.t("tuning.ui.no_parameter"));
                });
                record_panel(ui, top, "tuning.parameters");
                return None;
            }
            let rows = vec![
                copy.t("states.tuning-empty.row.1").replace("{0}", copy.t("tuning.compare.label.4"))
                    .replace("{1}", copy.t("tuning.compare.label.5")),
                copy.t("tuning.ui.play.unavailable").to_owned(),
                copy.t("states.tuning-empty.row.3").to_owned(),
                copy.t("tuning.leave.note.1").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.shared.content"), icon: "检查点", title: copy.t("tuning.ui.no_parameter").to_owned(),
                note: None, footnote: Some(copy.t("states.tuning-empty.footnote").to_owned()), dark: false,
                action: (copy.t("states.tuning-empty.action"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("tuning.shared.button.1"), false), notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("states.tuning-empty.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(TuningIntent::Leave),
                _ => None,
            };
        };
        // 草稿基准：文档版本前进但保存值没变时跟随新版本；保存值变了就是冲突。
        match &self.base {
            None => self.base = Some((version.to_owned(), saved)),
            Some((id, value)) if id != version && *value == saved => self.base = Some((version.to_owned(), saved)),
            _ => {}
        }
        self.draft.get_or_insert_with(|| number(saved));
        let value = self.draft.as_deref().and_then(parse);
        let valid = value.is_some_and(|value| (MIN..=MAX).contains(&value));
        let base = self.base.as_ref().map_or(saved, |(_, value)| *value);
        let conflict = base != saved || conflict_code(facts.notice);
        let state = match self.stage {
            Stage::Draft | Stage::Apply if conflict => "conflict",
            Stage::Apply => "apply",
            Stage::Compare => "compare",
            Stage::Leave => "leave",
            _ => "draft",
        };
        let (tone, title, note) = match state {
            "conflict" => (
                Tone::Warn,
                copy.t("tuning.conflict.banner.1").replace("{0}", copy.t("tuning.shared.label.1")),
                copy.t("tuning.conflict.note.1")
                    .replace("{0}", &number(base))
                    .replace("{1}", &number(saved))
                    .replace("{2}", &number(value.filter(|_| valid).unwrap_or(saved))),
            ),
            "apply" => (Tone::Info, copy.t("tuning.apply.banner.1").to_owned(), copy.t("tuning.apply.note.1").to_owned()),
            "compare" => (Tone::Info, copy.t("tuning.compare.banner.1").to_owned(), copy.t("tuning.compare.note.1").to_owned()),
            "leave" => (Tone::Warn, copy.t("tuning.leave.banner.1").to_owned(), copy.t("tuning.leave.note.1").to_owned()),
            _ => (Tone::Info, copy.t("tuning.draft.banner.1").to_owned(), copy.t("tuning.draft.note.1").to_owned()),
        };
        record_text("tuning.state", state);
        design::banner(ui, tone, &title, &note, |ui| {
            if state == "leave" {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add(design::button(copy.t("tuning.leave.action.1"), None, ButtonKind::Primary));
                record("tuning.keep", response.rect);
                if response.clicked() {
                    intent = Some(TuningIntent::Leave);
                }
                let response = ui.add(design::button(copy.t("tuning.leave.action.2"), None, ButtonKind::Danger));
                record("tuning.discard", response.rect);
                if response.clicked() {
                    self.draft = None;
                    self.base = None;
                    self.adopt_speed = false;
                    self.stage = Stage::Draft;
                }
            }
        });
        ui.add_space(6.);
        let checkpoint = document
            .and_then(|document| document.pointer("/body/objects").and_then(|objects| objects.as_array()))
            .and_then(|objects| objects.iter().find(|object| object["kind"] == "checkpoint").and_then(|object| object["name"].as_str()))
            .unwrap_or("\u{2014}");
        let document_id = document.map(|document| document["documentId"].as_str().unwrap_or("")).unwrap_or("");
        let view = View {
            document: document_id,
            subject: &subject,
            checkpoint,
            revision: facts.revision,
            saved,
            base,
            valid,
            state,
            writable: facts.writable,
            busy: facts.busy,
            playtest_available: facts.playtest_available,
        };
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            let mut chosen = None;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.playtest(ui, copy, view)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| chosen = self.parameters(ui, copy, view)).response.rect;
                (left_area, right_area)
            }).inner;
            intent = intent.or(chosen);
        } else {
            self.playtest(ui, copy, view);
            ui.add_space(12.);
            intent = intent.or_else(|| self.parameters(ui, copy, view));
        }
        intent
    }

    /// 左栏隔离试玩：检查点画面、试玩与重置入口，下方是仅试玩标签；对比状态追加同条件对比表。
    fn playtest(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, view: View<'_>) {
        let top = ui.cursor().min;
        let caption = copy.t("tuning.ui.checkpoint").replace("{0}", view.checkpoint);
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("tuning.shared.heading.1"));
            ui.spacing_mut().item_spacing.y = 12.;
            preview(ui, &caption, None);
            // 编辑器内 3D 试玩接入前不可用；数值无效时同样不可用，原因在按钮行下方直接可见。
            let playable = view.playtest_available && view.valid && !view.busy;
            let reason_text = if view.valid {
                copy.t("tuning.ui.play.unavailable").to_owned()
            } else {
                copy.t("tuning.shared.error.1").replace("{0}", &number(MIN)).replace("{1}", &number(MAX))
            };
            let mut play_rect = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add_enabled(playable, design::button(copy.t("tuning.shared.button.1"), Some("播放"), ButtonKind::Primary));
                record("tuning.play", response.rect);
                record_text("tuning.play.enabled", if playable { "true" } else { "false" });
                if !playable {
                    let hover = reason_text.clone();
                    let _ = response.clone().on_disabled_hover_ui(move |ui| { ui.label(RichText::new(hover).size(12.)); });
                    // 原因带出按钮行：在按钮正下方直接画出，不只放在悬停提示里。
                    play_rect = Some(response.rect);
                }
                let response = ui.add(design::button(copy.t("tuning.shared.button.2"), Some("旋转"), ButtonKind::Default));
                record("tuning.reset", response.rect);
                if response.clicked() {
                    self.draft = Some(number(view.saved));
                    self.base = None;
                    self.adopt_speed = false;
                    self.stage = Stage::Draft;
                }
                let response = ui.add(design::tool(copy.t("tuning.shared.button.3"), None, false));
                record("tuning.leave", response.rect);
                if response.clicked() {
                    self.stage = Stage::Leave;
                }
            });
            // 规则「禁用原因要在画面可见」：同一条原因画在禁用按钮正下方（字号 12、间距 6），悬停提示保留。
            if let Some(rect) = play_rect {
                disabled_reason(ui, rect, ui.max_rect().right() - rect.left(), &reason_text, "tuning.play.reason");
            }
        });
        record_panel(ui, top, "tuning.playtest");
        design::pill(ui, copy.t("tuning.shared.pill.1"), Tone::Info);
        if view.state == "compare" {
            ui.add_space(12.);
            let top = ui.cursor().min;
            design::panel(ui, |ui| {
                design::panel_heading(ui, copy.t("tuning.compare.heading.1"));
                comparison(ui, copy, view, self.draft.as_deref().and_then(parse));
            });
            record_panel(ui, top, "tuning.comparison");
        }
    }

    /// 右栏参数：原版与草稿切换、移动速度输入与滑杆、对象信息，以及审阅采用。
    fn parameters(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, view: View<'_>) -> Option<TuningIntent> {
        const INPUT_BORDER: egui::Color32 = egui::Color32::from_rgb(212, 224, 238);
        let mut intent = None;
        let top = ui.cursor().min;
        let title = copy.t("tuning.ui.parameters").replace("{0}", view.subject);
        design::panel(ui, |ui| {
            design::panel_heading(ui, &title);
            record_text("tuning.parameters.title", &title);
            ui.spacing_mut().item_spacing.y = 12.;
            let mut variant = usize::from(!self.saved_variant);
            segmented(ui, &[copy.t("tuning.shared.option.1"), copy.t("tuning.shared.option.2")], &mut variant);
            self.saved_variant = variant == 0;
            let locked = self.saved_variant;
            // .parameter：标签块（加粗名称、次要色说明）、数字输入、整行滑杆。
            let shown = if locked { number(view.saved) } else { self.draft.clone().unwrap_or_default() };
            ui.spacing_mut().item_spacing.y = 4.;
            ui.label(RichText::new(copy.t("tuning.shared.label.1")).size(13.).strong().color(design::INK));
            let range = format!(
                "{}: {} / {}\u{2013}{} {}",
                copy.t("tuning.shared.label.2"), number(view.saved), number(MIN), number(MAX), copy.t("tuning.ui.unit")
            );
            ui.label(RichText::new(range).size(13.).color(design::MUTED));
            let mut text = shown.clone();
            let response = egui::Frame::new()
                .fill(design::PAPER)
                .stroke(Stroke::new(1., INPUT_BORDER))
                .corner_radius(6)
                .inner_margin(6)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let edit = egui::TextEdit::singleline(&mut text)
                        .desired_width(ui.available_width())
                        .frame(egui::Frame::NONE)
                        .font(egui::TextStyle::Body)
                        .interactive(!locked);
                    ui.add(edit)
                })
                .response;
            record("tuning.number", response.rect);
            if !locked && response.changed() {
                self.draft = Some(text.clone());
            }
            let mut position = parse(&text).filter(|value| (MIN..=MAX).contains(value)).unwrap_or(view.saved);
            let before = position;
            slider(ui, MIN, MAX, &mut position, !locked, "tuning.slider");
            if !locked && position != before {
                self.draft = Some(number(position));
            }
            ui.spacing_mut().item_spacing.y = 12.;
            if !view.valid && !locked {
                let error = copy.t("tuning.shared.error.1").replace("{0}", &number(MIN)).replace("{1}", &number(MAX));
                let note = ui.label(RichText::new(error).size(12.).color(design::MUTED));
                record("tuning.error", note.rect);
                record_text("tuning.error.shown", "true");
            } else {
                record_text("tuning.error.shown", "false");
            }
            let note = copy.t("tuning.shared.note.1").replace("{0}", view.subject);
            ui.label(RichText::new(note).size(12.).color(design::MUTED));
            let draft_value = self.draft.as_deref().and_then(parse).filter(|_| view.valid).unwrap_or(view.saved);
            let change = format!("{} \u{2192} {} {}", number(view.base), number(draft_value), copy.t("tuning.ui.unit"));
            entries(ui, &[
                (copy.t("tuning.shared.label.4"), view.subject),
                (copy.t("tuning.shared.label.5"), view.revision),
                (copy.t("tuning.shared.label.6"), change.as_str()),
            ]);
            record_text("tuning.change", &change);
            match view.state {
                "apply" => {
                    let label = copy.t("tuning.apply.check.1").replace("{0}", view.subject);
                    let response = check(ui, &label, &mut self.adopt_speed, "tuning.adopt.check");
                    record("tuning.adopt.check", response.rect);
                    let enabled = self.adopt_speed && view.valid && view.writable && !view.busy;
                    let response = ui.add_enabled(enabled, design::button(copy.t("tuning.apply.action.1"), Some("对勾"), ButtonKind::Primary));
                    record("tuning.adopt", response.rect);
                    record_text("tuning.adopt.enabled", if enabled { "true" } else { "false" });
                    if response.clicked() {
                        intent = Some(TuningIntent::Adopt { document: view.document.to_owned(), value: draft_value });
                    }
                }
                "conflict" => {
                    // 刷新差异：以当前保存值重建草稿基准，回到审阅；试改值保留。
                    let response = ui.add(design::button(copy.t("tuning.conflict.action.1"), Some("旋转"), ButtonKind::Primary));
                    record("tuning.refresh", response.rect);
                    if response.clicked() {
                        self.base = None;
                        self.stage = Stage::Apply;
                    }
                }
                _ => {
                    let response = ui.add(design::button(copy.t("tuning.draft.action.1"), None, ButtonKind::Primary));
                    record("tuning.review", response.rect);
                    if response.clicked() {
                        self.stage = Stage::Apply;
                        self.adopt_speed = false;
                    }
                    let response = ui.add(design::button(copy.t("tuning.draft.action.2"), None, ButtonKind::Default));
                    record("tuning.compare", response.rect);
                    if response.clicked() {
                        self.stage = Stage::Compare;
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add(design::tool(copy.t("tuning.shared.button.4"), Some("节点"), false));
                record("tuning.workflow", response.rect);
                if response.clicked() {
                    intent = Some(TuningIntent::InspectWorkflow);
                }
            });
        });
        record_panel(ui, top, "tuning.parameters");
        intent
    }
}

/// 同条件对比表（.kvtable）：表头 10px 次要色，单元格内边距 8px 5px，行底 1px 分隔。
fn comparison(ui: &mut egui::Ui, copy: map_copy::Copy, view: View<'_>, value: Option<f64>) {
    let width = ui.available_width();
    let value = value.filter(|_| view.valid).unwrap_or(view.saved);
    let speed = |value: f64| format!("{} {}", number(value), copy.t("tuning.ui.unit"));
    let head = [copy.t("tuning.compare.label.1"), copy.t("tuning.compare.label.2"), copy.t("tuning.compare.label.3")];
    let rows = [
        [copy.t("tuning.compare.label.4").to_owned(), speed(view.saved), copy.t("tuning.compare.value.1").to_owned()],
        [copy.t("tuning.compare.label.5").to_owned(), speed(value), copy.t("tuning.compare.value.1").to_owned()],
    ];
    // 先量出全部文字，再分配表格区域，避免在绘制时继续借用界面。
    let heads: Vec<_> = head.iter().map(|text| line(ui, text, |value| RichText::new(value).size(10.).color(design::MUTED), width)).collect();
    let cells: Vec<Vec<_>> = rows.iter().map(|row| {
        row.iter().map(|text| line(ui, text, |value| RichText::new(value).size(13.).color(design::INK), width)).collect()
    }).collect();
    let first = [heads[0].size().x, cells[0][0].size().x, cells[1][0].size().x].into_iter().fold(0., f32::max);
    let second = [heads[1].size().x, cells[0][1].size().x, cells[1][1].size().x].into_iter().fold(0., f32::max);
    let columns = [first + 10., second + 10.];
    let total = 32. + 2. * 36.5;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, total), egui::Sense::hover());
    let painter = ui.painter().clone();
    let mut x = rect.left();
    for (index, galley) in heads.iter().enumerate() {
        let right = if index == 2 { rect.right() } else { x + columns[index] };
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(x + 5., rect.top() + 8.), galley.size()), galley);
        x = right;
    }
    painter.hline(rect.x_range(), rect.top() + 31.5, Stroke::new(1., design::LINE));
    for (row_index, row) in cells.iter().enumerate() {
        let top = rect.top() + 32. + row_index as f32 * 36.5;
        let mut x = rect.left();
        for (index, galley) in row.iter().enumerate() {
            let right = if index == 2 { rect.right() } else { x + columns[index] };
            paint_line(&painter, egui::Rect::from_min_size(egui::pos2(x + 5., top + 8.), galley.size()), galley);
            x = right;
        }
        if row_index == 0 {
            painter.hline(rect.x_range(), top + 36., Stroke::new(1., design::LINE));
        }
        record_index("tuning.table.row", row_index, egui::Rect::from_min_max(egui::pos2(rect.left(), top), egui::pos2(rect.right(), top + 36.5)));
    }
    record("tuning.table", rect);
}

/// 滑杆（input[type=range]）：4px 轨道、16px 滑块，强调色取主色；按步长取整。
fn slider(ui: &mut egui::Ui, min: f64, max: f64, value: &mut f64, enabled: bool, probe: &str) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 20.),
        if enabled { egui::Sense::click_and_drag() } else { egui::Sense::hover() },
    );
    let track = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8., rect.center().y - 2.),
        egui::pos2(rect.right() - 8., rect.center().y + 2.),
    );
    let fraction = ((*value - min) / (max - min)).clamp(0., 1.) as f32;
    let thumb = egui::pos2(track.left() + track.width() * fraction, track.center().y);
    let painter = ui.painter().clone();
    let accent = if enabled { design::BLUE } else { design::MUTED };
    painter.rect_filled(track, 2, egui::Color32::from_rgb(213, 217, 223));
    painter.rect_filled(egui::Rect::from_min_max(track.min, egui::pos2(thumb.x, track.bottom())), 2, accent);
    painter.circle_filled(thumb, 8., design::PAPER);
    painter.circle_stroke(thumb, 7.5, Stroke::new(1., egui::Color32::from_rgb(213, 217, 223)));
    if enabled && (response.dragged() || response.clicked()) {
        // 命中测试用的指针位置比真实指针晚一帧，拖动时读原始指针位置。
        if let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) {
            let ratio = ((pointer.x - track.left()) / track.width()).clamp(0., 1.) as f64;
            let raw = min + ratio * (max - min);
            *value = ((raw / STEP).round() * STEP).clamp(min, max);
        }
    }
    response.widget_info(|| egui::WidgetInfo::slider(enabled, fraction as f64, crate::tuning_panel::number(*value)));
    record(probe, rect);
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<TuningIntent>> = const { std::cell::RefCell::new(None) };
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

    const DOC: &str = "81100000-0000-4000-8000-0000000000e1";

    fn document(speed: f64, version: &str) -> serde_json::Value {
        serde_json::json!({"documentId":DOC,"versionId":version,"body":{"name":"Beacon Dock","moveSpeed":speed,"objects":[
            {"id":"81100000-0000-4000-8000-0000000000e2","name":"Gate Guard","kind":"character",
             "transform":{"translation":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1]},"character":{"height":1.8,"radius":0.4}},
            {"id":"81100000-0000-4000-8000-0000000000e3","name":"Upper Deck","kind":"checkpoint",
             "transform":{"translation":[0,2,0],"rotation":[0,0,0,1],"scale":[1,1,1]},"checkpoint":{"order":1},"trigger":{"size":[1,1,1]}}]}})
    }

    fn facts<'a>(document: &'a serde_json::Value, notice: Option<&'a str>) -> TuningFacts<'a> {
        TuningFacts { document: Some(document), revision: "r17", notice, playtest_available: false, writable: true, busy: false }
    }

    fn rect<'a>(probes: &'a [(String, egui::Rect)], name: &str) -> egui::Rect {
        probes.iter().rev().find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}；已有 {:?}", probes.iter().map(|(key, _)| key).collect::<Vec<_>>())).1
    }

    fn near(actual: f32, expected: f32, what: &str) {
        assert!((actual - expected).abs() < 0.6, "{what}: {actual} ≠ {expected}");
    }

    fn text<'a>(texts: &'a [(String, String)], name: &str) -> &'a str {
        texts.iter().rev().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("缺少文本探针 {name}"))
    }

    fn style(ctx: &egui::Context) {
        ctx.global_style_mut(|style| {
            for kind in [egui::TextStyle::Heading, egui::TextStyle::Body, egui::TextStyle::Button, egui::TextStyle::Small] {
                style.text_styles.insert(kind, egui::FontId::new(13., egui::FontFamily::Proportional));
            }
            style.spacing.item_spacing = egui::vec2(8., 8.);
        });
    }

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut TuningPanel, facts: TuningFacts<'_>, events: Vec<egui::Event>) {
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

    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut TuningPanel, facts: TuningFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        draw(ctx, size, panel, facts, Vec::new());
        take()
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧；意图在补帧之前读取。
    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut TuningPanel, facts: TuningFacts<'_>, target: egui::Pos2) {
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

    const SIZE: egui::Vec2 = egui::vec2(1440., 960.);

    #[test]
    fn draft_shows_saved_value_and_disables_play() {
        // 草稿状态：影响对象取第一个角色，检查点取第一个检查点；编辑器内试玩未接入时按钮禁用。
        let document = document(3.2, "v1");
        let mut panel = TuningPanel::default();
        let (probes, texts) = settle(&egui::Context::default(), SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.state"), "draft");
        assert_eq!(text(&texts, "tuning.parameters.title"), "Gate Guard / Parameters");
        assert_eq!(text(&texts, "tuning.change"), "3.2 → 3.2 m/s");
        assert_eq!(text(&texts, "tuning.play.enabled"), "false");
        // 禁用原因直接画在按钮正下方：文本与悬停提示一致，间距 6、字号 12。
        let reason = rect(&probes, "tuning.play.reason");
        near(reason.top() - rect(&probes, "tuning.play").bottom(), 6., "原因与按钮间距 6");
        assert_eq!(text(&texts, "tuning.play.reason"), map_copy::Copy::for_test(0).t("tuning.ui.play.unavailable"));
        assert_eq!(text(&texts, "tuning.play.reason.font"), "12", "禁用原因字号 12");
        assert_eq!(text(&texts, "tuning.error.shown"), "false");
        assert!(probes.iter().any(|(key, _)| key == "tuning.slider"), "有移动速度滑杆");
        assert!(probes.iter().any(|(key, _)| key == "tuning.number"), "有数字输入");
        assert!(probes.iter().all(|(key, _)| key != "tuning.table"), "默认不显示对比表");
        near(rect(&probes, "tuning.parameters").left() - rect(&probes, "tuning.playtest").right(), 14., "栏间");
        assert_eq!(INTENT.with_borrow(|slot| slot.clone()), None);
    }

    #[test]
    fn draft_edit_review_and_adopt() {
        let document = document(3.2, "v1");
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TuningPanel::default();
        panel.draft = Some("2.4".to_owned());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.change"), "3.2 → 2.4 m/s");
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.review").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.state"), "apply", "审阅采用进入差异审阅");
        assert_eq!(text(&texts, "tuning.adopt.enabled"), "false", "未勾选参数时不能采用");
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.adopt").center());
        assert_eq!(INTENT.with_borrow(|slot| slot.clone()), None);
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.adopt.check").center());
        let (_, texts) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.adopt.enabled"), "true");
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.adopt").center());
        assert_eq!(INTENT.with_borrow(|slot| slot.clone()), Some(TuningIntent::Adopt { document: DOC.to_owned(), value: 2.4 }));
    }

    #[test]
    fn invalid_values_show_the_range_error() {
        let document = document(3.2, "v1");
        for draft in ["abc", "20", ""] {
            let mut panel = TuningPanel::default();
            panel.draft = Some(draft.to_owned());
            let (_, texts) = settle(&egui::Context::default(), SIZE, &mut panel, facts(&document, None));
            assert_eq!(text(&texts, "tuning.error.shown"), "true", "{draft:?} 应提示范围");
            assert_eq!(text(&texts, "tuning.play.enabled"), "false");
            assert_eq!(text(&texts, "tuning.change"), "3.2 → 3.2 m/s", "无效输入不进入变更");
        }
    }

    #[test]
    fn conflict_keeps_the_draft_until_refreshed() {
        // 草稿建立后保存值变了：进入冲突，保留试改值；刷新差异后以当前保存值重建基准。
        let old = document(3.2, "v1");
        let new = document(3.0, "v1");
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TuningPanel::default();
        panel.draft = Some("2.4".to_owned());
        settle(&ctx, SIZE, &mut panel, facts(&old, None));
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(&new, None));
        assert_eq!(text(&texts, "tuning.state"), "conflict");
        assert_eq!(text(&texts, "tuning.change"), "3.2 → 2.4 m/s", "冲突时仍显示草稿建立时的基准");
        assert!(probes.iter().any(|(key, _)| key == "tuning.refresh"));
        click(&ctx, SIZE, &mut panel, facts(&new, None), rect(&probes, "tuning.refresh").center());
        let (_, texts) = settle(&ctx, SIZE, &mut panel, facts(&new, None));
        assert_eq!(text(&texts, "tuning.state"), "apply");
        assert_eq!(text(&texts, "tuning.change"), "3.0 → 2.4 m/s");
    }

    #[test]
    fn leave_offers_keep_or_discard() {
        let document = document(3.2, "v1");
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TuningPanel::default();
        panel.draft = Some("2.4".to_owned());
        let (probes, _) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.leave").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.state"), "leave");
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.discard").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.state"), "draft");
        assert_eq!(text(&texts, "tuning.change"), "3.2 → 3.2 m/s", "放弃草稿后回到原值");
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.leave").center());
        let (probes, _) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.keep").center());
        assert_eq!(INTENT.with_borrow(|slot| slot.clone()), Some(TuningIntent::Leave));
    }

    #[test]
    fn compare_table_and_narrow_layout() {
        let document = document(3.2, "v1");
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TuningPanel::default();
        panel.draft = Some("2.4".to_owned());
        let (probes, _) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        click(&ctx, SIZE, &mut panel, facts(&document, None), rect(&probes, "tuning.compare").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(&document, None));
        assert_eq!(text(&texts, "tuning.state"), "compare");
        near(rect(&probes, "tuning.table").height(), 32. + 73., "对比表三行高");
        assert_eq!(INTENT.with_borrow(|slot| slot.clone()), None);
        let mut panel = TuningPanel::default();
        let (probes, _) = settle(&ctx, egui::vec2(390., 844.), &mut panel, facts(&document, None));
        let playtest = rect(&probes, "tuning.playtest");
        let parameters = rect(&probes, "tuning.parameters");
        near(playtest.width(), 390., "试玩面板整行宽");
        assert!(parameters.top() >= playtest.bottom() + 11., "参数面板排在试玩之后");
    }

    #[test]
    fn scene_without_parameter_shows_a_note() {
        let empty = serde_json::json!({"documentId":DOC,"versionId":"v1","body":{"name":"Empty","moveSpeed":null,"objects":[]}});
        let mut panel = TuningPanel::default();
        let (probes, texts) = settle(&egui::Context::default(), SIZE, &mut panel, facts(&empty, None));
        assert_eq!(text(&texts, "tuning.state"), "none");
        assert!(probes.iter().all(|(key, _)| key != "tuning.slider" && key != "tuning.play"), "没有可调参数时不画控件");
        // 画出状态画板的分支登记画板标题键。
        assert_eq!(crate::shell::take_board_page(), Some("states.tuning-empty.page"));
    }
}
    #[test]
    fn number_parse_and_conflict_helpers_use_design_precision() {
        // 试玩数值固定显示一位小数；保存值带第二位精度时保留两位。
        assert_eq!(number(3.), "3.0");
        assert_eq!(number(3.2), "3.2");
        assert_eq!(number(3.24), "3.24");

        // 空串无效；U+2212 负号可输入；非数字和非有限值都被拒绝。
        assert_eq!(parse(""), None);
        assert_eq!(parse("−2.4"), Some(-2.4));
        assert_eq!(parse("abc"), None);
        assert_eq!(parse("inf"), None);
        assert_eq!(parse("NaN"), None);

        // 三个冲突码与 scene 面板保持同一判定。
        assert!(conflict_code(Some("pre VERSION_MISMATCH post")));
        assert!(conflict_code(Some("pre REVISION_CONFLICT post")));
        assert!(conflict_code(Some("pre PROPOSAL_EXPIRED post")));
        assert!(!conflict_code(Some("OTHER_ERROR")));
        assert!(!conflict_code(None));
    }

