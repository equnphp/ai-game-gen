//! 一局只激活一个角色。固定步先在候选状态内解析接触与效果，所有检查通过后才交换已发布帧。
use super::{
    Action, Effect, Event, INVALID, StaticMap,
    effects::Effects,
    events::{Contacts, Context, Segment, Sources},
    identity,
    projection::center,
};
use crate::motion::{Controller, Drive, Error, Point, Progress};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use uuid::Uuid;

#[path = "save.rs"]
mod save;
#[cfg(any(
    test,
    all(
        feature = "motion-player-dev",
        target_os = "android",
        target_arch = "aarch64"
    )
))]
pub use save::PlayerSlot;

fn anchor_heading(map: &StaticMap, id: &str) -> Result<f64, &'static str> {
    let yaw = map.body["anchors"][id]["yawMilliDeg"]
        .as_i64()
        .filter(|v| (-180000..180000).contains(v))
        .ok_or(INVALID)?;
    // 先求半圈比例，确保正负直角精确，-180° 不会因中间舍入落到 -π 之外。
    Ok(yaw as f64 / 180000. * std::f64::consts::PI)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    // 同一 run 载入相同步号也换实例，旧触摸和异步导航结果一律失效。
    instance: Uuid,
    run: Uuid,
    generation: u64,
    tick: u64,
    controls: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub run_id: Uuid,
    pub tick: u64,
    pub zone_id: String,
    pub plane_id: String,
    pub actor_id: String,
    pub generation: u64,
    pub position: Point,
    /// 正 Z 为零的弧度。停止时保持最后一次实际移动方向。
    pub heading: f64,
    pub velocity: Point,
    pub events: Vec<Event>,
    pub effects: Vec<Effect>,
    pub opened: BTreeSet<String>,
    pub deferred: BTreeSet<String>,
    pub checkpoint: Option<String>,
    pub completed: bool,
    pub slide_exhausted: bool,
}

/// 仅为当前动态门状态下的查询结果，不持有可延后执行的移动权限。
#[derive(Clone, Debug, PartialEq)]
pub struct RespawnTarget {
    pub checkpoint_id: String,
    pub zone_id: String,
    pub plane_id: String,
    pub position: Point,
    pub heading: f64,
}

#[derive(Clone)]
struct State {
    body: Controller<'static>,
    ids: Arc<[String]>,
    contacts: Contacts,
    effects: Effects,
    goal: Option<(Point, usize)>,
    last_transition: Option<save::Transition>,
    manual: bool,
}

pub struct Playback {
    instance: Uuid,
    map: StaticMap,
    zones: BTreeMap<String, Sources>,
    radius: u32,
    state: State,
    frame: Frame,
    controls: u64,
    paused: bool,
}

fn movement(error: Error) -> &'static str {
    match error {
        Error::InvalidInput => "MOVE_INPUT_INVALID",
        Error::InvalidTarget => "MOVE_TARGET_INVALID",
        Error::Limited => "MOVE_ROUTE_UNVERIFIED",
    }
}

impl StaticMap {
    /// 从已读回的运动文档开始独立试玩。所有区域必须在开始前完成固定读和地面校验。
    pub fn start(&self, actor_id: &str) -> Result<Playback, &'static str> {
        let initial = self.at_spawn(actor_id)?;
        let zone_id = identity(&self.body["entryZoneId"])?.to_owned();
        let mut zones = BTreeMap::new();
        for id in self.body["zones"].as_object().ok_or(INVALID)?.keys() {
            zones.insert(id.clone(), Sources::new(self, actor_id, id)?);
        }
        let state = State {
            body: initial.detached().map_err(movement)?,
            ids: initial.blockers().into(),
            contacts: Contacts::default(),
            effects: Effects::new(&self.body, actor_id)?,
            goal: None,
            last_transition: None,
            manual: false,
        };
        let frame = Frame {
            run_id: Uuid::new_v4(),
            tick: 0,
            plane_id: zones[&zone_id].plane.clone(),
            zone_id,
            actor_id: actor_id.into(),
            generation: 1,
            position: initial.spawn(),
            heading: anchor_heading(self, identity(&self.body["actors"][actor_id]["spawnId"])?)?,
            velocity: [0.; 2],
            opened: self.initial_gates()?,
            deferred: BTreeSet::new(),
            events: Vec::new(),
            effects: Vec::new(),
            checkpoint: None,
            completed: false,
            slide_exhausted: false,
        };
        Ok(Playback {
            instance: Uuid::new_v4(),
            map: self.clone(),
            zones,
            radius: initial.radius_mm(),
            state,
            frame,
            controls: 0,
            paused: false,
        })
    }
}

impl Playback {
    pub fn source_hash(&self) -> &str {
        self.map.source_hash()
    }
    pub fn frame(&self) -> &Frame {
        &self.frame
    }
    /// 查询历史检查点现在能否容纳角色。不能消耗次数、切换区域或改变存档水位。
    pub fn check_respawn(&self) -> Result<Option<RespawnTarget>, &'static str> {
        if self.frame.completed {
            return Err("MOVE_RUN_COMPLETED");
        }
        let Some(id) = &self.frame.checkpoint else {
            return Ok(None);
        };
        let anchor = &self.map.body["anchors"][id];
        if anchor["role"] != "checkpoint" {
            return Err(INVALID);
        }
        let zone = identity(&anchor["zoneId"])?;
        let position = center(anchor)?.map(f64::from);
        self.map
            .at_foot(&self.frame.actor_id, zone, position, &self.frame.opened)?;
        Ok(Some(RespawnTarget {
            checkpoint_id: id.clone(),
            zone_id: zone.into(),
            plane_id: self.zones.get(zone).ok_or(INVALID)?.plane.clone(),
            position,
            heading: anchor_heading(&self.map, id)?,
        }))
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }
    pub fn progress(&self) -> Progress {
        self.state.body.progress()
    }
    pub fn token(&self) -> Token {
        Token {
            instance: self.instance,
            run: self.frame.run_id,
            generation: self.frame.generation,
            tick: self.frame.tick,
            controls: self.controls,
        }
    }
    fn accept(&self, token: Token) -> Result<(), &'static str> {
        if self.frame.completed {
            return Err("MOVE_RUN_COMPLETED");
        }
        if self.paused {
            return Err("MOVE_PAUSED");
        }
        if token != self.token() {
            return Err("MOVE_INPUT_STALE");
        }
        Ok(())
    }

    /// 暂停和恢复均废弃旧控制令牌，触发器关系和一次性效果的水位继续保留。
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused || self.frame.completed {
            return;
        }
        self.paused = paused;
        self.state.manual = false;
        self.controls = self.controls.wrapping_add(1);
        self.state.body.cancel();
        self.state.goal = None;
    }

    /// 仅接收本局当前版本的目标。规划不触发任何门或奖励。
    pub fn follow_from_rest(
        &mut self,
        token: Token,
        target: Point,
        budget: usize,
    ) -> Result<(), &'static str> {
        self.accept(token)?;
        let mut body = self.state.body.clone();
        body.follow_from_rest(target, budget).map_err(movement)?;
        self.state.goal = (body.progress() == Progress::Following).then_some((target, budget));
        self.state.body = body;
        self.state.manual = false;
        self.controls = self.controls.wrapping_add(1);
        Ok(())
    }

    fn occupied(&self, frame: &Frame, gate: &str) -> bool {
        self.zones[&frame.zone_id].occupied(gate, frame.position, self.radius)
    }
    fn replace(&self, state: &mut State, frame: &mut Frame) -> Result<(), &'static str> {
        let (space, ids) = self
            .map
            .collision(&frame.actor_id, &frame.zone_id, &frame.opened)?;
        state
            .body
            .replace_space(space)
            .map_err(|_| "MOVE_SPAWN_BLOCKED")?;
        state.ids = ids.into();
        Ok(())
    }

    pub fn step(&mut self, token: Token, drive: Drive) -> Result<&Frame, &'static str> {
        self.accept(token)?;
        let mut state = self.state.clone();
        let mut frame = self.frame.clone();
        frame.tick = frame.tick.checked_add(1).ok_or(INVALID)?;
        let mut changed = false;
        // 复核上一帧延后关闭的门。占用期间不改变通行版本，也不把角色推向门外。
        frame.deferred.retain(|id| {
            if self.occupied(&self.frame, id) {
                return true;
            }
            changed |= frame.opened.remove(id);
            false
        });
        if changed {
            self.replace(&mut state, &mut frame)?;
        }
        state.manual = matches!(drive, Drive::Manual(_));
        if state.manual {
            state.goal = None;
        }
        // 换代时旧路线失效。先制动至静止后按当前脚点重算，不能阻止已生效的关门事务。
        if let Some((target, budget)) = state.goal
            && state.body.progress() == Progress::Idle
            && state.body.velocity() == [0.; 2]
            && state.body.follow_from_rest(target, budget).is_err()
        {
            state.goal = None;
            state.body.block_route();
        }
        let mut path = Vec::with_capacity(5);
        let step = state
            .body
            .step_traced(drive, |hit, end, point, intended| {
                path.push(Segment {
                    end,
                    impact: Some((hit, point, intended)),
                });
            })
            .map_err(movement)?;
        if path.last().is_none_or(|segment| segment.end != step.end) {
            path.push(Segment {
                end: step.end,
                impact: None,
            });
        }
        if matches!(state.body.progress(), Progress::Arrived | Progress::Blocked) {
            state.goal = None;
        }
        frame.slide_exhausted = step.exhausted;
        frame.events = state.contacts.trace(
            Context {
                run: frame.run_id,
                tick: frame.tick,
                actor: &frame.actor_id,
                zone: &frame.zone_id,
                sources: &self.zones[&frame.zone_id],
                ids: &state.ids,
                radius: self.radius,
            },
            frame.position,
            &path,
        )?;
        let dx = step.end[0] - frame.position[0];
        let dz = step.end[1] - frame.position[1];
        if dx != 0. || dz != 0. {
            frame.heading = dx.atan2(dz);
        }
        frame.position = step.end;
        let matches: Vec<_> = frame
            .events
            .iter()
            .map(|e| (e.source_id.as_str(), e.kind, e.contact_epoch))
            .collect();
        frame.effects = state.effects.apply(&matches)?;

        let mut doors_changed = false;
        let mut arrival = None;
        for effect in &frame.effects {
            match &effect.action {
                Action::SetOpen {
                    gate_id,
                    open: true,
                } => {
                    frame.deferred.remove(gate_id);
                    if frame.opened.insert(gate_id.clone()) {
                        state.contacts.forget(gate_id);
                        doors_changed = true;
                    }
                }
                Action::SetOpen {
                    gate_id,
                    open: false,
                } => {
                    if frame.opened.contains(gate_id) {
                        if self.occupied(&frame, gate_id) {
                            frame.deferred.insert(gate_id.clone());
                        } else {
                            doors_changed |= frame.opened.remove(gate_id);
                            frame.deferred.remove(gate_id);
                        }
                    }
                }
                Action::Signal(_) => {}
                Action::Checkpoint(id) => frame.checkpoint = Some(id.clone()),
                Action::Transfer(id) => arrival = Some(id.clone()),
                Action::Complete => frame.completed = true,
            }
        }
        // 不对已发生的运动追溯应用门状态，也不在清除接触时生成伪造的分离事件。
        if doors_changed {
            self.replace(&mut state, &mut frame)?;
            changed = true;
        }
        for e in &frame.effects {
            if let Action::Checkpoint(id) = &e.action {
                let anchor = &self.map.body["anchors"][id];
                if anchor["zoneId"] != frame.zone_id
                    || !state.body.fits(center(anchor)?.map(f64::from))
                {
                    return Err("MOVE_SPAWN_BLOCKED");
                }
            }
        }
        if let Some(id) = arrival {
            let target = self.map.at_anchor(&frame.actor_id, &id, &frame.opened)?;
            let destination = identity(&self.map.body["anchors"][&id]["zoneId"])?;
            // 只有当前切区候选全部成功后，过渡回执才与目标位置、消耗水位一同生效。
            state.manual = false;
            state.last_transition = Some(save::Transition::new(&frame, destination, &id)?);
            frame.heading = anchor_heading(&self.map, &id)?;
            frame.zone_id = destination.to_owned();
            frame.plane_id = self.zones[&frame.zone_id].plane.clone();
            frame.position = target.spawn();
            state.body = target.detached().map_err(movement)?;
            state.ids = target.blockers().into();
            state.goal = None;
            state
                .contacts
                .transported(&self.zones[&frame.zone_id], frame.position, self.radius)?;
            changed = true;
        }
        if frame.completed {
            state.body.stop();
            state.goal = None;
        }
        if changed {
            frame.generation = frame.generation.checked_add(1).ok_or(INVALID)?;
        }
        frame.velocity = state.body.velocity();
        self.state = state;
        self.frame = frame;
        Ok(&self.frame)
    }
}
