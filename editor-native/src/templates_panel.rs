//! 模板库画板：模板卡、玩法与条件，以及从模板创建副本时的换皮面板。
//! 模板取自随包提供并已核验的清单；没有模板时显示空态，不展示示例模板。
use crate::{
    clip_panel::preview,
    design::{self, ButtonKind, Tone},
    map_copy, state_panel::{self, Content, Picked, Status},
    workflow_panel::{entries, head},
};
use eframe::egui::{self, RichText};

/// 禁用原因的文字颜色：与状态画板原因行同一灰蓝，规则要求原因直接可见。
const REASON_INK: egui::Color32 = egui::Color32::from_rgb(106, 123, 147);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Detail,
    Playing,
    Swapping,
}

/// 一个随包提供并已核验的模板。
pub(crate) struct Template {
    pub name: String,
    /// 封面说明：类型、画幅与是否只读试玩。
    pub caption: String,
    pub version: String,
    pub cover: Option<egui::TextureHandle>,
    pub objective: String,
    pub controls: String,
    pub requirements: String,
    pub rights: String,
}

#[derive(Clone, Copy)]
pub(crate) struct TemplateFacts<'a> {
    pub template: Option<&'a Template>,
    /// 本机是否已具备 3D 模板试玩组件。
    pub playtest_available: bool,
    /// 当前版本是否支持从模板创建工程。
    pub create_available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemplatesIntent {
    /// 去新建页从空白工程开始。
    StartBlank,
    /// 查看本机组件。
    ViewComponents,
}

#[derive(Default)]
pub(crate) struct TemplatesPanel {
    stage: Stage,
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

impl TemplatesPanel {
    /// 绘制整页并返回用户这次的决定。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: TemplateFacts<'_>) -> Option<TemplatesIntent> {
        let mut intent = None;
        if facts.template.is_none() {
            self.stage = Stage::Detail;
        }
        let state = match (facts.template, self.stage) {
            (None, _) => "empty",
            (_, Stage::Playing) => "playing",
            (_, Stage::Swapping) => "swap",
            (_, Stage::Detail) if !facts.playtest_available => "missing",
            _ => "detail",
        };
        record_text("templates.state", state);
        let Some(template) = facts.template else {
            // 空态按状态补稿：左栏说明没有随附模板并提供新建入口，右栏逐条写明哪些能力当前版本尚未提供。
            let content = Content {
                heading: copy.t("states.shared.content"),
                icon: "检查点",
                title: copy.t("templates.ui.empty.banner.1").to_owned(),
                note: Some(copy.t("templates.ui.empty.note.1").to_owned()),
                // 这张稿的脚注属于设计评审说明，生产页面不显示。
                footnote: None,
                dark: false,
                action: (copy.t("templates.ui.empty.action.1"), true),
            };
            // 原因行按设计方键位映射：试玩、从模板创建、换皮采用三条复用现有文案，第四条是评审说明不显示。
            let rows = vec![
                copy.t("templates.ui.play.unavailable").to_owned(),
                copy.t("templates.ui.create.unavailable").to_owned(),
                copy.t("templates.ui.adopt.unavailable").to_owned(),
            ];
            let status = Status {
                heading: copy.t("states.shared.status"),
                pill: (copy.t("states.shared.unavailable"), Tone::Warn),
                rows,
                // 试玩组件接入前「先试玩」不可用；原因已写在右栏各行里。
                button: (copy.t("templates.shared.button.1"), false),
                // 底部两行是评审规范，生产页面按实际状态显示原因行即可。
                notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("states.templates-empty.page");
            return match state_panel::show(ui, content, status) {
                Some(Picked::Action) => Some(TemplatesIntent::StartBlank),
                _ => None,
            };
        };
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.card(ui, copy, template, state, facts, &mut intent)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.mechanics(ui, copy, template, state)).response.rect;
                (left_area, right_area)
            }).inner;
        } else {
            self.card(ui, copy, template, state, facts, &mut intent);
            ui.add_space(12.);
            self.mechanics(ui, copy, template, state);
        }
        intent
    }

    /// 左栏模板卡：封面与说明、试玩或组件提示、试玩与创建入口，面板下方是版本或只读标签。
    fn card(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        template: &Template,
        state: &str,
        facts: TemplateFacts<'_>,
        intent: &mut Option<TemplatesIntent>,
    ) {
        let top = ui.cursor().min;
        let title = if state == "playing" {
            copy.t("templates.state.playing.heading.1").to_owned()
        } else {
            template.name.clone()
        };
        design::panel(ui, |ui| {
            head(ui, &title, |_ui| {});
            record_text("templates.card.title", &title);
            ui.spacing_mut().item_spacing.y = 12.;
            preview(ui, &template.caption, template.cover.as_ref());
            if state == "playing" {
                design::banner(ui, Tone::Info, copy.t("templates.state.playing.banner.1"), copy.t("templates.state.playing.note.1"), |_ui| {});
            } else if state == "missing" {
                design::banner(ui, Tone::Warn, copy.t("templates.state.missing.banner.1"), copy.t("templates.state.missing.note.1"), |ui| {
                    let response = ui.add(design::button(copy.t("templates.state.missing.button.1"), None, ButtonKind::Default));
                    record("templates.components", response.rect);
                    if response.clicked() {
                        *intent = Some(TemplatesIntent::ViewComponents);
                    }
                });
            }
            // 禁用的试玩与创建按钮会带出按钮行，原因各自画在按钮正下方。
            let mut reasons: Vec<(egui::Rect, &'static str, &'static str)> = Vec::new();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let playing = state == "playing";
                let label = if playing { "templates.state.playing.button.1" } else { "templates.shared.button.1" };
                let playable = playing || facts.playtest_available;
                let response = ui.add_enabled(playable, design::button(copy.t(label), Some("播放"), ButtonKind::Primary));
                record("templates.play", response.rect);
                record_text("templates.play.enabled", if playable { "true" } else { "false" });
                if !playable {
                    let _ = response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(copy.t("templates.ui.play.unavailable")).size(12.)); });
                    // 原因带出按钮行：在按钮正下方直接画出，不只放在悬停提示里。
                    reasons.push((response.rect, copy.t("templates.ui.play.unavailable"), "templates.play.reason"));
                }
                if response.clicked() {
                    self.stage = if playing { Stage::Detail } else { Stage::Playing };
                }
                let response = ui.add_enabled(facts.create_available, design::button(copy.t("templates.shared.button.2"), Some("加号"), ButtonKind::Default));
                record("templates.create", response.rect);
                record_text("templates.create.enabled", if facts.create_available { "true" } else { "false" });
                if !facts.create_available {
                    let _ = response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(copy.t("templates.ui.create.unavailable")).size(12.)); });
                    reasons.push((response.rect, copy.t("templates.ui.create.unavailable"), "templates.create.reason"));
                }
                if response.clicked() {
                    self.stage = Stage::Swapping;
                }
            });
            // 规则「禁用原因要在画面可见」：两条原因并排画在各自按钮正下方；试玩原因的
            // 折行宽度限制到创建按钮左侧，互不重叠。
            let max_right = ui.max_rect().right();
            let create_left = reasons.get(1).map(|(rect, _, _)| rect.left());
            for (index, (rect, reason, probe)) in reasons.iter().enumerate() {
                let width = if index == 0 {
                    create_left.map_or(max_right, |left| (left - 8.).min(max_right)) - rect.left()
                } else {
                    max_right - rect.left()
                };
                disabled_reason(ui, *rect, width, reason, probe);
            }
        });
        record_panel(ui, top, "templates.card");
        let pill = if state == "playing" {
            copy.t("templates.shared.pill.1").to_owned()
        } else {
            copy.t("templates.ui.version").replace("{0}", &template.version)
        };
        design::pill(ui, &pill, Tone::Info);
        record_text("templates.pill", &pill);
    }

    /// 右栏玩法与条件；从模板创建副本时追加换皮面板。
    fn mechanics(&self, ui: &mut egui::Ui, copy: map_copy::Copy, template: &Template, state: &str) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            head(ui, copy.t("templates.shared.heading.1"), |_ui| {});
            ui.spacing_mut().item_spacing.y = 12.;
            entries(ui, &[
                (copy.t("templates.shared.label.1"), template.objective.as_str()),
                (copy.t("templates.shared.label.2"), template.controls.as_str()),
                (copy.t("templates.shared.label.3"), template.requirements.as_str()),
                (copy.t("templates.shared.label.4"), template.rights.as_str()),
                (copy.t("templates.shared.label.5"), copy.t("templates.shared.value.5")),
            ]);
        });
        record_panel(ui, top, "templates.mechanics");
        if state == "swap" {
            ui.add_space(12.);
            let top = ui.cursor().min;
            design::panel(ui, |ui| {
                head(ui, copy.t("templates.state.swap.heading.1"), |_ui| {});
                ui.spacing_mut().item_spacing.y = 12.;
                design::banner(ui, Tone::Info, copy.t("templates.state.swap.banner.1"), copy.t("templates.state.swap.note.1"), |_ui| {});
                // 当前外观与候选资源来自换皮提案；提案数据接入前显示未选择。
                entries(ui, &[
                    (copy.t("templates.state.swap.label.1"), "\u{2014}"),
                    (copy.t("templates.state.swap.label.2"), "\u{2014}"),
                    (copy.t("templates.state.swap.label.3"), copy.t("templates.state.swap.value.3")),
                ]);
                // 换皮提案接入前不能采用：按钮行里只有这一个按钮，原因画在它正下方。
                let mut adopt = None;
                ui.horizontal_wrapped(|ui| {
                    let response = ui.add_enabled(false, design::button(copy.t("templates.state.swap.button.1"), Some("对勾"), ButtonKind::Primary));
                    record("templates.adopt", response.rect);
                    record_text("templates.adopt.enabled", "false");
                    let _ = response.clone().on_disabled_hover_ui(|ui| { ui.label(RichText::new(copy.t("templates.ui.adopt.unavailable")).size(12.)); });
                    adopt = Some(response.rect);
                });
                // 规则「禁用原因要在画面可见」：同一条原因画在禁用按钮正下方（字号 12、间距 6），悬停提示保留。
                if let Some(rect) = adopt {
                    disabled_reason(ui, rect, ui.max_rect().right() - rect.left(), copy.t("templates.ui.adopt.unavailable"), "templates.adopt.reason");
                }
            });
            record_panel(ui, top, "templates.reskin");
        }
    }
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static INTENT: std::cell::RefCell<Option<TemplatesIntent>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn record(name: &str, rect: egui::Rect) {
    PROBES.with_borrow_mut(|probes| probes.push((name.to_owned(), rect)));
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
fn record_text(_name: &str, _value: &str) {}

#[cfg(not(test))]
fn record_panel(_ui: &egui::Ui, _top: egui::Pos2, _name: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: egui::Vec2 = egui::vec2(1440., 960.);

    fn template() -> Template {
        Template {
            name: "Beacon Dock".to_owned(),
            caption: "3D exploration \u{b7} landscape \u{b7} read-only preview".to_owned(),
            version: "1".to_owned(),
            cover: None,
            objective: "Find the key, open the gate and reach the exit".to_owned(),
            controls: "Keyboard & mouse / touch".to_owned(),
            requirements: "3D viewport and local playtest component".to_owned(),
            rights: "Review by item".to_owned(),
        }
    }

    fn facts<'a>(template: Option<&'a Template>, playtest: bool, create: bool) -> TemplateFacts<'a> {
        TemplateFacts { template, playtest_available: playtest, create_available: create }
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

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut TemplatesPanel, facts: TemplateFacts<'_>, events: Vec<egui::Event>) {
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

    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut TemplatesPanel, facts: TemplateFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        draw(ctx, size, panel, facts, Vec::new());
        take()
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧；意图在补帧之前读取。
    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut TemplatesPanel, facts: TemplateFacts<'_>, target: egui::Pos2) {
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
    fn empty_state_offers_a_blank_project() {
        // 没有随附模板：只有提示条和新建入口，不画示例模板卡。
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TemplatesPanel::default();
        let facts = facts(None, false, false);
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "empty");
        // 空态用状态补稿：左栏说明与新建入口，右栏四行原因和一个禁用的「先试玩」。
        assert!(probes.iter().all(|(key, _)| !key.starts_with("templates.card") && !key.starts_with("templates.mechanics")), "没有模板时不画模板卡");
        // 状态画板自己的探针与文本在 state_panel 里，这里读出来核对。
        let (state, state_texts) = state_panel::take_probes();
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.1" && value.contains("template")), "原因行写明从模板创建尚未提供");
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "试玩组件接入前「先试玩」不可用");
        // 画出状态画板的分支登记画板标题键。
        assert_eq!(crate::shell::take_board_page(), Some("states.templates-empty.page"));
        let action = rect(&state, "state.action");
        click(&ctx, SIZE, &mut panel, facts, action.center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(TemplatesIntent::StartBlank));
    }

    #[test]
    fn missing_component_keeps_the_template_readable() {
        // 本机缺少试玩组件：提示可查看组件，试玩不可用，玩法与条件照常显示。
        let template = template();
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TemplatesPanel::default();
        let facts = facts(Some(&template), false, false);
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "missing");
        assert_eq!(text(&texts, "templates.card.title"), "Beacon Dock");
        assert_eq!(text(&texts, "templates.pill"), "Template v1");
        assert_eq!(text(&texts, "templates.play.enabled"), "false");
        assert_eq!(text(&texts, "templates.create.enabled"), "false");
        assert!(probes.iter().any(|(key, _)| key == "templates.components"), "缺组件时提供查看本机组件入口");
        assert!(probes.iter().any(|(key, _)| key == "templates.mechanics"), "缺组件时仍显示玩法与条件");
        near(rect(&probes, "templates.mechanics").left() - rect(&probes, "templates.card").right(), 14., "栏间");
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "templates.components").center());
        assert_eq!(INTENT.with_borrow(|slot| *slot), Some(TemplatesIntent::ViewComponents));
    }

    #[test]
    fn disabled_actions_show_reasons_below_the_buttons() {
        // 规则「禁用原因要在画面可见」：缺组件时试玩与创建副本都不可用，
        // 同一条原因各自画在按钮正下方（间距 6、字号 12），不只放在悬停提示里。
        let template = template();
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TemplatesPanel::default();
        let facts = facts(Some(&template), false, false);
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        let play = rect(&probes, "templates.play");
        let create = rect(&probes, "templates.create");
        let play_reason = rect(&probes, "templates.play.reason");
        let create_reason = rect(&probes, "templates.create.reason");
        near(play_reason.top() - play.bottom(), 6., "试玩原因与按钮间距 6");
        near(create_reason.top() - create.bottom(), 6., "创建原因与按钮间距 6");
        assert_eq!(text(&texts, "templates.play.reason"), map_copy::Copy::for_test(0).t("templates.ui.play.unavailable"));
        assert_eq!(text(&texts, "templates.create.reason"), map_copy::Copy::for_test(0).t("templates.ui.create.unavailable"));
        assert_eq!(text(&texts, "templates.play.reason.font"), "12", "禁用原因字号 12");
        assert_eq!(text(&texts, "templates.create.reason.font"), "12", "禁用原因字号 12");
        // 两条原因并排不重叠：试玩原因的宽度限制在创建按钮左侧。
        assert!(play_reason.right() <= create.left() + 0.6, "试玩原因不越过创建按钮左缘");
        assert!(create_reason.left() >= create.left(), "创建原因与创建按钮左对齐");
    }

    #[test]
    fn reskin_adopt_reason_is_visible_below_the_button() {
        // 换皮提案接入前不能采用：原因画在采用按钮正下方（间距 6、字号 12），悬停提示保留。
        let template = template();
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TemplatesPanel::default();
        let facts = facts(Some(&template), true, true);
        let (probes, _) = settle(&ctx, SIZE, &mut panel, facts);
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "templates.create").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "swap");
        let button = rect(&probes, "templates.adopt");
        let reason = rect(&probes, "templates.adopt.reason");
        near(reason.top() - button.bottom(), 6., "原因与按钮间距 6");
        assert_eq!(reason.left(), button.left(), "原因与按钮左对齐");
        assert_eq!(text(&texts, "templates.adopt.reason"), map_copy::Copy::for_test(0).t("templates.ui.adopt.unavailable"));
        assert_eq!(text(&texts, "templates.adopt.reason.font"), "12", "禁用原因字号 12");
    }

    #[test]
    fn playtest_starts_and_stops_in_the_isolated_slot() {
        let template = template();
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TemplatesPanel::default();
        let facts = facts(Some(&template), true, false);
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "detail");
        assert_eq!(text(&texts, "templates.play.enabled"), "true");
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "templates.play").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "playing");
        assert_eq!(text(&texts, "templates.card.title"), "Template playtest");
        assert_eq!(text(&texts, "templates.pill"), "Read-only");
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "templates.play").center());
        let (_, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "detail", "结束试玩回到模板详情");
    }

    #[test]
    fn creating_a_copy_shows_the_reskin_panel() {
        let template = template();
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = TemplatesPanel::default();
        let facts = facts(Some(&template), true, true);
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.create.enabled"), "true");
        click(&ctx, SIZE, &mut panel, facts, rect(&probes, "templates.create").center());
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts);
        assert_eq!(text(&texts, "templates.state"), "swap");
        assert!(probes.iter().any(|(key, _)| key == "templates.reskin"), "创建副本时显示换皮面板");
        assert_eq!(text(&texts, "templates.adopt.enabled"), "false", "换皮提案接入前不能采用");
        assert!(rect(&probes, "templates.reskin").top() > rect(&probes, "templates.mechanics").bottom(), "换皮面板排在玩法之后");
    }

    #[test]
    fn phone_stacks_mechanics_below_the_card() {
        let template = template();
        let mut panel = TemplatesPanel::default();
        let (probes, _) = settle(&egui::Context::default(), egui::vec2(390., 844.), &mut panel, facts(Some(&template), false, false));
        let card = rect(&probes, "templates.card");
        let mechanics = rect(&probes, "templates.mechanics");
        near(card.width(), 390., "模板卡整行宽");
        assert!(mechanics.top() >= card.bottom() + 11., "玩法面板排在模板卡之后");
    }
}
