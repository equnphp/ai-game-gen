//! 窄口请求的单步排队；碰撞、路径和等待超时由调用方处理。
use std::{cmp::Reverse, collections::BTreeMap};
use uuid::{Uuid, Variant};

const INVALID: &str = "MOVE_INPUT_INVALID";

#[derive(Clone, Debug)]
struct Waiting {
    since: u64,
    priority: i32,
}

#[derive(Clone, Default, Debug)]
pub(super) struct PassageQueue {
    last_tick: Option<u64>,
    waiting: BTreeMap<Uuid, Waiting>,
    owner: Option<Uuid>,
}

fn valid(id: Uuid) -> bool {
    id.get_version_num() == 4 && id.get_variant() == Variant::RFC4122
}

impl PassageQueue {
    /// 先校验整个输入，再替换本步请求，失败时保留队列和上次成功步号。
    pub(super) fn elect(
        &mut self,
        tick: u64,
        requests: &[(Uuid, i32)],
        occupant: Option<Uuid>,
    ) -> Result<Option<Uuid>, &'static str> {
        if self.last_tick.is_some_and(|last| tick <= last) || occupant.is_some_and(|id| !valid(id))
        {
            return Err(INVALID);
        }
        let mut current = BTreeMap::new();
        for &(id, priority) in requests {
            if !valid(id) || current.insert(id, priority).is_some() {
                return Err(INVALID);
            }
        }

        // 消失的请求立即释放；仍在队的角色保持最初进入时刻。
        self.waiting.retain(|id, _| current.contains_key(id));
        for (&id, &priority) in &current {
            self.waiting
                .entry(id)
                .and_modify(|item| item.priority = priority)
                .or_insert(Waiting {
                    since: tick,
                    priority,
                });
        }
        self.owner = match occupant {
            Some(id) if current.contains_key(&id) => Some(id),
            // 非请求人实际占据时，不得授予任何其他角色。
            Some(_) => None,
            None if self.owner.is_some_and(|id| current.contains_key(&id)) => self.owner,
            None => self
                .waiting
                .iter()
                .min_by_key(|(id, item)| (item.since, Reverse(item.priority), **id))
                .map(|(&id, _)| id),
        };
        self.last_tick = Some(tick);
        Ok(self.owner)
    }

    pub(super) fn owner(&self) -> Option<Uuid> {
        self.owner
    }

    /// 显式取消不改变时间水位；该角色下次请求按新入队处理。
    pub(super) fn remove(&mut self, id: Uuid) {
        self.waiting.remove(&id);
        if self.owner == Some(id) {
            self.owner = None;
        }
    }
}

#[cfg(test)]
#[path = "passage_tests.rs"]
mod tests;
