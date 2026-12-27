//! 开放世界程序化地形：纯 Rust 标准库，Y 朝上；跨块/原点连续、负远坐标准确、坡度尽量<0.5。
const EXTENT: f32 = 32768.0; // 世界边界：|x|、|z| ≤ 32768 米
fn sanitize(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-EXTENT, EXTENT)
    }
} // 输入有界化：NaN 归零、±Inf 钳制
/// 确定性整数哈希：负坐标经 `as u32` 补码包装参与运算；splitmix64 终结混合充分雪崩。
fn lattice_hash(seed: u32, xi: i32, zi: i32, layer: u32) -> u64 {
    let mut h = (seed as u64)
        ^ ((xi as u32) as u64).rotate_left(17)
        ^ ((zi as u32) as u64).rotate_left(34)
        ^ (layer as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    h
}
fn unit(h: u64) -> f32 {
    (h >> 40) as f32 / 16_777_216.0
} // 高 24 位映射 [0,1)：均为精确 f32，必小于 1
/// 值噪声：格点哈希值经五次多项式插值（C2 连续，端点导数为零，跨格线无缝）。
fn noise(seed: u32, x: f32, z: f32, layer: u32, w: f32) -> f32 {
    let (fx, fz) = (x / w, z / w);
    let (x0, z0) = (fx.floor(), fz.floor());
    let (xi, zi) = (x0 as i32, z0 as i32); // 先 floor 再转 i32：负坐标同样精确
    let (n00, n10, n01, n11) = (
        unit(lattice_hash(seed, xi, zi, layer)),
        unit(lattice_hash(seed, xi + 1, zi, layer)),
        unit(lattice_hash(seed, xi, zi + 1, layer)),
        unit(lattice_hash(seed, xi + 1, zi + 1, layer)),
    );
    let q = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (a, b) = (
        n00 + (n10 - n00) * q(fx - x0),
        n01 + (n11 - n01) * q(fx - x0),
    );
    a + (b - a) * q(fz - z0)
}
/// 地表高度（米）：80m 山丘 + 16m 过渡 + 4m 细节；振幅分配使任意点坡度 |∇h| ≤ 0.494 < 0.5。
pub(crate) fn height(seed: u32, x: f32, z: f32) -> f32 {
    let (x, z) = (sanitize(x), sanitize(z));
    5.5 * noise(seed, x, z, 0, 80.0)
        + 1.0 * noise(seed, x, z, 1, 16.0)
        + 0.22 * noise(seed, x, z, 2, 4.0)
}
/// 地表单位法线（Y 朝上）：中心差分（步长 1m）求梯度后归一化 (-dh/dx, 1, -dh/dz)。
pub(crate) fn normal(seed: u32, x: f32, z: f32) -> [f32; 3] {
    let (x, z) = (sanitize(x), sanitize(z));
    let (gx, gz) = (
        height(seed, x + 0.5, z) - height(seed, x - 0.5, z),
        height(seed, x, z + 0.5) - height(seed, x, z - 0.5),
    );
    let len = (gx * gx + gz * gz + 1.0).sqrt(); // 恒 ≥ 1，无除零风险
    [-gx / len, 1.0 / len, -gz / len]
}
/// 分块散布：对 (cx, cz, index) 经三条独立哈希通道输出 [0,1) 均匀值，同参数可重复。
pub(crate) fn scatter(seed: u32, cx: i32, cz: i32, index: u32) -> [f32; 3] {
    [
        unit(lattice_hash(seed, cx, cz, index)),
        unit(lattice_hash(
            seed ^ 0x6C07_8965,
            cx,
            cz,
            index ^ 0x1234_5679,
        )),
        unit(lattice_hash(!seed, cx, cz, index ^ 0xABCD_EF01)),
    ]
}
#[cfg(test)]
mod tests {
    use super::*;
    // 连续性与跨正负：原点、格点线（4/16/80m）与世界边界两侧极限一致
    #[test]
    fn continuous_across_origin_sign_and_lattice() {
        let eps = 0.01f32;
        for c in [
            0.0f32, 4.0, -4.0, 16.0, -16.0, 80.0, -80.0, 8192.0, -8192.0, 32768.0, -32768.0,
        ] {
            let (z, hm) = (c * 0.5 - 20.0, height(7, c, c * 0.5 - 20.0));
            let d = |q: f32, r: f32| (height(7, q, r) - hm).abs();
            assert!(
                d(c - eps, z)
                    .max(d(c + eps, z))
                    .max(d(c, z - eps))
                    .max(d(c, z + eps))
                    < 0.02,
                "c={c}"
            );
        }
    }
    // 负/远坐标与非有限输入：高度有限且落在理论区间 [0,6.72)，超界钳制、NaN 归零
    #[test]
    fn negative_far_and_nonfinite_bounded() {
        for (x, z) in [
            (0.0f32, 0.0),
            (-1.0, 1.0),
            (-8191.5, 4095.5),
            (16384.0, -16384.0),
            (-32768.0, 32768.0),
            (1e6, -1e6),
        ] {
            let h = height(7, x, z);
            assert!(
                h.is_finite() && (0.0..6.8).contains(&h),
                "x={x} z={z} h={h}"
            );
        }
        assert_eq!(height(7, f32::INFINITY, 0.0), height(7, 32768.0, 0.0));
        assert_eq!(height(7, f32::NAN, 5.0), height(7, 0.0, 5.0));
    }
    // 种子不同：两种子在长采样段上高度显著不同
    #[test]
    fn different_seeds_differ() {
        let mut diff = 0.0f32;
        for i in 0..60 {
            let x = -400.0 + i as f32 * 13.7;
            diff += (height(1, x, x * 0.5) - height(2, x, x * 0.5)).abs();
        }
        assert!(diff > 60.0, "diff={diff}");
    }
    // 法线：单位长度、严格朝上；n[1]>0.88 等价坡度 |g|<0.54，贴合 0.5 预算（可徒步）
    #[test]
    fn normals_unit_upright_walkable() {
        for i in 0..140u32 {
            let n = normal(7, -500.0 + i as f32 * 7.3, i as f32 * 1.1 - 40.0);
            assert!(
                (n[0] * n[0] + n[1] * n[1] + n[2] * n[2] - 1.0).abs() < 2e-3 && n[1] > 0.88,
                "n={n:?}"
            );
        }
    }
    // 可重复：同参数逐位一致；散布三通道互异且全部落在 [0,1)
    #[test]
    fn repeatable_and_scatter_bounded() {
        assert_eq!(height(7, -123.45, 678.9), height(7, -123.45, 678.9));
        assert_eq!(normal(7, 5.5, -6.6), normal(7, 5.5, -6.6));
        for k in 0..64u32 {
            let (s, t) = (
                scatter(7, k as i32 - 32, -(k as i32), k * 7),
                scatter(7, k as i32 - 32, -(k as i32), k * 7 + 1),
            );
            assert!(s == scatter(7, k as i32 - 32, -(k as i32), k * 7) && s != t);
            assert!(
                s[0] != s[1]
                    && s[1] != s[2]
                    && s[2] != s[0]
                    && s.iter().all(|&v| (0.0..1.0).contains(&v))
            );
        }
    }
}
