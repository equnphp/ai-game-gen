//! 续约由真实任务结算和当班话题触发。文本、模型回复和离线时钟不产生任务、经验或关系。
use super::super::community::SHIFT;
use super::*;

const WORK_STEPS: usize = 120;
#[derive(Clone, Debug, Serialize)]
pub(super) struct Window {
    pub(super) who: u16,
    name: String,
    topic: String,
    from: u32,
    until: u32,
}

impl Window {
    fn active(&self, tick: u32) -> bool {
        (self.from..self.until).contains(&tick)
    }
    fn timing(&self, tick: u32) -> String {
        if tick < self.from {
            format!("+{}s", (self.from - tick).div_ceil(60))
        } else {
            format!("≤{}s", self.until.saturating_sub(tick).div_ceil(60))
        }
    }
}

impl Task {
    pub(super) fn during(&self, tick: u32) -> Self {
        let mut state = self.clone();
        state.display_tick = tick;
        state
    }
    pub(super) fn appointment(&self, i: usize) -> Option<String> {
        let window = self.window.as_ref()?;
        let label = |words: [&'static str; 7]| words.get(i).copied().unwrap_or(words[0]);
        let goal = if self.goal == Goal::Relay {
            let action = label(["Ask", "传话", "傳話", "伝言", "전언", "Habla", "Parler"]);
            format!("{action} {}「{}」", window.name, window.topic)
        } else {
            let action = label([
                "Stay near",
                "陪工",
                "陪工",
                "手伝い",
                "돕기",
                "Ayuda",
                "Aider",
            ]);
            format!("{action} {} {}/2s", window.name, self.count / 60)
        };
        let status = match self.status {
            Status::Offered => format!("{}  +{} XP", window.timing(self.display_tick), self.reward),
            Status::Active => window.timing(self.display_tick),
            Status::Expired => tr(i, "expired").into(),
            Status::Done => format!("{} +{} XP", tr(i, "done"), self.reward),
            Status::Declined => tr(i, "inactive").into(),
        };
        Some(format!("{goal} · {status}"))
    }
}

fn resident(r: &story::Rules, who: u16) -> Option<&Guide> {
    r.guides
        .as_ref()?
        .iter()
        .find(|g| g.home() == who % super::super::guide::REGION_COUNT)?
        .members()
        .find(|g| g.chapter == who + 1)
}

impl Social {
    fn active_window(&self, scene: u16, who: u16, tick: u32) -> Option<(u16, &Task)> {
        self.by_scene.iter().find_map(|(&owner, c)| {
            let t = c.task.as_ref()?;
            let w = t.window.as_ref()?;
            (t.status == Status::Active && t.region == scene && w.who == who && w.active(tick))
                .then_some((owner, t))
        })
    }
    // 查任务日志只展示当前区域最早的有效预约。相同时刻按 BTreeMap 身份顺序决胜。
    pub(in crate::gameplay) fn next_reservation(&self, scene: u16, tick: u32) -> Option<Task> {
        self.by_scene
            .values()
            .filter_map(|c| {
                let t = c.task.as_ref()?;
                let w = t.window.as_ref()?;
                (t.status == Status::Active && t.region == scene && tick < w.until)
                    .then_some((w.from, t))
            })
            .min_by_key(|v| v.0)
            .map(|(_, t)| t.during(tick))
    }
    pub(in crate::gameplay) fn past_jobs(&self, who: u16) -> usize {
        self.by_scene.get(&who).map_or(0, |c| {
            c.history
                .iter()
                .chain(c.task.iter())
                .filter(|t| t.status == Status::Done)
                .count()
        })
    }
    pub(super) fn expire_windows(&mut self, tick: u32) {
        // 所有预约均在换班点结束。无过期项时保持整张表共享。
        if tick % SHIFT != 0 {
            return;
        }
        let due = |c: &Contact| {
            c.task.as_ref().is_some_and(|t| {
                t.status == Status::Active && t.window.as_ref().is_some_and(|w| tick >= w.until)
            })
        };
        if !self.by_scene.values().any(|c| due(c)) {
            return;
        }
        for c in self.by_scene.values_mut() {
            if due(c)
                && let Some(t) = &mut c.task
            {
                t.status = Status::Expired;
            }
        }
    }
    // 同一玩家不能在两处同时出勤。若时段已占用，继续预报下一可用窗口。
    fn occupied(&self, tick: u32) -> bool {
        self.by_scene
            .values()
            .filter_map(|c| c.task.as_ref())
            .any(|t| {
                t.status == Status::Active && t.window.as_ref().is_some_and(|w| w.active(tick))
            })
    }
    pub(super) fn finish(&mut self, r: &story::Rules, owner: u16, life: &Life, tick: u32) {
        let Some(c) = self.by_scene.get_mut(&owner) else {
            return;
        };
        let c: &mut Contact = c;
        let Some(t) = &mut c.task else { return };
        if t.status != Status::Active || t.count != t.required {
            return;
        }
        let region = t.region;
        let ordinal = c.history.len() as u8;
        let recipient = t
            .window
            .as_ref()
            .filter(|_| t.goal == Goal::Relay)
            .map(|w| w.who);
        t.status = Status::Done;
        c.affinity += 3;
        // 每名居民至多三次，单次不超过 150 XP，总计 ≤28800；与击倒、剧情链合并仍在 u16 内。
        self.rewards += t.reward;
        self.shift(life, 2);
        if let Some(guides) = &r.guides {
            self.links.observe_stage(guides, owner, region, 3, ordinal);
        }
        if let Some(id) = recipient {
            self.links.introduce(id, owner, region, tick);
        }
    }
}
impl story::State {
    pub(super) fn scheduled_task(&self, who: u16) -> Option<Task> {
        let now = self.community.as_ref()?.tick;
        let (_, t) = self.social.as_ref()?.active_window(self.scene, who, now)?;
        Some(t.during(now))
    }

    pub(super) fn continuation(&self, r: &story::Rules, guide: &Guide) -> Option<Task> {
        if !self.guide_open {
            return None;
        }
        let topic = self.guide_topic?;
        let id = guide.chapter - 1;
        let social = self.social.as_ref()?;
        let c = social.by_scene.get(&id)?;
        // 被熟人引荐后，收件人的第二个话题可直接约工。仍需本人接取，不会自动放弃旧任务。
        let referred = c.task.is_none();
        if referred && (topic != 1 || social.links.introduced_by(id).next().is_none()) {
            return None;
        }
        // 老回放中终态不能再接单。沿用原任务状态，只有再次点话题并明确接取才创建新一份。
        if c.history.len() >= 2
            || c.task.as_ref().is_some_and(|t| t.status != Status::Done)
            || c.affinity <= 0
        {
            return None;
        }
        let Frame::Platform(body) = self.current.as_ref() else {
            return None;
        };
        let Rules::Platform(p) = &r.scenes.get(self.scene as usize)?.rules else {
            return None;
        };
        let life = guide.life.as_ref()?;
        let known = |goal| {
            c.task
                .iter()
                .chain(c.history.iter())
                .any(|t| t.goal == goal)
        };
        let now = self.resident_tick(body.tick);
        let make = |goal, targets: Vec<usize>, window, required, reward| Task {
            goal,
            region: self.scene,
            targets,
            window,
            required,
            reward,
            count: 0,
            status: Status::Offered,
            display_tick: now,
        };
        // 首话题优先联络盟友，次话题优先预约协作。敌对、已介绍或不在本区值班者不冒充可送达。
        if let Some(w) = &self.community
            && c.affinity + social.reputation(&life.faction) >= 2
        {
            let mut delivery = None;
            let mut work = None;
            for (from, who) in w.next(self.scene) {
                if social.occupied(from) {
                    continue;
                }
                let until = from.checked_add(SHIFT)?;
                if who == id {
                    if work.is_none() && !known(Goal::Work) && phase(life, from) == "work" {
                        work = Some(make(
                            Goal::Work,
                            vec![],
                            Some(Window {
                                who,
                                name: guide.speaker.clone(),
                                topic: String::new(),
                                from,
                                until,
                            }),
                            WORK_STEPS,
                            125,
                        ));
                    }
                } else if !referred
                    && delivery.is_none()
                    && !known(Goal::Relay)
                    && !social.links.trusts(who, id)
                    && social.links.bond(id, who) > 0
                    && let Some(receiver) = resident(r, who)
                {
                    delivery = Some(make(
                        Goal::Relay,
                        vec![],
                        Some(Window {
                            who,
                            name: receiver.speaker.clone(),
                            topic: receiver.topics.first()?.label.clone(),
                            from,
                            until,
                        }),
                        1,
                        100,
                    ));
                }
                if (topic == 0 && delivery.is_some()) || (topic != 0 && work.is_some()) {
                    break;
                }
            }
            let pick = if topic == 0 {
                delivery.or(work)
            } else {
                work.or(delivery)
            };
            if pick.is_some() {
                return pick;
            }
        }
        if referred {
            return None;
        }
        // 只有一个居民时也可承接另一类真实目标。已结算的类别不能靠重试、换地点或跨日重刷。
        if !known(Goal::Defeat) {
            let ids: Vec<_> = body
                .battle
                .iter()
                .flat_map(|b| b.enemies.iter().enumerate())
                .filter_map(|(idx, e)| (e.guard.hp > 0).then_some(idx))
                .collect();
            if !ids.is_empty() {
                return Some(make(Goal::Defeat, ids, None, 1, 100));
            }
        }
        if !known(Goal::Collect) {
            let ids: Vec<_> = (1..=usize::from(p.pickups))
                .filter(|i| !body.collected.contains(i))
                .collect();
            if !ids.is_empty() {
                return Some(make(Goal::Collect, ids, None, 1, 100));
            }
        }
        if !known(Goal::Arrive) && p.blocks.len() > 1 {
            return Some(make(Goal::Arrive, vec![p.blocks.len() - 1], None, 1, 100));
        }
        None
    }

    // 只认当班收件人的第一个作者话题。普通聊天、任务说明按钮和路过都不能提交。
    pub(in crate::gameplay) fn deliver_topic(&mut self, r: &story::Rules, who: u16, topic: u8) {
        if topic != 0 {
            return;
        }
        let Some(now) = self.community.as_ref().map(|w| w.tick) else {
            return;
        };
        let Some(s) = self.social.as_mut() else {
            return;
        };
        let Some((owner, t)) = s.active_window(self.scene, who, now) else {
            return;
        };
        if t.goal != Goal::Relay {
            return;
        }
        let Some(life) = resident(r, owner).and_then(|g| g.life.as_ref()) else {
            return;
        };
        let Some(t) = s.by_scene.get_mut(&owner).and_then(|c| c.task.as_mut()) else {
            return;
        };
        t.count = 1;
        s.finish(r, owner, life, now);
        if let Some(log) = &mut self.expedition {
            log.settle_social(s.xp());
            // Guide 动作不经过物理步的 settle；下一次攻击也应立刻读到与普通委托相同的加成。
            if let (Rules::Platform(p), Frame::Platform(body)) = (
                &r.scenes[usize::from(self.scene)].rules,
                self.current.as_mut(),
            ) && let (Some(combat), Some(battle)) = (&p.combat, &mut body.battle)
            {
                let participates = r.quest.is_some_and(|plan| plan.kills > 0) || r.chain.is_some();
                battle.bonus = log.applied_bonus(combat.guard_xp.is_some(), participates);
            }
        }
    }

    // 工作只能在出勤窗口、角色身边、同一块真实平台完成。中途跳离暂停累计，休眠和菜单不补时间。
    pub(super) fn progress_window(&mut self, r: &story::Rules) {
        let Some(now) = self.community.as_ref().map(|w| w.tick) else {
            return;
        };
        let Some(s) = self.social.as_mut() else {
            return;
        };
        s.expire_windows(now);
        let id = self.actor_home();
        let ready = self
            .social
            .as_ref()
            .and_then(|v| v.by_scene.get(&id))
            .and_then(|c| c.task.as_ref())
            .is_some_and(|t| {
                t.goal == Goal::Work
                    && t.status == Status::Active
                    && t.region == self.scene
                    && t.window
                        .as_ref()
                        .is_some_and(|w| w.active(now) && w.who == id)
            });
        if !ready {
            return;
        }
        let Some((g, _, true)) = self.local_guide(r) else {
            return;
        };
        let Some(life) = g.life.as_ref() else { return };
        let Some(s) = self.social.as_mut() else {
            return;
        };
        let Some(t) = s.by_scene.get_mut(&id).and_then(|c| c.task.as_mut()) else {
            return;
        };
        t.count += 1;
        s.finish(r, id, life, now);
    }
}

#[cfg(test)]
#[path = "assignment_tests.rs"]
mod tests;
