//! 有界变截面曲面：作者空间单位为厘米，输出米制闭合网格。
use super::{Error, Mesh};
use std::f64::consts::TAU;

const INVALID: Error = "MODEL_LOFT_INVALID";
const SIDES: usize = 96;
const STEPS: usize = 8;

// PCHIP 单调分段三次插值：在端点与极值处限制斜率，避免半轴和中心过冲。
fn slopes(ys: &[f64], values: &[f64]) -> Vec<f64> {
    let n = ys.len();
    let h: Vec<_> = ys.windows(2).map(|p| p[1] - p[0]).collect();
    let d: Vec<_> = values
        .windows(2)
        .zip(&h)
        .map(|(p, h)| (p[1] - p[0]) / h)
        .collect();
    let endpoint = |h0: f64, h1: f64, d0: f64, d1: f64| {
        let m = ((2. * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
        if d0 == 0. || m.signum() != d0.signum() {
            0.
        } else if d0.signum() != d1.signum() && m.abs() > 3. * d0.abs() {
            3. * d0
        } else {
            m
        }
    };
    let mut m = vec![0.; n];
    m[0] = endpoint(h[0], h[1], d[0], d[1]);
    m[n - 1] = endpoint(h[n - 2], h[n - 3], d[n - 2], d[n - 3]);
    for i in 1..n - 1 {
        if d[i - 1] != 0. && d[i] != 0. && d[i - 1].signum() == d[i].signum() {
            let a = 2. * h[i] + h[i - 1];
            let b = h[i] + 2. * h[i - 1];
            m[i] = (a + b) / (a / d[i - 1] + b / d[i]);
        }
    }
    m
}

fn sample(a: f64, b: f64, ma: f64, mb: f64, h: f64, t: f64) -> (f64, f64) {
    let t2 = t * t;
    let t3 = t2 * t;
    let value = (2. * t3 - 3. * t2 + 1.) * a
        + (t3 - 2. * t2 + t) * h * ma
        + (-2. * t3 + 3. * t2) * b
        + (t3 - t2) * h * mb;
    let deriv = ((6. * t2 - 6. * t) * a
        + (3. * t2 - 4. * t + 1.) * h * ma
        + (-6. * t2 + 6. * t) * b
        + (3. * t2 - 2. * t) * h * mb)
        / h;
    (value, deriv)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// 在每对相邻控制截面之间细分 8 段，96 个侧面顶点共享接缝。
pub(super) fn loft(rows: &[[f32; 6]]) -> Result<Mesh, Error> {
    if !(3..=12).contains(&rows.len())
        || rows.iter().any(|r| {
            r.iter().any(|v| !v.is_finite())
                || r[..3].iter().any(|v| v.abs() > 500.)
                || !(0.5..=300.).contains(&r[3])
                || !(0.5..=300.).contains(&r[4])
        })
        || rows
            .windows(2)
            .any(|r| r[0][1] >= r[1][1] || (f64::from(r[1][5]) - f64::from(r[0][5])).abs() > 90.)
    {
        return Err(INVALID);
    }
    let ys: Vec<_> = rows.iter().map(|r| f64::from(r[1])).collect();
    let mut values: [Vec<f64>; 5] = std::array::from_fn(|_| Vec::with_capacity(rows.len()));
    for (i, r) in rows.iter().enumerate() {
        values[0].push(f64::from(r[0]));
        values[1].push(f64::from(r[2]));
        values[2].push(f64::from(r[3]));
        values[3].push(f64::from(r[4]));
        // 初始角度归一化，但相邻差使用作者原值，避免误把跨圈差当作短路径。
        let angle = if i == 0 {
            f64::from(r[5]).rem_euclid(360.)
        } else {
            values[4][i - 1] + (f64::from(r[5]) - f64::from(rows[i - 1][5]))
        };
        values[4].push(angle);
    }
    let derivatives: [Vec<f64>; 5] = std::array::from_fn(|i| slopes(&ys, &values[i]));
    let rings = (rows.len() - 1) * STEPS + 1;
    let mut mesh = Mesh::default();
    mesh.positions.reserve(rings * SIDES + 2);
    mesh.normals.reserve(rings * SIDES + 2);
    mesh.indices
        .reserve(((rings - 1) * SIDES * 2 + SIDES * 2) * 3);
    for ring in 0..rings {
        let interval = (ring / STEPS).min(rows.len() - 2);
        let step = if ring == rings - 1 {
            STEPS
        } else {
            ring % STEPS
        };
        let t = step as f64 / STEPS as f64;
        let h = ys[interval + 1] - ys[interval];
        let mut v = [0.; 5];
        let mut dv = [0.; 5];
        for k in 0..5 {
            (v[k], dv[k]) = sample(
                values[k][interval],
                values[k][interval + 1],
                derivatives[k][interval],
                derivatives[k][interval + 1],
                h,
                t,
            );
        }
        if v.iter().chain(&dv).any(|x| !x.is_finite()) || v[2] <= 0. || v[3] <= 0. {
            return Err(INVALID);
        }
        let y = ys[interval] + h * t;
        let (s, c) = v[4].to_radians().sin_cos();
        let da = dv[4].to_radians();
        for side in 0..SIDES {
            let (st, ct) = (TAU * side as f64 / SIDES as f64).sin_cos();
            let px = v[2] * ct;
            let pz = v[3] * st;
            let xt = -c * v[2] * st - s * v[3] * ct;
            let zt = -s * v[2] * st + c * v[3] * ct;
            let xy = dv[0] + c * dv[2] * ct - s * dv[3] * st - da * (s * px + c * pz);
            let zy = dv[1] + s * dv[2] * ct + c * dv[3] * st + da * (c * px - s * pz);
            let n = cross([xy, 1., zy], [xt, 0., zt]);
            let len = n.iter().map(|v| v * v).sum::<f64>().sqrt();
            if !len.is_finite() || len <= 0. {
                return Err(INVALID);
            }
            let p = [
                (v[0] + c * px - s * pz) * 0.01,
                y * 0.01,
                (v[1] + s * px + c * pz) * 0.01,
            ]
            .map(|x| x as f32);
            let normal = n.map(|x| (x / len) as f32);
            if p.iter().chain(&normal).any(|x| !x.is_finite()) {
                return Err(INVALID);
            }
            mesh.positions.push(p);
            mesh.normals.push(normal);
        }
    }
    for ring in 0..rings - 1 {
        for side in 0..SIDES {
            let a = (ring * SIDES + side) as u32;
            let b = (ring * SIDES + (side + 1) % SIDES) as u32;
            mesh.indices.extend([
                a,
                a + SIDES as u32,
                b + SIDES as u32,
                a,
                b + SIDES as u32,
                b,
            ]);
        }
    }
    // 端盖复用边界索引，拓扑闭合且没有侧面和封口间的裂缝。
    for (top, row, ring) in [(false, rows[0], 0), (true, rows[rows.len() - 1], rings - 1)] {
        let center = mesh.positions.len() as u32;
        mesh.positions
            .push([row[0] * 0.01, row[1] * 0.01, row[2] * 0.01]);
        mesh.normals
            .push(if top { [0., 1., 0.] } else { [0., -1., 0.] });
        for side in 0..SIDES {
            let a = (ring * SIDES + side) as u32;
            let b = (ring * SIDES + (side + 1) % SIDES) as u32;
            if top {
                mesh.indices.extend([center, b, a]);
            } else {
                mesh.indices.extend([center, a, b]);
            }
        }
    }
    // 按最终 f32 几何复验，拒绝极近截面或极端扭转造成的退化或翻折。
    for (triangle, tri) in mesh.indices.chunks_exact(3).enumerate() {
        let p = [tri[0], tri[1], tri[2]].map(|i| mesh.positions[i as usize].map(f64::from));
        let u = std::array::from_fn(|i| p[1][i] - p[0][i]);
        let v = std::array::from_fn(|i| p[2][i] - p[0][i]);
        let n = cross(u, v);
        let area = n.iter().map(|x| x * x).sum::<f64>();
        if !area.is_finite() || area <= 1e-24 {
            return Err(INVALID);
        }
        if triangle < (rings - 1) * SIDES * 2 {
            let dot = (0..3)
                .map(|i| {
                    n[i] * tri
                        .iter()
                        .map(|&j| f64::from(mesh.normals[j as usize][i]))
                        .sum::<f64>()
                })
                .sum::<f64>();
            if !dot.is_finite() || dot <= 0. {
                return Err(INVALID);
            }
        }
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    fn rows() -> [[f32; 6]; 3] {
        [
            [0., 0., 0., 30., 20., 0.],
            [0., 50., 0., 40., 10., 30.],
            [0., 100., 0., 20., 30., 60.],
        ]
    }
    #[test]
    fn mesh_is_closed_oriented_and_finite() {
        let mesh = loft(&rows()).unwrap();
        assert_eq!(mesh.positions.len(), 17 * SIDES + 2);
        assert_eq!(mesh.indices.len(), (16 * SIDES * 2 + SIDES * 2) * 3);
        let mut edges: BTreeMap<(u32, u32), (usize, i32)> = BTreeMap::new();
        for tri in mesh.indices.chunks_exact(3) {
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                let (key, dir) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                let e = edges.entry(key).or_default();
                e.0 += 1;
                e.1 += dir;
            }
        }
        assert!(edges.values().all(|&(count, dir)| count == 2 && dir == 0));
        for n in &mesh.normals {
            assert!((n.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-4);
        }
        assert_eq!(mesh.positions[0], [0.3, 0., 0.]);
        assert_eq!(mesh.positions[16 * SIDES][1], 1.);
    }
    #[test]
    fn shape_preserving_radii_and_unmoved_centers() {
        let input = [
            [50., -50., 25., 10., 20., 0.],
            [50., 0., 25., 40., 20., 0.],
            [50., 50., 25., 15., 20., 0.],
        ];
        let mesh = loft(&input).unwrap();
        for ring in 0..17 {
            let p = mesh.positions[ring * SIDES];
            assert!((0.6 - 1e-5..=0.9 + 1e-5).contains(&p[0]));
            assert!((p[2] - 0.25).abs() < 1e-6);
        }
        assert!((mesh.positions[8 * SIDES][0] - 0.9).abs() < 1e-6);
    }
    #[test]
    fn reject_invalid_ranges_nonfinite_twist_and_degenerate() {
        assert!(loft(&rows()[..2]).is_err());
        let mut x = rows();
        x[0][3] = 0.49;
        assert!(loft(&x).is_err());
        let mut x = rows();
        x[1][1] = x[0][1];
        assert!(loft(&x).is_err());
        let mut x = rows();
        x[1][5] = 91.;
        assert!(loft(&x).is_err());
        let mut x = rows();
        x[0][0] = f32::NAN;
        assert!(loft(&x).is_err());
        let mut x = rows();
        x[0][2] = 501.;
        assert!(loft(&x).is_err());
        let mut x = rows();
        x[1][1] = f32::from_bits(1);
        assert!(loft(&x).is_err());
    }
}
