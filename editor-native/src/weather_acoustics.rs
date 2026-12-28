//! 60 Hz 气象脉冲只在上升沿安排一次雷声，不由渲染帧数或音频线程时钟决定。
const DELAY_MIN: u64 = 24;
/// 延迟跨度：24 + [0, 66) → 24..=89，整体落在 24..90 区间。
const DELAY_SPAN: u64 = 66;
/// 单次前进超过该步数视为时间轴断裂（跳跃 > 120 步）。
const MAX_STEP: u64 = 120;

/// 非线性整数混淆（splitmix64 风格），用于从种子与序号推导确定性延迟。
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x
}

#[derive(Default)]
pub(crate) struct Thunder {
    last: Option<(u64, u32)>,
    flashing: bool,
    due: Option<u64>,
    counter: u64,
    current: u64,
}

impl Thunder {
    // 切换场景时取消未到期的声音，但保留单调事件号，防止输出端错过下一声。
    pub(crate) fn reset(&mut self) {
        self.last = None;
        self.flashing = true;
        self.due = None;
        self.current = 0;
    }

    pub(crate) fn update(&mut self, tick: u64, flash: f32, seed: u32) -> u64 {
        let flashing = flash.is_finite() && flash > 0.;
        if self.last == Some((tick, seed)) {
            return self.current;
        }
        if self
            .last
            .is_some_and(|(t, s)| s != seed || !(t..=t.saturating_add(MAX_STEP)).contains(&tick))
        {
            self.reset();
        }
        self.last = Some((tick, seed));
        if flashing && !self.flashing && self.due.is_none() {
            self.counter = self.counter.wrapping_add(1).max(1);
            let delay = DELAY_MIN
                + mix(u64::from(seed) ^ self.counter.wrapping_mul(0x9e37_79b9_7f4a_7c15))
                    % DELAY_SPAN;
            self.due = tick.checked_add(delay);
        }
        self.flashing = flashing;
        if self.due.is_some_and(|due| tick >= due) {
            self.current = self.counter;
            self.due = None;
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sustained_flash_pause_and_next_event() {
        let mut t = Thunder::default();
        for tick in 10..34 {
            assert_eq!(t.update(tick, 1., 3), 0);
        }
        let due = t.due.unwrap();
        assert!((34..100).contains(&due));
        assert_eq!(t.update(due, 1., 3), 1);
        assert_eq!(t.update(due, 0., 3), 1);
        assert_eq!(t.update(due + 1, 1., 3), 1);
        assert!(t.due.is_none());
        t.update(due + 2, 0., 3);
        assert_eq!(t.update(due + 3, 1., 3), 1);
        assert_eq!(t.update(due + 93, 0., 3), 2);
    }
    #[test]
    fn boundaries_never_replay_old_event() {
        for (tick, seed) in [(5, 0), (131, 0), (10, 1)] {
            let mut t = Thunder::default();
            t.update(10, 1., 0);
            assert_eq!(t.update(tick, 1., seed), 0);
            assert_eq!(t.update(tick + 120, 0., seed), 0);
            t.update(tick + 121, 1., seed);
            assert_eq!(t.update(tick + 241, 0., seed), 2);
        }
        let mut t = Thunder::default();
        for (tick, flash) in [(0, f32::NAN), (2, f32::INFINITY), (3, -1.)] {
            t.update(tick, flash, 0);
            assert!(t.due.is_none());
        }
        assert_eq!(Thunder::default().update(u64::MAX, 1., 0), 0);
    }
}
