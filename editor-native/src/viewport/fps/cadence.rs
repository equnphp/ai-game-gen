//! FPS 固定步开火节奏，只记录实际开火及时间顺序。

use super::Gun;

#[derive(Clone, Copy)]
struct Shot {
    tick: u64,
    interval: u64,
    gun: Gun,
}

#[derive(Default)]
pub(super) struct Cadence {
    last: Option<Shot>,
}

impl Cadence {
    pub(super) fn ready(&self, tick: u64) -> bool {
        // 读取就绪状态不改变冷却；回退到上次实际发射之前时不可开火。
        self.last.is_none_or(|shot| {
            tick.checked_sub(shot.tick)
                .is_some_and(|elapsed| elapsed >= shot.interval)
        })
    }

    pub(super) fn fire(&mut self, tick: u64, gun: Gun) -> bool {
        if !self.ready(tick) {
            return false;
        }
        // 冷却只由本次实际开火的武器决定，切枪不会重置或延长它。
        self.last = Some(Shot {
            tick,
            interval: gun.interval(),
            gun,
        });
        true
    }

    pub(super) fn recovery(&self, tick: u64) -> f32 {
        let Some(shot) = self.last else { return 0.0 };
        let Some(age) = tick.checked_sub(shot.tick) else {
            return 0.0;
        };
        shot.interval.saturating_sub(age) as f32 / shot.interval as f32
    }

    pub(super) fn flash(&self, tick: u64) -> f32 {
        let Some(shot) = self.last else { return 0.0 };
        let Some(age) = tick.checked_sub(shot.tick) else {
            return 0.0;
        };
        // 按年龄计算与 tick+5 的效果一致，同时避免 u64 加法溢出。
        5u64.saturating_sub(age) as f32 / 5.0
    }

    pub(super) fn fired_gun(&self) -> Option<Gun> {
        self.last.map(|shot| shot.gun)
    }
}

#[cfg(test)]
mod tests {
    use super::{Cadence, Gun};

    #[test]
    fn mp5_has_own_timer_and_cannot_bypass_rail_cooldown() {
        let mut c = Cadence::default();
        assert!(c.fire(1, Gun::Rail));
        assert!(!c.fire(46, Gun::Mp5));
        assert!(c.fire(47, Gun::Mp5));
        assert!(!c.fire(51, Gun::Pulse));
        assert!(c.fire(52, Gun::Mp5));
    }

    #[test]
    fn default_and_light_shot_boundaries() {
        let mut cadence = Cadence::default();
        assert_eq!(cadence.fired_gun(), None);
        assert_eq!(cadence.recovery(0), 0.0);
        assert_eq!(cadence.flash(0), 0.0);
        assert!(cadence.ready(0));
        assert!(cadence.fire(0, Gun::Pulse));
        assert_eq!(cadence.fired_gun(), Some(Gun::Pulse));
        assert_eq!(cadence.recovery(0), 1.0);
        assert_eq!(cadence.recovery(4), 0.5);
        assert_eq!(cadence.recovery(7), 0.125);
        assert_eq!(cadence.recovery(8), 0.0);
        assert!(!cadence.fire(7, Gun::Rail));
        assert_eq!(cadence.fired_gun(), Some(Gun::Pulse));
        assert!(cadence.fire(8, Gun::Rail));
        assert_eq!(cadence.fired_gun(), Some(Gun::Rail));
    }

    #[test]
    fn changing_weapon_neither_resets_nor_extends_last_cooldown() {
        let mut cadence = Cadence::default();
        assert!(cadence.fire(100, Gun::Rail));
        assert!(!cadence.fire(145, Gun::Pulse));
        assert_eq!(cadence.fired_gun(), Some(Gun::Rail));
        assert!(cadence.fire(146, Gun::Pulse));
        assert!(!cadence.fire(153, Gun::Rail));
        assert!(cadence.fire(154, Gun::Rail));
    }

    #[test]
    fn flash_and_recovery_decay_from_the_actual_shot() {
        let mut cadence = Cadence::default();
        assert!(cadence.fire(10, Gun::Rail));
        assert_eq!(cadence.flash(9), 0.0);
        assert_eq!(cadence.recovery(9), 0.0);
        for age in 0..=5 {
            assert_eq!(cadence.flash(10 + age), (5 - age) as f32 / 5.0);
        }
        assert_eq!(cadence.recovery(33), 0.5);
        assert_eq!(cadence.recovery(56), 0.0);
        assert_eq!(cadence.recovery(u64::MAX), 0.0);
    }

    #[test]
    fn future_ready_queries_do_not_change_real_shot_or_cooldown() {
        let mut cadence = Cadence::default();
        assert!(cadence.ready(999));
        assert!(cadence.fire(10, Gun::Pulse));
        assert!(cadence.ready(999));
        assert!(!cadence.ready(9));
        assert!(!cadence.fire(9, Gun::Rail));
        assert!(!cadence.ready(17));
        assert!(!cadence.fire(17, Gun::Rail));
        assert_eq!(cadence.fired_gun(), Some(Gun::Pulse));
        assert!(cadence.ready(18));
        assert!(cadence.fire(18, Gun::Rail));
        assert!(!cadence.fire(17, Gun::Pulse));
    }

    #[test]
    fn near_maximum_tick_never_overflows_or_fires_early() {
        let mut cadence = Cadence::default();
        assert!(cadence.fire(u64::MAX - 3, Gun::Pulse));
        assert_eq!(cadence.flash(u64::MAX - 3), 1.0);
        assert_eq!(cadence.flash(u64::MAX), 0.4);
        assert!(!cadence.ready(u64::MAX));
        assert!(!cadence.fire(u64::MAX, Gun::Pulse));
        assert!(!cadence.fire(0, Gun::Pulse));
        assert_eq!(cadence.fired_gun(), Some(Gun::Pulse));
    }
}
