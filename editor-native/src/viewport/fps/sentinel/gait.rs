//! 进入关卡时将捕捉序列归一到左右脚支撑交替的步态周期。多个人物共用小表，固定步不再分配整套矩阵。
use super::*;
use std::f32::consts::TAU;
const N: usize = 96;
type Feet = [[f32; 3]; 2];
pub(super) struct Cycle([Feet; N]);
fn measure(walk: &Performance, t: f32) -> std::result::Result<Feet, &'static str> {
    let (pose, tips) = walk.sample(t)?;
    let root = Mat4(pose[0]).inverse().ok_or("BVH_POSITION")?;
    let mut feet = [[0.; 3]; 2];
    for (i, foot) in feet.iter_mut().enumerate() {
        let k = 7 + i * 2;
        let shin = Mat4(pose[k + 1]);
        let p = add(
            (root * Mat4(pose[k])).transform_dir([0., -0.44, 0.]),
            (root * shin).transform_dir([0., -0.34, 0.]),
        );
        let forward = root.transform_dir(tips[i + 2].rotate(shin.transform_dir(Z)));
        *foot = [
            p[2].clamp(-0.31, 0.31),
            (p[1] + 0.78).clamp(0., 0.16),
            (-forward[1]).atan2(forward[2]).clamp(-0.55, 0.55),
        ];
    }
    let ground = feet[0][1].min(feet[1][1]);
    for p in &mut feet {
        p[1] -= ground
    }
    Ok(feet)
}
impl Cycle {
    pub(super) fn bake(walk: &Performance) -> std::result::Result<Self, &'static str> {
        // 通过左右脚前后差的相反极值定位两个半步，截掉静止准备帧。多周期只选完整的一步。
        let duration = walk.duration();
        let count = (duration * 90.).ceil().clamp(32., 1536.) as usize;
        let time = |i: usize| duration * (i as f32 / count as f32);
        let mut diff = Vec::with_capacity(count + 1);
        for i in 0..=count {
            let p = measure(walk, time(i))?;
            diff.push(p[0][0] - p[1][0]);
        }
        let mut peaks: Vec<usize> = Vec::new();
        for i in 0..=count {
            let x = diff[i];
            if x.abs() < 0.04
                || i > 0 && x.signum() * diff[i - 1] > x.abs()
                || i < count && x.signum() * diff[i + 1] > x.abs()
            {
                continue;
            }
            if let Some(j) = peaks.last_mut()
                && diff[*j] * x > 0.
            {
                if x.abs() > diff[*j].abs() {
                    *j = i
                }
            } else {
                peaks.push(i)
            }
        }
        let mut span = [0, count / 2, count];
        let mut best = 0.;
        for v in peaks.windows(3) {
            let dt = time(v[2] - v[0]);
            if !(0.28..=3.2).contains(&dt) {
                continue;
            }
            let score = diff[v[0]].abs().min(diff[v[2]].abs()).min(diff[v[1]].abs());
            if score > best {
                best = score;
                span.copy_from_slice(v)
            }
        }
        let start = usize::from(diff[span[0]] < 0.);
        let mut cycle = [[[0.; 3]; 2]; N];
        for (k, frame) in cycle.iter_mut().enumerate() {
            let half = (k / (N / 2) + start) % 2;
            let u = (k % (N / 2)) as f32 / (N / 2) as f32;
            *frame = measure(walk, time(span[half]) * (1. - u) + time(span[half + 1]) * u)?;
        }
        Ok(Self(cycle))
    }
    pub(super) fn sample(&self, phase: f32) -> Feet {
        let t = phase.rem_euclid(TAU) * (N as f32 / TAU);
        let i = t as usize % N;
        std::array::from_fn(|j| mix(self.0[i][j], self.0[(i + 1) % N][j], t.fract()))
    }
}
