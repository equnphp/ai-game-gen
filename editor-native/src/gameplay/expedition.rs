//! 跨幕击倒账本：仅由宿主以已提交的真实击倒驱动，不接受外部状态反序列化。

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Expedition {
    // 32 幕各 6 个目标，固定位置避免集合顺序影响保存字节。
    claimed: [u8; 24],
    xp: u16,
    defeats: u16,
    // 逐敌经验与委托经验不能混作同一笔；未启用委托的历史序列化不变。
    #[serde(skip_serializing_if = "zero")]
    quest_xp: u16,
    #[serde(skip_serializing_if = "zero")]
    social_xp: u16,
}

fn zero(n: &u16) -> bool {
    *n == 0
}

impl Expedition {
    pub(super) fn settle_quest(&mut self, progress: &super::quest::Progress) {
        // 从同一候选帧的已兑现奖励派生，重访、回放和重试不会累加。
        self.quest_xp = progress.reward();
    }
    // 新任务链和旧委托互斥，重放总额覆盖写入，出关和重试不能重复加经验。
    pub(super) fn settle_chain(&mut self, progress: &super::chain::Progress) {
        self.quest_xp = progress.xp();
    }
    // 只投影已完成的居民账本，不覆盖旧任务链，重放时不做累加。
    pub(super) fn settle_social(&mut self, xp: u16) {
        self.social_xp = xp;
    }
    pub(super) fn applied_bonus(&self, individual: bool, participating: bool) -> u16 {
        if individual {
            self.bonus()
        } else if participating {
            ((self.quest_xp + self.social_xp) / 100).min(10) * 5
        } else {
            (self.social_xp / 100).min(10) * 5
        }
    }
    /// 调用方必须先确认该幕对应目标实际已被击倒；账本只负责边界与幂等。
    pub fn record(&mut self, scene: u16, target: u16, xp: u16) -> bool {
        if scene >= 32 || target >= 6 || !(1..=100).contains(&xp) {
            return false;
        }
        let index = usize::from(scene) * 6 + usize::from(target);
        let byte = index / 8;
        let bit = 1u8 << (index % 8);
        if self.claimed[byte] & bit != 0 {
            return false;
        }
        // 最多 192 次、每次 100 经验，计数与经验均不会溢出 u16。
        self.claimed[byte] |= bit;
        self.xp += xp;
        self.defeats += 1;
        true
    }

    pub fn xp(&self) -> u16 {
        self.xp + self.quest_xp + self.social_xp
    }
    pub fn defeats(&self) -> u16 {
        self.defeats
    }

    /// 每完整 100 经验增加 5 点，上限 50 点。
    pub fn bonus(&self) -> u16 {
        (self.xp() / 100).min(10) * 5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(value: &Expedition) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    #[test]
    fn same_target_in_different_scenes_and_duplicate_are_independent() {
        let mut value = Expedition::default();
        assert!(value.record(0, 0, 40));
        assert!(value.record(1, 0, 60));
        assert_eq!((value.xp(), value.defeats(), value.bonus()), (100, 2, 5));
        let before = bytes(&value);
        assert!(!value.record(0, 0, 100));
        assert_eq!(bytes(&value), before);
    }

    #[test]
    fn invalid_inputs_preserve_exact_serialization() {
        let mut value = Expedition::default();
        assert!(value.record(31, 5, 1));
        let before = bytes(&value);
        for (scene, target, xp) in [
            (32, 0, 1),
            (0, 6, 1),
            (0, 0, 0),
            (0, 0, 101),
            (u16::MAX, u16::MAX, u16::MAX),
        ] {
            assert!(!value.record(scene, target, xp));
            assert_eq!(bytes(&value), before);
        }
    }

    #[test]
    fn bonus_uses_whole_hundreds_and_is_capped() {
        let mut value = Expedition::default();
        assert!(value.record(0, 0, 99));
        assert_eq!(value.bonus(), 0);
        assert!(value.record(0, 1, 1));
        assert_eq!(value.bonus(), 5);
        for id in 2..6 {
            assert!(value.record(0, id, 100));
        }
        for id in 0..4 {
            assert!(value.record(1, id, 100));
        }
        assert_eq!((value.xp(), value.bonus()), (900, 45));
        assert!(value.record(1, 4, 100));
        assert_eq!((value.xp(), value.bonus()), (1000, 50));
        assert!(value.record(1, 5, 100));
        assert_eq!(value.bonus(), 50);
    }

    #[test]
    fn full_capacity_is_bounded_and_serialization_order_independent() {
        let mut forward = Expedition::default();
        let mut reverse = Expedition::default();
        for scene in 0..32 {
            for target in 0..6 {
                assert!(forward.record(scene, target, 100));
            }
        }
        for scene in (0..32).rev() {
            for target in (0..6).rev() {
                assert!(reverse.record(scene, target, 100));
            }
        }
        assert_eq!(
            (forward.xp(), forward.defeats(), forward.bonus()),
            (19_200, 192, 50)
        );
        assert_eq!(bytes(&forward), bytes(&reverse));
        assert!(bytes(&forward).len() < 200);
        let before = bytes(&forward);
        assert!(!forward.record(31, 5, 1));
        assert_eq!(bytes(&forward), before);
    }
}
