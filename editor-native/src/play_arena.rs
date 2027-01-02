//! 场地投影只消费当前提交的规则帧。角色的朝向、阵营、占点与进度均来自场内实体。
use super::*;
use gameplay::arena::{Actor, Body, Role, Rules as Field, State};
const DEEP: Color32 = Color32::from_rgb(25, 52, 78);
const EDGE: Color32 = Color32::from_rgb(85, 193, 185);
impl Cam {
    pub(super) fn floor_art(&self, rect: Rect, hi: P, cfg: &Field, v: &State) {
        let [w, _, d] = hi;
        let p = &self.p;
        p.rect_filled(rect, 15, DEEP);
        let c = rect.center();
        let unit = rect.width().min(rect.height());
        // 弱化场外轮廓，外环仅作空间参照，不放置看似可以行走的格子。
        for i in 0..4 {
            let r = unit * (0.29 + i as f32 * 0.098);
            p.circle_stroke(c, r, Stroke::new(0.8, Color32::from_white_alpha(19)));
        }
        for i in 0..72 {
            let a = i as f32 * std::f32::consts::TAU / 72.;
            let dir = vec2(a.cos(), a.sin());
            let at = c + dir * unit * 0.49;
            let n = if i % 3 == 0 { 6. } else { 2. };
            p.line_segment(
                [at, at + dir * n],
                Stroke::new(1., Color32::from_white_alpha(52)),
            );
        }
        let origin = [0., -880., 0.];
        self.tile(origin, [w, 800., d], Color32::from_rgb(28, 80, 96));
        self.tile([0., -560., 0.], [w, 50., d], EDGE);
        self.tile(
            [0., -180., 0.],
            [w, 180., d],
            Color32::from_rgb(167, 195, 190),
        );
        let stride = usize::from(cfg.width);
        for i in 0..cfg.open.len() {
            let x = (i % stride) as f64 * 1000.;
            let z = (i / stride) as f64 * 1000.;
            if (i % stride + i / stride) % 2 == 0 {
                let top = [
                    [x, 0., z],
                    [x + 1000., 0., z],
                    [x + 1000., 0., z + 1000.],
                    [x, 0., z + 1000.],
                ]
                .map(|a| self.point(a));
                p.add(Shape::convex_polygon(
                    top.to_vec(),
                    Color32::from_white_alpha(42),
                    Stroke::NONE,
                ));
            }
        }
        for (a, b) in [
            ([0., 0., 0.], [w, 0., 0.]),
            ([w, 0., 0.], [w, 0., d]),
            ([w, 0., d], [0., 0., d]),
            ([0., 0., d], [0., 0., 0.]),
        ] {
            self.line(a, b, 1.6, WHITE);
        }
        // 已通过和待抵达的点都在真实场地中标出，当前点的边界及进度由 zone 单独绘制。
        for (n, goal) in cfg.checkpoints.iter().enumerate() {
            for &[x, z] in &goal.pads {
                let xyz = [x as f64, 0., z as f64];
                let foot = self.point(xyz);
                if n == v.stage {
                    let t = (v.tick % 90) as f32 / 90.;
                    p.circle_stroke(
                        foot,
                        (self.scale * goal.radius as f32) * (0.74 + t * 0.57),
                        Stroke::new(
                            2.,
                            Color32::from_rgba_unmultiplied(253, 251, 185, ((1. - t) * 220.) as u8),
                        ),
                    );
                    let top = foot - vec2(0., (self.scale * 840.).clamp(13., 26.));
                    p.line_segment([foot, top], Stroke::new(2.4, GREEN));
                    p.add(Shape::convex_polygon(
                        vec![top + vec2(0., -3.), top + vec2(10., 0.), top + vec2(0., 5.)],
                        GOLD,
                        Stroke::new(1., DEEP),
                    ));
                } else {
                    let col = if n < v.stage { GREEN } else { SLATE };
                    p.circle_stroke(foot, 4.5, Stroke::new(1.5, col));
                    if n < v.stage {
                        p.circle_filled(foot, 2., col);
                    }
                }
            }
        }
    }
    pub(super) fn barricade(&self, x: f64, z: f64) {
        let top = Color32::from_rgb(97, 120, 139);
        self.tile([x, 0., z], [1000., 700., 1000.], top);
        self.tile(
            [x + 65., 700., z + 65.],
            [870., 35., 870.],
            mix(top, DEEP, 0.5),
        );
        for i in 0..3 {
            let k = x + 160. + i as f64 * 180.;
            self.line([k, 735., z + 780.], [k + 305., 735., z + 220.], 1.4, GOLD);
        }
        self.line(
            [x, 700., z + 1000.],
            [x + 1000., 700., z + 1000.],
            1.35,
            WHITE,
        );
    }
    // 只消费已提交的倒地帧，不再绘制可选中光圈、姓名或血条。终局没有下一步，直接停在落地姿态。
    pub(super) fn fallen(&self, world: P, b: &Body, terminal: bool, opponent: bool) {
        let p = &self.p;
        let age = if terminal {
            13.
        } else {
            f32::from(b.motion.down_age)
        };
        let opacity = ((24. - age) / 10.).clamp(0., 1.);
        let t = (age / 13.).min(1.);
        let fall = t * t * (3. - 2. * t);
        let radius = (self.scale * 380.).clamp(7.5, 14.);
        let pt = self.point(world);
        let dir = (self.point([
            world[0] + b.heading[0] * 340.,
            0.,
            world[2] + b.heading[1] * 340.,
        ]) - pt)
            .normalized();
        let side = vec2(-dir.y, dir.x);
        let axis = dir * (1. - fall * 0.6) + side * fall;
        let hip = pt - dir * radius * (0.28 * fall);
        let head = hip + axis * radius * (0.12 + 0.8 * fall);
        let suit =
            mix(if opponent { RED } else { BLUE }, DEEP, 0.63 * fall).gamma_multiply(opacity);
        let shadow = DEEP.gamma_multiply(opacity);
        p.add(Shape::ellipse_filled(
            hip,
            vec2(radius * 1.2, radius * 0.8),
            Color32::from_black_alpha((60. * opacity) as u8),
        ));
        for sign in [-1., 1.] {
            let foot = hip + side * sign * radius * 0.42 - axis * radius * (0.4 + fall * 0.65);
            let hand = head + dir * sign * radius * (0.62 + fall * 0.28) - axis * radius * 0.4;
            p.line_segment([hip, foot], Stroke::new(radius * 0.36, shadow));
            p.line_segment([head, hand], Stroke::new(radius * 0.3, suit));
        }
        p.line_segment([hip, head], Stroke::new(radius * 0.82, suit));
        p.circle_filled(head, radius * 0.5, shadow);
        p.circle_filled(head, radius * 0.38, suit);
    }
    pub(super) fn nameplates(&self, bounds: Rect, actors: &[(Pos2, &Actor, &Body, bool)]) {
        let radius = (self.scale * 380.).clamp(7.5, 14.) + 3.;
        let mut used: Vec<_> = actors.iter().map(|(pt, ..)|
            Rect::from_center_size(*pt, vec2(radius * 2., radius * 2.))).collect();
        for &(pt, actor, body, active) in actors {
            let side = if pt.x < bounds.center().x { -1. } else { 1. };
            let slot = [0., -16., 16., -32., 32.].into_iter().find_map(|dy| {
                [side, -side].into_iter().find_map(|dir| {
                    let center = pt + vec2(dir * (radius + 22.), dy);
                    let r = Rect::from_center_size(center, vec2(38., 14.));
                    (bounds.contains_rect(r) && used.iter().all(|u| !r.intersects(*u))).then_some(r)
                })
            });
            // 极端拥挤时保留角色轮廓，避免将标牌叠在另一位角色上。
            let Some(r) = slot else { continue };
            used.push(r);
            let edge = if active { GOLD } else { WHITE };
            let near = r.clamp(pt);
            self.p.line_segment([pt + (near - pt).normalized() * radius, near], Stroke::new(1., edge));
            self.p.rect_filled(r, 6, DEEP);
            self.p.text(r.left_center() + vec2(8., 0.), egui::Align2::CENTER_CENTER,
                actor.id.to_string(), font(9., true), edge);
            let bar = Rect::from_center_size(r.center() + vec2(7., 0.), vec2(18., 4.));
            self.p.rect_filled(bar, 2, NAVY);
            self.p.rect_filled(Rect::from_min_size(bar.min,
                vec2(bar.width() * body.hp as f32 / actor.hp as f32, bar.height())),
                2, if actor.team == 1 { EDGE } else { RED });
        }
    }

    pub(super) fn marker(
        &self,
        world: P,
        actor: &Actor,
        body: &Body,
        active: bool,
        articulated: bool,
    ) {
        let p = &self.p;
        let pt = self.point(world);
        let rad = (self.scale * 380.).clamp(7.5, 14.);
        let toward = (self.point([
            world[0] + body.heading[0] * 340.,
            0.,
            world[2] + body.heading[1] * 340.,
        ]) - pt)
            .normalized();
        let side = vec2(-toward.y, toward.x);
        let suit = if actor.team != 1 {
            RED
        } else if matches!(actor.role, Role::Partner { .. }) {
            Color32::from_rgb(29, 144, 150)
        } else {
            BLUE
        };
        p.add(Shape::ellipse_filled(
            pt + vec2(rad * 0.25, rad * 0.48),
            vec2(rad * 1.2, rad * 0.75),
            Color32::from_black_alpha(70),
        ));
        let edge = if active { GOLD } else { WHITE };
        p.circle_stroke(
            pt,
            rad + 2.,
            Stroke::new(if active { 2.4 } else { 1.25 }, edge),
        );
        if articulated {
            // 先按真实世界朝向转换步幅，再投到镜头坐标，避免侧移或镜头旋转时脚步向前滑。
            let m = &body.motion;
            let pose = gameplay::field_pose::sample(
                m.stride,
                m.local(body.heading),
                m.shot_age,
                m.hurt_age,
                m.crouched,
            );
            let joint = |[f, s]: [f32; 2]| pt + (toward * f + side * s) * rad;
            let tint = if m.phase == gameplay::field_motion::Phase::Hurt {
                mix(suit, WHITE, 0.72 * (1. - f32::from(m.hurt_age) / 12.))
            } else {
                suit
            };
            let rig = if m.crouched {
                mix(tint, DEEP, 0.46)
            } else {
                tint
            };
            let helmet = joint(pose.head);
            for foot in pose.feet {
                let heel = joint(foot) - toward * (0.48 * rad);
                p.line_segment([pt, heel], Stroke::new(rad * 0.48, DEEP));
                p.line_segment(
                    [heel, heel + toward * rad * 0.27],
                    Stroke::new(rad * 0.30, mix(DEEP, WHITE, 0.32)),
                );
            }
            let shoulders = pose.shoulders.map(joint);
            p.line_segment(shoulders, Stroke::new(rad * 0.90, DEEP));
            p.line_segment(shoulders, Stroke::new(rad * 0.71, rig));
            for (i, shoulder) in shoulders.into_iter().enumerate() {
                let hand = joint(pose.hands[i]);
                p.line_segment([shoulder, hand], Stroke::new(rad * 0.4, DEEP));
                p.line_segment([shoulder, hand], Stroke::new(rad * 0.26, rig));
                p.circle_filled(hand, rad * 0.19, mix(rig, WHITE, 0.38));
            }
            let muzzle = joint(pose.muzzle);
            p.line_segment([helmet, muzzle], Stroke::new(0.33 * rad, DEEP));
            p.line_segment(
                [helmet, muzzle - toward * rad * 0.34],
                Stroke::new(0.13 * rad, mix(WHITE, DEEP, 0.39)),
            );
            p.circle_filled(helmet, rad * 0.61, DEEP);
            p.circle_filled(helmet, rad * 0.51, mix(rig, WHITE, 0.19));
            p.line_segment(
                [
                    helmet + toward * rad * 0.27 - side * rad * 0.35,
                    helmet + toward * rad * 0.27 + side * rad * 0.35,
                ],
                Stroke::new(rad * 0.18, DEEP),
            );
            if pose.flash > 0. {
                let f = rad * pose.flash;
                p.circle_filled(
                    muzzle,
                    f * 0.88,
                    Color32::from_rgba_unmultiplied(255, 182, 52, 96),
                );
                p.add(Shape::convex_polygon(
                    vec![
                        muzzle - side * f * 0.35,
                        muzzle + toward * f * 1.13,
                        muzzle + side * f * 0.35,
                    ],
                    GOLD,
                    Stroke::NONE,
                ));
                p.circle_filled(muzzle, 0.25 * f, WHITE);
            }
            // 立体角色统一在场景末尾绘制标牌。
            return;
        } else {
            let tip = pt + toward * (rad + 2.);
            p.add(Shape::convex_polygon(
                vec![tip + side * 4., tip + toward * 6., tip - side * 4.],
                edge,
                Stroke::new(0.75, DEEP),
            ));
            for dir in [-1., 1.] {
                p.circle_filled(pt + side * dir * (rad * 0.8), rad * 0.36, DEEP);
            }
            p.circle_filled(pt + vec2(0., 1.5), rad, mix(suit, DEEP, 0.64));
            p.circle_filled(pt, rad * 0.91, suit);
            p.text(
                pt,
                egui::Align2::CENTER_CENTER,
                actor.id.to_string(),
                font(if actor.id < 10 { 10. } else { 8.5 }, true),
                WHITE,
            );
        }
        let bar = pt - vec2(10., rad + 9.);
        p.rect_filled(
            Rect::from_min_size(bar - vec2(1., 1.), vec2(22., 5.)),
            2,
            DEEP,
        );
        p.rect_filled(
            Rect::from_min_size(bar, vec2(20. * body.hp as f32 / actor.hp as f32, 3.)),
            1,
            if actor.team == 1 { EDGE } else { RED },
        );
    }
}
