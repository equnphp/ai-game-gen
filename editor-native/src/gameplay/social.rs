//! 居民只读关卡状态生成委托。玩家选择、物理结果和对话文本分别记账。
use super::{
    Frame, Rules, encounter,
    guide::Guide,
    resident::{self, Life},
    social_copy::tr,
    story,
};
use serde::Serialize;
use std::{collections::BTreeMap, sync::Arc};

// 预览和每个固定步都先克隆候选帧。人口关系图与私有对话仅在改动时分离；
// 对外仍按原字段和值序列化，不让指针、引用数或共享方式影响重放。
#[derive(Default, Clone, Debug)]
pub(super) struct Shared<T>(Arc<T>);
impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self(Arc::new(value))
    }
}
impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.as_ref()
    }
}
impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}
impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(s)
    }
}
#[path = "social_assignments.rs"]
mod assignments;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub(crate) enum Goal {
    Defeat,
    Collect,
    Arrive,
    Relay,
    Work,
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
    pub region: u16,
    pub goal: Goal,
    // 锁住接取时尚未完成的实际目标。重试后同一编号也只能算一次。
    targets: Vec<usize>,
    pub required: usize,
    pub reward: u16,
    pub status: Status,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<assignments::Window>,
    #[serde(skip)]
    display_tick: u32,
}
impl Task {
    pub(crate) fn description(&self, i: usize) -> String {
        if let Some(line) = self.appointment(i) {
            return line;
        }
        let label = match self.goal {
            Goal::Defeat => "defeat",
            Goal::Collect => "collect",
            Goal::Arrive => "arrive",
            Goal::Work | Goal::Relay => "task",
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
    // 已结算合同与当前合同分开。每位居民只保留最多两份旧约，不以换班或重试刷新领取次数。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    history: Vec<Task>,
    memory: Vec<(String, String)>,
    // 仅从已接受的对话日志派生，不允许外部直接改索引。移动帧共享，只在交谈时分离。
    #[serde(skip)]
    recall: std::sync::Arc<super::recollections::Recollections>,
}
#[derive(Clone, Default, Serialize)]
pub struct Social {
    // 按常驻幕号与班次形成的居民身份分账，与委托发生地分离。
    by_scene: Shared<BTreeMap<u16, Shared<Contact>>>,
    pub(crate) links: super::relations::Relations,
    factions: Shared<BTreeMap<String, i16>>,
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
        for c in self.by_scene.values_mut() {
            if let Some(t) = &mut c.task
                && reachable & (1u32 << t.region) == 0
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
    pub(super) fn heard(&mut self, r: &story::Rules, home: u16, region: u16) {
        let c = self.by_scene.entry(home).or_default();
        c.affinity += 1;
        if c.affinity == 1 {
            self.observe(r, home, region, 1);
        }
    }
    fn observe(&mut self, r: &story::Rules, home: u16, region: u16, delta: i16) {
        if let Some(guides) = &r.guides {
            self.links.observe(guides, home, region, delta);
        }
    }
    pub(crate) fn recall(&self, home: u16, q: &str) -> Option<serde_json::Value> {
        // 复合问题可同时带一条更正后的事实与一条带来源的经历。整条请求仍受 4096 字节上限约束。
        let facts = self.by_scene.get(&home)?.recall.recall(q, 640);
        serde_json::from_str(&facts).ok()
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
        let home = self.actor_home();
        if guide.chapter != home + 1 {
            return None;
        }
        let life = guide.life.as_ref()?;
        if let Some(t) = self
            .scheduled_task(home)
            .or_else(|| self.continuation(r, guide))
        {
            return Some(t);
        }
        if let Some(t) = self
            .social
            .as_ref()
            .and_then(|s| s.by_scene.get(&home))
            .and_then(|c| c.task.as_ref())
        {
            return Some(t.during(self.community.as_ref().map_or(0, |w| w.tick)));
        }
        let (Rules::Platform(cfg), Frame::Platform(body)) = (
            &r.scenes.get(self.scene as usize)?.rules,
            self.current.as_ref(),
        ) else {
            return None;
        };
        let trust = self.social.as_ref().map_or(0, |s| {
            s.affinity(home)
                + s.reputation(&life.faction)
                + if self.community.is_some() {
                    s.links.influence(home)
                } else {
                    0
                }
        });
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
            || matches!(
                phase(life, self.resident_tick(body.tick)),
                "travel" | "rest"
            )
            || (enemies.is_empty() && items.is_empty())
        {
            let last = cfg.blocks.len().checked_sub(1)?;
            if last == 0 {
                return None;
            }
            (Goal::Arrive, vec![last])
        } else if !items.is_empty()
            && (enemies.is_empty() || phase(life, self.resident_tick(body.tick)) == "work")
        {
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
            region: self.scene,
            goal,
            targets,
            required,
            reward,
            status: Status::Offered,
            count: 0,
            window: None,
            display_tick: 0,
        })
    }

    pub(super) fn choose(&mut self, r: &story::Rules, guide: &Guide, accept: bool) -> Option<()> {
        let life = guide.life.as_ref()?;
        let mut task = self.task(r, guide)?;
        if task.status != Status::Offered {
            return None;
        }
        let home = guide.chapter - 1;
        let social = self.social.get_or_insert_with(Default::default);
        let c = social.by_scene.entry(home).or_default();
        if c.task
            .as_ref()
            .is_some_and(|prior| prior.status != Status::Done || c.history.len() >= 2)
        {
            return None;
        }
        if let Some(prior) = c.task.take() {
            c.history.push(prior);
        }
        let stage = c.history.len() as u8;
        if accept {
            task.status = Status::Active;
        } else {
            task.status = Status::Declined;
            social.shift(life, -1);
            social.by_scene.entry(home).or_default().affinity -= 1;
            if let Some(rows) = &r.guides {
                social
                    .links
                    .observe_stage(rows, home, self.scene, -1, stage);
            }
        }
        social.by_scene.entry(home).or_default().task = Some(task);
        Some(())
    }
    pub(super) fn progress_resident(&mut self, r: &story::Rules, alive: u8) {
        self.progress_window(r);
        let tick = self.community.as_ref().map_or(0, |w| w.tick);
        let Frame::Platform(body) = self.current.as_ref() else {
            return;
        };
        let Some(s) = &mut self.social else { return };
        // 居民离开后仍核对原地的目标。访客的委托不能使用故乡恰好同号的击杀或物品。
        for guide in r.guides.iter().flatten().flat_map(|g| g.members()) {
            let Some(life) = &guide.life else { continue };
            let home = guide.chapter - 1;
            let Some(t) = s
                .by_scene
                .get(&home)
                .and_then(|c| c.task.as_ref())
                .filter(|t| {
                    t.status == Status::Active && t.region == self.scene && t.window.is_none()
                })
            else {
                continue;
            };
            let goal = t.goal;
            let reached = |&i: &usize| match goal {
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
                Goal::Relay | Goal::Work => false,
            };
            // 只读匹配后再拿写权限。普通移动不能复制所有人的记忆页或目标列表。
            if !t.targets.iter().any(reached) {
                continue;
            }
            let Some(t) = s.by_scene.get_mut(&home).and_then(|c| c.task.as_mut()) else {
                continue;
            };
            let initial = t.targets.len();
            t.targets.retain(|i| !reached(i));
            t.count = (t.count + initial - t.targets.len()).min(t.required);
            if t.count == t.required {
                s.finish(r, home, life, tick);
            }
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
        // 所属居民与实际交谈区域可不同。以本局提交步定位来源，不读设备时钟。
        let tick = match self.current.as_ref() {
            Frame::Platform(p) => self.resident_tick(p.tick),
            _ => return None,
        };
        // 只追加纯文本。即使模型自称已发奖、切换阵营或完成委托，也没有执行路径。
        let c = self
            .social
            .get_or_insert_with(Default::default)
            .by_scene
            .entry(guide.chapter - 1)
            .or_default();
        std::sync::Arc::make_mut(&mut c.recall).record_at(
            question,
            guide.chapter - 1,
            self.scene,
            tick,
        );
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
        // 探索时仍追踪下一份预约，换班不能让玩家丢失倒计时。对话与接取只看眼前居民。
        if !s.guide_open
            && let Some(v) = &s.social
            && let Some(w) = &s.community
            && let Some(task) = v.next_reservation(s.scene, w.tick)
        {
            return Some(task);
        }
        s.task(r, self.local_guide()?.0)
    }
}
