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
    slot: Option<Slot>,
    party: Option<team::Party>,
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
        Ok(Self::from_sim(sim, Some(slot), None, &root))
    }
    pub fn cooperative(spec: Spec) -> Result<Self> {
        // 探索联机建立独立运行代，连 Slot::open 都不调用，不产生、读入或覆盖任何单人进度。
        let sim = Sim::new(spec, State::default())?;
        let root = crate::android_entry::world_slot(false)?;
        let party = team::Party::new(&sim.spec);
        Ok(Self::from_sim(sim, None, Some(party), &root))
    }
    fn from_sim(
        sim: Sim,
        slot: Option<Slot>,
        party: Option<team::Party>,
        root: &std::path::Path,
    ) -> Self {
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
        let land = Landscape::streaming(&sim.spec, root);
        Self {
            sim,
            slot,
            party,
            land,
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
        }
    }
    pub(super) fn prime(&mut self) {
        // 联机位置由入场首个服务端帧决定，不猜测出生位置。
        if self.party.is_none() {
            self.land.prime(&self.sim);
        }
    }
    fn finish(&mut self, ui: &egui::Ui) -> bool {
        if let Some(team) = &mut self.party {
            team.exit();
            ui.ctx().request_repaint();
            return false;
        }
        self.save()
    }
    pub fn save(&mut self) -> bool {
        let Some(slot) = &mut self.slot else {
            return self.party.is_some();
        };
        match slot.save(&self.sim) {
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
    fn walk_to(&mut self, screen: Pos2, r: Rect, displayed_at: Instant) {
        // 用触点对应的上一帧相机求世界目标，释放显示视图后再从服务器脚点规划。
        let visible = team::Presentation::at(&mut self.sim, self.party.as_ref(), displayed_at);
        let s = visible.sim();
        let target = if s.spec.view == View::Flat {
            let v = (screen - r.center()) / scale(r);
            let at = s.state.pos;
            Some([v.x + at[0], v.y + at[1]])
        } else {
            land::camera(s, self.yaw, r.aspect_ratio()).and_then(|(_, vp)| {
                // 拾取物浮在地面之上。先按上帧实际呈现的位置命中，再回退到地表。
                let hit = self
                    .land
                    .visible_goals(s)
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
                // 只认已绘制地块的实际地表首交点，不能把天空映射成远处的导航目的地。
                self.land.hit_ground(&ray)
            })
        };
        drop(visible);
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
        let displayed_at = self.last;
        let dt = now.duration_since(displayed_at).as_secs_f64();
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
        // Android 生命周期切换后丢弃内存凭据和旧接收端，重新进入时服务端恢复同队角色。
        if self.party.is_some() && epoch != self.epoch {
            if self.rect.is_some() {
                return Ok(true);
            }
            // 首帧横屏切换可能已经触发过暂停，尚未出现登录页时用新代次初始化。
            self.party = Some(team::Party::new(&self.sim.spec));
        }
        self.epoch = epoch;
        let playing = self
            .party
            .as_ref()
            .is_none_or(|team| team.entered && !team.quitting);
        let resized = self.rect.replace(r).is_some_and(|v| v != r);
        if interruption && !self.clock.paused() {
            self.clock.pause();
            self.save();
        }
        if interruption || resized || self.clock.paused() || self.sim.state.completed {
            self.control = Input::default()
        }
        let back = crate::android_entry::take_back();
        if back && playing {
            if editor && self.clock.paused() {
                return Ok(self.finish(ui));
            }
            self.clock.pause();
            self.save();
        }
        if playing
            && !waiting_for_focus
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
                                return Ok(if self.party.is_some() {
                                    self.finish(ui)
                                } else {
                                    true
                                });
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
                self.walk_to(tap, r, displayed_at);
            }
        }
        let manual = orient(self.yaw, self.control.motion.into());
        if self.control.motion.length() > 0.08 {
            self.navigate = false
        }
        if let Some(team) = &mut self.party {
            if !focused {
                self.control = Input::default();
                self.land.set_suspended(true);
            } else if playing && !self.clock.paused() {
                team.steer(&mut self.sim, manual, &mut self.navigate);
            }
            let old_count = self.sim.state.collected.len();
            if let Some(close) = team.sync(
                ui,
                locale,
                &mut self.sim,
                self.clock.paused() || !focused,
                back,
                now,
            )? {
                self.control = Input::default();
                self.land.set_suspended(true);
                self.navigate = false;
                self.ambience.update(
                    self.sim.spec.weather.unwrap_or_default(),
                    self.sim.state.tick,
                    self.sim.spec.seed,
                    0,
                    false,
                    false,
                );
                return Ok(close);
            }
            if old_count != self.sim.state.collected.len() && self.navigate {
                // 队友已拿走当前目标时重新寻路，绝不继续追逐已从服务端消失的拾取物。
                self.sim.route.clear();
                self.navigate = self
                    .sim
                    .nearest()
                    .is_some_and(|target| self.sim.plan(target));
            }
        }
        // 服务端帧已经给出人物坐标与收集状态，联机时不能再运行本地固定步。
        let steps = if waiting_for_focus || self.party.is_some() {
            0
        } else {
            self.clock.advance(dt, focused, self.sim.state.completed)
        };
        // 出生和读档先装入活动圈。单步不足一格，跨区时目标邻域也已在旧 5×5 圈内。
        // 在下一步和保存前更新窗口，碰撞与导航仍由同一全局整数格规则权威判定。
        self.land
            .set_suspended(!focused || self.clock.paused() || self.sim.state.completed);
        self.land.begin_frame(
            dt,
            playing && !resized && !interruption,
            self.sim.state.pos,
            self.yaw,
        );
        // 组队没有本地固定步，收到新位置后仍要按权威点切块，不能等相机插值跨过边界。
        if self.land.loaded == 0 || self.party.is_some() {
            self.land.prepare(&self.sim);
        }
        for _ in 0..steps {
            let old = sim::chunk(self.sim.state.pos);
            let got = self.sim.step(manual);
            if got {
                self.navigate = false;
            }
            let crossed = sim::chunk(self.sim.state.pos) != old;
            if crossed {
                self.land.prepare(&self.sim);
            }
            if got || crossed || self.sim.state.tick.saturating_sub(self.last_save) >= 600 {
                if !self.save() {
                    break;
                }
            }
            if self.sim.state.completed {
                break;
            }
        }
        // 联机渲染使用独立插值投影；上一句之前的模拟、寻路和分区加载仍读权威坐标。
        let visible = team::Presentation::at(&mut self.sim, self.party.as_ref(), now);
        let s = visible.sim();
        let painter = ui.painter();
        // 所有表现维度共享同一个已提交固定步，暂停和恢复不会推进天气。
        let weather = world_weather(&s.spec, s.state.tick);
        let sky = weather.apply(world_sky(s.state.tick));
        if s.spec.view == View::Flat {
            if self.party.is_none() {
                self.land.prepare(s);
            }
            flat(s, &self.land, r, painter, weather, sky);
            crate::weather_paint::paint(painter, r, weather, s.state.tick, s.spec.seed);
        } else {
            if self.party.is_some() {
                self.land.pose_prepared(s);
                self.land.pose_peers(s, &visible.peers);
            } else {
                self.land.pose(s);
            }
            self.land.scene.presentation.sky = Some(sky);
            self.land.scene.presentation.weather = weather;
            self.land.scene.presentation.weather_tick = s.state.tick;
            let (eye, vp) = land::camera(s, self.yaw, r.aspect_ratio()).ok_or(BAD)?;
            let physical = (r.size() * ui.ctx().pixels_per_point()).round();
            let state = state.ok_or(BAD)?;
            let target = self.land.tier().target(
                [physical.x as u32, physical.y as u32],
                state.device.limits().max_texture_dimension_2d,
            );
            let target = viewport.ensure_target(state, target).ok_or("WORLD_GPU")?;
            // 普通编辑器缩窗需缩至一半才释放旧纹理。这里已有慢/快帧滞回，
            // 不能让 85% 和 70% 两档仍向原尺寸纹理绘制。
            if !resized
                && self.land.tier() != budget::Tier::Full
                && let Some(gpu) = viewport.gpu.as_mut()
                && gpu.size != target
            {
                if let Err(reason) = gpu.resize(&state.device, &state.renderer, target) {
                    viewport.reason = Some(reason);
                    viewport.gpu = None;
                    return Err("WORLD_GPU");
                }
                viewport.generation += 1;
                viewport.frame = None;
            }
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
        let indoor = active
            && s.spec.view != View::Flat
            && self.land.scene.objects.first().is_some_and(|actor| {
                super::super::canopy::sheltered(
                    &self.land.scene,
                    actor.world.transform_point([0., 1.45, 0.]),
                )
            });
        self.ambience.update(
            s.spec.weather.unwrap_or_default(),
            s.state.tick,
            s.spec.seed,
            0,
            indoor,
            active,
        );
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
            if let Some(team) = &self.party {
                team.markers(s, &visible.peers, r, painter, self.yaw, scale(r), locale);
            }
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
            drop(visible);
            if !completed && button(ui, -19., resume) && self.save() {
                self.clock.resume();
            }
            if let Some(slot) = &mut self.slot
                && button(ui, if completed { -12. } else { 30. }, restart)
            {
                let fresh = Sim::new(self.sim.spec.clone(), State::default())?;
                if slot.save(&fresh).is_ok() {
                    // 重开独占新代，不复用旧读盘回调。
                    self.land = match crate::android_entry::world_slot(false) {
                        Ok(root) => Landscape::streaming(&fresh.spec, &root),
                        Err(_) => Landscape::default(),
                    };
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
            let back_y = if self.party.is_some() {
                if completed { 0. } else { 41. }
            } else {
                77.
            };
            if editor && button(ui, back_y, tr(locale, "back")) {
                return Ok(self.finish(ui));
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
fn world_sky(tick: u64) -> crate::sky_cycle::Sky {
    let hour = 15.5 + crate::sky_cycle::phase(tick);
    let cloud = 0.24 + 0.18 * ((tick % 7200) as f32 * std::f32::consts::TAU / 7200.).sin();
    let mut sky = crate::sky_cycle::sample(hour, cloud);
    for (value, floor) in sky.ambient.iter_mut().zip(land::AMBIENT_LINEAR) {
        *value = value.max(floor * 0.42);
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
        (damp + (ice - damp) * (0.72 * snow))
            .round()
            .clamp(0., 255.) as u8
    };
    C::from_rgb(
        channel(base.r(), 224.),
        channel(base.g(), 235.),
        channel(base.b(), 238.),
    )
}

// 平面地表、地物、树冠分层提交。同类图元共用网格，避免每格新建一条矩形或圆形绘制命令。
fn flat_quad(mesh: &mut egui::Mesh, points: [Pos2; 4], colors: [C; 4]) {
    let n = mesh.vertices.len() as u32;
    for (p, c) in points.into_iter().zip(colors) {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(n, n + 1, n + 2);
    mesh.add_triangle(n, n + 2, n + 3);
}

fn flat_crown(mesh: &mut egui::Mesh, at: Pos2, k: f32, phase: f32, detail: bool) {
    let count: u32 = if detail { 12 } else { 7 };
    let shadow = C::from_black_alpha(53);
    let dark = C::from_rgb(18, 91, 66);
    let lit = C::from_rgb(101, 176, 89);
    let mid = C::from_rgb(49, 139, 77);
    // 同一格的树冠轮廓只取决于种子。近处保留叶缝和朝光面，远处只交一个渐变三角扇。
    for layer in 0..=if detail { 2 } else { 1 } {
        let (shift, radius, center, edge) = match layer {
            0 => (0.16, 0.55, shadow, shadow),
            1 => (-0.02, 0.55, if detail { mid } else { lit }, dark),
            _ => (-0.14, 0.37, lit, mid),
        };
        let base = mesh.vertices.len() as u32;
        let pos = at + Vec2::splat(k * shift);
        mesh.colored_vertex(pos - Vec2::splat(k * 0.08), center);
        for j in 0..count {
            let angle = phase + j as f32 * std::f32::consts::TAU / count as f32;
            let (u, v) = angle.sin_cos();
            let lobe = if detail && layer != 0 && j % 2 == 0 {
                0.87
            } else {
                1.
            };
            mesh.colored_vertex(pos + Vec2::new(u, v) * (k * radius * lobe), edge);
            mesh.add_triangle(base, base + j + 1, base + (j + 1) % count + 1);
        }
    }
}

fn flat_layers(
    s: &Sim,
    land: &Landscape,
    r: Rect,
    k: f32,
    field: &mut crate::light_field::Field,
    weather: crate::weather::Weather,
) -> [egui::Mesh; 3] {
    let at = |v: Point| r.center() + (pos(v) - pos(s.state.pos)) * k;
    let (x, z) = sim::cell(s.state.pos);
    let radius = s.spec.bound();
    let n = ((r.width() * 0.5 / k).ceil() as i32).min(radius * 2) + 3;
    let m = ((r.height() * 0.5 / k).ceil() as i32).min(radius * 2) + 3;
    let rgb = C::from_rgb;
    let mut soil = egui::Mesh::default();
    let mut details = egui::Mesh::default();
    let mut canopy = egui::Mesh::default();
    let area = r.expand(k * 0.78);
    let detail_radius = land.tier().flat_radius();
    let half = Vec2::splat(k * 0.5 + 0.5);
    // 屏幕外三格仍可投下阴影，但不提交完全落在窗口外的几何。
    for j in (z - m).max(-radius)..=(z + m).min(radius) {
        for i in (x - n).max(-radius)..=(x + n).min(radius) {
            let a = at(sim::point((i, j)));
            let ground = land.ground(&s.spec, (i, j));
            if let Some(shape) = ground.shape {
                let (sin, cos) = shape.yaw.sin_cos();
                let [hx, hz] = shape.half;
                let extent = if shape.rock {
                    Vec2::new(
                        hx * cos.abs() + hz * sin.abs(),
                        hz * cos.abs() + hx * sin.abs(),
                    )
                } else {
                    Vec2::splat(0.38)
                };
                field.block(Rect::from_center_size(a, extent * (2. * k)));
            }
            if !area.contains(a) {
                continue;
            }
            let [f, b] = ground.tint;
            let close = (i - x).abs().max((j - z).abs()) <= detail_radius && k >= 9.;
            let tile = if ground.h < 2.3 {
                rgb(202, 182, 125)
            } else if ground.h > 4.3 {
                rgb(93, 164, 104)
            } else {
                rgb(135 + (f * 9.) as u8, 187 + (b * 8.) as u8, 111)
            };
            let top = ground_weather(tile, weather);
            let shade = ground_weather(rgb(tile.r() - 4, tile.g() - 6, tile.b() - 3), weather);
            let cell = Rect::from_min_max(a - half, a + half);
            flat_quad(
                &mut soil,
                [
                    cell.left_top(),
                    cell.right_top(),
                    cell.right_bottom(),
                    cell.left_bottom(),
                ],
                [top, top, shade, shade],
            );
            if let Some(shape) = ground.shape {
                if shape.rock {
                    // 外轮廓与 3D 的旋转盒同向，亮面只向盒内收缩。
                    let [hx, hz] = shape.half;
                    let corners = [[-hx, -hz], [hx, -hz], [hx, hz], [-hx, hz]]
                        .map(|v| a + pos(land::orient(shape.yaw, v)) * k);
                    let lit = rgb(123, 149, 158);
                    let dark = rgb(73, 96, 113);
                    flat_quad(&mut details, corners, [lit, lit, dark, dark]);
                    if close {
                        let rim = corners.map(|q| a + (q - a) * 0.84);
                        flat_quad(
                            &mut details,
                            [corners[0], corners[1], rim[1], rim[0]],
                            [rgb(173, 191, 188), lit, lit, lit],
                        );
                    }
                } else {
                    flat_crown(&mut canopy, a, k, f * 6., close);
                }
            } else if close && b > 0.75 {
                for blade in [-1., 1.] {
                    let base = details.vertices.len() as u32;
                    let foot = a + Vec2::new(f - 0.5, 0.22) * k * 0.65;
                    details.colored_vertex(foot, rgb(64, 120, 67));
                    details.colored_vertex(foot + Vec2::X * k * 0.075, rgb(81, 139, 79));
                    details.colored_vertex(
                        foot + Vec2::new(blade * 0.13, -0.16 - f * 0.16) * k,
                        ground_weather(rgb(164, 208, 102), weather),
                    );
                    details.add_triangle(base, base + 1, base + 2);
                }
            }
        }
    }
    [soil, details, canopy]
}

fn flat(
    s: &Sim,
    land: &Landscape,
    r: Rect,
    p: &egui::Painter,
    weather: crate::weather::Weather,
    sky: crate::sky_cycle::Sky,
) {
    let k = scale(r);
    let at = |v: Point| r.center() + (pos(v) - pos(s.state.pos)) * k;
    let rgb = C::from_rgb;
    p.rect_filled(r, 0, rgb(32, 97, 121));
    let mut field = crate::light_field::Field::new(r, k);
    for layer in flat_layers(s, land, r, k, &mut field, weather) {
        if !layer.indices.is_empty() {
            p.add(egui::Shape::mesh(layer));
        }
    }
    let edge = s.spec.radius as f32;
    p.rect_stroke(
        Rect::from_min_max(at([-edge, -edge]), at([edge, edge])),
        0,
        Stroke::new(k * 0.30, rgb(77, 98, 118)),
        egui::StrokeKind::Outside,
    );
    // 指引线与玩家标记在光照之后绘制，夜间仍能辨别路线。
    field.lamp(r.center(), 4.2, [1.9, 1.1, 0.48], None);
    for (i, &c) in s.goals.iter().enumerate() {
        if !s.state.collected.contains(&i) {
            field.lamp(at(sim::point(c)), 2.75, [2.4, 1.22, 0.12], None);
        }
    }
    field.paint(p, sky);
    // 跨区路线可能跨越上千格，只为屏内路点创建绘制命令。
    let visible = r.expand(k * 0.12);
    for &c in &s.route {
        let marker = at(sim::point(c));
        if visible.contains(marker) {
            p.circle_filled(marker, k * 0.12, C::WHITE);
        }
    }
    for (i, &c) in s.goals.iter().enumerate() {
        if !s.state.collected.contains(&i) {
            let a = at(sim::point(c));
            if !r.expand(k * 0.66).contains(a) {
                continue;
            }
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
    fn flat_geometry_scales_with_view_not_world_area() {
        let mut spec = super::super::data::fixture();
        spec.view = View::Flat;
        spec.radius = 512;
        let game = Sim::new(spec, State::default()).unwrap();
        let mut land = Landscape::default();
        land.prepare(&game);
        let r = Rect::from_min_size(Pos2::ZERO, Vec2::new(880., 440.));
        let k = scale(r);
        let mut field = crate::light_field::Field::new(r, k);
        let layers = flat_layers(&game, &land, r, k, &mut field, Default::default());
        assert!(layers[0].vertices.len() <= 46 * 24 * 4);
        for mesh in layers {
            assert!(!mesh.indices.is_empty());
            assert!(
                mesh.indices
                    .iter()
                    .all(|&i| (i as usize) < mesh.vertices.len())
            );
            assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
        }
    }

    #[test]
    fn flat_tier_limits_decorations_without_changing_land_or_shadow_blockers() {
        let mut spec = super::super::data::fixture();
        spec.view = View::Flat;
        let game = Sim::new(spec, State::default()).unwrap();
        let mut land = Landscape::default();
        land.prepare(&game);
        let r = Rect::from_min_size(Pos2::ZERO, Vec2::new(880., 440.));
        let k = scale(r);
        let layers = |land: &Landscape| {
            let mut field = crate::light_field::Field::new(r, k);
            flat_layers(&game, land, r, k, &mut field, Default::default())
        };
        let full = layers(&land);
        for i in 0..55 {
            land.begin_frame(0.035, true, [i as f32 * 0.1, 0.], 0.);
            land.prepare(&game);
        }
        let lean = layers(&land);
        assert_eq!(lean[0].indices, full[0].indices);
        assert!(
            lean[0]
                .vertices
                .iter()
                .zip(&full[0].vertices)
                .all(|(a, b)| a.pos == b.pos && a.color == b.color)
        );
        assert!(lean[1].vertices.len() < full[1].vertices.len());
        assert!(lean[2].vertices.len() < full[2].vertices.len());
    }

    #[test]
    fn weather_uses_seed_and_committed_tick_deterministically() {
        let mut spec = super::super::data::fixture();
        for tick in [0, 1, 5400, u64::MAX] {
            let expected = crate::weather::Settings::default().sample(tick, spec.seed);
            for view in [View::Flat, View::Iso, View::Third] {
                spec.view = view;
                assert_eq!(world_weather(&spec, tick), expected);
            }
        }
        spec.weather = Some(crate::weather::Settings {
            mode: 5,
            ..Default::default()
        });
        assert!(world_weather(&spec, 123).snow > 0.);
    }

    #[test]
    fn flat_ground_preserves_clear_color_and_shows_wet_and_snow() {
        let base = C::from_rgb(100, 140, 90);
        assert_eq!(ground_weather(base, Default::default()), base);
        let wet = ground_weather(
            base,
            crate::weather::Weather {
                wet: 1.,
                ..Default::default()
            },
        );
        let snow = ground_weather(
            base,
            crate::weather::Weather {
                frost: 1.,
                ..Default::default()
            },
        );
        assert!(wet.r() < base.r() && wet.g() < base.g());
        assert!(snow.r() > base.r() && snow.b() > base.b());
    }
}
