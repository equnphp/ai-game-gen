//! 轻量试玩视口。相机只读已提交的世界帧，按键只提交意图，透视缩放不影响规则碰撞。
use super::*;
use gameplay::{Frame, ObjectKind, Rules, View, platform, sports};
#[path = "play_arena.rs"]
mod arena_art;
#[path = "play_crowd.rs"]
mod crowd;
#[path = "play_ground.rs"]
mod ground;
fn high_angle(r: Rect, s: &Session) -> bool {
    r.height() > r.width() && s.view() == View::Isometric && matches!(s.active().0, Rules::Arena(_))
}
#[path = "play_combat.rs"]
mod combat;
#[path = "play_land.rs"]
mod land;
pub(super) enum Pick {
    Cell(u16),
    Point([f64; 2]),
    Ledge(usize),
}
type P = [f64; 3];
const SKY: Color32 = Color32::from_rgb(231, 240, 251);
const NAVY: Color32 = Color32::from_rgb(44, 70, 107);
const CYAN: Color32 = Color32::from_rgb(55, 171, 167);
const GOLD: Color32 = Color32::from_rgb(245, 176, 57);
const RED: Color32 = Color32::from_rgb(207, 76, 89);
const SLATE: Color32 = Color32::from_rgb(141, 161, 193);
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    Color32::from_rgb(
        (a.r() as f32 * (1. - t) + b.r() as f32 * t) as u8,
        (a.g() as f32 * (1. - t) + b.g() as f32 * t) as u8,
        (a.b() as f32 * (1. - t) + b.b() as f32 * t) as u8,
    )
}
struct Cam {
    view: View,
    p: egui::Painter,
    base: P,
    scale: f32,
    span: f64,
    steep: bool,
    mid: Pos2,
}
impl Cam {
    fn new(ui: &Ui, r: Rect, view: View, lo: P, hi: P, steep: bool) -> Self {
        let span = (hi[0] - lo[0])
            .max(hi[1] - lo[1])
            .max(hi[2] - lo[2])
            .max(1.);
        let mut c = Self {
            view,
            p: ui.painter().with_clip_rect(r),
            base: std::array::from_fn(|i| (hi[i] + lo[i]) * 0.5),
            scale: 1.,
            span,
            steep,
            mid: Pos2::ZERO,
        };
        let mut bounds = Rect::NOTHING;
        for x in [lo[0], hi[0]] {
            for y in [lo[1], hi[1]] {
                for z in [lo[2], hi[2]] {
                    bounds.extend_with(c.point([x, y, z]))
                }
            }
        }
        c.scale = (r.width() * 0.89 / bounds.width().max(1.))
            .min(r.height() * 0.85 / bounds.height().max(1.));
        c.mid = r.center() - bounds.center().to_vec2() * c.scale;
        c
    }
    fn point(&self, p: P) -> Pos2 {
        let [x, y, z] = std::array::from_fn(|i| p[i] - self.base[i]);
        let [a, b, _] = if self.steep && self.view == View::Isometric {
            // 竖屏保留正交斜视，俯角由 35° 提至约 55°。不修改世界坐标和存档视角。
            [
                (x - z) * 0.8660254037844386,
                (x + z - y) * std::f64::consts::FRAC_1_SQRT_2,
                z,
            ]
        } else if self.view == View::Spatial {
            // 俯斜观察，透视除数按场地尺度界定，视野内不越过相机近平面。
            let d = (1. - (z * 0.78 + y * 0.625) / (self.span * 1.6)).max(0.2);
            [x / d, (z * 0.625 - y * 0.78) / d, z]
        } else {
            self.view.project([x, y, z])
        };
        self.mid + vec2(a as f32, b as f32) * self.scale
    }
    fn line(&self, a: P, b: P, width: f32, color: Color32) {
        self.p
            .line_segment([self.point(a), self.point(b)], Stroke::new(width, color));
    }
    // 向导不是敌军，不生成判伤体。脚底、手杖与身躯用同一世界锚点，按固定步呼吸和招手。
    fn guide(
        &self,
        [x, y, z]: P,
        name: &str,
        near: bool,
        tick: u32,
        pose: Option<gameplay::resident::Pose>,
    ) {
        let phase = f64::from(tick % 180) * std::f64::consts::TAU / 180.;
        // 位移和动作都采样当前物理步，暂停、读档、切回前台不补动画时钟。
        let direction = pose.map_or(-1., |v| f64::from(v.facing));
        let sitting = pose.is_some_and(|v| v.phase == 3);
        let working = pose.is_some_and(|v| v.phase == 1);
        let stride = if pose.is_some_and(|v| v.moving) {
            (phase * 6.).sin()
        } else {
            0.
        };
        let lift = 10. * phase.sin() + stride.abs() * 14. - if sitting { 110. } else { 0. };
        // 保持居民在深绿色斜视平台上的轮廓可辨，静态向导沿用原配色。
        let coat = if pose.is_some() {
            Color32::from_rgb(172, 74, 23)
        } else {
            Color32::from_rgb(18, 117, 99)
        };
        let skin = Color32::from_rgb(252, 199, 143);
        let foot = self.point([x, y, z]);
        let head = self.point([x, y + 520. + lift, z]);
        let unit = (foot.distance(head) / 18.).clamp(0.6, 3.);
        let neck = [x, y + 395. + lift, z];
        let hip = [x, y + 223. + lift, z];
        for side in [-1., 1.] {
            let dx = side * (72. + stride * 95.);
            let raised = (stride * side).max(0.) * 48.;
            let knee = [
                x + dx * 0.55 + direction * if sitting { 115. } else { 18. + raised },
                y + 125. + lift * 0.4 + raised,
                z,
            ];
            let toe = [
                x + dx + direction * if sitting { 82. } else { 0. },
                y + 32. + raised,
                z,
            ];
            self.line(hip, knee, 3. * unit, NAVY);
            self.line(knee, toe, 3. * unit, NAVY);
        }
        self.line(hip, neck, 7.5 * unit, coat);
        let elbow = [x + direction * 125., y + 317. + lift, z];
        let hand = if working {
            let h = y + 340. + (phase * 4.).sin() * 78.;
            let tool = [x + direction * 230., h, z];
            self.line(tool, [x + direction * 270., h + 100., z], 2.5 * unit, NAVY);
            self.line(
                [x + direction * 190., y + 216., z],
                [x + direction * 314., y + 216., z],
                3. * unit,
                GOLD,
            );
            tool
        } else if sitting || pose.is_some_and(|v| v.moving) {
            [x + direction * (136. + stride * 105.), y + 205. + lift, z]
        } else {
            [
                x + direction * (194. - (phase * 3.).sin() * 44.),
                y + 465. + lift,
                z,
            ]
        };
        let other = [x - direction * (132. + stride * 105.), y + 270. + lift, z];
        self.line(neck, other, 3. * unit, coat);
        if pose.is_none() {
            self.line([x + 135., y, z], [x + 135., y + 430., z], 1.6 * unit, NAVY);
        }
        self.line(neck, elbow, 3. * unit, coat);
        self.line(elbow, hand, 2.2 * unit, coat);
        self.p.circle_filled(self.point(hand), 1.7 * unit, skin);
        self.p.circle_filled(head, 4.6 * unit, NAVY);
        self.p
            .circle_filled(head + vec2(-0.6, 0.5) * unit, 3.6 * unit, skin);
        self.p.circle_filled(
            head + vec2(2. * direction as f32, 0.) * unit,
            0.75 * unit,
            NAVY,
        );
        self.p.line_segment(
            [head - vec2(5.8, 3.0) * unit, head + vec2(4.6, -3.) * unit],
            Stroke::new(2.9 * unit, GOLD),
        );
        self.p.circle_filled(self.point(neck), 1.7 * unit, GOLD);
        if near {
            let text = self
                .p
                .layout_no_wrap(name.to_owned(), font(12., true), WHITE);
            let center = head - vec2(0., 15. + 6. * unit);
            let nameplate = Rect::from_center_size(center, text.size() + vec2(12., 4.));
            self.p.rect_filled(nameplate, 6, coat);
            self.p.galley(nameplate.min + vec2(6., 2.), text, WHITE);
        }
    }
    fn tile(&self, [x, y, z]: P, [w, h, d]: P, c: Color32) {
        let points = [
            [x, y, z],
            [x + w, y, z],
            [x + w, y + h, z],
            [x, y + h, z],
            [x, y, z + d],
            [x + w, y, z + d],
            [x + w, y + h, z + d],
            [x, y + h, z + d],
        ]
        .map(|p| self.point(p));
        for (face, t) in [
            ([1, 5, 6, 2], 0.34),
            ([4, 5, 6, 7], 0.17),
            ([3, 2, 6, 7], 0.),
        ] {
            let v = face.map(|k| points[k]);
            if (v[1] - v[0]).rot90().dot(v[2] - v[0]).abs() < 0.05 {
                continue;
            }
            self.p.add(Shape::convex_polygon(
                v.to_vec(),
                mix(c, NAVY, t),
                Stroke::new(0.65, mix(c, NAVY, 0.3)),
            ));
        }
    }
    // 与碰撞器共享同一固定步和世界坐标。渲染不能改变收集结果、摆动相位或拾取区域。
    fn challenges(&self, r: &platform::Rules, s: &platform::State) {
        for id in 1..=usize::from(r.pickups) {
            if s.collected.contains(&id) {
                continue;
            }
            let b = &r.blocks[id];
            let [x, y, z] = b.origin(s.tick);
            let center = self.point([
                (x + (b.max[0] - b.min[0]) / 2) as f64,
                (y + b.max[1] - b.min[1] + 420) as f64,
                (z + (b.max[2] - b.min[2]) / 2) as f64,
            ]);
            let w = (self.scale * 445.).clamp(13., 23.);
            let bounds = Rect::from_center_size(center, vec2(w, 0.71 * w));
            let paper = Color32::from_rgb(255, 245, 199);
            self.p.circle_filled(
                center,
                w * 0.84,
                Color32::from_rgba_unmultiplied(250, 189, 52, 49),
            );
            self.p
                .rect_filled(bounds.expand(1.3), 3., Color32::from_rgb(136, 73, 18));
            self.p.rect_filled(bounds, 2., paper);
            for corner in [bounds.left_top(), bounds.right_top()] {
                self.p.line_segment(
                    [corner, center + vec2(0., 1.)],
                    Stroke::new(1.35, Color32::from_rgb(188, 102, 22)),
                );
            }
            self.p.circle_filled(center + vec2(0., 1.), w * 0.11, RED);
        }
        for id in 1..=usize::from(r.pendulums) {
            let (pivot, head) = platform::swing::pose(r, id, s.tick);
            let a = pivot.map(f64::from);
            let b = head.map(f64::from);
            let tip = self.point(b);
            let radius = (platform::swing::HEAD_RADIUS as f32 * self.scale).max(5.);
            // 淡色弧线始终展示危险范围，等待安全窗口时仍看得到摆锤的两端。
            let mut prev = None;
            for phase in (0..=144).step_by(6) {
                let pt = self.point(platform::swing::pose(r, id, phase).1.map(f64::from));
                if let Some(start) = prev {
                    self.p.line_segment(
                        [start, pt],
                        Stroke::new(1., Color32::from_rgba_unmultiplied(162, 54, 28, 47)),
                    );
                }
                prev = Some(pt);
            }
            self.line(a, b, 2.4, NAVY);
            self.p.circle_filled(self.point(a), 4., NAVY);
            self.p.circle_filled(self.point(a), 1.8, GOLD);
            self.p.circle_filled(tip, radius + 1.2, NAVY);
            self.p.circle_filled(tip, radius, RED);
            self.p.circle_filled(
                tip - vec2(radius * 0.25, radius * 0.32),
                radius * 0.28,
                Color32::from_rgb(255, 196, 137),
            );
        }
    }
    fn badge(&self, at: P, id: u16, c: Color32, active: bool) {
        let p = self.point(at);
        let rad = (self.scale * 280.).clamp(if id >= 100 { 10. } else { 7. }, 15.);
        self.p
            .circle_filled(p + vec2(0., 2.), rad, mix(c, INK, 0.4));
        self.p.circle_filled(p, rad, c);
        self.p.circle_stroke(
            p,
            rad + 1.,
            Stroke::new(
                if active { 2.5 } else { 1. },
                if active { GOLD } else { WHITE },
            ),
        );
        self.p.text(
            p,
            Align2::CENTER_CENTER,
            id.to_string(),
            font(
                (rad * if id >= 100 { 0.8 } else { 1.3 }).clamp(9., 15.),
                true,
            ),
            WHITE,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mobile_projection_generates_finite_meshes_without_advancing_world() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        for family in ["phone-bold", "phone-body"] {
            let names = fonts
                .families
                .get(&FontFamily::Proportional)
                .unwrap()
                .clone();
            fonts
                .families
                .insert(FontFamily::Name(family.into()), names);
        }
        ctx.set_fonts(fonts);
        for genre in 1..=19 {
            for view in [View::Side, View::Isometric, View::Top, View::Spatial] {
                let spec = Spec {
                    title: "Mesh".into(),
                    genre,
                    view,
                    seed: 7,
                    difficulty: 2,
                    length: 3,
                    parameters: Default::default(),
                    chapters: vec![],
                };
                let s = spec
                    .game(Uuid::new_v4(), Uuid::new_v4())
                    .unwrap()
                    .start(Uuid::new_v4())
                    .unwrap();
                let before = s.save().unwrap();
                for size in [vec2(352., 493.), vec2(720., 163.)] {
                    let rect = Rect::from_min_size(Pos2::ZERO, size);
                    let mut frame = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(rect),
                            ..Default::default()
                        },
                        |ui| {
                            assert!(draw(ui, rect, &s, None, None, None).is_none());
                        },
                    );
                    let meshes = ctx.tessellate(frame.shapes, frame.pixels_per_point);
                    // 网格检查结束，测试不向渲染器提交字体或纹理增量。
                    frame.textures_delta.clear();
                    let mut vertices = 0;
                    for item in &meshes {
                        if let egui::epaint::Primitive::Mesh(m) = &item.primitive {
                            assert!(m.vertices.iter().all(|v| v.pos.is_finite()));
                            vertices += m.vertices.len();
                        }
                    }
                    assert!(vertices > 24, "空投影 {genre} {view:?}");
                }
                assert_eq!(before, s.save().unwrap());
            }
        }
    }
}
// 直接用投影后的顶面命中测试，高格优先，避免把透视画面当成等宽二维索引。
fn inside(face: [Pos2; 4], p: Pos2) -> bool {
    let sides: [f32; 4] =
        std::array::from_fn(|i| (face[(i + 1) % 4] - face[i]).rot90().dot(p - face[i]));
    sides.iter().all(|d| *d >= 0.) || sides.iter().all(|d| *d <= 0.)
}
pub(super) fn draw(
    ui: &Ui,
    rect: Rect,
    s: &Session,
    selection: Option<&gameplay::board_pick::Selection>,
    walk: Option<&Walk>,
    flight: Option<&Flight>,
) -> Option<Pick> {
    let mut pick = None;
    fill(ui, rect, 16, SKY);
    let (r, f) = s.active();
    let poses = s.poses();
    let (lo, hi) = match (r, f) {
        (Rules::Arena(r), _) => (
            [0.; 3],
            [
                1000. * r.width as f64,
                750.,
                1000. * (r.open.len() / r.width as usize) as f64,
            ],
        ),
        (Rules::Platform(r), Frame::Platform(v)) => {
            // 保留前方一整跳的视野，同时扩大纵屏中的人物和可点击台面。
            let width = if rect.height() > rect.width() {
                6200.
            } else {
                9000.
            };
            let end = r.blocks.iter().map(|b| b.max[0]).max().unwrap() as f64;
            let left = (v.foot[0] as f64 - width * 0.25).clamp(0., (end - width).max(0.));
            ([left, -1000., 0.], [left + width, 3750., 2600.])
        }
        (Rules::Sports(r), _) => (
            [0.; 3],
            [
                r.length as f64,
                if s.view() == View::Top { 0. } else { 3600. },
                r.width as f64,
            ],
        ),
        (Rules::Assembly(r), _) => ([0.; 3], r.world.map(f64::from)),
        (Rules::Road(r), _) => {
            let mut lo = [f64::MAX; 3];
            let mut hi = [f64::MIN; 3];
            for n in &r.nodes {
                for j in 0..3 {
                    lo[j] = lo[j].min(n.position[j] as f64);
                    hi[j] = hi[j].max(n.position[j] as f64)
                }
            }
            (lo, hi)
        }
        (Rules::Duel(r), _) => (
            [0., -200., -500.],
            [r.width as f64, 3. * f64::from(r.body_height), 500.],
        ),
        _ => {
            if let Ok((t, _)) = s.board() {
                (
                    [0.; 3],
                    [
                        t.width as f64 * 1000.,
                        1000.,
                        (t.costs.len() / t.width as usize) as f64 * 1000.,
                    ],
                )
            } else {
                ([0.; 3], [6000., 2200., 4000.])
            }
        }
    };
    let bounds = if matches!(r, Rules::Arena(_)) && rect.height() > 210. {
        Rect::from_min_max(rect.min + vec2(0., 38.), rect.max - vec2(0., 14.))
    } else {
        rect
    };
    let mut c = Cam::new(ui, bounds, s.view(), lo, hi, high_angle(rect, s));
    // 取景留出上下信息区，但背景仍填满整个试玩画布。
    c.p = ui.painter().with_clip_rect(rect);
    let mut enemy = vec![];
    let mut focus = None;
    match (r, f) {
        (Rules::Arena(r), Frame::Arena(v)) => {
            c.floor_art(rect, hi, r, v);
            pick = c.field_input(ui, rect, hi);
            focus = r
                .actors
                .iter()
                .find(|a| matches!(a.role, gameplay::arena::Role::Player { slot: 0 }))
                .map(|a| a.id);
            let graticule = Color32::from_white_alpha(90);
            for n in 0..=r.width {
                let x = n as f64 * 1000.;
                c.line([x, 0., 0.], [x, 0., hi[2]], 1., graticule)
            }
            for n in 0..=r.open.len() / r.width as usize {
                let z = n as f64 * 1000.;
                c.line([0., 0., z], [hi[0], 0., z], 1., graticule)
            }
            if let Some(order) = walk {
                c.path(order, v)
            }
            for (k, open) in r.open.iter().enumerate() {
                if !open {
                    c.barricade(
                        (k % r.width as usize) as f64 * 1000.,
                        (k / r.width as usize) as f64 * 1000.,
                    );
                }
            }
            if let Some(goal) = r.checkpoints.get(v.stage) {
                for &[x, z] in &goal.pads {
                    c.zone(
                        x as f64,
                        z as f64,
                        goal.radius as f64,
                        v.held as f32 / goal.hold as f32,
                    );
                }
            }
            for a in &r.actors {
                if a.team != 1 {
                    enemy.push(a.id)
                }
            }
            // 职业反馈来自提交帧，暂停、回放和降低帧率都不延长技能冷却。
            if let Some(team) = &v.party {
                for (id, color) in [(team.vanguard, GOLD), (team.medic, CYAN)] {
                    let b = &v.bodies[&id];
                    if b.hp == 0 { continue; }
                    let [x, z] = b.position;
                    let at = c.point([x, 0., z]);
                    c.p.circle_stroke(at, 10., Stroke::new(1.8, color));
                    let effect = if id == team.medic { team.healed } else { team.guarded };
                    if let Some((target, start)) = effect {
                        let age = v.tick.saturating_sub(start);
                        if age < 24 && v.bodies[&target].hp > 0 {
                            let [tx, tz] = v.bodies[&target].position;
                            c.line([x, 0., z], [tx, 0., tz], 2., color.gamma_multiply(1. - age as f32 / 24.));
                        }
                    }
                }
            }
            for (a, b, _) in &v.hits {
                let p = |id: &u16| {
                    let [x, z] = v.bodies[id].position;
                    [x, 0., z]
                };
                c.line(p(a), p(b), 3., GOLD)
            }
        }
        (Rules::Sports(r), Frame::Sports(state)) => {
            let (w, d) = (hi[0], hi[2]);
            if let sports::Ball::Held(holder) = state.ball {
                focus = Some(holder)
            }
            // 计时牌使用规则帧的分数与剩余分钟，暂停、重开和读档没有第二套墙钟。
            if rect.height() > 330. && rect.width() > 235. {
                let at = pos2(rect.center().x, rect.top() + 68.);
                let panel = Rect::from_center_size(at, vec2(182., 35.));
                c.p.rect_filled(panel, 10, NAVY);
                let seconds = state.left.div_ceil(60);
                c.p.text(
                    at,
                    Align2::CENTER_CENTER,
                    format!("{:02}:{:02}", seconds / 60, seconds % 60),
                    font(15., true),
                    WHITE,
                );
                for (i, side) in [-1., 1.].into_iter().enumerate() {
                    let pt = at + vec2(side * 68., 0.);
                    c.p.rect_filled(
                        Rect::from_center_size(pt, vec2(43., 35.)),
                        9,
                        if i == 0 { BLUE } else { RED },
                    );
                    c.p.text(
                        pt,
                        Align2::CENTER_CENTER,
                        state.score[i].to_string(),
                        font(17., true),
                        WHITE,
                    );
                }
            }
            let basket = matches!(r.field, sports::Field::Basket { .. });
            c.tile(
                [0., -5., 0.],
                [w, 5., d],
                if basket {
                    Color32::from_rgb(203, 144, 91)
                } else {
                    Color32::from_rgb(51, 151, 120)
                },
            );
            // 标线、球门和中圈共用同一球场投影，斜视下不画成屏幕圆。
            if !basket {
                for k in (0..10).step_by(2) {
                    let x = w * k as f64 / 10.;
                    let shape = [
                        [x, 0., 0.],
                        [x + w / 10., 0., 0.],
                        [x + w / 10., 0., d],
                        [x, 0., d],
                    ]
                    .map(|p| c.point(p));
                    c.p.add(Shape::convex_polygon(
                        shape.to_vec(),
                        Color32::from_white_alpha(18),
                        Stroke::NONE,
                    ));
                }
            }
            for z in [0., d] {
                c.line([0., 0., z], [w, 0., z], 1.25, WHITE)
            }
            for x in [0., w] {
                c.line([x, 0., 0.], [x, 0., d], 1.25, WHITE)
            }
            c.line([w / 2., 0., 0.], [w / 2., 0., d], 1.3, WHITE);
            let ring = (0..48)
                .map(|k| {
                    let a = k as f64 * std::f64::consts::TAU / 48.;
                    c.point([w / 2. + a.cos() * d * 0.14, 0., d / 2. + a.sin() * d * 0.14])
                })
                .collect();
            c.p.add(Shape::closed_line(ring, Stroke::new(1.2, WHITE)));
            c.p.circle_filled(c.point([w / 2., 0., d / 2.]), 2., WHITE);
            for x in [0., w] {
                match r.field {
                    sports::Field::Basket { inset, height, .. } => {
                        let x = if x == 0. {
                            inset as f64
                        } else {
                            w - inset as f64
                        };
                        let front = x + (if x < w / 2. { -1. } else { 1. }) * sports::BOARD_OFFSET;
                        let min = if front < w / 2. {
                            front - sports::BOARD_THICKNESS
                        } else {
                            front
                        };
                        let h = height as f64;
                        let half = sports::BOARD_HALF_WIDTH;
                        c.line([front, 0., d / 2.], [front, h, d / 2.], 2., WHITE);
                        c.tile(
                            [min, h - sports::BOARD_BELOW, d / 2. - half],
                            [
                                sports::BOARD_THICKNESS,
                                sports::BOARD_ABOVE + sports::BOARD_BELOW,
                                2. * half,
                            ],
                            WHITE,
                        );
                        c.line(
                            [front, h, d / 2. - half],
                            [front, h, d / 2. + half],
                            2.,
                            WHITE,
                        );
                        c.p.circle_stroke(
                            c.point([x, height as f64, d / 2.]),
                            6.,
                            Stroke::new(2., GOLD),
                        );
                    }
                    sports::Field::Soccer { half_goal, height } => {
                        let dir = if x == 0. { 1. } else { -1. };
                        let (lo, hi) = (d / 2. - half_goal as f64, d / 2. + half_goal as f64);
                        let h = height as f64;
                        let net = x - dir * w * 0.03;
                        let line = mix(WHITE, NAVY, 0.33);
                        for step in 0..=8 {
                            let z = lo + (hi - lo) * step as f64 / 8.;
                            c.line([net, 0., z], [x, h, z], 0.8, line);
                        }
                        c.line([net, 0., lo], [net, 0., hi], 1.5, line);
                        let tube = (2. * sports::POST_RADIUS as f32 * c.scale).max(1.7);
                        for z in [lo, hi] {
                            c.line([x, 0., z], [x, h, z], tube, WHITE)
                        }
                        c.line([x, h, lo], [x, h, hi], tube, WHITE);
                        let penalty = x + dir * w * 0.15;
                        let a = (lo - d * 0.12).max(0.);
                        let b = (hi + d * 0.12).min(d);
                        for z in [a, b] {
                            c.line([x, 0., z], [penalty, 0., z], 1., WHITE)
                        }
                        c.line([penalty, 0., a], [penalty, 0., b], 1., WHITE);
                        c.p.circle_filled(c.point([x + dir * w * 0.1, 0., d / 2.]), 1.7, WHITE);
                    }
                }
            }
            for a in &r.players {
                if a.team != 0 {
                    enemy.push(a.id)
                }
            }
        }
        (Rules::Road(r), Frame::Road(v)) => {
            for (k, e) in r.edges.iter().enumerate() {
                let a = r.nodes[e.from as usize].position.map(f64::from);
                let b = r.nodes[e.to as usize].position.map(f64::from);
                c.line(
                    a,
                    b,
                    13.,
                    if v.closed.contains(&(k as u16)) {
                        RED
                    } else {
                        NAVY
                    },
                );
                c.line(
                    a,
                    b,
                    1.6,
                    if v.route.contains(&(k as u16)) {
                        GOLD
                    } else {
                        WHITE
                    },
                );
            }
            for (j, n) in r.nodes.iter().enumerate() {
                c.badge(
                    n.position.map(f64::from),
                    j as u16,
                    if n.boost.is_some() { CYAN } else { NAVY },
                    v.node == j as u16,
                )
            }
        }
        (Rules::Platform(_), Frame::Platform(v)) => c.horizon(rect, v),
        (Rules::Duel(_), _) => {
            c.line([0.; 3], [hi[0], 0., 0.], 6., NAVY);
            enemy.push(1)
        }
        _ => {
            if let Ok((t, v)) = s.board() {
                let response = ui.interact(rect, ui.scope_id().with("play-board"), Sense::click());
                let location = response
                    .interact_pointer_pos()
                    .filter(|_| response.clicked());
                let mut height = i16::MIN;
                let reach = s.reachable(v.active).unwrap_or_default();
                for (index, &cost) in t.costs.iter().enumerate() {
                    let x = (index % t.width as usize) as f64;
                    let z = (index / t.width as usize) as f64;
                    let cell = index as u16;
                    let y = t.elevation[index] as f64 * 1000.;
                    if let Some(at) = location
                        && t.elevation[index] >= height
                    {
                        let corners = [[x, z], [x + 1., z], [x + 1., z + 1.], [x, z + 1.]]
                            .map(|[a, b]| c.point([a * 1000., y, b * 1000.]));
                        if inside(corners, at) {
                            pick = Some(Pick::Cell(cell));
                            height = t.elevation[index]
                        }
                    }
                    let color = if cost == 0 {
                        NAVY
                    } else if let Some(target) = selection
                        && (target.cell == cell || target.path.contains(&cell))
                    {
                        if target.target.is_some() { RED } else { CYAN }
                    } else if v.last_path.contains(&(index as u16)) {
                        GOLD
                    } else if (x + z) as i32 % 2 == 0 {
                        Color32::from_rgb(202, 217, 238)
                    } else {
                        Color32::from_rgb(161, 190, 222)
                    };
                    c.tile(
                        [
                            x * 1000.,
                            t.elevation[index] as f64 * 1000. - 60.,
                            z * 1000.,
                        ],
                        [985., 60., 985.],
                        color,
                    );
                }
                for (cell, cost) in reach {
                    let pt = c.point([
                        (cell % t.width as u16) as f64 * 1000. + 500.,
                        t.elevation[cell as usize] as f64 * 1000.,
                        (cell / t.width as u16) as f64 * 1000. + 500.,
                    ]);
                    if c.scale > 0.021 {
                        c.p.text(
                            pt,
                            Align2::CENTER_CENTER,
                            cost.to_string(),
                            font(11., true),
                            LINK,
                        );
                    } else {
                        c.p.circle_filled(pt, 2., BLUE);
                    }
                }
                focus = Some(v.active);
                for u in &v.roster {
                    if u.team != 0 {
                        enemy.push(u.id)
                    }
                }
            } else if let Frame::Campaign(v) = f {
                // 无战斗时显示当前场地和队列，资源量及行动位置直接取已提交状态。
                let night = v.minute % 1440 >= 1140 || v.minute % 1440 < 360;
                // 工坊的昼夜、灯窗、完成件数和待工队列均取自同一帧。读档时无需独立视觉存档。
                if night {
                    let bg = Color32::from_rgb(26, 44, 79);
                    fill(ui, rect, 16, bg);
                    for j in 1..=33 {
                        let at = pos2(
                            rect.left() + rect.width() * ((j * 47 % 97) as f32 / 100.),
                            rect.top() + rect.height() * ((j * 73 % 89) as f32 / 100.),
                        );
                        c.p.circle_filled(
                            at,
                            if j % 5 == 0 { 1.6 } else { 0.8 },
                            mix(bg, WHITE, if j % 4 == 0 { 0.9 } else { 0.42 }),
                        );
                    }
                    if rect.height() > 290. {
                        let moon = rect.left_top() + vec2(45., 84.);
                        c.p.circle_filled(moon, 14., Color32::from_rgb(255, 227, 159));
                        c.p.circle_filled(moon + vec2(6., -4.), 13., bg);
                    }
                }
                c.tile(
                    [0., -100., 0.],
                    [6000., 100., 4000.],
                    if night { SLATE } else { CYAN },
                );
                for k in 0..3 {
                    let x = 300. + k as f64 * 1940.;
                    let h = 900. + (k % 2) as f64 * 450.;
                    let busy = v
                        .stations
                        .values()
                        .any(|q| q.job.as_ref().is_some_and(|j| j.worker == k + 1));
                    let light = if busy || Some(k + 1) == v.location {
                        GOLD
                    } else if night {
                        NAVY
                    } else {
                        CYAN
                    };
                    c.tile(
                        [x, 0., 500.],
                        [1420., h, 1350.],
                        if night {
                            mix(SLATE, WHITE, 0.58)
                        } else {
                            WHITE
                        },
                    );
                    for dx in [150., 1010.] {
                        c.tile([x + dx, 0.4 * h, 1850.], [255., 0.37 * h, 35.], light);
                    }
                    c.tile([x + 505., 0., 1850.], [395., 0.62 * h, 45.], NAVY);
                    c.tile([x + 1422., h * 0.3, 790.], [20., 0.38 * h, 405.], light);
                    c.tile(
                        [x - 50., h, 450.],
                        [1520., 220., 1450.],
                        if Some(k + 1) == v.location {
                            GOLD
                        } else {
                            BLUE
                        },
                    );
                    c.tile([x + 125., h + 220., 640.], [260., 275., 270.], NAVY);
                    c.tile([x + 456., h + 225., 890.], [525., 32., 508.], light);
                    if busy && night {
                        let at = c.point([x + 720., h + 256., 1100.]);
                        for radius in [14., 20., 26.] {
                            c.p.circle_filled(
                                at,
                                radius,
                                Color32::from_rgba_unmultiplied(255, 195, 80, 21),
                            );
                        }
                    }
                    c.badge(
                        [x + 680., 0., 2950.],
                        k + 1,
                        if v.stations
                            .values()
                            .any(|q| q.job.as_ref().is_some_and(|j| j.worker == k + 1))
                        {
                            GREEN
                        } else {
                            NAVY
                        },
                        v.stations.values().any(|q| q.line.contains(&(k + 1))),
                    )
                }
                let count = v.inventory.get(&2).copied().unwrap_or_default();
                for j in 0..count.min(10) {
                    c.tile(
                        [1680. + j as f64 * 520., 0., 3650.],
                        [360., 460., 300.],
                        GOLD,
                    )
                }
            }
        }
    }
    let tap = if matches!(f,Frame::Platform(v) if v.support.is_some() && !v.jump_held)
        && flight.is_none()
    {
        let res = ui.interact(rect, ui.scope_id().with("platform-surface"), Sense::click());
        res.interact_pointer_pos()
            .filter(|a| res.clicked() && (rect.height() <= 210. || a.y >= rect.top() + 40.))
    } else {
        None
    };
    let mut nearest = f32::INFINITY;
    for p in &poses {
        match (p.kind, r) {
            (ObjectKind::Platform, Rules::Platform(r)) => {
                let b = &r.blocks[p.id as usize];
                if let Some(at) = tap
                    && let Some(d) = c.surface_distance(b, p.world, at)
                    && d < nearest
                {
                    nearest = d;
                    pick = Some(Pick::Ledge(p.id as usize));
                }
                let flag = if r.respawn_index != 0 && p.id as usize == usize::from(r.respawn_index)
                {
                    Some(matches!(f,Frame::Platform(v) if v.checkpoint!=r.spawn))
                } else {
                    None
                };
                c.ledge(b, p.world, flag)
            }
            (ObjectKind::Part, Rules::Assembly(r)) => {
                if let Some(part) = r.parts.iter().find(|v| v.id == p.id) {
                    c.tile(
                        p.world,
                        part.size.map(f64::from),
                        if part.fixed { NAVY } else { GOLD },
                    )
                }
            }
            _ => {}
        }
    }
    if let (Rules::Platform(cfg), Frame::Platform(state)) = (r, f) {
        c.bystanders(s);
        c.challenges(cfg, state);
        if let Some((guide, pos, near)) = s.local_guide() {
            let pose = guide
                .life
                .as_ref()
                .map(|life| gameplay::resident::sample(life, s.resident_tick(state.tick).into()));
            c.guide(pos.map(f64::from), &guide.speaker, near, state.tick, pose);
        }
        c.sentries(cfg, state);
    }
    // 先画完所有角色，再按屏幕占位放置整块编号和血条，近身时不会被其他角色盖住。
    let mut nameplates = Vec::new();
    for p in poses {
        let [x, y, z] = p.world;
        let col = if enemy.contains(&p.id) { RED } else { BLUE };
        match p.kind {
            ObjectKind::Actor => {
                if let (Rules::Arena(cfg), Frame::Arena(v)) = (r, f) {
                    let b = &v.bodies[&p.id];
                    if b.hp == 0 && b.motion.down_age < 24 {
                        c.fallen(p.world, b, v.complete, enemy.contains(&p.id));
                    } else if b.hp != 0
                        && let Some(a) = cfg.actors.iter().find(|a| a.id == p.id)
                    {
                        if cfg.squad.is_some() || cfg.arena_xp.is_some() {
                            nameplates.push((c.point(p.world), a, b, focus == Some(p.id)));
                        }
                        c.marker(
                            p.world,
                            a,
                            b,
                            focus == Some(p.id),
                            cfg.squad.is_some() || cfg.arena_xp.is_some(),
                        );
                    }
                    continue;
                }
                if let Rules::Duel(d) = r {
                    let h = d.body_height as f64;
                    let w = d.hurt_radius as f64;
                    let Frame::Duel(v) = f else { continue };
                    let fighter = &v.fighters[p.id as usize];
                    let dir = fighter.facing as f64;
                    c.tile([x - w, y, z - w], [2. * w, h * 0.76, w * 2.], col);
                    c.p.circle_filled(
                        c.point([x, y + h * 0.88, z]),
                        (h as f32 * c.scale * 0.13).max(3.),
                        NAVY,
                    );
                    c.line(
                        [x, y + h * 0.58, z],
                        [
                            x + dir * w * if fighter.attack.is_some() { 3.5 } else { 1.3 },
                            y + h * if fighter.guarding { 0.87 } else { 0.62 },
                            z,
                        ],
                        6.,
                        if fighter.attack.is_some() { GOLD } else { col },
                    );
                } else if let (Rules::Platform(cfg), Frame::Platform(state)) = (r, f) {
                    let hint = match flight {
                        Some(v) => gameplay::landing::guided(cfg, state, v.remaining()),
                        None => gameplay::landing::guide(cfg, state),
                    };
                    // 一次取样供躯干和持剑手共同使用，渲染帧不能提前或延后判伤。
                    let pose = cfg
                        .combat
                        .as_ref()
                        .zip(state.battle.as_ref())
                        .map(|(rule, b)| {
                            gameplay::sword_pose::sample(
                                b.pose_tick(rule),
                                rule.windup,
                                rule.active_ticks,
                                b.stage(),
                                b.stun,
                            )
                        });
                    let shoulder = c.runner(state, hint, pose);
                    if let Some(pose) = pose {
                        c.strike(cfg, state, pose, shoulder)
                    }
                } else if matches!(r, Rules::Assembly(_)) {
                    c.tile([x - 150., y, z - 120.], [300., 440., 240.], BLUE);
                    c.p.circle_filled(c.point([x, y + 540., z]), 5., GOLD);
                } else if let Frame::Road(v) = f {
                    if !v.driving {
                        c.badge(p.world, p.id, BLUE, true)
                    }
                } else {
                    c.badge(p.world, p.id, col, focus == Some(p.id))
                }
            }
            ObjectKind::Vehicle => {
                let mut pt = c.point(p.world);
                if let Frame::Road(road) = f && let Some(data) = road.race_telemetry() {
                    if p.id == 0 {
                        // 悬挂只影响车身表现，不改变赛车在赛道上的逻辑投影。
                        pt.y -= f32::from(data.suspension_mm) * 0.09;
                    }
                    if let Some(&wear) = data.damage.get(p.id as usize).filter(|&&d| d > 0) {
                        let bar = pt - vec2(11., 11.);
                        c.p.rect_filled(Rect::from_min_size(bar, vec2(22., 3.)), 1, NAVY);
                        c.p.rect_filled(Rect::from_min_size(bar, vec2(22. * f32::from(wear) / 1000., 3.)), 1, RED);
                    }
                }
                let color = match p.id {
                    0 => GOLD,
                    1 => RED,
                    2 => CYAN,
                    _ => WHITE,
                };
                c.p.rect_filled(Rect::from_center_size(pt, vec2(23., 13.)), 4, color);
                if p.id == 0 {
                    c.p.circle_filled(pt, 4., NAVY);
                } else {
                    // 同时保留车号，避免小屏幕上只能凭颜色区分对手。
                    c.p.text(pt, Align2::CENTER_CENTER, p.id.to_string(), font(11., true), NAVY);
                }
            }
            ObjectKind::Ball => {
                let mut pt = c.point(p.world);
                // 球权标识让开脚下号码。飞行时仍然严格落在权威位置的屏幕投影。
                if let Frame::Sports(state) = f {
                    match &state.ball {
                        sports::Ball::Held(id) => {
                            let side = if enemy.contains(id) { -1. } else { 1. };
                            pt += vec2(side * 9., -10.);
                        }
                        sports::Ball::Flight { velocity, .. } => {
                            let trail = std::array::from_fn(|k| p.world[k] - velocity[k] * 1.5);
                            c.line(trail, p.world, 2.4, Color32::from_white_alpha(165));
                            c.p.circle_filled(
                                c.point([x, 0., z]),
                                3.,
                                Color32::from_black_alpha(50),
                            );
                        }
                        _ => {}
                    }
                }
                c.p.circle_filled(pt + vec2(0., 1.4), 5.6, NAVY);
                c.p.circle_filled(pt, 5.3, GOLD);
                c.p.circle_stroke(pt, 5.2, Stroke::new(1.35, WHITE));
            }
            _ => {}
        }
    }
    if !nameplates.is_empty() {
        c.nameplates(bounds, &nameplates);
    }
    pick
}
pub(super) fn controls(
    ui: &Ui,
    r: Rect,
    s: &Session,
    lang: usize,
    touches: &mut HashMap<u64, Pos2>,
    scene: Rect,
    split: bool,
    team_bar: bool,
    theme: Option<&gameplay::hud::UiProgram>,
) -> Pad {
    let keys = s.commands();
    let mut pad = Pad::default();
    let mut presses = vec![];
    let mut held = vec![];
    ui.input(|i| {
        let touch = i
            .events
            .iter()
            .any(|e| matches!(e, egui::Event::Touch { .. }))
            || !touches.is_empty();
        for event in &i.events {
            if let egui::Event::Touch { id, phase, pos, .. } = *event {
                match phase {
                    egui::TouchPhase::Start if r.contains(pos) && !(split && scene.contains(pos)) => {
                        touches.insert(id.0, pos);
                        presses.push(pos);
                    }
                    egui::TouchPhase::Move => {
                        // 清过触点的暂停与新局不接收上一代的移动事件。
                        if let Some(prior) = touches.get_mut(&id.0) {
                            *prior = pos
                        }
                    }
                    _ => {
                        touches.remove(&id.0);
                    }
                }
            }
        }
        if touch {
            held.extend(touches.values().copied())
        } else {
            if let Some(pt) = i.pointer.interact_pos() {
                if i.pointer.primary_pressed() {
                    presses.push(pt)
                }
                if i.pointer.primary_down() {
                    held.push(pt)
                }
            }
        }
    });
    // 由玩法决定可行动作和触点所有权，作者仅控制外观，不能伪造新指令。
    let (plate, primary, secondary) = theme.map_or((PALE, BLUE, LINK), |v| {
        (
            super::hud::color(&v.surface),
            super::hud::color(&v.accent),
            super::hud::color(&v.ink),
        )
    });
    let d = r.height().min(r.width() * 0.32);
    let turn = s.turn_based();
    let coop = s.coop();
    let stick = |p: Pos2| {
        let rad = d * 0.45;
        ui.painter().circle_filled(p, rad, plate);
        ui.painter().circle_stroke(p, rad, Stroke::new(1., BORDER));
        let axis = held
            .iter()
            .find(|v| r.contains(**v) && !(split && scene.contains(**v)) && v.distance(p) < rad * 1.35)
            .map_or(egui::Vec2::ZERO, |v| {
                let stick = (*v - p) / (rad * 0.7);
                stick / stick.length().max(1.)
            });
        ui.painter()
            .circle_filled(p + axis * rad * 0.65, rad * 0.31, primary);
        ground::axes(
            s.view(),
            axis,
            matches!(s.active().0, Rules::Arena(_) | Rules::Sports(_))
                || matches!(s.active().0,Rules::Platform(cfg) if cfg.depth),
            high_angle(scene, s),
        )
    };
    if !turn {
        pad.axis = stick(pos2(r.left() + d / 2., r.center().y))
    }
    if coop {
        pad.other = stick(pos2(r.right() - d / 2., r.center().y))
    }
    let x = if split { scene.right() + 8. } else { r.left() + if turn { 0. } else { d + 8. } };
    let w = r.right() - x - if coop { d + 8. } else { 0. };
    let cols = if keys.len() <= 1 {
        1
    } else if keys.len() >= 5 {
        3
    } else {
        2
    };
    let rows = keys.len().div_ceil(cols).max(1);
    let cell = w / cols as f32;
    // 小队管理和职业技能各自占用下排，射击热区与其物理分离。
    let button_height = r.height() - if team_bar { 50. } else { 0. };
    let h = (button_height / rows as f32).min(58.);
    for (k, key) in keys.iter().enumerate() {
        let area = super::rect(
            x + (k % cols) as f32 * cell,
            r.top() + (button_height - h * rows as f32) / 2. + (k / cols) as f32 * h,
            cell,
            h,
        )
        .shrink(3.);
        // 交谈与攻击共用控制区，但必须是按钮自身的一次完整点击，不能从摇杆滑入触发。
        if s.talk_slot() == Some(k) {
            if button(
                ui,
                area,
                "guide-open",
                gameplay::guide_copy::talk(lang),
                false,
                true,
            ) {
                pad.press = Some(k);
            }
            continue;
        }
        let pressed = presses.iter().any(|p| area.contains(*p));
        let down = held.iter().any(|p| area.contains(*p));
        if pressed {
            pad.press = Some(k)
        }
        if k < 4 {
            // 同一显示帧收到按下与抬起时，也要把同时出现的跳跃和攻击交给下一次物理步。
            pad.held[k] = down || (pressed && matches!(s.active().1, Frame::Platform(_)))
        }
        if let Some(t) = theme {
            let bg = if down {
                secondary
            } else if k == 0 {
                primary
            } else {
                plate
            };
            fill(ui, area, t.corner, bg);
            center(
                ui,
                area.shrink(3.),
                label(key, lang),
                f32::from(t.size),
                true,
                if k == 0 || down { plate } else { secondary },
            );
            continue;
        }
        if k == 0 || down {
            fill(ui, area, 12, if down { NAVY } else { BLUE })
        } else {
            card(ui, area, 12, BORDER)
        }
        center(
            ui,
            area,
            label(key, lang),
            14.,
            true,
            if k == 0 || down { WHITE } else { LINK },
        );
    }
    pad
}
