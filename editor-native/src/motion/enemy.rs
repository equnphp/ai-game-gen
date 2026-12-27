//! 敌人只在视野内重新选敌。失去视线后交给原巡逻器调查最后位置，不把仇恨表当作定位器。
use super::*;

impl Turn {
    pub(super) fn choose_enemies(&mut self, game: &CombatSession) -> Result<()> {
        self.adventure.targets.clear();
        self.adventure.threat.retain(|&(guard, source), v| {
            v.1 > self.tick
                && self.world.actors.contains_key(&guard)
                && self.world.actors.contains_key(&source)
        });
        for &id in game.abilities.brains.keys() {
            let Some(a) = self.world.actors.get(&id) else {
                continue;
            };
            let CrowdBehavior::Guard { patrol, .. } = &a.behavior else {
                return Err(INVALID);
            };
            let p = a.body.position();
            let best = self
                .world
                .actors
                .iter()
                .filter_map(|(&other, b)| {
                    let q = b.body.position();
                    if game.roster[&other].stats.team == game.roster[&id].stats.team
                        || !game.crowd.sight.can_approach(p, q, patrol.sight_mm())
                    {
                        return None;
                    }
                    let threat = self.adventure.threat.get(&(id, other)).map_or(0, |v| v.0);
                    Some((other, threat, (q[0] - p[0]).hypot(q[1] - p[1])))
                })
                .min_by(|a, b| {
                    b.1.cmp(&a.1)
                        .then_with(|| a.2.total_cmp(&b.2))
                        .then_with(|| a.0.cmp(&b.0))
                });
            let actor = self.world.actors.get_mut(&id).ok_or(INVALID)?;
            if let CrowdBehavior::Guard { target, .. } = &mut actor.behavior {
                // 保留上次绑定的身份，巡逻器仅在可见时采样其位置，死亡时才能结束调查。
                if let Some((next, _, _)) = best {
                    if *target != Some(next) {
                        actor.body.cancel();
                        actor.plan = None;
                        actor.failed_investigation = None;
                    }
                    *target = Some(next);
                    self.adventure.targets.insert(id, next);
                }
            }
        }
        Ok(())
    }

    pub(super) fn remember_damage(
        &mut self,
        game: &CombatSession,
        target: Uuid,
        actor: Uuid,
        amount: u32,
    ) -> Result<()> {
        if let Some(brain) = game.abilities.brains.get(&target) {
            let until = self
                .tick
                .checked_add(1 + u64::from(brain.forget_ticks))
                .ok_or(LIMIT_REACHED)?;
            let entry = self.adventure.threat.entry((target, actor)).or_default();
            entry.0 = entry
                .0
                .checked_add(u64::from(amount))
                .ok_or(LIMIT_REACHED)?;
            entry.1 = until;
        }
        Ok(())
    }

    pub(super) fn choose_skill(
        &self,
        game: &CombatSession,
        id: Uuid,
        target: Uuid,
        default: Uuid,
    ) -> Result<Option<MeleeSkill>> {
        let Some(brain) = game.abilities.brains.get(&id) else {
            return Ok(Some(self.adjusted(game, id, default)?));
        };
        if self.adventure.targets.get(&id) != Some(&target) {
            return Ok(None);
        }
        for &key in &brain.skills {
            let skill = self.adjusted(game, id, key)?;
            if self.cost_check(id, skill).is_none() && self.can_reach(game, id, target, skill) {
                return Ok(Some(skill));
            }
        }
        Ok(None)
    }
}
