//! 跨玩法章节。出口只能查询已提交的目标事实，客户端不能上报“已通关”。
//! 同一工程可从探索转到战斗再回到原地，已访问区域按本局快照保留。
use super::{Frame, View, arena, duel, platform, sports};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "STORY_RULES";
const LOCKED: &str = "STORY_LOCKED";

// 归档使用幕号与守卫 ID 的稳定排序，不依赖规则里角色的排列顺序。
fn arena_guard_ids(r: &arena::Rules) -> Vec<u16> {
    let mut ids: Vec<_> = r
        .actors
        .iter()
        .filter(|a| a.team == 2 && matches!(a.role, arena::Role::Guard))
        .map(|a| a.id)
        .collect();
    ids.sort_unstable();
    ids
}

fn arena_living(r: &arena::Rules, s: &arena::State) -> u8 {
    arena_guard_ids(r)
        .iter()
        .take(6)
        .enumerate()
        .fold(0, |mask, (i, id)| {
            if s.bodies.get(id).is_some_and(|b| b.hp > 0) {
                mask | (1 << i)
            } else {
                mask
            }
        })
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub scenes: Vec<Scene>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub view: View,
    pub rules: super::Rules,
    pub exits: Vec<Exit>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exit {
    pub goal: Goal,
    /// 空目的地表示本作结局。事实只能由实际达成的出口发放，不允许任意设置。
    pub to: Option<u16>,
    pub requires: Option<u16>,
    pub grant: Option<u16>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Goal {
    CampaignStage(u16),
    TacticsWin(u8),
    ArenaClear,
    ArenaWin(u8),
    OnPlatform(u16),
    ClearPlatform(u16),
    WithPickups { platform: u16, count: u16 },
    HasDoubleJump,
    MatchWin(u8),
    ParkedAt(u16),
    // 城市终点是人行道，安全停车与完成最后一段步行是两个不同目标。
    FootArrived(u16),
    Laps(u32),
    StandingOn(u16),
    DuelWin(u8),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Play {
        scene: u16,
        input: Box<super::Action>,
    },
    Exit {
        scene: u16,
        index: u16,
    },
    Retry {
        scene: u16,
    },
}
#[derive(Clone, Serialize)]
pub struct State {
    pub scene: u16,
    pub current: Box<Frame>,
    pub facts: BTreeSet<u16>,
    pub available: Vec<u16>,
    pub complete: bool,
    pub transitions: u32,
    // 只在有奖励的作品中建立账本。历史作品的帧与回放继续沿用原字节表示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expedition: Option<super::expedition::Expedition>,
    // 外部只能看当前区域。存档重放同一串指令重建休眠帧，不接受客户端替换。
    #[serde(skip)]
    archive: BTreeMap<u16, Arc<Frame>>,
    // 最多 32 幕。只由已校验的出口图派生，禁止写入快照或者从存档注入。
    #[serde(skip)]
    reachable: Arc<[u32; 32]>,
}
impl Goal {
    fn accepts(&self, r: &super::Rules) -> bool {
        use super::Rules::*;
        match (self, r) {
            (Self::CampaignStage(n), Campaign(c)) => {
                c.stage == *n
                    || c.visits.iter().any(|v| v.to == *n)
                    || c.battles.iter().any(|b| b.win == *n || b.loss == *n)
            }
            (Self::TacticsWin(n), Tactics(t)) => t.units.iter().any(|u| u.team == *n),
            (Self::ArenaClear, Arena(a)) => !a.checkpoints.is_empty(),
            (Self::ArenaWin(team), Arena(a)) => {
                a.score_limit.is_some() && a.actors.iter().any(|p| p.team == *team)
            }
            (Self::WithPickups { platform: n, count }, Platform(p)) => {
                *count > 0 && *count == p.pickups && Self::OnPlatform(*n).accepts(r)
            }
            (Self::ClearPlatform(n), Platform(p)) => {
                p.combat.is_some() && Self::OnPlatform(*n).accepts(r)
            }
            (Self::OnPlatform(n), Platform(p)) => p
                .blocks
                .get(*n as usize)
                .is_some_and(|b| !matches!(b.kind, platform::Kind::Stomp | platform::Kind::Spring)),
            (Self::HasDoubleJump, Platform(p)) => p
                .blocks
                .iter()
                .any(|b| b.kind == platform::Kind::DoubleJump),
            (Self::MatchWin(t), Sports(_)) | (Self::DuelWin(t), Duel(_)) => *t < 2,
            (Self::ParkedAt(n), Road(r)) => r.nodes.get(*n as usize).is_some_and(|p| p.safe_stop),
            (Self::FootArrived(n), Road(r)) => {
                r.checkpoints.is_empty()
                    && r.nodes.get(usize::from(*n)).is_some()
                    && r.edges.iter().any(|e| e.to == *n && e.walk)
            }
            (Self::Laps(n), Road(r)) => *n > 0 && !r.checkpoints.is_empty(),
            (Self::StandingOn(n), Assembly(a)) => a.parts.iter().any(|p| p.id == *n),
            _ => false,
        }
    }
    fn reached(&self, f: &Frame) -> bool {
        match (self, f) {
            (Self::CampaignStage(n), Frame::Campaign(c)) => c.stage == *n && c.encounter.is_none(),
            (Self::TacticsWin(n), Frame::Tactics(t)) => t.winner == Some(*n),
            (Self::ArenaClear, Frame::Arena(a)) => a.objectives_met,
            (Self::ArenaWin(team), Frame::Arena(a)) => a.score_winner == Some(*team),
            (Self::WithPickups { platform: n, count }, Frame::Platform(p)) => {
                p.support == Some(usize::from(*n)) && p.collected.len() == usize::from(*count)
            }
            (Self::ClearPlatform(n), Frame::Platform(p)) => {
                p.support == Some(usize::from(*n))
                    && p.battle
                        .as_ref()
                        .is_some_and(|b| b.defeated() == b.enemies.len())
            }
            (Self::OnPlatform(n), Frame::Platform(p)) => p.support == Some(*n as usize),
            (Self::HasDoubleJump, Frame::Platform(p)) => p.double,
            (Self::MatchWin(t), Frame::Sports(s)) => {
                matches!(s.ball, sports::Ball::End)
                    && s.score[*t as usize] > s.score[1 - *t as usize]
            }
            (Self::ParkedAt(n), Frame::Road(s)) => {
                s.node == *n && s.vehicle == *n && !s.driving && s.offset == 0 && s.speed == 0
            }
            (Self::FootArrived(n), Frame::Road(s)) => {
                s.node == *n
                    && !s.driving
                    && s.offset == 0
                    && s.route.is_empty()
                    && s.destination.is_none()
            }
            (Self::Laps(n), Frame::Road(s)) => s.laps >= *n,
            (Self::StandingOn(n), Frame::Assembly(a)) => a.support == Some(*n),
            (Self::DuelWin(n), Frame::Duel(d)) => {
                d.outcome == Some(duel::Outcome::Win(*n as usize))
            }
            _ => false,
        }
    }
}
impl Rules {
    fn reachability(&self) -> Arc<[u32; 32]> {
        let mut masks = [0u32; 32];
        for (i, scene) in self.scenes.iter().enumerate() {
            masks[i] = 1 << i;
            // 先保守地包含所有带条件的边，即使当前还没拿到钥匙，也不能清掉未来能回访的区域。
            for next in scene.exits.iter().filter_map(|e| e.to) {
                masks[i] |= 1 << next;
            }
        }
        for k in 0..self.scenes.len() {
            let indirect = masks[k];
            for row in &mut masks[..self.scenes.len()] {
                if *row & (1 << k) != 0 {
                    *row |= indirect;
                }
            }
        }
        Arc::new(masks)
    }

    fn validate(&self) -> Result<()> {
        if !(1..=32).contains(&self.scenes.len()) {
            return Err(INVALID);
        }
        let mut reachable = BTreeSet::from([0u16]);
        let mut facts = BTreeSet::new();
        for (i, s) in self.scenes.iter().enumerate() {
            if matches!(s.rules, super::Rules::Story(_)) || s.exits.is_empty() || s.exits.len() > 32
            {
                return Err(INVALID);
            }
            for e in &s.exits {
                if !e.goal.accepts(&s.rules)
                    || e.to
                        .is_some_and(|n| n as usize >= self.scenes.len() || n as usize == i)
                {
                    return Err(INVALID);
                }
            }
            s.rules.start()?;
        }
        // 只验证结构可达性。地形上是否能真实达成目标由运行时裁定。
        let mut end = false;
        loop {
            let before = (reachable.len(), facts.len());
            for (i, s) in self.scenes.iter().enumerate() {
                if !reachable.contains(&(i as u16)) {
                    continue;
                }
                for e in &s.exits {
                    if e.requires.is_some_and(|id| !facts.contains(&id)) {
                        continue;
                    }
                    if let Some(to) = e.to {
                        reachable.insert(to);
                    } else {
                        end = true
                    }
                    if let Some(id) = e.grant {
                        facts.insert(id);
                    }
                }
            }
            if before == (reachable.len(), facts.len()) {
                break;
            }
        }
        if !end
            || reachable.len() != self.scenes.len()
            || self
                .scenes
                .iter()
                .flat_map(|s| &s.exits)
                .any(|e| e.requires.is_some_and(|id| !facts.contains(&id)))
        {
            return Err(INVALID);
        }
        Ok(())
    }
}
impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        r.validate()?;
        let mut state = Self {
            scene: 0,
            current: Box::new(r.scenes[0].rules.start()?),
            facts: BTreeSet::new(),
            available: vec![],
            complete: false,
            transitions: 0,
            expedition: r
                .scenes
                .iter()
                .any(|s| match &s.rules {
                    super::Rules::Platform(p) => {
                        p.combat.as_ref().is_some_and(|c| c.guard_xp.is_some())
                    }
                    super::Rules::Arena(a) => a.arena_xp.is_some(),
                    _ => false,
                })
                .then(Default::default),
            archive: BTreeMap::new(),
            reachable: r.reachability(),
        };
        state.refresh(r);
        Ok(state)
    }
    // 和本步的物理、击倒、出口同时提交。读档从受限指令重放，不接受客户端提交经验。
    fn settle(&mut self, r: &Rules, living_before: u8) {
        let Some(log) = &mut self.expedition else {
            return;
        };
        match (&r.scenes[self.scene as usize].rules, self.current.as_mut()) {
            (super::Rules::Platform(rule), Frame::Platform(state)) => {
                let Some(xp) = rule.combat.as_ref().and_then(|c| c.guard_xp) else {
                    return;
                };
                let Some(b) = &mut state.battle else { return };
                for (index, enemy) in b.enemies.iter().enumerate() {
                    if living_before & (1 << index) != 0 && enemy.guard.hp == 0 {
                        // 重试/回访同一幕同一对象不会二次领取；新收益从下一次起手生效。
                        log.record(self.scene, index as u16, xp);
                    }
                }
                b.bonus = log.bonus();
            }
            (super::Rules::Arena(rule), Frame::Arena(state)) => {
                let Some(xp) = rule.arena_xp else { return };
                for (index, id) in arena_guard_ids(rule).into_iter().take(6).enumerate() {
                    if living_before & (1 << index) == 0
                        || !state.bodies.get(&id).is_some_and(|body| body.hp == 0)
                    {
                        continue;
                    }
                    // 命中必须是本步真实射线，且来自合法的一队玩家或伙伴。
                    let owned = state.hits.iter().any(|&(attacker, victim, damage)| {
                        victim == id
                            && damage > 0
                            && rule.actors.iter().any(|actor| {
                                actor.id == attacker
                                    && actor.team == 1
                                    && matches!(
                                        actor.role,
                                        arena::Role::Player { .. } | arena::Role::Partner { .. }
                                    )
                            })
                    });
                    if owned {
                        log.record(self.scene, index as u16, xp);
                    }
                }
                // 本步命中已结算，更新只对后续固定步生效。
                state.bonus = log.bonus();
            }
            _ => {}
        }
    }
    fn refresh(&mut self, r: &Rules) {
        self.available.clear();
        if self.complete {
            return;
        }
        for (i, e) in r.scenes[self.scene as usize].exits.iter().enumerate() {
            if e.requires.is_none_or(|id| self.facts.contains(&id)) && e.goal.reached(&self.current)
            {
                self.available.push(i as u16);
            }
        }
    }
    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        if self.complete {
            return Err("STORY_COMPLETE");
        }
        let s = &r.scenes[self.scene as usize];
        let mut living_before = 0u8;
        match a {
            Action::Play { scene, input } if *scene == self.scene => {
                // 只结算一次真实的存活到击倒。读档、切幕、重试本身都不能触发发奖。
                if self.expedition.is_some()
                    && let Frame::Platform(p) = self.current.as_ref()
                    && let Some(b) = &p.battle
                {
                    for (n, e) in b.enemies.iter().enumerate() {
                        if e.guard.hp > 0 {
                            living_before |= 1 << n
                        }
                    }
                }
                if self.expedition.is_some()
                    && let (super::Rules::Arena(rule), Frame::Arena(state)) =
                        (&s.rules, self.current.as_ref())
                    && rule.arena_xp.is_some()
                {
                    living_before = arena_living(rule, state);
                }
                s.rules.perform(&mut self.current, input)?
            }
            Action::Exit { scene, index }
                if *scene == self.scene && self.available.contains(index) =>
            {
                let e = &s.exits[*index as usize];
                if let Some(to) = e.to {
                    let next = match self.archive.remove(&to) {
                        Some(cached) => Arc::unwrap_or_clone(cached),
                        None => r.scenes[to as usize].rules.start()?,
                    };
                    // 目标幕建立成功后才收回不可回访的运行帧。独立事实、经验和指令日志照常保留。
                    let keep = self.reachable[to as usize];
                    let old = std::mem::replace(&mut *self.current, next);
                    self.archive.retain(|&id, _| keep & (1 << id) != 0);
                    if keep & (1 << self.scene) != 0 {
                        self.archive.insert(self.scene, Arc::new(old));
                    }
                    self.scene = to;
                } else {
                    self.archive.clear();
                    self.complete = true
                }
                if let Some(id) = e.grant {
                    self.facts.insert(id);
                }
                self.transitions = self.transitions.checked_add(1).ok_or(INVALID)?;
            }
            Action::Retry { scene } if *scene == self.scene => {
                self.current = Box::new(s.rules.start()?)
            }
            _ => return Err(LOCKED),
        }
        self.settle(r, living_before);
        self.refresh(r);
        Ok(())
    }
}

#[cfg(test)]
mod arena_reward_tests {
    use super::*;
    use crate::gameplay::{Rules as GameRules, blueprint};

    fn fixture() -> Rules {
        let spec = blueprint::parse(
            r#"{"title":"同场","genre":6,"view":"Top","seed":1,"difficulty":2,"length":3}"#,
        )
        .unwrap();
        let GameRules::Arena(mut arena) = spec.single_rules().unwrap() else {
            panic!()
        };
        arena.arena_xp = Some(100);
        // 打乱角色输入顺序，奖励身份仍必须由守卫 ID 排序决定。
        arena.actors.reverse();
        Rules {
            scenes: vec![Scene {
                view: View::Top,
                rules: GameRules::Arena(arena),
                exits: vec![Exit {
                    goal: Goal::ArenaWin(1),
                    to: None,
                    requires: None,
                    grant: None,
                }],
            }],
        }
    }

    #[test]
    fn synthetic_hit_requires_team_one_and_only_rewards_once_across_retry() {
        let rules = fixture();
        let GameRules::Arena(arena) = &rules.scenes[0].rules else {
            panic!()
        };
        let guards = arena_guard_ids(arena);
        assert!(guards.len() >= 2 && guards.windows(2).all(|w| w[0] < w[1]));
        let player = arena
            .actors
            .iter()
            .find(|a| a.team == 1 && matches!(a.role, arena::Role::Player { .. }))
            .unwrap()
            .id;
        let mut story = State::start(&rules).unwrap();
        let Frame::Arena(frame) = story.current.as_mut() else {
            panic!()
        };
        let before = arena_living(arena, frame);
        // 合成击倒帧只验证结算边界；真实射线归属由 Arena 执行器负责。
        frame.bodies.get_mut(&guards[0]).unwrap().hp = 0;
        frame.hits = vec![(guards[1], guards[0], 10)];
        story.settle(&rules, before);
        assert_eq!(story.expedition.as_ref().unwrap().xp(), 0);

        let Frame::Arena(frame) = story.current.as_mut() else {
            panic!()
        };
        frame.hits = vec![(player, guards[0], 10)];
        story.settle(&rules, before);
        assert_eq!(story.expedition.as_ref().unwrap().xp(), 100);
        let Frame::Arena(frame) = story.current.as_ref() else {
            panic!()
        };
        assert_eq!(frame.bonus, 5);

        story.apply(&rules, &Action::Retry { scene: 0 }).unwrap();
        let Frame::Arena(frame) = story.current.as_mut() else {
            panic!()
        };
        assert_eq!(frame.bonus, 5);
        let before_retry = arena_living(arena, frame);
        frame.bodies.get_mut(&guards[0]).unwrap().hp = 0;
        frame.hits = vec![(player, guards[0], 10)];
        story.settle(&rules, before_retry);
        assert_eq!(story.expedition.as_ref().unwrap().defeats(), 1);
    }

    #[test]
    fn disabled_arena_preserves_but_does_not_apply_existing_growth() {
        let mut rules = fixture();
        let mut story = State::start(&rules).unwrap();
        assert!(story.expedition.as_mut().unwrap().record(0, 0, 100));
        let GameRules::Arena(arena) = &mut rules.scenes[0].rules else {
            panic!()
        };
        arena.arena_xp = None;
        story.settle(&rules, 0);
        assert_eq!(story.expedition.as_ref().unwrap().xp(), 100);
        let Frame::Arena(frame) = story.current.as_ref() else {
            panic!()
        };
        assert_eq!(frame.bonus, 0);
    }
}

#[cfg(test)]
#[path = "story_residency_tests.rs"]
mod story_residency_tests;
