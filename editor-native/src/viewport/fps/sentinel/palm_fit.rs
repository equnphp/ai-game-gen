//! 掌心拟合只依赖本侧前臂与手的顶点集合：与顶点顺序无关，镜像输入得到镜像输出。
//! 坐标为米、Y 向上，T/A 字绑定姿势下手臂沿 X 向 sign 侧外伸（左 -1、右 1）。

/// 掌心在肘到指尖外伸长度上的比例，沿用旧绑定的 81%。
const RATIO: f32 = 0.81;
/// 中心线只取靠手指端的这一段外伸长度。
const BAND: f32 = 0.55;
/// 幂迭代的次数与初值都固定，结果确定。
const TURNS: usize = 24;

pub(super) fn center(points: &[[f32; 3]], elbow: [f32; 3], sign: f32) -> Option<[f32; 3]> {
    // 空集、非有限坐标或非法 sign 一律无效。
    if points.is_empty()
        || !sign.is_finite()
        || sign == 0.
        || elbow.iter().any(|v| !v.is_finite())
        || points.iter().flatten().any(|v| !v.is_finite())
    {
        return None;
    }
    let (s, n) = (sign.signum(), points.len());
    // 先按同侧坐标定序，保持累加的浮点舍入顺序。坐标已由自动绑定归一到米。
    let mut ordered = points.to_vec();
    ordered.sort_unstable_by(|a, b| {
        (s * a[0])
            .total_cmp(&(s * b[0]))
            .then(a[1].total_cmp(&b[1]))
            .then(a[2].total_cmp(&b[2]))
    });
    let points = ordered.as_slice();
    let mut c = [0f32; 3];
    for p in points {
        for i in 0..3 {
            c[i] += p[i];
        }
    }
    for v in &mut c {
        *v /= n as f32;
    }
    // 粗轴取肘到质心的方向：质心偏向手指端。
    let to_c = rel(c, elbow);
    let rough = if dot(to_c, to_c) > 1e-18 {
        unit(to_c)
    } else {
        [s, 0., 0.]
    };
    // 外伸长度取最外 top-k 的下中位数：最外一圈多点与单个离群点都不改变它。
    // 这里只对投影值排序，与顶点顺序无关。
    let k = (n / 8).max(2).min(n);
    let mid = n - k + (k - 1) / 2;
    let reach = sorted(points, elbow, rough)[mid];
    // 剔除粗端之外的离群点后，围绕保留点质心拟合精确主轴。
    // 以肘为原点累加，避免大坐标下的相消误差。
    let cut = reach * 1.35 + 0.02;
    let (mut sum, mut spread, mut kept) = ([0f32; 3], [[0f32; 3]; 3], 0usize);
    for p in points {
        let d = rel(*p, elbow);
        if dot(d, rough) > cut {
            continue;
        }
        kept += 1;
        for i in 0..3 {
            sum[i] += d[i];
            for j in 0..3 {
                spread[i][j] += d[i] * d[j];
            }
        }
    }
    // 粗端所在顶点必然保留，此守卫只防浮点边界。
    if kept == 0 {
        return None;
    }
    let inv = 1. / kept as f32;
    let ck = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
    let mut cov = [[0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            cov[i][j] = (spread[i][j] - sum[i] * ck[j]) * inv;
        }
    }
    let mut axis = rough;
    for _ in 0..TURNS {
        let w = [dot(cov[0], axis), dot(cov[1], axis), dot(cov[2], axis)];
        let l = dot(w, w).sqrt();
        // 顶点全部重合时散布为零，沿用粗轴。
        if l < 1e-12 {
            break;
        }
        axis = [w[0] / l, w[1] / l, w[2] / l];
    }
    // 轴向统一朝 sign 侧，左右手与镜像输入同等处理。
    if dot(axis, [s, 0., 0.]) < 0. {
        axis = [-axis[0], -axis[1], -axis[2]];
    }
    let reach = sorted(points, elbow, axis)[mid];
    // 没有向外伸出的部分就无从定义掌心。
    if !(reach > 1e-6) {
        return None;
    }
    // 中心线的横向位置：靠手指端一段内各顶点径向偏移的均值。
    // 上限取 reach，越过指尖的残留离群点同时被排除。
    let (mut q, mut m) = ([0f32; 3], 0f32);
    for p in points {
        let d = rel(*p, elbow);
        let t = dot(d, axis);
        // 投影点落在同一指尖截面时，不能因浮点末位差异只取半圈顶点。
        if (BAND * reach - 1e-5..=reach + 1e-5).contains(&t) {
            for i in 0..3 {
                q[i] += d[i] - t * axis[i];
            }
            m += 1.;
        }
    }
    let q = if m > 0. {
        [q[0] / m, q[1] / m, q[2] / m]
    } else {
        [0.; 3]
    };
    let a = RATIO * reach;
    Some([
        elbow[0] + a * axis[0] + q[0],
        elbow[1] + a * axis[1] + q[1],
        elbow[2] + a * axis[2] + q[2],
    ])
}

fn rel(p: [f32; 3], o: [f32; 3]) -> [f32; 3] {
    [p[0] - o[0], p[1] - o[1], p[2] - o[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

// 各顶点沿 u 的投影长度，升序。
fn sorted(points: &[[f32; 3]], elbow: [f32; 3], u: [f32; 3]) -> Vec<f32> {
    let mut t: Vec<f32> = points.iter().map(|p| dot(rel(*p, elbow), u)).collect();
    t.sort_by(f32::total_cmp);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELBOW: [f32; 3] = [0.05, 1.0, 0.02];

    // 合成右臂：沿倾斜轴每 3 厘米一圈，每圈四个对称顶点，指尖在 0.24 米处。
    fn arm() -> Vec<[f32; 3]> {
        let d = unit([1., 0.25, 0.]);
        let n = [-d[1], d[0], 0.];
        let mut pts = Vec::new();
        for i in 0..=8 {
            let b = [
                ELBOW[0] + 0.03 * i as f32 * d[0],
                ELBOW[1] + 0.03 * i as f32 * d[1],
                ELBOW[2],
            ];
            for [r, z] in [[0.03, 0.], [-0.03, 0.], [0., 0.03], [0., -0.03]] {
                pts.push([b[0] + r * n[0], b[1] + r * n[1], b[2] + z]);
            }
        }
        pts
    }

    fn near(a: [f32; 3], b: [f32; 3], tol: f32) {
        let d = rel(a, b);
        assert!(dot(d, d).sqrt() < tol, "{a:?} 对比 {b:?}");
    }

    #[test]
    fn tilted_arm() {
        // 倾斜手臂：掌心落在中心线的 81% 处，而不是最外圈某个顶点附近。
        let d = unit([1., 0.25, 0.]);
        let want = [ELBOW[0] + 0.1944 * d[0], ELBOW[1] + 0.1944 * d[1], ELBOW[2]];
        near(center(&arm(), ELBOW, 1.).unwrap(), want, 1e-3);
    }

    #[test]
    fn reversed_and_mirrored() {
        let pts = arm();
        let base = center(&pts, ELBOW, 1.).unwrap();
        let mut rev = pts.clone();
        rev.reverse();
        near(center(&rev, ELBOW, 1.).unwrap(), base, 1e-4);
        let mirror: Vec<[f32; 3]> = pts.iter().map(|p| [-p[0], p[1], p[2]]).collect();
        let got = center(&mirror, [-ELBOW[0], ELBOW[1], ELBOW[2]], -1.).unwrap();
        near(got, [-base[0], base[1], base[2]], 1e-4);
    }

    #[test]
    fn single_outlier() {
        // 单个远端离群点只占 top-k 一席，不改变外伸长度与主轴。
        let mut pts = arm();
        let base = center(&pts, ELBOW, 1.).unwrap();
        pts.push([10., 1.35, 0.02]);
        near(center(&pts, ELBOW, 1.).unwrap(), base, 1e-3);
        assert!(center(&[], ELBOW, 1.).is_none());
        assert!(center(&[[f32::NAN; 3]], ELBOW, 1.).is_none());
        assert!(center(&pts, [f32::INFINITY, 1., 0.], 1.).is_none());
    }
}
