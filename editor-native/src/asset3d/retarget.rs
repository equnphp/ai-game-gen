//! BVH 辅助骨全部参与正向运动学。用肢段方向驱动目标绑定姿势，不复制不同单位的偏移。
use super::*;
use crate::viewport::math::{Quat, add, cross, dot, length, scale, sub};
type Result<T> = std::result::Result<T, &'static str>;
fn quat([x, y, z, w]: [f32; 4]) -> Quat {
    Quat { x, y, z, w }
}
fn arr(q: Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

struct Map {
    root: usize,
    head: usize,
    limbs: [[usize; 3]; 4],
    scale: f32,
    rest: Vec<Vec3>,
}
impl Map {
    fn from(src: &bvh_motion::Clip, rig: &Skin) -> Result<Self> {
        let names = src
            .names
            .iter()
            .map(|name| {
                name.rsplit(':')
                    .next()
                    .unwrap_or(name)
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| c.to_ascii_lowercase())
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        let lookup = |aliases: &[&str]| -> Result<usize> {
            let mut hits = names
                .iter()
                .enumerate()
                .filter(|(_, s)| aliases.contains(&s.as_str()));
            let j = hits.next().ok_or("BVH_MISSING_HUMAN_BONE")?.0;
            if hits.next().is_some() {
                return Err("BVH_AMBIGUOUS_BONE");
            }
            Ok(j)
        };
        let root = lookup(&["hips", "pelvis", "hip"])?;
        let head = lookup(&["head"])?;
        let mut limbs = [
            [
                lookup(&["leftarm", "leftupperarm", "lupperarm", "lshldr"])?,
                lookup(&["leftforearm", "leftlowerarm", "lforearm"])?,
                lookup(&["lefthand", "lhand", "leftwrist"])?,
            ],
            [
                lookup(&["rightarm", "rightupperarm", "rupperarm", "rshldr"])?,
                lookup(&["rightforearm", "rightlowerarm", "rforearm"])?,
                lookup(&["righthand", "rhand", "rightwrist"])?,
            ],
            [
                lookup(&["leftupleg", "leftthigh", "lthigh", "lefthip"])?,
                lookup(&["leftleg", "leftlowerleg", "leftknee", "lshin"])?,
                lookup(&["leftfoot", "lfoot", "leftankle"])?,
            ],
            [
                lookup(&["rightupleg", "rightthigh", "rthigh", "righthip"])?,
                lookup(&["rightleg", "rightlowerleg", "rightknee", "rshin"])?,
                lookup(&["rightfoot", "rfoot", "rightankle"])?,
            ],
        ];
        let mut rest = vec![[0.; 3]; names.len()];
        for (i, &offset) in src.offsets.iter().enumerate() {
            rest[i] = add(offset, src.parents[i].map_or([0.; 3], |j| rest[j]));
        }
        let child = |parent: usize, mut j: usize| {
            while let Some(k) = src.parents[j] {
                if k == parent {
                    return true;
                }
                j = k
            }
            false
        };
        if !child(root, head)
            || limbs
                .iter()
                .any(|&[a, b, c]| !child(root, a) || !child(a, b) || !child(b, c))
        {
            return Err("BVH_HIERARCHY");
        }
        // 左右标签是人物视角，按实际绑定空间的 X 轴确定目标侧。
        if rest[limbs[0][2]][0] > rest[limbs[1][2]][0] {
            limbs.swap(0, 1)
        }
        if rest[limbs[2][0]][0] > rest[limbs[3][0]][0] {
            limbs.swap(2, 3)
        }
        let h = length(sub(rest[head], rest[root]));
        let target = length(add(
            rig.joints[1].rest.translation,
            rig.joints[2].rest.translation,
        ));
        if !h.is_finite() || h < 1e-5 || rest[head][1] <= rest[root][1] {
            return Err("BVH_AXIS");
        }
        Ok(Self {
            root,
            head,
            limbs,
            scale: target / h,
            rest,
        })
    }
    fn convert(
        &self,
        src: &bvh_motion::Clip,
        frame: &[Transform],
        origin: Vec3,
        rig: &Skin,
    ) -> Result<Frame> {
        let mut positions = [[0.; 3]; MAX_JOINTS];
        let mut rotations = [Quat::IDENTITY; MAX_JOINTS];
        for (i, local) in frame.iter().enumerate() {
            let (p, r) =
                src.parents[i].map_or(([0.; 3], Quat::IDENTITY), |j| (positions[j], rotations[j]));
            positions[i] = add(p, r.rotate(local.translation));
            rotations[i] = r
                .mul(quat(local.rotation))
                .normalized()
                .ok_or("BVH_ROTATION")?;
            if !finite(&positions[i]) {
                return Err("BVH_POSITION");
            }
        }
        let mut target = std::array::from_fn(|i| rig.joints[i].rest);
        target[0].translation = add(
            target[0].translation,
            scale(sub(positions[self.root], origin), self.scale),
        );
        let root = rotations[self.root];
        target[0].rotation = arr(root);
        let mut spine = Quat::between(
            root.rotate([0., 1., 0.]),
            sub(positions[self.head], positions[self.root]),
        )
        .mul(root);
        // 光看骨盆至头的方向，原地转肩将完全丢失。在脊柱法平面比较肩线，去掉已计入的根旋转。
        let shoulder = |v: &[Vec3]| sub(v[self.limbs[1][0]], v[self.limbs[0][0]]);
        let axis = spine.rotate([0., 1., 0.]);
        let tangent = |v| normalize(sub(v, scale(axis, dot(axis, v))));
        if let (Some(a), Some(b)) = (
            tangent(spine.rotate(shoulder(&self.rest))),
            tangent(shoulder(&positions)),
        ) {
            let angle = dot(axis, cross(a, b)).atan2(dot(a, b));
            spine = Quat::from_axis_angle(axis, angle).mul(spine);
        }
        target[1].rotation = arr(root.conjugate().mul(spine));
        target[2].rotation = arr(spine.conjugate().mul(rotations[self.head]));
        let mut tips = [[0.; 4]; 4];
        for (n, chain) in self.limbs.iter().enumerate() {
            let i = 3 + 2 * n;
            let mut parent = if n < 2 { spine } else { root };
            for j in 0..2 {
                let dir = sub(positions[chain[j + 1]], positions[chain[j]]);
                if normalize(dir).is_none() {
                    return Err("BVH_LIMB");
                }
                let axis = rig.joints[i + 1].rest.translation;
                // 先对齐参考骨轴并应用来源的完整旋转，保留拧腕和大臂滚转。
                // 辅助骨与平移通道若改变端点，只校正剩余的摆动，不重建一份无扭转的朝向。
                let source_axis = sub(self.rest[chain[j + 1]], self.rest[chain[j]]);
                let orientation = rotations[chain[j]].mul(Quat::between(axis, source_axis));
                let world = Quat::between(orientation.rotate(axis), dir)
                    .mul(orientation)
                    .normalized()
                    .ok_or("BVH_ROTATION")?;
                target[i + j].rotation = arr(parent.conjugate().mul(world));
                parent = world;
            }
            // 把末端单独记作相对前臂或小腿的世界旋转。目标手脚有自己的尺寸和转轴。
            tips[n] = arr(rotations[chain[2]].mul(rotations[chain[1]].conjugate()));
        }
        for t in target {
            transform_valid(t)?
        }
        Ok(Frame { body: target, tips })
    }
}
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub body: [Transform; 11],
    pub tips: [[f32; 4]; 4],
}
pub(super) struct Motion {
    frames: Vec<Frame>,
    period: f32,
}
impl Motion {
    pub(super) fn load(text: &str, rig: &Skin) -> Result<Self> {
        let src = bvh_motion::parse(text)?;
        let map = Map::from(&src, rig)?;
        if src.frames.len() < 2 || !(0.0001..=1.).contains(&src.frame_time) {
            return Err("BVH_RATE");
        }
        let p = map.convert(&src, &src.frames[0], [0.; 3], rig)?;
        let origin = scale(
            sub(p.body[0].translation, rig.joints[0].rest.translation),
            1. / map.scale,
        );
        let frames = src
            .frames
            .iter()
            .map(|frame| map.convert(&src, frame, origin, rig))
            .collect::<Result<_>>()?;
        Ok(Self {
            frames,
            period: src.frame_time,
        })
    }
    pub(super) fn duration(&self) -> f32 {
        self.period * (self.frames.len() - 1) as f32
    }
    pub(super) fn sample(&self, seconds: f32) -> Result<Frame> {
        if !seconds.is_finite() {
            return Err("BVH_TIME");
        }
        let t = seconds.clamp(0., self.duration()) / self.period;
        let i = (t as usize).min(self.frames.len() - 2);
        let mut pose = self.frames[i];
        let factor = (t - i as f32).clamp(0., 1.);
        let next = &self.frames[i + 1];
        for (dst, &b) in pose.body.iter_mut().zip(&next.body) {
            *dst = interpolate(*dst, b, factor)?
        }
        for (dst, &b) in pose.tips.iter_mut().zip(&next.tips) {
            *dst = slerp(*dst, b, factor)?
        }
        Ok(pose)
    }
}
