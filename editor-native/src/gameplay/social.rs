//! 居民只读关卡状态生成委托。玩家选择、物理结果和对话文本分别记账。
use super::{
    Frame, Rules, encounter,
    guide::Guide,
    resident::{self, Life},
    social_copy::tr,
    story,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub(crate) enum Goal {
    Defeat,
    Collect,
    Arrive,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub(crate) enum Status {
    Offered,
    Active,
    Done,
    Declined,
    Expired,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Task {
    pub goal: Goal,
    // 锁住接取时尚未完成的实际目标。重试后同一编号也只能算一次。
    targets: Vec<usize>,
    pub required: usize,
    pub reward: u16,
    pub status: Status,
    pub count: usize,
}
impl Task {
    pub(crate) fn description(&self, i: usize) -> String {
        let label = match self.goal {
            Goal::Defeat => "defeat",
            Goal::Collect => "collect",
            Goal::Arrive => "arrive",
        };
        let status = match self.status {
            Status::Offered => "task",
            Status::Active => "busy",
            Status::Done => "done",
            Status::Declined => "inactive",
            Status::Expired => "expired",
        };
        format!(
            "{} · {} {}/{}  +{} XP",
            tr(i, status),
            tr(i, label),
            self.count,
            self.required,
            self.reward
        )
    }
}
#[derive(Clone, Default, Serialize)]
struct Contact {
    affinity: i16,
    task: Option<Task>,
    memory: Vec<(String, String)>,
}
#[derive(Clone, Default, Serialize)]
pub struct Social {
    by_scene: BTreeMap<u16, Contact>,
    factions: BTreeMap<String, i16>,
    rewards: u16,
}
impl Social {
    #[cfg(test)]
    pub(super) fn status(&self, scene: u16) -> Option<Status> {
        Some(self.by_scene.get(&scene)?.task.as_ref()?.status)
    }
    pub fn affinity(&self, scene: u16) -> i16 {
        self.by_scene.get(&scene).map_or(0, |c| c.affinity)
    }
    pub fn reputation(&self, faction: &str) -> i16 {
        self.factions.get(faction).copied().unwrap_or(0)
    }
    // 与驻留帧使用同一可达集合。不可回访的支线自然失效，不扣关系、不发奖。
    pub(super) fn retire(&mut self, reachable: u32) {
        for (&scene, c) in &mut self.by_scene {
            if reachable & (1u32 << scene) == 0
                && let Some(t) = &mut c.task
                && t.status == Status::Active
            {
                t.status = Status::Expired;
            }
        }
    }
    pub fn xp(&self) -> u16 {
        self.rewards
    }
    pub(crate) fn memory(&self, scene: u16) -> &[(String, String)] {
        self.by_scene
            .get(&scene)
            .map_or(&[], |c| c.memory.as_slice())
    }
    pub(super) fn heard(&mut self, scene: u16) {
        self.by_scene.entry(scene).or_default().affinity += 1;
    }
    fn shift(&mut self, life: &Life, amount: i16) {
        for (f, n) in [(&life.faction, amount), (&life.rival, -amount)] {
            let score = self.factions.entry(f.clone()).or_default();
            *score = (*score + n).clamp(-100, 100);
        }
    }
}
pub(crate) fn phase(life: &Life, tick: u32) -> &'static str {
    match resident::sample(life, u64::from(tick)).phase {
        1 => "work",
        2 => "travel",
        3 => "rest",
        _ => "patrol",
    }
}
pub(crate) fn standing(score: i16) -> &'static str {
    match score {
        i16::MIN..=-1 => "hostile",
        1..=i16::MAX => "friendly",
        _ => "neutral",
    }
}
impl story::State {
    pub(crate) fn task(&self, r: &story::Rules, guide: &Guide) -> Option<Task> {
        if guide.chapter != self.scene + 1 {
            return None;
        }
        let life = guide.life.as_ref()?;
        if let Some(t) = self
            .social
            .as_ref()
            .and_then(|s| s.by_scene.get(&self.scene))
            .and_then(|c| c.task.as_ref())
        {
            return Some(t.clone());
        }
        let (Rules::Platform(cfg), Frame::Platform(body)) = (
            &r.scenes.get(self.scene as usize)?.rules,
            self.current.as_ref(),
        ) else {
            return None;
        };
        let trust = self
            .social
            .as_ref()
            .map_or(0, |s| s.affinity(self.scene) + s.reputation(&life.faction));
        let enemies: Vec<usize> = body
            .battle
            .iter()
            .flat_map(|b| b.enemies.iter().enumerate())
            .filter_map(|(i, e)| (e.guard.hp > 0).then_some(i))
            .collect();
        let items: Vec<usize> = (1..=usize::from(cfg.pickups))
            .filter(|i| !body.collected.contains(i))
            .collect();
        // 巡逻优先清敌，工作优先收集。外出、休息或关系恶化时改为让玩家先抵达终点。
        let (goal, targets) = if trust < 0
            || matches!(phase(life, body.tick), "travel" | "rest")
            || (enemies.is_empty() && items.is_empty())
        {
            let last = cfg.blocks.len().checked_sub(1)?;
            if last == 0 {
                return None;
            }
            (Goal::Arrive, vec![last])
        } else if !items.is_empty() && (enemies.is_empty() || phase(life, body.tick) == "work") {
            (Goal::Collect, items)
        } else {
            (Goal::Defeat, enemies)
        };
        let required = targets.len().min(if trust >= 2 { 2 } else { 1 });
        let reward = if trust < 0 {
            50
        } else if trust >= 2 {
            150
        } else {
            100
        };
        Some(Task {
            goal,
            targets,
            required,
            reward,
            status: Status::Offered,
            count: 0,
        })
    }

    pub(super) fn choose(&mut self, r: &story::Rules, guide: &Guide, accept: bool) -> Option<()> {
        let life = guide.life.as_ref()?;
        let mut task = self.task(r, guide)?;
        if task.status != Status::Offered {
            return None;
        }
        let social = self.social.get_or_insert_with(Default::default);
        if accept {
            task.status = Status::Active;
        } else {
            task.status = Status::Declined;
            social.shift(life, -1);
            social.by_scene.entry(self.scene).or_default().affinity -= 1;
        }
        social.by_scene.entry(self.scene).or_default().task = Some(task);
        Some(())
    }
    pub(super) fn progress_resident(&mut self, r: &story::Rules, alive: u8) {
        let Frame::Platform(body) = self.current.as_ref() else {
            return;
        };
        let Some(s) = &mut self.social else { return };
        let Some(c) = s.by_scene.get_mut(&self.scene) else {
            return;
        };
        let Some(t) = c.task.as_mut().filter(|t| t.status == Status::Active) else {
            return;
        };
        let Some(life) = r
            .guides
            .iter()
            .flatten()
            .find(|g| g.chapter == self.scene + 1)
            .and_then(|g| g.life.as_ref())
        else {
            return;
        };
        t.targets.retain(|&i| {
            let reached = match t.goal {
                Goal::Defeat => {
                    i < 8
                        && alive & (1 << i) != 0
                        && body
                            .battle
                            .as_ref()
                            .and_then(|b| b.enemies.get(i))
                            .is_some_and(|e| e.guard.hp == 0)
                }
                Goal::Collect => body.collected.contains(&i),
                Goal::Arrive => body.support == Some(i),
            };
            if reached {
                t.count = (t.count + 1).min(t.required)
            }
            !reached
        });
        if t.count == t.required {
            t.status = Status::Done;
            c.affinity += 3;
            s.rewards += t.reward;
            s.shift(life, 2);
        }
    }
    pub(super) fn remember(
        &mut self,
        r: &story::Rules,
        question: &str,
        answer: &str,
    ) -> Option<()> {
        let (guide, _, true) = self.local_guide(r)? else {
            return None;
        };
        if !self.guide_open
            || guide.life.is_none()
            || !utterance(question, 120)
            || !utterance(answer, 160)
        {
            return None;
        }
        // 只追加纯文本。即使模型自称已发奖、切换阵营或完成委托，也没有执行路径。
        let c = self
            .social
            .get_or_insert_with(Default::default)
            .by_scene
            .entry(self.scene)
            .or_default();
        if c.memory.len() == 3 {
            c.memory.remove(0);
        }
        c.memory.push((question.to_owned(), answer.to_owned()));
        self.guide_topic = None;
        Some(())
    }
}
pub(crate) fn utterance(s: &str, limit: usize) -> bool {
    encounter::text(s, limit) && !s.starts_with(['{', '[', '`', '<'])
}
impl super::Session {
    pub(crate) fn resident_task(&self) -> Option<Task> {
        let (Rules::Story(r), Frame::Story(s)) = (&self.game.rules, self.frame()) else {
            return None;
        };
        s.task(r, self.local_guide()?.0)
    }
}
