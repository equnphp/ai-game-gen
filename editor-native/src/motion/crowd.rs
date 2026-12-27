//! 单区多角色演练。共享同一份固定地图、时钟与初始门状态，不执行单人存档或奖励流程。
use super::{Patrol, PatrolPhase, StaticMap, passage::PassageQueue};
use crate::motion::{Controller, Point, Space, pair_sweep::conflicts};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use uuid::{Uuid, Variant};

#[path = "combat.rs"]
mod combat;
pub use combat::*;

#[path = "crowd_motion.rs"]
mod movement;
#[path = "crowd_passage.rs"]
mod passage;
pub use passage::{NarrowPassage, PassagePermit};

type Result<T> = std::result::Result<T, &'static str>;
const INPUT: &str = "MOVE_INPUT_INVALID";
const BLOCKED: &str = "MOVE_SPAWN_BLOCKED";
const LIMIT: u32 = 3600;

#[derive(Clone, Debug, serde::Serialize)]
pub enum CrowdBehavior {
    Idle,
    Manual(Point),
    MoveTo(Point),
    Follow {
        target: Uuid,
        distance_mm: u32,
    },
    Guard {
        patrol: Patrol,
        target: Option<Uuid>,
    },
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct CrowdMember {
    pub id: Uuid,
    pub actor_id: String,
    pub position: Point,
    pub heading: f64,
    pub priority: i32,
    pub wait_ticks: u32,
    pub behavior: CrowdBehavior,
}
#[derive(Clone, Debug)]
pub enum CrowdCommand {
    Assign { id: Uuid, behavior: CrowdBehavior },
    Remove(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrowdStatus {
    Idle,
    Moving,
    Waiting,
    Arrived,
    Timeout,
    TargetLost,
    Blocked,
    Limited,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CrowdActorFrame {
    pub position: Point,
    pub velocity: Point,
    pub heading: f64,
    pub radius_mm: u32,
    pub phase: Option<PatrolPhase>,
    pub status: CrowdStatus,
    pub intent_id: u64,
    pub waited: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CrowdFrame {
    pub tick: u64,
    pub members: BTreeMap<Uuid, CrowdActorFrame>,
    pub owner: Option<Uuid>,
    pub occupant: Option<Uuid>,
    pub permit: Option<PassagePermit>,
    /// 仅有一组仍有效的移动或跟随目标，且每人都满足本步实际落点条件时才成立。
    pub all_arrived: bool,
}

/// 固定某一局内一组角色的当前意图。只读集合状态，不负责发奖、切区或写入存档。
#[derive(Clone, Debug)]
pub struct PartyGoal {
    run: Uuid,
    intents: BTreeMap<Uuid, u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartyState {
    EnRoute,
    Waiting,
    Arrived,
    Failed { member: Uuid, reason: CrowdStatus },
    Superseded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrowdToken {
    // 本次打开的句柄与存档中的原运行代分离，读档前的令牌不可复用。
    handle: Uuid,
    run: Uuid,
    tick: u64,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Goal {
    point: Point,
    reach: u32,
}

// 只在一轮近身冲突内保留让行次序和重试时刻；短距离侧移不能刷新累计等待。
#[derive(Clone, Copy)]
struct Encounter {
    other: Uuid,
    clear_mm: f64,
    retry_at: u64,
}

#[derive(Clone)]
struct Actor {
    body: Controller<'static>,
    radius: u32,
    priority: i32,
    max_wait: u32,
    waited: u32,
    encounter: Option<Encounter>,
    // 固定地形上不可达的最后观察点无需在每帧重新搜索。再次目击时重新判断。
    failed_investigation: Option<Point>,
    intent: u64,
    behavior: CrowdBehavior,
    heading: f64,
    status: CrowdStatus,
    plan: Option<Goal>,
    last_plan: u64,
    // 仅用于已经请求通行的角色，退让时不能把等待点误当作原目的地。
    entrance: Option<usize>,
}

impl Actor {
    fn frame(&self) -> CrowdActorFrame {
        CrowdActorFrame {
            position: self.body.position(),
            velocity: self.body.velocity(),
            heading: self.heading,
            radius_mm: self.radius,
            phase: match &self.behavior {
                CrowdBehavior::Guard { patrol, .. } => Some(patrol.phase()),
                _ => None,
            },
            status: self.status,
            intent_id: self.intent,
            waited: self.waited,
        }
    }
    fn validate(
        &self,
        id: Uuid,
        behavior: &CrowdBehavior,
        members: &BTreeMap<Uuid, Actor>,
    ) -> Result<()> {
        let pair = |other: &Uuid, reach: u32| {
            if *other == id
                || !members
                    .get(other)
                    .is_some_and(|actor| reach >= self.radius + actor.radius)
            {
                return Err(INPUT);
            }
            Ok(())
        };
        match behavior {
            CrowdBehavior::Idle => {}
            CrowdBehavior::MoveTo(p) => {
                if !self.body.within_map(*p) {
                    return Err(INPUT);
                }
            }
            CrowdBehavior::Manual(p) => {
                if !p[0].hypot(p[1]).is_finite() {
                    return Err(INPUT);
                }
            }
            CrowdBehavior::Follow {
                target,
                distance_mm,
            } => pair(target, *distance_mm)?,
            CrowdBehavior::Guard { patrol, target } => {
                if !patrol.points().iter().all(|p| self.body.fits(*p)) {
                    return Err(BLOCKED);
                }
                if let Some(other) = target {
                    pair(other, patrol.stop_mm())?
                }
            }
        }
        Ok(())
    }
    fn terminal(&self) -> bool {
        matches!(
            self.status,
            CrowdStatus::Timeout
                | CrowdStatus::Blocked
                | CrowdStatus::Limited
                | CrowdStatus::TargetLost
        )
    }
    fn abandon(&mut self, status: CrowdStatus) {
        self.body.stop();
        self.plan = None;
        self.entrance = None;
        self.encounter = None;
        self.status = status;
    }
}

fn valid_id(id: Uuid) -> bool {
    id.get_version_num() == 4 && id.get_variant() == Variant::RFC4122
}

#[derive(Clone)]
struct World {
    actors: BTreeMap<Uuid, Actor>,
    queue: PassageQueue,
    permit: Option<PassagePermit>,
    generation: u64,
}

pub struct CrowdSession {
    handle: Uuid,
    run: Uuid,
    zone: Uuid,
    epoch: u64,
    paused: bool,
    sight: Arc<Space>,
    passage: Option<NarrowPassage>,
    world: World,
    frame: CrowdFrame,
}

impl CrowdSession {
    /// 宿主仅给出实例、初始脚点和本局控制。体型、阻挡响应及运动参数全部取自固定版本。
    pub fn start(
        map: &StaticMap,
        zone_id: &str,
        members: Vec<CrowdMember>,
        passage: Option<NarrowPassage>,
    ) -> Result<Self> {
        if !(1..=16).contains(&members.len()) {
            return Err(INPUT);
        }
        let zone = Uuid::parse_str(zone_id).map_err(|_| INPUT)?;
        let opened = map.initial_gates()?;
        let sight = Arc::new(map.sight(zone_id, &opened, None)?);
        let mut actors = BTreeMap::<Uuid, Actor>::new();
        for m in members {
            if !valid_id(m.id)
                || actors.contains_key(&m.id)
                || m.wait_ticks > LIMIT
                || !m.heading.is_finite()
            {
                return Err(INPUT);
            }
            let profile = map.at_foot(&m.actor_id, zone_id, m.position, &opened)?;
            let radius = profile.radius_mm();
            if actors.values().any(|actor| {
                let p = actor.body.position();
                conflicts(p, p, actor.radius, m.position, m.position, radius)
            }) {
                return Err(BLOCKED);
            }
            actors.insert(
                m.id,
                Actor {
                    body: profile.detached().map_err(|_| INPUT)?,
                    radius,
                    priority: m.priority,
                    max_wait: m.wait_ticks,
                    waited: 0,
                    encounter: None,
                    failed_investigation: None,
                    intent: 1,
                    behavior: m.behavior,
                    heading: m.heading,
                    status: CrowdStatus::Idle,
                    plan: None,
                    last_plan: 0,
                    entrance: None,
                },
            );
        }
        for (&id, actor) in &actors {
            actor.validate(id, &actor.behavior, &actors)?;
            if let Some(lane) = &passage {
                lane.validate(actor)?;
            }
        }
        let world = World {
            actors,
            queue: PassageQueue::default(),
            permit: None,
            generation: 0,
        };
        let frame = world.snapshot(0, passage.as_ref())?;
        Ok(Self {
            handle: Uuid::new_v4(),
            run: Uuid::new_v4(),
            zone,
            epoch: 0,
            paused: false,
            sight,
            passage,
            world,
            frame,
        })
    }

    pub fn frame(&self) -> &CrowdFrame {
        &self.frame
    }
    /// 只跟踪有明确目的地或跟随距离的成员。场外守卫、路人不参与集合判断。
    pub fn track_party(&self, members: &[Uuid]) -> Result<PartyGoal> {
        if members.is_empty() || members.len() > self.world.actors.len() {
            return Err(INPUT);
        }
        let mut intents = BTreeMap::new();
        for id in members {
            let a = self.world.actors.get(id).ok_or(INPUT)?;
            if !matches!(
                a.behavior,
                CrowdBehavior::MoveTo(_) | CrowdBehavior::Follow { .. }
            ) || intents.insert(*id, a.intent).is_some()
            {
                return Err(INPUT);
            }
        }
        Ok(PartyGoal {
            run: self.run,
            intents,
        })
    }

    pub fn party_state(&self, goal: &PartyGoal) -> PartyState {
        // 先核对整组身份，防止删人、换目标或重新开局后沿用旧的达标状态。
        if goal.run != self.run
            || goal.intents.iter().any(|(id, intent)| {
                self.frame
                    .members
                    .get(id)
                    .is_none_or(|a| a.intent_id != *intent)
            })
        {
            return PartyState::Superseded;
        }
        let mut result = PartyState::Arrived;
        for &member in goal.intents.keys() {
            match self.frame.members[&member].status {
                CrowdStatus::Arrived => {}
                CrowdStatus::Waiting => result = PartyState::Waiting,
                CrowdStatus::Moving | CrowdStatus::Idle => {
                    if result != PartyState::Waiting {
                        result = PartyState::EnRoute
                    }
                }
                reason => return PartyState::Failed { member, reason },
            }
        }
        result
    }

    pub fn token(&self) -> CrowdToken {
        CrowdToken {
            handle: self.handle,
            run: self.run,
            tick: self.frame.tick,
            epoch: self.epoch,
        }
    }
    pub fn set_paused(&mut self, paused: bool) {
        if paused != self.paused {
            self.epoch = self.epoch.wrapping_add(1);
            self.paused = paused;
            if paused {
                // 失焦不续放上一次摇杆输入；自主行为的时钟和已等待步数冻结。
                for actor in self.world.actors.values_mut() {
                    if matches!(actor.behavior, CrowdBehavior::Manual(_)) {
                        actor.behavior = CrowdBehavior::Idle;
                        actor.body.cancel();
                    }
                }
            }
        }
    }
    // 战斗与纯运动各自只发布一次，开始时共享同一套代次和固定步检查。
    fn candidate(&self, token: CrowdToken) -> Result<(u64, World)> {
        if self.paused {
            return Err("MOVE_PAUSED");
        }
        if token != self.token() {
            return Err("MOVE_INPUT_STALE");
        }
        let tick = self.frame.tick.checked_add(1).ok_or(INPUT)?;
        Ok((tick, self.world.clone()))
    }
    /// 候选内先处理成批命令，再按同一帧感知；任一错误丢弃全体候选及其令牌、等待与决策进度。
    pub fn step(&mut self, token: CrowdToken, commands: &[CrowdCommand]) -> Result<&CrowdFrame> {
        let (tick, mut world) = self.candidate(token)?;
        world.apply(commands)?;
        world.advance(self, tick, &BTreeMap::new())?;
        let next = world.snapshot(tick, self.passage.as_ref())?;
        self.world = world;
        self.frame = next;
        Ok(&self.frame)
    }
}

impl World {
    fn apply(&mut self, commands: &[CrowdCommand]) -> Result<()> {
        if commands.len() > self.actors.len() {
            return Err(INPUT);
        }
        let mut seen = BTreeSet::new();
        // 先确定本步真正存活的目标；相同批次中删除与下达跟随命令不依赖数组排列。
        for cmd in commands {
            let id = match cmd {
                CrowdCommand::Assign { id, .. } | CrowdCommand::Remove(id) => *id,
            };
            if !seen.insert(id) || !self.actors.contains_key(&id) {
                return Err(INPUT);
            }
            self.release(id);
            if matches!(cmd, CrowdCommand::Remove(_)) {
                self.actors.remove(&id);
            }
        }
        for cmd in commands {
            if let CrowdCommand::Assign { id, behavior } = cmd {
                self.actors[id].validate(*id, behavior, &self.actors)?;
                let a = self.actors.get_mut(id).ok_or(INPUT)?;
                a.behavior = behavior.clone();
                a.intent = a.intent.checked_add(1).ok_or(INPUT)?;
                a.waited = 0;
                a.encounter = None;
                a.failed_investigation = None;
                a.status = CrowdStatus::Idle;
                a.body.cancel();
                a.plan = None;
            }
        }
        Ok(())
    }

    fn snapshot(&self, tick: u64, lane: Option<&NarrowPassage>) -> Result<CrowdFrame> {
        let occupant = match lane {
            Some(l) => l.occupant(&self.actors)?,
            None => None,
        };
        let members = self.actors.iter().map(|(&id, a)| (id, a.frame())).collect();
        let all_arrived = !self.actors.is_empty()
            && self
                .actors
                .values()
                .all(|a| a.status == CrowdStatus::Arrived);
        Ok(CrowdFrame {
            tick,
            members,
            owner: self.permit.as_ref().map(|p| p.owner),
            occupant,
            permit: self.permit.clone(),
            all_arrived,
        })
    }
}
