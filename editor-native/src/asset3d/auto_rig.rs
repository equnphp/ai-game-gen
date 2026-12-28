//! Y 向上、X 展臂的人形参考姿势。测量肩线、跨距和腿间距，在网格空间拟合 11 骨。
//! 这里生成全新的权重，绝不重写作者已有蒙皮或用此逻辑猜测任意物体的骨架。
use super::*;
use crate::viewport::math::{add, dot, length, scale, sub};
type Result<T> = std::result::Result<T, &'static str>;

fn band(p: &[Vec3], inside: impl Fn(Vec3) -> bool, axis: usize) -> Result<f32> {
    let mut v: Vec<_> = p
        .iter()
        .copied()
        .filter(|&x| inside(x))
        .map(|x| x[axis])
        .collect();
    if v.len() < 3 {
        return Err("RIG_REFERENCE_POSE_REQUIRED");
    }
    let half = v.len() / 2;
    Ok(*v.select_nth_unstable_by(half, f32::total_cmp).1)
}

pub(super) fn fit(mut geo: obj_body::Geometry) -> Result<Skin> {
    if geo.positions.len() < 80 || geo.positions.len() != geo.normals.len() {
        return Err("RIG_GEOMETRY");
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in &geo.positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k])
        }
    }
    let size = sub(hi, lo);
    if !finite(&size)
        || size[1] <= 1e-6
        || !(0.65..=1.27).contains(&(size[0] / size[1]))
        || !(0.04..0.58).contains(&(size[2] / size[1]))
    {
        return Err("RIG_REFERENCE_POSE_REQUIRED");
    }
    let origin = [lo[0] + size[0] * 0.5, lo[1], lo[2] + size[2] * 0.5];
    for p in &mut geo.positions {
        *p = scale(sub(*p, origin), 1.76 / size[1]);
        if !finite(p) {
            return Err("RIG_GEOMETRY");
        }
    }
    let p = &geo.positions;
    let span = 0.88 * size[0] / size[1];
    let hip_y = 0.92;
    let mut centers = [[0.; 3]; 11];
    centers[0] = [0., hip_y, 0.];
    centers[1] = [0., 1.16, 0.];
    centers[2] = [0., 1.5, 0.];
    let mut ends = [[0.; 3]; 11];
    ends[0] = centers[1];
    ends[1] = centers[2];
    ends[2] = [0., 1.75, 0.];
    for (sign, arm, leg) in [(-1., 3, 7), (1., 5, 9)] {
        let dist = |v: Vec3| v[0] * sign;
        let mid = |v: Vec3| dist(v) > span * 0.38 && dist(v) < span * 0.72;
        let elbow = band(p, mid, 1)?;
        let hand = band(p, |v| dist(v) > span * 0.81, 1)?;
        let hip_x = band(p, |v| dist(v) > 0.005 && v[1] > 0.16 && v[1] < 0.73, 0)?;
        if !(0.85..=1.58).contains(&elbow)
            || !(0.58..=1.62).contains(&hand)
            || !(0.025..=0.29).contains(&hip_x.abs())
            || hand > elbow + 0.18
        {
            return Err("RIG_REFERENCE_POSE_REQUIRED");
        }
        let shoulder = (elbow + (elbow - hand) * 0.78).clamp(1.295, 1.49);
        centers[arm] = [sign * 0.19, shoulder, 0.];
        centers[arm + 1] = [sign * (0.19 + 0.44 * (span - 0.19)), elbow, 0.];
        ends[arm] = centers[arm + 1];
        ends[arm + 1] = [sign * span, hand, 0.];
        centers[leg] = [hip_x * 0.90, hip_y - 0.04, 0.];
        centers[leg + 1] = [hip_x, 0.475, 0.012];
        ends[leg] = centers[leg + 1];
        ends[leg + 1] = [hip_x, 0.058, 0.];
    }
    let mut joints = Vec::with_capacity(11);
    for (i, parent) in [
        None,
        Some(0),
        Some(1),
        Some(1),
        Some(3),
        Some(1),
        Some(5),
        Some(0),
        Some(7),
        Some(0),
        Some(9),
    ]
    .into_iter()
    .enumerate()
    {
        let local = sub(centers[i], parent.map(|j| centers[j]).unwrap_or([0.; 3]));
        let mut inverse_bind = identity();
        inverse_bind[12..15].copy_from_slice(&scale(centers[i], -1.));
        joints.push(Joint {
            parent,
            rest: rest(local),
            inverse_bind,
        });
    }
    let mut vertices = Vec::with_capacity(p.len());
    for (&position, &normal) in p.iter().zip(&geo.normals) {
        let mut costs = [(f32::INFINITY, 0usize); 11];
        for i in 0..11 {
            // 不跨左右肢体漏权重，四个候选以到骨段而非关节点的距离排序。
            if (matches!(i, 3 | 4 | 7 | 8) && position[0] > 0.015)
                || (matches!(i, 5 | 6 | 9 | 10) && position[0] < -0.015)
            {
                continue;
            }
            let d = sub(ends[i], centers[i]);
            let u = (dot(sub(position, centers[i]), d) / dot(d, d)).clamp(0., 1.);
            let dist = length(sub(position, add(centers[i], scale(d, u))));
            costs[i] = (dist * dist, i);
        }
        costs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let raw: [f32; 4] = std::array::from_fn(|j| (-(costs[j].0 - costs[0].0) / 0.0055).exp());
        let sum = raw.iter().sum::<f32>();
        vertices.push(Vertex {
            position,
            normal,
            joints: std::array::from_fn(|j| costs[j].1),
            weights: raw.map(|w| w / sum),
        });
    }
    let skin = Skin {
        joints,
        vertices,
        indices: geo.indices,
        tracks: vec![],
        duration: 2.,
    };
    skin.validate()?;
    Ok(skin)
}
