//! 本次冒险编辑会话的光照预览。与配方和正式角色槽分开，退出编辑器恢复默认值。
use super::{button, line, tr, tune};
use crate::{
    light_field::Field,
    sky_cycle::{Sky, sample},
};
use eframe::egui::{Pos2, Ui, Vec2};

#[derive(Clone, Copy)]
pub(super) struct Preview {
    expanded: bool,
    hour: u32,
    exposure: u32,
    clouds: u32,
    lantern: u32,
    follow: bool,
    cycling: bool,
}
impl Default for Preview {
    fn default() -> Self {
        Self {
            expanded: false,
            hour: 17,
            exposure: 100,
            clouds: 12,
            lantern: 75,
            follow: false,
            cycling: true,
        }
    }
}
impl Preview {
    pub fn controls(&mut self, ui: &mut Ui, i: usize) {
        let t = |key| tr(i, key);
        ui.add_space(8.);
        if button(ui, t("light_preview"), self.expanded) {
            self.expanded = !self.expanded;
        }
        if !self.expanded {
            return;
        }
        line(ui, t("light_scope"));
        tune(ui, t("hour"), &mut self.hour, 0, 23, 1);
        tune(ui, t("exposure"), &mut self.exposure, 50, 150, 5);
        tune(ui, t("clouds"), &mut self.clouds, 0, 100, 1);
        tune(ui, t("lantern"), &mut self.lantern, 0, 100, 5);
        ui.horizontal_wrapped(|ui| {
            if button(ui, t("cycle"), self.cycling) {
                self.cycling = !self.cycling
            }
            if button(ui, t("beam"), self.follow) {
                self.follow = !self.follow
            }
            if button(ui, t("reset_light"), false) {
                *self = Self {
                    expanded: true,
                    ..Default::default()
                }
            }
        });
    }
    pub fn sky(&self, tick: u64) -> Sky {
        let hour = self.hour as f32
            + if self.cycling {
                crate::sky_cycle::phase(tick)
            } else {
                0.
            };
        let mut sky = sample(hour, self.clouds as f32 * 0.01);
        for c in sky.ambient.iter_mut().chain(sky.sun.iter_mut()) {
            *c *= self.exposure as f32 / 100.;
        }
        sky
    }
    pub fn lantern(&self, field: &mut Field, p: Pos2, dir: Vec2, tick: u64) {
        if self.lantern == 0 {
            return;
        }
        let t = (tick % 600) as f32 * std::f32::consts::TAU / 600.;
        let intensity =
            self.lantern as f32 * 0.01 * (1. + 0.036 * (11. * t).sin() + 0.018 * (31. * t).cos());
        let hue = [3.35, 1.33, 0.23].map(|c| c * intensity);
        field.lamp(
            p,
            if self.follow { 5.8 } else { 3.65 },
            hue,
            self.follow.then_some(dir),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_stops_on_same_tick_and_manual_mode() {
        let mut p = Preview::default();
        assert_eq!(p.sky(128).sun, p.sky(128).sun);
        assert_ne!(p.sky(0).ambient, p.sky(5400).ambient);
        p.cycling = false;
        assert_eq!(p.sky(0).ambient, p.sky(u64::MAX).ambient);
    }
}
