//! 单角色战斗数值校验和固定步整数恢复，不包含战斗状态或时间调度。

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct CombatStats {
    pub team: u16,
    pub max_hp: u32,
    pub max_stamina: u32,
    pub hp_regen_per_second: u32,
    pub stamina_regen_per_second: u32,
    pub protection_ticks: u32,
    pub block_cost: u32,
    pub block_half_angle_deg: u16,
}

impl CombatStats {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.team == 0
            || !(1..=1_000_000).contains(&self.max_hp)
            || !(1..=1_000_000).contains(&self.max_stamina)
            || self.hp_regen_per_second > 1_000_000
            || self.stamina_regen_per_second > 1_000_000
            || self.protection_ticks > 3600
            || self.block_cost > self.max_stamina
            || self.block_half_angle_deg > 180
        {
            return Err("COMBAT_STATS_INVALID");
        }
        Ok(())
    }
}

/// 固定 60 Hz 累积余数；达到上限即清除余数，避免溢出或满值后积攒恢复量。
pub(super) fn recover(value: &mut u32, remainder: &mut u32, max: u32, per_second: u32) {
    if *value >= max {
        *value = max;
        *remainder = 0;
        return;
    }
    let accrued = u64::from(*remainder) + u64::from(per_second);
    let increase = accrued / 60;
    if increase >= u64::from(max - *value) {
        *value = max;
        *remainder = 0;
    } else {
        *value += increase as u32;
        *remainder = (accrued % 60) as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimum() -> CombatStats {
        CombatStats {
            team: 1,
            max_hp: 1,
            max_stamina: 1,
            hp_regen_per_second: 0,
            stamina_regen_per_second: 0,
            protection_ticks: 0,
            block_cost: 0,
            block_half_angle_deg: 0,
        }
    }

    #[test]
    fn validates_minimum_maximum_and_blocking_boundaries() {
        assert_eq!(minimum().validate(), Ok(()));
        let maximum = CombatStats {
            team: u16::MAX,
            max_hp: 1_000_000,
            max_stamina: 1_000_000,
            hp_regen_per_second: 1_000_000,
            stamina_regen_per_second: 1_000_000,
            protection_ticks: 3600,
            block_cost: 1_000_000,
            block_half_angle_deg: 180,
        };
        assert_eq!(maximum.validate(), Ok(()));
        assert_eq!(
            CombatStats {
                block_half_angle_deg: 1,
                block_cost: 1,
                ..minimum()
            }
            .validate(),
            Ok(())
        );
        // 半角为零只表示不能格挡，不隐含修改体力消耗配置。
        assert_eq!(
            CombatStats {
                block_cost: 1,
                ..minimum()
            }
            .validate(),
            Ok(())
        );
        assert_eq!(maximum, maximum.clone());
    }

    #[test]
    fn rejects_each_out_of_range_field() {
        let cases = [
            CombatStats {
                team: 0,
                ..minimum()
            },
            CombatStats {
                max_hp: 0,
                ..minimum()
            },
            CombatStats {
                max_hp: 1_000_001,
                ..minimum()
            },
            CombatStats {
                max_stamina: 0,
                ..minimum()
            },
            CombatStats {
                max_stamina: 1_000_001,
                ..minimum()
            },
            CombatStats {
                hp_regen_per_second: 1_000_001,
                ..minimum()
            },
            CombatStats {
                stamina_regen_per_second: 1_000_001,
                ..minimum()
            },
            CombatStats {
                protection_ticks: 3601,
                ..minimum()
            },
            CombatStats {
                block_cost: 2,
                ..minimum()
            },
            CombatStats {
                block_half_angle_deg: 181,
                ..minimum()
            },
        ];
        for stats in cases {
            assert_eq!(stats.validate(), Err("COMBAT_STATS_INVALID"));
        }
    }

    #[test]
    fn recovery_carries_fraction_between_ticks_exactly() {
        let (mut value, mut remainder) = (0, 0);
        for _ in 0..59 {
            recover(&mut value, &mut remainder, 100, 1);
        }
        assert_eq!((value, remainder), (0, 59));
        recover(&mut value, &mut remainder, 100, 1);
        assert_eq!((value, remainder), (1, 0));
        let (mut value, mut remainder) = (0, 0);
        for _ in 0..100 {
            recover(&mut value, &mut remainder, 100, 7);
        }
        assert_eq!((value, remainder), (11, 40));
        recover(&mut value, &mut remainder, 100, 0);
        assert_eq!((value, remainder), (11, 40));
    }

    #[test]
    fn cap_discards_remainder_and_never_overflows() {
        let (mut value, mut remainder) = (4, 59);
        recover(&mut value, &mut remainder, 5, 2);
        assert_eq!((value, remainder), (5, 0));
        remainder = 59;
        recover(&mut value, &mut remainder, 5, 0);
        assert_eq!((value, remainder), (5, 0));
        value = 9;
        remainder = 3;
        recover(&mut value, &mut remainder, 5, 1);
        assert_eq!((value, remainder), (5, 0));
        let (mut value, mut remainder) = (u32::MAX - 1, u32::MAX);
        recover(&mut value, &mut remainder, u32::MAX, u32::MAX);
        assert_eq!((value, remainder), (u32::MAX, 0));
        recover(&mut value, &mut remainder, 0, u32::MAX);
        assert_eq!((value, remainder), (0, 0));
    }
}
