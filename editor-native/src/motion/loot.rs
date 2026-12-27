//! 归属只比较同一步的有效伤害，所有受击都完成后再统一发奖。死亡足点取自删除前的运动世界。
use super::*;

#[derive(Clone, Copy)]
pub(in super::super) struct Credit {
    pub actor: Uuid,
    pub serial: u64,
    pub damage: u32,
}

impl Credit {
    pub(in super::super) fn beats(self, other: Self) -> bool {
        self.damage > other.damage
            || (self.damage == other.damage
                && (self.actor, self.serial) < (other.actor, other.serial))
    }
}

impl Turn {
    pub(in super::super) fn reward_deaths(
        &mut self,
        game: &CombatSession,
        credits: Vec<(Uuid, Credit)>,
    ) -> Result<()> {
        let Some(rules) = &game.rules else {
            return Ok(());
        };
        for (victim, credit) in credits {
            let Some(reward) = rules.rewards.get(&victim) else {
                continue;
            };
            let state = Arc::make_mut(self.progression.as_mut().ok_or(BROKEN)?);
            let position = self
                .world
                .actors
                .get(&victim)
                .ok_or(BROKEN)?
                .body
                .position();
            let id = ReceiptId {
                run: game.crowd.run,
                tick: self.tick,
                source: victim,
                ordinal: 0,
            };
            let killer = credit.actor;
            let mut earned = 0;
            if let Some(c) = state.characters.get_mut(&killer) {
                // 先算剩余额度，避免极大经验相加溢出。即使互杀也只更新成长，不触碰生命。
                let left = rules.growth[&killer]
                    .max_xp()
                    .checked_sub(c.xp)
                    .ok_or(BROKEN)?;
                earned = reward.xp.min(left);
                c.xp += earned;
                rules.refresh(killer, game.roster[&killer].stats, c)?;
            }
            for (i, &grant) in reward.loot.iter().enumerate() {
                let key = ReceiptId {
                    ordinal: 1 + i as u16,
                    ..id
                };
                if state.ground.len() >= MAX_DROPS
                    || state
                        .ground
                        .insert(key, GroundDrop { position, grant })
                        .is_some()
                {
                    return Err(BROKEN);
                }
            }
            let receipt = DefeatReceipt {
                id,
                position,
                killer,
                serial: credit.serial,
                damage: credit.damage,
                xp_granted: earned,
                drops: reward.loot.len() as u16,
            };
            if state.settlements.insert(victim, receipt).is_some() {
                return Err(BROKEN);
            }
            self.events.push(CombatEvent::Reward(receipt));
        }
        Ok(())
    }
}
