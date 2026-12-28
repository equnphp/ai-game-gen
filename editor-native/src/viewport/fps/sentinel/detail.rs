//! 在原始绑定空间处理内置人物的轮廓。只认完整的封闭截面和硬边面板，
//! 未知拓扑原样保留。动态眼睑、手指和衣摆由绑定器按各档网格生成，不在此抽取。
use super::*;
use std::f32::consts::TAU;

pub(super) fn refine(slot: usize, mesh: &mut Mesh) {
    if matches!(slot, 0 | 5 | 10..=13) {
        return;
    }
    if let Some(mut out) = build(slot, mesh, true) {
        tailoring(slot, &mut out);
        *mesh = out;
    }
}

pub(super) fn simplify(slot: usize, mesh: &mut Mesh) {
    if matches!(slot, 5 | 10..=13) {
        return;
    }
    if let Some(out) = build(slot, mesh, false) {
        *mesh = out;
    }
}

// 截面相邻圈的第一个三角形携带周向步长。完整核对拓扑后才重采样，
// 不通过空间阈值合并不相连的袖口、护膝、眼眶和薄织带。
fn loft_size(indices: &[u32], base: usize) -> Option<(usize, usize)> {
    let n = (*indices.get(2)? as usize).checked_sub(base)?;
    if !matches!(n, 10 | 16) {
        return None;
    }
    let mut strips = 0;
    while let Some(ring) = indices.get(strips * n * 6..(strips + 1) * n * 6) {
        let start = base + strips * n;
        if !ring.chunks_exact(6).enumerate().all(|(i, t)| {
            let a = start + i;
            let b = start + (i + 1) % n;
            t == [a, b, a + n, b, b + n, a + n].map(|v| v as u32)
        }) {
            break;
        }
        strips += 1;
    }
    if strips == 0 {
        return None;
    }
    let last = base + strips * n;
    let caps = indices.get(strips * n * 6..strips * n * 6 + (n - 2) * 6)?;
    for (i, t) in caps.chunks_exact(6).enumerate() {
        let j = i + 1;
        if t != [base, base + j + 1, base + j, last, last + j, last + j + 1].map(|v| v as u32) {
            return None;
        }
    }
    Some((n, strips + 1))
}

fn build(slot: usize, src: &Mesh, near: bool) -> Option<Mesh> {
    let mut out = Mesh::default();
    let (mut v, mut i) = (0, 0);
    while i < src.indices.len() {
        let idx = &src.indices[i..];
        let (vc, ic) = if let Some((n, rows)) = loft_size(idx, v) {
            let (vc, ic) = (n * rows, 6 * (n * rows - 2));
            let positions = src.positions.get(v..v + vc)?;
            if slot == 4 && n == 10 {
                // 瞳孔、眉毛、鬓角沿用原截面，避免临近的眉带和头巾错绑。
                copy_piece(&mut out, src, v..v + vc, idx.get(..ic)?);
            } else if near {
                dense(&mut out, slot, positions, n);
            } else {
                sparse(&mut out, slot, positions, n);
            }
            (vc, ic)
        } else {
            let faces = idx.get(..84)?;
            let p = src.positions.get(v..v + 48)?;
            // 原护甲生成器的八角面板，每条边四个顶点，顶底盖各八点。
            if !faces.iter().all(|&j| (v..v + 48).contains(&(j as usize)))
                || !(0..8).all(|k| p[k * 4] == p[40 + k] && p[k * 4 + 1] == p[32 + k])
            {
                return None;
            }
            if near {
                copy_piece(&mut out, src, v..v + 48, faces);
            } else {
                flat_panel(&mut out, p);
            }
            (48, 84)
        };
        v += vc;
        i += ic;
    }
    (v == src.positions.len() && out.is_valid()).then_some(out)
}

fn copy_piece(out: &mut Mesh, src: &Mesh, range: std::ops::Range<usize>, faces: &[u32]) {
    let base = out.positions.len() as u32;
    out.indices
        .extend(faces.iter().map(|&j| base + (j - range.start as u32)));
    out.positions
        .extend_from_slice(&src.positions[range.clone()]);
    out.normals.extend_from_slice(&src.normals[range]);
}

fn flat_panel(out: &mut Mesh, p: &[V]) {
    // 重建局部定向盒，保持原厚度。薄肩带不会被按毫米合并成零面积面。
    let x = sub(p[8], p[28]);
    let y = sub(p[1], p[0]);
    let z = sub(p[16], p[4]);
    let center = scale(add(p[0], p[17]), 0.5);
    let mut m = Mesh::box_mesh([math::length(x), math::length(y), math::length(z)]);
    let rot = Quat::from_axis_x(y[2].atan2(y[1]));
    for q in &mut m.positions {
        *q = add(center, rot.rotate(*q));
    }
    for n in &mut m.normals {
        *n = rot.rotate(*n);
    }
    out.append(&m, &Mat4::IDENTITY);
}

fn center(ring: &[V]) -> V {
    scale(
        ring.iter().copied().fold([0.; 3], add),
        1. / ring.len() as f32,
    )
}

// 原始截面是局部椭圆。从两条独立半径恢复真正的圆弧，避免在平面三角形内插点。
// 纵向只取两环之间的中值，防止跨过相邻袖褶的局部极值。
fn dense(out: &mut Mesh, slot: usize, src: &[V], n: usize) {
    let base = out.positions.len();
    let rows = src.len() / n;
    let radial = n * 3;
    let mut rings = Vec::with_capacity(rows);
    for r in src.chunks_exact(n) {
        let c = center(r);
        let front = sub(r[0], c);
        let (s, t) = (TAU * (n / 4) as f32 / n as f32).sin_cos();
        let side = scale(sub(sub(r[n / 4], c), scale(front, t)), 1. / s);
        rings.push([c, side, front]);
    }
    for j in 0..2 * rows - 1 {
        let u = j / 2;
        let [c, x, z] =
            std::array::from_fn(|k| mix(rings[u][k], rings[u + j % 2][k], (j % 2) as f32 * 0.5));
        let t = j as f32 / (2 * rows - 2) as f32;
        for k in 0..radial {
            let a = TAU * k as f32 / radial as f32;
            let (s, h) = a.sin_cos();
            let d = add(scale(x, s), scale(z, h));
            let p = add(c, d);
            let q = sculpt(slot, n, rows, p, d, t, a);
            out.positions.push(q);
        }
    }
    surface(out, base, radial, 2 * rows - 1);
}

fn sculpt(slot: usize, n: usize, rows: usize, p: V, d: V, t: f32, a: f32) -> V {
    let taper = (std::f32::consts::PI * t).sin().max(0.);
    let mut q = p;
    let relief = match slot {
        3 if n == 16 && rows > 6 => {
            // 用前半面局部解剖标志收眼窝、提颧弓，颞部和下颌压窄。鼻梁和耳廓各有独立截面。
            let dx = (p[0] - 0.01).abs();
            let zone = |x: f32, y: f32, rx: f32, ry: f32| {
                ease(1. - ((dx - x) / rx).powi(2) - ((p[1] - y) / ry).powi(2))
            };
            let front = ease((p[2] - 0.065) / 0.04);
            q[2] += front
                * (0.0038 * zone(0.038, 1.653, 0.033, 0.027)
                    - 0.0042 * zone(0.0318, 1.676, 0.023, 0.019)
                    + 0.002 * zone(0.020, 1.697, 0.027, 0.014));
            q[0] -= (p[0] - 0.01).signum() * 0.003 * zone(0.072, 1.68, 0.016, 0.033);
            return q;
        }
        3 if n == 10 && (p[0] - 0.01).abs() > 0.063 => {
            let y = (p[1] - 1.654) / 0.027;
            let z = (p[2] - 0.034) / 0.015;
            let r = (y * y + z * z).sqrt();
            q[0] += (p[0] - 0.01).signum()
                * (0.002 * ease(1. - (r - 0.78).abs() * 4.) - 0.004 * ease(1. - r * 1.6));
            return q;
        }
        4 if p[1] < 1.65 => 0.0028 * (3. * a + 22. * t).sin() + 0.0014 * (9. * a - 12. * t).cos(),
        4 => 0.0015 * (6. * a + 7. * t).cos(),
        6 | 7 => 0.0032 * (3. * a + 22. * t).sin() + 0.002 * (7. * a - 8. * t).sin(),
        8 | 9 if rows >= 5 => 0.0018 * (3. * a + 1.2 * t).cos(),
        14..=17 => {
            // 布料横向堆积和沿腿长的压线分开变化，接缝两端收为零。
            let fold = (2. * a + 19. * t + 0.7 * (5. * a).sin()).cos();
            let seam = ease(1. - a.cos().abs() * 9.);
            0.0038 * fold + 0.0020 * (8. * a - 3. * t).sin() + 0.0024 * seam
        }
        18 | 19 => 0.0015 * (3. * a + 12. * t).cos(),
        20 | 21 if n == 10 => 0.0025 * (4. * a).cos(),
        _ => 0.,
    };
    add(q, scale(math::normalize(d).unwrap_or(Z), taper * relief))
}

// 在相邻保留环间找最大轮廓误差。优先保留起止环、脚底、衣摆锚环，
// 剩余名额交给轮廓拐点。相邻部件永不合并，末端仍封口。
fn sparse(out: &mut Mesh, slot: usize, src: &[V], n: usize) {
    let rows = src.len() / n;
    let keep = if matches!(slot, 0 | 18 | 19) {
        n
    } else if n == 16 {
        8
    } else {
        6
    };
    let target = match slot {
        0 => 9,
        18 | 19 => 5,
        6 | 7 => 8,
        _ => (rows * 2).div_ceil(3).max(2),
    }
    .min(rows);
    let mut selected = vec![0, rows - 1];
    if slot == 0 && rows > 2 {
        selected.insert(1, 1);
    }
    while selected.len() < target {
        let mut best = None;
        for pair in selected.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let ca = center(&src[a * n..a * n + n]);
            let cb = center(&src[b * n..b * n + n]);
            let axis = sub(cb, ca);
            for j in a + 1..b {
                let c = center(&src[j * n..j * n + n]);
                let t =
                    (math::dot(sub(c, ca), axis) / math::dot(axis, axis).max(1e-10)).clamp(0., 1.);
                let err = (0..n)
                    .map(|k| {
                        let d = sub(src[j * n + k], mix(src[a * n + k], src[b * n + k], t));
                        math::dot(d, d)
                    })
                    .fold(0_f32, f32::max);
                if best.is_none_or(|(score, _)| err > score) {
                    best = Some((err, j));
                }
            }
        }
        let Some((_, index)) = best else { break };
        selected.insert(selected.partition_point(|&x| x < index), index);
    }
    let base = out.positions.len();
    for &j in &selected {
        for k in 0..keep {
            out.positions.push(src[j * n + (k * n + keep / 2) / keep]);
        }
    }
    surface(out, base, keep, selected.len());
}

fn surface(out: &mut Mesh, base: usize, n: usize, rows: usize) {
    let at = |j: usize, i: usize| base + j * n + i % n;
    for j in 0..rows {
        for i in 0..n {
            let across = sub(out.positions[at(j, i + 1)], out.positions[at(j, i + n - 1)]);
            let rise = sub(
                out.positions[at((j + 1).min(rows - 1), i)],
                out.positions[at(j.saturating_sub(1), i)],
            );
            out.normals
                .push(math::normalize(math::cross(across, rise)).unwrap_or(Y));
            if j + 1 < rows {
                let [a, b, c, d] =
                    [at(j, i), at(j, i + 1), at(j + 1, i), at(j + 1, i + 1)].map(|q| q as u32);
                out.indices.extend([a, b, c, b, d, c]);
            }
        }
    }
    let last = rows - 1;
    for i in 1..n - 1 {
        out.indices.extend(
            [
                at(0, 0),
                at(0, i + 1),
                at(0, i),
                at(last, 0),
                at(last, i),
                at(last, i + 1),
            ]
            .map(|q| q as u32),
        );
    }
}

fn tailoring(slot: usize, m: &mut Mesh) {
    let side = if slot % 2 == 0 { -1. } else { 1. };
    match slot {
        1 => {
            // 腰带的包边和穿带环沿原截面排列。
            for k in [-2., -1., 1., 2.] {
                let a = k * 0.53_f32;
                let (s, c) = a.sin_cos();
                rod(
                    m,
                    [18.4 * s, 91.7, 13.4 * c - 1.],
                    [18.8 * s, 98.3, 13.9 * c - 1.],
                    0.58,
                );
            }
        }
        2 => {
            // 贴合胸甲外轮廓的滚边和分片缝，避开肩关节。
            for sign in [-1., 1.] {
                for y in [111., 115., 119., 123., 127.] {
                    let x = sign * (17.45 + (y - 111.) * 0.104);
                    let z = 6.55 + (y - 111.) * 0.04;
                    rod(m, [x, y, z], [x + sign * 0.33, y + 3.8, z + 0.17], 0.28);
                }
                rod(
                    m,
                    [sign * 13.6, 108.45, -16.6],
                    [sign * 13.6, 136., -16.6],
                    0.46,
                );
            }
        }
        3 => {
            // 耳轮、耳屏和耳垂外缘。保留原耳窝，不附着在头巾上。
            for s in [-1., 1.] {
                let point = |t: f32| {
                    [
                        1. + s * (8.45 + 0.18 * t.cos()),
                        165.7 + 2.34 * t.sin(),
                        3.4 + 1.30 * t.cos(),
                    ]
                };
                for k in 0..10 {
                    let t = -0.61 + k as f32 * 0.46;
                    rod(m, point(t), point(t + 0.49), 0.21);
                }
                egg(m, [1. + s * 8.65, 165.20, 4.35], [0.26, 0.54, 0.37]);
            }
        }
        14 | 15 => {
            // 大腿侧袋翻盖压边和固定点。所有几何与原裤腿受相同的关节权重。
            let z = -side * 3.2;
            let x = side * 21.88;
            for q in [-1., 1.] {
                rod(m, [x, 76.15, z + q * 5.1], [x, 79.45, z + q * 5.63], 0.22);
                egg(m, [x, 77.55, z + q * 3.85], [0.28, 0.51, 0.51]);
            }
            rod(m, [x, 76.28, z - 5.1], [x, 76.28, z + 5.1], 0.22);
        }
        18 | 19 => {
            // 鞋面交叉鞋带与滚边。保留鞋底支撑点，鞋带不沿靴尖或跟部垂至地面。
            let x = side * 14.72;
            let z = -side * 3.2;
            let pair = [
                (7.5, 13.6),
                (8.8, 12.),
                (10.2, 10.),
                (11.9, 8.2),
                (13.7, 7.85),
                (15.4, 7.68),
            ];
            for (i, row) in pair.windows(2).enumerate() {
                let ((y, a), (h, b)) = (row[0], row[1]);
                for s in [-1., 1.] {
                    let bias = 0.14 * s * if i % 2 == 0 { 1. } else { -1. };
                    rod(
                        m,
                        [x + s * 2.35, y, z + a - 0.38 + bias],
                        [x - s * 2.35, h, z + b - 0.38 + bias],
                        0.28,
                    );
                }
            }
            for k in 0..16 {
                let edge = |j: usize| {
                    let (s, c) = (TAU * j as f32 / 16.).sin_cos();
                    [x + 6.66 * s, 2.68, z + 5.2 + 14.77 * c]
                };
                rod(m, edge(k), edge(k + 1), 0.24);
            }
        }
        20 | 21 => {
            let x = side * 11.5;
            let z = 10.4 - side * 3.2;
            for s in [-1., 1.] {
                for t in [-1., 1.] {
                    egg(
                        m,
                        [x + 4.3 * s, 47. + 4.3 * t, z + 2.03],
                        [0.39, 0.39, 0.28],
                    );
                }
            }
        }
        22 => {
            for x in [-8., 0., 8.] {
                for s in [-1., 1.] {
                    rod(
                        m,
                        [x + s * 3.38, 109.7, 18.03],
                        [x + s * 3.38, 124.2, 18.91],
                        0.195,
                    );
                    rod(
                        m,
                        [x + s * 2.72, 110.1, 18.22],
                        [x + s * 2.72, 115.7, 18.56],
                        0.12,
                    );
                }
            }
        }
        23 => {
            // 原胸前袋盖及腰带扣的缝线，属于同一组件，不引入新装备。
            for x in [-8., 0., 8.] {
                for i in 0..6 {
                    let a = x - 3.22 + i as f32 * 1.10;
                    rod(m, [a, 120.7, 18.92], [a + 0.73, 120.7, 18.92], 0.089);
                }
                egg(m, [x, 116.1, 19.], [0.53, 0.53, 0.21]);
            }
            for s in [-1., 1.] {
                rod(m, [s * 3.57, 92.7, 14.05], [s * 3.57, 97.4, 14.05], 0.26);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original() -> [Mesh; 24] {
        let mut m: [Mesh; 24] = Default::default();
        uniform(&mut m);
        let [skin, dark, eyes] = &mut m[3..6] else {
            unreachable!()
        };
        face(skin, dark, eyes);
        limbs(&mut m, 0);
        limbs(&mut m, 1);
        (m[12], m[13]) = rifle("sentinel-mp5");
        m
    }

    #[test]
    fn three_tiers_preserve_bindings_and_extremities() {
        let mut counts = [0usize; 3];
        for (slot, src) in original().iter().enumerate() {
            let mut low = src.clone();
            let mut high = src.clone();
            refine(slot, &mut high);
            simplify(slot, &mut low);
            if matches!(slot, 5 | 10..=13) {
                assert_eq!(&low, src);
                assert_eq!(&high, src);
            }
            for (i, mesh) in [low, src.clone(), high].into_iter().enumerate() {
                assert!(mesh.is_valid(), "无效网格 {i} {slot}");
                assert!(
                    mesh.normals
                        .iter()
                        .all(|&n| (math::length(n) - 1.).abs() < 0.001)
                );
                if slot == 0 {
                    assert_eq!(
                        &mesh.positions[..2 * HEM_COUNT],
                        &src.positions[..2 * HEM_COUNT]
                    );
                }
                if matches!(slot, 18 | 19) {
                    let base = |m: &Mesh| {
                        m.positions
                            .iter()
                            .copied()
                            .filter(|v| v[1] < 1e-5)
                            .collect::<Vec<_>>()
                    };
                    let sole = base(src);
                    let other = base(&mesh);
                    for p in sole {
                        assert!(other.iter().any(|&q| math::length(sub(p, q)) < 0.00001));
                    }
                }
                let n = if matches!(slot, 3..=11) {
                    let shape = anatomy::shape(slot, mesh);
                    shape.mesh().unwrap().indices.len()
                } else {
                    mesh.indices.len()
                };
                counts[i] += n / 3;
            }
        }
        eprintln!(
            "actor triangles low={} medium={} near={}",
            counts[0], counts[1], counts[2]
        );
        assert!(counts[0] < counts[1] && counts[1] < counts[2]);
        assert!((25_000..=50_000).contains(&counts[2]));
        assert!((4500..=7600).contains(&counts[0]));
    }

    #[test]
    fn thin_panels_keep_bounds_and_unknown_topology_is_preserved() {
        let mut panel_mesh = Mesh::default();
        panel(&mut panel_mesh, [1., 2., 3.], [4., 8., 0.22], -0.24);
        let bounds = scene::mesh_bounds(&panel_mesh);
        simplify(22, &mut panel_mesh);
        assert_eq!(panel_mesh.indices.len() / 3, 12);
        for (a, b) in bounds.into_iter().zip(scene::mesh_bounds(&panel_mesh)) {
            assert!(math::length(sub(a, b)) < 1e-5)
        }
        let untouched = Mesh::box_mesh([1.; 3]);
        let mut foreign = untouched.clone();
        simplify(1, &mut foreign);
        refine(1, &mut foreign);
        assert_eq!(foreign, untouched);
    }
}
