//! 所有请求先在候选状态校验。非法批次整步丢弃，正常玩法中的冷却等拒绝仍允许时间流动。
use super::*;

impl Turn {
    pub(super) fn prepare(
        &mut self,
        game: &CombatSession,
        commands: &[CombatCommand],
    ) -> Result<()> {
        if commands.len() > self.fighters.len() {
            return Err(BAD_ORDER);
        }
        let mut orders = BTreeMap::new();
        for cmd in commands {
            let Some(binding) = game.roster.get(&cmd.id) else {
                return Err(BAD_ORDER);
            };
            if binding.automatic.is_some() || orders.insert(cmd.id, &cmd.order).is_some() {
                return Err(BAD_ORDER);
            }
            match &cmd.order {
                CombatOrder::Item(order) => order.check(game, cmd.id)?,
                CombatOrder::Learn(_) if !game.abilities.trees.contains_key(&cmd.id) => {
                    return Err(BAD_ORDER);
                }
                CombatOrder::Strike {
                    target,
                    skill,
                    heading,
                } => {
                    if !heading.is_finite()
                        || (!binding.skills.contains(skill)
                            && !game
                                .abilities
                                .trees
                                .get(&cmd.id)
                                .is_some_and(|t| t.nodes().contains_key(skill)))
                        || !game
                            .roster
                            .get(target)
                            .is_some_and(|t| t.stats.team != binding.stats.team)
                    {
                        return Err(BAD_ORDER);
                    }
                }
                CombatOrder::Defend { heading } if !heading.is_finite() => return Err(BAD_ORDER),
                CombatOrder::Move(CrowdBehavior::Guard { .. }) => return Err(BAD_ORDER),
                // 忙碌或硬直只拒绝合法玩法请求，不能掩盖整批输入中的坏坐标或引用。
                CombatOrder::Move(behavior) => {
                    if let Some(actor) = self.world.actors.get(&cmd.id) {
                        actor.validate(cmd.id, behavior, &self.world.actors)?;
                    }
                }
                _ => {}
            }
        }
        // 先结束上一帧已到期的动作，避免过期的不可打断招式额外抵消一帧眩晕。
        for &id in game.roster.keys() {
            self.elapse(game, id)?;
        }
        self.prepare_effects(game)?;
        self.choose_enemies(game)?;
        for (&id, binding) in &game.roster {
            let cmd = orders.get(&id).copied();
            let f = &self.fighters[&id];
            if f.hp == 0 {
                if cmd.is_some() {
                    self.refuse(id, CombatRefusal::Dead)
                }
                continue;
            }
            if f.action.is_some() || self.tick < f.stunned_until || f.impulse.is_some() {
                let reason = if f.action.is_some() {
                    CombatRefusal::Busy
                } else {
                    CombatRefusal::Stunned
                };
                let delta = self
                    .fighters
                    .get_mut(&id)
                    .unwrap()
                    .impulse
                    .take()
                    .map(|p| p.delta)
                    .unwrap_or([0.; 2]);
                self.hold(id, delta);
                if cmd.is_some() {
                    self.refuse(id, reason)
                }
                continue;
            }
            if let Some(order) = cmd {
                self.issue(game, id, order)?;
            } else if let Some(skill) = binding.automatic {
                self.auto_strike(game, id, skill)?
            }
        }
        Ok(())
    }

    fn elapse(&mut self, game: &CombatSession, id: Uuid) -> Result<()> {
        let caps = self.stats(game, id);
        let f = self.fighters.get_mut(&id).unwrap();
        if f.hp == 0 {
            return Ok(());
        }
        let s = game.roster[&id].stats;
        f.blocking = false;
        recover(&mut f.hp, &mut f.hp_rem, caps.max_hp, s.hp_regen_per_second);
        recover(
            &mut f.stamina,
            &mut f.stamina_rem,
            caps.max_stamina,
            s.stamina_regen_per_second,
        );
        if let Some(a) = f.action {
            let elapsed = self.tick.checked_sub(a.started).ok_or(LIMIT_REACHED)?;
            let phase = game.skills[&a.skill].phase(elapsed);
            if a.phase == StrikePhase::Active
                && phase != Some(StrikePhase::Active)
                && !a.launched
                && !a.target_lost
                && a.contact.is_none()
            {
                self.events.push(CombatEvent::Missed {
                    actor: id,
                    serial: a.serial,
                });
            }
            f.action = phase.map(|phase| StrikeFrame { phase, ..a });
        }
        Ok(())
    }

    pub(super) fn hold(&mut self, id: Uuid, delta: Point) {
        self.world.release(id);
        let actor = self.world.actors.get_mut(&id).unwrap();
        actor.body.stop();
        actor.plan = None;
        actor.encounter = None;
        actor.waited = 0;
        actor.status = CrowdStatus::Idle;
        // 保留守卫的巡逻路线和感知记忆，已取消的摇杆或旧移动目标则不允许自动复活。
        if !matches!(actor.behavior, CrowdBehavior::Guard { .. }) {
            actor.behavior = CrowdBehavior::Idle
        }
        self.forced.insert(id, delta);
    }

    fn refuse(&mut self, actor: Uuid, reason: CombatRefusal) {
        self.events.push(CombatEvent::Refused { actor, reason });
    }

    fn issue(&mut self, game: &CombatSession, id: Uuid, order: &CombatOrder) -> Result<()> {
        match order {
            CombatOrder::Learn(skill) => self.learn(game, id, *skill)?,
            CombatOrder::Item(item) => {
                if let Some(reason) = self.item_order(game, id, *item)? {
                    self.refuse(id, CombatRefusal::Item(reason))
                }
            }
            CombatOrder::Move(behavior) => self.world.apply(&[CrowdCommand::Assign {
                id,
                behavior: behavior.clone(),
            }])?,
            CombatOrder::Defend { heading } => {
                if game.roster[&id].stats.block_half_angle_deg == 0 {
                    self.refuse(id, CombatRefusal::NoDefense)
                } else {
                    self.hold(id, [0.; 2]);
                    self.world.actors.get_mut(&id).unwrap().heading = *heading;
                    self.fighters.get_mut(&id).unwrap().blocking = true;
                }
            }
            CombatOrder::Strike {
                skill,
                target,
                heading,
            } => {
                if !game.roster[&id].skills.contains(skill)
                    && !self
                        .adventure
                        .learned
                        .get(&id)
                        .is_some_and(|set| set.contains(skill))
                {
                    self.refuse(id, CombatRefusal::Locked);
                    return Ok(());
                }
                let adjusted = self.adjusted(game, id, *skill)?;
                if self.fighters[target].hp == 0 {
                    self.refuse(id, CombatRefusal::TargetLost)
                } else if let Some(reason) = self.cost_check(id, adjusted) {
                    self.refuse(id, reason)
                } else {
                    self.launch(game, id, adjusted, *target, *heading)?
                }
            }
        }
        Ok(())
    }

    pub(super) fn cost_check(&self, id: Uuid, skill: MeleeSkill) -> Option<CombatRefusal> {
        let f = &self.fighters[&id];
        if f.ready_at.get(&skill.id).is_some_and(|&at| self.tick < at) {
            Some(CombatRefusal::Cooldown)
        } else if f.stamina < skill.stamina {
            Some(CombatRefusal::Exhausted)
        } else {
            None
        }
    }

    fn launch(
        &mut self,
        game: &CombatSession,
        id: Uuid,
        skill: MeleeSkill,
        target: Uuid,
        heading: f64,
    ) -> Result<()> {
        // 前摇也占用弹体名额。容量不足时，在扣体力和启动冷却前拒绝。
        if game.projectile(skill.id).is_some() {
            let reserved = self
                .fighters
                .values()
                .filter_map(|f| f.action)
                .filter(|a| !a.launched && !a.target_lost && game.projectile(a.skill).is_some())
                .count();
            if self.adventure.projectiles.len() + reserved >= 128 {
                self.refuse(id, CombatRefusal::ProjectileLimit);
                return Ok(());
            }
        }
        self.hold(id, [0.; 2]);
        self.world.actors.get_mut(&id).unwrap().heading = heading;
        let f = self.fighters.get_mut(&id).unwrap();
        let serial = f.serial.checked_add(1).ok_or(LIMIT_REACHED)?;
        f.stamina -= skill.stamina;
        f.ready_at
            .insert(skill.id, skill.ready_tick(self.tick).ok_or(LIMIT_REACHED)?);
        f.serial = serial;
        f.action = Some(StrikeFrame {
            launched: false,
            serial,
            target,
            skill: skill.id,
            heading,
            started: self.tick,
            power: skill.damage,
            reach_mm: skill.reach_mm,
            phase: skill.phase(0).ok_or(INVALID)?,
            contact: None,
            target_lost: false,
        });
        self.queue_effects(game, id, id, serial, skill.id, EffectTrigger::OnCast);
        self.events.push(CombatEvent::Started {
            actor: id,
            serial,
            skill: skill.id,
            target,
        });
        Ok(())
    }

    fn auto_strike(&mut self, game: &CombatSession, id: Uuid, key: Uuid) -> Result<()> {
        let a = &self.world.actors[&id];
        let CrowdBehavior::Guard {
            target: Some(target),
            patrol,
        } = &a.behavior
        else {
            return Ok(());
        };
        let b = &self.world.actors[target];
        let p = a.body.position();
        let q = b.body.position();
        let Some(skill) = self.choose_skill(game, id, *target, key)? else {
            return Ok(());
        };
        if self.cost_check(id, skill).is_none()
            && game.crowd.sight.can_approach(p, q, patrol.sight_mm())
            && self.can_reach(game, id, *target, skill)
        {
            let target = *target;
            // 视线记忆由运动步统一刷新，避免起招时重复推进巡逻状态。
            self.launch(game, id, skill, target, (q[0] - p[0]).atan2(q[1] - p[1]))?;
        }
        Ok(())
    }
}
