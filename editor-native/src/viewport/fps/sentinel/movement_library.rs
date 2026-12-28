//! 程序姿势只输出局部关节的附加量。角色根位置、脚底支撑和握枪目标仍由调用方求解。
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::viewport) struct Sample {
    // 旋转使用弧度，蹲伏为向下的米数，肘部外展取同侧朝外为正，单位米。
    pub torso_pitch: f32,
    pub torso_roll: f32,
    pub head_yaw: f32,
    pub crouch: f32,
    pub elbow_flare: f32,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// 步频由调用方的实际行走距离决定。待机只读 60 Hz 的仿真时钟，暂停和回放不会累积漂移。
pub(in crate::viewport) fn sample(
    style: &str,
    phase: f32,
    speed: f32,
    aim: f32,
    tick: u64,
) -> Sample {
    if !phase.is_finite() || !speed.is_finite() || !aim.is_finite() {
        return Sample::default();
    }
    // 各档依次定义基础前倾、屈膝、肘部张开与观察幅度。护卫压低重心，突击收肘前倾。
    let (lean, low, flare, scan) = match style {
        "patrol" => (0.018, 0.007, 0.014, 0.18),
        "assault" => (0.082, 0.032, -0.018, 0.078),
        "guard" => (0.059, 0.077, -0.007, 0.136),
        _ => return Sample::default(),
    };

    let walk = ease(speed / 0.48);
    let run = ease((speed - 0.48) / 0.52);
    let sight = ease(aim);
    let loose = 1. - sight;
    // 行进时保留小幅身体平衡动作；瞄准时停止左右搜索并压低呼吸与摆臂。
    let sway = 1. - 0.86 * sight;
    let breath = (TAU * (tick % 216) as f32 / 216.).sin() * (1. - walk) * sway;
    let look = (TAU * (tick % 336) as f32 / 336.).sin();
    let p = phase.rem_euclid(TAU);
    let (side, forward) = p.sin_cos();
    // 重心每跨一步下沉一次，左右肩交替承重。相位加半周只交换左右侧。
    let load = forward * forward;
    let stride = walk * sway;
    Sample {
        torso_pitch: lean
            + 0.027 * walk
            + 0.069 * run
            + 0.014 * sight
            + 0.009 * breath
            + (load - 0.5) * 0.024 * stride,
        torso_roll: 0.004 * breath + side * stride * (0.032 + 0.019 * run),
        head_yaw: loose * (scan * look * (1. - 0.69 * walk) - 0.035 * side * walk),
        crouch: low + 0.007 * sight + 0.002 * breath + stride * load * (0.009 + 0.009 * run),
        elbow_flare: flare - 0.013 * sight
            + 0.003 * breath
            + stride * (0.009 * forward + 0.008 * run),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    const STYLES: [&str; 3] = ["patrol", "assault", "guard"];

    fn channels(s: Sample) -> [f32; 5] {
        [
            s.torso_pitch,
            s.torso_roll,
            s.head_yaw,
            s.crouch,
            s.elbow_flare,
        ]
    }

    #[test]
    fn posture_limits_and_invalid_inputs() {
        for style in STYLES {
            for speed in [-1., 0., 0.24, 0.48, 0.75, 1., 2.] {
                for aim in [-0.2, 0., 0.5, 1., 1.2] {
                    for i in 0..64 {
                        let s = sample(style, i as f32 * TAU / 64., speed, aim, i * 11);
                        assert!(s.torso_pitch.abs() <= 0.24 && s.torso_roll.abs() <= 0.24);
                        assert!(s.head_yaw.abs() <= 0.24);
                        assert!((0.0..=0.105).contains(&s.crouch));
                        assert!(s.elbow_flare.abs() <= 0.06);
                    }
                }
            }
        }
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(sample("guard", invalid, 1., 0., 1), Sample::default());
            assert_eq!(sample("patrol", 0., invalid, 0., 1), Sample::default());
            assert_eq!(sample("assault", 0., 1., invalid, 1), Sample::default());
        }
        assert_eq!(sample("unknown", 1., 1., 0., 1), Sample::default());
    }

    #[test]
    fn idle_has_no_stride_and_aim_settles_the_head_and_shoulders() {
        for style in STYLES {
            let idle = sample(style, 0., 0., 0., 54);
            assert_eq!(idle, sample(style, PI, 0., 0., 54));
            assert_ne!(idle, sample(style, 0., 0., 0., 0));
            assert_eq!(idle, sample(style, 0., 0., 0., 54 + 3024));
            let free = sample(style, FRAC_PI_2, 1., 0., 0);
            let aim = sample(style, FRAC_PI_2, 1., 1., 0);
            assert_eq!(aim.head_yaw, 0.);
            assert!(aim.torso_roll.abs() < 0.2 * free.torso_roll.abs());
            assert!(aim.elbow_flare < free.elbow_flare);
        }
    }

    #[test]
    fn stance_and_stride_are_continuous_at_speed_and_cycle_boundaries() {
        let base = |style| sample(style, 0., 0., 0., 0);
        assert!(base("guard").crouch > base("assault").crouch);
        assert!(base("assault").torso_pitch > base("patrol").torso_pitch);
        for style in STYLES {
            let pose = |p, v| sample(style, p, v, 0.35, u64::MAX);
            assert!(pose(0., 1.).torso_pitch > pose(0., 0.48).torso_pitch);
            assert!(
                (pose(FRAC_PI_2, 1.).torso_roll + pose(PI + FRAC_PI_2, 1.).torso_roll).abs() < 1e-6
            );
            for (a, b) in [
                (pose(0., 1.), pose(TAU, 1.)),
                (pose(0.9, 0.4799), pose(0.9, 0.4801)),
                (pose(-0.0001, 1.), pose(0.0001, 1.)),
            ] {
                for (x, y) in channels(a).into_iter().zip(channels(b)) {
                    assert!((x - y).abs() < 0.00002);
                }
            }
        }
    }
}
