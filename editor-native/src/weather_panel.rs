//! 天气配置只修改调用方提供的草稿；保存和预览由上层负责。
use crate::{
    design::{self, ButtonKind},
    weather::Settings,
    weather_copy::tr,
    weather_profile::Profile,
};
use eframe::egui::{self, Ui, vec2};

#[derive(Default)]
pub(crate) struct Panel {
    expanded: bool,
    region: Option<usize>,
}

fn button(ui: &mut Ui, text: &str, selected: bool) -> bool {
    ui.add(
        design::button(
            text,
            None,
            if selected {
                ButtonKind::Primary
            } else {
                ButtonKind::Default
            },
        )
        .min_size(vec2(44., 44.)),
    )
    .clicked()
}

// 共享设计按钮不支持换行；此处沿用其蓝白配色、字号和圆角以容纳长区域名。
fn region_button(ui: &mut Ui, text: &str, selected: bool) -> bool {
    let enabled = ui.is_enabled();
    let width = ui.available_width().max(44.);
    let mut font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_default();
    font.size = 13.;
    let galley = ui.painter().layout(
        text.to_owned(),
        font,
        egui::Color32::PLACEHOLDER,
        (width - 22.).max(1.),
    );
    let size = vec2(width, (galley.size().y + 12.).max(44.));
    let (rect, response) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let (mut ink, mut fill, mut border) = if selected {
        let blue = if hovered {
            egui::Color32::from_rgb(25, 79, 172)
        } else {
            egui::Color32::from_rgb(34, 95, 210)
        };
        (design::PAPER, blue, blue)
    } else {
        (
            design::INK,
            if hovered {
                egui::Color32::from_rgb(242, 247, 255)
            } else {
                design::PAPER
            },
            if hovered {
                egui::Color32::from_rgb(145, 175, 230)
            } else {
                egui::Color32::from_rgb(212, 224, 238)
            },
        )
    };
    if !enabled {
        let fade = |c: egui::Color32| {
            egui::Color32::from_rgb(
                (f32::from(c.r()) * 0.58 + 255. * 0.42).round() as u8,
                (f32::from(c.g()) * 0.58 + 255. * 0.42).round() as u8,
                (f32::from(c.b()) * 0.58 + 255. * 0.42).round() as u8,
            )
        };
        ink = fade(ink);
        fill = fade(fill);
        border = fade(border);
    }
    ui.painter().rect_filled(rect, 8, fill);
    ui.painter().rect_stroke(
        rect,
        8,
        egui::Stroke::new(1., border),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2., galley, ink);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.),
            10,
            egui::Stroke::new(1., design::BLUE),
            egui::StrokeKind::Outside,
        );
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, text));
    response.clicked()
}

// 数值先编辑局部副本，只有实际操作才写回；单纯显示不会创建区域覆盖。
fn tune(ui: &mut Ui, label: &str, value: &mut i32, min: i32, max: i32) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        ui.strong(value.to_string());
    });
    let before = *value;
    ui.horizontal_wrapped(|ui| {
        if button(ui, "−", false) {
            *value = value.saturating_sub(1).clamp(min, max);
        }
        let width = (ui.available_width() - 44. - ui.spacing().item_spacing.x).clamp(44., 240.);
        ui.add_sized(
            [width, 44.],
            egui::Slider::new(&mut *value, min..=max)
                .clamping(egui::SliderClamping::Edits)
                .show_value(false),
        );
        if button(ui, "+", false) {
            *value = value.saturating_add(1).clamp(min, max);
        }
    });
    *value != before
}

impl Panel {
    pub(crate) fn controls(
        &mut self,
        ui: &mut Ui,
        i: usize,
        regions: &[String],
        profile: &mut Profile,
    ) {
        let t = |key| tr(i, key);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 44.;
            ui.add_space(8.);
            if button(ui, t("weather"), self.expanded) {
                self.expanded = !self.expanded;
            }
            if !self.expanded {
                return;
            }

            // 区域列表改变时只修正面板选择，不触碰任何已保存的覆盖。
            let count = regions.len().min(profile.zones.len());
            if self.region.is_some_and(|index| index >= count) {
                self.region = None;
            }
            if count > 0 {
                ui.label(t("region"));
                if button(ui, t("all"), self.region.is_none()) {
                    self.region = None;
                }
                for (index, name) in regions.iter().take(count).enumerate() {
                    // 独占一行并允许换行，长区域名不会挤掉相邻控件。
                    if region_button(ui, name, self.region == Some(index)) {
                        self.region = Some(index);
                    }
                }
            }

            if let Some(index) = self.region {
                if button(ui, t("inherit"), profile.zones[index].is_none()) {
                    profile.zones[index] = None;
                }
            }
            let inherited = self
                .region
                .is_some_and(|index| profile.zones[index].is_none());
            let mut value = self
                .region
                .and_then(|index| profile.zones[index])
                .unwrap_or(profile.global);
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                for (mode, key) in [
                    (0, "auto"),
                    (1, "clear"),
                    (2, "cloudy"),
                    (3, "rain"),
                    (4, "storm"),
                    (5, "snow"),
                    (6, "fog"),
                ] {
                    if button(ui, t(key), !inherited && value.mode == mode) {
                        // 即使模式相同，显式点击也会为区域建立独立覆盖。
                        value.mode = mode;
                        changed = true;
                    }
                }
            });

            let mut strength = i32::from(value.strength);
            if tune(ui, t("strength"), &mut strength, 0, 100) {
                value.strength = strength as u8;
                changed = true;
            }
            let mut wind = i32::from(value.wind);
            if tune(ui, t("wind"), &mut wind, -100, 100) {
                value.wind = wind as i8;
                changed = true;
            }
            if value.mode == 0 {
                let mut period = i32::from(value.period);
                if tune(ui, t("period"), &mut period, 15, 300) {
                    value.period = period as u16;
                    changed = true;
                }
            }
            if matches!(value.mode, 0 | 4) {
                ui.label(t("lightning"));
                ui.horizontal_wrapped(|ui| {
                    if button(ui, t("off"), !value.lightning) {
                        value.lightning = false;
                        changed = true;
                    }
                    if button(ui, t("on"), value.lightning) {
                        value.lightning = true;
                        changed = true;
                    }
                });
            }

            let reset = button(ui, t("reset"), false);
            if reset {
                // 全局恢复默认；区域移除覆盖并重新沿用全局。
                if let Some(index) = self.region {
                    profile.zones[index] = None;
                } else {
                    profile.global = Settings::default();
                }
            } else if changed && value.valid() {
                if let Some(index) = self.region {
                    profile.zones[index] = Some(value);
                } else {
                    profile.global = value;
                }
            }
            ui.add(egui::Label::new(t("scope")).wrap());
        });
    }
}
