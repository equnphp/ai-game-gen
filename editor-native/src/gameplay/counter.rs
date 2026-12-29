//! 识招型守卫只读上一帧已亮出的武器与同一台面的距离，不读取按键或下一帧动作。
//! 先观察、再短暂格挡。被引诱、落空或遭绕背后都有可攻击的空档。
use super::deck_guard::{Guard, Phase};

#[derive(Clone, Debug, Default, serde::Serialize)]
pub(super) struct Mind {
    visible: u8,
    brace: u8,
    cooldown: u8,
    pub clash: u8,
}
impl Mind {
    pub fn braced(&self) -> bool {
        self.brace > 0
    }
    pub fn interrupt(&mut self) {
        self.visible = 0;
        self.brace = 0;
    }
    pub fn observe(
        &mut self,
        g: &Guard,
        target: Option<[i32; 2]>,
        warning: Option<i8>,
        reach: u16,
    ) -> bool {
        self.clash = self.clash.saturating_sub(1);
        self.cooldown = self.cooldown.saturating_sub(1);
        let Some(t) = target else {
            self.interrupt();
            return false;
        };
        let forward = (t[0] - g.offset[0]) * i32::from(g.facing);
        if !(0..=i32::from(reach) + 250).contains(&forward)
            || (t[1] - g.offset[1]).abs() > 480
            || !matches!(g.phase, Phase::Patrol | Phase::Chase | Phase::Windup)
        {
            self.interrupt();
            return false;
        }
        if self.brace > 0 {
            self.brace -= 1;
            return self.braced();
        }
        // 快招、背向挥击、反击冷却期不触发。过早亮剑也会让对方的格挡窗口提前结束。
        if self.cooldown != 0 || warning != Some(-g.facing) {
            self.visible = 0;
            return false;
        }
        self.visible += 1;
        if self.visible < 4 {
            return false;
        }
        self.visible = 0;
        self.brace = 10;
        self.cooldown = 72;
        true
    }
    pub fn counter(&mut self, g: &mut Guard, damage: u16, difficulty: u8) {
        self.interrupt();
        // 只减伤，不授予无敌；反击沿用普通前摇和命中窗口，玩家可跳开或抢先打断。
        self.clash = 5;
        g.hp = g.hp.saturating_sub(damage.div_ceil(3));
        g.ticks = 0;
        if g.hp == 0 {
            g.phase = Phase::Dead;
        } else {
            g.phase = Phase::Windup;
            g.ticks = 18 - u16::from(difficulty.clamp(1, 5)) - 8;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn needs_a_visible_threat_and_has_a_cooldown() {
        let mut guard = Guard::new(70, 0);
        let target = Some([240, 0]);
        let mut ai = Mind::default();
        for p in [None, Some([-240, 0]), Some([200, 520]), Some([1500, 0])] {
            for _ in 0..12 {
                assert!(!ai.observe(&guard, p, Some(-1), 1000));
            }
        }
        for _ in 0..3 {
            assert!(!ai.observe(&guard, target, Some(-1), 1000))
        }
        assert!(!ai.observe(&guard, target, None, 1000));
        for _ in 0..3 {
            assert!(!ai.observe(&guard, target, Some(-1), 1000))
        }
        assert!(ai.observe(&guard, target, Some(-1), 1000));
        ai.counter(&mut guard, 35, 3);
        assert_eq!((guard.hp, guard.phase), (58, Phase::Windup));
        for _ in 0..7 {
            assert!(!guard.step([1100, 0], target, 3))
        }
        assert!(guard.step([1100, 0], target, 3));
        guard.reset();
        for _ in 0..65 {
            assert!(!ai.observe(&guard, target, Some(-1), 1000))
        }
    }
    #[test]
    fn backstep_breaks_defence_and_counter_can_miss_or_die() {
        let mut guard = Guard::new(2, 0);
        let mut ai = Mind::default();
        for _ in 0..4 {
            ai.observe(&guard, Some([40, 0]), Some(-1), 1000);
        }
        assert!(ai.braced());
        assert!(!ai.observe(&guard, Some([-20, 0]), Some(-1), 1000));
        assert!(!ai.braced());
        ai.counter(&mut guard, 1, 5);
        for _ in 0..14 {
            assert!(!guard.step([1100, 0], None, 5))
        }
        assert_eq!(guard.phase, Phase::Recover);
        ai.counter(&mut guard, 1, 5);
        assert_eq!((guard.hp, guard.phase), (0, Phase::Dead));
    }
}
