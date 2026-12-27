//! 发射器局部空间的确定性粒子采样；粒子始终从部件顶部原点发出。
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Particle {
    pub(super) position: [f32; 3],
    pub(super) radius: f32,
    /// 线性能量；零表示不可见，不绑定任何颜色空间或渲染器。
    pub(super) energy: f32,
}

// 每个粒子的伪随机参数只由种子和序号计算，不持有帧间状态。
fn mix(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}

fn unit(value: u32) -> f32 {
    (mix(value) >> 8) as f32 / 16_777_216.
}

fn smooth(value: f32) -> f32 {
    let x = value.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

/// 直接按秒采样；两秒循环，周期接缝处粒子回到原点且能量为零。
pub(super) fn sample(mist: bool, power: u8, t: f32, seed: u32, size: f32) -> Vec<Particle> {
    if !(1..=4).contains(&power) || !t.is_finite() || !size.is_finite() || size <= 0. {
        return Vec::new();
    }
    let count = usize::from(power) * 12;
    let time = t.rem_euclid(2.) * 0.5;
    let mut particles = Vec::with_capacity(count);
    for index in 0..count {
        let q = (time + index as f32 / count as f32).fract();
        let key = seed ^ (index as u32).wrapping_mul(0x9e37_79b9);
        let angle = TAU * unit(key ^ 0xa511_e9b3);
        let (s, c) = angle.sin_cos();
        let variation = unit(key ^ 0x63d8_3595);
        let cutoff = if mist { 0.8 } else { 0.85 };
        // 最后不可见的一段用于复位位置和半径；可见阶段的时间始终单调向前。
        let progress = if q <= cutoff {
            q / cutoff
        } else {
            1. - smooth((q - cutoff) / (1. - cutoff))
        };
        let visibility = smooth(q / 0.08) * smooth((cutoff - q) / 0.15);
        let particle = if mist {
            let drift = size * (0.10 + 0.18 * variation) * progress;
            Particle {
                position: [
                    c * drift,
                    size * (0.24 + 0.34 * variation) * progress,
                    s * drift,
                ],
                radius: size * (0.035 + 0.105 * progress),
                energy: 0.55 * visibility,
            }
        } else {
            // 可见段采用真实抛物线：从初速上升，随后在恒定重力下回落。
            let age = 1.7 * progress;
            let velocity = size * (1.4 + 0.8 * variation);
            let gravity = 2. * velocity / 1.7;
            let horizontal = size * (0.20 + 0.30 * unit(key ^ 0xc2b2_ae35)) * age;
            Particle {
                position: [
                    c * horizontal,
                    velocity * age - 0.5 * gravity * age * age,
                    s * horizontal,
                ],
                radius: size * (0.007 + 0.005 * visibility),
                energy: visibility,
            }
        };
        // 特别大的合法浮点输入可能使中间乘法溢出，不返回半截结果。
        if !particle.position.iter().all(|v| v.is_finite())
            || !particle.radius.is_finite()
            || particle.radius <= 0.
            || !particle.energy.is_finite()
        {
            return Vec::new();
        }
        particles.push(particle);
    }
    particles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_bounds_seed_and_time_are_deterministic() {
        for power in 1..=4 {
            let particles = sample(true, power, 0.5, 7, 1.);
            assert_eq!(particles.len(), usize::from(power) * 12);
            assert_eq!(particles, sample(true, power, 0.5, 7, 1.));
            assert_eq!(particles, sample(true, power, 2.5, 7, 1.));
            assert_ne!(particles, sample(true, power, 0.5, 8, 1.));
            assert!(
                particles
                    .iter()
                    .all(|p| p.radius > 0. && (0. ..=1.).contains(&p.energy))
            );
        }
        assert!(sample(false, 0, 0., 1, 1.).is_empty());
        assert!(sample(false, 5, 0., 1, 1.).is_empty());
        assert!(sample(false, 1, f32::NAN, 1, 1.).is_empty());
        assert!(sample(false, 1, 0., 1, 0.).is_empty());
        assert!(sample(false, 1, 0., 1, f32::INFINITY).is_empty());
    }

    #[test]
    fn mist_rises_spreads_and_grows_before_disappearing() {
        let early = sample(true, 1, 0.4, 3, 1.)[0];
        let late = sample(true, 1, 1.2, 3, 1.)[0];
        assert!(early.energy > 0. && late.energy > 0.);
        assert!(late.position[1] > early.position[1]);
        assert!(
            late.position[0].hypot(late.position[2]) > early.position[0].hypot(early.position[2])
        );
        assert!(late.radius > early.radius);
        assert_eq!(sample(true, 1, 0., 3, 1.)[0].energy, 0.);
        assert_eq!(sample(true, 1, 1.8, 3, 1.)[0].energy, 0.);
    }

    #[test]
    fn sparks_rise_then_fall_and_are_brighter_than_mist() {
        let early = sample(false, 1, 0.4, 9, 1.)[0];
        let apex = sample(false, 1, 0.85, 9, 1.)[0];
        let late = sample(false, 1, 1.4, 9, 1.)[0];
        assert!(apex.position[1] > early.position[1] && apex.position[1] > late.position[1]);
        assert!(early.energy > sample(true, 1, 0.4, 9, 1.)[0].energy);
        assert_eq!(sample(false, 1, 1.9, 9, 1.)[0].energy, 0.);
    }

    #[test]
    fn loop_seam_is_continuous_for_visible_and_hidden_channels() {
        for mist in [false, true] {
            let start = sample(mist, 1, 0., 42, 1.)[0];
            let next = sample(mist, 1, 2., 42, 1.)[0];
            let before = sample(mist, 1, 1.9999, 42, 1.)[0];
            let after = sample(mist, 1, 2.0001, 42, 1.)[0];
            assert_eq!(start, next);
            assert_eq!(start.position, [0.; 3]);
            assert_eq!(start.energy, 0.);
            for axis in 0..3 {
                assert!((before.position[axis] - after.position[axis]).abs() < 0.001);
            }
            assert!((before.radius - after.radius).abs() < 0.001);
            assert!((before.energy - after.energy).abs() < 0.001);
        }
    }
}
