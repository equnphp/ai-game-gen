//! 将已提交场景拆为可复用的环境树和当帧角色树。只读主通道可见的三角网格，不修改玩法时钟。
use super::{
    Geometry, Mat4, Scene, Shape, arena,
    ray_bvh::{self, Triangle},
    wgpu,
};
use crate::viewport::scene::{DrawObject, world_bounds};

type V = [f32; 3];
const FIXED: usize = 16_384;
const MOVING: usize = 4_096;
// 每个面占 64 字节，节点最多 2N-1 个且各占 32 字节。两份缓冲采用同一分区。
pub(super) const BYTES: u64 = ((FIXED + MOVING) * 64) as u64;
const RANGE: f32 = 14.;

#[derive(PartialEq)]
struct Key {
    geometry: u64,
    explore: bool,
    anchor: V,
    fixed: Vec<(usize, Mat4, V, f32)>,
}

#[derive(Default)]
pub(super) struct Cache {
    key: Option<Key>,
    fixed_count: Option<u32>,
    scratch: Vec<Triangle>,
}

fn tag(scene: &Scene, slot: usize, obj: &DrawObject) -> f32 {
    if !scene.presentation.exploration {
        return arena::material(&obj.kind);
    }
    if obj.kind == "soil" {
        0.
    } else if scene.presentation.materials.contains_key(&slot) {
        5.
    } else {
        4.
    }
}

// 仅排除完全在范围外的面，不能仅依据质心丢掉跨过近场的大墙。
fn near(points: &[V], center: V) -> bool {
    (0..3).all(|i| {
        points.iter().any(|p| p[i] >= center[i] - RANGE)
            && points.iter().any(|p| p[i] <= center[i] + RANGE)
    })
}

fn collect(
    geometry: &Geometry,
    scene: &Scene,
    indices: &[usize],
    anchor: V,
    limit: usize,
    out: &mut Vec<Triangle>,
) -> Option<()> {
    out.clear();
    let mut visited = 0;
    for &i in indices {
        let slot = geometry.meshes[i].slot as usize;
        let obj = &scene.objects[slot];
        let bounds = if let Shape::Skinned {skin}=&obj.shape {
            skin.bounds
        } else if scene.presentation.exploration && slot == 0 {
            // 骨骼蒙皮每帧改变，基础几何的旧包围盒不能用于剔除。
            crate::viewport::scene::local_bounds(&obj.shape)
        } else {
            geometry.bounds[i]
        };
        if !near(&world_bounds(&obj.world, bounds), anchor) {
            continue;
        }
        // 先用不变的拓扑计费，预算不足时不必在 CPU 展开当前姿态。
        visited += match &obj.shape {
            Shape::Skinned { skin } => skin.bind.mesh.indices.len(),
            _ => obj.shape.mesh()?.indices.len(),
        } / 3;
        if visited > limit * 4 {
            return None;
        }
        let mesh = obj.shape.mesh()?;
        let material = tag(scene, slot, obj);
        for t in mesh.triangles() {
            let p = if obj.world == Mat4::IDENTITY {
                t
            } else {
                t.map(|q| obj.world.transform_point(q))
            };
            if !near(&p, anchor) {
                continue;
            }
            if out.len() == limit {
                return None;
            }
            out.push(Triangle {
                p,
                color: obj.color,
                material,
            });
        }
    }
    Some(())
}

pub(super) struct Buffers {
    pub nodes: wgpu::Buffer,
    pub faces: wgpu::Buffer,
}
impl Buffers {
    pub fn new(device: &wgpu::Device) -> Self {
        let make = |name| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(name),
                size: BYTES,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            nodes: make("rays.bounds"),
            faces: make("rays.triangles"),
        }
    }
    fn write(&self, queue: &wgpu::Queue, offset: u64, input: &mut [Triangle]) -> Option<u32> {
        if input.is_empty() {
            return Some(0);
        }
        let data = ray_bvh::build(input)?;
        queue.write_buffer(&self.nodes, offset, &data.nodes);
        queue.write_buffer(&self.faces, offset, &data.triangles);
        Some((data.nodes.len() / 32) as u32)
    }
}

impl Cache {
    pub fn upload(
        &mut self,
        geometry: &Geometry,
        scene: &Scene,
        drawn: usize,
        center: V,
        buffers: &Buffers,
        queue: &wgpu::Queue,
    ) -> Option<[u32; 4]> {
        let explore = scene.presentation.exploration;
        let anchor = center.map(|x| (x / 4.).round() * 4.);
        let mut key = Key {
            geometry: geometry.key,
            anchor,
            explore,
            fixed: Vec::new(),
        };
        let mut stable = Vec::new();
        let mut live = Vec::new();
        for (i, d) in geometry.meshes.iter().enumerate() {
            let slot = d.slot as usize;
            if slot >= drawn {
                continue;
            }
            let obj = &scene.objects[slot];
            if matches!(obj.kind.as_str(), "view" | "view-light") {
                continue;
            }
            let fixed = if matches!(&obj.shape,Shape::Skinned{..}) {
                false
            } else if explore {
                matches!(obj.kind.as_str(), "soil" | "foliage")
                    && matches!(&obj.shape, Shape::Shared { .. })
            } else {
                matches!(
                    obj.kind.as_str(),
                    "range-floor" | "range-wall" | "range-cover" | "static" | "roof"
                )
            };
            if fixed {
                key.fixed
                    .push((slot, obj.world, obj.color, tag(scene, slot, obj)));
                stable.push(i);
            } else {
                live.push(i);
            }
        }
        if self.key.as_ref() != Some(&key) {
            self.fixed_count = collect(geometry, scene, &stable, anchor, FIXED, &mut self.scratch)
                .and_then(|_| buffers.write(queue, 0, &mut self.scratch));
            self.key = Some(key);
        }
        // 若任一分区超量，整帧沿用原光栅结果，禁止只追踪半个场景或重用旧姿态。
        let fixed = self.fixed_count?;
        collect(geometry, scene, &live, anchor, MOVING, &mut self.scratch)?;
        let moving = buffers.write(queue, (FIXED * 64) as u64, &mut self.scratch)?;
        (fixed + moving > 0).then_some([fixed, moving, FIXED as u32, 0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_faces_and_range_boundary() {
        assert!(near(
            &[[-40., 0., -2.], [45., 0., 17.], [22., 0., 13.]],
            [0.; 3]
        ));
        assert!(near(&[[RANGE, 0., 0.]; 3], [0.; 3]));
        assert!(!near(&[[RANGE + 0.1, 0., 0.]; 3], [0.; 3]));
    }
}
