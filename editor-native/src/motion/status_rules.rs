//! 状态效果的固定步规则；不负责角色状态、持久化或执行顺序。
use uuid::{Uuid, Variant};

const INVALID: &str = "COMBAT_EFFECT_INVALID";

#[derive(Copy, Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub enum EffectKind {
    Poison,
    Regeneration,
    Stun,
    AttackUp,
    DefenseUp,
    Weaken,
    ArmorBreak,
    /// 增幅按万分比计算，加值结算后应用。
    AttackRate,
    DefenseRate,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct EffectDef {
    pub id: Uuid,
    pub kind: EffectKind,
    pub magnitude: u32,
    pub duration: u32,
    pub interval: u32,
    pub max_stacks: u8,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ActiveEffect {
    pub source: Uuid,
    pub serial: u64,
    pub stacks: u8,
    pub starts: u64,
    pub until: u64,
}

impl ActiveEffect {
    /// 生效区间左闭右开，零层和倒置区间不产生有效状态。
    pub fn active(&self, tick: u64) -> bool {
        self.stacks > 0 && self.starts <= tick && tick < self.until
    }
}

impl EffectDef {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.get_version_num() != 4
            || self.id.get_variant() != Variant::RFC4122
            || !(1..=3600).contains(&self.duration)
            || !(1..=16).contains(&self.max_stacks)
        {
            return Err(INVALID);
        }
        if self.kind == EffectKind::Stun {
            if self.magnitude != 0 || self.max_stacks != 1 {
                return Err(INVALID);
            }
        } else if !(1..=100_000).contains(&self.magnitude) {
            return Err(INVALID);
        }
        match self.kind {
            EffectKind::Poison | EffectKind::Regeneration
                if !(1..=self.duration).contains(&self.interval) =>
            {
                Err(INVALID)
            }
            EffectKind::Poison | EffectKind::Regeneration => Ok(()),
            _ if self.interval != 0 => Err(INVALID),
            _ => Ok(()),
        }
    }

    /// 本步命中下步生效；同一步的重复命中也依次叠层并保留最后来源。
    pub fn apply(
        &self,
        previous: Option<ActiveEffect>,
        source: Uuid,
        serial: u64,
        tick: u64,
    ) -> Result<ActiveEffect, &'static str> {
        self.validate()?;
        let starts = tick.checked_add(1).ok_or(INVALID)?;
        let until = starts
            .checked_add(u64::from(self.duration))
            .ok_or(INVALID)?;
        let stacks = match previous {
            Some(old) => {
                // 旧状态必须属于同一规则的有效时间形状，拒绝无效层数或损坏区间。
                if old.stacks == 0
                    || old.stacks > self.max_stacks
                    || old.until.checked_sub(old.starts) != Some(u64::from(self.duration))
                {
                    return Err(INVALID);
                }
                if tick >= old.until {
                    1
                } else {
                    old.stacks.saturating_add(1).min(self.max_stacks)
                }
            }
            None => 1,
        };
        Ok(ActiveEffect {
            source,
            serial,
            stacks,
            starts,
            until,
        })
    }

    /// 周期效果从 starts+interval-1 开始结算，非法输入和非周期效果均不产出数值。
    pub fn pulse(&self, active: ActiveEffect, tick: u64) -> u32 {
        if self.validate().is_err()
            || !matches!(self.kind, EffectKind::Poison | EffectKind::Regeneration)
            || active.stacks > self.max_stacks
            || active.until.checked_sub(active.starts) != Some(u64::from(self.duration))
            || !active.active(tick)
        {
            return 0;
        }
        let elapsed = tick - active.starts;
        if (elapsed + 1) % u64::from(self.interval) != 0 {
            return 0;
        }
        self.magnitude
            .checked_mul(u32::from(active.stacks))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> Uuid {
        let mut bytes = [0_u8; 16];
        bytes[6] = 0x40;
        bytes[8] = 0x80;
        bytes[15] = n;
        Uuid::from_bytes(bytes)
    }

    fn rule(kind: EffectKind) -> EffectDef {
        EffectDef {
            id: id(1),
            kind,
            magnitude: 1,
            duration: 5,
            interval: 0,
            max_stacks: 3,
        }
    }

    #[test]
    fn validates_each_kind_and_numerical_boundaries() {
        for kind in [
            EffectKind::AttackUp,
            EffectKind::DefenseUp,
            EffectKind::Weaken,
            EffectKind::ArmorBreak,
        ] {
            let def = rule(kind);
            assert_eq!(def.validate(), Ok(()));
            assert_eq!(
                EffectDef {
                    magnitude: 100_000,
                    duration: 3600,
                    max_stacks: 16,
                    ..def
                }
                .validate(),
                Ok(())
            );
            assert!(
                EffectDef {
                    magnitude: 0,
                    ..def
                }
                .validate()
                .is_err()
            );
            assert!(
                EffectDef {
                    magnitude: 100_001,
                    ..def
                }
                .validate()
                .is_err()
            );
            assert!(EffectDef { interval: 1, ..def }.validate().is_err());
        }
        for kind in [EffectKind::Poison, EffectKind::Regeneration] {
            let def = EffectDef {
                interval: 1,
                ..rule(kind)
            };
            assert_eq!(def.validate(), Ok(()));
            assert_eq!(
                EffectDef {
                    interval: def.duration,
                    ..def
                }
                .validate(),
                Ok(())
            );
            assert!(EffectDef { interval: 0, ..def }.validate().is_err());
            assert!(
                EffectDef {
                    interval: def.duration + 1,
                    ..def
                }
                .validate()
                .is_err()
            );
        }
        let stun = EffectDef {
            magnitude: 0,
            max_stacks: 1,
            ..rule(EffectKind::Stun)
        };
        assert_eq!(stun.validate(), Ok(()));
        assert!(
            EffectDef {
                magnitude: 1,
                ..stun
            }
            .validate()
            .is_err()
        );
        assert!(
            EffectDef {
                max_stacks: 2,
                ..stun
            }
            .validate()
            .is_err()
        );
        assert!(
            EffectDef {
                interval: 1,
                ..stun
            }
            .validate()
            .is_err()
        );
        for bad in [
            EffectDef {
                id: Uuid::nil(),
                ..stun
            },
            EffectDef {
                id: Uuid::from_bytes([0xff; 16]),
                ..stun
            },
            EffectDef {
                duration: 0,
                ..stun
            },
            EffectDef {
                duration: 3601,
                ..stun
            },
            EffectDef {
                max_stacks: 0,
                ..stun
            },
            EffectDef {
                max_stacks: 17,
                ..stun
            },
        ] {
            assert!(bad.validate().is_err());
        }
    }

    #[test]
    fn same_tick_stacks_refresh_cap_and_source() {
        let def = rule(EffectKind::AttackUp);
        let one = def.apply(None, id(2), 10, 100).unwrap();
        assert_eq!((one.stacks, one.starts, one.until), (1, 101, 106));
        assert!(!one.active(100));
        assert!(one.active(101));
        assert!(one.active(105));
        assert!(!one.active(106));
        let two = def.apply(Some(one), id(3), 11, 100).unwrap();
        assert_eq!(
            (two.stacks, two.starts, two.until, two.source, two.serial),
            (2, 101, 106, id(3), 11)
        );
        let three = def.apply(Some(two), id(2), 12, 102).unwrap();
        assert_eq!((three.stacks, three.starts, three.until), (3, 103, 108));
        let capped = def.apply(Some(three), id(3), 13, 102).unwrap();
        assert_eq!(
            (capped.stacks, capped.source, capped.serial),
            (3, id(3), 13)
        );
        let last_active_tick = def.apply(Some(capped), id(2), 14, 107).unwrap();
        assert_eq!((last_active_tick.stacks, last_active_tick.starts), (3, 108));
        let expired = def.apply(Some(capped), id(2), 15, capped.until).unwrap();
        assert_eq!(
            (expired.stacks, expired.starts, expired.until),
            (1, 109, 114)
        );
    }

    #[test]
    fn periodic_values_use_active_window_and_stacks() {
        for kind in [EffectKind::Poison, EffectKind::Regeneration] {
            let def = EffectDef {
                magnitude: 4,
                interval: 2,
                ..rule(kind)
            };
            let first = def.apply(None, id(2), 1, 10).unwrap();
            let active = def.apply(Some(first), id(3), 2, 10).unwrap();
            for (tick, expected) in [
                (10, 0),
                (11, 0),
                (12, 8),
                (13, 0),
                (14, 8),
                (15, 0),
                (16, 0),
            ] {
                assert_eq!(def.pulse(active, tick), expected);
            }
            let per_tick = EffectDef { interval: 1, ..def };
            let active = per_tick.apply(None, id(2), 3, 10).unwrap();
            assert_eq!(per_tick.pulse(active, 11), 4);
            assert_eq!(per_tick.pulse(active, 15), 4);
        }
        let nonperiodic = rule(EffectKind::DefenseUp);
        let active = nonperiodic.apply(None, id(2), 1, 10).unwrap();
        assert_eq!(nonperiodic.pulse(active, 11), 0);
    }

    #[test]
    fn malformed_state_and_time_overflow_are_safe() {
        let def = EffectDef {
            interval: 1,
            ..rule(EffectKind::Poison)
        };
        assert!(def.apply(None, id(2), 0, u64::MAX).is_err());
        assert!(def.apply(None, id(2), 0, u64::MAX - 1).is_err());
        let short = EffectDef {
            duration: 1,
            interval: 1,
            ..def
        };
        let last = short.apply(None, id(2), 0, u64::MAX - 2).unwrap();
        assert_eq!((last.starts, last.until), (u64::MAX - 1, u64::MAX));
        assert_eq!(short.pulse(last, u64::MAX - 1), 1);
        assert_eq!(short.pulse(last, u64::MAX), 0);
        let active = def.apply(None, id(2), 1, 10).unwrap();
        for bad in [
            ActiveEffect {
                stacks: 0,
                ..active
            },
            ActiveEffect {
                stacks: 4,
                ..active
            },
            ActiveEffect {
                until: active.starts,
                ..active
            },
            ActiveEffect {
                until: active.until + 1,
                ..active
            },
        ] {
            assert!(def.apply(Some(bad), id(3), 2, 11).is_err());
            assert_eq!(def.pulse(bad, 11), 0);
        }
        assert_eq!(EffectDef { interval: 0, ..def }.pulse(active, 11), 0);
    }
}
