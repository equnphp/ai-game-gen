//! 编排场景中的模型表现。几何保留在首帧坐标系；绘制、包围盒与三角拾取共用同一部件变换。
use super::{math::Mat4, scene::Scene};
use std::collections::BTreeMap;
type V = [f32; 3];

// 不在帧循环复制顶点和索引。所有实例共享模型的本地三角网格与包围盒。
#[cfg(any(target_os = "android", test))]
pub(crate) struct SharedPart {
    mesh: std::sync::Arc<super::mesh::Mesh>,
    bounds: [V; 2],
    pub color: V,
    pub emission: V,
}
#[cfg(any(target_os = "android", test))]
impl From<crate::asset3d::scene_mesh::ScenePart> for SharedPart {
    fn from(part: crate::asset3d::scene_mesh::ScenePart) -> Self {
        let mesh = std::sync::Arc::new(super::mesh::Mesh {
            positions: part.positions,
            normals: part.normals,
            indices: part.indices,
        });
        Self {
            bounds: super::scene::mesh_bounds(&mesh),
            mesh,
            color: part.color,
            emission: part.emission,
        }
    }
}

pub(super) fn overlay_slots(objects: usize, edges: usize, outlines: usize) -> [u64; 3] {
    let edge = objects as u64 + 3;
    [edge, edge + edges as u64, edge + (edges + outlines) as u64]
}

#[test]
fn handles_never_use_grid_or_selection_slots() {
    assert_eq!(overlay_slots(11, 1, 1), [14, 15, 16]);
    assert_eq!(overlay_slots(0, 0, 0), [3, 3, 3]);
    assert_eq!(overlay_slots(1, 0, 1), [4, 4, 5]);
}

#[derive(Default, Clone, Debug)]
pub(super) struct Presentation {
    /// 探索玩家首槽为蒙皮角色，之后为驻留地块。
    pub exploration: bool,
    // 光照只随本帧表示层更新，永不写回模拟和选取数据。
    pub sky: Option<crate::sky_cycle::Sky>,
    pub weather: crate::weather::Weather,
    pub weather_tick: u64,
    pub muzzle: Option<(V, f32)>,
    pub lights: Vec<(V, V, f32, usize)>,
    pub particles: Vec<(V, V, f32, f32, bool)>,
    pub materials: BTreeMap<usize, f32>,
    pub limited: bool,
    triangles: usize,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Models<'a> {
    #[cfg(any(target_os = "android", test))]
    pub assets: Option<&'a crate::asset3d::stage::Assets>,
    #[cfg(not(any(target_os = "android", test)))]
    pub marker: std::marker::PhantomData<&'a ()>,
    pub time: f32,
}

#[cfg(not(any(target_os = "android", test)))]
impl Models<'_> {
    pub fn draw(
        &self,
        _: &mut Scene,
        _: &str,
        _: &str,
        _: &str,
        _: Mat4,
        _: V,
    ) -> Result<(), &str> {
        Err("VIEWPORT_RESOURCE_MISSING")
    }
}

#[cfg(any(target_os = "android", test))]
impl Models<'_> {
    pub fn draw(
        &self,
        scene: &mut Scene,
        resource: &str,
        id: &str,
        name: &str,
        world: Mat4,
        scale: V,
    ) -> Result<(), &str> {
        use super::scene::{DrawObject, Shape};
        let assets = self.assets.ok_or("VIEWPORT_RESOURCE_MISSING")?;
        let p = assets.loaded.get(resource).ok_or_else(|| {
            assets
                .failures
                .get(resource)
                .map_or("VIEWPORT_RESOURCE_MISSING", String::as_str)
        })?;
        let fx = &mut scene.presentation;
        if fx.triangles + p.model.triangles > 192000 || fx.materials.len() + p.parts.len() > 512 {
            fx.limited = true;
            return Err("VIEWPORT_MODEL_BUDGET");
        }
        fx.triangles += p.model.triangles;
        for (i, part) in p.parts.iter().enumerate() {
            let [x, y, z, o] = p.basis(i, self.time);
            let pose = Mat4([
                x[0], x[1], x[2], 0., y[0], y[1], y[2], 0., z[0], z[1], z[2], 0., o[0], o[1], o[2],
                1.,
            ]);
            fx.materials.insert(scene.objects.len(), p.material_tag(i));
            scene.objects.push(DrawObject {
                id: id.into(),
                name: name.into(),
                kind: "model".into(),
                world: world * pose,
                shape: Shape::Shared {
                    mesh: part.mesh.clone(),
                    bounds: part.bounds,
                },
                color: part.color.map(|c| c.max(0.).powf(1. / 2.2)),
                pickable: true,
            });
        }
        let factor = scale.into_iter().fold(0., f32::max);
        // 超出编辑器预览预算只截断表现，不写回模型、粒子配方或玩法。
        let (lights, particles) = (&mut fx.lights, &mut fx.particles);
        let mut light_limit = false;
        let mut particle_limit = false;
        let base = scene.objects.len() - p.parts.len();
        p.samples(
            self.time,
            |index, pos, col, power| {
                if lights.len() >= 4 {
                    light_limit = true;
                    return;
                }
                lights.push((
                    world.transform_point(pos),
                    col,
                    power * factor * factor,
                    base + index,
                ));
            },
            |pos, col, r, energy, mist| {
                if particles.len() >= super::effects::LIMIT {
                    particle_limit = true;
                    return;
                }
                particles.push((world.transform_point(pos), col, r * factor, energy, mist))
            },
        );
        fx.limited |= light_limit || particle_limit;
        Ok(())
    }
}

impl Presentation {
    // 粒子在当前相机平面展开，复用深度测试。它们不进入可拾取三角形列表。
    pub fn sprites(&self, eye: V) -> super::effects::Batch {
        use super::{
            effects::{Batch, Quad, Style},
            math::{cross, normalize, scale, sub},
        };
        let mut batch = Batch::default();
        for &(origin, color, radius, energy, mist) in &self.particles {
            let Some(dir) = normalize(sub(eye, origin)) else {
                continue;
            };
            let right = normalize(cross([0., 1., 0.], dir)).unwrap_or([1., 0., 0.]);
            let up = cross(dir, right);
            let r = if mist { radius } else { radius * 1.8 };
            batch.push(Quad {
                origin,
                u: scale(right, r),
                v: scale(up, r),
                clip: [-1., -1., 1., 1.],
                color: color.map(|v| v.powf(1. / 2.2)),
                alpha: energy.min(1.),
                style: if mist { Style::Mist } else { Style::Flash },
                seed: 0.,
            });
        }
        batch
    }
}
