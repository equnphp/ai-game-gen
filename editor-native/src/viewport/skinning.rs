//! 每个实例共享绑定网格，只有小型关节矩阵表和当前姿态的查询缓存归实例所有。
//! 光栅、阴影、三角形拾取使用同一套归一权重，GPU 不可用时才整段回写 CPU 结果。
use super::{
    math::{Mat4, normalize},
    mesh::Mesh,
    scene::world_bounds,
};
use std::sync::{Arc, OnceLock};
#[cfg(all(target_os="android",gg_android_fps))]
#[path = "limb_ends.rs"]
pub(super) mod limb_ends;

type V = [f32; 3];
type Bounds = [V; 2];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Influence {
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}
#[derive(Debug, PartialEq)]
pub(super) struct Binding {
    pub mesh: Mesh,
    pub influences: Vec<Influence>,
    // 列表只含当前部件引用的骨，衣袖无需上传全身矩阵。
    pub bones: Vec<usize>,
    extents: Vec<Option<Bounds>>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bone {
    pub transform: Mat4,
    pub normal: Mat4,
}

// 模板本身不持有驻留引用，实例释放后弱缓存可回收该档所有绑定。
#[derive(Debug)]
pub(super) struct DetailLevel {
    pub build: usize,
    pub tier: u8,
    pub shapes: Vec<super::scene::Shape>,
}
#[derive(Debug, Clone)]
pub(crate) struct SkinInstance {
    pub(super) bind: Arc<Binding>,
    pub(super) palette: Vec<Bone>,
    pub(super) bounds: Bounds,
    posed: OnceLock<Mesh>,
    pub(super) resident: Option<Arc<DetailLevel>>,
    pub(super) hem: Option<Box<super::hem::Hem>>,
    staging: Vec<Bone>,
}
// 缓存是否已被查询不能影响场景比较。
impl PartialEq for SkinInstance {
    fn eq(&self, rhs: &Self) -> bool {
        self.bind == rhs.bind && self.palette == rhs.palette
    }
}

fn extend(bounds: &mut Option<Bounds>, p: V) {
    let b = bounds.get_or_insert([p, p]);
    for d in 0..3 {
        b[0][d] = b[0][d].min(p[d]);
        b[1][d] = b[1][d].max(p[d]);
    }
}

impl SkinInstance {
    pub(super) fn bind(
        mesh: Mesh,
        mut influences: Vec<Influence>,
        bones: Vec<usize>,
    ) -> Option<Self> {
        if !mesh.is_valid()
            || mesh.indices.is_empty()
            || mesh.positions.len() > 200_000
            || mesh.indices.len() > 1_200_000
            || mesh.positions.len() != influences.len()
            || !(1..=256).contains(&bones.len())
        {
            return None;
        }
        let mut extents = vec![None; bones.len()];
        for (i, inf) in influences.iter_mut().enumerate() {
            let sum = inf.weights.iter().sum::<f32>();
            if !sum.is_finite() || (sum - 1.).abs() > 0.001 || normalize(mesh.normals[i]).is_none()
            {
                return None;
            }
            for (&j, w) in inf.joints.iter().zip(&mut inf.weights) {
                if j as usize >= bones.len() || *w < 0. {
                    return None;
                }
                *w /= sum;
                if *w > 0. {
                    extend(&mut extents[j as usize], mesh.positions[i]);
                }
            }
        }
        let bounds = super::scene::mesh_bounds(&mesh);
        let palette = vec![
            Bone {
                transform: Mat4::IDENTITY,
                normal: Mat4::IDENTITY
            };
            bones.len()
        ];
        Some(Self {
            bind: Arc::new(Binding {
                mesh,
                influences,
                bones,
                extents,
            }),
            palette,
            bounds,
            posed: OnceLock::new(),
            resident: None,
            hem: None,
            staging: vec![],
        })
    }

    pub(super) fn update(&mut self, mut matrix: impl FnMut(usize) -> Mat4) -> bool {
        // 只在所有变换均可用时发布新姿态。权重非负，混合结果一定在影响骨包围盒并集内。
        let mut bounds = None;
        let mut changed = false;
        self.staging.clear();
        for (i, &joint) in self.bind.bones.iter().enumerate() {
            let transform = matrix(joint);
            if !transform.is_finite()
                || transform.0[3] != 0.
                || transform.0[7] != 0.
                || transform.0[11] != 0.
                || (transform.0[15] - 1.).abs() > 1e-5
            {
                return false;
            }
            let bone = if transform == self.palette[i].transform {
                self.palette[i]
            } else {
                let Some(normal) = transform.normal_matrix().filter(Mat4::is_finite) else {
                    return false;
                };
                changed = true;
                Bone { transform, normal }
            };
            self.staging.push(bone);
            if let Some(b) = self.bind.extents[i] {
                for p in world_bounds(&transform, b) {
                    if !p.iter().all(|v| v.is_finite()) {
                        return false;
                    }
                    extend(&mut bounds, p);
                }
            }
        }
        let Some(mut bounds) = bounds else {
            return false;
        };
        if changed {
            // 保留浮点误差余量，不能让边缘射线先被宽相位裁掉。
            for d in 0..3 {
                bounds[0][d] -= 0.00001;
                bounds[1][d] += 0.00001;
            }
            self.bounds = bounds;
            std::mem::swap(&mut self.palette, &mut self.staging);
            self.posed.take();
        }
        true
    }

    pub(super) fn mesh(&self) -> &Mesh {
        self.posed.get_or_init(|| {
            let source = &self.bind.mesh;
            let mut out = source.clone();
            for (i, inf) in self.bind.influences.iter().enumerate() {
                let mut p = [0.; 3];
                let mut n = [0.; 3];
                for (&j, &w) in inf.joints.iter().zip(&inf.weights) {
                    if w == 0. {
                        continue;
                    }
                    let b = &self.palette[j as usize];
                    let point = b.transform.transform_point(source.positions[i]);
                    let normal = b.normal.transform_dir(source.normals[i]);
                    for axis in 0..3 {
                        p[axis] += point[axis] * w;
                        n[axis] += normal[axis] * w;
                    }
                }
                out.positions[i] = p;
                out.normals[i] = normalize(n).unwrap_or(source.normals[i]);
            }
            out
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rig() -> SkinInstance {
        let mesh = Mesh::box_mesh([1.; 3]);
        let v = Influence {
            joints: [0, 1, 0, 0],
            weights: [0.25, 0.75, 0., 0.],
        };
        SkinInstance::bind(mesh.clone(), vec![v; mesh.positions.len()], vec![0, 1]).unwrap()
    }
    #[test]
    fn immutable_bind_per_actor_and_invalid_pose_is_atomic() {
        let mut a = rig();
        let b = a.clone();
        assert!(a.update(|j| Mat4::translation([j as f32 * 4., 0., 0.])));
        assert!(a.posed.get().is_none());
        assert_eq!(a.mesh().positions[0][0], b.mesh().positions[0][0] + 3.);
        let old = a.clone();
        assert!(!a.update(|j| if j == 1 {
            Mat4::scaling([0.; 3])
        } else {
            Mat4::translation([7.; 3])
        }));
        assert_eq!(a, old);
        assert!(a.posed.get().is_some());
        assert!(a.update(|_| Mat4::IDENTITY));
        assert_eq!(a.mesh(), b.mesh());
    }
    #[test]
    fn bad_influences_never_reach_device() {
        let a = rig();
        for (index, value) in [(0, -1.), (0, f32::NAN), (0, 0.04), (254, 0.25)] {
            let mut inf = a.bind.influences.clone();
            inf[0].weights[0] = value;
            inf[0].joints[3] = index;
            assert!(SkinInstance::bind(a.bind.mesh.clone(), inf, vec![0, 1]).is_none());
        }
    }
}
