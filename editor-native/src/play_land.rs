//! 横版和限深关卡使用相同的世界足点。背景视差、影子和动作只随已提交的固定帧变化。
use super::*;
use platform::{Block, Kind, State};
const PINE: Color32 = Color32::from_rgb(21, 104, 103);
const STONE: Color32 = Color32::from_rgb(45, 71, 86);
fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
fn poly(p: &egui::Painter, v: &[Pos2], color: Color32) {
    p.add(Shape::convex_polygon(v.to_vec(), color, Stroke::NONE));
}
fn hill(k: i32) -> f32 {
    (k as f32 * 2.033).sin() * 0.28
        + (k as f32 * 0.896).cos() * 0.4
        + (k as f32 * 1.275).sin() * 0.32
}
impl Cam {
    pub(super) fn horizon(&self, rect: Rect, s: &State) {
        let p = &self.p;
        let w = rect.width();
        let h = rect.height();
        let left = rect.left();
        let bottom = rect.bottom();
        let local = |x: f32, y: f32| pos2(left + w * x, rect.top() + h * y);
        let clock = (s.tick % 60000) as f32;
        let scroll = self.base[0] as f32;
        let near = rgb(250, 227, 183);
        let far = rgb(101, 174, 211);
        for k in 0..52 {
            let t = k as f32 / 52.;
            let col = mix(far, near, (t * 1.6).min(1.));
            p.rect_filled(
                Rect::from_min_size(local(0., t), vec2(w, h / 52. + 1.)),
                0,
                col,
            );
        }
        let sky = local(0.74, 0.255);
        let unit = w.min(h);
        for (r, a) in [(0.143, 20), (0.108, 48), (0.074, 255)] {
            p.circle_filled(
                sky,
                unit * r,
                Color32::from_rgba_unmultiplied(255, 249, 210, a),
            );
        }
        for i in 0..7 {
            let dx =
                (i as f32 * 0.421 - clock * 0.00013 - scroll * 0.000008).rem_euclid(1.42) - 0.21;
            let y = 0.22 + 0.057 * (i % 4) as f32;
            let base = local(dx, y);
            let cloud = Color32::from_rgb(245, 244, 220);
            let span = unit * (0.09 + 0.017 * (i % 3) as f32);
            p.rect_filled(Rect::from_min_size(base, vec2(span * 1.8, 3.)), 2, cloud);
            for x in [0.32, 0.58, 0.87, 1.18] {
                p.circle_filled(
                    base + vec2(span * x, 0.),
                    span * (0.36 - (x - 0.7f32).abs() * 0.45),
                    cloud,
                );
            }
        }
        // 以稳定分段编号生成远山。滚屏跨过分段时只移动取样窗口，轮廓不会重新随机。
        for (layer, (y, amp, step, rate, color)) in [
            (0.53, 0.14, 0.21, 0.04, rgb(143, 177, 185)),
            (0.65, 0.12, 0.15, 0.10, rgb(96, 149, 161)),
            (0.76, 0.10, 0.12, 0.19, rgb(52, 115, 135)),
            (0.89, 0.08, 0.08, 0.30, rgb(33, 76, 99)),
        ]
        .into_iter()
        .enumerate()
        {
            let step = (step * w).max(24.);
            let x = scroll * self.scale * rate / step;
            let first = x.floor() as i32;
            let peak = |i| {
                pos2(
                    left + (i as f32 - x) * step,
                    bottom - h * (1. - y) + unit * amp * hill(i + layer as i32 * 39),
                )
            };
            for k in first - 1..first + (w / step).ceil() as i32 + 1 {
                let a = peak(k);
                let b = peak(k + 1);
                let tint = mix(color, NAVY, if b.y > a.y { 0.14 } else { 0. });
                poly(p, &[a, b, pos2(b.x, bottom), pos2(a.x, bottom)], tint);
                if layer >= 2 {
                    for n in 0..4 {
                        let base = a.lerp(b, n as f32 / 4.);
                        let sz = unit * (0.058 + 0.027 * hill(4 * k + n));
                        for m in 0..3 {
                            let mid = base - vec2(0., m as f32 * sz * 0.21);
                            let width = sz * (0.26 - m as f32 * 0.051);
                            poly(
                                p,
                                &[
                                    mid + vec2(-width, 3.),
                                    mid + vec2(0., -sz * 0.57),
                                    mid + vec2(width, 3.),
                                ],
                                tint,
                            );
                        }
                    }
                }
            }
        }
    }
    // 先取实际可见顶面，再给侧视薄平台留出有限的触控容差。不要把斜视平台的包围盒当作顶面。
    pub(super) fn surface_distance(&self, b: &Block, [x, y, z]: P, at: Pos2) -> Option<f32> {
        let [w, h, d]: P = std::array::from_fn(|i| (b.max[i] - b.min[i]) as f64);
        let y = y + h;
        let face =
            [[x, y, z], [x + w, y, z], [x + w, y, z + d], [x, y, z + d]].map(|v| self.point(v));
        if self.view != View::Side && inside(face, at) {
            return Some(0.);
        }
        let mut nearest = f32::INFINITY;
        for k in 0..4 {
            let a = face[k];
            let edge = face[(k + 1) % 4] - a;
            let v = at - a;
            let t = (v.dot(edge) / edge.length_sq().max(0.00001)).clamp(0., 1.);
            nearest = nearest.min((v - edge * t).length());
        }
        (nearest <= 15.).then_some(nearest)
    }
    pub(super) fn ledge(&self, b: &Block, origin: P, midway: Option<bool>) {
        let [x, y, z] = origin;
        let [w, h, d]: P = std::array::from_fn(|i| (b.max[i] - b.min[i]) as f64);
        let top = y + h;
        let hi = z + d;
        let tile = match b.kind {
            Kind::OneWay => rgb(209, 137, 73),
            Kind::Stomp => RED,
            Kind::DoubleJump => rgb(233, 162, 45),
            Kind::Spring => CYAN,
            Kind::Checkpoint if midway == Some(false) => rgb(57, 116, 171),
            Kind::Checkpoint => rgb(25, 155, 126),
            _ if b.half > 0 => rgb(91, 107, 164),
            _ => PINE,
        };
        let cap = h.min(120.);
        if h > cap {
            self.tile(origin, [w, h - cap, d], STONE);
        }
        self.tile([x, top - cap, z], [w, cap, d], tile);
        let light = mix(tile, WHITE, 0.47);
        self.line([x, top, hi], [x + w, top, hi], 2., light);
        if self.view != View::Side {
            for f in [0., 0.5, 1.] {
                self.line([x, top, z + d * f], [x + w, top, z + d * f], 0.8, light)
            }
            for n in 0..=4 {
                let u = x + w * n as f64 / 4.;
                self.line([u, top, z], [u, top, hi], 0.6, mix(tile, WHITE, 0.22));
            }
        }
        for i in 0..6 {
            let u = x + (i as f64 + 0.5) * w / 6.;
            let v = top - h * 0.62;
            self.line(
                [u - w * 0.042, v, hi],
                [u + w * 0.042, v, hi],
                1.5,
                if b.half > 0 { GOLD } else { rgb(94, 125, 134) },
            );
        }
        let marker = self.point([x + w * 0.5, top, z + d * 0.5]);
        match b.kind {
            Kind::Checkpoint if midway.is_some() => {
                // 中途旗靠近台边，双尾形区别于终点三角旗；触发后升旗，同时显示勾号。
                let lit = midway == Some(true);
                let x = x + w * 0.16;
                let foot = self.point([x, top, z + d * 0.5]);
                let pole = self.point([x, top + if lit { 1100. } else { 760. }, z + d * 0.5]);
                self.p.line_segment([foot, pole], Stroke::new(2.4, STONE));
                let cloth = if lit { PINE } else { rgb(42, 99, 163) };
                poly(
                    &self.p,
                    &[
                        pole,
                        pole + vec2(18., 0.),
                        pole + vec2(13., 6.),
                        pole + vec2(0., 6.),
                    ],
                    cloth,
                );
                poly(
                    &self.p,
                    &[
                        pole + vec2(0., 6.),
                        pole + vec2(13., 6.),
                        pole + vec2(18., 12.),
                        pole + vec2(0., 12.),
                    ],
                    cloth,
                );
                if lit {
                    self.p.add(Shape::line(
                        vec![
                            pole + vec2(3., 6.),
                            pole + vec2(6., 9.),
                            pole + vec2(11., 3.),
                        ],
                        Stroke::new(1.8, WHITE),
                    ));
                } else {
                    self.p
                        .circle_stroke(pole + vec2(7., 6.), 3., Stroke::new(1.3, WHITE));
                }
            }
            Kind::Checkpoint => {
                let pole = self.point([x + w * 0.5, top + 920., z + d * 0.5]);
                self.p.line_segment([marker, pole], Stroke::new(2.2, STONE));
                poly(
                    &self.p,
                    &[pole, pole + vec2(17., 4.), pole + vec2(0., 10.)],
                    RED,
                );
            }
            Kind::DoubleJump | Kind::Spring | Kind::OneWay => {
                let dir = if b.kind == Kind::OneWay { 1. } else { -1. };
                for k in 0..2 {
                    let a = marker - vec2(0., 7. + k as f32 * 6.);
                    self.p.add(Shape::line(
                        vec![a - vec2(5., 0.), a + vec2(0., 3.8 * dir), a + vec2(5., 0.)],
                        Stroke::new(2.3, STONE),
                    ));
                }
            }
            Kind::Stomp => {
                for side in [-1., 1.] {
                    self.p
                        .circle_filled(marker + vec2(4. * side, 3.), 2., WHITE);
                }
            }
            _ => {}
        }
    }
    pub(super) fn runner(
        &self,
        s: &State,
        guide: gameplay::landing::Guide,
        pose: Option<gameplay::sword_pose::SwordPose>,
    ) -> Pos2 {
        let project = |q: [i32; 3]| self.point(q.map(f64::from));
        let feet = project(s.foot);
        let step = (self.scale * 550.).clamp(22., 52.);
        if let Some(q) = guide.floor {
            let ground = project(q);
            let width = step * (0.33 - ((s.foot[1] - q[1]) as f32 / 12000.).min(0.16));
            self.p.add(Shape::ellipse_filled(
                ground,
                vec2(width, step * 0.085),
                Color32::from_black_alpha(75),
            ));
        }
        for q in guide.trajectory {
            self.p.circle_filled(project(q), 1.65, WHITE);
        }
        if let Some(q) = guide.landing {
            let p = project(q);
            self.p.circle_stroke(p, 6.5, Stroke::new(1.6, WHITE));
            self.p.circle_filled(p, 3.1, GOLD);
        }
        let air = s.support.is_none();
        let wave = if air {
            if s.vertical > 0 { 0.87 } else { -0.53 }
        } else if s.moving {
            (s.stride as f32 * std::f32::consts::TAU / 1440.).sin()
        } else {
            0.
        };
        let at = |x: f32, y: f32| feet + vec2(x * s.facing as f32, -y) * step;
        let line = |a, b, w, c| {
            self.p.line_segment([a, b], Stroke::new(w * step, c));
        };
        let lean = pose.map_or(0., |p| p.lean);
        let bob = wave.abs() * 0.05 - pose.map_or(0., |p| p.crouch);
        let hip = at(lean * 0.25, 0.33 + bob * 0.6);
        let neck = at(0.04 + lean, 0.61 + bob);
        for sign in [-1., 1.] {
            let phase = sign * wave;
            let knee = at(0.06 + phase * 0.15, 0.20 + bob + phase.max(0.) * 0.09);
            let boot = at(sign * 0.085 + phase * 0.20, 0.04 + (-phase).max(0.) * 0.16);
            line(hip, knee, 0.15, STONE);
            line(knee, boot, 0.14, STONE);
            line(
                boot,
                boot + vec2(step * 0.075 * s.facing as f32, 0.),
                0.11,
                INK,
            );
        }
        let scarf = rgb(232, 81, 38);
        poly(
            &self.p,
            &[neck, at(-0.50, 0.58 + bob), at(-0.30, 0.48)],
            scarf,
        );
        line(hip, neck, 0.33, rgb(18, 53, 95));
        line(at(0., 0.4 + bob), neck, 0.24, rgb(30, 116, 167));
        line(
            neck,
            at(-0.08 - wave * 0.26, if air { 0.78 } else { 0.38 + bob }),
            0.125,
            STONE,
        );
        self.p
            .circle_filled(at(0.04 + lean, 0.82 + bob), step * 0.213, INK);
        self.p
            .circle_filled(at(0.04 + lean, 0.835 + bob), step * 0.18, rgb(255, 173, 44));
        line(
            at(0.02 + lean, 0.8 + bob),
            at(0.19 + lean, 0.8 + bob),
            0.125,
            STONE,
        );
        self.p
            .circle_filled(at(0.155 + lean, 0.81 + bob), step * 0.032, WHITE);
        line(
            at(-0.117 + lean, 0.646 + bob),
            at(0.16 + lean, 0.646 + bob),
            0.10,
            scarf,
        );
        neck
    }
}
