//! 独立部件按原中心做刚体动作，使用与 GLB 相同的 2 秒循环和 30 Hz 关键帧。
use super::*;

/// 每个部件只允许一条刚体轨道、一个灯和一个粒子源。限制总数以约束手机最坏帧开销。
pub(super) fn tracks(recipe: &Recipe) -> Result<Vec<Track>, Error> {
    let mut seen = vec![[false; 3]; recipe.parts.len()];
    let mut result = Vec::new();
    let mut count = [0; 3];
    for &Event(kind, i, power) in &recipe.fx {
        let class = match kind {
            Kind::Light => 1,
            Kind::Sparks | Kind::Mist => 2,
            _ => 0,
        };
        if i >= seen.len() || !(1..=4).contains(&power) {
            return Err("MODEL_BINDING");
        }
        if std::mem::replace(&mut seen[i][class], true) {
            return Err("MODEL_CONFLICT");
        }
        count[class] += 1;
        if count[class] > [12, 4, 4][class] {
            return Err("MODEL_FX_BUDGET");
        }
        if class != 0 {
            continue;
        }
        let part = &recipe.parts[i];
        let mut track = Track {
            part: i,
            center: part.center(),
            ..Default::default()
        };
        let k = power as f32;
        for frame in 0..=60 {
            let phase = TAU * frame as f32 / 60.;
            if kind == Kind::Bob {
                let mut p = track.center;
                p[1] += part.size().into_iter().fold(0_f32, f32::max) * 0.045 * k * phase.sin();
                track.translations.push(p);
            } else {
                let (axis, angle) = match kind {
                    Kind::Spin => ([0., 1., 0.], k * phase),
                    Kind::Roll => ([0., 0., 1.], k * phase),
                    _ => ([1., 0., 0.], 0.24 * k * phase.sin()),
                };
                // 沿部件自己的轴旋转。连续四元数的符号跨半圈时不能翻到另一个半球。
                let (s, c) = (0.5 * angle).sin_cos();
                let [x, y, z] = mul(rotate(axis, part.angles()), s);
                track.rotations.push([x, y, z, c]);
            }
        }
        result.push(track)
    }
    Ok(result)
}

#[derive(Copy, Clone)]
pub(super) struct Pose {
    origin: V,
    position: V,
    q: [f32; 4],
}
impl Pose {
    pub(super) fn new(model: &Model, index: usize, time: f32) -> Self {
        let origin = model.recipe.parts[index].center();
        let mut pose = Self {
            origin,
            position: origin,
            q: [0., 0., 0., 1.],
        };
        if let Some(track) = model.tracks.iter().find(|x| x.part == index) {
            let f = time.rem_euclid(2.) * 30.;
            let a = (f as usize).min(59);
            let t = f - a as f32;
            if !track.translations.is_empty() {
                pose.position = add(
                    mul(track.translations[a], 1. - t),
                    mul(track.translations[a + 1], t),
                );
            }
            if !track.rotations.is_empty() {
                let u = track.rotations[a];
                let v = track.rotations[a + 1];
                let theta = u
                    .iter()
                    .zip(v)
                    .map(|(x, y)| x * y)
                    .sum::<f32>()
                    .clamp(-1., 1.)
                    .acos();
                let w = |x: f32| {
                    if theta < 1e-5 {
                        x
                    } else {
                        (theta * x).sin() / theta.sin()
                    }
                };
                pose.q = std::array::from_fn(|i| u[i] * w(1. - t) + v[i] * w(t));
            }
        }
        pose
    }
    pub(super) fn vector(&self, v: V) -> V {
        let [x, y, z, w] = self.q;
        let a = [x, y, z];
        let b = mul(cross(a, v), 2.);
        add(v, add(mul(b, w), cross(a, b)))
    }
    pub(super) fn point(&self, v: V) -> V {
        add(self.position, self.vector(sub(v, self.origin)))
    }
}
