//! 设计稿 `authoring-3d-ui-20261206-draft.1` 的应用外壳：桌面侧栏与窄屏导航条。
//! 尺寸取自样式表 .sidebar、.project、.nav-label、.nav、.navbtn、.sidefoot，
//! 以及 @media(max-width:780px) 和 #stage[data-device=phone]、[data-device=land] 的覆盖规则。
//! 文字按 CSS 行盒定位：标签行的高度来自行高，字形在行盒内垂直居中。
use crate::{design, icons, map_copy};
use eframe::egui::{self, Color32, RichText, Stroke};
use std::{collections::BTreeMap, sync::Arc, sync::OnceLock};

const SIDEBAR: Color32 = Color32::from_rgb(249, 251, 255);
const PROJECT_INK: Color32 = Color32::from_rgb(34, 91, 193);
const PROJECT_FILL: Color32 = Color32::from_rgb(228, 239, 255);
const LABEL: Color32 = Color32::from_rgb(93, 114, 139);
const NAV_INK: Color32 = Color32::from_rgb(67, 91, 119);
const NAV_HOVER: Color32 = Color32::from_rgb(240, 245, 252);
const NAV_CURRENT_FILL: Color32 = Color32::from_rgb(231, 239, 254);
const NAV_CURRENT_INK: Color32 = Color32::from_rgb(23, 79, 182);
const FOOT_INK: Color32 = Color32::from_rgb(92, 114, 138);
const FOOT_DOT: Color32 = Color32::from_rgb(40, 136, 117);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Create,
    Templates,
    Scene,
    Imports,
    Workflow,
    Chat,
    Tuning,
    Evidence,
    Capture,
    Clip,
    Publish,
}

impl Place {
    pub(crate) const ALL: [Place; 11] = [
        Self::Create,
        Self::Templates,
        Self::Scene,
        Self::Imports,
        Self::Workflow,
        Self::Chat,
        Self::Tuning,
        Self::Evidence,
        Self::Capture,
        Self::Clip,
        Self::Publish,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Templates => "templates",
            Self::Scene => "scene",
            Self::Imports => "imports",
            Self::Workflow => "workflow",
            Self::Chat => "chat",
            Self::Tuning => "tuning",
            Self::Evidence => "evidence",
            Self::Capture => "capture",
            Self::Clip => "clip",
            Self::Publish => "publish",
        }
    }

    fn probe(self) -> &'static str {
        match self {
            Self::Create => "nav.create",
            Self::Templates => "nav.templates",
            Self::Scene => "nav.scene",
            Self::Imports => "nav.imports",
            Self::Workflow => "nav.workflow",
            Self::Chat => "nav.chat",
            Self::Tuning => "nav.tuning",
            Self::Evidence => "nav.evidence",
            Self::Capture => "nav.capture",
            Self::Clip => "nav.clip",
            Self::Publish => "nav.publish",
        }
    }

    /// 设计稿 screens 对象里每个画板的图标键，对应 icons.rs 里的中文名。
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Create => "加号",
            Self::Templates => "叠层",
            Self::Scene => "立方体",
            Self::Imports => "文件夹",
            Self::Workflow => "节点",
            Self::Chat => "对话",
            Self::Tuning => "滑杆",
            Self::Evidence => "历史",
            Self::Capture => "相机",
            Self::Clip => "影片",
            Self::Publish => "组件包",
        }
    }
}

pub(crate) struct ShellState<'a> {
    pub project: &'a str,
    /// 2D、2.5D 或 3D。
    pub dimension: &'a str,
    pub current: Place,
    pub copy: map_copy::Copy,
}

pub(crate) fn text(copy: map_copy::Copy, key: &str) -> &'static str {
    static TABLE: OnceLock<BTreeMap<String, [String; 7]>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            serde_json::from_str(include_str!("map_locales/app_shell.json")).expect("embedded app shell copy")
        })
        .get(key)
        .map_or("", |row| row[copy.locale()].as_str())
}

thread_local! {
    /// 当前帧页面画出的状态画板标题键（states.*.page）。
    static BOARD_PAGE: std::cell::RefCell<Option<&'static str>> = const { std::cell::RefCell::new(None) };
}

/// 页面在画出状态画板时登记画板标题键；工作区栏在下一帧换成「标题在上、说明在下」的抬头。
pub(crate) fn set_board_page(key: &'static str) {
    BOARD_PAGE.with_borrow_mut(|slot| *slot = Some(key));
}

/// 取走本帧登记的画板标题键。
pub(crate) fn take_board_page() -> Option<&'static str> {
    BOARD_PAGE.with_borrow_mut(|slot| slot.take())
}

/// 单行文本；超出可用宽度时逐字符截断并补省略号。style 用同一样式重建文本。
pub(crate) fn line(ui: &egui::Ui, text: &str, style: impl Fn(&str) -> RichText, max_width: f32) -> Arc<egui::Galley> {
    let build = |value: &str| -> Arc<egui::Galley> {
        let widget: egui::WidgetText = style(value).into();
        widget.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
    };
    let mut galley = build(text);
    if galley.size().x <= max_width {
        return galley;
    }
    let mut kept = text.to_owned();
    while kept.pop().is_some() {
        galley = build(&format!("{kept}…"));
        if galley.size().x <= max_width {
            break;
        }
    }
    galley
}

/// 把单行文本放进指定的 CSS 行盒，字形垂直居中、左对齐。
pub(crate) fn paint_line(painter: &egui::Painter, box_rect: egui::Rect, galley: &Arc<egui::Galley>) {
    let pos = egui::pos2(box_rect.left(), box_rect.center().y - galley.size().y / 2.);
    painter.galley(pos, galley.clone(), Color32::PLACEHOLDER);
}

#[derive(Clone, Copy)]
struct Metrics {
    /// None 表示宽度随文字内容。
    width: Option<f32>,
    min_height: f32,
    font: f32,
    icon: f32,
}

/// 导航按钮：内边距 5px 8px，图标与文字间距 9；悬停与当前页样式取自样式表。
fn nav_button(ui: &mut egui::Ui, place: Place, state: &ShellState<'_>, metrics: Metrics) -> Option<Place> {
    let current = state.current == place;
    let ink = if current { NAV_CURRENT_INK } else { NAV_INK };
    // 设计稿的示例工程是 3D；2D 工程的场景页标题按维度替换，其余导航不变。
    let key = match (place, state.dimension) {
        (Place::Scene, "2D" | "2.5D") => "shell.nav.scene2d".to_owned(),
        _ => format!("shell.nav.{}", place.id()),
    };
    let title = text(state.copy, &key);
    let galley = line(
        ui,
        title,
        |value| RichText::new(value).size(metrics.font).color(ink),
        metrics.width.unwrap_or(4096.) - 16. - metrics.icon - 9.,
    );
    let height = metrics.min_height.max(metrics.icon + 10.);
    let width = metrics.width.unwrap_or(16. + metrics.icon + 9. + galley.size().x);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let fill = if current {
        NAV_CURRENT_FILL
    } else if response.hovered() {
        NAV_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, 7, fill);
    }
    let icon = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 8., rect.center().y - metrics.icon / 2.),
        egui::vec2(metrics.icon, metrics.icon),
    );
    icons::paint(painter, icon, place.icon(), ink);
    let label_box = egui::Rect::from_min_max(egui::pos2(icon.right() + 9., rect.top()), rect.max);
    paint_line(painter, label_box, &galley);
    if response.has_focus() {
        painter.rect_stroke(rect.expand(2.), 9, Stroke::new(2., design::BLUE), egui::StrokeKind::Inside);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), current, title));
    record(place.probe(), rect);
    if current {
        record("nav.current", rect);
    }
    response.clicked().then_some(place)
}

/// .project：33px 图标块与两行文字（13px 名称、10px「本机工程 · 维度」），整体高 34.5。
/// 外边距 2 加内边距 2，图标从侧栏内容区向右 4 px 处开始。
fn project_block(ui: &mut egui::Ui, state: &ShellState<'_>) {
    let (block, _) = ui.allocate_exact_size(egui::vec2(164., 34.5), egui::Sense::hover());
    record("project.block", block);
    let painter = ui.painter();
    let icon = egui::Rect::from_min_size(
        egui::pos2(block.left() + 4., block.top() + (34.5 - 33.) / 2.),
        egui::vec2(33., 33.),
    );
    painter.rect_filled(icon, 8, PROJECT_FILL);
    let glyph = egui::Rect::from_center_size(icon.center(), egui::vec2(17., 17.));
    icons::paint(painter, glyph, "立方体", PROJECT_INK);
    record("project.icon", icon);
    let text_left = icon.right() + 9.;
    let width = block.right() - text_left - 4.;
    let name = line(
        ui,
        state.project,
        |value| RichText::new(value).size(13.).strong().color(design::INK),
        width,
    );
    let row = egui::Rect::from_min_size(egui::pos2(text_left, block.top()), egui::vec2(width, 19.5));
    paint_line(painter, row, &name);
    let local = text(state.copy, "shell.local").replace("{0}", state.dimension);
    let detail = line(ui, &local, |value| RichText::new(value).size(10.).color(design::MUTED), width);
    let row = egui::Rect::from_min_size(egui::pos2(text_left, block.top() + 19.5), egui::vec2(width, 15.));
    paint_line(painter, row, &detail);
}

/// .sidefoot：前置 6px 圆点，10px 文字，行高 15，左右内边距 4，上方留 13。
fn sidefoot(ui: &mut egui::Ui, state: &ShellState<'_>) {
    let (row, _) = ui.allocate_exact_size(egui::vec2(164., 15.), egui::Sense::hover());
    let foot = egui::Rect::from_min_size(egui::pos2(row.left() + 4., row.top()), egui::vec2(160., 15.));
    record("sidefoot", foot);
    let painter = ui.painter();
    painter.circle_filled(egui::pos2(foot.left() + 3., foot.center().y), 3., FOOT_DOT);
    let stored = text(state.copy, "shell.stored");
    let galley = line(ui, stored, |value| RichText::new(value).size(10.).color(FOOT_INK), foot.width() - 13.);
    let label = egui::Rect::from_min_size(egui::pos2(foot.left() + 13., foot.top()), egui::vec2(147., 15.));
    paint_line(painter, label, &galley);
    ui.add_space(13.);
}

/// 桌面侧栏：宽 184、内边距 15px 10px，右侧 1px 分隔线。返回被点击的导航目标。
pub(crate) fn sidebar(ui: &mut egui::Ui, state: ShellState<'_>) -> Option<Place> {
    let mut clicked = None;
    let area = egui::Panel::left("app-sidebar")
        .exact_size(184.)
        .resizable(false)
        .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(egui::Margin::symmetric(10, 15)))
        .show(ui, |ui| {
            // 间距全部按样式表逐项给出，不沿用控件的默认行距。
            ui.spacing_mut().item_spacing = egui::vec2(0., 0.);
            project_block(ui, &state);
            ui.add_space(20.);
            let (row, _) = ui.allocate_exact_size(egui::vec2(164., 15.), egui::Sense::hover());
            let label = egui::Rect::from_min_size(egui::pos2(row.left() + 8., row.top()), egui::vec2(156., 15.));
            record("nav.label", label);
            let workspace = text(state.copy, "shell.workspace");
            let galley = line(ui, workspace, |value| RichText::new(value).size(10.).color(LABEL), 156.);
            paint_line(ui.painter(), label, &galley);
            ui.add_space(5.);
            for (index, place) in Place::ALL.into_iter().enumerate() {
                if index > 0 {
                    ui.add_space(2.);
                }
                clicked = clicked.or_else(|| {
                    nav_button(
                        ui,
                        place,
                        &state,
                        Metrics { width: Some(164.), min_height: 34., font: 13., icon: 15. },
                    )
                });
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| sidefoot(ui, &state));
        });
    record("sidebar", area.response.rect);
    let edge = area.response.rect.right() - 0.5;
    ui.painter().vline(edge, area.response.rect.y_range(), Stroke::new(1., design::LINE));
    clicked
}

fn strip_for(ui: &mut egui::Ui, state: ShellState<'_>, phone: bool) -> Option<Place> {
    let padding = if phone { 4. } else { 6. };
    let metrics = if phone {
        Metrics { width: None, min_height: 44., font: 11., icon: 15. }
    } else {
        Metrics { width: None, min_height: 32., font: 11., icon: 15. }
    };
    let mut clicked = None;
    let area = egui::Frame::new()
        .fill(SIDEBAR)
        .inner_margin(egui::Margin::symmetric(padding as i8, padding as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::horizontal().id_salt("app-nav-scroll").show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    for place in Place::ALL {
                        clicked = clicked.or_else(|| nav_button(ui, place, &state, metrics));
                    }
                });
            });
        })
        .response;
    record("strip", area.rect);
    ui.painter().hline(area.rect.x_range(), area.rect.bottom() - 0.5, Stroke::new(1., design::LINE));
    clicked
}

/// 窄屏导航条：Android 竖屏与横屏用 4px 内边距、44px 触控高度；桌面窄窗用 780px 以下的规则。
pub(crate) fn strip(ui: &mut egui::Ui, state: ShellState<'_>) -> Option<Place> {
    strip_for(ui, state, cfg!(target_os = "android"))
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(&'static str, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record(name: &'static str, rect: egui::Rect) {
    PROBES.with_borrow_mut(|probes| probes.push((name, rect)));
}

#[cfg(not(test))]
fn record(_name: &'static str, _rect: egui::Rect) {}

#[cfg(test)]
fn take_probes() -> Vec<(&'static str, egui::Rect)> {
    PROBES.with_borrow_mut(std::mem::take)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect<'a>(probes: &'a [(&'static str, egui::Rect)], name: &str) -> egui::Rect {
        probes
            .iter()
            .rev()
            .find(|(key, _)| *key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}；已有探针 {:?}", probes.iter().map(|(key, _)| *key).collect::<Vec<_>>()))
            .1
    }

    fn near(actual: f32, expected: f32, what: &str) {
        assert!((actual - expected).abs() < 0.6, "{what}: {actual} ≠ {expected}");
    }

    fn render(size: egui::Vec2, project: &str, phone: Option<bool>) -> Vec<(&'static str, egui::Rect)> {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| {
            for kind in [egui::TextStyle::Heading, egui::TextStyle::Body, egui::TextStyle::Button] {
                style
                    .text_styles
                    .insert(kind, egui::FontId::new(13., egui::FontFamily::Proportional));
            }
            style.spacing.item_spacing = egui::vec2(8., 8.);
        });
        let copy = map_copy::Copy::for_test(0);
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    let state = ShellState { project, dimension: "3D", current: Place::Scene, copy };
                    match phone {
                        Some(phone) => {
                            strip_for(ui, state, phone);
                        }
                        None => {
                            sidebar(ui, state);
                        }
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE.fill(design::PAPER))
                        .show(ui, |_| ());
                });
            },
        )
        .drop_without_applying_deltas();
        take_probes()
    }

    #[test]
    fn desktop_sidebar_follows_the_stylesheet() {
        // 1440×960：侧栏 184；工程图标 (14, 15.75)；标签行 69.5；导航从 89.5 起，每项 34 高、间隔 2。
        let probes = render(egui::vec2(1440., 960.), "Foghorn Station", None);
        let panel = rect(&probes, "sidebar");
        near(panel.width(), 184., "侧栏宽");
        near(panel.height(), 960., "侧栏高");
        let icon = rect(&probes, "project.icon");
        near(icon.left(), 14., "工程图标左");
        near(icon.top(), 15.75, "工程图标顶");
        near(icon.width(), 33., "工程图标宽");
        near(rect(&probes, "nav.label").top(), 69.5, "导航标签顶");
        near(rect(&probes, "nav.label").left(), 18., "导航标签左");
        let first = rect(&probes, "nav.create");
        near(first.top(), 89.5, "首个导航顶");
        near(first.left(), 10., "首个导航左");
        near(first.width(), 164., "导航宽");
        for (index, place) in Place::ALL.into_iter().enumerate() {
            let button = rect(&probes, &format!("nav.{}", place.id()));
            near(button.top(), 89.5 + index as f32 * 36., "导航顶");
            near(button.height(), 34., "导航高");
        }
        assert_eq!(rect(&probes, "nav.current"), rect(&probes, "nav.scene"));
        let foot = rect(&probes, "sidefoot");
        near(foot.bottom(), 945., "底部说明底边");
        near(foot.height(), 15., "底部说明行高");
        near(foot.left(), 14., "底部说明左");
    }

    #[test]
    fn long_project_name_stays_on_one_line() {
        let probes = render(egui::vec2(1440., 960.), &"很长的工程名".repeat(30), None);
        near(rect(&probes, "project.block").height(), 34.5, "工程块高");
        near(rect(&probes, "nav.label").top(), 69.5, "导航标签顶");
    }

    #[test]
    fn narrow_strips_are_horizontal() {
        // Android 竖屏与横屏：内边距 4、按钮高 44，条高 52；桌面窄窗：内边距 6、按钮高 32。
        for size in [egui::vec2(390., 844.), egui::vec2(844., 390.)] {
            let probes = render(size, "Foghorn Station", Some(true));
            near(rect(&probes, "strip").height(), 52., "手机导航条高");
            near(rect(&probes, "nav.create").height(), 44., "手机导航高");
            let (first, second) = (rect(&probes, "nav.create"), rect(&probes, "nav.templates"));
            assert!(second.left() > first.left() && (second.top() - first.top()).abs() < 0.6, "横向排列");
            let hidden = probes.iter().all(|(key, _)| *key != "project.icon" && *key != "sidefoot");
            assert!(hidden, "隐藏工程块与底部说明");
        }
        let probes = render(egui::vec2(700., 800.), "Foghorn Station", Some(false));
        near(rect(&probes, "strip").height(), 44., "窄窗导航条高");
        near(rect(&probes, "nav.create").height(), 32., "窄窗导航高");
    }
}