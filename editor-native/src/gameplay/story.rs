//! 跨玩法章节。出口只能查询已提交的目标事实，客户端不能上报“已通关”。
//! 同一工程可从探索转到战斗再回到原地，已访问区域按本局快照保留。
use super::{Frame, View, arena, chain, duel, platform, quest, sports};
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quest: Option<quest::Plan>,
    // 此处的步骤编号已映射到一开始的运行幕序。无链作品保持原有摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<Vec<chain::Step>>,
    // 文本、选项顺序和目的地也绑定存档规则摘要。关号及非零目标均为一开始的幕号。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounters: Option<Vec<super::encounter::Encounter>>,
    // 编译后的向导使用从 1 起的首幕号，随规则摘要绑定，旧作品不补字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guides: Option<Vec<super::guide::Guide>>,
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    // 只有启用新日程的首条有效移动记此标志。旧日志重放保持原位置和原任务。
    WorldPlay { scene:u16, input:Box<super::Action> },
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
    Chat { scene:u16, question:String, answer:String },
    Guide {
        scene: u16,
        command: super::guide::Command,
    },
}
#[derive(Clone, Serialize)]
pub struct State {
    pub scene: u16,
    #[serde(skip_serializing_if="Option::is_none")]
    pub(crate) community:Option<super::community::Community>,
    pub current: Box<Frame>,
    pub facts: BTreeSet<u16>,
    pub available: Vec<u16>,
    pub complete: bool,
    pub transitions: u32,
    // 只记录真实出口命令。即使分路后来会合，读档也能还原当时的回答。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: BTreeMap<u16, u16>,
    // 仅靠真实问询动作重放，场景内对话不占用出口、不写任务事实。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub guide_open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide_topic: Option<u8>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub guide_read: BTreeMap<u16, u8>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub social: Option<super::social::Social>,
    // 只在有奖励的作品中建立账本。历史作品的帧与回放继续沿用原字节表示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expedition: Option<super::expedition::Expedition>,
    // 跨非战斗幕时暂存。活动场地或远征二选一持有，旧场地归档不复制装备。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reserve: Option<super::career::Roster>,
    #[serde(skip)]
    pub(super) unclaimed: [u16; 32],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quest: Option<quest::Progress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<chain::Progress>,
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

    // 再按展开后的实体核验，不信任作者侧数量。复生不能增加可用身份，计分关可能提前结束。
    fn capacities(&self, check_guards: bool) -> Result<[(u16, u16); 32]> {
        let mut capacity = [(0u16, 0u16); 32];
        for (i, scene) in self.scenes.iter().enumerate() {
            let (kills, letters) = &mut capacity[i];
            match &scene.rules {
                super::Rules::Platform(p) => {
                    if p.pickups > 7 {
                        return Err(INVALID);
                    }
                    *letters = p.pickups;
                    if let Some(c) = &p.combat {
                        *kills = c.count;
                    }
                }
                super::Rules::Arena(a) if check_guards => {
                    let eligible = arena_guard_ids(a).len();
                    if eligible > 6
                        || a.actors.iter().any(|v| match v.role {
                            arena::Role::Guard => v.team != 2,
                            _ => v.team != 1,
                        })
                    {
                        return Err(INVALID);
                    }
                    let available = eligible as u16;
                    *kills = available.min(a.score_limit.unwrap_or(available));
                }
                _ => {}
            }
        }
        Ok(capacity)
    }
    pub(super) fn encounter(&self, scene: u16) -> Option<&super::encounter::Encounter> {
        self.encounters
            .as_deref()?
            .iter()
            .find(|e| e.chapter == scene + 1)
    }
    // 强制链仍要求一条完整主路。额外出口必须与作者回答一一对应，
    // 并且所有可走路径都必须拥有后续要求的事实，不能只靠旧图的并集可达。
    fn check_routes(&self) -> Result<()> {
        if let Some(rows) = &self.encounters
            && !super::encounter::validate(
                rows,
                self.scenes.len(),
                self.chain.as_deref().unwrap_or_default(),
            )
        {
            return Err(INVALID);
        }
        let mut known = vec![None::<BTreeSet<u16>>; self.scenes.len()];
        known[0] = Some(BTreeSet::new());
        for (i, scene) in self.scenes.iter().enumerate() {
            let facts = known[i].take().ok_or(INVALID)?;
            let main = &scene.exits[0];
            let next = (i + 1 < self.scenes.len()).then_some((i + 1) as u16);
            let talk = self.encounter(i as u16);
            if main.to != next
                || scene.exits.len() != talk.map_or(1, |d| d.choices.len())
                || main.requires.is_some_and(|v| !facts.contains(&v))
            {
                return Err(INVALID);
            }
            let mut after = facts;
            after.extend(main.grant);
            for (idx, edge) in scene.exits.iter().enumerate() {
                if edge.goal != main.goal
                    || edge.requires != main.requires
                    || edge.grant != main.grant
                    || talk.is_some_and(|row| row.choices[idx].to.checked_sub(1) != edge.to)
                {
                    return Err(INVALID);
                }
                if let Some(t) = edge.to {
                    let target = &mut known[usize::from(t)];
                    if let Some(prev) = target {
                        prev.retain(|id| after.contains(id));
                    } else {
                        *target = Some(after.clone());
                    }
                }
            }
        }
        Ok(())
    }
    fn chain_capacity(&self, steps: &[chain::Step]) -> Result<()> {
        if self.quest.is_some() {
            return Err(INVALID);
        }
        let capacity = self.capacities(true)?;
        if !super::chain_validation::validate(steps, &capacity[..self.scenes.len()]) {
            return Err(INVALID);
        }
        Ok(())
    }
    fn quest_capacity(&self, plan: quest::Plan) -> Result<()> {
        let capacity = self.capacities(plan.kills > 0)?;
        let (total_kills, total_letters) = capacity
            .iter()
            .fold((0, 0), |(k, l), &(a, b)| (k + a, l + b));
        if !plan.valid(total_kills, total_letters) {
            return Err(INVALID);
        }
        // 归档可达图故意忽略条件，不能用来证明委托可完成。只压缩出口真正依赖的事实号，
        // 32 幕各 32 个出口最多对应 1024 个条件，原始 u16 编号不参与位移。
        let needed: BTreeMap<u16, usize> = self
            .scenes
            .iter()
            .flat_map(|s| &s.exits)
            .filter_map(|e| e.requires)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let start = (0u16, 1u32, [0u64; 16]);
        let mut seen = BTreeSet::from([start]);
        let mut pending = std::collections::VecDeque::from([start]);
        while let Some((scene, visited, facts)) = pending.pop_front() {
            let mut kills = 0;
            let mut letters = 0;
            let mut bits = visited;
            while bits != 0 {
                let (a, b) = capacity[bits.trailing_zeros() as usize];
                kills += a;
                letters += b;
                bits &= bits - 1;
            }
            for exit in &self.scenes[usize::from(scene)].exits {
                // 必须先持有钥匙。当前出口的授予不能反向替自己解锁。
                if let Some(id) = exit.requires {
                    let slot = needed[&id];
                    if facts[slot / 64] & (1u64 << (slot % 64)) == 0 {
                        continue;
                    }
                }
                let Some(next) = exit.to else {
                    if plan.valid(kills, letters) {
                        return Ok(());
                    }
                    continue;
                };
                let mut earned = facts;
                if let Some(&slot) = exit.grant.and_then(|id| needed.get(&id)) {
                    earned[slot / 64] |= 1u64 << (slot % 64);
                }
                // 走回同一幕，目标容量仍只计一次；拿到新钥匙后仍可再走原路线。
                let node = (next, visited | (1u32 << next), earned);
                if seen.insert(node) {
                    if seen.len() > 8192 {
                        return Err("GAMEPLAY_LIMIT");
                    }
                    pending.push_back(node);
                }
            }
        }
        Err(INVALID)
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
        if let Some(rows) = &self.guides
            && (!super::guide::validate(rows, self.scenes.len())
                || rows.iter().any(|g| {
                    let scene = &self.scenes[usize::from(g.chapter - 1)];
                    !matches!(&scene.rules, super::Rules::Platform(p) if super::guide_runtime::anchor(p).is_some())
                }))
        {
            return Err(INVALID);
        }
        if self.chain.is_some() || self.encounters.is_some() {
            self.check_routes()?;
        }
        if let Some(steps) = &self.chain {
            self.chain_capacity(steps)?
        }
        if let Some(plan) = self.quest {
            self.quest_capacity(plan)?;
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
            community:None,
            current: Box::new(r.scenes[0].rules.start()?),
            facts: BTreeSet::new(),
            available: vec![],
            complete: false,
            transitions: 0,
            answers: BTreeMap::new(),
            guide_open: false,
            guide_topic: None,
            guide_read: BTreeMap::new(),
            social: None,
            quest: r.quest.map(|_| quest::Progress::default()),
            chain: r.chain.as_ref().map(|_| Default::default()),
            expedition: (r.guides.iter().flatten().any(|g|g.life.is_some())
                || r.quest.is_some()
                || r.chain.is_some()
                || r.scenes.iter().any(|s| match &s.rules {
                    super::Rules::Platform(p) => {
                        p.combat.as_ref().is_some_and(|c| c.guard_xp.is_some())
                    }
                    super::Rules::Arena(a) => a.arena_xp.is_some(),
                    _ => false,
                }))
            .then(Default::default),
            archive: BTreeMap::new(),
            reserve: None,
            unclaimed: [0; 32],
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
        let rule = &r.scenes[self.scene as usize].rules;
        // 只有已提交的击倒和安全着陆可推进支线，不以比分、收集数量差或客户端汇总值替代真实身份。
        let mut defeated = 0u8;
        let (individual, has_guards) = match (rule, self.current.as_ref()) {
            (super::Rules::Platform(p), Frame::Platform(state)) => {
                if let Some(q) = self.quest.as_mut()
                    && r.quest.is_some_and(|plan| plan.letters > 0)
                {
                    for &platform in &state.collected {
                        // 平台从 1 号开始放信。账本使用零起算且每幕独立的槽位。
                        if (1..=usize::from(p.pickups)).contains(&platform) {
                            q.letter(self.scene, (platform - 1) as u16);
                        }
                    }
                }
                if let (Some(q), Some(steps)) = (&mut self.chain, &r.chain) {
                    for &platform in &state.collected {
                        if (1..=usize::from(p.pickups)).contains(&platform) {
                            q.letter(steps, self.scene, (platform - 1) as u16);
                        }
                    }
                }
                if let Some(b) = &state.battle {
                    for (index, enemy) in b.enemies.iter().enumerate() {
                        if living_before & (1 << index) != 0 && enemy.guard.hp == 0 {
                            defeated |= 1 << index;
                        }
                    }
                }
                (
                    p.combat.as_ref().and_then(|c| c.guard_xp),
                    p.combat.is_some(),
                )
            }
            (super::Rules::Arena(a), Frame::Arena(state)) => {
                let mut has_guards = false;
                if a.arena_xp.is_some() || r.quest.is_some_and(|p| p.kills > 0) || r.chain.is_some()
                {
                    let ids = arena_guard_ids(a);
                    has_guards = !ids.is_empty();
                    for (index, id) in ids.into_iter().take(6).enumerate() {
                        if living_before & (1 << index) == 0 || state.bodies[&id].hp != 0 {
                            continue;
                        }
                        let ours = state.hits.iter().any(|&(attacker, victim, damage)| {
                            victim == id
                                && damage > 0
                                && a.actors.iter().any(|actor| {
                                    actor.id == attacker
                                        && actor.team == 1
                                        && matches!(
                                            actor.role,
                                            arena::Role::Player { .. }
                                                | arena::Role::Partner { .. }
                                        )
                                })
                        });
                        if ours {
                            defeated |= 1 << index;
                        }
                    }
                }
                (a.arena_xp, has_guards)
            }
            _ => return,
        };
        let participates =
            has_guards && (r.quest.is_some_and(|p| p.kills > 0) || r.chain.is_some());
        while defeated != 0 {
            let index = defeated.trailing_zeros() as u16;
            defeated &= defeated - 1;
            if let Some(xp) = individual {
                log.record(self.scene, index, xp);
            }
            if let (Some(q), Some(steps)) = (&mut self.chain, &r.chain) {
                q.kill(steps, self.scene, index);
            }
            if participates && let Some(progress) = self.quest.as_mut() {
                progress.kill(self.scene, index);
            }
        }
        if let (Some(q), Some(plan)) = (self.quest.as_mut(), r.quest.as_ref())
            && q.settle(plan)
        {
            log.settle_quest(q);
        }
        if let Some(q) = &self.chain {
            log.settle_chain(q)
        }
        // 同一固定步先结算所有命中，下一次起手才使用奖励；无逐敌奖励的参与关只吃委托经验。
        if let Some(social)=&self.social {log.settle_social(social.xp());}
        let bonus = log.applied_bonus(individual.is_some(), participates);
        match self.current.as_mut() {
            Frame::Platform(p) => {
                if let Some(b) = &mut p.battle {
                    b.bonus = bonus;
                }
            }
            Frame::Arena(a) => a.bonus = bonus,
            _ => {}
        }
    }
    fn refresh(&mut self, r: &Rules) {
        self.available.clear();
        if self.complete
            || self
                .chain
                .as_ref()
                .zip(r.chain.as_ref())
                .is_some_and(|(q, steps)| !q.can_exit(steps, self.scene))
        {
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
        // 对话不推进物理时钟，不走击杀/交信结算。回放与手机都要逐次复核当前位置和话题。
        if let Action::Chat { scene,question,answer }=a {
            if *scene!=self.scene{return Err(LOCKED)}
            return self.remember(r,question,answer).ok_or(LOCKED);
        }
        if let Action::Guide { scene, command } = a {
            if *scene != self.scene {
                return Err(LOCKED);
            }
            return self.converse(r, *command).ok_or(LOCKED);
        }
        if self.guide_open {
            return Err(LOCKED);
        }
        // 已经打开对话时，只能使用这一幕真实解锁的出口；底层回放也不能用重试或移动跳过选择。
        if !self.available.is_empty()
            && r.encounter(self.scene).is_some()
            && !matches!(a, Action::Exit { .. })
        {
            return Err(LOCKED);
        }
        let s = &r.scenes[self.scene as usize];
        let mut living_before = 0u8;
        match a {
            Action::Play { scene, input } | Action::WorldPlay {scene,input} if *scene == self.scene => {
                if matches!(a, Action::WorldPlay{..}) {
                    if self.community.is_some(){return Err(LOCKED)}
                    self.community=Some(super::community::Community::new(r).ok_or(LOCKED)?);
                }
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
                    && (rule.arena_xp.is_some()
                        || r.quest.is_some_and(|p| p.kills > 0)
                        || r.chain.is_some())
                {
                    living_before = arena_living(rule, state);
                }
                // 职业操作不属于物理帧，拒绝嵌套以免绕过场景与交易校验。
                if matches!(input.as_ref(), super::Action::Career(_)) { return Err(LOCKED); }
                s.rules.perform(&mut self.current, input)?;
                if let Some(world)=&mut self.community{world.tick+=1;}
                self.progress_resident(r,living_before);
            }
            Action::Exit { scene, index }
                if *scene == self.scene && self.available.contains(index) =>
            {
                let e = &s.exits[*index as usize];
                // 仅在真实可用出口的候选帧消费信件。切到下一幕前入账，才能正确计算下一战攻击力。
                if let (Some(q), Some(steps)) = (&mut self.chain, &r.chain) {
                    if !q.exit(steps, self.scene) {
                        return Err(LOCKED);
                    }
                    self.expedition.as_mut().ok_or(INVALID)?.settle_chain(q);
                }
                if let Some(to) = e.to {
                    self.pack_roster();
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
                if let Some(social)=&mut self.social {
                    social.retire(e.to.map_or(0,|to|self.reachable[to as usize]));
                }
                if r.encounter(*scene).is_some() {
                    self.answers.insert(*scene, *index);
                }
                if let Some(id) = e.grant {
                    self.facts.insert(id);
                }
                self.transitions = self.transitions.checked_add(1).ok_or(INVALID)?;
            }
            Action::Retry { scene } if *scene == self.scene => {
                self.pack_roster();
                self.current = Box::new(s.rules.start()?)
            }
            _ => return Err(LOCKED),
        }
        self.restore_roster();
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
            quest: None,
            chain: None,
            encounters: None,
            guides: None,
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
