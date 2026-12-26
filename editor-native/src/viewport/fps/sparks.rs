//! 命中火花拖尾：纯函数、无状态、无外部依赖、无 unsafe。
//! 局部空间：z 沿接触法线正向，xy 为切线面；世界重力由调用者叠加。

const DT: f32 = 1.0 / 60.0; // 60Hz 固定步长（秒）
const LIFETIME: u32 = 16; // 寿命步数，age >= 16 超龄返回 None
const TRAIL_LAG: f32 = 0.8; // 拖尾滞后帧数，保证首帧即有可见长度

/// splitmix64 终混：把 seed/index 无状态打散为确定性随机位，wrapping 防溢出。
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// 24 位随机数映射到 [-1, 1)，结果有限。
fn unit(bits: u64) -> f32 {
    (bits & 0x00FF_FFFF) as f32 / 8_388_607.5 - 1.0
}

/// 单颗火花的接触点局部位移：头、尾与强度(0,1]。
/// 普通 8 粒、heavy 12 粒；age 为 60Hz 步龄（自 0 起），index 越界或超龄返回 None。
pub(super) fn trail(
    seed: u64,
    index: u32,
    age: u32,
    heavy: bool,
) -> Option<([f32; 3], [f32; 3], f32)> {
    let count = if heavy { 12 } else { 8 };
    if index >= count || age >= LIFETIME {
        return None; // 越界或超龄：本帧无此火花
    }
    let h = mix(seed ^ mix(index as u64));
    let mut dir = [
        // 方向打散：xy 全向切线，z 限法线半球 [0.25,1)，模长下界保证归一化无除零
        unit(mix(h)),
        unit(mix(h ^ 0x1111)),
        0.625 + 0.375 * unit(mix(h ^ 0x2222)),
    ];
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    for v in &mut dir {
        *v /= len;
    }
    // 速度打散到约 1.2~3.8 m/s；head = 初速 × (步龄+1) 帧，首帧即有偏移
    let speed = 2.5 + 1.3 * unit(mix(h ^ 0x3333));
    let dist = speed * DT * (age as f32 + 1.0);
    let head = [dir[0] * dist, dir[1] * dist, dir[2] * dist];
    // 拖尾：尾部沿速度方向落后固定 0.8 帧位移
    let lag = speed * DT * TRAIL_LAG;
    let tail = [
        head[0] - dir[0] * lag,
        head[1] - dir[1] * lag,
        head[2] - dir[2] * lag,
    ];
    let t = age as f32 / LIFETIME as f32; // 强度随步龄二次衰减，末帧仍 > 0
    Some((head, tail, (1.0 - t) * (1.0 - t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head_len(s: u64, i: u32, age: u32, heavy: bool) -> f32 {
        let (h, _, _) = trail(s, i, age, heavy).unwrap();
        (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt()
    }

    #[test]
    fn deterministic() {
        let a = trail(42, 3, 2, false).unwrap();
        assert_eq!(a, trail(42, 3, 2, false).unwrap()); // 同参必同果
        assert_ne!(a, trail(43, 3, 2, false).unwrap()); // seed 打散方向
        assert_ne!(a, trail(42, 4, 2, false).unwrap()); // index 打散方向
    }

    #[test]
    fn bounds_and_lifetime() {
        assert!(trail(1, 8, 0, false).is_none()); // 普通 8 粒越界
        assert!(trail(1, 12, 0, true).is_none()); // heavy 12 粒越界
        assert!(trail(1, 11, 0, true).is_some());
        assert!(trail(1, 0, 15, false).is_some()); // 寿命内末帧
        assert!(trail(1, 0, 16, false).is_none()); // 超龄
    }

    #[test]
    fn speed_range_and_finite() {
        for &(heavy, n) in &[(false, 8), (true, 12)] {
            for i in 0..n {
                let v = head_len(99, i, 3, heavy) / (DT * 4.0);
                assert!((1.2..=3.8).contains(&v)); // 速度区间
                let (_, t, k) = trail(99, i, 3, heavy).unwrap();
                assert!(t.iter().all(|x| x.is_finite()) && (0.0..=1.0).contains(&k));
            }
        }
    }

    #[test]
    fn decay_and_directions() {
        let mut prev = 1.1;
        for age in 0..16 {
            let (_, _, k) = trail(5, 2, age, false).unwrap();
            assert!(k < prev); // 强度随步龄衰减
            prev = k;
        }
        for i in 0..8 {
            let (h, _, _) = trail(7, i, 0, false).unwrap();
            assert!(h[2] > 0.0); // 方向都朝法线半球
        }
    }
}
