//! 跨幕委托只记录真实目标身份；事实核验和固定步提交由调用方负责。

const SCENES: u16 = 32;
const KILLS_PER_SCENE: u16 = 6;
const LETTERS_PER_SCENE: u16 = 7;

fn zero(value: &u16) -> bool {
    *value == 0
}

fn positive<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
    let value = <u16 as serde::Deserialize>::deserialize(d)?;
    if value == 0 {
        return Err(serde::de::Error::custom("目标须为正数"));
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    #[serde(default, skip_serializing_if = "zero", deserialize_with = "positive")]
    pub kills: u16,
    #[serde(default, skip_serializing_if = "zero", deserialize_with = "positive")]
    pub letters: u16,
    pub xp: u16,
}

impl Plan {
    /// 目标不能超过已核实的可用数量和账本身份容量。
    pub fn valid(&self, available_kills: u16, available_letters: u16) -> bool {
        (self.kills != 0 || self.letters != 0)
            && self.kills <= available_kills
            && self.letters <= available_letters
            && self.kills <= SCENES * KILLS_PER_SCENE
            && self.letters <= SCENES * LETTERS_PER_SCENE
            && (1..=500).contains(&self.xp)
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Progress {
    // 以固定的幕号和局部身份为位序，重试、回访及不同提交顺序均不会改变编码。
    killed: [u8; 24],
    collected: [u8; 28],
    kills: u16,
    letters: u16,
    reward: u16,
}

impl Progress {
    /// 只能在当前幕目标从存活转为实际击倒后调用。
    pub fn kill(&mut self, scene: u16, index: u16) -> bool {
        if scene >= SCENES || index >= KILLS_PER_SCENE {
            return false;
        }
        let bit = usize::from(scene) * usize::from(KILLS_PER_SCENE) + usize::from(index);
        let mask = 1u8 << (bit % 8);
        if self.killed[bit / 8] & mask != 0 {
            return false;
        }
        self.killed[bit / 8] |= mask;
        self.kills += 1;
        true
    }

    /// 只能以本幕真实信件的稳定身份调用，不能用领取次数代替身份。
    pub fn letter(&mut self, scene: u16, index: u16) -> bool {
        if scene >= SCENES || index >= LETTERS_PER_SCENE {
            return false;
        }
        let bit = usize::from(scene) * usize::from(LETTERS_PER_SCENE) + usize::from(index);
        let mask = 1u8 << (bit % 8);
        if self.collected[bit / 8] & mask != 0 {
            return false;
        }
        self.collected[bit / 8] |= mask;
        self.letters += 1;
        true
    }

    pub fn kills(&self) -> u16 {
        self.kills
    }
    pub fn letters(&self) -> u16 {
        self.letters
    }
    pub fn reward(&self) -> u16 {
        self.reward
    }

    /// 计划须由调用方绑定本局；只在有效目标首次全部达成时发放。
    pub fn settle(&mut self, plan: &Plan) -> bool {
        if self.reward != 0
            || !plan.valid(SCENES * KILLS_PER_SCENE, SCENES * LETTERS_PER_SCENE)
            || self.kills < plan.kills
            || self.letters < plan.letters
        {
            return false;
        }
        self.reward = plan.xp;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(p: &Progress) -> Vec<u8> {
        serde_json::to_vec(p).unwrap()
    }

    #[test]
    fn plan_requires_target_valid_reward_and_available_capacity() {
        let valid = Plan {
            kills: 2,
            letters: 3,
            xp: 500,
        };
        assert!(valid.valid(2, 3));
        assert!(!valid.valid(1, 3));
        assert!(!valid.valid(2, 2));
        assert!(
            !Plan {
                kills: 0,
                letters: 0,
                xp: 1
            }
            .valid(100, 100)
        );
        assert!(!Plan { xp: 0, ..valid }.valid(2, 3));
        assert!(!Plan { xp: 501, ..valid }.valid(2, 3));
        assert!(
            !Plan {
                kills: 193,
                letters: 0,
                xp: 1
            }
            .valid(u16::MAX, 0)
        );
        assert!(
            !Plan {
                kills: 0,
                letters: 225,
                xp: 1
            }
            .valid(0, u16::MAX)
        );
        let one: Plan = serde_json::from_str(r#"{"kills":1,"xp":5}"#).unwrap();
        assert_eq!(
            one,
            Plan {
                kills: 1,
                letters: 0,
                xp: 5
            }
        );
        assert_eq!(
            serde_json::from_slice::<Plan>(&serde_json::to_vec(&one).unwrap()).unwrap(),
            one
        );
        assert!(serde_json::from_str::<Plan>(r#"{"kills":0,"letters":1,"xp":1}"#).is_err());
        assert!(serde_json::from_str::<Plan>(r#"{"kills":1}"#).is_err());
        assert!(
            serde_json::from_str::<Plan>(r#"{"kills":1,"letters":0,"xp":1,"extra":1}"#).is_err()
        );
    }

    #[test]
    fn separate_scenes_and_types_are_unique_and_invalid_is_unchanged() {
        let mut p = Progress::default();
        assert!(p.kill(0, 0));
        assert!(p.kill(1, 0));
        assert!(p.letter(0, 0));
        assert!(p.letter(1, 0));
        let before = bytes(&p);
        assert!(!p.kill(0, 0));
        assert!(!p.letter(0, 0));
        for (scene, index) in [(32, 0), (u16::MAX, u16::MAX)] {
            assert!(!p.kill(scene, index));
            assert!(!p.letter(scene, index));
        }
        assert!(!p.kill(0, 6));
        assert!(!p.letter(0, 7));
        assert_eq!(bytes(&p), before);
        assert_eq!((p.kills(), p.letters(), p.reward()), (2, 2, 0));
    }

    #[test]
    fn reward_is_once_only_after_all_targets_and_invalid_plan_never_settles() {
        let plan = Plan {
            kills: 1,
            letters: 1,
            xp: 125,
        };
        let mut p = Progress::default();
        let initial = bytes(&p);
        assert!(!p.settle(&plan));
        assert!(!p.settle(&Plan {
            kills: 0,
            letters: 0,
            xp: 1
        }));
        assert_eq!(bytes(&p), initial);
        assert!(p.kill(0, 0));
        assert!(!p.settle(&plan));
        assert!(p.letter(31, 6));
        assert!(p.settle(&plan));
        assert_eq!(p.reward(), 125);
        let settled = bytes(&p);
        assert!(!p.settle(&plan));
        assert!(!p.settle(&Plan { xp: 500, ..plan }));
        assert_eq!(bytes(&p), settled);
    }

    #[test]
    fn full_capacity_is_order_independent_and_cannot_overflow() {
        let mut a = Progress::default();
        let mut b = Progress::default();
        for scene in 0..SCENES {
            for index in 0..KILLS_PER_SCENE {
                assert!(a.kill(scene, index));
            }
            for index in 0..LETTERS_PER_SCENE {
                assert!(a.letter(scene, index));
            }
        }
        for scene in (0..SCENES).rev() {
            for index in (0..LETTERS_PER_SCENE).rev() {
                assert!(b.letter(scene, index));
            }
            for index in (0..KILLS_PER_SCENE).rev() {
                assert!(b.kill(scene, index));
            }
        }
        assert_eq!((a.kills(), a.letters()), (192, 224));
        assert_eq!(bytes(&a), bytes(&b));
        let plan = Plan {
            kills: 192,
            letters: 224,
            xp: 500,
        };
        assert!(a.settle(&plan));
        assert!(b.settle(&plan));
        assert_eq!(bytes(&a), bytes(&b));
        assert!(!a.kill(31, 5));
        assert!(!a.letter(31, 6));
    }
}
