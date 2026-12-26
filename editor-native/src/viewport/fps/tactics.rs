//! 无引擎依赖的哨兵决策。只读固定步输入，不能在显示帧驱动随机走位或伤害。
const AIM_TICKS: u64 = 42;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Motion {
    Advance,
    Hold,
    Left,
    Right,
    Retreat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Decision {
    pub fire: bool,
    pub aiming: bool,
    pub movement: Motion,
}

pub(super) struct Brain {
    index: u64,
    next: u64,
    lock: Option<u64>,
    last: Option<u64>,
    last_fire: Option<u64>,
}

impl Brain {
    pub fn new(index: usize) -> Self {
        let index = index as u64;
        Self {
            index,
            next: 300 + 55 * index,
            lock: None,
            last: None,
            last_fire: None,
        }
    }

    // 重新露头须从零瞄准。时间跳变不得跨越一段未观察的遮挡直接判定命中。
    pub fn step(&mut self, tick: u64, distance: f32, visible: bool, hurt: bool) -> Decision {
        let ready = distance.is_finite() && (0.0..15.0).contains(&distance) && visible;
        if self.last.and_then(|n| n.checked_add(1)) != Some(tick) || !ready || hurt {
            self.lock = None;
        }
        self.last = Some(tick);
        let mut result = Decision {
            fire: false,
            aiming: false,
            movement: Motion::Hold,
        };
        if !distance.is_finite() || distance < 0.0 {
            return result;
        }
        if hurt {
            self.next = self.next.max(tick + AIM_TICKS + 12);
        } else if ready && tick + AIM_TICKS >= self.next {
            let start = *self.lock.get_or_insert(tick);
            if tick - start >= AIM_TICKS {
                result.fire = true;
                self.last_fire = Some(tick);
                self.next = tick + 213 + 17 * (self.index % 3);
                self.lock = None;
            } else {
                result.aiming = true;
            }
            return result;
        }
        // 开火后的短暂回正留给玩家反击窗口。相邻哨兵采用不同的横移方向与换向时刻。
        if self.last_fire.is_some_and(|t| tick.saturating_sub(t) < 17) {
            return result;
        }
        let alternate = ((tick + self.index * 37) / 117 + self.index) % 2 != 0;
        result.movement = if distance < 3.0 || (hurt && distance < 6.) {
            Motion::Retreat
        } else if !visible || distance > 8.5 + (self.index % 3) as f32 {
            Motion::Advance
        } else if alternate {
            Motion::Left
        } else {
            Motion::Right
        };
        result
    }
}

#[cfg(test)]
#[path = "tactics_tests.rs"]
mod tests;
