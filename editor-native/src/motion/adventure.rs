//! 固定地图上的可选玩法装配。规则绑定后不变，所有运行态都随固定步候选发布。
use super::*;
use crate::motion_snapshot::{ActiveEffect, EffectDef, LearnError, SkillTree};
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct AdventureRules {
    pub trees: BTreeMap<Uuid, SkillTree>,
    pub effects: BTreeMap<Uuid, EffectDef>,
    pub skills: BTreeMap<Uuid, SkillBehavior>,
    pub brains: BTreeMap<Uuid, EnemyBrain>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct SkillBehavior {
    pub projectile: Option<ProjectileSpec>,
    pub effects: Vec<EffectLink>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EffectTrigger {
    OnCast,
    OnHit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum StackMode {
    Refresh,
    Replace,
    Stack,
    Independent,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct EffectLink {
    pub effect: Uuid,
    pub trigger: EffectTrigger,
    pub mode: StackMode,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusInstance {
    pub effect: Uuid,
    pub active: ActiveEffect,
    pub pulse_start: u64,
}
impl StatusInstance {
    pub(super) fn pulse(&self, rule: EffectDef, tick: u64) -> u32 {
        if !self.active.active(tick) || rule.interval == 0 {
            return 0;
        }
        let phase = (tick - self.pulse_start) % u64::from(rule.interval);
        rule.pulse(self.active, self.active.starts + phase)
    }
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ProjectileSpec {
    /// 速度单位为毫米/固定步。射程由起招技能（含武器加成）提供。
    pub speed_mm: u32,
    pub radius_mm: u32,
    pub lifetime: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projectile {
    pub actor: Uuid,
    pub action: StrikeFrame,
    pub position: Point,
    pub remaining_mm: u32,
    pub remaining_ticks: u32,
}
#[derive(Clone, Debug, Serialize)]
pub struct EnemyBrain {
    /// 优先级从高到低。只有已绑定技能才可列入。
    pub skills: Vec<Uuid>,
    pub forget_ticks: u32,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdventureFrame {
    pub learned: BTreeMap<Uuid, BTreeSet<Uuid>>,
    pub points: BTreeMap<Uuid, u32>,
    pub effects: BTreeMap<Uuid, Vec<StatusInstance>>,
    pub projectiles: Vec<Projectile>,
    pub targets: BTreeMap<Uuid, Uuid>,
    // 不向外发布失视目标的位置。只记录实际承受伤害与过期时刻。
    pub(super) threat: BTreeMap<(Uuid, Uuid), (u64, u64)>,
}
impl CombatSession {
    pub fn start_adventure(
        map: &StaticMap,
        zone: &str,
        members: Vec<Combatant>,
        table: Vec<MeleeSkill>,
        passage: Option<NarrowPassage>,
        setup: ProgressionSetup,
        rules: AdventureRules,
    ) -> Result<Self> {
        if members.len() > 16
            || table.len() > 256
            || rules.effects.len() > 128
            || rules.brains.len() > 16
            || rules.trees.len() > 16
            || rules.skills.len() > 256
            || setup.items.len() > 256
            || setup.characters.len() > 16
            || setup.gear_rules.len() > 256
            || setup.rewards.len() > 16
            || members
                .iter()
                .any(|m| m.skills.len() > 32 || m.member.actor_id.len() > 64)
            || setup
                .characters
                .iter()
                .any(|c| c.inventory.len() > 256 || c.equipment.len() > 3)
            || setup.rewards.iter().any(|r| r.loot.len() > 32)
            || rules.skills.values().any(|s| s.effects.len() > 8)
            || rules.brains.values().any(|b| b.skills.len() > 32)
        {
            return Err(INVALID);
        }
        // source_hash 包含工程、固定快照、入口及各文档身份，角色和运行规则另行绑定。
        let identity = crate::motion_snapshot::digest(
            &serde_json::to_value((
                "combat-adventure/1",
                map.source_hash(),
                zone,
                &members,
                &table,
                &passage,
                &setup,
                &rules,
            ))
            .map_err(|_| INVALID)?,
        )
        .map_err(|_| INVALID)?;
        let mut game = Self::bind_progression(map, zone, members, table, passage, setup)?;
        rules.validate(&game)?;
        game.abilities = rules;
        game.domain = Some(identity);
        game.refresh_initial_points()?;
        Ok(game)
    }
    fn refresh_initial_points(&mut self) -> Result<()> {
        for (&id, tree) in &self.abilities.trees {
            let level = self.frame.progression.as_ref().ok_or(INVALID)?.characters[&id].level;
            let learned = self.frame.adventure.learned.entry(id).or_default();
            self.frame
                .adventure
                .points
                .insert(id, tree.points(level, learned)?);
        }
        Ok(())
    }
    pub(super) fn projectile(&self, id: Uuid) -> Option<ProjectileSpec> {
        self.abilities.skills.get(&id)?.projectile
    }
}

impl AdventureRules {
    fn validate(&self, game: &CombatSession) -> Result<()> {
        let state = game.frame.progression.as_ref().ok_or(INVALID)?;
        for (id, tree) in &self.trees {
            let b = game.roster.get(id).ok_or(INVALID)?;
            if b.automatic.is_some()
                || !state.characters.contains_key(id)
                || tree
                    .nodes()
                    .keys()
                    .any(|k| !game.skills.contains_key(k) || b.skills.contains(k))
            {
                return Err(INVALID);
            }
        }
        for (key, e) in &self.effects {
            e.validate()?;
            if *key != e.id {
                return Err(INVALID);
            }
        }
        let mut modes = BTreeMap::new();
        for (id, behavior) in &self.skills {
            if !game.skills.contains_key(id) || behavior.effects.len() > 8 {
                return Err(INVALID);
            }
            if let Some(p) = behavior.projectile {
                if !(1..=128000).contains(&p.speed_mm)
                    || !(1..=200).contains(&p.radius_mm)
                    || !(1..=3600).contains(&p.lifetime)
                {
                    return Err(INVALID);
                }
            }
            let mut seen = BTreeSet::new();
            for link in &behavior.effects {
                if !seen.insert(link.effect)
                    || !self.effects.contains_key(&link.effect)
                    || modes
                        .insert(link.effect, link.mode)
                        .is_some_and(|old| old != link.mode)
                {
                    return Err(INVALID);
                }
            }
        }
        for (id, brain) in &self.brains {
            let b = game.roster.get(id).ok_or(INVALID)?;
            if !b.automatic.is_some_and(|s| brain.skills.contains(&s))
                || brain.skills.len() > 32
                || !(1..=3600).contains(&brain.forget_ticks)
                || brain.skills.iter().any(|s| !b.skills.contains(s))
                || brain.skills.iter().collect::<BTreeSet<_>>().len() != brain.skills.len()
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }
}

impl Turn {
    pub(super) fn learn(&mut self, game: &CombatSession, id: Uuid, skill: Uuid) -> Result<()> {
        let tree = game.abilities.trees.get(&id).ok_or(BAD_ORDER)?;
        let level = self.progression.as_ref().ok_or(INVALID)?.characters[&id].level;
        let learned = self.adventure.learned.get_mut(&id).ok_or(INVALID)?;
        match tree.learn(level, learned, skill) {
            Ok(remaining) => {
                self.adventure.points.insert(id, remaining);
                self.events.push(CombatEvent::Learned {
                    actor: id,
                    skill,
                    remaining,
                });
                self.hold(id, [0.; 2]);
            }
            Err(LearnError::InvalidState) => return Err(INVALID),
            Err(reason) => self.events.push(CombatEvent::Refused {
                actor: id,
                reason: CombatRefusal::Learn(reason),
            }),
        }
        Ok(())
    }

    pub(super) fn recalculate_points(&mut self, game: &CombatSession) -> Result<()> {
        for (&id, tree) in &game.abilities.trees {
            let level = self.progression.as_ref().ok_or(INVALID)?.characters[&id].level;
            let points = tree.points(level, &self.adventure.learned[&id])?;
            self.adventure.points.insert(id, points);
        }
        Ok(())
    }
}
