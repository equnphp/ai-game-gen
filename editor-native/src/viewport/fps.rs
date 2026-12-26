//! 安卓原生靶场预览。只有已提交、固定的 Core 快照可进入这个运行档。
use super::{Mat4, Ray, RenderState, Viewport, math, pick, scene};
use crate::{core_host::CoreHost, project::Snapshot, request};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    ffi::c_void,
    sync::mpsc,
    time::{Duration, Instant},
};

mod clock;
mod combat;
mod package;
pub(crate) use package::standalone;
const PROFILE: &str = "gg-native-scene3d-fps-dev-1";
const INVALID: &str = "FPS_PREVIEW_INVALID";
const FOV: f32 = 1.05;
#[used]
static JOLT_NOTICE: &str = include_str!("../../android/fps/Jolt.LICENSE");

pub(crate) struct Level {
    pub consumer: String,
    snapshot: String,
    scene: Value,
    rules: Value,
}

pub(crate) fn capture(host: &mut CoreHost, view: &Snapshot) -> Result<Level, String> {
    let id = Some(view.project_id.as_deref().ok_or(INVALID)?);
    let scene = view
        .documents
        .iter()
        .find(|d| d["kind"] == "scene3d")
        .ok_or(INVALID)?;
    let mut docs = view
        .documents
        .iter()
        .filter(|d| d["kind"] == "scene3d.fps_rules");
    let rules = docs.next().ok_or(INVALID)?;
    if docs.next().is_some() {
        return Err(INVALID.into());
    }
    let lock = request(
        host,
        "snapshot.capture",
        id,
        Some(&view.head),
        json!({"purpose":"preview","label":PROFILE}),
    )?;
    let consumer = lock["consumerId"].as_str().ok_or(INVALID)?.to_owned();
    let load = (|| {
        if lock["headRevision"] != view.head || lock["projectId"] != id.unwrap() {
            return Err("REVISION_CONFLICT".into());
        }
        let mut read = |doc: &Value| -> Result<Value, String> {
            let body = request(
                host,
                "document.read",
                id,
                None,
                json!({"snapshotId":lock["snapshotId"],"documentId":doc["id"]}),
            )?;
            if body["contentHash"] != doc["contentHash"]
                || body["kind"] != doc["kind"]
                || body["schemaVersion"] != 1
            {
                return Err(INVALID.into());
            }
            Ok(body)
        };
        let scene = read(scene)?;
        let rules = read(rules)?["body"].clone();
        if rules["sceneDocumentId"] != scene["documentId"] || rules["goal"] != "hit_all_targets" {
            return Err(INVALID.into());
        }
        Ok(Level {
            consumer: consumer.clone(),
            snapshot: lock["manifestHash"].as_str().ok_or(INVALID)?.into(),
            scene,
            rules,
        })
    })();
    if load.is_err() {
        request(
            host,
            "snapshot.release",
            id,
            None,
            json!({"consumerId":consumer}),
        )?;
    }
    load
}

unsafe extern "C" {
    fn gg_fps_open(bytes: *const u8, size: usize, xyz: *mut f32) -> *mut c_void;
    fn gg_fps_step(world: *mut c_void, x: f32, z: f32, xyz: *mut f32) -> i32;
    fn gg_fps_close(world: *mut c_void);
}
struct Physics(std::ptr::NonNull<c_void>);
impl Drop for Physics {
    fn drop(&mut self) {
        // 句柄唯一归该次试玩所有。重开创建新的世界，不复用上一轮碰撞缓存。
        unsafe { gg_fps_close(self.0.as_ptr()) }
    }
}

#[derive(Default)]
pub(crate) struct Player {
    pending: Option<mpsc::Receiver<Result<Level, String>>>,
    level: Option<Level>,
    run: Option<Run>,
    release: Option<String>,
    waiting: Option<Instant>,
    // 切横屏过程中可能有多个尺寸、失焦和焦点恢复，不能在中间一帧建立战斗世界。
    ready_surface: Option<(Rect, u64, Instant)>,
    combat: bool,
    game_only: bool,
    export: package::Export,
}

impl Player {
    pub fn wait(&mut self, receiver: mpsc::Receiver<Result<Level, String>>) {
        self.combat = false;
        self.export = Default::default();
        self.pending = Some(receiver)
    }
    pub fn active(&self) -> bool {
        self.pending.is_some() || self.level.is_some()
    }
    pub fn take_release(&mut self) -> Option<String> {
        self.release.take()
    }
    fn close(&mut self) {
        self.pending = None;
        self.run = None;
        self.waiting = None;
        self.ready_surface = None;
        if let Some(level) = self.level.take() {
            self.release = Some(level.consumer);
            crate::android_entry::preview_orientation(false);
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        state: Option<&RenderState>,
        viewport: &mut Viewport,
        locale: usize,
    ) -> Result<(), String> {
        // 暂停时等待下一次输入或系统唤醒，不让静止画面持续占用 GPU。
        if self.run.as_ref().is_none_or(|r| !r.clock.paused()) || self.export.active() {
            ui.ctx().request_repaint();
        }
        if crate::android_entry::take_back() {
            self.close();
            return Ok(());
        }
        let next = self.update(ui, state, viewport, locale);
        if next.is_err() {
            self.close()
        }
        next
    }
    fn update(
        &mut self,
        ui: &mut egui::Ui,
        state: Option<&RenderState>,
        viewport: &mut Viewport,
        locale: usize,
    ) -> Result<(), String> {
        if let Some(rx) = &self.pending {
            let reply = match rx.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    return Ok(());
                }
                Err(_) => return Err("FPS_SNAPSHOT_UNAVAILABLE".into()),
            };
            self.pending = None;
            self.level = Some(reply?);
            if !crate::android_entry::preview_orientation(true) {
                return Err("FPS_ORIENTATION".into());
            }
            self.waiting = Some(Instant::now());
        }
        let rect = ui.max_rect();
        if rect.width() <= rect.height() {
            self.ready_surface = None;
            if self
                .waiting
                .is_some_and(|at| at.elapsed() > Duration::from_secs(6))
            {
                return Err("FPS_ORIENTATION".into());
            }
            ui.spinner();
            return Ok(());
        }
        let level = self.level.as_ref().ok_or(INVALID)?;
        if self.run.is_none() {
            if !ui.input(|input| input.focused) {
                self.ready_surface = None;
                ui.spinner();
                return Ok(());
            }
            if self.waiting.is_some() && !self.game_only {
                // 编辑器主动切换方向时，首帧横屏可能仍处于窗口交接期。先等尺寸和焦点
                // 在同一代次连续稳定 200ms，首次建局后便只按真实生命周期处理暂停。
                let epoch = crate::android_entry::pause_epoch();
                let ready = self.ready_surface.get_or_insert_with(|| (rect, epoch, Instant::now()));
                if ready.0 != rect || ready.1 != epoch {
                    *ready = (rect, epoch, Instant::now());
                }
                if ready.2.elapsed() < Duration::from_millis(200) {
                    ui.spinner();
                    return Ok(());
                }
            }
            self.waiting = None;
            self.ready_surface = None;
            self.run = Some(Run::open(level, self.combat)?)
        }
        if !self.game_only && self.export.show(ui, level, self.combat, locale)? {
            if let Some(run) = self.run.as_mut() {
                run.last = Instant::now();
                run.controls = Input::default();
                run.clock.pause();
            }
            return Ok(());
        }
        let run = self.run.as_mut().ok_or(INVALID)?;
        match run.frame(
            ui,
            rect,
            state.ok_or("VIEWPORT_DEVICE_UNAVAILABLE")?,
            viewport,
            locale,
            !self.game_only,
        )? {
            Command::Exit => self.close(),
            Command::Restart => {
                self.run = Some(Run::open(level, self.combat)?);
                ui.ctx().request_repaint();
            }
            Command::Switch => {
                ui.ctx().request_repaint();
                self.combat = !self.combat;
                self.run = Some(Run::open(level, self.combat)?);
            }
            Command::Export => self.export.confirm(),
            Command::None => {}
        }
        Ok(())
    }
}

#[derive(Default)]
struct Input {
    stick: Option<(egui::TouchId, Pos2)>,
    look: Option<(egui::TouchId, Pos2, Pos2)>,
    motion: Vec2,
    look_delta: Vec2,
    tap: Option<Pos2>,
    fire: bool,
    hold: Option<egui::TouchId>,
}
enum Command {
    Switch,
    Export,
    None,
    Exit,
    Restart,
}

struct Run {
    battle: Option<combat::Battle>,
    heavy: bool,
    next_fire: u64,
    parts: Vec<Mat4>,
    scene: scene::Scene,
    physics: Physics,
    targets: BTreeSet<String>,
    hits: BTreeSet<String>,
    position: [f32; 3],
    yaw: i32,
    pitch: i32,
    eye_height: f32,
    tick: u64,
    last: Instant,
    clock: clock::Clock,
    pause_epoch: u64,
    controls: Input,
    flash: u64,
    hit_flash: u64,
    name: String,
    key: u64,
    shots: u64,
    events: Vec<Value>,
}

impl Run {
    fn open(level: &Level, combat: bool) -> Result<Self, String> {
        let body = &level.scene["body"];
        let objects = body["objects"].as_array().ok_or(INVALID)?;
        let mut height = None;
        for obj in objects {
            if obj["kind"] == "character" && obj["id"] == level.rules["playerObjectId"] {
                height = Some(obj["character"]["height"].as_f64().ok_or(INVALID)? as f32 * 0.89);
            } else if obj["kind"] != "static" || obj["collider"]["shape"] != "box" {
                return Err("FPS_PROFILE_UNSUPPORTED".into());
            }
        }
        let targets: BTreeSet<_> = level.rules["targetObjectIds"]
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|s| s.as_str().map(str::to_owned).ok_or(INVALID))
            .collect::<Result<_, _>>()?;
        let mut scene = scene::build(Some(&level.scene), None);
        if !scene.diagnostics.is_empty()
            || !(2..=12).contains(&targets.len())
            || !targets.iter().all(|id| {
                scene
                    .objects
                    .iter()
                    .any(|obj| obj.id == *id && obj.kind == "static")
            })
        {
            return Err(INVALID.into());
        }
        // 按 UUID 排序，等距三角形由先遇到的对象确定。人物自身不参加视线命中。
        scene.objects.retain(|o| o.kind != "character");
        scene.objects.sort_by(|a, b| a.id.cmp(&b.id));
        for o in &mut scene.objects {
            let extent =
                objects.iter().find(|v| v["id"] == o.id).ok_or(INVALID)?["collider"]["size"]
                    .as_array()
                    .ok_or(INVALID)?;
            let (x, y, z) = (
                extent[0].as_f64().ok_or(INVALID)?,
                extent[1].as_f64().ok_or(INVALID)?,
                extent[2].as_f64().ok_or(INVALID)?,
            );
            o.color = if targets.contains(&o.id) {
                [1., 0.25, 0.10]
            } else if y < 0.3 {
                [0.27, 0.36, 0.45]
            } else if x > 6. {
                [0.32, 0.47, 0.58]
            } else if z > 6. {
                [0.20, 0.38, 0.49]
            } else {
                [0.88, 0.61, 0.22]
            };
        }
        let key = u64::from_str_radix(level.snapshot.get(7..23).ok_or(INVALID)?, 16)
            .map_err(|_| INVALID)?;
        let mut position = [0.; 3];
        // 敌人移动时原靶点不能留下未显示的固定碰撞体。
        let mut physics_body = body.clone();
        if combat {
            physics_body["objects"]
                .as_array_mut()
                .ok_or(INVALID)?
                .retain(|o| !targets.contains(o["id"].as_str().unwrap_or("")));
        }
        let bytes = serde_json::to_vec(&physics_body).map_err(|_| INVALID)?;
        // C++ 复制并规范化快照。传入的切片和三浮点输出仅在同步调用期间借用。
        let ptr = unsafe { gg_fps_open(bytes.as_ptr(), bytes.len(), position.as_mut_ptr()) };
        let physics = Physics(std::ptr::NonNull::new(ptr).ok_or("FPS_PHYSICS_OPEN")?);
        let battle = if combat {
            Some(combat::Battle::open(&mut scene, &targets, position)?)
        } else {
            None
        };
        let key = key ^ if combat { u64::MAX } else { 0 };
        let parts = emitter(&mut scene);
        Ok(Self {
            battle,
            heavy: false,
            next_fire: 0,
            parts,
            scene,
            targets,
            hits: BTreeSet::new(),
            physics,
            position,
            eye_height: height.ok_or(INVALID)?,
            yaw: level.rules["yawCdeg"].as_i64().ok_or(INVALID)? as i32,
            pitch: 0,
            last: Instant::now(),
            clock: clock::Clock::default(),
            pause_epoch: crate::android_entry::pause_epoch(),
            tick: 0,
            controls: Input::default(),
            flash: 0,
            hit_flash: 0,
            shots: 0,
            events: vec![],
            name: body["name"].as_str().unwrap_or_default().into(),
            key,
        })
    }

    fn camera(&self) -> ([f32; 3], [f32; 3]) {
        let (s, c) = (self.yaw as f32 * 0.01).to_radians().sin_cos();
        let (sp, cp) = (self.pitch as f32 * 0.01).to_radians().sin_cos();
        (
            math::add(self.position, [0., self.eye_height, 0.]),
            [s * cp, sp, -c * cp],
        )
    }
    fn event(&mut self, name: &str, object: Option<&str>) {
        // 保留当前运行代的有限事件尾部，不外发玩家操作或作者数据。
        let seq = self.events.len() + 1;
        self.events
            .push(json!({"tick":self.tick,"eventSeq":seq,"type":name,"objectId":object}));
    }
    fn dead(&self) -> bool {
        self.battle.as_ref().is_some_and(|b| b.hp == 0)
    }
    fn completed(&self) -> bool {
        self.hits.len() == self.targets.len()
    }
    fn step(&mut self, rect: Rect) -> Result<(), String> {
        if self.completed() || self.dead() {
            return Ok(());
        }
        let delta = std::mem::take(&mut self.controls.look_delta);
        self.yaw += (delta.x * 13.).round() as i32;
        self.pitch -= (delta.y * 13.).round() as i32;
        if let Some(p) = self.controls.tap.take() {
            let aim = (p - rect.center()) * ((FOV * 0.5).tan() * 2. / rect.height());
            let (_, dir) = self.camera();
            let (s, c) = (self.yaw as f32 * 0.01).to_radians().sin_cos();
            let up = math::cross([c, 0., s], dir);
            let d = math::add(
                dir,
                math::add(math::scale([c, 0., s], aim.x), math::scale(up, -aim.y)),
            );
            self.yaw = (d[0].atan2(-d[2]).to_degrees() * 100.).round() as i32;
            self.pitch = (d[1].atan2(d[0].hypot(d[2])).to_degrees() * 100.).round() as i32;
        }
        self.yaw = (self.yaw + 18000).rem_euclid(36000) - 18000;
        self.pitch = self.pitch.clamp(-8900, 8900);
        let motion = self.controls.motion;
        let (s, c) = (self.yaw as f32 * 0.01).to_radians().sin_cos();
        let (mut x, mut z) = (motion.x * c - motion.y * s, motion.x * s + motion.y * c);
        let mag = x.hypot(z);
        if mag > 0.99999 {
            x *= 0.99999 / mag;
            z *= 0.99999 / mag
        }
        let mut candidate = self.position;
        if unsafe { gg_fps_step(self.physics.0.as_ptr(), x, z, candidate.as_mut_ptr()) } != 1 {
            return Err("FPS_STEP_FAILED".into());
        }
        self.position = candidate;
        self.tick += 1;
        if (std::mem::take(&mut self.controls.fire) || self.controls.hold.is_some())
            && self.tick >= self.next_fire
        {
            self.next_fire = self.tick + if self.heavy { 46 } else { 8 };
            self.shots += 1;
            self.flash = self.tick + 5;
            self.event("shot.fired", None);
            let (eye, dir) = self.camera();
            let ray = Ray::between(eye, math::add(eye, dir)).ok_or(INVALID)?;
            match pick::pick(&self.scene, &ray) {
                pick::PickOutcome::Limit => return Err("VIEWPORT_PICK_LIMIT".into()),
                pick::PickOutcome::Hit(hit)
                    if self.targets.contains(&hit.object_id)
                        && !self.hits.contains(&hit.object_id) =>
                {
                    self.hit_flash = self.tick + 14;
                    let killed = if let Some(b) = self.battle.as_mut() {
                        b.damage(&hit.object_id, if self.heavy { 100 } else { 40 }, self.tick)
                    } else {
                        true
                    };
                    if killed {
                        self.hits.insert(hit.object_id.clone());
                        self.event(
                            if self.battle.is_some() {
                                "enemy.down"
                            } else {
                                "target.hit"
                            },
                            Some(&hit.object_id),
                        );
                        if self.battle.is_none() {
                            for o in &mut self.scene.objects {
                                if o.id == hit.object_id {
                                    o.color = [0.10, 0.90, 0.67];
                                }
                            }
                        }
                        if self.completed() {
                            self.event("run.completed", None);
                        }
                    } else {
                        self.event("enemy.hit", Some(&hit.object_id));
                    }
                }
                _ => {}
            }
        }
        let eye = self.camera().0;
        let tick = self.tick;
        if let Some(b) = self.battle.as_mut() {
            if self.hits.len() == self.targets.len() {
                b.animate(&mut self.scene, eye, tick + 22);
            } else if b.step(&mut self.scene, eye, tick) > 0 {
                let died = b.hp == 0;
                self.event("player.hit", None);
                if died {
                    self.event("player.down", None);
                }
            }
        }
        Ok(())
    }

    fn frame(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        state: &RenderState,
        viewport: &mut Viewport,
        i: usize,
        editor: bool,
    ) -> Result<Command, String> {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        let center = rect.center();
        let stick = rect.left_bottom() + Vec2::new(93., -82.);
        let fire = rect.right_bottom() + Vec2::new(-93., -82.);
        let exit = Rect::from_min_size(rect.left_top() + Vec2::new(20., 14.), Vec2::splat(44.));
        let mode = Rect::from_min_size(exit.right_top() + Vec2::new(8., 0.), Vec2::new(111., 44.));
        let export = Rect::from_min_size(mode.right_top() + Vec2::new(8., 0.), Vec2::new(59., 44.));
        let gun = Rect::from_center_size(fire - Vec2::new(0., 76.), Vec2::new(112., 44.));
        let restart = Rect::from_center_size(center + Vec2::new(0., 40.), Vec2::new(236., 45.));
        let score = Rect::from_min_size(
            rect.right_top() + Vec2::new(-200., 14.),
            Vec2::new(180., 44.),
        );
        let terminal = self.completed() || self.dead() || self.tick >= 3600;
        let (focus, events) = ui.input(|s| (s.focused, s.raw.events.clone()));
        let epoch = crate::android_entry::pause_epoch();
        let interrupted = epoch != self.pause_epoch;
        self.pause_epoch = epoch;
        if interrupted || !focus {
            self.clock.pause();
        }
        if self.clock.paused() || dt > 0.35 {
            self.controls = Input::default();
        }
        // 生命周期跳变的这一帧忽略整批旧触点，防止切回应用的触摸被当作继续或开火。
        if focus && !interrupted {
            use egui::TouchPhase::*;
            for ev in events {
                if let egui::Event::Touch { id, phase, pos, .. } = ev {
                    match phase {
                        Start if exit.contains(pos) => return Ok(Command::Exit),
                        Start if !terminal && self.clock.paused() && restart.contains(pos) => {
                            self.clock.resume();
                            ui.ctx().request_repaint();
                            break;
                        }
                        _ if !terminal && self.clock.paused() => {}
                        Start if mode.contains(pos) => return Ok(Command::Switch),
                        Start if editor && export.contains(pos) => return Ok(Command::Export),
                        Start if terminal && restart.contains(pos) => return Ok(Command::Restart),
                        _ if terminal => {}
                        Start if score.contains(pos) => {
                            self.clock.pause();
                            self.controls = Input::default();
                            break;
                        }
                        Start if gun.contains(pos) => {
                            self.heavy = !self.heavy;
                            self.event("weapon.changed", None);
                        }
                        Start if pos.distance(fire) < 47. => {
                            self.controls.fire = true;
                            self.controls.hold = Some(id);
                        }
                        Start if pos.distance(stick) < 65. => {
                            self.controls.stick = Some((id, stick));
                            self.controls.motion = (pos - stick) / 43.;
                        }
                        Start => self.controls.look = Some((id, pos, pos)),
                        Move if self.controls.stick.is_some_and(|s| s.0 == id) => {
                            self.controls.motion = (pos - stick) / 43.
                        }
                        Move => {
                            if let Some((tid, origin, last)) = &mut self.controls.look
                                && id == *tid
                                && pos.distance(*origin) > 3.
                            {
                                self.controls.look_delta += pos - *last;
                                *last = pos;
                            }
                        }
                        End | Cancel => {
                            if self.controls.hold == Some(id) {
                                self.controls.hold = None;
                                if phase == Cancel {
                                    self.controls.fire = false
                                }
                            }
                            if self.controls.stick.is_some_and(|s| s.0 == id) {
                                self.controls.stick = None;
                                self.controls.motion = Vec2::ZERO
                            }
                            if let Some((tid, origin, _)) = self.controls.look
                                && tid == id
                            {
                                if phase == End && pos.distance(origin) <= 3. {
                                    self.controls.tap = Some(pos);
                                }
                                self.controls.look = None;
                            }
                        }
                    }
                }
            }
        }
        // 继续点击只解除暂停。结算与最后一个固定步在同一帧显示，结算后永不推进。
        for _ in 0..self.clock.advance(dt, focus, terminal) {
            if self.tick >= 3600 || self.completed() || self.dead() {
                break;
            }
            self.step(rect)?;
        }
        let frozen = self.completed() || self.dead() || self.tick >= 3600;
        let paused = !frozen && self.clock.paused();
        let (eye, dir) = self.camera();
        let view = Mat4::look_at(eye, math::add(eye, dir), [0., 1., 0.]).ok_or(INVALID)?;
        let projection = Mat4::perspective(FOV, rect.aspect_ratio(), 0.05, 160.).ok_or(INVALID)?;
        let vp = projection * view;
        let recoil = self.flash.saturating_sub(self.tick) as f32 / 5.;
        let mount = view.inverse().ok_or(INVALID)?
            * Mat4::translation([0.088, -0.102 + recoil * 0.006, -0.208 + recoil * 0.014]);
        let first = self.scene.objects.len() - self.parts.len();
        for (object, local) in self.scene.objects[first..].iter_mut().zip(&self.parts) {
            object.world = mount
                * Mat4::scaling(if self.heavy {
                    [1.24, 1.12, 1.48]
                } else {
                    [1.; 3]
                })
                * *local;
        }
        self.scene.objects[first + 4].color = if self.heavy {
            [0.92, 0.37, 0.14]
        } else {
            [0.79, 0.87, 0.90]
        };
        let physical = (rect.size() * ui.ctx().pixels_per_point()).round();
        viewport
            .ensure_target(state, [physical.x as u32, physical.y as u32])
            .ok_or("VIEWPORT_DEVICE_UNAVAILABLE")?;
        let gpu = viewport.gpu.as_mut().ok_or(INVALID)?;
        let (_, limited) = gpu.render(
            &state.device,
            &state.queue,
            &self.scene,
            &[],
            &[],
            &[],
            2.,
            &vp,
            eye,
            self.key,
            false,
        );
        if limited {
            return Err("FPS_RENDER_LIMIT".into());
        }
        let painter = ui.painter();
        let white = Color32::WHITE;
        let panel = Color32::from_black_alpha(162);
        let glow = Color32::from_rgb(94, 246, 220);
        let orange = Color32::from_rgb(255, 116, 65);
        painter.image(
            gpu.texture_id().ok_or(INVALID)?,
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
            white,
        );
        let label = |p: Pos2, align: Align2, s: &str, size: f32, c| {
            painter.text(p, align, s, FontId::proportional(size), c);
        };
        // 靶环只在同一相机射线可见时绘制，不穿过墙或掩体。
        let mut seen = BTreeSet::new();
        for o in &self.scene.objects {
            if !self.targets.contains(&o.id)
                || !seen.insert(&o.id)
                || self.battle.as_ref().and_then(|b| b.health(&o.id)) == Some(0)
            {
                continue;
            }
            let at = o.world.transform_point([0.; 3]);
            if math::dot(math::sub(at, eye), dir) <= 0. {
                continue;
            }
            let Some(ndc) = math::project(&vp, at) else {
                continue;
            };
            let Some(ray) = Ray::between(eye, at) else {
                continue;
            };
            if !matches!(pick::pick(&self.scene,&ray),pick::PickOutcome::Hit(hit) if hit.object_id==o.id)
            {
                continue;
            }
            let pos =
                center + Vec2::new(ndc[0] * rect.width() * 0.5, -ndc[1] * rect.height() * 0.5);
            if let Some(hp) = self.battle.as_ref().and_then(|b| b.health(&o.id)) {
                let hp_bar = Rect::from_center_size(
                    pos - Vec2::new(
                        0.,
                        (rect.height() * 0.91 / math::length(math::sub(at, eye))).max(18.),
                    ),
                    Vec2::new(34., 4.),
                );
                painter.rect_filled(hp_bar, 2., panel);
                painter.rect_filled(
                    Rect::from_min_size(
                        hp_bar.min,
                        Vec2::new(hp_bar.width() * hp as f32 / 100., 4.),
                    ),
                    2.,
                    orange,
                );
                continue;
            }
            let color = if self.hits.contains(&o.id) {
                glow
            } else {
                orange
            };
            painter.circle_stroke(pos, 13., Stroke::new(1.4, color));
            painter.circle_filled(pos, 2., color);
        }
        painter.rect_filled(exit, 12., panel);
        label(exit.center(), Align2::CENTER_CENTER, "×", 27., white);
        let combat = self.battle.is_some();
        let mode_text = if combat {
            [
                "Training",
                "切回训练",
                "切回訓練",
                "練習へ",
                "훈련으로",
                "Práctica",
                "Exercice",
            ][i]
        } else {
            [
                "Battle",
                "进入战斗",
                "進入戰鬥",
                "戦闘へ",
                "전투 시작",
                "Combate",
                "Combat",
            ][i]
        };
        let button = |r: Rect, t: &str, c| {
            painter.rect_filled(r, 10., panel);
            label(r.center(), Align2::CENTER_CENTER, t, 14., c);
        };
        button(mode, mode_text, glow);
        if editor {
            button(export, "APK", white);
        }
        let weapon = if self.heavy {
            [
                "Railgun",
                "轨道炮",
                "軌道炮",
                "レールガン",
                "레일건",
                "Cañón",
                "Canon",
            ][i]
        } else {
            [
                "Pulse",
                "脉冲步枪",
                "脈衝步槍",
                "パルス",
                "펄스",
                "Pulso",
                "Impulsion",
            ][i]
        };
        button(gun, weapon, if self.heavy { orange } else { glow });
        if let Some(b) = &self.battle {
            let hp =
                Rect::from_min_size(rect.left_top() + Vec2::new(20., 65.), Vec2::new(163., 26.));
            painter.rect_filled(hp, 8., panel);
            label(
                hp.left_center() + Vec2::new(9., 0.),
                Align2::LEFT_CENTER,
                &format!("HP {}", b.hp),
                12.,
                white,
            );
            let bar =
                Rect::from_min_size(hp.left_center() + Vec2::new(63., -3.), Vec2::new(88., 6.));
            painter.rect_filled(bar, 3., Color32::from_gray(75));
            painter.rect_filled(
                Rect::from_min_size(bar.min, Vec2::new(bar.width() * b.hp as f32 / 100., 6.)),
                3.,
                if b.hp <= 30 { orange } else { glow },
            );
            if b.damage_until > self.tick && !self.dead() {
                painter.rect_stroke(rect, 0., Stroke::new(5., orange), egui::StrokeKind::Inside);
            }
        }
        if rect.width() > 742. {
            label(
                rect.center_top() + Vec2::new(6., 36.),
                Align2::CENTER_CENTER,
                &self.name.chars().take(12).collect::<String>(),
                15.,
                white,
            );
        }
        painter.rect_filled(score, 10., panel);
        if !frozen {
            for x in [16., 22.] {
                painter.rect_filled(
                    Rect::from_center_size(
                        score.right_center() - Vec2::new(x, 0.),
                        Vec2::new(3., 14.),
                    ),
                    1.,
                    white,
                );
            }
        }
        label(
            score.left_center() + Vec2::new(14., 0.),
            Align2::LEFT_CENTER,
            &format!("{:02} / {:02}", self.hits.len(), self.targets.len()),
            17.,
            glow,
        );
        label(
            score.right_center() - Vec2::new(39., 0.),
            Align2::RIGHT_CENTER,
            &format!("{:02} s", 60 - self.tick / 60),
            15.,
            white,
        );
        for p in [stick, fire] {
            painter.circle_filled(p, 42., Color32::from_black_alpha(98));
            painter.circle_stroke(p, 42., Stroke::new(1.2, Color32::from_white_alpha(178)));
        }
        let offset =
            self.controls.motion.normalized() * self.controls.motion.length().min(1.) * 26.;
        painter.circle_filled(stick + offset, 18., Color32::from_white_alpha(170));
        painter.circle_filled(
            fire,
            32.,
            if !frozen && self.tick < self.flash {
                white
            } else {
                orange
            },
        );
        painter.circle_stroke(fire, 14., Stroke::new(2., white));
        for axis in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
            painter.line_segment(
                [fire + axis * 10., fire + axis * 21.],
                Stroke::new(2., white),
            );
            let gap = if self.tick < self.flash { 10. } else { 5. };
            painter.line_segment(
                [center + axis * gap, center + axis * (gap + 8.)],
                Stroke::new(
                    2.,
                    if self.tick < self.hit_flash {
                        glow
                    } else {
                        white
                    },
                ),
            );
        }
        painter.circle_filled(center, 1.8, white);
        let guide = [
            "Tap to aim   ·   Drag to look   ·   Fire on the right",
            "点按瞄准   ·   滑动转向   ·   右键开火",
            "點按瞄準   ·   滑動轉向   ·   右鍵開火",
            "タップで照準  ·  スワイプで視点移動  ·  右で射撃",
            "탭 조준  ·  드래그 회전  ·  오른쪽 발사",
            "Toca para apuntar  ·  Arrastra para girar  ·  Dispara a la derecha",
            "Touchez pour viser  ·  Glissez pour tourner  ·  Tirez à droite",
        ][i];
        let tip = rect.center_bottom() - Vec2::new(0., 28.);
        let caption = if self.shots == 0 {
            guide.to_owned()
        } else {
            format!(
                "× {}      /      {:.1} m  ·  {:.1} m",
                self.shots, self.position[0], self.position[2]
            )
        };
        let text = painter.layout_no_wrap(caption, FontId::proportional(12.), white);
        painter.rect_filled(
            Rect::from_center_size(tip, text.size() + Vec2::new(24., 14.)),
            10.,
            panel,
        );
        painter.galley(tip - text.size() * 0.5, text, white);
        if paused || frozen {
            if paused {
                painter.rect_filled(rect, 0., Color32::from_black_alpha(85));
            }
            painter.rect_filled(
                Rect::from_center_size(center, Vec2::new(320., 155.)),
                17.,
                Color32::from_black_alpha(225),
            );
            let status = if paused {
                crate::map_copy::Copy::for_player(i).t("evidence.paused.banner.1")
            } else if self.dead() {
                [
                    "Defeated",
                    "战斗失败",
                    "戰鬥失敗",
                    "敗北",
                    "패배",
                    "Derrota",
                    "Défaite",
                ][i]
            } else if self.completed() && combat {
                [
                    "Victory",
                    "战斗胜利",
                    "戰鬥勝利",
                    "勝利",
                    "승리",
                    "Victoria",
                    "Victoire",
                ][i]
            } else if self.completed() {
                [
                    "Range clear",
                    "训练完成",
                    "訓練完成",
                    "クリア",
                    "훈련 완료",
                    "Completado",
                    "Exercice terminé",
                ][i]
            } else {
                [
                    "Time up",
                    "时间到",
                    "時間到",
                    "時間切れ",
                    "시간 종료",
                    "Tiempo agotado",
                    "Temps écoulé",
                ][i]
            };
            label(
                center - Vec2::new(0., 43.),
                Align2::CENTER_CENTER,
                status,
                23.,
                glow,
            );
            label(
                center - Vec2::new(0., 10.),
                Align2::CENTER_CENTER,
                &format!(
                    "{} / {}      ·      × {}      ·      {:.1} s",
                    self.hits.len(),
                    self.targets.len(),
                    self.shots,
                    self.tick as f64 / 60.
                ),
                15.,
                white,
            );
            painter.rect_filled(restart, 10., glow);
            label(
                restart.center(),
                Align2::CENTER_CENTER,
                if paused {
                    crate::map_copy::Copy::for_player(i).t("evidence.paused.action.1")
                } else {
                    [
                        "Restart",
                        "重新开始",
                        "重新開始",
                        "再開",
                        "재시작",
                        "Reiniciar",
                        "Recommencer",
                    ][i]
                },
                16.,
                Color32::BLACK,
            );
        }
        Ok(Command::None)
    }
}

// 只用于第一人称表现的低多边形发射器。相机空间构造，不进作者文档、物理世界或命中列表。
fn emitter(scene: &mut scene::Scene) -> Vec<Mat4> {
    let graphite = [0.12, 0.18, 0.23];
    let shell = [0.79, 0.87, 0.90];
    let amber = [1., 0.5, 0.10];
    let teal = [0.15, 1., 0.88];
    let mut transforms = vec![];
    let mut part = |p: [f32; 3], size: [f32; 3], color: [f32; 3]| {
        transforms.push(Mat4::translation(p));
        scene.objects.push(scene::DrawObject {
            id: String::new(),
            name: String::new(),
            kind: "view".into(),
            pickable: false,
            color,
            world: Mat4::IDENTITY,
            shape: scene::Shape::Solid {
                mesh: super::mesh::Mesh::box_mesh(size),
            },
        });
    };
    part([0., 0., 0.], [0.056, 0.047, 0.16], graphite);
    part([0., 0.003, -0.089], [0.031, 0.031, 0.069], shell);
    part([0., 0.003, -0.122], [0.037, 0.037, 0.019], graphite);
    part([0., 0.003, -0.108], [0.035, 0.035, 0.006], amber);
    part([0., 0.020, -0.008], [0.052, 0.013, 0.105], shell);
    part([0., 0.028, -0.018], [0.016, 0.005, 0.084], graphite);
    part([0., 0.031, -0.017], [0.004, 0.002, 0.062], teal);
    for side in [-1., 1.] {
        part([0.029 * side, 0.001, 0.013], [0.009, 0.034, 0.083], shell);
        part([0.029 * side, 0.001, -0.040], [0.009, 0.037, 0.019], amber);
        part(
            [0.016 * side, 0.035, 0.015],
            [0.005, 0.022, 0.012],
            graphite,
        );
        part([0.016 * side, 0.041, 0.022], [0.003, 0.005, 0.002], teal);
    }
    part([0., 0.046, 0.015], [0.037, 0.005, 0.012], graphite);
    part([0., 0.022, 0.057], [0.046, 0.010, 0.016], amber);
    part([0., 0.005, 0.081], [0.037, 0.008, 0.002], teal);
    for idx in 0..4 {
        part(
            [-0.034, 0.004, idx as f32 * 0.011 - 0.018],
            [0.002, 0.010, 0.006],
            graphite,
        );
    }
    transforms
}
