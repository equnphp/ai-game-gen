//! 等级经验门槛与相对基础属性的累计增量；不修改角色运行状态。

const INVALID: &str = "RPG_GROWTH_INVALID";
const MAX_BONUS: u32 = 1_000_000;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StatBonus {
    pub attack: u32,
    pub defense: u32,
    pub max_hp: u32,
    pub max_stamina: u32,
}

impl StatBonus {
    pub fn valid(&self) -> bool {
        [self.attack, self.defense, self.max_hp, self.max_stamina]
            .into_iter()
            .all(|value| value <= MAX_BONUS)
    }

    /// 仅检查整数溢出；最终属性和合同上限由调用方独立裁决。
    pub fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            attack: self.attack.checked_add(other.attack)?,
            defense: self.defense.checked_add(other.defense)?,
            max_hp: self.max_hp.checked_add(other.max_hp)?,
            max_stamina: self.max_stamina.checked_add(other.max_stamina)?,
        })
    }

    fn no_less_than(self, previous: Self) -> bool {
        self.attack >= previous.attack
            && self.defense >= previous.defense
            && self.max_hp >= previous.max_hp
            && self.max_stamina >= previous.max_stamina
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LevelStep {
    pub xp: u64,
    pub bonus: StatBonus,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct GrowthTable {
    // 只在构造时接收并校验；外部不能修改门槛或累计增量。
    levels: Vec<LevelStep>,
}

impl GrowthTable {
    pub fn new(levels: Vec<LevelStep>) -> Result<Self, &'static str> {
        if !(1..=100).contains(&levels.len())
            || levels[0].xp != 0
            || levels.iter().any(|level| !level.bonus.valid())
            || levels
                .windows(2)
                .any(|pair| pair[1].xp <= pair[0].xp || !pair[1].bonus.no_less_than(pair[0].bonus))
        {
            return Err(INVALID);
        }
        Ok(Self { levels })
    }

    /// 选择不超过当前经验的最高门槛，结果等级从 1 开始。
    pub fn level_at(&self, xp: u64) -> (u16, StatBonus) {
        let index = self.levels.partition_point(|level| level.xp <= xp) - 1;
        ((index + 1) as u16, self.levels[index].bonus)
    }

    pub fn max_bonus(&self) -> StatBonus {
        self.levels[self.levels.len() - 1].bonus
    }

    pub fn max_xp(&self) -> u64 {
        self.levels[self.levels.len() - 1].xp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(xp: u64, bonus: StatBonus) -> LevelStep {
        LevelStep { xp, bonus }
    }

    #[test]
    fn bonus_limits_and_checked_add_have_distinct_contracts() {
        let max = StatBonus {
            attack: MAX_BONUS,
            defense: MAX_BONUS,
            max_hp: MAX_BONUS,
            max_stamina: MAX_BONUS,
        };
        assert!(StatBonus::default().valid());
        assert!(max.valid());
        for bad in [
            StatBonus {
                attack: MAX_BONUS + 1,
                ..Default::default()
            },
            StatBonus {
                defense: MAX_BONUS + 1,
                ..Default::default()
            },
            StatBonus {
                max_hp: MAX_BONUS + 1,
                ..Default::default()
            },
            StatBonus {
                max_stamina: MAX_BONUS + 1,
                ..Default::default()
            },
        ] {
            assert!(!bad.valid());
        }
        let above_limit = max
            .checked_add(StatBonus {
                attack: 1,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(above_limit.attack, MAX_BONUS + 1);
        assert!(!above_limit.valid(), "checked_add 不能代替上限裁决");
        for saturated in [
            StatBonus {
                attack: u32::MAX,
                ..Default::default()
            },
            StatBonus {
                defense: u32::MAX,
                ..Default::default()
            },
            StatBonus {
                max_hp: u32::MAX,
                ..Default::default()
            },
            StatBonus {
                max_stamina: u32::MAX,
                ..Default::default()
            },
        ] {
            let one = StatBonus {
                attack: 1,
                defense: 1,
                max_hp: 1,
                max_stamina: 1,
            };
            assert_eq!(saturated.checked_add(one), None);
        }
        let sum = StatBonus {
            attack: 1,
            defense: 2,
            max_hp: 3,
            max_stamina: 4,
        }
        .checked_add(StatBonus {
            attack: 5,
            defense: 6,
            max_hp: 7,
            max_stamina: 8,
        })
        .unwrap();
        assert_eq!(
            sum,
            StatBonus {
                attack: 6,
                defense: 8,
                max_hp: 10,
                max_stamina: 12
            }
        );
    }

    #[test]
    fn threshold_edges_and_multiple_level_jump() {
        let one = StatBonus {
            attack: 2,
            ..Default::default()
        };
        let two = StatBonus {
            attack: 3,
            defense: 1,
            ..Default::default()
        };
        let three = StatBonus {
            attack: 5,
            defense: 1,
            max_hp: 20,
            ..Default::default()
        };
        let table = GrowthTable::new(vec![step(0, one), step(100, two), step(500, three)]).unwrap();
        for (xp, expected) in [
            (0, (1, one)),
            (99, (1, one)),
            (100, (2, two)),
            (499, (2, two)),
            (500, (3, three)),
            (u64::MAX, (3, three)),
        ] {
            assert_eq!(table.level_at(xp), expected);
        }
        assert_eq!(table.max_bonus(), three);
        assert_eq!(table.max_xp(), 500);
    }

    #[test]
    fn count_boundaries_and_maximum_experience() {
        assert!(GrowthTable::new(vec![]).is_err());
        let single = GrowthTable::new(vec![step(0, StatBonus::default())]).unwrap();
        assert_eq!(single.level_at(u64::MAX).0, 1);
        assert_eq!(single.max_xp(), 0);
        let hundred: Vec<_> = (0..100).map(|xp| step(xp, StatBonus::default())).collect();
        let table = GrowthTable::new(hundred.clone()).unwrap();
        assert_eq!(table.level_at(u64::MAX).0, 100);
        let mut too_many = hundred;
        too_many.push(step(100, StatBonus::default()));
        assert!(GrowthTable::new(too_many).is_err());
        let extremes = GrowthTable::new(vec![
            step(0, StatBonus::default()),
            step(u64::MAX, StatBonus::default()),
        ])
        .unwrap();
        assert_eq!(extremes.level_at(u64::MAX - 1).0, 1);
        assert_eq!(extremes.level_at(u64::MAX).0, 2);
        assert_eq!(extremes.max_xp(), u64::MAX);
    }

    #[test]
    fn rejects_bad_xp_and_any_decreasing_or_invalid_bonus() {
        let zero = StatBonus::default();
        assert!(GrowthTable::new(vec![step(1, zero)]).is_err());
        assert!(GrowthTable::new(vec![step(0, zero), step(0, zero)]).is_err());
        assert!(GrowthTable::new(vec![step(0, zero), step(2, zero), step(1, zero)]).is_err());
        for first in [
            StatBonus { attack: 1, ..zero },
            StatBonus { defense: 1, ..zero },
            StatBonus { max_hp: 1, ..zero },
            StatBonus {
                max_stamina: 1,
                ..zero
            },
        ] {
            assert!(GrowthTable::new(vec![step(0, first), step(1, zero)]).is_err());
        }
        assert!(
            GrowthTable::new(vec![step(
                0,
                StatBonus {
                    attack: MAX_BONUS + 1,
                    ..zero
                }
            )])
            .is_err()
        );
        assert!(
            GrowthTable::new(vec![step(0, zero), step(1, zero)]).is_ok(),
            "等级奖励允许相同"
        );
    }
}
