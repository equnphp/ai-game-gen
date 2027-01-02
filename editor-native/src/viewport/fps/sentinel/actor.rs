//! 冻结的人物资源由本次试玩持有。动作采样不接触工程文件，实例只共享绑定姿态。
use super::*;
#[path = "gait.rs"]
mod gait;
use crate::core_host::CoreHost;
use crate::{
    asset3d::skin::{Performance, Skin},
    viewport::skinning::{
        SkinInstance,
        limb_ends::{self, Ends},
    },
};
use serde_json::Value;
use std::sync::Arc;
type Result<T> = std::result::Result<T, String>;
// 建立十一根标准骨到战斗命中槽的映射。武器和投掷点仍由原来的手臂 IK 控制。
const SLOTS: [usize; 11] = [1, 0, 3, 6, 8, 7, 9, 14, 16, 15, 17];
// 双脚和上身共用同一烘焙周期，每个固定步只取样一次。
#[derive(Clone, Copy, Default)]
pub(super) struct GaitFrame {
    pub(super) feet: [V; 2],
    pub(super) spine: V,
    pub(super) neck: V,
}

pub(in crate::viewport) struct Actor {
    pub(in crate::viewport) build: usize,
    pub(super) style: &'static str,
    pub(in crate::viewport) body: Option<Body>,
    walk: Option<gait::Cycle>,
}
pub(in crate::viewport) struct Body {
    sections: Vec<(usize, scene::Shape)>,
    align: [Mat4; limb_ends::COUNT],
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
            .map(|text| gait::Cycle::bake(&Performance::import(None, Some(text))?))
            .transpose()?;
        Ok(Self {
            build,
            style,
            body,
            walk,
        })
    }
    // 路程驱动步态，世界时钟只影响待机微动。停止或受伤减速不会让脚继续按原速走。
    pub(super) fn gait(&self, s: &Pose) -> Option<GaitFrame> {
        self.walk.as_ref().map(|walk| walk.sample(s.phase))
    }

    #[cfg(test)]
    fn steps(&self, s: &Pose) -> Option<[V; 2]> {
        self.gait(s).map(|sample| sample.feet)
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
        let mut align = [Mat4::IDENTITY; limb_ends::COUNT];
        let ends = Ends::fit(&rig).ok_or("FPS_ACTOR_HAND")?;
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
                let end = ends.pivot[side + if base >= 7 { 2 } else { 0 }];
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
        // 手和脚仍属于原命中区，转动由握把、投掷和脚底解算的独立关节驱动。
        for (i, &k) in limb_ends::PARENT.iter().enumerate() {
            align[11 + i] = align[k];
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
                    influences.push(ends.influence(&v));
                }
                mesh.indices.push(*idx);
            }
            let skin = SkinInstance::bind(mesh, influences, (0..limb_ends::COUNT).collect())
                .ok_or("FPS_ACTOR_BIND")?;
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
            let ok = skin.update(|k| {
                let slot = if k < 11 {
                    SLOTS[k]
                } else {
                    [10, 11, 18, 19][k - 11]
                };
                joints[slot] * self.align[k]
            });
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
