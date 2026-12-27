//! 运动完成后先采样所有有效接触，再按同一份防御状态判定，最后统一结算伤害和移除实体。
use super::*;

#[derive(Default)]
struct Impact {
    credit: Option<progression::Credit>,
    damage: u32,
    stun: u32,
    distance: u32,
    push: Option<Impulse>,
}

fn faces(from: Point, to: Point, heading: f64, half: u16) -> bool {
    if half == 180 {
        return true;
    }
    let bearing = (to[0] - from[0]).atan2(to[1] - from[1]);
    let offset = bearing - heading;
    offset.sin().atan2(offset.cos()).abs() <= f64::from(half).to_radians()
}

impl Turn {
    pub(super) fn can_reach(
        &self,
        game: &CombatSession,
        actor: Uuid,
        target: Uuid,
        skill: MeleeSkill,
    ) -> bool {
        let a = &self.world.actors[&actor];
        let b = &self.world.actors[&target];
        let p = a.body.position();
        let q = b.body.position();
        game.crowd
            .sight
            .can_approach(p, q, a.radius + skill.reach_mm + b.radius)
            && a.body.attack_clear(q)
            && b.body.attack_clear(p)
    }

    fn contact(&self, game: &CombatSession, id: Uuid) -> Option<StrikeFrame> {
        let action = self.fighters[&id].action?;
        if action.target_lost || action.phase != StrikePhase::Active || action.contact.is_some() {
            return None;
        }
        let a = self.world.actors.get(&id)?;
        let b = self.world.actors.get(&action.target)?;
        let skill = MeleeSkill {
            reach_mm: action.reach_mm,
            ..game.skills[&action.skill]
        };
        // 扇形覆盖自身半径和伸出的距离，末端另与目标实心圆相交，不重复膨胀。
        if self.can_reach(game, id, action.target, skill)
            && touches_sector(
                a.body.position(),
                action.heading,
                a.radius + skill.reach_mm,
                skill.half_angle_deg,
                b.body.position(),
                b.radius,
            )
        {
            Some(action)
        } else {
            None
        }
    }

    fn defend(&mut self, game: &CombatSession, id: Uuid, action: StrikeFrame) -> CombatContact {
        let target = action.target;
        let f = self.fighters.get_mut(&target).unwrap();
        if self.tick < f.protected_until {
            return CombatContact::Protected;
        }
        let stats = game.roster[&target].stats;
        let b = &self.world.actors[&target];
        if f.blocking
            && game.skills[&action.skill].blockable
            && f.stamina >= stats.block_cost
            && faces(
                b.body.position(),
                self.world.actors[&id].body.position(),
                b.heading,
                stats.block_half_angle_deg,
            )
        {
            f.stamina -= stats.block_cost;
            return CombatContact::Blocked;
        }
        CombatContact::Hit
    }

    pub(super) fn resolve(&mut self, game: &CombatSession) -> Result<()> {
        // BTreeMap 的实例顺序只用于分配有限格挡体力和并列击退，不偏袒先入场者。
        let pairs = self
            .world
            .actors
            .keys()
            .filter_map(|&id| self.contact(game, id).map(|a| (id, a)))
            .collect::<Vec<_>>();
        let mut impacts = BTreeMap::<Uuid, Impact>::new();
        for (id, action) in pairs {
            let skill = game.skills[&action.skill];
            let target = action.target;
            let result = self.defend(game, id, action);
            self.fighters
                .get_mut(&id)
                .unwrap()
                .action
                .as_mut()
                .unwrap()
                .contact = Some(result);
            let damage = if result == CombatContact::Hit {
                action
                    .power
                    .saturating_sub(self.stats(game, target).defense)
                    .max(1)
            } else {
                0
            };
            self.events.push(CombatEvent::Contact {
                actor: id,
                serial: action.serial,
                target,
                result,
                damage,
            });
            if damage == 0 {
                continue;
            }
            let impact = impacts.entry(target).or_default();
            impact.damage = impact.damage.checked_add(damage).ok_or(INVALID)?;
            let hit = progression::Credit {
                actor: id,
                serial: action.serial,
                damage,
            };
            if impact.credit.is_none_or(|prev| hit.beats(prev)) {
                impact.credit = Some(hit)
            }
            impact.stun = impact.stun.max(skill.hitstun);
            if skill.knockback_mm > impact.distance {
                // 同步多击只使用最强的一次位移，防止叠加后超出固定步扫掠预算。
                let p = self.world.actors[&id].body.position();
                let q = self.world.actors[&target].body.position();
                let k = f64::from(skill.knockback_mm) / (q[0] - p[0]).hypot(q[1] - p[1]);
                impact.push = Some(Impulse {
                    source: id,
                    serial: action.serial,
                    expected_mm: skill.knockback_mm,
                    delta: [(q[0] - p[0]) * k, (q[1] - p[1]) * k],
                });
                impact.distance = skill.knockback_mm;
            }
        }
        let mut dead = BTreeSet::new();
        let mut credits = Vec::new();
        for (id, impact) in impacts {
            let credit = impact.credit.ok_or(INVALID)?;
            if self.take_hit(game, id, impact)? {
                credits.push((id, credit));
                dead.insert(id);
            }
        }
        if !dead.is_empty() {
            self.reward_deaths(game, credits)?;
            self.remove_defeated(&dead)
        }
        Ok(())
    }

    fn take_hit(&mut self, game: &CombatSession, id: Uuid, impact: Impact) -> Result<bool> {
        let end = |duration: u32| {
            self.tick
                .checked_add(1 + u64::from(duration))
                .ok_or(LIMIT_REACHED)
        };
        let f = self.fighters.get_mut(&id).unwrap();
        f.hp = f.hp.saturating_sub(impact.damage);
        f.blocking = false;
        if f.hp == 0 {
            f.action = None;
            f.impulse = None;
            f.stunned_until = 0;
            f.protected_until = 0;
            self.events.push(CombatEvent::Death { actor: id });
            return Ok(true);
        }
        f.protected_until = end(game.roster[&id].stats.protection_ticks)?;
        if let Some(a) = f.action {
            // 不可打断的招式仍扣生命，存活时保留已承诺的动作和位置。
            if !game.skills[&a.skill].interruptible {
                return Ok(false);
            }
            self.events.push(CombatEvent::Interrupted {
                actor: id,
                serial: a.serial,
            });
            f.action = None;
        }
        f.stunned_until = f.stunned_until.max(end(impact.stun)?);
        if impact.distance > 0 {
            f.impulse = impact.push
        }
        self.hold(id, [0.; 2]);
        Ok(false)
    }

    fn remove_defeated(&mut self, dead: &BTreeSet<Uuid>) {
        for &id in dead {
            self.world.release(id);
            self.world.actors.remove(&id);
        }
        let mut release = Vec::new();
        for (&id, a) in &mut self.world.actors {
            if a.encounter.is_some_and(|e| dead.contains(&e.other)) {
                a.encounter = None;
                a.waited = 0;
                a.plan = None;
                a.body.stop();
            }
            let f = self.fighters.get_mut(&id).unwrap();
            if let Some(action) = &mut f.action
                && !action.target_lost
                && dead.contains(&action.target)
            {
                if action.contact.is_none() && action.phase != StrikePhase::Recovery {
                    self.events.push(CombatEvent::TargetLost {
                        actor: id,
                        serial: action.serial,
                    });
                }
                action.target_lost = true;
            }
            match &mut a.behavior {
                CrowdBehavior::Guard { target, patrol }
                    if target.is_some_and(|k| dead.contains(&k)) =>
                {
                    *target = None;
                    patrol.end_chase();
                    a.failed_investigation = None;
                    a.abandon(CrowdStatus::Idle);
                    release.push(id);
                }
                CrowdBehavior::Follow { target, .. } if dead.contains(target) => {
                    a.abandon(CrowdStatus::TargetLost);
                    release.push(id);
                }
                _ => {}
            }
        }
        for id in release {
            self.world.release(id)
        }
    }
}
