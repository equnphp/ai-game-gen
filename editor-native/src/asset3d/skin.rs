//! 有界的骨骼动画、渲染矩阵表与 CPU 参考蒙皮；矩阵列主序，变换与顶点均为模型空间。
use std::sync::OnceLock;
#[path = "auto_rig.rs"]
mod auto_rig;
#[path = "bvh_motion.rs"]
mod bvh_motion;
#[path = "obj_body.rs"]
mod obj_body;
#[path = "performance.rs"]
mod performance;
#[path = "pose_layer.rs"]
mod pose_layer;
#[path = "retarget.rs"]
mod retarget;
#[cfg(test)]
#[path = "motion_fixture.rs"]
pub(crate) mod motion_fixture;
pub(crate) use performance::Performance;
#[cfg(test)]
pub(crate) use performance::tests::reference as rig_fixture;

pub(crate) type Vec3 = [f32; 3];
pub(crate) type Matrix = [f32; 16];
const MAX_JOINTS: usize = 256;
const MAX_VERTICES: usize = 200_000;
const MAX_INDICES: usize = 1_200_000;
const MAX_KEYS: usize = 65_536;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Transform {
    pub translation: Vec3,
    pub rotation: [f32; 4],
}
#[derive(Clone, Debug)]
pub(crate) struct Joint {
    pub parent: Option<usize>,
    pub rest: Transform,
    pub inverse_bind: Matrix,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub joints: [usize; 4],
    pub weights: [f32; 4],
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Key {
    pub time: f32,
    pub transform: Transform,
}
#[derive(Clone, Debug)]
pub(crate) struct Track {
    pub joint: usize,
    pub keys: Vec<Key>,
}
#[derive(Clone, Debug)]
pub(crate) struct Skin {
    pub joints: Vec<Joint>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub tracks: Vec<Track>,
    pub duration: f32,
}

fn finite(v: &[f32]) -> bool {
    v.iter().all(|x| x.is_finite())
}
fn normalize<const N: usize>(v: [f32; N]) -> Option<[f32; N]> {
    if !finite(&v) {
        return None;
    }
    let len = v
        .iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt();
    if !len.is_finite() || len < 1e-12 {
        return None;
    }
    Some(v.map(|x| (f64::from(x) / len) as f32))
}
fn rotation(q: [f32; 4]) -> Result<[f32; 4], &'static str> {
    normalize(q).ok_or("SKIN_ROTATION")
}
fn transform_valid(t: Transform) -> Result<(), &'static str> {
    if !finite(&t.translation) || t.translation.iter().any(|v| v.abs() > 1_000_000.) {
        return Err("SKIN_TRANSFORM");
    }
    rotation(t.rotation)?;
    Ok(())
}
fn identity() -> Matrix {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]
}
fn mul(a: Matrix, b: Matrix) -> Matrix {
    let mut out = [0.; 16];
    for c in 0..4 {
        for r in 0..4 {
            for k in 0..4 {
                out[c * 4 + r] += a[k * 4 + r] * b[c * 4 + k];
            }
        }
    }
    out
}
fn matrix(t: Transform) -> Result<Matrix, &'static str> {
    transform_valid(t)?;
    let [x, y, z, w] = rotation(t.rotation)?;
    Ok([
        1. - 2. * (y * y + z * z),
        2. * (x * y + w * z),
        2. * (x * z - w * y),
        0.,
        2. * (x * y - w * z),
        1. - 2. * (x * x + z * z),
        2. * (y * z + w * x),
        0.,
        2. * (x * z + w * y),
        2. * (y * z - w * x),
        1. - 2. * (x * x + y * y),
        0.,
        t.translation[0],
        t.translation[1],
        t.translation[2],
        1.,
    ])
}
fn point(m: Matrix, v: Vec3) -> Vec3 {
    std::array::from_fn(|r| m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r])
}
fn normal_matrix(m: Matrix) -> Result<[f32; 9], &'static str> {
    if !finite(&m) || m[3] != 0. || m[7] != 0. || m[11] != 0. || m[15] != 1. {
        return Err("SKIN_BIND_MATRIX");
    }
    let (a, b, c, d, e, f, g, h, i) = (m[0], m[4], m[8], m[1], m[5], m[9], m[2], m[6], m[10]);
    let cof = [
        e * i - f * h,
        f * g - d * i,
        d * h - e * g,
        c * h - b * i,
        a * i - c * g,
        b * g - a * h,
        b * f - c * e,
        c * d - a * f,
        a * e - b * d,
    ];
    let det = a * cof[0] + b * cof[1] + c * cof[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err("SKIN_BIND_MATRIX");
    }
    let out = cof.map(|x| x / det);
    if !finite(&out) {
        return Err("SKIN_BIND_MATRIX");
    }
    Ok(out)
}
fn normal(m: [f32; 9], v: Vec3) -> Vec3 {
    [
        m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
        m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
        m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
    ]
}
fn slerp(a: [f32; 4], b: [f32; 4], t: f32) -> Result<[f32; 4], &'static str> {
    let a = rotation(a)?;
    let mut b = rotation(b)?;
    let mut cosine = a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    if cosine < 0. {
        b = b.map(|x| -x);
        cosine = -cosine;
    }
    let cosine = cosine.clamp(-1., 1.);
    let (wa, wb) = if cosine > 0.9995 {
        (1. - t, t)
    } else {
        let theta = cosine.acos();
        (
            ((1. - t) * theta).sin() / theta.sin(),
            (t * theta).sin() / theta.sin(),
        )
    };
    rotation(std::array::from_fn(|i| a[i] * wa + b[i] * wb))
}
fn interpolate(a: Transform, b: Transform, t: f32) -> Result<Transform, &'static str> {
    Ok(Transform {
        translation: std::array::from_fn(|i| a.translation[i] * (1. - t) + b.translation[i] * t),
        rotation: slerp(a.rotation, b.rotation, t)?,
    })
}

impl Skin {
    /// 检查层级、数据范围和轨道；骨骼可以不按父节点顺序排列。
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.joints.is_empty()
            || self.joints.len() > MAX_JOINTS
            || self.vertices.is_empty()
            || self.vertices.len() > MAX_VERTICES
            || self.indices.is_empty()
            || self.indices.len() > MAX_INDICES
            || self.indices.len() % 3 != 0
            || self
                .indices
                .iter()
                .any(|&i| i as usize >= self.vertices.len())
            || !self.duration.is_finite()
            || self.duration <= 0.
            || self.tracks.len() > self.joints.len()
        {
            return Err("SKIN_LIMIT_OR_INDEX");
        }
        for (i, joint) in self.joints.iter().enumerate() {
            if joint
                .parent
                .is_some_and(|p| p >= self.joints.len() || p == i)
            {
                return Err("SKIN_PARENT");
            }
            transform_valid(joint.rest)?;
            normal_matrix(joint.inverse_bind)?;
        }
        let mut state = vec![false; self.joints.len()];
        for _ in 0..self.joints.len() {
            let mut changed = false;
            for (i, j) in self.joints.iter().enumerate() {
                if !state[i] && j.parent.is_none_or(|p| state[p]) {
                    state[i] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if state.iter().any(|v| !v) {
            return Err("SKIN_CYCLE");
        }
        for v in &self.vertices {
            if !finite(&v.position)
                || normalize(v.normal).is_none()
                || !finite(&v.weights)
                || v.joints.iter().any(|&j| j >= self.joints.len())
                || v.weights.iter().any(|&w| w < 0.)
            {
                return Err("SKIN_VERTEX");
            }
            let sum: f64 = v.weights.iter().map(|&w| f64::from(w)).sum();
            if !sum.is_finite() || (sum - 1.).abs() > 0.001 {
                return Err("SKIN_WEIGHT");
            }
        }
        let mut used = vec![false; self.joints.len()];
        let mut total = 0usize;
        for track in &self.tracks {
            if track.joint >= used.len() || used[track.joint] || track.keys.is_empty() {
                return Err("SKIN_TRACK");
            }
            used[track.joint] = true;
            total = total
                .checked_add(track.keys.len())
                .ok_or("SKIN_LIMIT_OR_INDEX")?;
            if total > MAX_KEYS {
                return Err("SKIN_LIMIT_OR_INDEX");
            }
            let mut previous = None;
            for key in &track.keys {
                if !key.time.is_finite()
                    || key.time < 0.
                    || key.time > self.duration
                    || previous.is_some_and(|p| key.time <= p)
                {
                    return Err("SKIN_KEY_TIME");
                }
                transform_valid(key.transform)?;
                previous = Some(key.time);
            }
        }
        Ok(())
    }

    /// 按绝对秒数采样；循环时间使用两端之间的插值，避免跨循环突变。
    pub(crate) fn pose(&self, seconds: f32, looping: bool) -> Result<Vec<Transform>, &'static str> {
        self.validate()?;
        if !seconds.is_finite() {
            return Err("SKIN_TIME");
        }
        let time = if looping {
            seconds.rem_euclid(self.duration)
        } else {
            seconds.clamp(0., self.duration)
        };
        let mut out: Vec<_> = self.joints.iter().map(|j| j.rest).collect();
        for track in &self.tracks {
            let keys = &track.keys;
            let first = keys[0];
            let last = keys[keys.len() - 1];
            // 首尾同时占满周期时没有插值间隙；不同姿态不能伪装成连续循环。
            if looping && keys.len() > 1 && first.time == 0. && last.time == self.duration {
                let a = rotation(first.transform.rotation)?;
                let b = rotation(last.transform.rotation)?;
                let dot = a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>().abs();
                if first
                    .transform
                    .translation
                    .iter()
                    .zip(last.transform.translation)
                    .any(|(x, y)| (x - y).abs() > 1e-5)
                    || dot < 1. - 1e-6
                {
                    return Err("SKIN_LOOP_DISCONTINUITY");
                }
            }
            let value = if keys.len() == 1 {
                first.transform
            } else if time < first.time || time > last.time {
                if !looping {
                    if time < first.time {
                        first.transform
                    } else {
                        last.transform
                    }
                } else {
                    let (a, b, t) = if time < first.time {
                        (last.time - self.duration, first.time, time)
                    } else {
                        (last.time, first.time + self.duration, time)
                    };
                    if b <= a {
                        first.transform
                    } else {
                        interpolate(last.transform, first.transform, (t - a) / (b - a))?
                    }
                }
            } else {
                let upper = keys.partition_point(|k| k.time < time);
                if upper == 0 {
                    first.transform
                } else if upper >= keys.len() {
                    last.transform
                } else {
                    let a = keys[upper - 1];
                    let b = keys[upper];
                    interpolate(
                        a.transform,
                        b.transform,
                        (time - a.time) / (b.time - a.time),
                    )?
                }
            };
            out[track.joint] = value;
        }
        Ok(out)
    }

    // 仅供通过完整绑定验证的骨架使用，不在每帧遍历静态顶点。
    fn palette_validated(&self, local: &[Transform]) -> Result<Vec<Matrix>, &'static str> {
        if local.len() != self.joints.len() {
            return Err("SKIN_POSE");
        }
        let mut world = vec![None; self.joints.len()];
        for _ in 0..self.joints.len() {
            let mut changed = false;
            for (i, j) in self.joints.iter().enumerate() {
                if world[i].is_some() {
                    continue;
                }
                let parent = match j.parent {
                    Some(p) => match world[p] {
                        Some(m) => m,
                        None => continue,
                    },
                    None => identity(),
                };
                let m = mul(parent, matrix(local[i])?);
                if !finite(&m) {
                    return Err("SKIN_TRANSFORM");
                }
                world[i] = Some(m);
                changed = true;
            }
            if !changed {
                break;
            }
        }
        let mut matrices = Vec::with_capacity(self.joints.len());
        for (i, j) in self.joints.iter().enumerate() {
            let m = mul(world[i].ok_or("SKIN_CYCLE")?, j.inverse_bind);
            if !finite(&m) {
                return Err("SKIN_TRANSFORM");
            }
            matrices.push(m);
        }
        Ok(matrices)
    }

    /// 使用局部姿态和逆绑定进行四影响线性蒙皮；法线经各骨逆转置后归一化。
    pub(crate) fn deform_pose(
        &self,
        local: &[Transform],
    ) -> Result<(Vec<Vec3>, Vec<Vec3>), &'static str> {
        self.validate()?;
        let matrices = self.palette_validated(local)?;
        let normals = matrices
            .iter()
            .copied()
            .map(normal_matrix)
            .collect::<Result<Vec<_>, _>>()?;
        let mut positions = Vec::new();
        let mut result_normals = Vec::new();
        positions
            .try_reserve_exact(self.vertices.len())
            .map_err(|_| "SKIN_LIMIT_OR_INDEX")?;
        result_normals
            .try_reserve_exact(self.vertices.len())
            .map_err(|_| "SKIN_LIMIT_OR_INDEX")?;
        for vertex in &self.vertices {
            let sum = vertex.weights.iter().sum::<f32>();
            let mut p = [0.; 3];
            let mut n = [0.; 3];
            for i in 0..4 {
                let weight = vertex.weights[i] / sum;
                if weight == 0. {
                    continue;
                }
                let transformed = point(matrices[vertex.joints[i]], vertex.position);
                let rotated = normal(normals[vertex.joints[i]], vertex.normal);
                for axis in 0..3 {
                    p[axis] += transformed[axis] * weight;
                    n[axis] += rotated[axis] * weight;
                }
            }
            if !finite(&p) {
                return Err("SKIN_VERTEX");
            }
            positions.push(p);
            result_normals.push(normalize(n).ok_or("SKIN_NORMAL")?);
        }
        Ok((positions, result_normals))
    }

    pub(crate) fn deform(
        &self,
        seconds: f32,
        looping: bool,
    ) -> Result<(Vec<Vec3>, Vec<Vec3>), &'static str> {
        self.deform_pose(&self.pose(seconds, looping)?)
    }
}

fn axis_x(angle: f32) -> [f32; 4] {
    [(angle * 0.5).sin(), 0., 0., (angle * 0.5).cos()]
}
fn rest(position: Vec3) -> Transform {
    Transform {
        translation: position,
        rotation: [0., 0., 0., 1.],
    }
}

// 原创演示体使用重叠的八边形肢体截面；关节附近的顶点同时受两根骨骼影响。
fn walker_skin() -> Skin {
    let offsets = [
        [0., 0.9, 0.],
        [0., 0.25, 0.],
        [0., 0.4, 0.],
        [-0.27, 0.12, 0.],
        [0., -0.25, 0.],
        [0.27, 0.12, 0.],
        [0., -0.25, 0.],
        [-0.14, -0.05, 0.],
        [0., -0.39, 0.],
        [0.14, -0.05, 0.],
        [0., -0.39, 0.],
    ];
    let parents = [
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
    ];
    let mut positions = Vec::new();
    let mut joints = Vec::new();
    for (i, &offset) in offsets.iter().enumerate() {
        let p = if let Some(parent) = parents[i] {
            let a: Vec3 = positions[parent];
            std::array::from_fn(|k| a[k] + offset[k])
        } else {
            offset
        };
        positions.push(p);
        let mut inverse = identity();
        inverse[12] = -p[0];
        inverse[13] = -p[1];
        inverse[14] = -p[2];
        joints.push(Joint {
            parent: parents[i],
            rest: rest(offset),
            inverse_bind: inverse,
        });
    }
    let mut skin = Skin {
        joints,
        vertices: Vec::new(),
        indices: Vec::new(),
        tracks: Vec::new(),
        duration: 2.,
    };
    let mut tube =
        |x: f32, z: f32, radius: [f32; 2], ys: &[f32], weights: &[f32], bones: [usize; 2]| {
            let base = skin.vertices.len() as u32;
            for (&y, &w) in ys.iter().zip(weights) {
                for k in 0..8 {
                    let a = std::f32::consts::TAU * k as f32 / 8.;
                    let (s, c) = a.sin_cos();
                    let n = normalize([c / radius[0], 0., s / radius[1]]).unwrap_or([1., 0., 0.]);
                    skin.vertices.push(Vertex {
                        position: [x + radius[0] * c, y, z + radius[1] * s],
                        normal: n,
                        joints: [bones[0], bones[1], 0, 0],
                        weights: [w, 1. - w, 0., 0.],
                    });
                }
            }
            for ring in 0..ys.len() - 1 {
                for k in 0..8 {
                    let a = base + (ring * 8 + k) as u32;
                    let b = base + (ring * 8 + (k + 1) % 8) as u32;
                    skin.indices.extend([a, a + 8, b + 8, a, b + 8, b]);
                }
            }
            // 封顶独立法线，避免端面和侧面共享错误的平滑法线。
            for (ring, up) in [(0, false), (ys.len() - 1, true)] {
                let center = skin.vertices.len() as u32;
                let w = weights[ring];
                let n = if up { [0., 1., 0.] } else { [0., -1., 0.] };
                skin.vertices.push(Vertex {
                    position: [x, ys[ring], z],
                    normal: n,
                    joints: [bones[0], bones[1], 0, 0],
                    weights: [w, 1. - w, 0., 0.],
                });
                for k in 0..8 {
                    let a = std::f32::consts::TAU * k as f32 / 8.;
                    let (s, c) = a.sin_cos();
                    skin.vertices.push(Vertex {
                        position: [x + radius[0] * c, ys[ring], z + radius[1] * s],
                        normal: n,
                        joints: [bones[0], bones[1], 0, 0],
                        weights: [w, 1. - w, 0., 0.],
                    });
                }
                for k in 0..8 {
                    let a = center + 1 + k as u32;
                    let b = center + 1 + ((k + 1) % 8) as u32;
                    if up {
                        skin.indices.extend([center, b, a]);
                    } else {
                        skin.indices.extend([center, a, b]);
                    }
                }
            }
        };
    tube(
        0.,
        0.,
        [0.22, 0.13],
        &[0.84, 1.02, 1.20, 1.38],
        &[1., 0.75, 0.2, 0.],
        [0, 1],
    );
    tube(
        0.,
        0.,
        [0.14, 0.12],
        &[1.34, 1.45, 1.58, 1.70],
        &[1., 0.7, 0.2, 0.],
        [1, 2],
    );
    for (x, a, b) in [(-0.28, 3, 4), (0.28, 5, 6)] {
        tube(
            x,
            0.,
            [0.075, 0.08],
            &[0.76, 0.99, 1.08, 1.27],
            &[0., 0.15, 0.65, 1.],
            [a, b],
        );
    }
    for (x, a, b) in [(-0.14, 7, 8), (0.14, 9, 10)] {
        tube(
            x,
            0.03,
            [0.09, 0.12],
            &[0., 0.30, 0.46, 0.57, 0.85],
            &[0., 0., 0.25, 0.8, 1.],
            [a, b],
        );
    }
    skin
}

pub(crate) fn walker_rig() -> &'static Skin {
    static RIG: OnceLock<Skin> = OnceLock::new();
    RIG.get_or_init(|| {
        let rig = walker_skin();
        rig.validate().expect("内置步行骨架应满足资源约束");
        rig
    })
}

fn walker_pose(seconds: f32, stride: f32) -> Result<Vec<Transform>, &'static str> {
    if !seconds.is_finite() || !stride.is_finite() {
        return Err("SKIN_POSE");
    }
    let mut pose: Vec<_> = walker_rig().joints.iter().map(|j| j.rest).collect();
    let amount = stride.clamp(0., 1.);
    let phase = seconds.rem_euclid(2.) * std::f32::consts::PI;
    let swing = phase.sin() * 0.48;
    pose[7].rotation = axis_x(swing * amount);
    pose[9].rotation = axis_x(-swing * amount);
    pose[8].rotation = axis_x(-0.5 * phase.sin().max(0.) * amount);
    pose[10].rotation = axis_x(-0.5 * (-phase.sin()).max(0.) * amount);
    // 手臂单独成层，抬手或收臂时不会把下肢拉回站姿。
    let mut arms = pose.clone();
    arms[3].rotation = axis_x(-swing * 0.75);
    arms[5].rotation = axis_x(swing * 0.75);
    arms[4].rotation = axis_x(-0.12);
    arms[6].rotation = axis_x(-0.12);
    pose_layer::blend(
        &pose,
        &arms,
        &[0., 0., 0., 1., 1., 1., 1., 0., 0., 0., 0.],
        amount,
    )
}

pub(crate) fn walker_palette(seconds: f32, stride: f32) -> Result<Vec<Matrix>, &'static str> {
    let rig = walker_rig();
    let mut matrices = rig.palette_validated(&walker_pose(seconds, stride)?)?;
    // 内置步行体的脚底环完全绑定小腿。只计算足底接触点，不复制全身网格和索引。
    static SOLES: OnceLock<Vec<(usize, Vec3)>> = OnceLock::new();
    let soles = SOLES.get_or_init(|| {
        rig.vertices
            .iter()
            .filter(|v| v.position[1] == 0.)
            .map(|v| {
                debug_assert_eq!(v.weights, [0., 1., 0., 0.]);
                (v.joints[1], v.position)
            })
            .collect()
    });
    let floor = soles
        .iter()
        .map(|&(j, p)| point(matrices[j], p)[1])
        .fold(f32::INFINITY, f32::min);
    if !floor.is_finite() {
        return Err("SKIN_POSE");
    }
    for m in &mut matrices {
        m[13] -= floor;
    }
    Ok(matrices)
}

/// CPU 参考路径扫描全部顶点，独立验证脚底接触和法线。
#[cfg(test)]
pub(crate) fn walker(seconds: f32, stride: f32) -> (Vec<Vec3>, Vec<Vec3>, Vec<u32>) {
    let rig = walker_rig();
    let Ok(pose) = walker_pose(seconds, stride) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    match rig.deform_pose(&pose) {
        Ok((mut positions, normals)) => {
            let floor = positions.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            for p in &mut positions {
                p[1] -= floor;
            }
            (positions, normals, rig.indices.clone())
        }
        Err(_) => (Vec::new(), Vec::new(), Vec::new()),
    }
}

#[cfg(test)]
#[path = "skin_tests.rs"]
mod tests;
