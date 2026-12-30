//! 安卓原生靶场预览。正式读取使用固定快照，隔离的工作流试玩只接受 Core 已验证提案。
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

mod ak47;
mod blast_fx;
mod cadence;
mod capsule;
mod flight;
mod frags;
mod gun_audio;
mod mp5;
mod recoil;
mod shooting;
mod trails;
use recoil::Gun;
pub(super) mod clock;
mod combat;
mod decal;
mod district;
mod feedback;
mod impacts;
mod objective_hud;
pub(super) mod package;
mod sentinel;
pub(super) use sentinel::{preview_body, preview_motion};
mod sparks;
mod tactics;
mod weapon;
pub(crate) use package::standalone;
const PROFILE: &str = "gg-native-scene3d-fps-dev-1";
const INVALID: &str = "FPS_PREVIEW_INVALID";
const FOV: f32 = 1.05;
#[used]
static JOLT_NOTICE: &str = include_str!("../../android/fps/Jolt.LICENSE");

// 在工作线程上先验证身体、动作与内存预算。预览只能从固定快照重取同一批资源。
pub(crate) fn validate_actor(host:&mut CoreHost,project:&str,rules:&Value)->Result<(),String>{
    sentinel::Actor::load(host,project,None,rules)?.ok_or("FPS_ACTOR_INVALID")?;
    Ok(())
}
// 复用正式的物理与战斗循环，但不授予草稿发布身份。角色仍由受管资产目录核验。
pub(crate) fn trial(host:&mut CoreHost, project:&str, review:&crate::range_adoption::Review)->Result<Level,String>{
    use sha2::{Digest,Sha256};
    let (body,rules)=&review.trial;
    let actor=sentinel::Actor::load(host,project,None,rules)?;
    Ok(Level{
        actor, source:Source::Draft, consumer:String::new(),
        snapshot:format!("sha256:{:x}", Sha256::digest(review.validated.as_bytes())),
        scene:json!({"documentId":review.scene,"kind":"scene3d","schemaVersion":1,"body":body}),
        rules:rules.clone()
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Source { Draft, Committed, Standalone }
pub(crate) struct Level {
    source: Source,
    actor: Option<std::sync::Arc<sentinel::Actor>>,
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
            // 场景固定为第一版；规则文档可为旧版或带战斗参数的第二版，版本须与工程文档列表一致。
            let version = if doc["kind"] == "scene3d.fps_rules" {
                doc["schemaVersion"]
                    .as_i64()
                    .filter(|v| matches!(v, 1 | 2 | 3 | 4 | 5))
            } else {
                doc["schemaVersion"].as_i64().filter(|v| *v == 1)
            };
            if body["contentHash"] != doc["contentHash"]
                || body["kind"] != doc["kind"]
                || version.is_none()
                || body["schemaVersion"].as_i64() != version
            {
                return Err(INVALID.into());
            }
            Ok(body)
        };
        let scene = read(scene)?;
        let rules_doc = read(rules)?;
        let rules = rules_doc["body"].clone();
        let goal = if rules_doc["schemaVersion"] == 3 {
            "defuse"
        } else {
            "hit_all_targets"
        };
        if rules["sceneDocumentId"] != scene["documentId"] || rules["goal"] != goal {
            return Err(INVALID.into());
        }
        let actor=sentinel::Actor::load(host,id.ok_or(INVALID)?,Some(lock["snapshotId"].as_str().ok_or(INVALID)?),&rules)?;
        Ok(Level {
            actor,
            source: Source::Committed, consumer: consumer.clone(),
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
    // 必须实际完成本次草稿的帧提交后才允许用户采用。
    pub(crate) trial_id:Option<uuid::Uuid>,
    pub(crate) played:Option<uuid::Uuid>,
}

impl Player {
    pub fn wait(&mut self, receiver: mpsc::Receiver<Result<Level, String>>) {
        self.trial_id=None;
        self.played=None;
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
            if !level.consumer.is_empty(){self.release = Some(level.consumer);}
            self.trial_id=None;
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
            self.played=None;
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
                let ready = self
                    .ready_surface
                    .get_or_insert_with(|| (rect, epoch, Instant::now()));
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
            if level.rules.get("combat").is_some() {
                self.combat = starts_in_combat(level);
            }
            self.run = Some(Run::open(level, self.combat)?)
        }
        let allow_export=!self.game_only && level.source==Source::Committed && !level.consumer.is_empty();
        if allow_export && self.export.show(ui, level, self.combat, locale)? {
            if let Some(run) = self.run.as_mut() {
                run.last = Instant::now();
                run.controls = Input::default();
                run.clock.pause();
                run.ambience.stop();
                run.audio.active(false);
            }
            return Ok(());
        }
        let run = self.run.as_mut().ok_or(INVALID)?;
        let command=run.frame(
            ui,
            rect,
            state.ok_or("VIEWPORT_DEVICE_UNAVAILABLE")?,
            viewport,
            locale,
            allow_export,
        )?;
        if matches!(command,Command::None) && level.source==Source::Draft && run.tick>0 {
            self.played=self.trial_id;
        }
        match command {
            Command::Exit => self.close(),
            Command::Restart => {
                // 新回合重建全部物理、弹道和敌方状态，只带入已结算的双方比分。
                let score = run
                    .objective()
                    .filter(|m| !m.finished())
                    .map(|m| m.score)
                    .unwrap_or_default();
                self.run = Some(Run::open_round(level, self.combat, score)?);
                ui.ctx().request_repaint();
            }
            Command::Switch => {
                ui.ctx().request_repaint();
                self.combat = !self.combat;
                self.run = Some(Run::open(level, self.combat)?);
            }
            Command::Export if allow_export => self.export.confirm(),
            Command::Export => return Err(INVALID.into()),
            Command::None => {}
        }
        Ok(())
    }
}

pub(super) mod input;
use input::{Input, Role};

// 第二版规则的战斗配置：开局武器、后坐力档位和敌人外观。枚举已由 Core 校验，兜底取旧规则配置。
#[derive(Clone, Copy)]
struct Loadout {
    gun: Gun,
    kick: f32,
    outfit: sentinel::Outfit,
}
impl Loadout {
    fn read(rules: &Value) -> Self {
        let combat = &rules["combat"];
        Self {
            gun: match combat["weapon"].as_str() {
                Some("mp5") => Gun::Mp5,
                Some("ak47") => Gun::Ak47,
                Some("rail") => Gun::Rail,
                _ => Gun::Pulse,
            },
            kick: match combat["recoil"].as_str() {
                Some("strong") => 1.35,
                Some("light") => 0.7,
                _ => 1.,
            },
            outfit: sentinel::Outfit::read(&combat["enemy"]),
        }
    }
}
// 只有第二版规则写明开局模式；旧规则与独立游戏壳保留调用方选择的模式。
fn starts_in_combat(level: &Level) -> bool {
    level.rules["combat"]["mode"] == "combat"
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
    gun: Gun,
    kick: recoil::Recoil,
    rounds: flight::Volley,
    reserve: Vec<scene::DrawObject>,
    ak_model: Vec<scene::DrawObject>,
    audio: gun_audio::GunAudio,
    shot_audio: bool,
    frags: frags::Frags,
    cadence: cadence::Cadence,
    impacts: impacts::Impacts,
    effects: super::effects::Batch,
    weapon: weapon::Weapon,
    bounds: pick::BoundsCache,
    step_m: f32,
    finish_time: f64,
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
    ambience: crate::weather_sound::Ambience,
    clock: clock::Clock,
    pause_epoch: u64,
    input_rect: Option<Rect>,
    controls: Input,
    hit_flash: u64,
    name: String,
    key: u64,
    shots: u64,
    events: Vec<Value>,
}

impl Run {
    fn open(level: &Level, combat: bool) -> Result<Self, String> {
        Self::open_round(level, combat, Default::default())
    }
    fn open_round(
        level: &Level,
        combat: bool,
        score: combat::mission::Score,
    ) -> Result<Self, String> {
        let ops = level.rules["goal"] == "defuse";
        if ops && !combat {
            return Err(INVALID.into());
        }
        let body = &level.scene["body"];
        let objects = body["objects"].as_array().ok_or(INVALID)?;
        let mut player_size = None;
        for obj in objects {
            if obj["kind"] == "character" && obj["id"] == level.rules["playerObjectId"] {
                player_size = Some([
                    obj["character"]["radius"].as_f64().ok_or(INVALID)? as f32,
                    obj["character"]["height"].as_f64().ok_or(INVALID)? as f32,
                ]);
            } else if obj["kind"] != "static" || obj["collider"]["shape"] != "box" {
                return Err("FPS_PROFILE_UNSUPPORTED".into());
            }
        }
        let player_size = player_size.ok_or(INVALID)?;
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
            let (x, z) = (
                extent[0].as_f64().ok_or(INVALID)?,
                extent[2].as_f64().ok_or(INVALID)?,
            );
            let floor = combat::is_floor(&combat::bounds(o)?);
            // 区分靶场表面、围墙、掩体与发光靶件，避免按 RGB 值反推材质。
            o.kind = if targets.contains(&o.id) {
                "range-target"
            } else if floor {
                "range-floor"
            } else if x > 6. || z > 6. {
                "range-wall"
            } else {
                "range-cover"
            }
            .into();
            o.color = if targets.contains(&o.id) {
                [1., 0.25, 0.10]
            } else if floor {
                [0.27, 0.36, 0.45]
            } else if x > 6. {
                [0.32, 0.47, 0.58]
            } else if z > 6. {
                [0.20, 0.38, 0.49]
            } else {
                [0.88, 0.61, 0.22]
            };
        }
        if ops {
            district::style(
                &mut scene,
                level.rules["objective"]["theme"].as_str().ok_or(INVALID)?,
            );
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
        // 对话规则决定开局武器、后坐力档位与敌人外观；旧规则保持原配置。
        let loadout = Loadout::read(&level.rules);
        let mut battle = if combat {
            Some(combat::Battle::open(
                &mut scene,
                &targets,
                position,
                player_size,
                loadout.outfit,
            )?)
        } else {
            None
        };
        if let (Some(b),Some(a))=(&mut battle,&level.actor){
            b.cast(&mut scene,a.clone());
        }
        // 运行身份同时区分模式、开局武器和后坐力档位，旧规则的值保持不变。
        let key = (key ^ if combat { u64::MAX } else { 0 })
            ^ (loadout.gun as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ u64::from(loadout.kick.to_bits() & 0xFFFF);
        if ops {
            battle.as_mut().ok_or(INVALID)?.configure(
                &mut scene,
                &level.rules["objective"],
                score,
            )?;
        }
        let cfg = &level.rules["combat"];
        let frags = frags::Frags::setup(&scene, combat && cfg["playerGrenades"] == true)?;
        let mut ak_model = if cfg["ak47"] == true {
            ak47::model()
        } else {
            vec![]
        };
        if let Some(b) = &mut battle
            && let Some(gear) = cfg["enemyWeapons"].as_array()
        {
            // 规则绑定原始目标顺序；运行时按 UUID 排序，不能把武器随排序移给别人。
            let ids = level.rules["targetObjectIds"].as_array().ok_or(INVALID)?;
            if ids.len() != gear.len() {
                return Err(INVALID.into());
            }
            let guns = targets
                .iter()
                .map(|id| {
                    let index = ids.iter().position(|v| v == id).ok_or(INVALID)?;
                    Ok(match gear[index].as_str() {
                        Some("mp5") => Gun::Mp5,
                        Some("ak47") => Gun::Ak47,
                        Some("rail") => Gun::Rail,
                        Some("pulse") => Gun::Pulse,
                        _ => return Err(INVALID),
                    })
                })
                .collect::<Result<Vec<_>, &str>>()?;
            b.enable_squad(cfg["squad"] == true);
            b.equip_squad(&mut scene, &guns, cfg["enemyGrenades"] == true);
            b.animate(&mut scene, position, 0);
        }
        let weapon = weapon::Weapon::spawn(&mut scene);
        if loadout.gun == Gun::Ak47 {
            if ak_model.is_empty() {
                return Err(INVALID.into());
            }
            let old = scene.objects.split_off(weapon.slot);
            scene.objects.append(&mut ak_model);
            ak_model = old;
        }
        let mut reserve = mp5::model();
        if loadout.gun == Gun::Mp5 {
            // 开局即持 MP5 时沿用切枪规则：只交换第一人称模型，可拾取几何与哨兵顺序不变。
            let active = scene.objects.split_off(weapon.slot);
            scene.objects.append(&mut reserve);
            reserve = active;
        }
        // 可拾取几何与哨兵顺序从此固定，切枪仅更换列表尾部的第一人称模型。
        let bounds = pick::BoundsCache::new(&scene);
        let step_m = (body["moveSpeed"].as_f64().ok_or(INVALID)? / 60.) as f32;
        Ok(Self {
            battle,
            gun: loadout.gun,
            kick: recoil::Recoil::scaled(loadout.kick),
            rounds: Default::default(),
            reserve,
            ak_model,
            audio: Default::default(),
            shot_audio: cfg["shotAudio"] == true,
            frags,
            cadence: Default::default(),
            impacts: Default::default(),
            effects: Default::default(),
            weapon,
            bounds,
            step_m,
            finish_time: 0.,
            scene,
            targets,
            hits: BTreeSet::new(),
            physics,
            position,
            eye_height: player_size[1] * combat::EYE_RATIO,
            yaw: level.rules["yawCdeg"].as_i64().ok_or(INVALID)? as i32,
            pitch: 0,
            last: Instant::now(),
            ambience: Default::default(),
            clock: clock::Clock::default(),
            pause_epoch: crate::android_entry::pause_epoch(),
            input_rect: None,
            tick: 0,
            controls: Input::default(),
            hit_flash: 0,
            shots: 0,
            events: vec![],
            name: body["name"].as_str().unwrap_or_default().into(),
            key,
        })
    }

    fn camera(&self) -> ([f32; 3], [f32; 3]) {
        let [dx, dy] = self.kick.angles();
        let (s, c) = (self.yaw as f32 * 0.01 + dx).to_radians().sin_cos();
        let (sp, cp) = (self.pitch as f32 * 0.01 + dy)
            .clamp(-89., 89.)
            .to_radians()
            .sin_cos();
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
        self.objective()
            .map_or_else(|| self.hits.len() == self.targets.len(), |m| m.won())
    }
    fn step(&mut self, rect: Rect) -> Result<(), String> {
        if self.terminal() {
            return Ok(());
        }
        self.kick.advance();
        let delta = std::mem::take(&mut self.controls.look_delta);
        self.yaw += (delta.x * 13.).round() as i32;
        self.pitch -= (delta.y * 13.).round() as i32;
        if let Some(p) = self.controls.tap.take() {
            let aim = (p - rect.center()) * ((FOV * 0.5).tan() * 2. / rect.height());
            let (_, dir) = self.camera();
            let [dx, dy] = self.kick.angles();
            let (s, c) = (self.yaw as f32 * 0.01 + dx).to_radians().sin_cos();
            let up = math::cross([c, 0., s], dir);
            let d = math::add(
                dir,
                math::add(math::scale([c, 0., s], aim.x), math::scale(up, -aim.y)),
            );
            self.yaw = ((d[0].atan2(-d[2]).to_degrees() - dx) * 100.).round() as i32;
            self.pitch = ((d[1].atan2(d[0].hypot(d[2])).to_degrees() - dy) * 100.).round() as i32;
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
        if let Some(b) = &self.battle {
            [x, z] = b.player_motion(self.position, [x, z], self.step_m);
        }
        let mut candidate = self.position;
        if unsafe { gg_fps_step(self.physics.0.as_ptr(), x, z, candidate.as_mut_ptr()) } != 1 {
            return Err("FPS_STEP_FAILED".into());
        }
        self.position = candidate;
        self.tick += 1;
        self.advance_shots()
    }

    fn render_key(&self) -> u64 {
        self.key
            ^ if self.gun == Gun::Ak47 {
                0x951a_d349_ac3f_8e17
            } else if self.gun == Gun::Mp5 {
                0x5a37_9bf1_07de_42ac
            } else {
                0
            }
    }

    fn present_shots(
        &mut self,
        eye: [f32; 3],
        view: Mat4,
        visual_tick: u64,
    ) -> Result<f32, String> {
        self.frags.draw(&mut self.effects, eye, visual_tick);
        self.impacts
            .draw(&self.scene, eye, visual_tick, &mut self.effects);
        self.rounds.draw(&mut self.effects, eye, visual_tick);
        if let Some(b) = &self.battle {
            b.incoming.draw(&mut self.effects, eye, visual_tick);
            if let Some(palm) = b.held_grenade(&self.scene, self.tick) {
                blast_fx::grenade(&mut self.effects, eye, palm, [0.; 3], frags::FUSE);
            }
        }
        // 冷却随上一发实际武器，换枪不能带走上一把枪的枪口火光。
        let recoil = if self.cadence.fired_gun() == Some(self.gun) {
            self.cadence.flash(visual_tick)
        } else {
            0.
        };
        // 轨道炮的缓慢回正独立于五步枪口闪光，按同一实际出膛时刻采样。
        let settle = if self.gun == Gun::Rail && self.cadence.fired_gun() == Some(Gun::Rail) {
            let remaining = self.cadence.recovery(visual_tick);
            remaining * (1. - recoil)
        } else {
            0.
        };
        let hand = view.inverse().ok_or(INVALID)?
            * Mat4::translation([0., -0.008 * settle, 0.011 * settle]);
        let movement = self.controls.motion.length();
        if matches!(self.gun, Gun::Mp5 | Gun::Ak47) {
            let pose = if self.gun == Gun::Mp5 {
                mp5::pose
            } else {
                ak47::pose
            };
            pose(
                &mut self.scene,
                self.weapon.slot,
                hand,
                self.tick,
                recoil,
                movement,
            );
            if let Some((tip, power)) = self.scene.presentation.muzzle {
                mp5::flash(&mut self.effects, hand, tip, power, self.tick);
            }
        } else {
            self.weapon.pose(
                &mut self.scene,
                hand,
                self.gun == Gun::Rail,
                self.tick,
                recoil,
                movement,
            );
        }
        Ok(recoil)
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
        let ops = self.objective().is_some();
        let interact = Rect::from_center_size(fire - Vec2::new(140., 0.), Vec2::new(142., 50.));
        let frag_button = interact.translate(Vec2::new(0., -76.));
        let terminal = self.terminal();
        let (focus, events) = ui.input(|s| (s.focused, s.raw.events.clone()));
        let epoch = crate::android_entry::pause_epoch();
        let interrupted = epoch != self.pause_epoch;
        self.pause_epoch = epoch;
        if interrupted || !focus {
            self.clock.pause();
        }
        let resized = self.input_rect.replace(rect).is_some_and(|old| old != rect);
        // 暂停画面不持续重绘。等用户数秒后的首次「继续」是新按下，不是失效的旧局输入。
        let stale_play = !terminal && !self.clock.paused() && (!dt.is_finite() || dt > 0.35);
        let dropped = interrupted || !focus || resized || stale_play;
        if self.clock.paused() || dropped || terminal {
            self.controls = Input::default();
        }
        // 先对整批触点仲裁主动作，避免一指暂停的同时另一指换枪或发射。
        if !dropped {
            use egui::TouchPhase::Start;
            let paused = !terminal && self.clock.paused();
            let playing = !paused && !terminal;
            let pressed = |area: Rect| {
                events.iter().any(|ev| {
                    matches!(ev,
                egui::Event::Touch{phase:Start,pos,..} if area.contains(*pos))
                })
            };
            if pressed(exit) {
                return Ok(Command::Exit);
            }
            if playing && pressed(score) {
                self.clock.pause();
                self.controls = Input::default();
            } else if !ops && !paused && editor && pressed(export) {
                self.controls = Input::default();
                self.clock.pause();
                self.ambience.stop();
                self.audio.active(false);
                return Ok(Command::Export);
            } else if !ops && !paused && pressed(mode) {
                return Ok(Command::Switch);
            } else if terminal && pressed(restart) {
                return Ok(Command::Restart);
            } else if paused && pressed(restart) {
                self.clock.resume();
                ui.ctx().request_repaint();
            } else if playing {
                for ev in events {
                    if let egui::Event::Touch {
                        device_id,
                        id,
                        phase,
                        pos,
                        ..
                    } = ev
                    {
                        if phase == Start && !rect.contains(pos) {
                            continue;
                        }
                        let role = if self.objective().is_some_and(|m| m.in_reach)
                            && interact.contains(pos)
                        {
                            Role::Defuse
                        } else if self.frags.enabled && frag_button.contains(pos) {
                            Role::Frag
                        } else if !ops && self.battle.is_some() && interact.contains(pos) {
                            Role::Decoy
                        } else if gun.contains(pos) {
                            Role::Gun
                        } else if pos.distance(fire) < 47. {
                            Role::Fire
                        } else if pos.distance(stick) < 65. {
                            Role::Stick
                        } else {
                            Role::Look
                        };
                        if self
                            .controls
                            .touch((device_id.0, id.0), phase, pos, role, stick)
                        {
                            self.cycle_weapon();
                            self.event("weapon.changed", None);
                        }
                    }
                }
            }
        }
        // 继续点击只解除暂停。结算与最后一个固定步在同一帧显示，结算后永不推进。
        self.audio.active(
            self.shot_audio
                && focus
                && !self.clock.paused()
                && (!terminal || self.finish_time < sentinel::SETTLE_TICKS as f64),
        );
        for _ in 0..self.clock.advance(dt, focus, terminal) {
            if self.pause_epoch != crate::android_entry::pause_epoch() {
                self.controls = Input::default();
                self.clock.pause();
                break;
            }
            if self.terminal() {
                break;
            }
            self.step(rect)?;
        }
        let frozen = self.terminal();
        let paused = !frozen && self.clock.paused();
        let (eye, dir) = self.camera();
        // 只给倒地和已发射的粒子留出完整收尾时间，失焦和挂起时间不计入。
        if frozen && self.finish_time < sentinel::SETTLE_TICKS as f64 {
            if terminal && focus && !interrupted && dt < 0.35 {
                self.finish_time =
                    (self.finish_time + dt.min(0.1) * 60.).min(sentinel::SETTLE_TICKS as f64);
            }
            if self.completed()
                && let Some(b) = &self.battle
            {
                b.animate(
                    &mut self.scene,
                    eye,
                    self.tick + self.finish_time.floor() as u64,
                );
            }
            if focus && self.finish_time < sentinel::SETTLE_TICKS as f64 {
                ui.ctx().request_repaint();
            }
        }
        let view = Mat4::look_at(eye, math::add(eye, dir), [0., 1., 0.]).ok_or(INVALID)?;
        let projection = Mat4::perspective(FOV, rect.aspect_ratio(), 0.05, 160.).ok_or(INVALID)?;
        let vp = projection * view;
        let visual_tick = self.tick + self.finish_time.floor() as u64;
        // 一局 60 秒，天气按关卡快照和固定步演进。击杀后的特效收尾不能继续推进天气。
        let climate = crate::weather::Settings {
            period: 20,
            ..Default::default()
        };
        self.scene.presentation.weather = climate.sample(self.tick, self.key as u32);
        self.scene.presentation.weather_tick = self.tick;
        let active = focus && !frozen && !paused;
        let indoor = active && super::canopy::sheltered(&self.scene, eye);
        self.ambience
            .update(climate, self.tick, self.key as u32, 0, indoor, active);
        let recoil = self.present_shots(eye, view, visual_tick)?;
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
            self.render_key(),
            Some(&self.effects),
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
            if !matches!(self.bounds.pick(&self.scene,&ray),pick::PickOutcome::Hit(hit) if hit.object_id==o.id)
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
                if let Some(cue) = self.battle.as_ref().and_then(|b| b.cue(&o.id, i)) {
                    label(
                        hp_bar.center() - Vec2::new(0., 12.),
                        Align2::CENTER_CENTER,
                        cue,
                        13.,
                        orange,
                    );
                }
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
        if let Some(m) = self.objective() {
            button(
                mode,
                &format!("{}    :    {}", m.score.us, m.score.them),
                glow,
            );
            self.objective_map(painter, rect, i, interact);
        } else {
            button(mode, mode_text, glow);
        }
        if editor && !ops {
            button(export, "APK", white);
        }
        let weapon = if self.gun == Gun::Ak47 {
            "AK-47"
        } else if self.gun == Gun::Mp5 {
            "MP5"
        } else if self.gun == Gun::Rail {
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
        button(
            gun,
            weapon,
            if self.gun == Gun::Rail { orange } else { glow },
        );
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
            if !ops && !frozen && !paused {
                if self.frags.enabled {
                    let name = [
                        "Grenade",
                        "手榴弹",
                        "手榴彈",
                        "手榴弾",
                        "수류탄",
                        "Granada",
                        "Grenade",
                    ][i];
                    button(
                        frag_button,
                        &format!("{} ×{}", name, self.frags.left),
                        if self.frags.left > 0 { orange } else { white },
                    );
                }
                if let Some(([x, y], remaining, d)) = self.frags.warning(eye, dir, self.tick) {
                    // 瞄准点周边的箭头指向来雷，背后也能看见。读秒与伤害使用同一固定时钟。
                    let a = Vec2::new(x, y);
                    let a = if a.length_sq() < 0.0001 {
                        Vec2::Y
                    } else {
                        a.normalized()
                    };
                    let n = Vec2::new(-a.y, a.x);
                    let at = center + a * 55.;
                    let red = if remaining <= 40 && remaining % 12 < 6 {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(255, 72, 46)
                    };
                    painter.add(egui::Shape::convex_polygon(
                        vec![at + a * 12., at - a * 5. + n * 8., at - a * 5. - n * 8.],
                        red,
                        Stroke::new(1., panel),
                    ));
                    let alert = [
                        "Grenade!",
                        "手雷警告",
                        "手雷警告",
                        "手榴弾！",
                        "수류탄!",
                        "¡Granada!",
                        "Grenade !",
                    ][i];
                    let tag = Rect::from_center_size(
                        rect.center_top() + Vec2::new(0., 79.),
                        Vec2::new(214., 34.),
                    );
                    painter.rect_filled(tag, 8., Color32::from_rgb(124, 27, 16));
                    label(
                        tag.center(),
                        Align2::CENTER_CENTER,
                        &format!("{}  {:.1} m  ·  {:.1} s", alert, d, remaining as f32 / 60.),
                        15.,
                        white,
                    );
                }
                let ready = b.ready_to_throw(self.tick);
                let wording = if ready {
                    [
                        "Throw decoy",
                        "投掷诱饵",
                        "投擲誘餌",
                        "おとり投擲",
                        "미끼 투척",
                        "Lanzar señuelo",
                        "Lancer un leurre",
                    ]
                } else {
                    [
                        "Recharging",
                        "冷却中",
                        "冷卻中",
                        "準備中",
                        "준비 중",
                        "Recargando",
                        "Recharge",
                    ]
                };
                button(interact, wording[i], if ready { glow } else { white });
            }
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
            &format!(
                "{:02} s",
                self.objective().map_or_else(
                    || 60u64.saturating_sub(self.tick / 60),
                    |m| m.remaining(self.tick)
                )
            ),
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
            if !frozen && recoil > 0. {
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
            let gap = if recoil > 0. { 10. } else { 5. };
            painter.line_segment(
                [center + axis * gap, center + axis * (gap + 8.)],
                Stroke::new(
                    2.,
                    if visual_tick < self.hit_flash {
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
            "点按瞄准   ·   滑动转向   ·   右侧开火",
            "點按瞄準   ·   滑動轉向   ·   右側開火",
            "タップで照準  ·  スワイプで視点移動  ·  右で射撃",
            "탭 조준  ·  드래그 회전  ·  오른쪽 발사",
            "Toca para apuntar  ·  Arrastra para girar  ·  Dispara a la derecha",
            "Touchez pour viser  ·  Glissez pour tourner  ·  Tirez à droite",
        ][i];
        let tip = rect.center_bottom() - Vec2::new(0., 28.);
        let caption = if let Some(m) = self.objective() {
            if m.deadline.is_some() {
                if matches!(i, 1 | 2) {
                    "靠近爆点，长按拆弹 3.5 秒"
                } else {
                    "Get close and hold DEFUSE for 3.5 s"
                }
            } else if matches!(i, 1 | 2) {
                "阻止匪徒安包  ·  点武器换枪"
            } else {
                "Stop the plant   ·   Tap weapon to switch"
            }
            .to_owned()
        } else if self.shots == 0 {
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
            } else if let Some(m) = self.objective() {
                m.result_text(i)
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
            let status = if !paused && self.objective().is_some_and(|m| m.finished()) {
                match (self.completed(), matches!(i, 1 | 2)) {
                    (true, true) => "比赛胜利",
                    (false, true) => "比赛失败",
                    (true, false) => "Match won",
                    _ => "Match lost",
                }
            } else {
                status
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
                &if let Some(m) = self.objective() {
                    format!(
                        "{}   :   {}     ·     {}",
                        m.score.us,
                        m.score.them,
                        if paused {
                            self.name.as_str()
                        } else {
                            m.result_text(i)
                        }
                    )
                } else {
                    format!(
                        "{} / {}      ·      × {}      ·      {:.1} s",
                        self.hits.len(),
                        self.targets.len(),
                        self.shots,
                        self.tick as f64 / 60.
                    )
                },
                15.,
                white,
            );
            painter.rect_filled(restart, 10., glow);
            label(
                restart.center(),
                Align2::CENTER_CENTER,
                if paused {
                    crate::map_copy::Copy::for_player(i).t("evidence.paused.action.1")
                } else if self.objective().is_some_and(|m| !m.finished()) {
                    if matches!(i, 1 | 2) {
                        "下一回合"
                    } else {
                        "Next round"
                    }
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

#[cfg(test)]
mod shooting_tests;
