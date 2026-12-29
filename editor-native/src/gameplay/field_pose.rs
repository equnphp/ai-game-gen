//! 射击角色的局部二维关节姿态；世界朝向、视角与绘制由调用方负责。

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub feet: [[f32; 2]; 2],
    pub hands: [[f32; 2]; 2],
    pub shoulders: [[f32; 2]; 2],
    pub muzzle: [f32; 2],
    pub head: [f32; 2],
    pub flash: f32,
}

// 年龄 255 为无事件；其他超龄值不再产生残余效果。
fn envelope(age: u8, lifetime: u8) -> f32 {
    if age == u8::MAX || age >= lifetime {
        0.0
    } else {
        (f32::from(lifetime) - f32::from(age)) / f32::from(lifetime)
    }
}

pub fn sample(stride: u16, movement: [f32; 2], shot_age: u8, hurt_age: u8, crouched: bool) -> Pose {
    // 先按最大分量缩放，巨大但有限的输入也不会让归一化溢出。
    let movement = if movement.iter().all(|value| value.is_finite()) {
        movement
    } else {
        [0.0, 0.0]
    };
    let magnitude = movement[0].abs().max(movement[1].abs());
    let direction = if magnitude < 0.000_001 {
        [0.0, 0.0]
    } else {
        let scaled = [movement[0] / magnitude, movement[1] / magnitude];
        let length = scaled[0].hypot(scaled[1]);
        [scaled[0] / length, scaled[1] / length]
    };
    // 静止时即使步幅值变化也不移动双脚；负方向和侧移沿真实方向错步。
    let phase = f32::from(stride % 1440) * (std::f32::consts::TAU / 1440.0);
    let step = phase.sin() * 0.42;
    let stance = if crouched { 0.58 } else { 0.46 };
    let feet = [
        [direction[0] * step, -stance + direction[1] * step],
        [-direction[0] * step, stance - direction[1] * step],
    ];

    let shot = envelope(shot_age, 7);
    let hurt = envelope(hurt_age, 12);
    let flash = envelope(shot_age, 4);
    // 受击、蹲低和枪械后坐分别叠加；受击不会吞掉同一帧真实枪口火光。
    let torso = -0.16 * hurt - if crouched { 0.12 } else { 0.0 };
    let shoulder_width = if crouched { 0.70 } else { 0.75 };
    let gun_shift = torso - 0.22 * shot;
    Pose {
        feet,
        shoulders: [[torso, -shoulder_width], [torso, shoulder_width]],
        hands: [[0.86 + gun_shift, -0.27], [1.15 + gun_shift, 0.18]],
        muzzle: [2.1 + gun_shift, 0.0],
        head: [0.12 + torso, 0.0],
        flash,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_never_slides_and_stride_wraps() {
        let idle = sample(0, [0.0, 0.0], 255, 255, false);
        for stride in [1, 360, 720, 1439, 1440, u16::MAX] {
            assert_eq!(sample(stride, [0.0, 0.0], 255, 255, false), idle);
        }
        assert_eq!(
            sample(0, [1.0, 0.0], 255, 255, false),
            sample(1440, [1.0, 0.0], 255, 255, false)
        );
        assert_eq!(idle.flash, 0.0);
        assert!((idle.muzzle[0] - 2.1).abs() < 0.00001);
        assert_eq!(idle.shoulders, [[0.0, -0.75], [0.0, 0.75]]);
    }

    #[test]
    fn strafe_and_reverse_follow_local_movement() {
        let forward = sample(360, [1.0, 0.0], 255, 255, false);
        let back = sample(360, [-1.0, 0.0], 255, 255, false);
        let side = sample(360, [0.0, 1.0], 255, 255, false);
        assert!(forward.feet[0][0] > 0.0 && forward.feet[1][0] < 0.0);
        assert!(back.feet[0][0] < 0.0 && back.feet[1][0] > 0.0);
        assert_eq!(side.feet[0][0], 0.0);
        assert!(side.feet[0][1] > -0.46 && side.feet[1][1] < 0.46);
        assert_ne!(side.feet, forward.feet);
    }

    #[test]
    fn event_effects_combine_and_decay_without_priority_loss() {
        let idle = sample(200, [0.0, 0.0], 255, 255, false);
        let shot = sample(200, [0.0, 0.0], 0, 255, false);
        let hit = sample(200, [0.0, 0.0], 255, 0, false);
        let combined = sample(200, [0.0, 0.0], 0, 0, true);
        assert_eq!(shot.flash, 1.0);
        assert!(shot.muzzle[0] < idle.muzzle[0]);
        assert!(hit.head[0] < idle.head[0]);
        assert_eq!(combined.flash, shot.flash);
        assert!(combined.muzzle[0] < shot.muzzle[0]);
        assert!(combined.head[0] < hit.head[0]);
        assert_ne!(combined.feet, shot.feet);
        assert!(sample(200, [0.0, 0.0], 2, 255, false).flash < shot.flash);
        assert_eq!(sample(200, [0.0, 0.0], 4, 255, false).flash, 0.0);
        assert_eq!(sample(200, [0.0, 0.0], 7, 12, false), idle);
    }

    #[test]
    fn nonfinite_inputs_fail_to_idle_and_finite_extremes_stay_finite() {
        let idle = sample(360, [0.0, 0.0], 255, 255, false);
        for movement in [
            [f32::NAN, 1.0],
            [f32::INFINITY, 0.0],
            [0.0, f32::NEG_INFINITY],
        ] {
            assert_eq!(sample(360, movement, 255, 255, false), idle);
        }
        let p = sample(u16::MAX, [f32::MAX, -f32::MAX], 0, 0, true);
        assert!(
            p.feet
                .iter()
                .chain(&p.hands)
                .chain(&p.shoulders)
                .chain([&p.muzzle, &p.head])
                .flatten()
                .all(|x| x.is_finite())
        );
        assert!((0.0..=1.0).contains(&p.flash));
    }
}
