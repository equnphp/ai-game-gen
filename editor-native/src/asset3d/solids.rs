//! 圆角立方体网格生成。
//!
//! 构造思路：在边长 1、中心在原点的立方体六个面上布置非均匀网格，
//! 每个面内轴的中段只保留一个跨度（对应完全平坦的面心区域），两端
//! 圆角区各细分 `steps` 份；然后把每个外盒表面点投影到内盒（半边长
//! 0.5 - radius）的最近点，再沿归一化差向量推出 `radius`。平坦区、
//! 棱圆角区、角部球面区共用这一公式，因此相邻面在共享棱上的重合
//! 顶点位置与法线完全一致，三面过渡连续。

use super::Mesh;

/// 圆角半径下限：保证网格跨度不退化。
const RADIUS_MIN: f32 = 0.01;
/// 圆角半径上限：内盒半边长 0.5 - radius 必须保持为正。
const RADIUS_MAX: f32 = 0.45;
/// 圆角细分数下限。
const STEPS_MIN: usize = 1;
/// 圆角细分数上限：控制顶点规模。
const STEPS_MAX: usize = 6;

/// 生成中心在原点、完整边长 1 的圆角立方体网格。
///
/// `radius` 为圆角半径（0.01..=0.45），`steps` 为圆角弧段细分数
/// （1..=6）。非法参数返回默认空 `Mesh`，避免把无效几何写进缓存。
pub(super) fn bevel(radius: f32, steps: usize) -> Mesh {
    // NaN 与区间比较恒为 false，统一走 RangeInclusive::contains 才能拦住。
    if !(RADIUS_MIN..=RADIUS_MAX).contains(&radius) || !(STEPS_MIN..=STEPS_MAX).contains(&steps) {
        return Mesh::default();
    }

    let half = 0.5_f32; // 外盒半边长（边长 1）
    let inner = half - radius; // 内盒半边长，投影目标
    let sn = steps as f32;
    // 每轴网格点数：负侧圆角 steps+1 点 + 中段 1 点 + 正侧圆角 steps 点。
    let n = 2 * steps + 2;

    // 单轴非均匀坐标：两端圆角区各分 steps 份，中段只用一个跨度。
    let axis: Vec<f32> = (0..n)
        .map(|i| {
            if i <= steps {
                // 负侧圆角区：从 -0.5 推进到 -(0.5 - radius)
                -half + (i as f32 / sn) * radius
            } else if i == steps + 1 {
                // 中段单跨度的正端点，对应平坦面区
                inner
            } else {
                // 正侧圆角区：从 0.5 - radius 推进到 0.5
                inner + ((i - steps - 1) as f32 / sn) * radius
            }
        })
        .collect();

    let mut mesh = Mesh::default();
    mesh.positions.reserve(6 * n * n);
    mesh.normals.reserve(6 * n * n);
    mesh.indices.reserve(6 * (n - 1) * (n - 1) * 6);

    for face in 0..6 {
        let base = mesh.positions.len() as u32;
        for j in 0..n {
            for i in 0..n {
                let raw = face_outer_point(face, axis[i], axis[j], half);
                let (pos, nor) = project_to_shell(raw, inner, radius);
                mesh.positions.push(pos);
                mesh.normals.push(nor);
            }
        }
        // 每个四边形拆成两个三角形。面参数化保证 du × dv 指向外侧，
        // 因此 (p00,p10,p11) 与 (p00,p11,p01) 均为逆时针朝外。
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let v00 = base + (j * n + i) as u32;
                let v10 = v00 + 1;
                let v01 = v00 + n as u32;
                let v11 = v01 + 1;
                mesh.indices
                    .extend_from_slice(&[v00, v10, v11, v00, v11, v01]);
            }
        }
    }
    mesh
}

/// 取第 `face` 个面上网格坐标 (u, v) 对应的外盒表面点。
/// 各面的 (u, v) 方向都刻意选成 du × dv = 外法线，从而统一绕序。
fn face_outer_point(face: usize, u: f32, v: f32, half: f32) -> [f32; 3] {
    match face {
        0 => [half, u, v],  // +X：u→+Y，v→+Z（y×z = x）
        1 => [-half, v, u], // -X：u→+Z，v→+Y（z×y = -x）
        2 => [v, half, u],  // +Y：u→+Z，v→+X（z×x = y）
        3 => [u, -half, v], // -Y：u→+X，v→+Z（x×z = -y）
        4 => [u, v, half],  // +Z：u→+X，v→+Y（x×y = z）
        5 => [v, u, -half], // -Z：u→+Y，v→+X（y×x = -z）
        _ => unreachable!("face 仅取 0..6"),
    }
}

/// 把外盒表面点投影到内盒最近点，再沿归一化差向量推到 `radius`。
/// 返回（壳面位置，单位法线）。外盒表面点到内盒至少差面轴方向的
/// `radius` 距离，差向量长度恒为正，不会出现零除。
fn project_to_shell(p: [f32; 3], inner: f32, radius: f32) -> ([f32; 3], [f32; 3]) {
    // 内盒最近点：逐轴截断到 [-inner, inner]
    let near = [
        p[0].clamp(-inner, inner),
        p[1].clamp(-inner, inner),
        p[2].clamp(-inner, inner),
    ];
    let d = [p[0] - near[0], p[1] - near[1], p[2] - near[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = [d[0] / len, d[1] / len, d[2] / len];
    let pos = [
        near[0] + n[0] * radius,
        near[1] + n[1] * radius,
        near[2] + n[2] * radius,
    ];
    (pos, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 浮点容差：坐标量级为 1，f32 累积误差远小于该值。
    const EPS: f32 = 1e-4;

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    fn len(a: [f32; 3]) -> f32 {
        (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
    }
    fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
        len(sub(a, b))
    }
    fn normalized(a: [f32; 3]) -> [f32; 3] {
        let l = len(a);
        [a[0] / l, a[1] / l, a[2] / l]
    }

    #[test]
    fn invalid_radius_with_valid_steps_yields_empty_mesh() {
        // 仅半径越界（含 NaN / 无穷）、步数保持合法，独立校验半径分支
        for r in [-0.2_f32, 0.0, 0.009, 0.451, 1.0, f32::NAN, f32::INFINITY] {
            for s in 1..=6_usize {
                let m = bevel(r, s);
                assert!(
                    m.positions.is_empty() && m.normals.is_empty() && m.indices.is_empty(),
                    "r={r} s={s} 应返回空网格"
                );
            }
        }
    }

    #[test]
    fn invalid_steps_with_valid_radius_yields_empty_mesh() {
        // 仅步数越界、半径保持合法，独立校验步数分支
        for s in [0_usize, 7, 42] {
            for r in [RADIUS_MIN, 0.1, RADIUS_MAX] {
                let m = bevel(r, s);
                assert!(
                    m.positions.is_empty() && m.normals.is_empty() && m.indices.is_empty(),
                    "r={r} s={s} 应返回空网格"
                );
            }
        }
        // 合法闭边界仍能产出有效网格
        assert!(!bevel(RADIUS_MIN, STEPS_MIN).positions.is_empty());
        assert!(!bevel(RADIUS_MAX, STEPS_MAX).positions.is_empty());
    }

    #[test]
    fn grid_counts_match_face_layout() {
        for steps in 1..=6_usize {
            let m = bevel(0.25, steps);
            let n = 2 * steps + 2;
            assert_eq!(m.positions.len(), 6 * n * n, "steps={steps} 顶点数不符");
            assert_eq!(
                m.normals.len(),
                m.positions.len(),
                "steps={steps} 法线数不符"
            );
            assert_eq!(
                m.indices.len(),
                36 * (n - 1) * (n - 1),
                "steps={steps} 索引数不符"
            );
            assert!(
                m.indices.iter().all(|k| (*k as usize) < m.positions.len()),
                "索引越界"
            );
        }
    }

    #[test]
    fn vertices_on_shell_with_unit_outward_normals() {
        for radius in [0.01_f32, 0.12, 0.45] {
            let m = bevel(radius, 4);
            let inner = 0.5 - radius;
            for (p, n) in m.positions.iter().zip(m.normals.iter()) {
                // 整体包容于边长 1 的外盒内
                for c in p {
                    assert!(c.abs() <= 0.5 + EPS, "顶点超出外盒");
                }
                // 到内盒最近点的距离恒等于 radius，且方向即存储的法线
                let near = [
                    p[0].clamp(-inner, inner),
                    p[1].clamp(-inner, inner),
                    p[2].clamp(-inner, inner),
                ];
                let d = sub(*p, near);
                assert!((len(d) - radius).abs() <= EPS, "顶点不在壳面上");
                let nd = normalized(d);
                for k in 0..3 {
                    assert!((nd[k] - n[k]).abs() <= EPS, "法线与投影方向不符");
                }
                assert!((len(*n) - 1.0).abs() <= EPS, "法线未归一化");
                // 凸体中心在原点，法线必须朝外
                assert!(dot(*n, *p) > 0.0, "存在朝内法线");
            }
        }
    }

    #[test]
    fn triangles_ccw_outward_without_degeneracy() {
        let m = bevel(0.2, 2);
        for t in m.indices.chunks_exact(3) {
            let (a, b, c) = (
                m.positions[t[0] as usize],
                m.positions[t[1] as usize],
                m.positions[t[2] as usize],
            );
            let cr = cross(sub(b, a), sub(c, a));
            // 叉积长度即两倍有向面积，必须明显非零（无退化三角形）
            assert!(len(cr) > 1e-6, "出现退化三角形");
            // 逆时针朝外：三角形面法向应与三顶点平均法线同向
            let n_avg = [
                (m.normals[t[0] as usize][0]
                    + m.normals[t[1] as usize][0]
                    + m.normals[t[2] as usize][0])
                    / 3.0,
                (m.normals[t[0] as usize][1]
                    + m.normals[t[1] as usize][1]
                    + m.normals[t[2] as usize][1])
                    / 3.0,
                (m.normals[t[0] as usize][2]
                    + m.normals[t[1] as usize][2]
                    + m.normals[t[2] as usize][2])
                    / 3.0,
            ];
            assert!(dot(cr, n_avg) > 0.0, "绕序不是逆时针朝外");
        }
    }

    #[test]
    fn coincident_seam_vertices_share_normals() {
        // 相邻面共享棱上的重合顶点必须法线一致，三面过渡才连续
        let m = bevel(0.15, 2);
        let pos = &m.positions;
        for i in 0..pos.len() {
            for j in (i + 1)..pos.len() {
                if dist(pos[i], pos[j]) < 1e-5 {
                    assert!(
                        dist(m.normals[i], m.normals[j]) < 1e-5,
                        "接缝重合顶点法线不一致: {i} vs {j}"
                    );
                }
            }
        }
    }

    #[test]
    fn flat_region_normals_align_with_face_axes() {
        // steps=1 时每面中心 2×2 顶点完全落在平坦区，法线应为精确面轴
        let m = bevel(0.05, 1);
        let n = 2 * 1 + 2;
        for face in 0..6_usize {
            let sign = if face % 2 == 0 { 1.0_f32 } else { -1.0 };
            let mut expected = [0.0_f32; 3];
            expected[face / 2] = sign;
            for j in 1..=(n - 2) {
                for i in 1..=(n - 2) {
                    let idx = face * n * n + j * n + i;
                    for k in 0..3 {
                        assert!(
                            (m.normals[idx][k] - expected[k]).abs() <= 1e-6,
                            "平坦区法线偏离面轴"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bounding_box_is_unit_cube() {
        let m = bevel(0.3, 3);
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for p in &m.positions {
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        // 平坦面心贴住外盒：整体尺寸恰为 1 且中心在原点
        for k in 0..3 {
            assert!((max[k] - 0.5).abs() <= EPS, "尺寸不足 1");
            assert!((min[k] + 0.5).abs() <= EPS, "中心偏离原点");
        }
    }
}
