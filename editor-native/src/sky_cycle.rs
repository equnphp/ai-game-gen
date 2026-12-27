//! 所有维度共用同一条昼夜曲线。光强在线性空间计算，雾色供显示通道使用。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sky {
    pub ambient: [f32; 3],
    pub sun: [f32; 3],
    pub direction: [f32; 3],
    pub fog: [f32; 3],
}
pub(crate) fn phase(tick: u64) -> f32 {
    // 一个昼夜六分钟。先在整数域求余，避免长时间运行和读档丢失相位。
    (tick % 21600) as f32 / 900.
}
fn ramp(x: f32) -> f32 {
    let a = x.clamp(0., 1.);
    a * a * (3. - 2. * a)
}
fn mix(a: [f32; 3], b: [f32; 3], x: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * x)
}
pub(crate) fn sample(hour: f32, cloud: f32) -> Sky {
    let hour = if hour.is_finite() {
        hour.rem_euclid(24.)
    } else {
        16.
    };
    let cloud = if cloud.is_finite() {
        cloud.clamp(0., 1.)
    } else {
        0.
    };
    let (x, y) = ((hour - 12.) * std::f32::consts::TAU / 24.).sin_cos();
    let dir = [x, y * 0.92, y * 0.39191836];
    let day = ramp((y + 0.14) / 0.52);
    let high = ramp(y / 0.72);
    let warm = (1. - high) * day;
    let horizon = mix([0.086, 0.134, 0.235], [0.29, 0.35, 0.42], day);
    let ambient = mix(horizon, [0.51, 0.54, 0.60], cloud * day);
    let direct = mix([1.32, 0.54, 0.23], [0.97, 0.88, 0.72], high);
    // 太阳没入地平线后只保留漫射天光，不从地面以下照亮立面。
    let sun = direct.map(|v| v * ramp(y / 0.19) * (1. - 0.91 * cloud));
    let fog = mix([0.055, 0.097, 0.21], [0.59, 0.81, 0.91], day);
    let fog = mix(
        mix(fog, [0.98, 0.58, 0.39], warm),
        [0.62, 0.67, 0.72],
        cloud * day,
    );
    Sky {
        ambient,
        sun,
        direction: dir,
        fog,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 逐字段近似比较（容差仅吸收浮点舍入），并顺带校验 fog 落在 sRGB 0..1、方向保持单位长度。
    fn close(a: &Sky, b: &Sky) {
        for i in 0..3 {
            assert!((a.ambient[i] - b.ambient[i]).abs() < 1e-4);
            assert!((a.sun[i] - b.sun[i]).abs() < 1e-4);
            assert!((a.fog[i] - b.fog[i]).abs() < 1e-4);
            assert!((a.direction[i] - b.direction[i]).abs() < 1e-4);
            assert!((0.0..=1.0).contains(&a.fog[i]), "fog 越界 ch={i}");
        }
        let d = a.direction;
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        assert!((len - 1.0).abs() < 1e-3, "方向未单位化");
    }

    #[test]
    fn invalid_and_extreme_inputs_stay_bounded() {
        // 非有限小时回退 16 时、非有限云量按晴天：输出与基准采样一致。
        let base = sample(16.0, 0.25);
        for h in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            close(&sample(h, 0.25), &base);
        }
        let clear = sample(10.0, 0.0);
        for c in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            close(&sample(10.0, c), &clear);
        }
        // 云量钳制到 0..1：越界与边界等价。
        close(&sample(12.0, 5.0), &sample(12.0, 1.0));
        close(&sample(12.0, -3.0), &sample(12.0, 0.0));
        // 任意有限小时含极端量级：结果须有限有界（自比仅为复用上面的 sanity 校验）。
        for h in [-1e30, -73.5, 0.0, 24.0, 1e9, 1e30, f32::MAX] {
            close(&sample(h, 0.0), &sample(h, 0.0));
        }
    }

    #[test]
    fn day_night_transition_is_continuous() {
        // 以 0.02 小时步进扫过全天：相邻采样不允许跳变，方向始终单位。
        let mut prev = sample(0.0, 0.0);
        let mut t = 0.0f32;
        while t < 24.0 {
            let s = sample(t, 0.0);
            for i in 0..3 {
                assert!(
                    (s.ambient[i] - prev.ambient[i]).abs() < 0.1,
                    "ambient 跳变 t={t} ch={i}"
                );
                assert!(
                    (s.sun[i] - prev.sun[i]).abs() < 0.1,
                    "sun 跳变 t={t} ch={i}"
                );
                assert!(
                    (s.fog[i] - prev.fog[i]).abs() < 0.1,
                    "fog 跳变 t={t} ch={i}"
                );
                assert!(
                    (s.direction[i] - prev.direction[i]).abs() < 0.05,
                    "方向跳变 t={t} ch={i}"
                );
            }
            prev = s;
            t += 0.02;
        }
    }

    #[test]
    fn overcast_weakens_colored_direct_sun() {
        // 彩色直射光随云量减弱：全阴时至少减半，环境光保持可读。
        let clear = sample(12.0, 0.0);
        let grey = sample(12.0, 1.0);
        for i in 0..3 {
            assert!(grey.sun[i] < clear.sun[i], "阴天直射不应增强 ch={i}");
        }
        assert!(grey.sun[0] < clear.sun[0] * 0.5, "全阴直射应显著减弱");
        assert!(grey.ambient.iter().all(|&v| v > 0.05), "阴天环境光应可读");
    }

    #[test]
    fn cycles_periodically_and_direction_follows_schedule() {
        // sample 以 24 小时为周期：h 与 h±24 输出一致（含负小时回绕）。
        for h in [0.5f32, 6.0, 12.0, 18.0, 23.5] {
            close(&sample(h, 0.4), &sample(h + 24.0, 0.4));
            close(&sample(h, 0.4), &sample(h - 24.0, 0.4));
        }
        // phase 以 21600 tick 对应一个 24 小时周期：跨周期同相位输出一致。
        for tick in [0u64, 1, 5400, 10800, 16200, 21599] {
            close(&sample(phase(tick), 0.3), &sample(phase(tick + 21600), 0.3));
        }
        // 方向：y 轴向上，正午太阳在上空，清晨 x 为负、傍晚 x 为正。
        assert!(sample(12.0, 0.0).direction[1] > 0.7, "正午太阳应在上空");
        assert!(sample(8.0, 0.0).direction[0] < 0.0, "清晨 x 应为负");
        assert!(sample(16.0, 0.0).direction[0] > 0.0, "傍晚 x 应为正");
    }
}
