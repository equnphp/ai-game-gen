//! 从当前对局投影爆点、队伍比分与拆除进度；雷达只显示已知地形、自己和目标。
use super::*;
use combat::mission::{DEFUSE, Mission, ResultKind};
impl Run {
    pub(super) fn objective(&self) -> Option<&Mission> {
        self.battle.as_ref()?.mission.as_ref()
    }
    pub(super) fn terminal(&self) -> bool {
        if let Some(m) = self.objective() {
            m.outcome.is_some()
        } else {
            self.completed() || self.dead() || self.tick >= 3600
        }
    }
    pub(super) fn objective_map(&self, p: &egui::Painter, r: Rect, i: usize, interact: Rect) {
        let Some(m) = self.objective() else { return };
        let hot = Color32::from_rgb(255, 117, 64);
        let teal = Color32::from_rgb(96, 245, 215);
        let panel = Color32::from_black_alpha(196);
        let ink = Color32::WHITE;
        let text = |at: Pos2, s: &str, size: f32, c| {
            p.text(at, Align2::CENTER_CENTER, s, FontId::proportional(size), c);
        };
        let zh = matches!(i, 1 | 2);
        let live = m.deadline.is_some();
        let code = ["A", "B"][m.index];
        let label = if live {
            if zh { "已安放" } else { "PLANTED" }
        } else if m.planting() {
            if zh { "安放中" } else { "PLANTING" }
        } else if zh {
            "防守"
        } else {
            "DEFEND"
        };
        let msg = if live || m.planting() {
            format!(
                "{}  ·  {}   {:.0} m",
                code,
                label,
                math::length(math::sub(self.position, m.site()))
            )
        } else {
            format!("{}  ·  A / B", label)
        };
        let mid = r.center_top() + Vec2::new(0., if r.width() > 742. { 70. } else { 36. });
        p.rect_filled(Rect::from_center_size(mid, Vec2::new(172., 29.)), 7., panel);
        text(
            mid,
            &msg,
            13.,
            if live || m.planting() { hot } else { teal },
        );
        let size = (r.height() - 240.).clamp(66., 108.);
        let radar = Rect::from_min_size(r.left_top() + Vec2::new(20., 99.), Vec2::splat(size));
        let span = self
            .scene
            .objects
            .iter()
            .find(|o| o.kind == "range-floor")
            .and_then(|o| combat::bounds(o).ok())
            .map(|[lo, hi]| (hi[0] - lo[0]).max(hi[2] - lo[2]))
            .unwrap_or(48.);
        let point = |v: [f32; 3]| radar.center() + Vec2::new(v[0], v[2]) * ((size - 10.) / span);
        p.rect_filled(radar, 8., panel);
        for o in &self.scene.objects {
            if matches!(o.kind.as_str(), "range-wall" | "range-cover")
                && let Ok([a, b]) = combat::bounds(o)
            {
                let mut block = Rect::from_two_pos(point(a), point(b));
                block.max = block.max.max(block.min + Vec2::splat(1.));
                p.rect_filled(block, 0., Color32::from_gray(116));
            }
        }
        for (n, at) in m.sites.iter().enumerate() {
            let pos = point(*at);
            let c = if live && m.index == n { hot } else { ink };
            p.circle_filled(pos, 7.5, Color32::from_black_alpha(220));
            text(pos, ["A", "B"][n], 12., c);
        }
        let pos = point(self.position);
        let (s, c) = (self.yaw as f32 / 100.).to_radians().sin_cos();
        p.circle_filled(pos, 3.6, teal);
        p.line_segment([pos, pos + Vec2::new(s, -c) * 10.], Stroke::new(2., teal));
        if live && m.in_reach && m.outcome.is_none() {
            p.rect_filled(interact, 10., panel);
            text(
                interact.center(),
                if zh { "长按拆弹" } else { "HOLD · DEFUSE" },
                14.,
                teal,
            );
            let mut bar = interact.shrink(6.);
            bar.min.y = bar.max.y - 4.;
            p.rect_filled(bar, 2., Color32::DARK_GRAY);
            bar.max.x = bar.min.x + bar.width() * m.progress as f32 / DEFUSE as f32;
            p.rect_filled(bar, 2., teal);
        }
    }
}

impl Mission {
    pub(super) fn result_text(&self, i: usize) -> &'static str {
        use ResultKind::*;
        let zh = matches!(i, 1 | 2);
        match self.outcome {
            Some(Cleared) => {
                if zh {
                    "进攻方全灭"
                } else {
                    "Raiders eliminated"
                }
            }
            Some(Defused) => {
                if zh {
                    "拆弹成功"
                } else {
                    "Bomb defused"
                }
            }
            Some(Held) => {
                if zh {
                    "防守成功"
                } else {
                    "Sites held"
                }
            }
            Some(Fallen) => {
                if zh {
                    "防守方阵亡"
                } else {
                    "Defender down"
                }
            }
            _ => {
                if zh {
                    "爆点失守"
                } else {
                    "Site destroyed"
                }
            }
        }
    }
}
