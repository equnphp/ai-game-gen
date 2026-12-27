//! 普通地图单区近战。固定的技能与成员装配只在本局生效，不回写作者文档或单人存档。
use super::*;
use crate::motion_snapshot::{
    CombatStats, MeleeSkill, StrikePhase, combat_stats::recover, melee_shape::touches_sector,
};

#[path = "adventure.rs"]
mod adventure;
pub use adventure::*;
#[path = "adventure_slot.rs"]
mod adventure_slot;
#[path = "conditions.rs"]
mod conditions;
#[path = "enemy.rs"]
mod enemy;
#[path = "projectiles.rs"]
mod projectiles;
pub use adventure_slot::{AdventureSlot, AdventureWorld};
#[path = "progression.rs"]
mod progression;
pub use progression::*;

#[path = "combat_resolve.rs"]
mod resolve;
#[path = "combat_turn.rs"]
mod turn;

const INVALID: &str = "COMBAT_BINDING_INVALID";
const BAD_ORDER: &str = "COMBAT_COMMAND_INVALID";
const LIMIT_REACHED: &str = "COMBAT_CLOCK_LIMIT";

#[derive(Clone, Debug, serde::Serialize)]
pub struct Combatant {
    pub member: CrowdMember,
    pub stats: CombatStats,
    pub skills: Vec<Uuid>,
    /// 仅带敌对目标的守卫可配置自动接敌技能。其余角色由调用方下达动作。
    pub automatic: Option<Uuid>,
}

#[derive(Clone, Debug)]
pub struct CombatCommand {
    pub id: Uuid,
    pub order: CombatOrder,
}
#[derive(Clone, Debug)]
pub enum CombatOrder {
    Learn(Uuid),
    Item(InventoryOrder),
    Move(CrowdBehavior),
    Strike {
        skill: Uuid,
        target: Uuid,
        heading: f64,
    },
    /// 仅本步防御，持续按住需逐步提供新输入。
    Defend {
        heading: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CombatContact {
    Hit,
    Blocked,
    Protected,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombatRefusal {
    ProjectileLimit,
    Locked,
    Learn(crate::motion_snapshot::LearnError),
    Item(ItemError),
    Busy,
    Stunned,
    Cooldown,
    Exhausted,
    Dead,
    TargetLost,
    NoDefense,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnockbackBlock {
    Terrain,
    Actor,
    Occupied,
    Permit,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Impulse {
    source: Uuid,
    serial: u64,
    delta: Point,
    expected_mm: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CombatEvent {
    Learned {
        actor: Uuid,
        skill: Uuid,
        remaining: u32,
    },
    EffectFull {
        actor: Uuid,
        effect: Uuid,
    },
    Effect {
        actor: Uuid,
        status: StatusInstance,
    },
    Pulse {
        actor: Uuid,
        source: Uuid,
        serial: u64,
        effect: Uuid,
        healing: bool,
        amount: u32,
    },
    ProjectileFull {
        actor: Uuid,
        serial: u64,
    },
    Fired {
        actor: Uuid,
        serial: u64,
    },
    ProjectileEnd {
        actor: Uuid,
        serial: u64,
        position: Point,
        hit: Option<Uuid>,
        terrain: bool,
    },
    Inventory(InventoryReceipt),
    Reward(DefeatReceipt),
    Knockback {
        actor: Uuid,
        source: Uuid,
        serial: u64,
        expected_mm: u32,
        actual_mm: f64,
        blocked: Option<KnockbackBlock>,
    },
    Started {
        actor: Uuid,
        serial: u64,
        skill: Uuid,
        target: Uuid,
    },
    Contact {
        actor: Uuid,
        serial: u64,
        target: Uuid,
        result: CombatContact,
        damage: u32,
    },
    Missed {
        actor: Uuid,
        serial: u64,
    },
    Interrupted {
        actor: Uuid,
        serial: u64,
    },
    TargetLost {
        actor: Uuid,
        serial: u64,
    },
    Death {
        actor: Uuid,
    },
    Refused {
        actor: Uuid,
        reason: CombatRefusal,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StrikeFrame {
    pub launched: bool,
    pub serial: u64,
    pub skill: Uuid,
    pub target: Uuid,
    pub heading: f64,
    pub started: u64,
    /// 起招时锁定武器与成长效果，后续帧只重读目标防御。
    pub power: u32,
    pub reach_mm: u32,
    pub phase: StrikePhase,
    pub contact: Option<CombatContact>,
    /// 目标失效后仅保留历史身份和动作时间，不再采样或转移到另一个实例。
    pub target_lost: bool,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FighterFrame {
    pub hp: u32,
    pub stamina: u32,
    pub action: Option<StrikeFrame>,
    pub serial: u64,
    pub ready_at: BTreeMap<Uuid, u64>,
    /// 首个不再受保护或硬直影响的固定步。
    pub protected_until: u64,
    pub stunned_until: u64,
    pub blocking: bool,
    hp_rem: u32,
    stamina_rem: u32,
    impulse: Option<Impulse>,
}
impl FighterFrame {
    fn new(stats: CombatStats) -> Self {
        Self {
            hp: stats.max_hp,
            stamina: stats.max_stamina,
            action: None,
            serial: 0,
            ready_at: BTreeMap::new(),
            protected_until: 0,
            stunned_until: 0,
            blocking: false,
            hp_rem: 0,
            stamina_rem: 0,
            impulse: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CombatFrame {
    pub adventure: AdventureFrame,
    pub progression: Option<Arc<ProgressFrame>>,
    pub movement: CrowdFrame,
    /// 死者保留最后的数值记录，运动帧中不再有其实体。
    pub fighters: BTreeMap<Uuid, FighterFrame>,
    pub events: Vec<CombatEvent>,
}

struct Binding {
    stats: CombatStats,
    skills: BTreeSet<Uuid>,
    automatic: Option<Uuid>,
}

pub struct CombatSession {
    abilities: AdventureRules,
    domain: Option<String>,
    spawn: World,
    initial: Option<Arc<ProgressFrame>>,
    saves: BTreeMap<(Uuid, Uuid), adventure_slot::Cursor>,
    rules: Option<progression::Rules>,
    crowd: CrowdSession,
    roster: BTreeMap<Uuid, Binding>,
    skills: BTreeMap<Uuid, MeleeSkill>,
    frame: CombatFrame,
}

// 暂存整个固定步。复用已有控制器的路点和地形共享引用，不提前修改任何已发布状态。
struct Turn {
    adventure: AdventureFrame,
    pending: Vec<(Uuid, Uuid, u64, EffectLink)>,
    progression: Option<Arc<ProgressFrame>>,
    tick: u64,
    world: World,
    fighters: BTreeMap<Uuid, FighterFrame>,
    events: Vec<CombatEvent>,
    forced: BTreeMap<Uuid, Point>,
}

impl CombatSession {
    pub fn start(
        map: &StaticMap,
        zone: &str,
        members: Vec<Combatant>,
        table: Vec<MeleeSkill>,
        passage: Option<NarrowPassage>,
    ) -> Result<Self> {
        let game = Self::bind(map, zone, members, table, passage)?;
        game.validate_initial_guards()?;
        Ok(game)
    }

    // 仅在初始装配完成、全员仍为满体力时检查。运行中不得拿当前剩余体力判定装配。
    fn validate_initial_guards(&self) -> Result<()> {
        for (&id, b) in &self.roster {
            let a = &self.crowd.world.actors[&id];
            if let Some(skill) = b.automatic {
                let CrowdBehavior::Guard {
                    patrol,
                    target: Some(other),
                } = &a.behavior
                else {
                    return Err(INVALID);
                };
                let s = self.effective_skill(
                    self.frame.progression.as_deref(),
                    id,
                    self.skills[&skill],
                )?;
                // 旧巡逻用中心距离，技能用脚印表面距离；不能在够不到目标的位置停步。
                if b.stats.team == self.roster[other].stats.team
                    || s.stamina > self.frame.fighters[&id].stamina
                    || patrol.stop_mm()
                        > a.radius + self.crowd.world.actors[other].radius + s.reach_mm
                {
                    return Err(INVALID);
                }
            }
        }
        Ok(())
    }

    fn bind(
        map: &StaticMap,
        zone: &str,
        members: Vec<Combatant>,
        table: Vec<MeleeSkill>,
        passage: Option<NarrowPassage>,
    ) -> Result<Self> {
        if !(1..=16).contains(&members.len()) || !(1..=256).contains(&table.len()) {
            return Err(INVALID);
        }
        let mut skills = BTreeMap::new();
        for skill in table {
            skill.validate()?;
            if skills.insert(skill.id, skill).is_some() {
                return Err(INVALID);
            }
        }
        let mut roster = BTreeMap::new();
        let mut fighters = BTreeMap::new();
        let mut bodies = Vec::new();
        for m in members {
            m.stats.validate()?;
            let id = m.member.id;
            if m.skills.len() > 32 || roster.contains_key(&id) {
                return Err(INVALID);
            }
            let bound: BTreeSet<_> = m.skills.iter().copied().collect();
            if bound.len() != m.skills.len()
                || bound.iter().any(|s| !skills.contains_key(s))
                || m.automatic.is_some_and(|s| !bound.contains(&s))
            {
                return Err(INVALID);
            }
            roster.insert(
                id,
                Binding {
                    stats: m.stats,
                    skills: bound,
                    automatic: m.automatic,
                },
            );
            fighters.insert(id, FighterFrame::new(m.stats));
            bodies.push(m.member);
        }
        let crowd = CrowdSession::start(map, zone, bodies, passage)?;
        let frame = CombatFrame {
            movement: crowd.frame.clone(),
            adventure: Default::default(),
            progression: None,
            fighters,
            events: Vec::new(),
        };
        Ok(Self {
            rules: None,
            abilities: Default::default(),
            domain: None,
            spawn: crowd.world.clone(),
            initial: None,
            saves: BTreeMap::new(),
            crowd,
            roster,
            skills,
            frame,
        })
    }

    pub fn token(&self) -> CrowdToken {
        self.crowd.token()
    }
    pub fn frame(&self) -> &CombatFrame {
        &self.frame
    }
    pub fn set_paused(&mut self, paused: bool) {
        self.crowd.set_paused(paused)
    }

    /// 逐步预演和正式推进使用同一套命中与碰撞判定。结果不能作为命令回填。
    pub fn preview(&self, token: CrowdToken, commands: &[CombatCommand]) -> Result<CombatFrame> {
        self.simulate(token, commands).map(|(_, f)| f)
    }

    pub fn step(&mut self, token: CrowdToken, commands: &[CombatCommand]) -> Result<&CombatFrame> {
        let (world, frame) = self.simulate(token, commands)?;
        self.crowd.world = world;
        self.crowd.frame = frame.movement.clone();
        self.frame = frame;
        Ok(&self.frame)
    }

    fn simulate(
        &self,
        token: CrowdToken,
        commands: &[CombatCommand],
    ) -> Result<(World, CombatFrame)> {
        let (tick, world) = self.crowd.candidate(token)?;
        let mut turn = Turn {
            adventure: self.frame.adventure.clone(),
            pending: Vec::new(),
            progression: self.frame.progression.clone(),
            tick,
            world,
            fighters: self.frame.fighters.clone(),
            events: Vec::new(),
            forced: BTreeMap::new(),
        };
        turn.prepare(self, commands)?;
        let (blocked, traces) = turn.world.advance(&self.crowd, tick, &turn.forced)?;
        for (&id, f) in &self.frame.fighters {
            if let Some(push) = f.impulse {
                let p = self.frame.movement.members[&id].position;
                let q = turn.world.actors[&id].body.position();
                let actual_mm = (p[0] - q[0]).hypot(p[1] - q[1]);
                let reason = blocked.get(&id).copied().or_else(|| {
                    (actual_mm + 1e-8 < f64::from(push.expected_mm))
                        .then_some(KnockbackBlock::Terrain)
                });
                turn.events.push(CombatEvent::Knockback {
                    actor: id,
                    source: push.source,
                    serial: push.serial,
                    expected_mm: push.expected_mm,
                    actual_mm,
                    blocked: reason,
                });
            }
        }
        turn.resolve(self, &traces)?;
        turn.publish_effects(self)?;
        turn.recalculate_points(self)?;
        let movement = turn.world.snapshot(tick, self.crowd.passage.as_ref())?;
        let frame = CombatFrame {
            movement,
            fighters: turn.fighters,
            adventure: turn.adventure,
            progression: turn.progression,
            events: turn.events,
        };
        Ok((turn.world, frame))
    }
}
