//! 工作流画板：所选场景对象的规则节点、引用信息与节点类别说明。
//! 节点取自场景文档里对象的真实组件字段；没有选中对象时显示空态，不展示示例节点。
use crate::{
    design::{self, Tone},
    map_copy, scene_panel::objects, shell::{line, paint_line},
    state_panel::{self, Content, Picked, Status},
};
use eframe::egui::{self, RichText, Stroke};

const FLOW_FILL: egui::Color32 = egui::Color32::from_rgb(246, 249, 254);
const FLOW_DOT: egui::Color32 = egui::Color32::from_rgb(198, 214, 235);
const NODE_BORDER: egui::Color32 = egui::Color32::from_rgb(139, 169, 215);
const NODE_LINK: egui::Color32 = egui::Color32::from_rgb(94, 139, 209);
const SELECTED: egui::Color32 = egui::Color32::from_rgb(36, 107, 238);

/// 规则节点的来源字段；数组顺序即画板从左到右的顺序。
const PARTS: [(&str, &str, &str); 7] = [
    ("trigger", "workflow.ui.node.trigger", "workflow.ui.node.trigger.sub"),
    ("key", "workflow.ui.node.key", "workflow.ui.node.key.sub"),
    ("door", "workflow.ui.node.door", "workflow.ui.node.door.sub"),
    ("checkpoint", "workflow.ui.node.checkpoint", "workflow.ui.node.checkpoint.sub"),
    ("collider", "workflow.ui.node.collider", "workflow.ui.node.collider.sub"),
    ("character", "workflow.ui.node.character", "workflow.ui.node.character.sub"),
    ("model", "workflow.ui.node.model", "workflow.ui.node.model.sub"),
];

#[derive(Default)]
pub(crate) struct WorkflowPanel {
    node: usize,
    /// 上次绘制时选中对象的身份；对象变化时回到第一个节点。
    identity: Option<String>,
    categories_open: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkflowFacts<'a> {
    /// kind 为 scene3d 的文档；尚未加载时为 None。
    pub document: Option<&'a serde_json::Value>,
    /// 场景页当前选中的对象 id。
    pub object: Option<&'a str>,
    /// 已保存版本号的显示文本，例如 r3。
    pub revision: &'a str,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkflowIntent {
    /// 回到场景页并保持同一对象的选中。
    LocateObject,
    /// 去试玩与复验页查看失败步骤。
    SeeFailedStep,
    /// 没有选中对象时回场景页选择。
    BackToScene,
}


impl WorkflowPanel {
    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: WorkflowFacts<'_>) -> Option<WorkflowIntent> {
        let objects = objects(facts.document);
        let object = facts.object.and_then(|id| objects.iter().find(|object| object["id"] == id));
        let parts: Vec<&(&str, &str, &str)> = object
            .map(|object| PARTS.iter().filter(|(field, _, _)| object.get(*field).is_some()).collect())
            .unwrap_or_default();
        let identity = object.map(|object| format!("{}@{}", object["id"].as_str().unwrap_or(""), facts.revision));
        if self.identity != identity {
            self.identity = identity;
            self.node = 0;
        }
        if self.node >= parts.len() {
            self.node = 0;
        }
        // 没有选中对象：按状态补稿说明当前不显示示例节点，采用节点修改不可用。
        if object.is_none() {
            let content = Content {
                heading: copy.t("states.shared.content"), icon: "节点", title: copy.t("workflow.ui.empty").to_owned(),
                note: None, footnote: None, dark: false,
                action: (copy.t("states.workflow-empty.action"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn),
                rows: Vec::new(), button: (copy.t("states.workflow-empty.button"), false), notes: Vec::new(),
            };
            crate::shell::set_board_page("states.workflow-empty.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(WorkflowIntent::BackToScene),
                _ => None,
            };
        }
        let mut intent = None;
        let width = ui.available_width();
        if width >= 525. {
            // 原稿 .split：左 1.35 份、右 0.9 份且不窄于 240px，栏间 14，顶端对齐。
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            let areas = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui
                    .allocate_ui_with_layout(
                        egui::vec2(left, ui.available_height()),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| intent = self.rules(ui, copy, object, &parts, facts),
                    )
                    .response
                    .rect;
                let right_area = ui
                    .allocate_ui_with_layout(
                        egui::vec2(right, ui.available_height()),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| self.detail(ui, copy, object, parts.get(self.node).copied(), facts),
                    )
                    .response
                    .rect;
                (left_area, right_area)
            })
            .inner;
            record("workflow.left", areas.0);
            record("workflow.right", areas.1);
        } else {
            // 525px 以下两栏合并为单栏，详情排在规则之后。
            intent = self.rules(ui, copy, object, &parts, facts);
            ui.add_space(12.);
            self.detail(ui, copy, object, parts.get(self.node).copied(), facts);
        }
        intent
    }
    /// 左栏规则面板：标题与可编辑标签、节点流程、定位对象与查看失败步骤的入口。
    fn rules(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        object: Option<&serde_json::Value>,
        parts: &[&(&str, &str, &str)],
        facts: WorkflowFacts<'_>,
    ) -> Option<WorkflowIntent> {
        let mut intent = None;
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            let name = object.map(|object| object["name"].as_str().unwrap_or("")).unwrap_or("");
            let title = if object.is_some() {
                copy.t("workflow.ui.rules").replace("{0}", name)
            } else {
                copy.t("workflow.state.node").to_owned()
            };
            head(ui, &title, |ui| {
                if facts.writable {
                    design::pill(ui, copy.t("workflow.node.pill.1"), Tone::Info);
                }
            });
            ui.spacing_mut().item_spacing.y = 12.;
            let mut chosen = None;
            flow(ui, copy, object, parts, self.node, &mut chosen);
            if let Some(index) = chosen {
                self.node = index;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let locate = design::button(copy.t("workflow.node.button.2"), Some("立方体"), design::ButtonKind::Default);
                let response = ui.add(locate);
                record("workflow.locate", response.rect);
                if response.clicked() {
                    intent = Some(WorkflowIntent::LocateObject);
                }
                let failed = design::button(copy.t("workflow.node.button.3"), Some("历史"), design::ButtonKind::Default);
                if ui.add(failed).clicked() {
                    intent = Some(WorkflowIntent::SeeFailedStep);
                }
            });
        });
        record_panel(ui, top, "workflow.rules");
        intent
    }

    /// 右栏详情：节点标题、引用信息与可展开的节点类别说明；没有节点时只显示空态说明。
    fn detail(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        object: Option<&serde_json::Value>,
        part: Option<&(&str, &str, &str)>,
        facts: WorkflowFacts<'_>,
    ) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            let title = part
                .map(|(_, label, _)| copy.t(*label).to_owned())
                .unwrap_or_else(|| copy.t("workflow.state.node").to_owned());
            head(ui, &title, |_ui| {});
            record_text("workflow.detail.title", &title);
            ui.spacing_mut().item_spacing.y = 12.;
            match (object, part) {
                (Some(object), Some((_, _, sub))) => {
                    let name = object["name"].as_str().unwrap_or("");
                    let id = object["id"].as_str().unwrap_or("");
                    let reference = format!("{name} / {id}");
                    entries(ui, &[
                        (copy.t("workflow.node.label.2"), reference.as_str()),
                        (copy.t("workflow.node.label.3"), copy.t(*sub)),
                        (copy.t("workflow.node.label.4"), copy.t("workflow.node.value.2")),
                        (copy.t("workflow.node.label.5"), facts.revision),
                    ]);
                }
                _ => {
                    ui.label(RichText::new(copy.t("workflow.ui.empty")).size(12.).color(design::MUTED));
                }
            }
            ui.add_space(4.);
            access(ui, copy.t("workflow.node.label.6"), copy.t("workflow.node.note.1"), &mut self.categories_open);
        });
        record_panel(ui, top, "workflow.detail");
    }
}

#[cfg(test)]
fn record_panel(ui: &egui::Ui, top: egui::Pos2, name: &str) {
    let bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
    record(name, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), top.y), egui::pos2(ui.max_rect().right(), bottom)));
}

#[cfg(not(test))]
fn record_panel(_ui: &egui::Ui, _top: egui::Pos2, _name: &str) {}

/// 面板头（.panelhead）：16px 标题在左，右侧内容靠右，顶端对齐，下方留 10px。
pub(crate) fn head<R>(ui: &mut egui::Ui, title: &str, side: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.available_width();
    let galley = line(ui, title, |value| RichText::new(value).size(16.).strong().color(design::INK), (width - 110.).max(1.));
    let height = galley.size().y.max(22.);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    paint_line(ui.painter(), egui::Rect::from_min_size(rect.min, galley.size()), &galley);
    let side_rect = egui::Rect::from_min_max(egui::pos2(rect.left() + galley.size().x + 10., rect.top()), rect.max);
    let mut tail = ui.new_child(
        egui::UiBuilder::new().max_rect(side_rect).layout(egui::Layout::right_to_left(egui::Align::Min)),
    );
    let value = tail
        .with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.set_width(side_rect.width());
            side(ui)
        })
        .inner;
    ui.add_space(10.);
    value
}

/// 规则流程（.flow）：固定三列、列间 14、内边距上下 22 左右 12、点阵底、最小高 210；
/// 节点最小高 63，节点之间画 15px 的连接线。返回被点击的节点序号。
fn flow(
    ui: &mut egui::Ui,
    copy: map_copy::Copy,
    object: Option<&serde_json::Value>,
    parts: &[&(&str, &str, &str)],
    selected: usize,
    chosen: &mut Option<usize>,
) {
    let width = ui.available_width();
    let rows = parts.len().div_ceil(3).max(1);
    let block = rows as f32 * 63. + (rows - 1) as f32 * 14.;
    let height = (44. + block).max(210.);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    record("workflow.flow", rect);
    let painter = ui.painter();
    painter.rect_filled(rect, 10, FLOW_FILL);
    // 点阵：每 16px 一格，格中心一个半径 1px 的点。
    let dots = rect.shrink(1.);
    let mut y = dots.top() + 8.;
    while y < dots.bottom() {
        let mut x = dots.left() + 8.;
        while x < dots.right() {
            painter.circle_filled(egui::pos2(x, y), 1., FLOW_DOT);
            x += 16.;
        }
        y += 16.;
    }
    painter.rect_stroke(rect, 10, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
    if object.is_none() {
        // 空态：没有选中对象时不画示例节点。
        let note = line(ui, copy.t("workflow.ui.empty"), |value| RichText::new(value).size(13.).color(design::MUTED), rect.width() - 40.);
        paint_line(painter, egui::Rect::from_center_size(rect.center(), note.size()), &note);
        return;
    }
    let inner = rect.shrink2(egui::vec2(13., 23.));
    let cell = (inner.width() - 28.) / 3.;
    let top = inner.center().y - block / 2.;
    for (index, part) in parts.iter().enumerate() {
        let (_, label, sub) = *part;
        let column = index % 3;
        let node = egui::Rect::from_min_size(
            egui::pos2(inner.left() + column as f32 * (cell + 14.), top + (index / 3) as f32 * 77.),
            egui::vec2(cell, 63.),
        );
        let pressed = index == selected;
        record_index("workflow.node", index, node);
        if pressed {
            // outline 2px、偏移 2px：描边占边框外 2–4px。
            painter.rect_stroke(node.expand(3.), 10, Stroke::new(2., SELECTED), egui::StrokeKind::Inside);
        }
        painter.rect_filled(node, 8, design::PAPER);
        painter.rect_stroke(node, 8, Stroke::new(1., NODE_BORDER), egui::StrokeKind::Inside);
        let text_left = node.left() + 9.;
        let text_width = node.width() - 18.;
        let title = line(ui, copy.t(label), |value| RichText::new(value).size(13.).strong().color(design::INK), text_width);
        paint_line(painter, egui::Rect::from_min_size(egui::pos2(text_left, node.top() + 8.), title.size()), &title);
        let detail = line(ui, copy.t(sub), |value| RichText::new(value).size(13.).color(design::MUTED), text_width);
        paint_line(painter, egui::Rect::from_min_size(egui::pos2(text_left, node.top() + 27.5), detail.size()), &detail);
        if index + 1 < parts.len() && column < 2 {
            painter.hline(node.right()..=node.right() + 15., node.center().y, Stroke::new(2., NODE_LINK));
        }
        let response = ui.interact(node, ui.scope_id().with(("workflow.node", index)), egui::Sense::click());
        let name = copy.t(label);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, pressed, name));
        if response.clicked() {
            *chosen = Some(index);
        }
        if response.has_focus() {
            painter.rect_stroke(node.expand(3.), 10, Stroke::new(2., SELECTED), egui::StrokeKind::Inside);
        }
    }
}

/// 键值表（.kv）：标签列不窄于 80px，列间 12，行间 6；标签 11px 次要色，值 13px，两列底端对齐。
pub(crate) fn entries(ui: &mut egui::Ui, rows: &[(&str, &str)]) {
    let width = ui.available_width();
    let label_style = |value: &str| RichText::new(value).size(11.).color(design::MUTED);
    let value_style = |value: &str| RichText::new(value).size(13.).color(design::INK);
    let labels: Vec<_> = rows.iter().map(|(label, _)| line(ui, label, label_style, width)).collect();
    let column = labels.iter().map(|galley| galley.size().x).fold(80., f32::max);
    let values: Vec<_> = rows
        .iter()
        .map(|(_, value)| {
            let widget: egui::WidgetText = value_style(value).into();
            widget.into_galley(ui, Some(egui::TextWrapMode::Wrap), (width - column - 12.).max(1.), egui::TextStyle::Body)
        })
        .collect();
    let total: f32 = rows
        .iter()
        .enumerate()
        .map(|(index, _)| labels[index].size().y.max(values[index].size().y))
        .sum::<f32>()
        + 6. * rows.len().saturating_sub(1) as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, total), egui::Sense::hover());
    let painter = ui.painter();
    let mut top = rect.top();
    for index in 0..rows.len() {
        let bottom = top + labels[index].size().y.max(values[index].size().y);
        let label_rect = egui::Rect::from_min_max(egui::pos2(rect.left(), bottom - labels[index].size().y), egui::pos2(rect.left() + column, bottom));
        paint_line(painter, label_rect, &labels[index]);
        let value_rect = egui::Rect::from_min_max(egui::pos2(rect.left() + column + 12., bottom - values[index].size().y), egui::pos2(rect.right(), bottom));
        paint_line(painter, value_rect, &values[index]);
        record_index("workflow.entry", index, egui::Rect::from_min_max(egui::pos2(rect.left(), top), egui::pos2(rect.right(), bottom)));
        top = bottom + 6.;
    }
}

/// 折叠说明（details / summary）：标题行可点击，展开后在下方显示 12px 说明。
pub(crate) fn access(ui: &mut egui::Ui, title: &str, body: &str, open: &mut bool) {
    let width = ui.available_width();
    let galley = line(ui, title, |value| RichText::new(value).size(13.).color(design::INK), width - 20.);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 19.5), egui::Sense::click());
    let painter = ui.painter().clone();
    // 折叠标记：收起时向右、展开时向下的小三角。
    let center = egui::pos2(rect.left() + 5., rect.center().y);
    let points = if *open {
        vec![center - egui::vec2(5., 3.), center + egui::vec2(5., -3.), center + egui::vec2(0., 4.)]
    } else {
        vec![center - egui::vec2(3., 5.), center + egui::vec2(4., 0.), center + egui::vec2(-3., 5.)]
    };
    painter.add(egui::Shape::convex_polygon(points, design::MUTED, Stroke::NONE));
    paint_line(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 13., rect.top()), galley.size()), &galley);
    record("workflow.access", rect);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *open, title));
    if response.clicked() {
        *open = !*open;
    }
    if *open {
        // .section-note：上边距 3px，12px 次要色，最大宽度 65ch。
        ui.add_space(3.);
        let widget: egui::WidgetText = RichText::new(body).size(12.).color(design::MUTED).into();
        let note = widget.into_galley(ui, Some(egui::TextWrapMode::Wrap), width.min(470.), egui::TextStyle::Body);
        let (area, _) = ui.allocate_exact_size(egui::vec2(width, note.size().y), egui::Sense::hover());
        painter.galley(area.min, note, egui::Color32::PLACEHOLDER);
        record("workflow.access.note", area);
    }
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<WorkflowIntent>> = const { std::cell::RefCell::new(None) };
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

#[cfg(not(test))]
fn record(_name: &str, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_index(_name: &str, _index: usize, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_text(_name: &str, _value: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    const DOOR: &str = "81100000-0000-4000-8000-0000000000d2";
    const KEY: &str = "81100000-0000-4000-8000-0000000000d3";

    fn document() -> serde_json::Value {
        serde_json::json!({"documentId":"81100000-0000-4000-8000-0000000000d1","versionId":"v1","body":{"objects":[
            {"id":DOOR,"name":"Signal Gate","kind":"door","parent":null,
             "transform":{"translation":[1.,2.,3.],"rotation":[0,0,0,1],"scale":[1,1,1]},
             "door":{"keyId":KEY},"collider":{"shape":"box","size":[2.,3.,0.5]}},
            {"id":KEY,"name":"Brass Key","kind":"key","parent":null,
             "transform":{"translation":[4.,1.,5.],"rotation":[0,0,0,1],"scale":[1,1,1]},
             "key":{"keyId":KEY},"trigger":{"size":[1.,1.,1.]}}]}})
    }

    fn rect<'a>(probes: &'a [(String, egui::Rect)], name: &str) -> egui::Rect {
        probes.iter().rev().find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}；已有 {:?}", probes.iter().map(|(key, _)| key).collect::<Vec<_>>())).1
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

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut WorkflowPanel, document: Option<&serde_json::Value>, object: Option<&str>, events: Vec<egui::Event>) {
        ctx.run_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        }, |ctx| ctx.root_ui(|ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(design::CANVAS))
                .show(ui, |ui| {
                    let facts = WorkflowFacts { document, object, revision: "r3", writable: true };
                    INTENT.with_borrow_mut(|slot| *slot = panel.show(ui, map_copy::Copy::for_test(0), facts));
                });
        })).drop_without_applying_deltas();
    }

    fn render(size: egui::Vec2, panel: &mut WorkflowPanel, document: Option<&serde_json::Value>, object: Option<&str>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        let ctx = egui::Context::default();
        style(&ctx);
        draw(&ctx, size, panel, document, object, Vec::new());
        take()
    }

    fn take() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        (PROBES.with_borrow_mut(std::mem::take), TEXTS.with_borrow_mut(std::mem::take))
    }

    #[test]
    fn door_lists_door_then_collider() {
        // 1440×960：流程区最小高 210，节点高 63、列间 14；两栏比例 1.35 : 0.9，栏间 14，顶端对齐。
        let document = document();
        let mut panel = WorkflowPanel::default();
        let (probes, texts) = render(egui::vec2(1440., 960.), &mut panel, Some(&document), Some(DOOR));
        let flow = rect(&probes, "workflow.flow");
        let first = rect(&probes, "workflow.node.0");
        let second = rect(&probes, "workflow.node.1");
        near(flow.height(), 210., "流程最小高");
        near(first.height(), 63., "节点高");
        near(second.left() - first.right(), 14., "节点列间");
        near(first.width(), second.width(), "节点等宽");
        assert!(!probes.iter().any(|(key, _)| key == "workflow.node.2"), "门对象只有门与碰撞体两个节点");
        let left = rect(&probes, "workflow.left");
        let right = rect(&probes, "workflow.right");
        near(right.left() - left.right(), 14., "栏间");
        near(left.top(), right.top(), "两栏顶端对齐");
        assert!(right.width() >= 240. - 0.6, "右栏不窄于 240");
        near(left.width() / right.width(), 1.35 / 0.9, "左右比例");
        assert_eq!(texts.iter().find(|(key, _)| key == "workflow.detail.title").map(|(_, value)| value.as_str()), Some("Door"));
        let rows = ["workflow.entry.0", "workflow.entry.1", "workflow.entry.2", "workflow.entry.3"].map(|name| rect(&probes, name));
        near(rows[1].top() - rows[0].bottom(), 6., "键值表行间");
        assert!(probes.iter().any(|(key, _)| key == "workflow.access"), "有节点类别折叠说明");
        assert!(!probes.iter().any(|(key, _)| key == "workflow.access.note"), "折叠说明默认收起");
    }

    #[test]
    fn empty_state_has_no_example_nodes() {
        // 没有选中对象：按状态补稿说明，不画示例节点；左栏入口回场景页选择对象。
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = WorkflowPanel::default();
        let (probes, _) = render(egui::vec2(1440., 960.), &mut panel, Some(&document()), None);
        assert!(probes.iter().all(|(key, _)| !key.starts_with("workflow.node.")), "没有选中对象时不画节点");
        let (state, state_texts) = state_panel::take_probes();
        let enabled = state_texts.iter().rev().find(|(key, _)| key == "state.button.enabled").map(|(_, value)| value.as_str());
        assert_eq!(enabled, Some("false"), "采用节点修改不可用");
        let size = egui::vec2(1440., 960.);
        let target = rect(&state, "state.action").center();
        // 空态点击不带选中对象，按悬停、按下、松开各画一帧。
        draw(&ctx, size, &mut panel, Some(&document()), None, vec![egui::Event::PointerMoved(target)]);
        draw(&ctx, size, &mut panel, Some(&document()), None, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        draw(&ctx, size, &mut panel, Some(&document()), None, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(WorkflowIntent::BackToScene));
    }

    #[test]
    fn phone_stacks_detail_below_rules() {
        let document = document();
        let mut panel = WorkflowPanel::default();
        let (probes, _) = render(egui::vec2(390., 844.), &mut panel, Some(&document), Some(KEY));
        let rules = rect(&probes, "workflow.rules");
        let detail = rect(&probes, "workflow.detail");
        near(rules.width(), 390., "规则面板整行宽");
        assert!(detail.top() >= rules.bottom() + 11., "详情排在规则之后");
        near(detail.width(), 390., "详情面板整行宽");
        let first = rect(&probes, "workflow.node.0");
        assert!(first.width() > 60., "窄屏下节点仍有可读宽度");
    }

    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut WorkflowPanel, target: egui::Pos2) {
        draw(ctx, size, panel, Some(&document()), Some(DOOR), vec![
            egui::Event::PointerMoved(target),
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        take();
        draw(ctx, size, panel, Some(&document()), Some(DOOR), vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
    }

    #[test]
    fn clicking_a_node_switches_detail() {
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = WorkflowPanel::default();
        draw(&ctx, size, &mut panel, Some(&document()), Some(DOOR), Vec::new());
        let (probes, _) = take();
        let target = rect(&probes, "workflow.node.1").center();
        click(&ctx, size, &mut panel, target);
        let (_, texts) = take();
        assert_eq!(texts.iter().rev().find(|(key, _)| key == "workflow.detail.title").map(|(_, value)| value.as_str()), Some("Collider"));
        assert_eq!(INTENT.with_borrow(|slot| *slot), None);
    }

    #[test]
    fn locate_button_keeps_object_and_opens_scene() {
        let ctx = egui::Context::default();
        style(&ctx);
        let size = egui::vec2(1440., 960.);
        let mut panel = WorkflowPanel::default();
        draw(&ctx, size, &mut panel, Some(&document()), Some(DOOR), Vec::new());
        let (probes, _) = take();
        click(&ctx, size, &mut panel, rect(&probes, "workflow.locate").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(WorkflowIntent::LocateObject));
    }
}
    #[test]
    fn objects_returns_empty_or_document_array_slice() {
        // 文档缺失时视口没有可遍历对象。
        assert!(objects(None).is_empty());

        // body 缺 objects 字段时同样没有对象。
        let no_objects = serde_json::json!({"body":{"name":"Beacon Dock"}});
        assert!(objects(Some(&no_objects)).is_empty());

        // objects 字段类型不是数组时不产生对象。
        let not_array = serde_json::json!({"body":{"objects":"bad"}});
        assert!(objects(Some(&not_array)).is_empty());

        // 正常文档返回完整数组切片，顺序保持源文档顺序。
        let document = serde_json::json!({"body":{"objects":[{"id":"a"},{"id":"b"}]}});
        assert_eq!(objects(Some(&document)), [serde_json::json!({"id":"a"}), serde_json::json!({"id":"b"})]);
    }

