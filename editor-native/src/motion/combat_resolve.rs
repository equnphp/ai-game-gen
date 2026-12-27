//! 运动完成后先采样所有有效接触，再按同一份防御状态判定，最后统一结算伤害和移除实体。
use super::*;

#[derive(Default)]
struct Impact {
    by_actor: BTreeMap<Uuid, (u32, u64)>,
    direct: bool,
    damage: u32,
    stun: u32,
    distance: u32,
    push: Option<Impulse>,
}

impl Impact {
    // 同一攻击者一帧中可能有多发命中和周期伤害，按合计有效伤害归属，序号取最小值。
    fn add(&mut self, source: Uuid, serial: u64, damage: u32) -> Result<()> {
        self.damage = self.damage.checked_add(damage).ok_or(INVALID)?;
        let totals = self.by_actor.entry(source).or_insert((0, serial));
        totals.0 = totals.0.checked_add(damage).ok_or(INVALID)?;
        totals.1 = totals.1.min(serial);
        Ok(())
    }
    fn credit(&self) -> Result<progression::Credit> {
        self.by_actor
            .iter()
            .map(|(&actor, &(damage, serial))| progression::Credit {
                actor,
                serial,
                damage,
            })
            .reduce(|a, b| if a.beats(b) { a } else { b })
            .ok_or(INVALID)
    }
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
        if game.projectile(action.skill).is_some()
            || action.target_lost
            || action.phase != StrikePhase::Active
            || action.contact.is_some()
        {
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
                if action.launched {
                    let q = b.body.position();
                    [q[0] - action.heading.sin(), q[1] - action.heading.cos()]
                } else {
                    self.world.actors[&id].body.position()
                },
                b.heading,
                stats.block_half_angle_deg,
            )
        {
            f.stamina -= stats.block_cost;
            return CombatContact::Blocked;
        }
        CombatContact::Hit
    }

    fn poison(&mut self, game: &CombatSession, impacts: &mut BTreeMap<Uuid, Impact>) -> Result<()> {
        for (&target, list) in &self.adventure.effects {
            for s in list {
                let def = game.abilities.effects[&s.effect];
                if def.kind != crate::motion_snapshot::EffectKind::Poison {
                    continue;
                }
                let amount = s.pulse(def, self.tick);
                if amount == 0 {
                    continue;
                }
                let source = s.active.source;
                let serial = s.active.serial;
                impacts
                    .entry(target)
                    .or_default()
                    .add(source, serial, amount)?;
                self.events.push(CombatEvent::Pulse {
                    actor: target,
                    source,
                    serial,
                    effect: s.effect,
                    healing: false,
                    amount,
                });
            }
        }
        Ok(())
    }

    pub(super) fn resolve(
        &mut self,
        game: &CombatSession,
        traces: &BTreeMap<Uuid, movement::Trace>,
    ) -> Result<()> {
        // BTreeMap 的实例顺序只用于分配有限格挡体力和并列击退，不偏袒先入场者。
        let mut pairs = self
            .world
            .actors
            .keys()
            .filter_map(|&id| self.contact(game, id).map(|a| (id, a)))
            .collect::<Vec<_>>();
        let mut impacts = BTreeMap::<Uuid, Impact>::new();
        self.poison(game, &mut impacts)?;
        pairs.extend(self.fly(game, traces)?);
        pairs.sort_by_key(|(id, a)| (*id, a.serial));
        for (id, action) in pairs {
            let skill = game.skills[&action.skill];
            let target = action.target;
            let result = self.defend(game, id, action);
            if let Some(current) = self
                .fighters
                .get_mut(&id)
                .and_then(|f| f.action.as_mut())
                .filter(|a| a.serial == action.serial)
            {
                current.contact = Some(result);
            }
            let damage = if result == CombatContact::Hit {
                action
                    .power
                    .saturating_sub(self.defense(game, target))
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
            impact.add(id, action.serial, damage)?;
            impact.direct = true;
            self.queue_effects(
                game,
                id,
                target,
                action.serial,
                action.skill,
                EffectTrigger::OnHit,
            );
            impact.stun = impact.stun.max(skill.hitstun);
            if skill.knockback_mm > impact.distance {
                // 同步多击只使用最强的一次位移，防止叠加后超出固定步扫掠预算。
                let q = self.world.actors[&target].body.position();
                let p = if action.launched {
                    [q[0] - action.heading.sin(), q[1] - action.heading.cos()]
                } else {
                    self.world.actors[&id].body.position()
                };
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
            let credit = impact.credit()?;
            for (&source, &(amount, _)) in &impact.by_actor {
                self.remember_damage(game, id, source, amount)?;
            }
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
        // 周期伤害本身不新增受击保护、硬直或打断。
        if !impact.direct {
            return Ok(false);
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
        self.adventure
            .targets
            .retain(|id, target| !dead.contains(id) && !dead.contains(target));
        self.adventure
            .threat
            .retain(|(id, source), _| !dead.contains(id) && !dead.contains(source));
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
                && !action.launched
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
