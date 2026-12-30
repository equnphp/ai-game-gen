//! 居民生活配置和确定性外观采样，不更改玩法或存档。
use super::encounter::{object, text};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Life {
    pub faction: String,
    pub rival: String,
    pub job: String,
    pub pace: u16,
    // 区域背景人口包括这位命名居民。省略时不为旧工程凭空添加路人。
    #[serde(skip_serializing_if = "single")]
    pub residents: u16,
}

fn single(n: &u16) -> bool {
    *n == 1
}
fn one() -> u16 {
    1
}
impl<'de> Deserialize<'de> for Life {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            faction: String,
            rival: String,
            job: String,
            pace: u16,
            #[serde(default = "one")]
            residents: u16,
        }
        // 复用地图对象解析器，禁止位置数组与重复字段。
        let fields: Fields = object(deserializer)?;
        let life = Self {
            faction: fields.faction,
            rival: fields.rival,
            job: fields.job,
            pace: fields.pace,
            residents: fields.residents,
        };
        if !valid_life(&life) {
            return Err(serde::de::Error::custom("居民生活配置无效"));
        }
        Ok(life)
    }
}

fn valid_life(life: &Life) -> bool {
    text(&life.faction, 8)
        && text(&life.rival, 8)
        && text(&life.job, 8)
        && life.faction != life.rival
        && (10..=60).contains(&life.pace)
        && (1..=1024).contains(&life.residents)
}

/// 核对已配置居民的阵营一致性；未出场的敌对阵营允许暂缺。
pub(super) fn validate(rows: &[super::guide::Guide]) -> bool {
    for life in rows
        .iter()
        .flat_map(|row| row.members())
        .filter_map(|row| row.life.as_ref())
    {
        if !valid_life(life) {
            return false;
        }
        for other in rows
            .iter()
            .flat_map(|row| row.members())
            .filter_map(|row| row.life.as_ref())
        {
            if (life.faction == other.faction && life.rival != other.rival)
                || (life.rival == other.faction && other.rival != life.faction)
            {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pose {
    pub offset: i32,
    pub phase: u8,
    pub facing: i8,
    pub moving: bool,
}

/// 60 Hz 采样；偏移相对调用方提供的原向导位置，pace 为毫米/步。
pub(crate) fn sample(life: &Life, tick: u64) -> Pose {
    const STAGE: u64 = 600;
    let within = tick % (STAGE * 4);
    let phase = (within / STAGE) as u8;
    let age = within % STAGE;
    let (first, second, resting_facing) = match phase {
        0 => (180i32, -460i32, 1i8),
        2 => (-460, 180, -1),
        1 => {
            return Pose {
                offset: 0,
                phase,
                facing: 1,
                moving: false,
            };
        }
        _ => {
            return Pose {
                offset: 0,
                phase,
                facing: -1,
                moving: false,
            };
        }
    };
    let speed = u64::from(life.pace.clamp(10, 60));
    let job = life
        .job
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let pause = 8 + u64::from(job % 5);
    let points = [0, first, second, 0];
    let durations = [
        u64::from((first - points[0]).unsigned_abs()).div_ceil(speed),
        u64::from((second - first).unsigned_abs()).div_ceil(speed),
        u64::from(second.unsigned_abs()).div_ceil(speed),
    ];
    let cycle = durations.iter().sum::<u64>() + 3 * pause;
    // 只启动能在本阶段内返回原点的一整圈，剩余时间停驻。
    if age >= (STAGE / cycle) * cycle {
        return Pose {
            offset: 0,
            phase,
            facing: resting_facing,
            moving: false,
        };
    }
    let mut t = age % cycle;
    for i in 0..3 {
        let from = points[i];
        let to = points[i + 1];
        let direction = if to > from { 1i8 } else { -1i8 };
        if t < durations[i] {
            let travelled = (t * speed).min(u64::from((to - from).unsigned_abs())) as i32;
            return Pose {
                offset: from + i32::from(direction) * travelled,
                phase,
                facing: direction,
                moving: true,
            };
        }
        t -= durations[i];
        if t < pause {
            return Pose {
                offset: to,
                phase,
                facing: direction,
                moving: false,
            };
        }
        t -= pause;
    }
    Pose {
        offset: 0,
        phase,
        facing: resting_facing,
        moving: false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::guide::{Guide, Topic};
    use super::*;

    fn life(faction: &str, rival: &str, job: &str, pace: u16) -> Life {
        Life {
            faction: faction.into(),
            rival: rival.into(),
            job: job.into(),
            pace,
            residents: 1,
        }
    }
    fn guide(chapter: u16, value: Option<Life>) -> Guide {
        Guide {
            shifts: Vec::new(),
            chapter,
            speaker: "林舟".into(),
            greeting: "你好".into(),
            topics: vec![Topic {
                label: "道路".into(),
                reply: "向前走".into(),
            }],
            life: value,
        }
    }

    #[test]
    fn closed_json_and_field_validation() {
        let good = r#"{"faction":"青山","rival":"赤谷","job":"守卫","pace":10}"#;
        let value: Life = serde_json::from_str(good).unwrap();
        assert_eq!(
            serde_json::from_str::<Life>(&serde_json::to_string(&value).unwrap()).unwrap(),
            value
        );
        for bad in [
            r#"["青山","赤谷","守卫",10]"#,
            r#"{"faction":"青山","faction":"青山","rival":"赤谷","job":"守卫","pace":10}"#,
            r#"{"faction":"青山","rival":"赤谷","job":"守卫","pace":10,"extra":1}"#,
            r#"{"faction":"青山","rival":"赤谷","job":"守卫","pace":true}"#,
            r#"{"faction":"青山","rival":"赤谷","job":"守卫","pace":9}"#,
            r#"{"faction":"青山","rival":"赤谷","job":"守卫","pace":61}"#,
            r#"{"faction":"青山","rival":"青山","job":"守卫","pace":10}"#,
            r#"{"faction":"青山","rival":"赤谷","job":" 守卫","pace":10}"#,
        ] {
            assert!(serde_json::from_str::<Life>(bad).is_err(), "{bad}");
        }
        assert!(valid_life(&life("青山", "赤谷", "守卫", 60)));
        assert!(!valid_life(&life("青山", "赤谷", "守\u{200b}卫", 60)));
    }

    #[test]
    fn absent_residents_and_symmetric_factions() {
        assert!(validate(&[guide(1, None)]));
        let a = life("青山", "赤谷", "守卫", 10);
        let b = life("赤谷", "青山", "农夫", 60);
        assert!(validate(&[guide(1, Some(a.clone()))]));
        assert!(validate(&[guide(1, Some(a.clone())), guide(2, Some(b))]));
        assert!(!validate(&[
            guide(1, Some(a.clone())),
            guide(2, Some(life("赤谷", "白石", "农夫", 10)))
        ]));
        assert!(!validate(&[
            guide(1, Some(a)),
            guide(2, Some(life("青山", "白石", "农夫", 10)))
        ]));
    }

    #[test]
    fn phases_are_bounded_continuous_and_repeat_without_overflow() {
        for pace in [10, 60] {
            let resident = life("青山", "赤谷", "守卫", pace);
            let mut last = sample(&resident, 0);
            assert_eq!(last.offset, 0);
            for tick in 1..=4800 {
                let p = sample(&resident, tick);
                assert!((-460..=180).contains(&p.offset));
                let delta = p.offset - last.offset;
                assert!(delta.abs() <= i32::from(pace));
                if last.moving {
                    assert_ne!(delta, 0);
                    assert_eq!(delta.signum(), i32::from(last.facing));
                } else {
                    assert_eq!(delta, 0);
                }
                assert!([-1, 1].contains(&p.facing));
                last = p;
            }
            assert_eq!(sample(&resident, 0).offset, sample(&resident, 2400).offset);
            for (tick, phase) in [(0, 0), (600, 1), (1200, 2), (1800, 3), (2400, 0)] {
                assert_eq!(sample(&resident, tick).phase, phase);
            }
            assert_eq!(sample(&resident, u64::MAX), sample(&resident, u64::MAX));
        }
    }

    #[test]
    fn walking_uses_configured_speed_and_pauses_at_endpoints() {
        for pace in [10, 17, 60] {
            let resident = life("青山", "赤谷", "守卫", pace);
            for start in [0, 1200] {
                let frames: Vec<_> = (start..start + 600)
                    .map(|tick| sample(&resident, tick))
                    .collect();
                assert!(frames.iter().any(|p| p.offset == -460 && !p.moving));
                assert!(frames.iter().any(|p| p.offset == 180 && !p.moving));
                assert!(
                    frames
                        .windows(2)
                        .any(|pair| (pair[1].offset - pair[0].offset).abs() == i32::from(pace))
                );
                assert!(frames.windows(2).any(|pair| !pair[0].moving
                    && !pair[1].moving
                    && pair[0].offset == pair[1].offset));
            }
            for tick in (600..1200).chain(1800..2400) {
                assert_eq!(sample(&resident, tick).offset, 0);
                assert!(!sample(&resident, tick).moving);
            }
        }
    }

    #[test]
    fn job_and_pace_change_the_motion() {
        let a = life("青山", "赤谷", "守卫", 10);
        let b = life("青山", "赤谷", "农夫", 10);
        let c = life("青山", "赤谷", "守卫", 60);
        assert!((0..600).any(|tick| sample(&a, tick).offset != sample(&b, tick).offset));
        assert!((0..600).any(|tick| sample(&a, tick).offset != sample(&c, tick).offset));
    }
}
