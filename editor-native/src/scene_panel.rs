//! 设计稿 `authoring-3d-ui-20261206-draft.1` 的「3D 场景」画板：场景树、视口与对象属性。
//! 尺寸取自样式表 .scene、.tree、.tree-search、.viewpanel、.viewtop、.viewport、.axis-fields 与 .rule。
//! 对象数据来自 Core 的 scene3d 文档；一次完成的数值编辑就是一笔可撤销的提交。
use crate::{
    design::{self, ButtonKind, Tone},
    icons,
    map_copy,
    shell::{line, paint_line},
    state_panel::{self, Content, Picked, Status},
};
use eframe::egui::{self, Color32, RichText, Stroke};

const PANEL: Color32 = Color32::from_rgb(249, 251, 255);
const VIEW_BORDER: Color32 = Color32::from_rgb(185, 204, 226);
const VIEW_DECK: Color32 = Color32::from_rgb(22, 40, 56);
const VIEWPORT: Color32 = Color32::from_rgb(26, 48, 70);
const VIEW_INK: Color32 = Color32::from_rgb(66, 90, 119);
const TREE_INK: Color32 = Color32::from_rgb(51, 82, 115);
const TREE_CURRENT: Color32 = Color32::from_rgb(24, 79, 175);
const SOFT_SELECTED: Color32 = Color32::from_rgb(233, 241, 255);
const SEARCH_BORDER: Color32 = Color32::from_rgb(217, 227, 238);
const INPUT_BORDER: Color32 = Color32::from_rgb(212, 224, 238);
const TOOL_PRESSED_BORDER: Color32 = Color32::from_rgb(183, 205, 247);
const TOOL_INK: Color32 = Color32::from_rgb(83, 105, 129);
const TOOL_PRESSED_INK: Color32 = Color32::from_rgb(24, 79, 174);
const PLACEHOLDER: Color32 = Color32::from_rgb(209, 227, 251);
const PLACEHOLDER_SOFT: Color32 = Color32::from_rgb(177, 197, 225);
const PLACEHOLDER_STRONG: Color32 = Color32::from_rgb(237, 245, 255);
const TAG_FILL: Color32 = Color32::from_rgb(18, 35, 61);
const TAG_INK: Color32 = Color32::from_rgb(243, 247, 255);
const KEY_FILL: Color32 = Color32::from_rgb(20, 40, 64);
const KEY_INK: Color32 = Color32::from_rgb(229, 238, 249);
const FOOT_LINE: Color32 = Color32::from_rgb(213, 226, 241);
const AXIS: [Color32; 3] = [
    Color32::from_rgb(173, 54, 80),
    Color32::from_rgb(22, 110, 80),
    Color32::from_rgb(37, 93, 180),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tool {
    #[default]
    Move,
    Rotate,
    Scale,
}

/// 提案、不支持与恢复三个状态由视口组件和创作提案的回执触发；这些来源接入前保留定义。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SceneState {
    #[default]
    Edit,
    Proposal,
    Loading,
    Component,
    Unsupported,
    Conflict,
    Recover,
}

impl SceneState {
    fn id(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Proposal => "proposal",
            Self::Loading => "loading",
            Self::Component => "component",
            Self::Unsupported => "unsupported",
            Self::Conflict => "conflict",
            Self::Recover => "recover",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SceneIntent {
    /// 一次完成的编辑：Core 的 set_field 操作列表。
    Write { document: String, operations: Vec<serde_json::Value> },
    /// 冲突后重新读取；草稿保留。
    Retry,
    /// 查看与当前平台匹配的已核验组件。
    ViewComponents,
    /// 视口断开后重建。
    Reconnect,
    /// 去模型与资源页导入。
    ImportModel,
    /// 正在打开时返回工程列表。
    Leave,
    /// 定位所选对象的工作流。
    FindWorkflow,
    /// 场景里没有对象时去资源页查看工程资源。
    ViewResources,
    /// 采用或保留布局提案。
    AdoptLayout,
    KeepDraft,
}

#[derive(Clone, Copy)]
pub(crate) struct SceneFacts<'a> {
    /// kind 为 scene3d 的文档（document.read 的 data）；尚未加载时为 None。
    pub document: Option<&'a serde_json::Value>,
    /// 最近一次写入的错误码文本。
    pub notice: Option<&'a str>,
    pub busy: bool,
    pub writable: bool,
    /// 原生 3D 视口是否可用；设备未能启用时为 false，场景树和属性编辑照常可用。
    pub viewport_available: bool,
    /// 本帧可显示的离屏渲染纹理；设备可用但首帧尚未渲染时为 None。
    pub viewport_image: Option<crate::viewport::ViewportImage>,
    /// 设备未能启用原生视口的原因（「查看设备原因」显示）。
    pub device_reason: Option<&'a str>,
    /// 右上角三轴示意的世界轴方向；设备可用时随轨道相机旋转，没有时按固定示意画。
    pub axis_gizmo: Option<crate::viewport::AxisGizmo>,
}

/// 场景页在一帧里交给原生视口的输入：点击拾取、按下与拖动、旋转、平移和缩放。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ViewportInput {
    /// 视口内完成的点击（没有拖动）。
    pub click: Option<egui::Pos2>,
    /// 主键按下的位置：先试命中平移手柄，未命中则这次拖动用于旋转。
    pub press: Option<egui::Pos2>,
    /// 当前指针位置（按下、拖动或悬停时）。
    pub pointer: Option<egui::Pos2>,
    /// 主键拖动结束。
    pub released: bool,
    /// 取消（Esc）。
    pub cancel: bool,
    /// 右键拖动的增量，用于旋转。
    pub orbit: egui::Vec2,
    /// 主键拖动的增量。
    pub drag: egui::Vec2,
    pub pan: egui::Vec2,
    /// 滚轮或双指缩放量，正值拉近。
    pub zoom: f32,
    /// 当前按触控输入处理（触控命中区不小于 44 × 44）。
    pub touch: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Draft {
    identity: String,
    name: String,
    position: [String; 3],
    rotation: [String; 3],
    scale: [String; 3],
}

/// 三组可编辑的变换字段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Position,
    Rotation,
    Scale,
}

#[derive(Default)]
pub(crate) struct ScenePanel {
    state: SceneState,
    tool: Tool,
    world_axis: bool,
    perspective: bool,
    search: String,
    selected: Option<String>,
    draft: Option<Draft>,
    /// 本帧视口矩形、每点像素和收集到的输入，由视口模块取走。
    viewport_input: Option<(egui::Rect, f32, ViewportInput)>,
    /// 「查看设备原因」展开后的原因文本。
    device_details: bool,
    /// 设备不可用画板里，「查看对象属性」展开后的完整属性字段。
    device_properties: bool,
}

// 画板补充文案（横幅标题、旋转与缩放标题、空态）已登记进 Copy 的查找链。
fn extra(copy: map_copy::Copy, key: &str) -> &'static str {
    copy.t(key)
}

pub(crate) fn objects(document: Option<&serde_json::Value>) -> &[serde_json::Value] {
    document
        .and_then(|document| document.pointer("/body/objects"))
        .and_then(|value| value.as_array())
        .map_or(&[], Vec::as_slice)
}

fn axis(value: Option<&serde_json::Value>, index: usize) -> f64 {
    value.and_then(|value| value.get(index)).and_then(|item| item.as_f64()).unwrap_or(0.)
}

fn format_number(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn parse(text: &str) -> Option<f64> {
    let trimmed = text.trim().replace('−', "-");
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// 欧拉角（度，按 X、Y、Z 依次施加）与四元数（xyzw，w 非负）互转。
fn euler_to_quaternion(degrees: [f64; 3]) -> [f64; 4] {
    let [x, y, z] = degrees.map(|value| value.to_radians() * 0.5);
    let (sx, cx) = (x.sin(), x.cos());
    let (sy, cy) = (y.sin(), y.cos());
    let (sz, cz) = (z.sin(), z.cos());
    // q = qz · qy · qx，按 (x, y, z, w) 返回。
    let value = [
        cz * cy * sx - sz * sy * cx,
        cz * sy * cx + sz * cy * sx,
        sz * cy * cx - cz * sy * sx,
        cz * cy * cx + sz * sy * sx,
    ];
    if value[3] < 0. { [-value[0], -value[1], -value[2], -value[3]] } else { value }
}

fn quaternion_to_euler(quaternion: [f64; 4]) -> [f64; 3] {
    let [x, y, z, w] = quaternion;
    let [x, y, z, w] = if w < 0. { [-x, -y, -z, -w] } else { [x, y, z, w] };
    // q = qz · qy · qx 的逆运算；Y 接近 ±90° 时 X 取 0。
    let sin_pitch = (2. * (w * y - z * x)).clamp(-1., 1.);
    let pitch = sin_pitch.asin();
    if sin_pitch.abs() > 1. - 1e-9 {
        let yaw = (2. * (w * z + x * y)).atan2(2. * (w * x - y * z));
        return [0., pitch.to_degrees(), yaw.to_degrees()];
    }
    [
        (2. * (w * x + y * z)).atan2(1. - 2. * (x * x + y * y)).to_degrees(),
        pitch.to_degrees(),
        (2. * (w * z + x * y)).atan2(1. - 2. * (y * y + z * z)).to_degrees(),
    ]
}

fn conflict_code(notice: Option<&str>) -> bool {
    notice.is_some_and(|notice| {
        notice.contains("VERSION_MISMATCH")
            || notice.contains("REVISION_CONFLICT")
            || notice.contains("PROPOSAL_EXPIRED")
    })
}

// 透明描边表示没有边框：用零宽描边，不让它占布局宽度。
fn frame(fill: Color32, border: Color32, radius: u8, margin: [i8; 2]) -> egui::Frame {
    let stroke = if border == Color32::TRANSPARENT { Stroke::NONE } else { Stroke::new(1., border) };
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(radius)
        .inner_margin(egui::Margin::symmetric(margin[0], margin[1]))
}

/// 用背景色盖住四角，再补四分之一圆与描边，得到与样式表 overflow:hidden 一致的圆角。
fn round_corners(painter: &egui::Painter, rect: egui::Rect, radius: f32, fill: Color32) {
    for (corner, center) in [
        (rect.left_top(), egui::pos2(rect.left() + radius, rect.top() + radius)),
        (rect.right_top(), egui::pos2(rect.right() - radius, rect.top() + radius)),
        (rect.left_bottom(), egui::pos2(rect.left() + radius, rect.bottom() - radius)),
        (rect.right_bottom(), egui::pos2(rect.right() - radius, rect.bottom() - radius)),
    ] {
        let square = egui::Rect::from_two_pos(corner, center);
        painter.rect_filled(square, 0, design::CANVAS);
        let clipped = painter.with_clip_rect(square);
        clipped.circle_filled(center, radius, fill);
        clipped.circle_stroke(center, radius - 0.5, Stroke::new(1., VIEW_BORDER));
    }
}

/// 样式表 .rule：上下各 11 px 的 1 px 分隔线。
fn rule(ui: &mut egui::Ui) {
    ui.add_space(11.);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0, design::LINE);
    ui.add_space(11.);
}

/// 属性面板的数字字段：标签 10 px 轴色，输入框最小高度 26、圆角 5、描边 #d4e0ee。
fn axis_field(ui: &mut egui::Ui, axis: usize, value: &mut String, enabled: bool) -> egui::Response {
    ui.label(RichText::new(["X", "Y", "Z"][axis]).size(10.).color(AXIS[axis]));
    ui.spacing_mut().item_spacing.y = 2.;
    let area = ui.add_enabled_ui(enabled, |ui| {
        frame(design::PAPER, INPUT_BORDER, 5, [3, 4]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let edit = egui::TextEdit::singleline(value)
                .desired_width(ui.available_width())
                .frame(egui::Frame::NONE)
                .font(egui::TextStyle::Body);
            ui.add_sized([ui.available_width(), 18.], edit)
        })
    });
    let response = area.inner.response;
    record_index("scene.axis", axis, response.rect);
    if enabled {
        record_index("scene.axis.enabled", axis, response.rect);
    }
    response
}

/// 一行树按钮：图标 13px，按层级缩进 5 + 10 × 层级，最小高度 31。
fn tree_row(ui: &mut egui::Ui, width: f32, position: usize, depth: u32, icon: &str, title: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 31.), egui::Sense::click());
    let ink = if selected { TREE_CURRENT } else { TREE_INK };
    if selected {
        ui.painter().rect_filled(rect, 5, SOFT_SELECTED);
    }
    let style = |value: &str| {
        let rich = RichText::new(value).size(13.).color(ink);
        if selected { rich.strong() } else { rich }
    };
    let left = 5. + 10. * depth as f32;
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + left, rect.center().y - 6.5),
        egui::vec2(13., 13.),
    );
    icons::paint(ui.painter(), icon_rect, icon, ink);
    record_index("scene.tree.item", position, icon_rect);
    let galley = line(ui, title, style, rect.width() - left - 13. - 5. - 5.);
    let text_box = egui::Rect::from_min_size(egui::pos2(icon_rect.right() + 5., rect.top()), egui::vec2(galley.size().x, 31.));
    paint_line(ui.painter(), text_box, &galley);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, title));
    response.clicked()
}

/// 工具条按钮：内边距 4px 8px、图标 14px、最小高度 31、字号 11；按下态背景 #e9f1ff。
fn stage_tool(ui: &mut egui::Ui, label: &str, icon: Option<&str>, pressed: bool, enabled: bool) -> bool {
    let ink = if pressed { TOOL_PRESSED_INK } else { TOOL_INK };
    let fill = if pressed { SOFT_SELECTED } else { design::PAPER };
    let border = if pressed { TOOL_PRESSED_BORDER } else { INPUT_BORDER };
    let galley = line(ui, label, |value| RichText::new(value).size(11.).color(ink), 240.);
    let lead = icon.map_or(0., |_| 14. + 7.);
    let width = 16. + lead + galley.size().x;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 31.),
        if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let painter = ui.painter();
    painter.rect_filled(rect, 8, fill);
    painter.rect_stroke(rect, 8, Stroke::new(1., border), egui::StrokeKind::Inside);
    let mut text_left = rect.left() + 8.;
    if let Some(icon) = icon {
        let glyph = egui::Rect::from_min_size(egui::pos2(text_left, rect.center().y - 7.), egui::vec2(14., 14.));
        icons::paint(&painter, glyph, icon, ink);
        text_left += 14. + 7.;
    }
    let box_rect = egui::Rect::from_min_size(egui::pos2(text_left, rect.top()), egui::vec2(galley.size().x, 31.));
    paint_line(&painter, box_rect, &galley);
    if response.has_focus() {
        painter.rect_stroke(rect.expand(2.), 10, Stroke::new(2., design::BLUE), egui::StrokeKind::Inside);
    }
    record("scene.tool", rect);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, pressed, label));
    response.clicked()
}

/// 视口拖动平移抬手后的一次写入：把局部平移写成与属性面板同一路径的 set_field 操作。
/// 数值四舍五入到 0.001 米，避免浮点尾数进入文档。
pub(crate) fn translation_operation(document: &str, index: usize, local: [f32; 3]) -> serde_json::Value {
    let value: Vec<f64> = local.iter().map(|value| ((*value * 1000.).round() / 1000.) as f64).collect();
    operation(document, index, field_path(Field::Position), serde_json::json!(value))
}

/// 视口缩放手柄抬手后的一次写入：局部缩放三分量取到 0.001。
pub(crate) fn scale_operation(document: &str, index: usize, scale: [f32; 3]) -> serde_json::Value {
    let value: Vec<f64> = scale.iter().map(|value| ((*value * 1000.).round() / 1000.) as f64).collect();
    operation(document, index, field_path(Field::Scale), serde_json::json!(value))
}

/// 视口旋转环抬手后的一次写入：局部旋转四元数 xyzw 取到 0.000001，w 非负（与 Core 规范化一致）。
pub(crate) fn rotation_operation(document: &str, index: usize, rotation: crate::viewport::Quat) -> serde_json::Value {
    let mut q = [rotation.x, rotation.y, rotation.z, rotation.w];
    if q[3] < 0. { q = q.map(|value| -value); }
    let value: Vec<f64> = q.iter().map(|value| ((*value * 1_000_000.).round() / 1_000_000.) as f64).collect();
    operation(document, index, field_path(Field::Rotation), serde_json::json!(value))
}

fn operation(document: &str, index: usize, path: &str, value: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"kind":"set_field","documentId":document,
        "path":format!("/objects/{index}/{path}"),"value":value})
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record(name: &str, rect: egui::Rect) {
    PROBES.with_borrow_mut(|probes| probes.push((name.to_owned(), rect)));
}

#[cfg(test)]
fn record_index(name: &str, index: usize, rect: egui::Rect) {
    record(&format!("{name}.{index}"), rect);
}

#[cfg(not(test))]
fn record(_name: &str, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_index(_name: &str, _index: usize, _rect: egui::Rect) {}

#[cfg(test)]
thread_local! {
    static INTENT: std::cell::RefCell<Option<SceneIntent>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn take_probes() -> Vec<(String, egui::Rect)> {
    PROBES.with_borrow_mut(std::mem::take)
}

#[cfg(test)]
mod tests {
    use super::*;
    const DOC: &str = "81100000-0000-4000-8000-0000000000c1";
    const A: &str = "81100000-0000-4000-8000-0000000000c2";
    const B: &str = "81100000-0000-4000-8000-0000000000c3";
    const C: &str = "81100000-0000-4000-8000-0000000000c4";

    fn object(id: &str, name: &str, parent: Option<&str>, translation: [f64; 3]) -> serde_json::Value {
        serde_json::json!({"id":id,"name":name,"kind":"scene","parent":parent,
            "transform":{"translation":translation,"rotation":[0,0,0,1],"scale":[1,1,1]}})
    }

    fn make_document(version: &str, first_x: f64) -> serde_json::Value {
        serde_json::json!({"documentId":DOC,"versionId":version,"body":{"objects":[
            object(A,"Beacon Dock",None,[first_x,2.,3.]),object(B,"Ramp",Some(A),[4.,5.,6.]),
            object(C,"Brass Key",Some(B),[7.,8.,9.])]}})
    }

    fn rect<'a>(probes: &'a [(String, egui::Rect)], name: &str) -> egui::Rect {
        probes.iter().rev().find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}；已有 {:?}", probes.iter().map(|(key, _)| key).collect::<Vec<_>>())).1
    }

    fn near(actual: f32, expected: f32, what: &str) {
        assert!((actual - expected).abs() < 0.6, "{what}: {actual} ≠ {expected}");
    }

    fn render(size: egui::Vec2, panel: &mut ScenePanel, document: Option<&serde_json::Value>, notice: Option<&str>, viewport: bool) -> Vec<(String, egui::Rect)> {
        let facts = SceneFacts { document, notice, busy: false, writable: true, viewport_available: viewport, viewport_image: None, device_reason: None, axis_gizmo: None };
        render_facts(size, panel, facts)
    }

    fn render_facts(size: egui::Vec2, panel: &mut ScenePanel, facts: SceneFacts<'_>) -> Vec<(String, egui::Rect)> {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| {
            for kind in [egui::TextStyle::Heading, egui::TextStyle::Body, egui::TextStyle::Button, egui::TextStyle::Small] {
                style.text_styles.insert(kind, egui::FontId::new(13., egui::FontFamily::Proportional));
            }
            style.spacing.item_spacing = egui::vec2(8., 8.);
        });
        let copy = map_copy::Copy::for_test(0);
        ctx.run_pass(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() },
            |ctx| ctx.root_ui(|ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE.fill(design::CANVAS))
                    .show(ui, |ui| {
                        INTENT.with_borrow_mut(|slot| *slot = panel.show(ui, copy, facts));
                    });
            })).drop_without_applying_deltas();
        take_probes()
    }

    fn make_facts<'a>(document: Option<&'a serde_json::Value>, notice: Option<&'a str>) -> SceneFacts<'a> {
        SceneFacts { document, notice, busy: false, writable: true, viewport_available: true, viewport_image: None, device_reason: None, axis_gizmo: None }
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn three_columns_follow_the_stylesheet() {
        // 1440×960、原生视口可用：无横幅；三列 166 / 余量 / 206，列间 10，等高，视口画标签与三轴示意。
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(1440., 960.), &mut panel, Some(&document), None, true);
        assert_eq!(panel.state, SceneState::Edit);
        assert!(probes.iter().all(|(key, _)| key != "scene.banner" && !key.starts_with("scene.device.")), "可用时没有横幅和设备画板");
        let tree = rect(&probes, "scene.tree");
        let stage = rect(&probes, "scene.stage");
        let inspector = rect(&probes, "scene.inspector");
        near(tree.left(), 0., "场景树左");
        near(tree.width(), 166., "场景树宽");
        near(inspector.width(), 206., "属性宽");
        near(stage.left() - tree.right(), 10., "列间");
        near(inspector.left() - stage.right(), 10., "列间");
        near(stage.width(), 1440. - 166. - 206. - 20., "视口列宽");
        assert!((tree.height() - stage.height()).abs() < 0.6, "三列等高：{:?} {:?}", tree, stage);
        assert!((inspector.height() - stage.height()).abs() < 1.6, "三列等高：{} vs {}", inspector.height(), stage.height());
        let viewport = rect(&probes, "scene.viewport");
        near(viewport.height(), (stage.width() / 1.46).max(220.), "视口高");
        near(viewport.width(), stage.width() - 2., "视口宽");
        assert!(rect(&probes, "scene.viewtag").width() > 10., "可用时画视口标签");
        assert!(probes.iter().any(|(key, _)| key.starts_with("scene.axis.enabled")), "可用时字段可编辑");
    }

    #[test]
    fn device_board_follows_the_clarification_board() {
        // 1440×960、设备未能启用原生视口：三张等高卡片 222 / 余量 / 292，间距 16；
        // 深色块、主按钮、禁用的拖动编辑与说明按修订稿的像素位置排布，属性字段照常可用。
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(1440., 960.), &mut panel, Some(&document), None, false);
        assert_eq!(panel.state, SceneState::Component);
        assert!(probes.iter().all(|(key, _)| key != "scene.banner" && key != "scene.stage"), "设备画板取代旧的横幅加占位");
        let board = rect(&probes, "scene.device.board");
        near(board.height(), 704., "画板高");
        let tree = rect(&probes, "scene.device.tree");
        let viewport = rect(&probes, "scene.device.viewport");
        let inspector = rect(&probes, "scene.device.inspector");
        near(tree.left(), 0., "场景树卡片左");
        near(tree.width(), 222., "场景树卡片宽");
        near(inspector.width(), 292., "属性卡片宽");
        near(viewport.left() - tree.right(), 16., "卡片间距");
        near(inspector.left() - viewport.right(), 16., "卡片间距");
        near(viewport.width(), 1440. - 222. - 292. - 32., "视口卡片宽");
        assert!((tree.height() - viewport.height()).abs() < 0.6 && (inspector.height() - viewport.height()).abs() < 0.6, "三张卡片等高");
        let block = rect(&probes, "scene.device.block");
        near(block.left() - viewport.left(), 20., "深色块左");
        near(block.top() - viewport.top(), 62., "深色块顶");
        near(block.width(), viewport.width() - 40., "深色块宽");
        near(block.height(), 416., "深色块高");
        let title = rect(&probes, "scene.device.title");
        near(title.left() - block.left(), 28., "深色块标题左");
        near(title.top() - block.top(), 159., "深色块标题顶");
        let action = rect(&probes, "scene.device.action");
        let drag = rect(&probes, "scene.device.drag");
        near(action.top() - block.bottom(), 50., "主按钮与深色块间距");
        near(action.height(), 44., "主按钮高");
        near(action.width(), 200., "主按钮宽");
        near(drag.left() - action.right(), 16., "按钮间距");
        near(drag.width(), 160., "拖动编辑宽");
        let footnote = rect(&probes, "scene.device.footnote");
        near(footnote.top() - action.bottom(), 35., "说明与按钮间距");
        near(rect(&probes, "scene.device.box").top() - inspector.top(), 146., "属性说明框顶");
        near(rect(&probes, "scene.device.properties").top() - inspector.top(), 264., "查看对象属性按钮顶");
        near(rect(&probes, "scene.device.notes").top() - inspector.top(), 349., "属性说明顶");
        // 场景树四行间距 58，第一行距卡片顶 58；默认选中第一个对象。
        near(rect(&probes, "scene.device.row.0").top() - tree.top(), 58., "首行顶");
        near(rect(&probes, "scene.device.row.1").top() - rect(&probes, "scene.device.row.0").top(), 58., "行距");
        assert_eq!(panel.selected_object(), Some(A));
        assert_eq!(rect(&probes, "scene.device.picked").top() - inspector.top(), 69., "选中对象行顶");
        // 「查看设备原因」展开后显示实际设备原因文本。
        panel.device_details = true;
        let facts = SceneFacts { device_reason: Some("设备未能启用原生 3D 视口：测试适配器"), viewport_available: false, ..make_facts(Some(&document), None) };
        let probes = render_facts(egui::vec2(1440., 960.), &mut panel, facts);
        assert!(rect(&probes, "scene.device.reason").height() >= 13., "展开后显示设备原因");
        assert!(probes.iter().any(|(key, _)| key.starts_with("scene.axis.enabled")) == false, "收起属性时不画字段");
        panel.device_properties = true;
        let facts = SceneFacts { device_reason: None, viewport_available: false, ..make_facts(Some(&document), None) };
        let probes = render_facts(egui::vec2(1440., 960.), &mut panel, facts);
        assert!(probes.iter().any(|(key, _)| key.starts_with("scene.axis.enabled")), "设备不可用时属性照常可编辑");
        assert!(probes.iter().all(|(key, _)| key != "scene.device.properties"), "展开后收起入口换成完整字段");
        // 窄屏自上而下排列：树、视口、属性依次堆叠。
        let probes = render(egui::vec2(390., 1400.), &mut panel, Some(&document), None, false);
        let tree = rect(&probes, "scene.device.tree");
        let viewport = rect(&probes, "scene.device.viewport");
        let inspector = rect(&probes, "scene.device.inspector");
        assert!(viewport.top() >= tree.bottom() && inspector.top() >= viewport.bottom(), "窄屏堆叠");
        near(tree.width(), 390., "窄屏卡片占满");
        assert!(rect(&probes, "scene.device.block").height() >= 220., "窄屏深色块不矮于 220");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn tree_indent_follows_hierarchy() {
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(1440., 960.), &mut panel, Some(&document), None, true);
        let tree = rect(&probes, "scene.tree");
        let first = rect(&probes, "scene.tree.item.0");
        let second = rect(&probes, "scene.tree.item.1");
        let third = rect(&probes, "scene.tree.item.2");
        near(first.left() - tree.left(), 16., "一级缩进");
        near(second.left() - first.left(), 10., "二级缩进");
        near(third.left() - second.left(), 10., "三级缩进");
        near(first.height(), 13., "树行图标高");
        near(second.top() - first.bottom(), 20., "树行距");
        near(rect(&probes, "scene.search").height(), 29., "搜索框高");
    }

    #[test]
    fn viewport_state_draws_tags_and_enables_fields() {
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(1440., 960.), &mut panel, Some(&document), None, true);
        assert_eq!(panel.state, SceneState::Edit);
        assert!(probes.iter().all(|(key, _)| key != "scene.banner"), "正常编辑没有横幅");
        let tag = rect(&probes, "scene.viewtag");
        let key = rect(&probes, "scene.viewkey");
        let viewport = rect(&probes, "scene.viewport");
        near(viewport.bottom() - key.bottom(), 10., "视口对象标签底");
        near(tag.left() - viewport.left(), 9., "视口标签左");
        near(tag.top() - viewport.top(), 9., "视口标签顶");
        let gizmo = rect(&probes, "scene.gizmo");
        near(viewport.right() - gizmo.right(), 12., "三轴示意右");
        assert!(probes.iter().any(|(key, _)| key == "scene.axis.enabled.0"), "正常编辑时字段可用");
        assert_eq!(panel.draft.as_ref().map(|draft| draft.name.as_str()), Some("Beacon Dock"));
        assert_eq!(panel.draft.as_ref().map(|draft| draft.position[0].as_str()), Some("1"));
    }

    #[test]
    fn gesture_writes_match_inspector_paths() {
        // 手柄与数值编辑必须写入同一个 JSON Pointer，空路径段会使 Core 拒绝整笔提案。
        for (op, path) in [
            (translation_operation(DOC, 1, [1., 2., 3.]), "/objects/1/transform/translation"),
            (rotation_operation(DOC, 1, crate::viewport::Quat::IDENTITY), "/objects/1/transform/rotation"),
            (scale_operation(DOC, 1, [1.; 3]), "/objects/1/transform/scale"),
        ] {
            assert_eq!(op["documentId"], DOC);
            assert_eq!(op["path"], path);
        }
    }

    #[test]
    fn numeric_edit_becomes_one_write() {
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        render(egui::vec2(1440., 960.), &mut panel, Some(&document), None, true);
        panel.selected = Some(B.to_owned());
        panel.draft = None;
        render(egui::vec2(1440., 960.), &mut panel, Some(&document), None, true);
        let facts = make_facts(Some(&document), None);
        // 与保存值相同不提交；不是数字不提交。
        panel.draft.as_mut().unwrap().position[0] = "4".to_owned();
        assert_eq!(panel.commit_field(Field::Position, 0, &facts), None);
        panel.draft.as_mut().unwrap().position[0] = "abc".to_owned();
        assert_eq!(panel.commit_field(Field::Position, 0, &facts), None);
        panel.draft.as_mut().unwrap().position[0] = "4.5".to_owned();
        let SceneIntent::Write { document: id, operations } = panel.commit_field(Field::Position, 0, &facts).unwrap() else {
            panic!("应当产生一次写入");
        };
        assert_eq!(id, DOC);
        assert_eq!(operations.len(), 1);
        assert_eq!(operations[0]["path"], "/objects/1/transform/translation");
        let value = operations[0]["value"].as_array().unwrap();
        assert_eq!(value.len(), 3);
        assert!((value[0].as_f64().unwrap() - 4.5).abs() < 1e-9 && (value[1].as_f64().unwrap() - 5.).abs() < 1e-9
            && (value[2].as_f64().unwrap() - 6.).abs() < 1e-9);
        assert_eq!(operations[0]["kind"], "set_field");
        // 旋转以四元数写回：绕 Z 轴 90°。
        let draft = panel.draft.as_mut().unwrap();
        draft.rotation = ["0".to_owned(), "0".to_owned(), "90".to_owned()];
        let SceneIntent::Write { operations, .. } = panel.commit_field(Field::Rotation, 2, &facts).unwrap() else {
            panic!("应当产生一次写入");
        };
        assert_eq!(operations[0]["path"], "/objects/1/transform/rotation");
        let quaternion = operations[0]["value"].as_array().unwrap();
        assert!((quaternion[2].as_f64().unwrap() - 0.7071067811865476).abs() < 1e-9);
        assert!((quaternion[3].as_f64().unwrap() - 0.7071067811865476).abs() < 1e-9);
        // 只读或忙碌时不提交。
        let locked = SceneFacts { writable: false, ..make_facts(Some(&document), None) };
        panel.draft.as_mut().unwrap().scale[1] = "2".to_owned();
        assert_eq!(panel.commit_field(Field::Scale, 1, &locked), None);
    }

    #[test]
    fn rotation_round_trips_through_quaternion() {
        for degrees in [[0., 0., 0.], [30., -45., 90.], [179., 10., -170.], [-90., 20., 45.]] {
            let back = quaternion_to_euler(euler_to_quaternion(degrees));
            for axis in 0..3 {
                assert!((back[axis] - degrees[axis]).abs() < 1e-6, "{degrees:?} → {back:?}");
            }
        }
        assert!(euler_to_quaternion([10., 20., 30.])[3] >= 0., "w 非负");
    }

    #[test]
    fn conflict_keeps_the_draft_and_loading_disables_fields() {
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(1440., 960.), &mut panel, Some(&document), Some("REVISION_CONFLICT"), true);
        assert_eq!(panel.state, SceneState::Conflict);
        assert!(rect(&probes, "scene.banner").height() > 40., "冲突横幅");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("scene.axis.enabled")), "冲突时字段禁用");
        panel.draft.as_mut().unwrap().position[0] = "9".to_owned();
        // 文档已被别人更新：冲突期间保留草稿。
        let moved = make_document("v2", 100.);
        render(egui::vec2(1440., 960.), &mut panel, Some(&moved), Some("REVISION_CONFLICT"), true);
        assert_eq!(panel.draft.as_ref().unwrap().position[0], "9");
        // 冲突解除后按已保存值重建。
        render(egui::vec2(1440., 960.), &mut panel, Some(&moved), None, true);
        assert_eq!(panel.draft.as_ref().unwrap().position[0], "100");
        let mut loading = ScenePanel::default();
        let probes = render(egui::vec2(1440., 960.), &mut loading, None, None, true);
        assert_eq!(loading.state, SceneState::Loading);
        assert!(rect(&probes, "scene.banner").height() > 40., "打开中的横幅");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("scene.axis.enabled")), "加载时字段禁用");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn narrow_layouts_restack() {
        let document = make_document("v1", 1.);
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(700., 800.), &mut panel, Some(&document), None, true);
        let stage = rect(&probes, "scene.stage");
        let inspector = rect(&probes, "scene.inspector");
        let tree = rect(&probes, "scene.tree");
        near(stage.top(), inspector.top(), "两栏同排");
        assert!(inspector.left() > stage.left(), "属性在视口右侧");
        assert!(inspector.width() >= 150. - 0.6, "属性不窄于 150");
        assert!(tree.top() >= stage.bottom(), "场景树换到第二行");
        near(tree.width(), 700., "场景树整行");
        let mut panel = ScenePanel::default();
        let probes = render(egui::vec2(390., 844.), &mut panel, Some(&document), None, true);
        let stage = rect(&probes, "scene.stage");
        let tree = rect(&probes, "scene.tree");
        let inspector = rect(&probes, "scene.inspector");
        near(stage.width(), 390., "单栏视口宽");
        assert!(tree.top() >= stage.bottom() && inspector.top() >= tree.bottom(), "视口、树、属性依次排列");
        assert!(rect(&probes, "scene.viewtag").width() > 10., "窄屏视口仍画标签");
    }
}
/// 每个状态在文案文件里的序号：添加对象、图层、首个工具、右手系说明、编辑说明、定位工作流。
struct Indexes {
    add: usize,
    layers: usize,
    tool: usize,
    right_handed: usize,
    edit_note: usize,
    find_workflow: usize,
    local: usize,
    orthographic: usize,
}

fn indexes(state: SceneState) -> Indexes {
    match state {
        SceneState::Edit => Indexes { add: 1, layers: 2, tool: 3, right_handed: 1,
            edit_note: 2, find_workflow: 9, local: 14, orthographic: 15 },
        SceneState::Proposal => Indexes { add: 3, layers: 4, tool: 5, right_handed: 2,
            edit_note: 3, find_workflow: 11, local: 16, orthographic: 17 },
        SceneState::Conflict => Indexes { add: 2, layers: 3, tool: 4, right_handed: 1,
            edit_note: 2, find_workflow: 10, local: 15, orthographic: 16 },
        SceneState::Loading | SceneState::Unsupported => Indexes { add: 2, layers: 3,
            tool: 4, right_handed: 2, edit_note: 3, find_workflow: 10, local: 15, orthographic: 16 },
        SceneState::Component | SceneState::Recover => Indexes { add: 2, layers: 3,
            tool: 4, right_handed: 3, edit_note: 4, find_workflow: 10, local: 15, orthographic: 16 },
    }
}

fn identity(document: &serde_json::Value) -> String {
    format!("{}@{}", document["documentId"], document["versionId"])
}

fn object_name(object: &serde_json::Value) -> &str {
    object["name"].as_str().unwrap_or("")
}

fn object_depth(objects: &[serde_json::Value], object: &serde_json::Value) -> u32 {
    let mut depth = 0;
    let mut parent = object.get("parent").and_then(|value| value.as_str()).map(str::to_owned);
    while let Some(id) = parent {
        // 父链成环时深度不会超过对象数：到达对象数即停下，不让界面无限循环。
        depth += 1;
        if depth >= objects.len() as u32 {
            break;
        }
        parent = objects
            .iter()
            .find(|item| item["id"] == id)
            .and_then(|item| item.get("parent"))
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
    }
    depth
}

/// 场景树的类型图标按对象 kind 映射；锁定与隐藏是独立状态，不借用类型图标。
fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "character" => "角色",
        "key" => "钥匙",
        "door" => "门",
        "checkpoint" => "检查点",
        "camera" => "相机",
        "model" => "组件包",
        "ramp" => "坡道",
        "trigger" => "触发区",
        "exit" => "出口",
        // 静态物体和未登记的类型都用立方体；未登记类型不因此获得可编辑能力的暗示。
        _ => "立方体",
    }
}

/// 已保存的变换：位置与缩放是原值，旋转换算成角度显示。
fn saved_values(object: &serde_json::Value, field: Field) -> [f64; 3] {
    let transform = object.get("transform");
    match field {
        Field::Position => [0, 1, 2].map(|index| axis(transform.and_then(|value| value.get("translation")), index)),
        Field::Scale => [0, 1, 2].map(|index| axis(transform.and_then(|value| value.get("scale")), index)),
        Field::Rotation => {
            let rotation = transform.and_then(|value| value.get("rotation"));
            quaternion_to_euler([0, 1, 2, 3].map(|index| axis(rotation, index)))
        }
    }
}

fn field_path(field: Field) -> &'static str {
    match field {
        Field::Position => "transform/translation",
        Field::Rotation => "transform/rotation",
        Field::Scale => "transform/scale",
    }
}

impl ScenePanel {
    /// 场景树当前选中的对象 id；工作流页据此显示同一对象的规则节点。
    pub(crate) fn selected_object(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// 视口模块取走本帧的输入：视口矩形、每点像素和输入。
    pub(crate) fn take_viewport_input(&mut self) -> Option<(egui::Rect, f32, ViewportInput)> {
        self.viewport_input.take()
    }

    /// 透视（true）或正交投影。
    pub(crate) fn perspective(&self) -> bool {
        self.perspective
    }

    /// 手柄与属性字段使用世界轴（true）还是对象自身的局部轴。
    pub(crate) fn world_axes(&self) -> bool {
        self.world_axis
    }

    /// 当前变换工具：决定视口手柄形态与拖动写入的字段。
    pub(crate) fn tool(&self) -> Tool {
        self.tool
    }

    /// 视口拾取后按对象 id 选中；选择变化时丢弃属性草稿，和场景树点击一致。
    pub(crate) fn select(&mut self, id: &str) {
        if self.selected.as_deref() != Some(id) {
            self.selected = Some(id.to_owned());
            self.draft = None;
        }
    }


    /// 没有选中对象时默认选中第一个，与场景页首次进入的选择一致。
    pub(crate) fn ensure_selection(&mut self, objects: &[serde_json::Value]) {
        if self.selected.is_none() && let Some(first) = objects.first() {
            self.selected = first["id"].as_str().map(str::to_owned);
        }
    }

    /// 切换工程或文档时清空选择与草稿。
    pub(crate) fn reset(&mut self) {
        self.search.clear();
        self.selected = None;
        self.draft = None;
    }

    fn object<'a>(&self, objects: &'a [serde_json::Value]) -> Option<(usize, &'a serde_json::Value)> {
        let id = self.selected.as_deref()?;
        objects.iter().enumerate().find(|(_, object)| object["id"] == id)
    }

    fn load_draft(&self, objects: &[serde_json::Value], identity: String) -> Option<Draft> {
        let (_, object) = self.object(objects)?;
        Some(Draft {
            identity,
            name: object_name(object).to_owned(),
            position: saved_values(object, Field::Position).map(format_number),
            rotation: saved_values(object, Field::Rotation).map(format_number),
            scale: saved_values(object, Field::Scale).map(format_number),
        })
    }

    fn draft_text(&self, field: Field, axis: usize) -> Option<&str> {
        self.draft.as_ref().map(|draft| match field {
            Field::Position => draft.position[axis].as_str(),
            Field::Rotation => draft.rotation[axis].as_str(),
            Field::Scale => draft.scale[axis].as_str(),
        })
    }

    /// 一次完成的数值编辑：三轴取草稿里能解析的值，缺的回退到已保存值；与保存值相同则不提交。
    fn commit_field(&mut self, field: Field, axis: usize, facts: &SceneFacts<'_>) -> Option<SceneIntent> {
        let document = facts.document?;
        let objects = objects(Some(document));
        let (index, object) = self.object(objects)?;
        let saved = saved_values(object, field);
        let mut next = saved;
        for slot in 0..3 {
            if let Some(value) = self.draft_text(field, slot).and_then(parse) {
                next[slot] = value;
            }
        }
        parse(self.draft_text(field, axis)?)?;
        if (!facts.writable || facts.busy) || (next[axis] - saved[axis]).abs() < 1e-9 {
            return None;
        }
        let value = match field {
            Field::Rotation => {
                let quaternion = euler_to_quaternion(next);
                serde_json::json!([quaternion[0], quaternion[1], quaternion[2], quaternion[3]])
            }
            _ => serde_json::json!([next[0], next[1], next[2]]),
        };
        let document = document["documentId"].as_str()?.to_owned();
        Some(SceneIntent::Write {
            document: document.clone(),
            operations: vec![operation(&document, index, field_path(field), value)],
        })
    }

    fn banner(
        &self,
        copy: map_copy::Copy,
    ) -> Option<(Tone, String, String, Vec<(&'static str, ButtonKind, SceneIntent)>)> {
        let note = |role: &str, number: usize| copy.t(&format!("scene.{}.{}.{}", self.state.id(), role, number));
        let button = |number: usize| note("button", number);
        Some(match self.state {
            SceneState::Edit => return None,
            SceneState::Loading => (
                Tone::Info,
                extra(copy, "scene.ui.banner.loading").to_owned(),
                extra(copy, "scene.ui.loading.note").to_owned(),
                vec![(button(1), ButtonKind::Default, SceneIntent::Leave)],
            ),
            SceneState::Component => (
                Tone::Warn,
                extra(copy, "scene.ui.banner.component").to_owned(),
                note("note", 1).to_owned(),
                vec![(button(1), ButtonKind::Default, SceneIntent::ViewComponents)],
            ),
            SceneState::Unsupported => (
                Tone::Error,
                copy.t("scene.state.unsupported").to_owned(),
                extra(copy, "scene.ui.unsupported.note").to_owned(),
                vec![(button(1), ButtonKind::Default, SceneIntent::ViewComponents)],
            ),
            SceneState::Conflict => {
                let name = self.draft.as_ref().map(|draft| draft.name.clone()).unwrap_or_default();
                (
                    Tone::Warn,
                    extra(copy, "scene.ui.banner.conflict").replace("{0}", &name),
                    extra(copy, "scene.ui.conflict.note").to_owned(),
                    vec![(button(1), ButtonKind::Default, SceneIntent::Retry)],
                )
            }
            SceneState::Recover => (
                Tone::Warn,
                copy.t("scene.state.recover").to_owned(),
                note("note", 1).to_owned(),
                vec![(button(1), ButtonKind::Default, SceneIntent::Reconnect)],
            ),
            SceneState::Proposal => (
                Tone::Info,
                note("banner", 1).to_owned(),
                note("note", 1).to_owned(),
                vec![
                    (button(1), ButtonKind::Primary, SceneIntent::AdoptLayout),
                    (button(2), ButtonKind::Text, SceneIntent::KeepDraft),
                ],
            ),
        })
    }

    /// 场景树面板：搜索、按层级缩进的对象行、分隔线与「添加对象」「图层」工具。
    fn tree_panel(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, objects: &[serde_json::Value], columns: usize) {
        let index = indexes(self.state);
        let area = frame(design::PAPER, design::LINE, 12, [10, 10]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(ui.available_height());
            ui.spacing_mut().item_spacing = egui::vec2(2., 8.);
            ui.label(RichText::new(copy.t("scene.edit.heading.1")).size(16.).strong().color(design::INK));
            ui.add_space(-1.);
            // 边框盒 29 px：去掉描边 2 px 后内容区固定 27 px，文字垂直居中。
            let search_width = (ui.available_width()).min(190.);
            let search = frame(design::PAPER, SEARCH_BORDER, 6, [7, 0]).show(ui, |ui| {
                ui.set_width(search_width - 16.);
                ui.set_min_height(27.);
                ui.set_max_height(27.);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let edit = egui::TextEdit::singleline(&mut self.search)
                        .desired_width(ui.available_width())
                        .frame(egui::Frame::NONE)
                        .font(egui::TextStyle::Body)
                        .hint_text(copy.t("scene.edit.placeholder.1"));
                    ui.add(edit)
                })
            }).response;
            record("scene.search", search.rect);
            ui.add_space(6.);
            let needle = self.search.trim().to_lowercase();
            let visible: Vec<(usize, u32)> = objects.iter().enumerate().filter(|(_, object)| {
                object_name(object).to_lowercase().contains(&needle)
            }).map(|(position, object)| (position, object_depth(objects, object))).collect();
            let mut clicked = None;
            if visible.is_empty() {
                ui.label(RichText::new(extra(copy, "scene.ui.tree.empty")).size(13.).color(design::MUTED));
            } else {
                ui.columns(columns, |cols| {
                    for (row, (position, depth)) in visible.iter().enumerate() {
                        let column = &mut cols[row % columns];
                        column.spacing_mut().item_spacing.y = 2.;
                        let object = &objects[*position];
                        let selected = Some(object) == self.object(objects).map(|(_, object)| object);
                        let icon = kind_icon(object["kind"].as_str().unwrap_or(""));
                        if tree_row(column, column.available_width(), *position, *depth, icon, object_name(object), selected) {
                            clicked = Some(object["id"].as_str().unwrap_or("").to_owned());
                        }
                    }
                });
            }
            if let Some(id) = clicked {
                self.selected = Some(id);
                self.draft = None;
            }
            rule(ui);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let add = design::tool(copy.t(&format!("scene.{}.button.{}", self.state.id(), index.add)), Some("加号"), false);
                let add = ui.add_enabled(false, add);
                add.on_hover_ui(|ui| {
                    ui.label(extra(copy, "scene.ui.add.unavailable"));
                });
                let layers = design::tool(copy.t(&format!("scene.{}.button.{}", self.state.id(), index.layers)), Some("眼睛"), false);
                let layers = ui.add_enabled(false, layers);
                layers.on_hover_ui(|ui| {
                    ui.label(extra(copy, "scene.ui.layers.unavailable"));
                });
            });
        }).response;
        record("scene.tree", area.rect);
    }

    /// 视口：工具条、深色视口与底栏。原生视口组件未安装时按原稿显示占位，不画示例场景。
    fn stage(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        facts: &SceneFacts<'_>,
        viewport_height: f32,
        levels: usize,
    ) {
        let index = indexes(self.state);
        let state = self.state.id();
        let unavailable = matches!(self.state, SceneState::Loading | SceneState::Component
            | SceneState::Unsupported | SceneState::Recover) || !facts.viewport_available;
        let area = frame(VIEW_DECK, VIEW_BORDER, 10, [0, 0]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            // 视口三段（工具条、画面、底栏）直接相接，不留控件行距。
            ui.spacing_mut().item_spacing = egui::vec2(0., 0.);
            let width = ui.available_width();
            let top = frame(PANEL, Color32::TRANSPARENT, 0, [9, 7]).show(ui, |ui| {
                ui.set_width(width - 18.);
                // 与 stage_height 同一阈值。窄屏第二组工具另占一行，避免盖住缩放按钮。
                let stacked=width-18.<470.;
                let height=if stacked {70.}else{31.};
                ui.set_min_height(height);
                ui.set_max_height(height);
                ui.horizontal_top(|ui| {
                    let start=ui.cursor().min;
                    ui.spacing_mut().item_spacing.x = 8.;
                    for (tool, label, icon) in [(Tool::Move, index.tool, "移动"), (Tool::Rotate, index.tool + 1, "旋转"),
                        (Tool::Scale, index.tool + 2, "缩放")] {
                        if stage_tool(ui, copy.t(&format!("scene.{state}.button.{label}")), Some(icon), self.tool == tool, true) {
                            self.tool = tool;
                        }
                    }
                    // 右侧工具组限定在 31 px 高的子区内，不占用整列的剩余高度。
                    let remaining = ui.available_rect_before_wrap();
                    let right_rect=if stacked {
                        egui::Rect::from_min_size(start+egui::vec2(0.,39.),egui::vec2(width-18.,31.))
                    }else{
                        egui::Rect::from_min_size(remaining.min,egui::vec2(remaining.width(),31.))
                    };
                    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(right_rect)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)));
                    row.spacing_mut().item_spacing.x = 8.;
                    let snap = design::tool(copy.t(&format!("scene.{state}.button.{}", index.tool + 5)), Some("网格"), false);
                    let snap = row.add_enabled(false, snap);
                    snap.on_hover_ui(|ui| {
                        ui.label(extra(copy, "scene.ui.snap.unavailable"));
                    });
                    let camera = if self.perspective { index.orthographic } else { index.tool + 4 };
                    if stage_tool(&mut row, copy.t(&format!("scene.{state}.button.{camera}")), None, false, true) {
                        self.perspective = !self.perspective;
                    }
                    let axis = if self.world_axis { index.local } else { index.tool + 3 };
                    if stage_tool(&mut row, copy.t(&format!("scene.{state}.button.{axis}")), None, self.world_axis, true) {
                        self.world_axis = !self.world_axis;
                    }
                    ui.allocate_rect(right_rect, egui::Sense::hover());
                });
            }).response;
            record("scene.viewtop", top.rect);
            // 原生视口可用时接受点击与拖动：点选对象，拖动旋转，中键平移，滚轮或双指缩放。
            let interactive = facts.viewport_image.is_some() && !unavailable;
            let (viewport, response) = ui.allocate_exact_size(egui::vec2(width, viewport_height),
                if interactive { egui::Sense::click_and_drag() } else { egui::Sense::hover() });
            record("scene.viewport", viewport);
            let painter = ui.painter();
            painter.rect_filled(viewport, 0, VIEWPORT);
            // 首帧尚无纹理，但必须先把尺寸交给渲染器，后续帧才能取得离屏图像。
            if !unavailable && !interactive {
                self.viewport_input=Some((viewport,ui.ctx().pixels_per_point(),ViewportInput::default()));
                ui.ctx().request_repaint();
            }
            if interactive && let Some(image) = facts.viewport_image {
                // 只显示本帧实际写入纹理的区域；渲染与采样在同一队列上先写后读。
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(
                    image.rendered[0] as f32 / image.budget[0] as f32,
                    image.rendered[1] as f32 / image.budget[1] as f32));
                painter.image(image.id, viewport, uv, Color32::WHITE);
                let mut input = ViewportInput::default();
                input.pointer = response.interact_pointer_pos().or(response.hover_pos());
                if response.drag_started_by(egui::PointerButton::Primary) {
                    // 触控超过拖动阈值才会开始手势，命中应取真正的落指点。
                    input.press = ui.input(|i| i.pointer.press_origin()).or(input.pointer);
                }
                if response.dragged_by(egui::PointerButton::Primary) {
                    input.drag = response.drag_delta();
                }
                if response.drag_stopped_by(egui::PointerButton::Primary) {
                    input.released = true;
                }
                if response.clicked_by(egui::PointerButton::Primary) {
                    input.click = response.interact_pointer_pos();
                }
                // 右键拖动旋转；主键拖动落在平移手柄上时是拖动编辑，否则也用于旋转（由视口模块判定）。
                if response.dragged_by(egui::PointerButton::Secondary) {
                    input.orbit = response.drag_delta();
                }
                if response.dragged_by(egui::PointerButton::Middle) {
                    input.pan = response.drag_delta();
                }
                input.cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                input.touch = cfg!(target_os = "android") || ui.input(|i| i.raw.events.iter().any(|event| matches!(event, egui::Event::Touch { .. })));
                if response.hovered() {
                    input.zoom = ui.input(|i| i.smooth_scroll_delta.y);
                    if input.zoom != 0. {
                        // 视口内的滚轮用于缩放，不再传给外层页面。
                        ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
                    }
                }
                if response.hovered() && let Some(touch) = ui.input(|i| i.multi_touch()) {
                    input.zoom += crate::viewport::touch_zoom(touch.zoom_delta);
                }
                self.viewport_input = Some((viewport, ui.ctx().pixels_per_point(), input));
            }
            if unavailable {
                let strong = match self.state {
                    SceneState::Loading => copy.t("scene.state.loading"),
                    SceneState::Component => extra(copy, "scene.ui.banner.component"),
                    SceneState::Unsupported => copy.t("scene.state.unsupported"),
                    _ => copy.t("scene.state.recover"),
                };
                let icon = if self.state == SceneState::Loading { "立方体" } else { "警告" };
                let center = viewport.center();
                let icon_rect = egui::Rect::from_center_size(center - egui::vec2(0., 34.), egui::vec2(34., 34.));
                icons::paint(&painter.with_clip_rect(viewport), icon_rect, icon, PLACEHOLDER);
                painter.text(center - egui::vec2(0., 4.), egui::Align2::CENTER_CENTER, strong,
                    egui::FontId::proportional(13.), PLACEHOLDER_STRONG);
                let hint = copy.t("scene.component.note.2");
                painter.text(center + egui::vec2(0., 16.), egui::Align2::CENTER_CENTER, hint,
                    egui::FontId::proportional(11.), PLACEHOLDER_SOFT);
                record("scene.placeholder", viewport);
            } else {
                let camera = if self.perspective { index.tool + 4 } else { index.orthographic };
                let tag = copy.t(&format!("scene.{state}.button.{camera}"));
                tag_box(&painter, "scene.viewtag", viewport.min + egui::vec2(9., 9.), tag, TAG_FILL, TAG_INK);
                gizmo(&painter, egui::Rect::from_min_size(egui::pos2(viewport.right() - 54., viewport.top() + 12.), egui::vec2(42., 41.)), facts.axis_gizmo.as_ref());
                let name = self.draft.as_ref().map(|draft| draft.name.clone()).unwrap_or_default();
                let tool = match self.tool { Tool::Move => index.tool, Tool::Rotate => index.tool + 1, Tool::Scale => index.tool + 2 };
                let key = format!("{name} · {}", copy.t(&format!("scene.{state}.button.{tool}")));
                tag_box(&painter, "scene.viewkey", egui::pos2(viewport.left() + 9., viewport.bottom() - 31.), &key,
                    KEY_FILL, KEY_INK);
            }
            painter.hline(viewport.x_range(), viewport.bottom(), Stroke::new(1., FOOT_LINE));
            let foot = frame(PANEL, Color32::TRANSPARENT, 0, [9, 5]).show(ui, |ui| {
                ui.set_width(width - 18.);
                // 底栏行高固定 16 px（10 px 字 × 1.5），两端对齐，不随字体行高变化。
                let (row, _) = ui.allocate_exact_size(egui::vec2(width - 18., 16.), egui::Sense::hover());
                let left = extra(copy, "scene.ui.levels").replace("{0}", "").replace("{1}", &levels.to_string());
                let left = left.trim_start_matches(" /").to_owned();
                let right = copy.t(&format!("scene.{state}.note.{}", index.right_handed));
                let style = |value: &str| RichText::new(value).size(10.).color(VIEW_INK);
                let right_galley = line(ui, right, style, row.width() / 2.);
                let left_galley = line(ui, &left, style, row.width() - right_galley.size().x - 6.);
                paint_line(ui.painter(), egui::Rect::from_min_size(row.min, egui::vec2(left_galley.size().x, 16.)), &left_galley);
                let right_box = egui::Rect::from_min_max(egui::pos2(row.right() - right_galley.size().x, row.top()), row.max);
                paint_line(ui.painter(), right_box, &right_galley);
            }).response;
            record("scene.viewfoot", foot.rect);
        }).response;
        record("scene.stage", area.rect);
        round_corners(ui.painter(), area.rect, 10., PANEL);
    }

    fn set_draft_text(&mut self, field: Field, axis: usize, value: String) {
        if let Some(draft) = self.draft.as_mut() {
            match field {
                Field::Position => draft.position[axis] = value,
                Field::Rotation => draft.rotation[axis] = value,
                Field::Scale => draft.scale[axis] = value,
            }
        }
    }

    /// 对象属性：名称、随工具切换的变换字段、相关对象与工作流入口。
    /// 打开中、冲突、只读或忙碌时字段禁用；设备不可用不禁用属性。编辑完成且能解析成有限数才算一次修改。
    fn inspector(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        facts: &SceneFacts<'_>,
        objects: &[serde_json::Value],
    ) -> Option<SceneIntent> {
        let index = indexes(self.state);
        let state = self.state.id();
        // 视口不可用不等同于工程不能编辑：原生视口启动失败时，场景树和已登记的可写属性照常可用。
        let locked = matches!(self.state, SceneState::Loading | SceneState::Recover | SceneState::Conflict)
            || !facts.writable || facts.busy;
        let field = match self.tool { Tool::Move => Field::Position, Tool::Rotate => Field::Rotation, Tool::Scale => Field::Scale };
        let mut finished = None;
        let mut found = None;
        let area = frame(design::PAPER, design::LINE, 12, [10, 10]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(ui.available_height());
            ui.spacing_mut().item_spacing.y = 12.;
            ui.label(RichText::new(copy.t("scene.edit.heading.2")).size(16.).strong().color(design::INK));
            ui.add_space(-1.);
            let Some((_, object)) = self.object(objects) else {
                ui.label(RichText::new(extra(copy, "scene.ui.inspector.empty")).size(13.).color(design::MUTED));
                return;
            };
            ui.spacing_mut().item_spacing.y = 0.;
            ui.label(RichText::new(object_name(object)).size(13.).color(design::INK));
            let id = object["id"].as_str().unwrap_or("");
            let detail = format!("{} / {}", copy.t("scene.edit.label.3"), id);
            ui.label(RichText::new(detail).size(11.).color(design::MUTED));
            ui.spacing_mut().item_spacing.y = 12.;
            rule(ui);
            let heading = match self.tool {
                Tool::Move => copy.t("scene.edit.heading.3").to_owned(),
                Tool::Rotate => extra(copy, "scene.ui.heading.rotate").to_owned(),
                Tool::Scale => extra(copy, "scene.ui.heading.scale").to_owned(),
            };
            ui.label(RichText::new(heading).size(13.).color(design::INK));
            ui.add_space(-2.);
            let saved = saved_values(object, field);
            let fields_top = ui.cursor().min;
            ui.columns(3, |columns| {
                for axis in 0..3 {
                    let column = &mut columns[axis];
                    column.spacing_mut().item_spacing.y = 2.;
                    let mut text = self.draft_text(field, axis).unwrap_or("").to_owned();
                    let response = axis_field(column, axis, &mut text, !locked);
                    if response.changed() {
                        self.set_draft_text(field, axis, text.clone());
                    } else if response.lost_focus() && parse(&text).is_none() {
                        // 离开字段时仍不是数字：恢复为已保存值，不提交。
                        text = format_number(saved[axis]);
                        self.set_draft_text(field, axis, text.clone());
                    }
                    if response.lost_focus() && parse(&text).is_some() {
                        finished = Some((field, axis));
                    }
                }
            });
            let fields_bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
            record("scene.axis_fields", egui::Rect::from_min_max(fields_top, egui::pos2(ui.max_rect().right(), fields_bottom)));
            ui.add_space(2.);
            ui.label(RichText::new(copy.t(&format!("scene.{state}.note.{}", index.edit_note))).size(11.).color(design::MUTED));
            ui.add_space(4.);
            ui.spacing_mut().item_spacing.y = 8.;
            design::list_row(ui, copy.t("scene.edit.list.1"), Some(copy.t("scene.workflow.listsub.1")), |_ui| {});
            design::list_row(ui, copy.t("scene.edit.list.2"), Some(copy.t("scene.edit.listsub.1")), |_ui| {});
            // 「定位工作流」去工作流页查看所选对象的规则；上面两行按原稿只作说明。
            let find = design::tool(copy.t(&format!("scene.{state}.button.{}", index.find_workflow)), Some("节点"), false);
            if ui.add(find).clicked() {
                found = Some(SceneIntent::FindWorkflow);
            }
        }).response;
        record("scene.inspector", area.rect);
        if found.is_some() {
            return found;
        }
        finished.and_then(|(field, axis)| self.commit_field(field, axis, facts))
    }

    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: SceneFacts<'_>) -> Option<SceneIntent> {
        let objects = objects(facts.document);
        self.state = if facts.document.is_none() {
            SceneState::Loading
        } else if !facts.viewport_available {
            SceneState::Component
        } else if conflict_code(facts.notice) {
            SceneState::Conflict
        } else {
            SceneState::Edit
        };
        if self.selected.is_some() && self.object(objects).is_none() {
            self.reset();
        }
        self.ensure_selection(objects);
        // 场景里还没有对象：按状态补稿说明属性、新增对象、图层与吸附的当前状态。
        if facts.document.is_some() && objects.is_empty() {
            let rows = vec![
                copy.t("scene.ui.inspector.empty").to_owned(),
                copy.t("scene.ui.add.unavailable").to_owned(),
                copy.t("scene.ui.layers.unavailable").to_owned(),
                copy.t("scene.ui.snap.unavailable").to_owned(),
            ];
            let content = Content {
                heading: copy.t("states.scene-empty.content"), icon: "立方体", title: copy.t("scene.ui.tree.empty").to_owned(),
                note: None, footnote: None, dark: true,
                action: (copy.t("states.scene-empty.action"), true),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("states.scene-empty.button"), false), notes: Vec::new(),
            };
            crate::shell::set_board_page("states.scene-empty.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(SceneIntent::ViewResources),
                _ => None,
            };
        }
        // 设备未能启用原生视口：按修订稿的状态画板显示，场景树仍可选，属性照常可编辑。
        if !facts.viewport_available {
            return self.device_board(ui, copy, &facts, objects);
        }
        // 文档版本变化时按已保存值重建草稿；冲突期间保留用户手里的草稿。
        let identity = facts.document.map(identity).unwrap_or_default();
        let keep = self.state == SceneState::Conflict && self.draft.is_some();
        if !keep && self.draft.as_ref().map(|draft| draft.identity.as_str()) != Some(identity.as_str()) {
            self.draft = self.load_draft(objects, identity);
        }
        let mut intent = None;
        if let Some((tone, title, note, actions)) = self.banner(copy) {
            let banner_top = ui.cursor().min;
            let chosen = design::banner(ui, tone, &title, &note, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let mut chosen = None;
                    for (label, kind, target) in actions {
                        let button = design::button(label, None, kind).on(design::PAPER);
                        if ui.add_enabled(!facts.busy, button).clicked() {
                            chosen = Some(target);
                        }
                    }
                    chosen
                })
                .inner
            });
            let banner_bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
            record("scene.banner", egui::Rect::from_min_max(banner_top, egui::pos2(ui.max_rect().right(), banner_bottom)));
            intent = chosen;
            ui.add_space(6.);
        }
        let width = ui.available_width();
        let phone = cfg!(target_os = "android");
        // 样式表的媒体查询以窗口宽度为准；没有屏幕矩形时按当前内容区宽度处理。
        let window = ui.input(|i| i.raw.screen_rect).map_or(width, |rect| rect.width());
        let levels = objects.iter().map(|object| object_depth(objects, object)).max().map_or(0, |depth| depth as usize + 1);
        let columns = if phone || width < 525. { 1 } else if window <= 1120. { 2 } else { 3 };
        let mut import_model = None;
        if columns == 3 {
            let stage_width = width - 166. - 206. - 20.;
            let (height, viewport_height) = stage_height(stage_width);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.;
                let _ = ui.allocate_ui_with_layout(egui::vec2(166., height), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.tree_panel(ui, copy, objects, 1));
                let _ = ui.allocate_ui_with_layout(egui::vec2(stage_width, height), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.stage(ui, copy, &facts, viewport_height, levels));
                let _ = ui.allocate_ui_with_layout(egui::vec2(206., height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    let found = self.inspector(ui, copy, &facts, objects);
                    if found.is_some() { intent = found; }
                });
            });
        } else if columns == 2 {
            // 1120px 以下：视口占 1fr、属性占不窄于 150px 的 0.37fr，场景树整行放到第二行并排成四列。
            let inspector_width = ((width - 10.) * 0.37 / 1.37).max(150.);
            let stage_width = width - 10. - inspector_width;
            let (height, viewport_height) = stage_height(stage_width);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.;
                let _ = ui.allocate_ui_with_layout(egui::vec2(stage_width, height), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.stage(ui, copy, &facts, viewport_height, levels));
                let _ = ui.allocate_ui_with_layout(egui::vec2(inspector_width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    let found = self.inspector(ui, copy, &facts, objects);
                    if found.is_some() { intent = found; }
                });
            });
            ui.add_space(4.);
            self.tree_panel(ui, copy, objects, 4);
        } else {
            // 单栏：视口在前，场景树两列，最后是属性。
            let (_, viewport_height) = stage_height(width);
            self.stage(ui, copy, &facts, viewport_height, levels);
            ui.add_space(4.);
            self.tree_panel(ui, copy, objects, 2);
            ui.add_space(4.);
            if let Some(found) = self.inspector(ui, copy, &facts, objects) {
                intent = Some(found);
            }
        }
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            let index = indexes(self.state);
            let import = design::tool(copy.t(&format!("scene.{}.button.{}", self.state.id(), index.find_workflow + 2)), Some("上传"), false);
            if ui.add_enabled(!facts.busy, import).clicked() {
                import_model = Some(SceneIntent::ImportModel);
            }
        });
        intent.or(import_model)
    }
}

// 设备不可用画板的尺寸（相对卡片顶部的像素），取自修订稿 screens/原生 3D 视口不可用.svg。
const DEVICE_TREE_WIDTH: f32 = 222.;
const DEVICE_INSPECTOR_WIDTH: f32 = 292.;
const DEVICE_GAP: f32 = 16.;
const DEVICE_CARD_HEIGHT: f32 = 704.;
const DEVICE_ROWS_TOP: f32 = 58.;
const DEVICE_ROW_PITCH: f32 = 58.;
const DEVICE_TREE_NOTE_TOP: f32 = 395.;
const DEVICE_BLOCK_TOP: f32 = 62.;
const DEVICE_BLOCK_HEIGHT: f32 = 416.;
const DEVICE_BUTTON_TOP: f32 = 528.;
const DEVICE_BUTTON_HEIGHT: f32 = 44.;
const DEVICE_FOOTNOTE_TOP: f32 = 607.;
const DEVICE_NOTE_INK: Color32 = Color32::from_rgb(106, 123, 147);
const DEVICE_BLOCK: Color32 = Color32::from_rgb(20, 43, 62);
const DEVICE_BLOCK_TITLE: Color32 = Color32::from_rgb(227, 237, 246);
const DEVICE_BLOCK_NOTE: Color32 = Color32::from_rgb(174, 196, 214);
const DEVICE_BLOCK_ICON: Color32 = Color32::from_rgb(167, 190, 210);
const DEVICE_BOX_FILL: Color32 = Color32::from_rgb(247, 249, 253);
const DEVICE_BUTTON_BORDER: Color32 = Color32::from_rgb(216, 226, 239);
const DEVICE_DISABLED_FILL: Color32 = Color32::from_rgb(237, 240, 245);
const DEVICE_DISABLED_INK: Color32 = Color32::from_rgb(140, 154, 172);

/// 文本按宽度折行；返回的排版结果用 paint_line 放进指定行盒。
fn wrapped(ui: &egui::Ui, text: &str, size: f32, color: Color32, strong: bool, width: f32) -> std::sync::Arc<egui::Galley> {
    let rich = RichText::new(text).size(size).color(color);
    let widget: egui::WidgetText = if strong { rich.strong() } else { rich }.into();
    widget.into_galley(ui, Some(egui::TextWrapMode::Wrap), width.max(1.), egui::TextStyle::Body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoardButton {
    Primary,
    Secondary,
    Disabled,
}

/// 画板里固定尺寸的按钮：圆角 8、高 44、文字 13px 加粗、左内边距 16。
/// 主按钮蓝底白字，次级按钮白底描边，禁用按钮灰底灰字并保留点击区域。
fn board_button(ui: &mut egui::Ui, rect: egui::Rect, label: &str, kind: BoardButton, probe: &str) -> bool {
    let enabled = kind != BoardButton::Disabled;
    let id = ui.scope_id().with(("device.button", probe));
    let response = ui.interact(rect, id, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let painter = ui.painter();
    let (fill, ink) = match kind {
        BoardButton::Primary => (design::BLUE, design::PAPER),
        BoardButton::Secondary => (design::PAPER, design::INK),
        BoardButton::Disabled => (DEVICE_DISABLED_FILL, DEVICE_DISABLED_INK),
    };
    painter.rect_filled(rect, 8, fill);
    if kind == BoardButton::Secondary {
        painter.rect_stroke(rect, 8, Stroke::new(1., DEVICE_BUTTON_BORDER), egui::StrokeKind::Inside);
    }
    let galley = line(ui, label, |value| RichText::new(value).size(13.).strong().color(ink), rect.width() - 32.);
    let text = egui::Rect::from_min_size(egui::pos2(rect.left() + 16., rect.center().y - galley.size().y / 2.), galley.size());
    paint_line(&painter, text, &galley);
    record(probe, rect);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, false, label));
    response.clicked()
}

/// 设计修订稿「原生 3D 视口不可用」画板：场景树仍可选，视口说明设备原因，
/// 属性按已保存版本照常可编辑。宽屏为三张等高卡片（222 / 余量 / 292，间距 16），窄屏自上而下排列。
impl ScenePanel {
    fn device_board(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: &SceneFacts<'_>, objects: &[serde_json::Value]) -> Option<SceneIntent> {
        crate::shell::set_board_page("states.native-device.page");
        let width = ui.available_width();
        let stacked = width < DEVICE_TREE_WIDTH + DEVICE_INSPECTOR_WIDTH + DEVICE_GAP * 2. + 240.;
        let inspector_height = self.device_inspector_card_height();
        if stacked {
            let tree_height = Self::device_tree_card_height(objects.len());
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, tree_height), egui::Sense::hover());
            self.device_tree(ui, copy, objects, rect, None);
            ui.add_space(DEVICE_GAP);
            let block = ((width - 40.) / 1.46).max(220.);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, block + 251.), egui::Sense::hover());
            self.device_viewport(ui, copy, facts, rect, block);
            ui.add_space(DEVICE_GAP);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, inspector_height), egui::Sense::hover());
            return self.device_inspector(ui, copy, facts, objects, rect);
        }
        let height = DEVICE_CARD_HEIGHT.max(inspector_height);
        let tree_width = DEVICE_TREE_WIDTH;
        let inspector_width = DEVICE_INSPECTOR_WIDTH;
        let middle = width - tree_width - inspector_width - DEVICE_GAP * 2.;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        record("scene.device.board", rect);
        let tree = egui::Rect::from_min_size(rect.min, egui::vec2(tree_width, height));
        let middle_rect = egui::Rect::from_min_size(egui::pos2(tree.right() + DEVICE_GAP, rect.top()), egui::vec2(middle, height));
        let inspector = egui::Rect::from_min_size(egui::pos2(middle_rect.right() + DEVICE_GAP, rect.top()), egui::vec2(inspector_width, height));
        self.device_tree(ui, copy, objects, tree, Some(DEVICE_TREE_NOTE_TOP));
        self.device_viewport(ui, copy, facts, middle_rect, DEVICE_BLOCK_HEIGHT);
        self.device_inspector(ui, copy, facts, objects, inspector)
    }

    /// 窄屏时场景树卡片的高度：标题 58、每行 58、说明两行和底部内边距。
    fn device_tree_card_height(count: usize) -> f32 {
        (DEVICE_ROWS_TOP + DEVICE_ROW_PITCH * count.max(1) as f32 + 16. + 44. + 20.).max(200.)
    }

    /// 属性卡片的高度：收起时到三行说明结束，展开完整字段时按固定内容高度留足。
    fn device_inspector_card_height(&self) -> f32 {
        if self.device_properties {
            140. + 470.
        } else {
            349. + 66. + 20.
        }
    }

    /// 场景树卡片：图标 20 px、文字 13 px、行距 58，点击区域高 44；选中项用蓝色文字与图标。
    /// note_top 为 None 时说明紧跟在对象行之后（窄屏），否则固定在画板位置（宽屏）。
    fn device_tree(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, objects: &[serde_json::Value], rect: egui::Rect, note_top: Option<f32>) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 12, design::PAPER);
        painter.rect_stroke(rect, 12, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
        record("scene.device.tree", rect);
        let inner = rect.shrink(20.);
        let heading = line(ui, copy.t("scene.unsupported.heading.1"), |value| RichText::new(value).size(16.).strong().color(design::INK), inner.width());
        paint_line(&painter, egui::Rect::from_min_size(inner.min, heading.size()), &heading);
        let rows_top = rect.top() + DEVICE_ROWS_TOP;
        let note_top = note_top.unwrap_or_else(|| rows_top + DEVICE_ROW_PITCH * objects.len().max(1) as f32 + 16.);
        let note = wrapped(ui, copy.t("states.native-device.tree.note"), 13., DEVICE_NOTE_INK, false, inner.width());
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(inner.left(), note_top), note.size()), &note);
        record("scene.device.tree.note", egui::Rect::from_min_size(egui::pos2(inner.left(), note_top), note.size()));
        let mut area = ui.new_child(egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(egui::pos2(rect.left() + 8., rows_top - 12.), egui::pos2(rect.right() - 8., (note_top - 16.).max(rows_top + 32.))))
            .layout(egui::Layout::top_down(egui::Align::Min)));
        area.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut area, |ui| {
            ui.set_width(ui.available_width());
            for (row, object) in objects.iter().enumerate() {
                let row_top = rows_top + DEVICE_ROW_PITCH * row as f32;
                let id = object["id"].as_str().unwrap_or("");
                let hit = egui::Rect::from_min_max(egui::pos2(rect.left() + 8., row_top - 12.), egui::pos2(rect.right() - 8., row_top + 32.));
                let row_id = ui.scope_id().with(("device.tree", id));
                let response = ui.interact(hit, row_id, egui::Sense::click());
                let selected = self.selected.as_deref() == Some(id);
                let ink = if selected { TREE_CURRENT } else { design::INK };
                let icon = kind_icon(object["kind"].as_str().unwrap_or(""));
                icons::paint(ui.painter(), egui::Rect::from_min_size(egui::pos2(rect.left() + 20., row_top), egui::vec2(20., 20.)), icon, ink);
                let galley = line(ui, object_name(object), |value| RichText::new(value).size(13.).color(ink), rect.width() - 72.);
                paint_line(ui.painter(), egui::Rect::from_min_size(egui::pos2(rect.left() + 52., row_top), egui::vec2(galley.size().x, 20.)), &galley);
                record_index("scene.device.row", row, egui::Rect::from_min_size(egui::pos2(rect.left() + 20., row_top), egui::vec2(rect.width() - 40., 20.)));
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, object_name(object)));
                if response.clicked() {
                    clicked = Some(id.to_owned());
                }
                ui.add_space(DEVICE_ROW_PITCH);
            }
        });
        if let Some(id) = clicked {
            self.selected = Some(id);
            self.draft = None;
        }
    }

    /// 视口卡片：深色块说明设备未能启用，主按钮展开设备原因，「拖动编辑」保持禁用且原因可见。
    fn device_viewport(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: &SceneFacts<'_>, rect: egui::Rect, block_height: f32) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 12, design::PAPER);
        painter.rect_stroke(rect, 12, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
        record("scene.device.viewport", rect);
        let inner = rect.shrink(20.);
        let heading = line(ui, copy.t("states.native-device.content"), |value| RichText::new(value).size(16.).strong().color(design::INK), inner.width());
        paint_line(&painter, egui::Rect::from_min_size(inner.min, heading.size()), &heading);
        let block = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + DEVICE_BLOCK_TOP), egui::vec2(inner.width(), block_height));
        painter.rect_filled(block, 10, DEVICE_BLOCK);
        record("scene.device.block", block);
        let unit = block_height / DEVICE_BLOCK_HEIGHT;
        icons::paint(&painter, egui::Rect::from_min_size(egui::pos2(block.center().x - 24., block.top() + 66. * unit), egui::vec2(48., 48.)), "立方体", DEVICE_BLOCK_ICON);
        let text_width = block.width() - 56.;
        let mut y = block.top() + 159. * unit;
        let title = line(ui, copy.t("scene.state.unsupported"), |value| RichText::new(value).size(22.).strong().color(DEVICE_BLOCK_TITLE), text_width);
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(block.left() + 28., y), title.size()), &title);
        record("scene.device.title", egui::Rect::from_min_size(egui::pos2(block.left() + 28., y), title.size()));
        y += title.size().y + 20.;
        let note = wrapped(ui, copy.t("scene.ui.unsupported.note"), 14., DEVICE_BLOCK_NOTE, false, text_width);
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(block.left() + 28., y), note.size()), &note);
        y += note.size().y + 16.;
        if self.device_details {
            let reason = facts.device_reason.unwrap_or("");
            let reason = wrapped(ui, reason, 13., DEVICE_BLOCK_NOTE, false, text_width);
            paint_line(&painter, egui::Rect::from_min_size(egui::pos2(block.left() + 28., y), reason.size()), &reason);
            record("scene.device.reason", egui::Rect::from_min_size(egui::pos2(block.left() + 28., y), reason.size()));
        }
        let button_top = block.bottom() + (DEVICE_BUTTON_TOP - DEVICE_BLOCK_TOP - DEVICE_BLOCK_HEIGHT);
        let action = egui::Rect::from_min_size(egui::pos2(block.left(), button_top), egui::vec2(200., DEVICE_BUTTON_HEIGHT));
        if board_button(ui, action, copy.t("states.native-device.action"), BoardButton::Primary, "scene.device.action") {
            self.device_details = !self.device_details;
        }
        let drag = egui::Rect::from_min_size(egui::pos2(action.right() + DEVICE_GAP, button_top), egui::vec2(160., DEVICE_BUTTON_HEIGHT));
        board_button(ui, drag, copy.t("states.native-device.button"), BoardButton::Disabled, "scene.device.drag");
        let footnote_top = button_top + DEVICE_BUTTON_HEIGHT + (DEVICE_FOOTNOTE_TOP - DEVICE_BUTTON_TOP - DEVICE_BUTTON_HEIGHT);
        let footnote = wrapped(ui, copy.t("states.native-device.footnote"), 13., DEVICE_NOTE_INK, false, inner.width());
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(inner.left(), footnote_top), footnote.size()), &footnote);
        record("scene.device.footnote", egui::Rect::from_min_size(egui::pos2(inner.left(), footnote_top), footnote.size()));
    }

    /// 属性卡片：所选对象与可编辑范围；「查看对象属性」展开完整的属性字段。
    fn device_inspector(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: &SceneFacts<'_>, objects: &[serde_json::Value], rect: egui::Rect) -> Option<SceneIntent> {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 12, design::PAPER);
        painter.rect_stroke(rect, 12, Stroke::new(1., design::LINE), egui::StrokeKind::Inside);
        record("scene.device.inspector", rect);
        let inner = rect.shrink(20.);
        let heading = line(ui, copy.t("states.native-device.status"), |value| RichText::new(value).size(16.).strong().color(design::INK), inner.width());
        paint_line(&painter, egui::Rect::from_min_size(inner.min, heading.size()), &heading);
        let name = self.object(objects).map(|(_, object)| object_name(object).to_owned()).unwrap_or_default();
        let picked = line(ui, &copy.t("states.native-device.row.1").replace("{0}", &name), |value| RichText::new(value).size(14.).strong().color(design::INK), inner.width());
        let picked_rect = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + 69.), picked.size());
        paint_line(&painter, picked_rect, &picked);
        record("scene.device.picked", picked_rect);
        let caption = line(ui, copy.t("states.native-device.row.2"), |value| RichText::new(value).size(12.).color(DEVICE_NOTE_INK), inner.width());
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + 117.), caption.size()), &caption);
        if self.device_properties {
            // 设备故障不等于工程不能编辑：展开后字段沿用场景页的属性面板与写入事务。
            let mut area = ui.new_child(egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(egui::pos2(inner.left(), rect.top() + 140.), inner.max))
                .layout(egui::Layout::top_down(egui::Align::Min)));
            area.spacing_mut().item_spacing.y = 8.;
            return self.inspector(&mut area, copy, facts, objects);
        }
        let box_rect = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + 146.), egui::vec2(inner.width(), 82.));
        painter.rect_filled(box_rect, 8, DEVICE_BOX_FILL);
        record("scene.device.box", box_rect);
        let rows = wrapped(ui, copy.t("states.native-device.row.3"), 12., DEVICE_NOTE_INK, false, inner.width() - 32.);
        paint_line(&painter, egui::Rect::from_min_size(egui::pos2(box_rect.left() + 16., box_rect.top() + 14.), egui::vec2(rows.size().x, rows.size().y)), &rows);
        let button = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + 264.), egui::vec2(inner.width(), DEVICE_BUTTON_HEIGHT));
        if board_button(ui, button, copy.t("states.native-device.inspector.action"), BoardButton::Secondary, "scene.device.properties") {
            self.device_properties = !self.device_properties;
        }
        let notes = wrapped(ui, copy.t("states.native-device.row.4"), 13., DEVICE_NOTE_INK, false, inner.width());
        let notes_rect = egui::Rect::from_min_size(egui::pos2(inner.left(), rect.top() + 349.), notes.size());
        paint_line(&painter, notes_rect, &notes);
        record("scene.device.notes", notes_rect);
        None
    }
}

/// 视口高度：工具条按需折行，视口比例 1.46 且不矮于 220，底栏 26，
/// 再加外框上下各 1 px 描边，使三列外框等高。
fn stage_height(stage_width: f32) -> (f32, f32) {
    let viewport = (stage_width / 1.46).max(220.);
    let rows = if stage_width - 18. >= 470. { 1. } else { 2. };
    let top = 14. + rows * 31. + (rows - 1.) * 8.;
    (top + viewport + 26. + 2., viewport)
}

fn tag_box(painter: &egui::Painter, name: &str, origin: egui::Pos2, text: &str, fill: Color32, ink: Color32) {
    let font = egui::FontId::proportional(10.);
    let width = painter.layout_no_wrap(text.to_owned(), font.clone(), ink).size().x;
    let rect = egui::Rect::from_min_size(origin, egui::vec2(width + 14., 21.));
    painter.rect_filled(rect, 5, fill);
    painter.text(rect.min + egui::vec2(7., 3.), egui::Align2::LEFT_TOP, text, font, ink);
    record(name, rect);
}

/// 右上角三轴示意：Y 向上绿、X 向右下红、Z 向左下蓝，中心白点。
/// 右上角三轴示意：有相机方向时显示世界轴在当前相机下的朝向（远的轴先画，指向相机的轴画成点），
/// 没有原生视口时沿原稿的固定示意。
fn gizmo(painter: &egui::Painter, rect: egui::Rect, axes: Option<&crate::viewport::AxisGizmo>) {
    let map = |x: f32, y: f32| rect.min + egui::vec2(x, y) * 0.92;
    let center = map(20., 26.);
    let colors = [Color32::from_rgb(255, 141, 153), Color32::from_rgb(127, 219, 168), Color32::from_rgb(131, 189, 255)];
    let names = ["X", "Y", "Z"];
    match axes {
        Some(axes) => {
            let mut order = [0usize, 1, 2];
            order.sort_by(|a, b| axes.depth[*a].partial_cmp(&axes.depth[*b]).unwrap_or(std::cmp::Ordering::Equal));
            for index in order {
                let direction = egui::vec2(axes.directions[index][0], axes.directions[index][1]);
                let end = center + direction * 17.;
                if axes.depth[index] > 0.92 {
                    // 指向相机的轴在屏幕上几乎没有长度，用轴色的小点表示。
                    painter.circle_filled(center, 3., colors[index]);
                } else {
                    painter.line_segment([center, end], Stroke::new(1.5, colors[index]));
                    painter.text(end + direction * 4., egui::Align2::CENTER_CENTER, names[index], egui::FontId::proportional(10.), colors[index]);
                }
            }
            painter.circle_filled(center, 2., design::PAPER);
        }
        None => {
            for (end, color) in [((20., 6.), colors[1]), ((38., 30.), colors[0]), ((5., 38.), colors[2])] {
                painter.line_segment([center, map(end.0, end.1)], Stroke::new(1.5, color));
            }
            painter.circle_filled(center, 2.5, design::PAPER);
            for (text, at, color) in [("Y", (23., 3.), Color32::from_rgb(166, 237, 197)), ("X", (32., 17.), Color32::from_rgb(255, 172, 180)),
                ("Z", (-1., 23.), Color32::from_rgb(179, 217, 255))] {
                painter.text(map(at.0, at.1), egui::Align2::LEFT_TOP, text, egui::FontId::proportional(10.), color);
            }
        }
    }
    record("scene.gizmo", rect);
}
    #[test]
    fn number_parse_depth_icons_and_conflicts_match_design() {
        // 整数不显示小数点，一位小数保留一位，更多精度保留两位。
        assert_eq!(format_number(3.), "3");
        assert_eq!(format_number(3.2), "3.2");
        assert_eq!(format_number(3.24), "3.24");

        // 输入解析必须接受空串、全角负号，拒绝非数字和非有限值。
        assert_eq!(parse(""), None);
        assert_eq!(parse("−2.5"), Some(-2.5));
        assert_eq!(parse("abc"), None);
        assert_eq!(parse("inf"), None);
        assert_eq!(parse("NaN"), None);

        // A 是根，B 挂在 A 下，C 挂在 B 下；只统计父辈数量。
        let objects = vec![
            serde_json::json!({"id":"a","parent":null}),
            serde_json::json!({"id":"b","parent":"a"}),
            serde_json::json!({"id":"c","parent":"b"}),
        ];
        assert_eq!(object_depth(&objects, &objects[2]), 2);

        // 父 id 不存在时立即停止；互相指向的断链父链也不能无限循环。
        assert_eq!(object_depth(&objects, &serde_json::json!({"id":"x","parent":"missing"})), 1);
        let cycle = vec![
            serde_json::json!({"id":"a","parent":"b"}),
            serde_json::json!({"id":"b","parent":"a"}),
        ];
        assert_eq!(object_depth(&cycle, &cycle[0]), 2);

        // 每种对象类型对应设计稿中的一个固定图标，未知类型回退到立方体。
        assert_eq!(kind_icon("ramp"), "坡道");
        assert_eq!(kind_icon("key"), "钥匙");
        assert_eq!(kind_icon("door"), "门");
        assert_eq!(kind_icon("checkpoint"), "检查点");
        assert_eq!(kind_icon("exit"), "出口");
        assert_eq!(kind_icon("camera"), "相机");
        assert_eq!(kind_icon("model"), "组件包");
        assert_eq!(kind_icon("trigger"), "触发区");
        assert_eq!(kind_icon("character"), "角色");
        assert_eq!(kind_icon("static"), "立方体");
        assert_eq!(kind_icon("other"), "立方体");

        // 只有三个冲突码会被界面提升为冲突。
        assert!(conflict_code(Some("pre VERSION_MISMATCH post")));
        assert!(conflict_code(Some("pre REVISION_CONFLICT post")));
        assert!(conflict_code(Some("pre PROPOSAL_EXPIRED post")));
        assert!(!conflict_code(Some("OTHER_ERROR")));
        assert!(!conflict_code(None));
    }

