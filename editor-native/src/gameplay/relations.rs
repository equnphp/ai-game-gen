//! 确定性的居民公开事件关系网；不接收对话正文，也不产生奖励。
use super::social::Shared;
use serde::Serialize;

// 故事最多 32 幕，事件只有三种取值，因此去重记录有固定上界。
const SCENES: u16 = super::guide::REGION_COUNT;
const PERSON_IDS: u16 = SCENES * super::guide::MAX_SHIFTS as u16;
const MAX_NEWS: usize = 3;
const LIMIT: i16 = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Person {
    id: u16,
    faction: String,
    rival: String,
    job: String,
}

#[derive(Clone, Debug, Serialize)]
struct Bond {
    a: u16,
    b: u16,
    value: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Event {
    actor: u16,
    region: u16,
    delta: i16,
    // 旧首份委托沿用 0。续约与上一份同地同结果也必须有独立的去重键。
    #[serde(skip_serializing_if = "initial")]
    stage: u8,
}
fn initial(stage: &u8) -> bool {
    *stage == 0
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Introduction {
    from: u16,
    to: u16,
    region: u16,
    tick: u32,
}

#[derive(Clone, Debug, Serialize)]
struct Inbox {
    id: u16,
    influence: i16,
    recent: Vec<Event>,
}

#[derive(Default, Clone, Debug, Serialize)]
pub(crate) struct Relations {
    // 初始化后绑定同一组居民身份与公开关系配置；跨版本不得混合记账。
    people: Shared<Vec<Person>>,
    bonds: Shared<Vec<Bond>>,
    inboxes: Shared<Vec<Inbox>>,
    seen: Shared<Vec<Event>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    introductions: Shared<Vec<Introduction>>,
}

impl Relations {
    pub(crate) fn observe(
        &mut self,
        guides: &[super::guide::Guide],
        actor: u16,
        region: u16,
        delta: i16,
    ) {
        self.observe_stage(guides, actor, region, delta, 0)
    }

    // 只有收件人亲自听到话题，才认可来信方。反向信誉不能凭对称阵营推断。
    pub(super) fn introduce(&mut self, from: u16, to: u16, region: u16, tick: u32) {
        if region >= SCENES || self.bond(from, to) <= 0 || self.trusts(from, to) {
            return;
        }
        self.introductions.push(Introduction {
            from,
            to,
            region,
            tick,
        });
    }
    pub(super) fn trusts(&self, from: u16, to: u16) -> bool {
        self.introductions
            .iter()
            .any(|v| v.from == from && v.to == to)
    }
    pub(super) fn introduced_by(&self, from: u16) -> impl Iterator<Item = (u16, u16, u32)> + '_ {
        self.introductions
            .iter()
            .filter(move |v| v.from == from)
            .map(|v| (v.to, v.region, v.tick))
    }

    pub(super) fn observe_stage(
        &mut self,
        guides: &[super::guide::Guide],
        actor: u16,
        region: u16,
        delta: i16,
        stage: u8,
    ) {
        if stage > 2 || actor >= PERSON_IDS || region >= SCENES || !matches!(delta, -1 | 1 | 3) {
            return;
        }
        let Some(people) = people(guides) else { return };
        let Ok(origin) = people.binary_search_by_key(&actor, |p| p.id) else {
            return;
        };
        if !self.people.is_empty() && self.people.as_slice() != people.as_slice() {
            return;
        }
        let event = Event {
            actor,
            region,
            delta,
            stage,
        };
        // 接口未提供事件号：同一阶段完全相同的三元组保守视作重放，不能识别同内容的新事件。
        if self.seen.contains(&event) {
            return;
        }
        if self.people.is_empty() {
            self.people = people.into();
            self.inboxes = self
                .people
                .iter()
                .map(|p| Inbox {
                    id: p.id,
                    influence: 0,
                    recent: Vec::new(),
                })
                .collect::<Vec<_>>()
                .into();
            // 双边按居民编号顺序存储，避免 JSON 对象使用元组键。
            for (i, a) in self.people.iter().enumerate() {
                for b in &self.people[i + 1..] {
                    let link = direction(a, b);
                    if link != 0 {
                        let job = i16::from(link > 0 && a.job == b.job);
                        self.bonds.push(Bond {
                            a: a.id,
                            b: b.id,
                            value: link * (2 + job),
                        });
                    }
                }
            }
        }
        self.seen.push(event);

        // 访问当地相关居民形成额外熟识；敌对关系仍保持负向。
        if actor % SCENES != region {
            let (a, b) = if actor < region {
                (actor, region)
            } else {
                (region, actor)
            };
            if let Some(edge) = self
                .bonds
                .iter_mut()
                .find(|edge| edge.a == a && edge.b == b)
            {
                edge.value = (edge.value + edge.value.signum()).clamp(-LIMIT, LIMIT);
            }
        }

        // 广度优先和编号排序固定传播路径；每个居民只首次接收，环不会重复计分。
        let mut visited = vec![false; self.people.len()];
        let mut queue = vec![(origin, 1i16)];
        visited[origin] = true;
        let mut at = 0;
        while at < queue.len() {
            let (from, sign) = queue[at];
            at += 1;
            let inbox = &mut self.inboxes[from];
            if inbox.recent.len() == MAX_NEWS {
                inbox.recent.remove(0);
            }
            inbox.recent.push(event);
            // 当事人的直接关系已有独立账本；这里只记录他人的间接影响。
            if from != origin {
                inbox.influence = (inbox.influence + sign * delta).clamp(-LIMIT, LIMIT);
            }
            for next in 0..self.people.len() {
                let link = direction(&self.people[from], &self.people[next]);
                if !visited[next] && link != 0 {
                    visited[next] = true;
                    queue.push((next, sign * link));
                }
            }
        }
    }

    pub(crate) fn bond(&self, a: u16, b: u16) -> i16 {
        if a == b {
            return 0;
        }
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        self.bonds
            .iter()
            .find(|edge| edge.a == a && edge.b == b)
            .map_or(0, |edge| edge.value)
    }

    pub(crate) fn influence(&self, actor: u16) -> i16 {
        self.inboxes
            .iter()
            .find(|inbox| inbox.id == actor)
            .map_or(0, |inbox| inbox.influence)
    }

    pub(crate) fn news(&self, actor: u16) -> Vec<(u16, u16, i16)> {
        self.inboxes
            .iter()
            .find(|inbox| inbox.id == actor)
            .map_or_else(Vec::new, |inbox| {
                inbox
                    .recent
                    .iter()
                    .map(|event| (event.actor, event.region, event.delta))
                    .collect()
            })
    }
}

fn people(guides: &[super::guide::Guide]) -> Option<Vec<Person>> {
    if guides.len() > usize::from(SCENES) {
        return None;
    }
    let mut ids = [false; PERSON_IDS as usize];
    let mut result = Vec::new();
    for guide in guides.iter().flat_map(|g| g.members()) {
        let id = guide.chapter.checked_sub(1)?;
        if id >= PERSON_IDS || ids[usize::from(id)] || result.len() >= super::guide::MAX_CAST {
            return None;
        }
        ids[usize::from(id)] = true;
        if let Some(life) = &guide.life {
            if !super::encounter::text(&life.faction, 8)
                || !super::encounter::text(&life.rival, 8)
                || !super::encounter::text(&life.job, 8)
                || life.faction == life.rival
            {
                return None;
            }
            result.push(Person {
                id,
                faction: life.faction.clone(),
                rival: life.rival.clone(),
                job: life.job.clone(),
            });
        }
    }
    result.sort_unstable_by_key(|p| p.id);
    Some(result)
}

fn direction(a: &Person, b: &Person) -> i16 {
    if a.id == b.id {
        0
    } else if a.faction == b.faction && a.rival == b.rival {
        1
    } else if a.rival == b.faction && b.rival == a.faction {
        -1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        guide::{Guide, Topic},
        resident::Life,
    };
    use super::*;

    fn guide(chapter: u16, faction: &str, rival: &str, job: &str) -> Guide {
        Guide {
            shifts: Vec::new(),
            chapter,
            speaker: "居民".into(),
            greeting: "你好".into(),
            topics: vec![Topic {
                label: "天气".into(),
                reply: "晴天".into(),
            }],
            life: Some(Life {
                faction: faction.into(),
                rival: rival.into(),
                job: job.into(),
                pace: 20,
                residents: 1,
            }),
        }
    }

    #[test]
    fn allies_and_rivals_receive_public_event_once_independent_stays_private() {
        let guides = vec![
            guide(1, "青山", "赤谷", "守卫"),
            guide(2, "青山", "赤谷", "守卫"),
            guide(3, "赤谷", "青山", "商人"),
            guide(4, "白石", "黑林", "守卫"),
        ];
        let mut r = Relations::default();
        r.observe(&guides, 0, 1, 3);
        assert!(r.bond(0, 1) > 0);
        assert_eq!(r.bond(0, 1), r.bond(1, 0));
        assert!(r.bond(0, 2) < 0);
        assert_eq!(r.bond(0, 3), 0);
        assert_eq!(r.influence(1), 3);
        assert_eq!(r.influence(2), -3);
        assert_eq!(r.influence(3), 0);
        assert_eq!(r.news(1), vec![(0, 1, 3)]);
        assert_eq!(r.news(2), vec![(0, 1, 3)]);
        assert!(r.news(3).is_empty());
        let before = serde_json::to_vec(&r).unwrap();
        r.observe(&guides, 0, 1, 3);
        assert_eq!(before, serde_json::to_vec(&r).unwrap());
    }

    #[test]
    fn bounded_recent_events_config_and_inputs_are_deterministic() {
        let guides = vec![
            guide(1, "青山", "赤谷", "守卫"),
            guide(2, "青山", "赤谷", "农夫"),
        ];
        let mut r = Relations::default();
        for region in 0..4 {
            r.observe(&guides, 0, region, 1);
        }
        assert_eq!(r.news(1), vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)]);
        let before = serde_json::to_vec(&r).unwrap();
        r.observe(&guides, 0, 32, 1);
        r.observe(&guides, 0, 0, 2);
        r.observe(&[guide(1, "新阵营", "赤谷", "守卫")], 0, 0, -1);
        assert_eq!(before, serde_json::to_vec(&r).unwrap());
        let encoded = String::from_utf8(before).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&encoded).is_ok());
    }

    #[test]
    fn reversed_input_order_does_not_change_result() {
        let guides = vec![
            guide(1, "青山", "赤谷", "守卫"),
            guide(2, "青山", "赤谷", "农夫"),
            guide(3, "赤谷", "青山", "商人"),
        ];
        let mut reversed = guides.clone();
        reversed.reverse();
        let mut a = Relations::default();
        let mut b = Relations::default();
        a.observe(&guides, 0, 1, -1);
        b.observe(&reversed, 0, 1, -1);
        assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
    }
}
