//! 通用持剑姿态：所有坐标相对脚底，朝向镜像由绘制方处理。

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwordPose {
    pub lean: f32,
    pub crouch: f32,
    pub hand: [f32; 2],
    pub tip: [f32; 2],
    pub trail: f32,
}

#[derive(Clone, Copy)]
struct Key {
    lean: f32,
    crouch: f32,
    hand: [f32; 2],
    angle: f32,
}

const REST: Key = Key {
    lean: 0.0,
    crouch: 0.0,
    hand: [0.22, 0.72],
    angle: 0.35,
};

// 平滑插值使各段在交界处位置一致，也避免姿态突然改变方向。
fn blend(a: Key, b: Key, progress: f32) -> Key {
    let x = progress.clamp(0.0, 1.0);
    if x <= 0.0 {
        return a;
    }
    if x >= 1.0 {
        return b;
    }
    let t = x * x * (3.0 - 2.0 * x);
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Key {
        lean: mix(a.lean, b.lean),
        crouch: mix(a.crouch, b.crouch),
        hand: [mix(a.hand[0], b.hand[0]), mix(a.hand[1], b.hand[1])],
        angle: mix(a.angle, b.angle),
    }
}

fn keys(stage: u8) -> (Key, Key) {
    match stage {
        // 逆向挑击先压低剑尖，再向上挑起。
        2 => (
            Key {
                lean: -0.08,
                crouch: 0.10,
                hand: [0.12, 0.57],
                angle: -1.20,
            },
            Key {
                lean: 0.14,
                crouch: 0.02,
                hand: [0.34, 0.90],
                angle: 1.35,
            },
        ),
        // 重劈举剑过肩，向前下方劈落。
        3 => (
            Key {
                lean: -0.16,
                crouch: 0.08,
                hand: [0.05, 0.97],
                angle: 2.05,
            },
            Key {
                lean: 0.20,
                crouch: 0.14,
                hand: [0.43, 0.58],
                angle: -0.95,
            },
        ),
        // 横斩保持剑身大致水平；未知阶段安全退回普通横斩。
        _ => (
            Key {
                lean: -0.10,
                crouch: 0.04,
                hand: [0.08, 0.73],
                angle: 0.48,
            },
            Key {
                lean: 0.15,
                crouch: 0.04,
                hand: [0.43, 0.70],
                angle: -0.48,
            },
        ),
    }
}

pub fn sample(swing: u16, windup: u16, active: u16, stage: u8, stun: u16) -> SwordPose {
    let mut trail = 0.0;
    let key = if stun > 0 {
        // 受击姿态优先于进攻，不产生攻击轨迹。
        Key {
            lean: -0.14,
            crouch: 0.10,
            hand: [0.12, 0.63],
            angle: 0.95,
        }
    } else if swing == 0 {
        REST
    } else {
        // 最短时段按一帧处理；放大到 u32 后相加不会溢出 u16。
        let windup = u32::from(windup.max(1));
        let active = u32::from(active.max(1));
        let tick = u32::from(swing);
        let (ready, strike) = keys(stage);
        if tick <= windup {
            blend(REST, ready, tick as f32 / windup as f32)
        } else if tick <= windup + active {
            let elapsed = tick - windup;
            // 轨迹用帧中心采样，确保有效期仅一帧时也可见。
            let midpoint = (elapsed as f32 - 0.5) / active as f32;
            trail = (std::f32::consts::PI * midpoint).sin().clamp(0.0, 1.0);
            blend(ready, strike, elapsed as f32 / active as f32)
        } else {
            blend(strike, REST, (tick - windup - active) as f32 / 13.0)
        }
    };
    let length = 0.7;
    SwordPose {
        lean: key.lean.clamp(-0.22, 0.22),
        crouch: key.crouch.clamp(0.0, 0.16),
        hand: key.hand,
        tip: [
            key.hand[0] + key.angle.cos() * length,
            key.hand[1] + key.angle.sin() * length,
        ],
        trail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_recovery_and_stun_priority() {
        let rest = sample(0, 4, 3, 1, 0);
        for stage in 1..=3 {
            assert_eq!(sample(20, 4, 3, stage, 0), rest);
            let hit = sample(6, 4, 3, stage, 1);
            assert_eq!(hit, sample(0, 4, 3, stage, 9));
            assert_eq!(hit.trail, 0.0);
            assert_ne!(hit, rest);
        }
    }

    #[test]
    fn only_active_frames_have_trail_including_single_frame() {
        for stage in 1..=3 {
            for tick in 0..=25 {
                let trail = sample(tick, 4, 3, stage, 0).trail;
                if (5..=7).contains(&tick) {
                    assert!(trail > 0.0 && trail <= 1.0);
                } else {
                    assert_eq!(trail, 0.0);
                }
            }
            assert!((sample(2, 1, 1, stage, 0).trail - 1.0).abs() < 0.00001);
            assert_eq!(sample(3, 1, 1, stage, 0).trail, 0.0);
        }
    }

    #[test]
    fn finite_bounded_and_fixed_sword_length_at_extremes() {
        for &(windup, active) in &[(0, 0), (1, 1), (12, 8), (u16::MAX, u16::MAX)] {
            for swing in [0, 1, 2, 8, 20, u16::MAX] {
                for stage in [0, 1, 2, 3, u8::MAX] {
                    let p = sample(swing, windup, active, stage, 0);
                    assert!((-0.22..=0.22).contains(&p.lean));
                    assert!((0.0..=0.16).contains(&p.crouch));
                    assert!((0.0..=1.0).contains(&p.trail));
                    assert!(p.hand.iter().chain(&p.tip).all(|v| v.is_finite()));
                    let length = (p.tip[0] - p.hand[0]).hypot(p.tip[1] - p.hand[1]);
                    assert!((length - 0.7).abs() < 0.00001);
                }
            }
        }
    }

    #[test]
    fn stages_are_distinct_and_frame_transitions_are_bounded() {
        let a = sample(12, 8, 8, 1, 0);
        let b = sample(12, 8, 8, 2, 0);
        let c = sample(12, 8, 8, 3, 0);
        assert_ne!(a.tip, b.tip);
        assert_ne!(a.tip, c.tip);
        assert_ne!(b.tip, c.tip);
        for stage in 1..=3 {
            let mut previous = sample(0, 8, 8, stage, 0);
            for tick in 1..=29 {
                let next = sample(tick, 8, 8, stage, 0);
                let displacement =
                    (next.tip[0] - previous.tip[0]).hypot(next.tip[1] - previous.tip[1]);
                assert!(
                    displacement < 0.6,
                    "阶段 {stage} 帧 {tick} 剑尖跳变 {displacement}"
                );
                previous = next;
            }
        }
        assert_eq!(sample(12, 8, 8, 0, 0), sample(12, 8, 8, 1, 0));
    }
}
