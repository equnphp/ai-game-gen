//! 三人职业编队。固定步驱动，存档只重演输入，不能从 UI 或模型直接指定治疗结果。
use super::*;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Formation {
    pub leader: u16,
    pub vanguard: u16,
    pub medic: u16,
    guard_ready: u32,
    aid_ready: u32,
    pub guarded: Option<(u16, u32)>,
    pub healed: Option<(u16, u32)>,
}
impl Formation {
    pub(super) fn build(r: &Rules) -> Result<Option<Self>> {
        if r.squad != Some(4) {
            return Ok(None);
        }
        // 配置顺序可以变化，同一快照中的职业只依赖稳定 ID。
        let group = r.actors.iter().filter(|a| a.team == 1);
        let leader = group
            .clone()
            .find(|a| matches!(a.role, Role::Player { slot: 0 }))
            .ok_or(BAD)?
            .id;
        let mut escorts: Vec<_> = group
            .clone()
            .filter_map(|a| match a.role {
                Role::Partner { leader: id } if id == leader => Some(a.id),
                _ => None,
            })
            .collect();
        if group.count() != 3 || escorts.len() != 2 {
            return Err(BAD);
        }
        escorts.sort_unstable();
        Ok(Some(Self {
            leader,
            vanguard: escorts[0],
            medic: escorts[1],
            guard_ready: 0,
            aid_ready: 0,
            guarded: None,
            healed: None,
        }))
    }
}
impl State {
    // 前卫在可见的近距离为队友格挡一次。多个攻击者同帧命中时依既有射线顺序消耗。
    pub(super) fn protect(&mut self, target: u16, amount: u32) -> u32 {
        let Some(team) = &self.party else {
            return amount;
        };
        if self.tick < team.guard_ready
            || amount < 2
            || (target != team.leader && target != team.medic)
        {
            return amount;
        }
        let guard = &self.bodies[&team.vanguard];
        if guard.hp == 0 || !self.visible(guard.position, self.bodies[&target].position, 2100) {
            return amount;
        }
        let team = self.party.as_mut().unwrap();
        // 只消费上一提交帧的远征成长。每满百点经验缩短两步，满级仍保留七十步间隔。
        let level = u32::from(self.bonus.min(50)) / 5;
        team.guard_ready = self.tick + 90 - 2 * level;
        team.guarded = Some((target, self.tick));
        amount - amount / 2
    }

    // 医师只救治视线内低于七成生命的伙伴，按生命比例、稳定编号依次选择。
    pub(super) fn treat(&mut self, r: &Rules) {
        let Some(team) = &self.party else { return };
        let medic = &self.bodies[&team.medic];
        if self.complete || medic.hp == 0 || self.tick < team.aid_ready {
            return;
        }
        let patient = r
            .actors
            .iter()
            .filter(|a| a.id == team.leader || a.id == team.vanguard)
            .filter_map(|a| {
                let b = &self.bodies[&a.id];
                let (hp, full) = (u32::from(b.hp), u32::from(a.hp));
                (hp > 0 && hp * 10 < full * 7 && self.visible(medic.position, b.position, 3400))
                    .then_some((a.id, hp, full))
            })
            .min_by(|a, b| (a.1 * b.2).cmp(&(b.1 * a.2)).then(a.0.cmp(&b.0)));
        let Some((id, hp, full)) = patient else {
            return;
        };
        // 已结算的队伍等级使治疗从上限的 20% 逐级成长到 30%，不写入新的经验账本。
        let level = u32::from(self.bonus.min(50)) / 5;
        let restored = (full * (20 + level)).div_ceil(100);
        self.bodies.get_mut(&id).unwrap().hp = (hp + restored).min(full) as u16;
        let team = self.party.as_mut().unwrap();
        team.aid_ready = self.tick + 240;
        team.healed = Some((id, self.tick));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn party() -> (Rules, State) {
        let mut rules = Rules {
            squad: Some(4),
            arena_xp: None,
            width: 7,
            open: vec![true; 49],
            memory: 120,
            respawn: None,
            score_limit: None,
            checkpoints: vec![],
            actors: vec![],
        };
        for (id, x) in [(3, 3500), (1, 1500), (2, 2500)] {
            rules.actors.push(Actor {
                id,
                team: 1,
                role: if id == 1 {
                    Role::Player { slot: 0 }
                } else {
                    Role::Partner { leader: 1 }
                },
                spawn: [x, 1500],
                hp: 100,
                sight: 4000,
                hearing: 1000,
                speed: 50,
                power: 10,
                cooldown: 10,
            });
        }
        let s = State::start(&rules).unwrap();
        (rules, s)
    }
    #[test]
    fn party_intercepts_once_and_heals_the_lowest_ratio_without_reviving() {
        let (r, mut s) = party();
        assert_eq!(s.protect(1, 25), 13);
        assert_eq!(s.protect(1, 25), 25);
        s.bodies.get_mut(&1).unwrap().hp = 40;
        s.bodies.get_mut(&2).unwrap().hp = 30;
        s.treat(&r);
        assert_eq!(s.bodies[&2].hp, 50);
        s.tick = 239;
        s.treat(&r);
        assert_eq!(s.bodies[&1].hp, 40);
        s.tick = 240;
        s.bodies.get_mut(&1).unwrap().hp = 0;
        s.treat(&r);
        assert_eq!(s.bodies[&1].hp, 0);
        assert_eq!(s.bodies[&2].hp, 70);
        s.tick = 480;
        s.bodies.get_mut(&3).unwrap().hp = 0;
        s.bodies.get_mut(&2).unwrap().hp = 1;
        s.treat(&r);
        assert_eq!(s.bodies[&2].hp, 1);
    }
    #[test]
    fn only_earned_expedition_levels_improve_aid_and_guard() {
        let mut log = crate::gameplay::expedition::Expedition::default();
        for scene in 0..=11 {
            assert!(log.record(scene, 0, 100));
            assert!(!log.record(scene, 0, 100));
            let (r, mut s) = party();
            s.bonus = log.bonus();
            let level = (scene + 1).min(10);
            s.bodies.get_mut(&1).unwrap().hp = 40;
            s.treat(&r);
            assert_eq!(s.bodies[&1].hp, 60 + level);
            assert_eq!(s.protect(1, 10), 5);
            s.tick = 89 - 2 * u32::from(level);
            assert_eq!(s.protect(1, 10), 10);
            s.tick += 1;
            assert_eq!(s.protect(1, 10), 5);
        }
    }
    #[test]
    fn roles_cannot_operate_across_a_wall_or_without_their_owner() {
        let (mut r, _) = party();
        r.actors[2].spawn = [2500, 3500];
        r.open[7 + 2] = false;
        r.open[14 + 2] = false;
        let mut s = State::start(&r).unwrap();
        s.bodies.get_mut(&1).unwrap().hp = 5;
        s.treat(&r);
        assert_eq!(s.bodies[&1].hp, 5);
        assert_eq!(s.protect(1, 25), 25);
        r.actors.pop();
        assert!(State::start(&r).is_err());
    }
}
