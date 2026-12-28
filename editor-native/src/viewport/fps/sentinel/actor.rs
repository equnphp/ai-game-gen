//! 冻结的人物资源由本次试玩持有。动作采样不接触工程文件，实例只共享绑定姿态。
use super::*;
use crate::core_host::CoreHost;
use crate::{
    asset3d::skin::{Performance, Skin},
    viewport::skinning::{Influence, SkinInstance},
};
use serde_json::Value;
use std::sync::Arc;
type Result<T> = std::result::Result<T, String>;
// 建立十一根标准骨到战斗命中槽的映射。武器和投掷点仍由原来的手臂 IK 控制。
const SLOTS: [usize; 11] = [1, 0, 3, 6, 8, 7, 9, 14, 16, 15, 17];
pub(in crate::viewport) struct Actor {
    pub(in crate::viewport) build: usize,
    pub(super) style: &'static str,
    pub(in crate::viewport) body: Option<Body>,
    walk: Option<Performance>,
}
pub(in crate::viewport) struct Body {
    sections: Vec<(usize, scene::Shape)>,
    align: [Mat4; 11],
}
impl Actor {
    pub(in crate::viewport) fn load(
        host: &mut CoreHost,
        project: &str,
        snapshot: Option<&str>,
        rules: &Value,
    ) -> Result<Option<Arc<Self>>> {
        let Some(cfg) = rules["combat"].get("actor") else {
            return Ok(None);
        };
        let mut source = |key: &str, ext: &str| -> Result<Option<String>> {
            if cfg[key].is_null() {
                return Ok(None);
            }
            crate::actor_sources::read(host, project, snapshot, &cfg[key], ext).map(Some)
        };
        let obj = source("model", "obj")?;
        let bvh = source("walk", "bvh")?;
        Ok(Some(Arc::new(Self::prepare(
            cfg,
            obj.as_deref(),
            bvh.as_deref(),
            rules["targetObjectIds"]
                .as_array()
                .ok_or("FPS_ACTOR_INVALID")?
                .len(),
        )?)))
    }
    fn prepare(cfg: &Value, obj: Option<&str>, bvh: Option<&str>, count: usize) -> Result<Self> {
        let build = match cfg["build"].as_str() {
            Some("balanced") => 0,
            Some("lean") => 1,
            Some("heavy") => 2,
            _ => return Err("FPS_ACTOR_BUILD".into()),
        };
        let style = match cfg["motion"].as_str() {
            Some("guard") => "guard",
            Some("patrol") => "patrol",
            Some("assault") => "assault",
            _ => return Err("FPS_ACTOR_MOTION".into()),
        };
        let body = if let Some(text) = obj {
            let rig = Performance::import(Some(text), None)?.rig;
            // 对话素材不可因多人实例突破移动端顶点、阴影和命中求交上限。
            if !(2..=12).contains(&count)
                || rig.vertices.len() * count > 750_000
                || rig.indices.len() * count > 3_600_000
            {
                return Err("FPS_ACTOR_BUDGET".into());
            }
            Some(Body::bind(rig, build, count)?)
        } else {
            None
        };
        let walk = bvh
            .map(|text| Performance::import(None, Some(text)))
            .transpose()?;
        Ok(Self {
            build,
            style,
            body,
            walk,
        })
    }
    // 保留动捕的左右腿摆幅与节奏。沿导航的行进方向展开局部摆动，根位移始终由 Jolt 决定。
    pub(super) fn steps(&self, s: &Pose) -> Option<[[f32; 2]; 2]> {
        let walk = self.walk.as_ref()?;
        let t = (s.tick % 10_000_000) as f32 / 60.;
        let pose = walk.palette(t.rem_euclid(walk.duration())).ok()?;
        let root = Mat4(pose[0]).inverse()?;
        let mut feet = [[0.; 2]; 2];
        for (i, foot) in feet.iter_mut().enumerate() {
            let k = 7 + i * 2;
            let p = add(
                (root * Mat4(pose[k])).transform_dir([0., -0.44, 0.]),
                (root * Mat4(pose[k + 1])).transform_dir([0., -0.34, 0.]),
            );
            *foot = [p[2].clamp(-0.31, 0.31), (p[1] + 0.78).clamp(0., 0.16)];
        }
        let common = feet[0][1].min(feet[1][1]);
        for p in &mut feet {
            p[1] -= common;
        }
        Some(feet)
    }
}

impl Body {
    fn bind(rig: Skin, build: usize, count: usize) -> Result<Self> {
        // 人物体型只改变垂直于骨轴的半径。共用绑定仍保持原始掌心、步长和眼高。
        let radius = [1.0, 0.91, 1.12][build];
        let mut start = [[0.; 3]; 11];
        for (i, j) in rig.joints.iter().enumerate() {
            start[i] = add(j.parent.map_or([0.; 3], |a| start[a]), j.rest.translation)
        }
        let mut align = [Mat4::IDENTITY; 11];
        for (i, dest) in [(0, HIP), (1, [0., 1.16, 0.]), (2, [0., 1.5, 0.])] {
            let scale_xyz = if i == 1 {
                [radius, 1., 1. + (radius - 1.) * 0.82]
            } else {
                [1.; 3]
            };
            align[i] = Mat4::from_trs(dest, Quat::between(Y, Y), scale_xyz)
                * Mat4::translation(scale(start[i], -1.))
        }
        for side in 0..2 {
            for (base, bind) in [
                (3 + side * 2, arm_bind(side)),
                (7 + side * 2, leg_bind(side)),
            ] {
                let axis = sub(start[base + 1], start[base]);
                let end = if base >= 7 {
                    [start[base + 1][0], 0.13, 0.]
                } else {
                    let last = rig
                        .vertices
                        .iter()
                        .filter(|v| v.joints[0] == base + 1)
                        .max_by(|a, b| a.position[0].abs().total_cmp(&b.position[0].abs()))
                        .ok_or("FPS_ACTOR_HAND")?;
                    // 手掌中心在指尖内侧，保留外端网格包裹握把。
                    add(
                        start[base + 1],
                        scale(sub(last.position, start[base + 1]), 0.81),
                    )
                };
                for (k, segment) in [axis, sub(end, start[base + 1])].into_iter().enumerate() {
                    let i = base + k;
                    let n = math::normalize(segment).ok_or("FPS_ACTOR_AXIS")?;
                    let to = sub(bind[k + 1], bind[k]);
                    let ratio = math::length(to) / math::length(segment);
                    if !(0.25..=3.0).contains(&ratio) {
                        return Err("FPS_ACTOR_PROPORTIONS".into());
                    }
                    let mut stretch = Mat4::IDENTITY;
                    for axis in [0, 5, 10] {
                        stretch.0[axis] = radius;
                    }
                    // 骨轴按实际链长伸缩，正交方向只取体型半径。
                    for row in 0..3 {
                        for col in 0..3 {
                            stretch.0[col * 4 + row] += (ratio - radius) * n[row] * n[col];
                        }
                    }
                    align[i] = Mat4::from_trs(bind[k], Quat::between(n, to), [1.; 3])
                        * stretch
                        * Mat4::translation(scale(start[i], -1.));
                }
            }
        }
        // 三角形按三顶点的总权重分区，接缝两侧继续使用原始四骨权重，不会重复绘制或裂开。
        let mut groups: [Vec<u32>; 11] = Default::default();
        for tri in rig.indices.chunks_exact(3) {
            let mut score = [0.; 11];
            for &idx in tri {
                let v = rig.vertices[idx as usize];
                for (j, w) in v.joints.into_iter().zip(v.weights) {
                    score[j] += w
                }
            }
            let best = (0..11)
                .max_by(|&a, &b| score[a].total_cmp(&score[b]))
                .ok_or("FPS_ACTOR_EMPTY")?;
            groups[best].extend_from_slice(tri);
        }
        let mut sections = vec![];
        let mut remap = vec![u32::MAX; rig.vertices.len()];
        let mut total = 0;
        for (bone, indices) in groups.into_iter().enumerate() {
            if indices.is_empty() {
                return Err("FPS_ACTOR_INCOMPLETE".into());
            }
            let mut mesh = Mesh::default();
            let mut influences = vec![];
            remap.fill(u32::MAX);
            for index in indices {
                let idx = &mut remap[index as usize];
                if *idx == u32::MAX {
                    total += 1;
                    if total > 250_000 || total * count > 750_000 {
                        return Err("FPS_ACTOR_BUDGET".into());
                    }
                    *idx = mesh.positions.len() as u32;
                    let v = rig.vertices[index as usize];
                    mesh.positions.push(v.position);
                    mesh.normals.push(v.normal);
                    influences.push(Influence {
                        joints: v.joints.map(|x| x as u8),
                        weights: v.weights,
                    });
                }
                mesh.indices.push(*idx);
            }
            let skin =
                SkinInstance::bind(mesh, influences, (0..11).collect()).ok_or("FPS_ACTOR_BIND")?;
            sections.push((
                SLOTS[bone],
                scene::Shape::Skinned {
                    skin: Box::new(skin),
                },
            ));
        }
        Ok(Self { sections, align })
    }
    pub(in crate::viewport) fn install(&self, scene: &mut scene::Scene, start: usize) {
        let objects = &mut scene.objects[start..start + 24];
        for (i, obj) in objects.iter_mut().enumerate() {
            if !matches!(i, 12 | 13) {
                obj.shape = scene::Shape::Wire { lines: vec![] };
                obj.pickable = false;
            }
        }
        for (slot, part) in &self.sections {
            objects[*slot].shape = part.clone();
            objects[*slot].pickable = true;
        }
    }
    pub(super) fn deform(&self, o: &mut Object, i: usize, root: Mat4, joints: &[Mat4; 24]) {
        if let scene::Shape::Skinned { skin } = &mut o.shape {
            o.world = root;
            let ok = skin.update(|k| joints[SLOTS[k]] * self.align[k]);
            debug_assert!(ok, "战斗姿势必须产生有限蒙皮");
        } else {
            // 手掌空槽仍作投掷挂点，12/13 仍为真实装备。
            o.world = root * joints[i];
        }
    }
}

#[cfg(test)]
#[path = "actor_tests.rs"]
mod tests;
