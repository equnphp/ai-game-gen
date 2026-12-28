//! 三种呈现共享一份世界状态；相机只改变方向映射与画面，不参与目标随机数。
use super::super::{
    fps::{
        clock::Clock,
        input::{Input, Role},
    },
    math,
};
use super::{
    land::{self, Landscape, orient},
    progress::Slot,
    sim::{self, Point, Sim, State},
    *,
};
use egui::{Align2, Color32 as C, FontId, Pos2, Rect, Stroke, Vec2};
use std::time::Instant;
pub(super) struct Game {
    sim: Sim,
    slot: Slot,
    land: Landscape,
    ambience: crate::weather_sound::Ambience,
    clock: Clock,
    last: Instant,
    epoch: u64,
    control: Input,
    yaw: f32,
    last_save: u64,
    error: Option<&'static str>,
    rect: Option<Rect>,
    navigate: bool,
}
fn pos(p: Point) -> Vec2 {
    Vec2::new(p[0], p[1])
}
impl Game {
    pub fn new(id: &str, spec: Spec) -> Result<Self> {
        let root = crate::android_entry::world_slot(false)?;
        let (slot, sim) = Slot::open(&root, id, spec)?;
        let yaw = if sim.spec.view == View::Iso {
            std::f32::consts::FRAC_PI_4
        } else {
            0.
        };
        let last_save = sim.state.tick;
        let mut clock = Clock::default();
        if last_save > 0 {
            clock.pause();
        }
        Ok(Self {
            sim,
            slot,
            land: Default::default(),
            ambience: Default::default(),
            clock,
            last: Instant::now(),
            epoch: crate::android_entry::pause_epoch(),
            control: Input::default(),
            yaw,
            last_save,
            error: None,
            rect: None,
            navigate: false,
        })
    }
    pub fn save(&mut self) -> bool {
        match self.slot.save(&self.sim) {
            Ok(()) => {
                self.last_save = self.sim.state.tick;
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(e);
                self.clock.pause();
                false
            }
        }
    }
    fn walk_to(&mut self, screen: Pos2, r: Rect) {
        let target = if self.sim.spec.view == View::Flat {
            let v = (screen - r.center()) / scale(r);
            Some([v.x + self.sim.state.pos[0], v.y + self.sim.state.pos[1]])
        } else {
            land::camera(&self.sim, self.yaw, r.aspect_ratio()).and_then(|(_, vp)| {
                // 拾取物浮在地面之上。先按上帧实际呈现的位置命中，再回退到地表。
                let hit = self
                    .land
                    .visible_goals(&self.sim)
                    .filter_map(|(cell, point)| {
                        let [u, v] = math::project(&vp, point)?;
                        if u.abs() > 1. || v.abs() > 1. {
                            return None;
                        }
                        let at = r.center() + Vec2::new(u * r.width(), -v * r.height()) * 0.5;
                        let d = at.distance(screen);
                        (d <= 15.).then_some((d, cell))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((_, cell)) = hit {
                    return Some(sim::point(cell));
                }
                let ndc = [
                    2. * (screen.x - r.left()) / r.width() - 1.,
                    1. - 2. * (screen.y - r.top()) / r.height(),
                ];
                let ray = math::unproject(&vp.inverse()?, ndc)?;
                // 点地只认射线第一次落在实际地表的位置，不能把天空映射成远处地面。
                for i in 0..600 {
                    let [x, h, z] = ray.point(i as f32 * 0.1);
                    if h <= land::y(&self.sim.spec, x, z) {
                        return Some([x, z]);
                    }
                }
                None
            })
        };
        if let Some(dest) = target.and_then(|p| sim::ground_target(&self.sim.spec, p)) {
            self.navigate = false;
            self.sim.plan(dest);
        }
    }
    pub fn frame(
        &mut self,
        ui: &mut egui::Ui,
        state: Option<&RenderState>,
        viewport: &mut Viewport,
        locale: usize,
        editor: bool,
    ) -> Result<bool> {
        let r = ui.max_rect();
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        let stick = r.left_bottom() + Vec2::new(93., -82.);
        let nav = r.right_bottom() + Vec2::new(-85., -77.);
        let exit = Rect::from_min_size(r.left_top() + Vec2::new(18., 14.), Vec2::splat(46.));
        let pause = Rect::from_min_size(r.right_top() + Vec2::new(-68., 14.), Vec2::splat(46.));
        let (focused, events) = ui.input(|i| (i.focused, i.raw.events.clone()));
        let epoch = crate::android_entry::pause_epoch();
        // 冷启动时 Android 会先给无焦点帧，首个游戏步之前不写入暂停存档。
        let waiting_for_focus = self.sim.state.tick == 0 && !focused;
        let interruption = self.sim.state.tick > 0 && (epoch != self.epoch || !focused);
        self.epoch = epoch;
        let resized = self.rect.replace(r).is_some_and(|v| v != r);
        if interruption && !self.clock.paused() {
            self.clock.pause();
            self.save();
        }
        if interruption || resized || self.clock.paused() || self.sim.state.completed {
            self.control = Input::default()
        }
        let back = crate::android_entry::take_back();
        if back {
            if editor && self.clock.paused() {
                return Ok(self.save());
            }
            self.clock.pause();
            self.save();
        }
        if !waiting_for_focus
            && !interruption
            && !resized
            && !self.clock.paused()
            && !self.sim.state.completed
        {
            for event in events {
                if let egui::Event::Touch {
                    device_id,
                    id,
                    phase,
                    pos: at,
                    ..
                } = event
                {
                    if phase == egui::TouchPhase::Start {
                        if pause.contains(at) || editor && exit.contains(at) {
                            self.clock.pause();
                            self.control = Input::default();
                            self.save();
                            if exit.contains(at) && self.error.is_none() {
                                return Ok(true);
                            }
                            break;
                        }
                        if at.distance(nav) < 38. {
                            self.navigate = !self.navigate;
                            self.sim.route.clear();
                            if self.navigate
                                && let Some(c) = self.sim.nearest()
                            {
                                self.navigate = self.sim.plan(c);
                            }
                            continue;
                        }
                    }
                    let role = if at.distance(stick) <= 65. {
                        Role::Stick
                    } else {
                        Role::Look
                    };
                    self.control
                        .touch((device_id.0, id.0), phase, at, role, stick);
                }
            }
            if self.sim.spec.view == View::Third {
                self.yaw = (self.yaw - self.control.look_delta.x * 0.009)
                    .rem_euclid(std::f32::consts::TAU);
            }
            self.control.look_delta = Vec2::ZERO;
            if let Some(tap) = self.control.tap.take() {
                self.walk_to(tap, r);
            }
        }
        let manual = orient(self.yaw, self.control.motion.into());
        if self.control.motion.length() > 0.08 {
            self.navigate = false
        }
        let steps = if waiting_for_focus {
            0
        } else {
            self.clock.advance(dt, focused, self.sim.state.completed)
        };
        for _ in 0..steps {
            let old = sim::chunk(self.sim.state.pos);
            let got = self.sim.step(manual);
            if got {
                self.navigate = false;
            }
            if got
                || sim::chunk(self.sim.state.pos) != old
                || self.sim.state.tick.saturating_sub(self.last_save) >= 600
            {
                if !self.save() {
                    break;
                }
            }
            if self.sim.state.completed {
                break;
            }
        }
        let s = &self.sim;
        let painter = ui.painter();
        // 所有表现维度共享同一个已提交固定步，暂停和恢复不会推进天气。
        let weather = world_weather(&s.spec, s.state.tick);
        let sky = weather.apply(world_sky(s.state.tick));
        if s.spec.view == View::Flat {
            flat(s, r, painter, weather, sky);
            crate::weather_paint::paint(painter, r, weather, s.state.tick, s.spec.seed);
        } else {
            self.land.pose(s);
            self.land.scene.presentation.sky = Some(sky);
            self.land.scene.presentation.weather = weather;
            self.land.scene.presentation.weather_tick = s.state.tick;
            let (eye, vp) = land::camera(s, self.yaw, r.aspect_ratio()).ok_or(BAD)?;
            let physical = (r.size() * ui.ctx().pixels_per_point()).round();
            let state = state.ok_or(BAD)?;
            viewport
                .ensure_target(state, [physical.x as u32, physical.y as u32])
                .ok_or("WORLD_GPU")?;
            let gpu = viewport.gpu.as_mut().ok_or(BAD)?;
            let (_, limited) = gpu.render(
                &state.device,
                &state.queue,
                &self.land.scene,
                &[],
                &[],
                &[],
                2.,
                &vp,
                eye,
                self.land.key,
                None,
            );
            if limited {
                return Err("WORLD_BUDGET_EXCEEDED");
            }
            painter.image(
                gpu.texture_id().ok_or(BAD)?,
                r,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                C::WHITE,
            );
        }
        let mid = r.center();
        let panel = C::from_rgba_unmultiplied(9, 27, 47, 208);
        let gold = C::from_rgb(255, 212, 74);
        let label = |p: Pos2, t: &str, size: f32, c: C| {
            painter.text(p, Align2::CENTER_CENTER, t, FontId::proportional(size), c);
        };
        let active = focused && !self.clock.paused() && !s.state.completed;
        // 取角色耳位而非追踪相机。俯视地图没有屋顶几何，按露天处理。
        let indoor = active && s.spec.view != View::Flat && self.land.scene.objects.first().is_some_and(|actor| {
            super::super::canopy::sheltered(&self.land.scene, actor.world.transform_point([0., 1.45, 0.]))
        });
        self.ambience.update(s.spec.weather.unwrap_or_default(), s.state.tick, s.spec.seed, 0, indoor, active);
        if !self.clock.paused() && !s.state.completed {
            let width = r.width().min(410.) - 144.;
            let hud =
                Rect::from_center_size(Pos2::new(mid.x, pause.center().y), Vec2::new(width, 44.));
            painter.rect_filled(hud, 20, panel);
            let mut text = format!("◆  {} / {}     ", s.state.collected.len(), s.spec.goal);
            if let Some(target) = s.nearest() {
                let d = pos(sim::point(target)) - pos(s.state.pos);
                let v = pos(orient(-self.yaw, d.into())).normalized();
                let p = mid + v * 70.;
                let a = Vec2::new(-v.y, v.x);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        p + v * 11.,
                        p - v * 6. + a * 7.,
                        p - v * 3.,
                        p - v * 6. - a * 7.,
                    ],
                    gold,
                    Stroke::new(1., panel),
                ));
                text.push_str(&format!("{:.0} m", d.length()))
            }
            label(hud.center(), &text, 16., gold);
            if editor {
                painter.rect_filled(exit, 14, panel);
                label(exit.center(), "×", 26., C::WHITE);
            }
            painter.rect_filled(pause, 14, panel);
            for dx in [-4., 4.] {
                painter.rect_filled(
                    Rect::from_center_size(pause.center() + Vec2::new(dx, 0.), Vec2::new(4., 17.)),
                    1,
                    C::WHITE,
                );
            }
            painter.circle_filled(stick, 55., panel);
            painter.circle_stroke(stick, 44., Stroke::new(1., C::from_white_alpha(120)));
            painter.circle_filled(
                stick + self.control.motion / self.control.motion.length().max(1.) * 36.,
                19.,
                C::from_rgb(197, 238, 235),
            );
            painter.circle_filled(nav, 35., panel);
            painter.circle_stroke(nav, 31., Stroke::new(2., gold));
            label(nav, if self.navigate { "■" } else { "◆" }, 24., gold);
            ui.ctx().request_repaint();
        } else {
            painter.rect_filled(r, 0, C::from_black_alpha(127));
            painter.rect_filled(
                Rect::from_center_size(mid, Vec2::new(310., 215.)),
                18,
                panel,
            );
            label(
                mid - Vec2::new(0., 69.),
                self.error.unwrap_or(if s.state.completed {
                    [
                        "All collected",
                        "收集完成",
                        "收集完成",
                        "収集完了",
                        "수집 완료",
                        "Colección completa",
                        "Collecte terminée",
                    ][locale]
                } else {
                    [
                        "Paused",
                        "已暂停",
                        "已暫停",
                        "一時停止",
                        "일시 정지",
                        "Pausa",
                        "Pause",
                    ][locale]
                }),
                21.,
                C::WHITE,
            );
            let button = |ui: &mut egui::Ui, dy: f32, text: &str| {
                ui.put(
                    Rect::from_center_size(mid + Vec2::new(0., dy), Vec2::new(265., 44.)),
                    egui::Button::new(text),
                )
                .clicked()
            };
            let restart = [
                "Restart",
                "重新开始",
                "重新開始",
                "リスタート",
                "다시 시작",
                "Reiniciar",
                "Recommencer",
            ][locale];
            let resume = [
                "Continue",
                "继续",
                "繼續",
                "再開",
                "계속",
                "Continuar",
                "Continuer",
            ][locale];
            let completed = s.state.completed;
            if !completed && button(ui, -19., resume) && self.save() {
                self.clock.resume();
            }
            if button(ui, if completed { -12. } else { 30. }, restart) {
                let fresh = Sim::new(self.sim.spec.clone(), State::default())?;
                if self.slot.save(&fresh).is_ok() {
                    self.sim = fresh;
                    self.navigate = false;
                    self.last_save = 0;
                    self.error = None;
                    self.control = Input::default();
                    self.clock.resume();
                    self.last = Instant::now();
                } else {
                    self.error = Some(data::STORAGE)
                }
            }
            if editor && button(ui, 77., tr(locale, "back")) {
                return Ok(self.save());
            }
            if !self.clock.paused() && !self.sim.state.completed {
                ui.ctx().request_repaint();
            }
        }
        Ok(false)
    }
}
fn scale(r: Rect) -> f32 {
    (r.height() / 22.).max(6.)
}
// 同一存档切换表现维度时，日照、云量、灯光均取相同的已提交步数。
fn world_sky(tick:u64)->crate::sky_cycle::Sky{
    let hour=15.5+crate::sky_cycle::phase(tick);
    let cloud=0.24+0.18*((tick%7200) as f32 * std::f32::consts::TAU/7200.).sin();
    let mut sky=crate::sky_cycle::sample(hour,cloud);
    for (value,floor) in sky.ambient.iter_mut().zip(land::AMBIENT_LINEAR){
        *value=value.max(floor*0.42);
    }
    sky
}
fn world_weather(spec: &super::data::Spec, tick: u64) -> crate::weather::Weather {
    spec.weather.unwrap_or_default().sample(tick, spec.seed)
}

// 只改变地表颜色，不修改地形或通行信息；雪覆盖在雨后湿润的结果上。
fn ground_weather(base: C, weather: crate::weather::Weather) -> C {
    let wet = weather.wet.clamp(0., 1.);
    let snow = weather.frost.clamp(0., 1.);
    let channel = |value: u8, ice: f32| {
        let damp = f32::from(value) * (1. - 0.22 * wet);
        (damp + (ice - damp) * (0.72 * snow)).round().clamp(0., 255.) as u8
    };
    C::from_rgb(channel(base.r(), 224.), channel(base.g(), 235.), channel(base.b(), 238.))
}

fn flat(s: &Sim, r: Rect, p: &egui::Painter, weather: crate::weather::Weather, sky: crate::sky_cycle::Sky) {
    let k = scale(r);
    let at = |v: Point| r.center() + (pos(v) - pos(s.state.pos)) * k;
    let (x, z) = sim::cell(s.state.pos);
    let n = (r.width() * 0.5 / k).ceil() as i32 + 1;
    let rgb = C::from_rgb;
    p.rect_filled(r, 0, rgb(32, 97, 121));
    // 正交 2D 用平面格绘制，没有第三人称投影和透视缩放。地块、路线、拾取、角色逐层叠加。
    let mut trees = Vec::new();
    let mut field=crate::light_field::Field::new(r,k);
    // 视野外三格参与投影，移动相机时避免边缘阴影突现。
    for j in z - 14..=z + 14 {
        for i in x - n - 2..=x + n + 2 {
            if !sim::valid(&s.spec, (i, j)) {
                continue;
            }
            let v = sim::point((i, j));
            let a = at(v);
            let h = terrain::height(s.spec.seed, v[0], v[1]);
            let [f, b, _] = terrain::scatter(s.spec.seed, i, j, 2);
            let tile = if h < 2.3 {
                rgb(202, 182, 125)
            } else if h > 4.3 {
                rgb(93, 164, 104)
            } else {
                rgb(135 + (f * 9.) as u8, 187 + (b * 8.) as u8, 111)
            };
            p.rect_filled(Rect::from_center_size(a, Vec2::splat(k + 1.)), 0, ground_weather(tile, weather));
            if b > 0.75 {
                p.line_segment(
                    [a, a + Vec2::new(k * 0.18, -k * 0.19)],
                    Stroke::new(1.35, rgb(87, 146, 82)),
                );
            }
            if let Some(shape) = super::footprint::at(&s.spec, (i, j)) {
                // 平面光场用旋转岩石的包围盒、树冠的收缩足印，实际通行仍由物理轮廓判断。
                let (sin,cos)=shape.yaw.sin_cos();
                let [hx,hz]=shape.half;
                let half=if shape.rock {
                    Vec2::new(hx*cos.abs()+hz*sin.abs(),hz*cos.abs()+hx*sin.abs())
                } else {Vec2::splat(0.38)};
                field.block(Rect::from_center_size(a,half*(2.*k)));
                if shape.rock {
                    // 俯视图保留同一块岩石的旋转轮廓，不再把所有障碍都绘成树。
                    let [x, z] = shape.half;
                    let points = [[-x, -z], [x, -z], [x, z], [-x, z]]
                        .map(|v| a + pos(land::orient(shape.yaw, v)) * k);
                    p.add(egui::Shape::convex_polygon(
                        points.to_vec(),
                        rgb(92, 116, 130),
                        Stroke::new(1., rgb(67, 83, 98)),
                    ));
                    p.line_segment([points[0], points[1]], Stroke::new(1.5, rgb(173, 191, 188)));
                } else {
                    trees.push(a)
                }
            }
        }
    }
    let edge = s.spec.radius as f32;
    p.rect_stroke(
        Rect::from_min_max(at([-edge, -edge]), at([edge, edge])),
        0,
        Stroke::new(k * 0.30, rgb(77, 98, 118)),
        egui::StrokeKind::Outside,
    );
    for a in trees {
        p.circle_filled(a + Vec2::splat(k * 0.18), k * 0.56, C::from_black_alpha(51));
        p.circle_filled(a, k * 0.55, rgb(20, 93, 70));
        p.circle_filled(a - Vec2::splat(k * 0.1), k * 0.4, rgb(41, 132, 77));
        p.circle_filled(a - Vec2::splat(k * 0.18), k * 0.21, rgb(105, 174, 87));
    }
    // 指引线与玩家标记在光照之后绘制，夜间仍能辨别路线。
    field.lamp(r.center(),4.2,[1.9,1.1,0.48],None);
    for (i,&c) in s.goals.iter().enumerate(){
        if !s.state.collected.contains(&i) {
            field.lamp(at(sim::point(c)),2.75,[2.4,1.22,0.12],None);
        }
    }
    field.paint(p,sky);
    for &c in &s.route {
        p.circle_filled(at(sim::point(c)), k * 0.12, C::WHITE);
    }
    for (i, &c) in s.goals.iter().enumerate() {
        if !s.state.collected.contains(&i) {
            let a = at(sim::point(c));
            p.circle_filled(a, k * 0.65, C::from_black_alpha(130));
            p.add(egui::Shape::convex_polygon(
                vec![
                    a - Vec2::Y * k * 0.53,
                    a + Vec2::X * k * 0.4,
                    a + Vec2::Y * k * 0.53,
                    a - Vec2::X * k * 0.4,
                ],
                rgb(255, 210, 67),
                Stroke::new(1.5, C::WHITE),
            ));
        }
    }
    let a = r.center();
    let dir = Vec2::new(s.state.heading.sin(), s.state.heading.cos());
    p.circle_filled(a + Vec2::splat(2.), k * 0.64, C::from_black_alpha(97));
    p.circle_filled(a, k * 0.58, rgb(233, 81, 32));
    p.circle_filled(a + dir * k * 0.16, k * 0.39, rgb(255, 220, 136));
    p.circle_filled(a + dir * k * 0.37, k * 0.24, rgb(24, 51, 78));
}

#[cfg(test)]
mod weather_tests {
    use super::*;

    #[test]
    fn weather_uses_seed_and_committed_tick_deterministically() {
        let mut spec=super::super::data::fixture();
        for tick in [0, 1, 5400, u64::MAX] {
            let expected=crate::weather::Settings::default().sample(tick,spec.seed);
            for view in [View::Flat, View::Iso, View::Third] {
                spec.view=view;
                assert_eq!(world_weather(&spec,tick),expected);
            }
        }
        spec.weather=Some(crate::weather::Settings{mode:5,..Default::default()});
        assert!(world_weather(&spec,123).snow>0.);
    }

    #[test]
    fn flat_ground_preserves_clear_color_and_shows_wet_and_snow() {
        let base = C::from_rgb(100, 140, 90);
        assert_eq!(ground_weather(base, Default::default()), base);
        let wet = ground_weather(base, crate::weather::Weather { wet: 1., ..Default::default() });
        let snow = ground_weather(base, crate::weather::Weather { frost: 1., ..Default::default() });
        assert!(wet.r() < base.r() && wet.g() < base.g());
        assert!(snow.r() > base.r() && snow.b() > base.b());
    }
}
