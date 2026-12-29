//! 台面战斗的可见状态全部来自上次提交。蓄力标志、斩击和受击使用与逻辑相同的有效期。
use super::*;
use gameplay::deck_guard::Phase;

impl Cam {
    fn slash(&self, feet: [i32; 3], direction: i8, range: f64, color: Color32) {
        // 在世界平面画刀锋，斜视镜头下也保持挥砍朝向和距离。
        let arc = |radius: f64, t: f64| {
            self.point([
                f64::from(feet[0]) + radius * range * t.cos() * f64::from(direction),
                f64::from(feet[1]) + 320. + radius * 420. * t.sin(),
                f64::from(feet[2]),
            ])
        };
        for i in 0..14 {
            let t = i as f64 / 14.;
            let a = t * 2.1 - 0.95;
            let b = a + 2.1 / 14.;
            let outer = [arc(1., a), arc(1., b)];
            self.p.add(Shape::convex_polygon(
                vec![
                    arc(0.65 + 0.27 * t, a),
                    outer[0],
                    outer[1],
                    arc(0.65 + 0.27 * t, b),
                ],
                color.gamma_multiply(0.7),
                Stroke::NONE,
            ));
            self.p.line_segment(outer, Stroke::new(2., color));
        }
        self.p
            .line_segment([arc(0.18, 0.), arc(0.95, 0.)], Stroke::new(2., WHITE));
    }
    fn sparks(&self, p: Pos2, step: f32, t: u16) {
        for i in 0..7 {
            let a = i as f32 * 0.898 + 0.31;
            let unit = vec2(a.cos(), a.sin());
            let point = p + unit * (0.2 + f32::from(t) * 0.05) * step;
            self.p.line_segment(
                [point, point + unit * step * 0.18],
                Stroke::new(1.65, if i % 2 == 0 { GOLD } else { WHITE }),
            );
        }
    }
    pub(super) fn sentries(&self, r: &platform::Rules, s: &platform::State) {
        let (Some(config), Some(fight)) = (&r.combat, &s.battle) else {
            return;
        };
        let size = (self.scale * 640.).clamp(25., 59.);
        for enemy in &fight.enemies {
            let g = &enemy.guard;
            let foot = enemy.foot(r, s.tick);
            let feet = self.point(foot.map(f64::from));
            let dir = f32::from(g.facing);
            let at = |x: f32, y: f32| feet + vec2(x * dir, -y) * size;
            let line = |a, b, w: f32, c| {
                self.p.line_segment([a, b], Stroke::new(w * size, c));
            };
            if g.phase == Phase::Dead {
                line(at(-0.22, 0.09), at(0.19, 0.04), 0.095, NAVY);
                line(at(-0.18, 0.04), at(0.13, 0.18), 0.07, RED);
                continue;
            }
            let braced = enemy.braced();
            if enemy.clash() > 0 {
                self.sparks(at(0.4, 0.58), size, u16::from(5 - enemy.clash()));
            }
            let hurt = g.phase == Phase::Hurt;
            let attack = g.phase == Phase::Active;
            let prep = !braced && g.phase == Phase::Windup;
            let wave = if !braced && matches!(g.phase, Phase::Patrol | Phase::Chase) {
                (g.ticks as f32 * 0.29).sin()
            } else {
                0.
            };
            let lean = if hurt {
                -0.14
            } else if attack {
                0.17
            } else if prep {
                -0.06
            } else {
                0.
            };
            let y = 0.68 + wave.abs() * 0.035 - if prep { 0.10 } else { 0. };
            let coat = if hurt {
                GOLD
            } else {
                Color32::from_rgb(177, 52, 67)
            };
            let hip = at(0., 0.35);
            let chest = at(lean, y);
            let head = at(lean, y + 0.16);
            self.p.add(Shape::ellipse_filled(
                feet,
                vec2(size * 0.34, size * 0.09),
                Color32::from_black_alpha(65),
            ));
            for sign in [-1., 1.] {
                let leg = sign * wave;
                let knee = at(0.05 + leg * 0.15, 0.21);
                let boot = at(sign * 0.15 + leg * 0.20, 0.04 + leg.max(0.) * 0.09);
                line(hip, knee, 0.16, NAVY);
                line(knee, boot, 0.14, INK);
            }
            line(hip, chest, 0.37, INK);
            line(at(0., 0.44), chest, 0.29, coat);
            line(at(-0.19, 0.47), at(0.19, 0.47), 0.068, GOLD);
            self.p.circle_filled(head, 0.215 * size, INK);
            self.p
                .circle_filled(head - vec2(0., 0.035 * size), 0.18 * size, coat);
            line(
                at(lean - 0.11, y + 0.14),
                at(lean + 0.20, y + 0.14),
                0.12,
                INK,
            );
            line(
                at(lean + 0.06, y + 0.14),
                at(lean + 0.15, y + 0.14),
                0.045,
                WHITE,
            );
            let fist = if braced {
                at(0.31, 0.41)
            } else if prep {
                at(-0.20, 0.84)
            } else if attack {
                at(0.56, 0.5)
            } else {
                at(0.29, 0.44)
            };
            line(chest, fist, 0.125, NAVY);
            let tip = if braced {
                at(0.38, 1.11)
            } else if prep {
                at(-0.56, 1.22)
            } else if attack {
                at(1.2, 0.50)
            } else {
                at(0.43, 0.94)
            };
            if braced {
                // 金色格挡弧只在实际防御窗口内可见，反击仍有独立的前摇预警。
                line(at(0.35, 0.21), at(0.52, 0.55), 0.08, GOLD);
                line(at(0.52, 0.55), at(0.35, 0.89), 0.08, GOLD);
            }
            line(fist, tip, 0.105, INK);
            line(fist, tip, 0.065, if prep { GOLD } else { WHITE });
            self.p.circle_filled(fist, size * 0.09, coat);
            if attack {
                self.slash(foot, g.facing, 800., RED)
            }
            if hurt {
                self.sparks(chest, size, g.ticks)
            }
            let bar = Rect::from_center_size(at(0., 1.24), vec2(size * 1.03, 4.));
            self.p.rect_filled(bar.expand(1.), 2, INK);
            self.p.rect_filled(
                Rect::from_min_size(
                    bar.min,
                    vec2(
                        bar.width() * f32::from(g.hp) / f32::from(config.enemy_health),
                        4.,
                    ),
                ),
                1,
                RED,
            );
            if prep {
                let p = at(0., 1.72);
                self.p.circle_filled(p, 8., INK);
                self.p.text(
                    p,
                    egui::Align2::CENTER_CENTER,
                    "!",
                    egui::FontId::proportional(14.),
                    GOLD,
                );
            }
        }
    }
    pub(super) fn strike(
        &self,
        r: &platform::Rules,
        s: &platform::State,
        pose: gameplay::sword_pose::SwordPose,
        shoulder: Pos2,
    ) {
        let (Some(c), Some(b)) = (&r.combat, &s.battle) else {
            return;
        };
        let size = (self.scale * 550.).clamp(22., 52.);
        let pos = self.point(s.foot.map(f64::from));
        let center = pos - vec2(0., size * 0.51);
        if b.shield > 0 {
            self.p.circle_stroke(
                center,
                size * 0.67,
                Stroke::new(2., if b.stun > 0 { GOLD } else { CYAN }),
            );
        }
        if b.stun > 0 {
            self.sparks(center, size, 14 - b.stun)
        }
        // 躯干起伏由跑跳取样，剑与手臂共享同一肩点；武器相对位移按斩击所在世界平面投影。
        let [fx, fy, fz] = s.foot.map(f64::from);
        let root = self.point([fx, fy + 330., fz]);
        let at = |[x, y]: [f32; 2]| {
            let dx = f64::from((x - 0.04 - pose.lean) * f32::from(s.facing)) * 550.;
            let dy = f64::from(y - 0.61 + pose.crouch) * 550.;
            shoulder
                + (self.point([fx + dx, fy + 330. + dy, fz]) - root)
                    * (size / (550. * self.scale).max(0.01))
        };
        let fist = at(pose.hand);
        let tip = at(pose.tip);
        let elbow = shoulder.lerp(fist, 0.5) + vec2(-0.09 * f32::from(s.facing), 0.105) * size;
        let blade = match b.stage() {
            2 => Color32::from_rgb(92, 241, 172),
            3 => GOLD,
            _ => Color32::from_rgb(56, 220, 255),
        };
        if b.active(c) {
            self.slash(
                s.foot,
                b.direction,
                f64::from(c.reach),
                blade.gamma_multiply(0.45 + pose.trail * 0.55),
            );
        }
        for pair in [[shoulder, elbow], [elbow, fist]] {
            self.p.line_segment(pair, Stroke::new(size * 0.12, NAVY));
        }
        self.p
            .line_segment([fist, tip], Stroke::new(size * 0.14, INK));
        self.p.line_segment(
            [fist, tip],
            Stroke::new(size * 0.07, if b.swing > 0 { blade } else { WHITE }),
        );
        let cross = (tip - fist).normalized().rot90() * size * 0.12;
        self.p.line_segment(
            [fist - cross, fist + cross],
            Stroke::new(size * 0.075, GOLD),
        );
        self.p.circle_filled(fist, size * 0.076, INK);
    }
}
