//! 近战技能的有界参数和固定步时间表；命中与角色状态由执行器处理。
use uuid::{Uuid, Variant};

const INVALID: &str = "COMBAT_SKILL_INVALID";
const MAX_TICKS: u32 = 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MeleeSkill {
    pub id: Uuid,
    /// 攻击范围为双方圆脚表面之间的距离，单位毫米。
    pub reach_mm: u32,
    pub half_angle_deg: u16,
    pub damage: u32,
    pub stamina: u32,
    pub windup: u32,
    pub active: u32,
    pub recovery: u32,
    pub cooldown: u32,
    pub hitstun: u32,
    /// 是否允许在招式进行中被中断。
    pub interruptible: bool,
    /// 是否允许目标使用防御抵挡此技能。
    pub blockable: bool,
    /// 命中后的击退距离，单位毫米。
    pub knockback_mm: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StrikePhase {
    Windup,
    Active,
    Recovery,
}

impl MeleeSkill {
    /// 作者或运行入口先校验一次；时间表查询不隐式修改参数。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.get_version_num() != 4
            || self.id.get_variant() != Variant::RFC4122
            || !(1..=128_000).contains(&self.reach_mm)
            || !(1..=180).contains(&self.half_angle_deg)
            || !(1..=1_000_000).contains(&self.damage)
            || self.stamina > 1_000_000
            || self.knockback_mm > 5000
            || !(1..=MAX_TICKS).contains(&self.active)
            || [self.windup, self.recovery, self.cooldown, self.hitstun]
                .into_iter()
                .any(|ticks| ticks > MAX_TICKS)
        {
            return Err(INVALID);
        }
        Ok(())
    }

    /// 起招是第零步；所有区间左闭右开，长度为零的阶段自然跳过。
    pub fn phase(&self, elapsed: u64) -> Option<StrikePhase> {
        let windup_end = u64::from(self.windup);
        let active_end = windup_end + u64::from(self.active);
        let recovery_end = active_end + u64::from(self.recovery);
        if elapsed < windup_end {
            Some(StrikePhase::Windup)
        } else if elapsed < active_end {
            Some(StrikePhase::Active)
        } else if elapsed < recovery_end {
            Some(StrikePhase::Recovery)
        } else {
            None
        }
    }

    /// 冷却从起招时刻算起；攻击仍在进行的限制由执行器另行处理。
    pub fn ready_tick(&self, started: u64) -> Option<u64> {
        started.checked_add(u64::from(self.cooldown))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> MeleeSkill {
        MeleeSkill {
            id: Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
            reach_mm: 1,
            half_angle_deg: 1,
            damage: 1,
            stamina: 0,
            windup: 0,
            active: 1,
            recovery: 0,
            cooldown: 0,
            hitstun: 0,
            interruptible: false,
            blockable: false,
            knockback_mm: 0,
        }
    }

    #[test]
    fn minimum_and_maximum_valid_values() {
        assert_eq!(valid().validate(), Ok(()));
        let skill = MeleeSkill {
            reach_mm: 128_000,
            half_angle_deg: 180,
            damage: 1_000_000,
            stamina: 1_000_000,
            windup: 3600,
            active: 3600,
            recovery: 3600,
            cooldown: 3600,
            hitstun: 3600,
            interruptible: true,
            blockable: true,
            knockback_mm: 5000,
            ..valid()
        };
        assert_eq!(skill.validate(), Ok(()));
    }

    #[test]
    fn rejects_wrong_uuid_version_and_variant() {
        for text in [
            "00000000-0000-0000-0000-000000000000",
            "11111111-1111-1111-8111-111111111111",
            "11111111-1111-4111-0111-111111111111",
        ] {
            let skill = MeleeSkill {
                id: Uuid::parse_str(text).unwrap(),
                ..valid()
            };
            assert_eq!(skill.validate(), Err(INVALID));
        }
    }

    #[test]
    fn rejects_each_numeric_out_of_range() {
        let invalid = [
            MeleeSkill {
                reach_mm: 0,
                ..valid()
            },
            MeleeSkill {
                reach_mm: 128_001,
                ..valid()
            },
            MeleeSkill {
                half_angle_deg: 0,
                ..valid()
            },
            MeleeSkill {
                half_angle_deg: 181,
                ..valid()
            },
            MeleeSkill {
                damage: 0,
                ..valid()
            },
            MeleeSkill {
                damage: 1_000_001,
                ..valid()
            },
            MeleeSkill {
                stamina: 1_000_001,
                ..valid()
            },
            MeleeSkill {
                knockback_mm: 5001,
                ..valid()
            },
            MeleeSkill {
                windup: 3601,
                ..valid()
            },
            MeleeSkill {
                active: 0,
                ..valid()
            },
            MeleeSkill {
                active: 3601,
                ..valid()
            },
            MeleeSkill {
                recovery: 3601,
                ..valid()
            },
            MeleeSkill {
                cooldown: 3601,
                ..valid()
            },
            MeleeSkill {
                hitstun: 3601,
                ..valid()
            },
        ];
        for skill in invalid {
            assert_eq!(skill.validate(), Err(INVALID), "{skill:?}");
        }
    }

    #[test]
    fn phases_use_half_open_boundaries() {
        let skill = MeleeSkill {
            windup: 2,
            active: 3,
            recovery: 2,
            ..valid()
        };
        let expected = [
            Some(StrikePhase::Windup),
            Some(StrikePhase::Windup),
            Some(StrikePhase::Active),
            Some(StrikePhase::Active),
            Some(StrikePhase::Active),
            Some(StrikePhase::Recovery),
            Some(StrikePhase::Recovery),
            None,
        ];
        for (tick, expected) in expected.into_iter().enumerate() {
            assert_eq!(skill.phase(tick as u64), expected);
        }
        assert_eq!(skill.phase(u64::MAX), None);
    }

    #[test]
    fn zero_duration_phases_skip_without_shifting_active() {
        let instant = valid();
        assert_eq!(instant.phase(0), Some(StrikePhase::Active));
        assert_eq!(instant.phase(1), None);
        let recover = MeleeSkill {
            recovery: 1,
            ..valid()
        };
        assert_eq!(recover.phase(0), Some(StrikePhase::Active));
        assert_eq!(recover.phase(1), Some(StrikePhase::Recovery));
        assert_eq!(recover.phase(2), None);
        let wind = MeleeSkill {
            windup: 1,
            ..valid()
        };
        assert_eq!(wind.phase(0), Some(StrikePhase::Windup));
        assert_eq!(wind.phase(1), Some(StrikePhase::Active));
        assert_eq!(wind.phase(2), None);
    }

    #[test]
    fn cooldown_is_from_start_and_overflow_is_rejected() {
        assert_eq!(valid().ready_tick(u64::MAX), Some(u64::MAX));
        let skill = MeleeSkill {
            cooldown: 3600,
            windup: 3600,
            active: 3600,
            ..valid()
        };
        assert_eq!(skill.ready_tick(100), Some(3700));
        assert_eq!(skill.ready_tick(u64::MAX - 3600), Some(u64::MAX));
        assert_eq!(skill.ready_tick(u64::MAX - 3599), None);
    }
}
