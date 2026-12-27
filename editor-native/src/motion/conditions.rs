//! 状态命中后延迟到下一步。每步先结算已有状态，再处理新申请，避免同帧顺序影响攻防。
use super::*;
use crate::motion_snapshot::{EffectKind, StatBonus};

impl Turn {
    pub(super) fn prepare_effects(&mut self, game: &CombatSession) -> Result<()> {
        self.adventure.effects.retain(|_, list| {
            list.retain(|s| s.active.until > self.tick);
            !list.is_empty()
        });
        for (&id, list) in &self.adventure.effects {
            let cap = self.stats(game, id).max_hp;
            let f = self.fighters.get_mut(&id).ok_or(INVALID)?;
            for s in list {
                let rule = game.abilities.effects[&s.effect];
                if !s.active.active(self.tick) {
                    continue;
                }
                match rule.kind {
                    EffectKind::Stun => {
                        if f.action
                            .is_some_and(|a| !game.skills[&a.skill].interruptible)
                        {
                            continue;
                        }
                        if let Some(a) = f.action.take() {
                            self.events.push(CombatEvent::Interrupted {
                                actor: id,
                                serial: a.serial,
                            });
                        }
                        f.stunned_until = f.stunned_until.max(s.active.until);
                    }
                    EffectKind::Regeneration => {
                        let amount = s.pulse(rule, self.tick).min(cap - f.hp);
                        if amount > 0 {
                            f.hp += amount;
                            self.events.push(CombatEvent::Pulse {
                                actor: id,
                                source: s.active.source,
                                serial: s.active.serial,
                                effect: s.effect,
                                healing: true,
                                amount,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub(super) fn queue_effects(
        &mut self,
        game: &CombatSession,
        source: Uuid,
        recipient: Uuid,
        serial: u64,
        skill: Uuid,
        trigger: EffectTrigger,
    ) {
        if let Some(spec) = game.abilities.skills.get(&skill) {
            for &link in spec.effects.iter().filter(|e| e.trigger == trigger) {
                self.pending.push((recipient, source, serial, link));
            }
        }
    }

    pub(super) fn publish_effects(&mut self, game: &CombatSession) -> Result<()> {
        self.adventure
            .effects
            .retain(|id, _| self.fighters[id].hp > 0);
        for (recipient, source, serial, link) in self.pending.drain(..) {
            if self.fighters[&recipient].hp == 0 {
                continue;
            }
            let def = game.abilities.effects[&link.effect];
            let list = self.adventure.effects.entry(recipient).or_default();
            let same = list.iter().position(|s| s.effect == link.effect);
            let index = if link.mode == StackMode::Independent {
                None
            } else {
                same
            };
            let old = index.map(|i| list[i].active);
            let mut active = def.apply(
                old.filter(|_| link.mode == StackMode::Stack),
                source,
                serial,
                self.tick,
            )?;
            if link.mode == StackMode::Refresh
                && let Some(previous) = old
            {
                // 续期保留最初来源和周期相位，避免不断刷新导致持续效果永远不触发。
                active = crate::motion_snapshot::ActiveEffect {
                    starts: active.starts,
                    until: active.until,
                    ..previous
                };
            }
            let pulse_start = index
                .filter(|_| matches!(link.mode, StackMode::Refresh | StackMode::Stack))
                .map_or(active.starts, |i| list[i].pulse_start);
            let status = StatusInstance {
                effect: link.effect,
                active,
                pulse_start,
            };
            if let Some(i) = index {
                list[i] = status;
            } else if list.len() < 64 {
                list.push(status);
            } else {
                self.events.push(CombatEvent::EffectFull {
                    actor: recipient,
                    effect: link.effect,
                });
                continue;
            }
            self.events.push(CombatEvent::Effect {
                actor: recipient,
                status,
            });
        }
        Ok(())
    }

    fn modified_stats(&self, game: &CombatSession, id: Uuid, damage: u32) -> StatBonus {
        let mut base = self.stats(game, id);
        let (mut atk, mut def) = (
            i64::from(base.attack) + i64::from(damage),
            i64::from(base.defense),
        );
        let (mut attack_rate, mut defense_rate) = (10000i64, 10000i64);
        for s in self.adventure.effects.get(&id).into_iter().flatten() {
            if !s.active.active(self.tick) {
                continue;
            }
            let e = game.abilities.effects[&s.effect];
            let n = i64::from(e.magnitude) * i64::from(s.active.stacks);
            match e.kind {
                EffectKind::AttackRate => attack_rate += n,
                EffectKind::DefenseRate => defense_rate += n,
                EffectKind::AttackUp => atk += n,
                EffectKind::Weaken => atk -= n,
                EffectKind::DefenseUp => def += n,
                EffectKind::ArmorBreak => def -= n,
                _ => {}
            }
        }
        // 每人至多 64 个实例，每个至多 16 层，每层 10 万，i64 可完整容纳乘积。
        base.attack = (atk * attack_rate / 10000).clamp(1, 2_000_000) as u32;
        base.defense = (def * defense_rate / 10000).clamp(0, 1_000_000) as u32;
        base
    }

    pub(super) fn defense(&self, game: &CombatSession, id: Uuid) -> u32 {
        self.modified_stats(game, id, 0).defense
    }
    pub(super) fn adjusted(&self, game: &CombatSession, id: Uuid, key: Uuid) -> Result<MeleeSkill> {
        let mut skill = game.effective_skill(self.progression.as_deref(), id, game.skills[&key])?;
        skill.damage = self
            .modified_stats(game, id, game.skills[&key].damage)
            .attack;
        Ok(skill)
    }
}
