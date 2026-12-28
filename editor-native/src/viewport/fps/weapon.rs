//! 第一人称武器只属于相机表现，不进入场景命中或作者数据。
use super::super::{
    math::{self, Mat4, Quat},
    mesh::Mesh,
    scene,
};

#[derive(Clone, Copy)]
struct Part {
    compact: [f32; 3],
    heavy: [f32; 3],
    size: [f32; 3],
    heavy_scale: [f32; 3],
    compact_color: [f32; 3],
    heavy_color: [f32; 3],
    light: bool,
    flame: bool,
}

const DARK: [f32; 3] = [0.11, 0.15, 0.18];
const STEEL: [f32; 3] = [0.31, 0.37, 0.40];
const WHITE: [f32; 3] = [0.75, 0.82, 0.83];
const COPPER: [f32; 3] = [0.70, 0.29, 0.11];
const TEAL: [f32; 3] = [0.18, 0.88, 0.78];
const AMBER: [f32; 3] = [1.0, 0.48, 0.10];

macro_rules! part {
    ($a:expr, $b:expr, $size:expr, $scale:expr, $ca:expr, $cb:expr, $light:expr, $flame:expr) => {
        Part {
            compact: $a,
            heavy: $b,
            size: $size,
            heavy_scale: $scale,
            compact_color: $ca,
            heavy_color: $cb,
            light: $light,
            flame: $flame,
        }
    };
}

// 两种武器共用槽位和网格；长枪分别拉长机匣、枪管与导轨，形成不同轮廓。
const PARTS: [Part; 24] = [
    part!(
        [0., 0., -0.01],
        [0., 0., -0.02],
        [0.038, 0.035, 0.13],
        [1.18, 1.12, 1.22],
        DARK,
        STEEL,
        false,
        false
    ),
    part!(
        [0., 0.019, -0.03],
        [0., 0.022, -0.035],
        [0.034, 0.009, 0.09],
        [1.16, 1.10, 1.30],
        WHITE,
        COPPER,
        false,
        false
    ),
    part!(
        [0., -0.019, -0.01],
        [0., -0.021, -0.02],
        [0.025, 0.006, 0.10],
        [1.12, 1.0, 1.30],
        STEEL,
        DARK,
        false,
        false
    ),
    part!(
        [0., 0.001, -0.10],
        [0., 0.001, -0.13],
        [0.020, 0.021, 0.065],
        [1.16, 1.16, 1.35],
        STEEL,
        DARK,
        false,
        false
    ),
    part!(
        [0., 0.001, -0.14],
        [0., 0.001, -0.18],
        [0.027, 0.027, 0.018],
        [1.18, 1.18, 1.28],
        DARK,
        COPPER,
        false,
        false
    ),
    part!(
        [0., -0.037, 0.028],
        [0., -0.041, 0.038],
        [0.018, 0.044, 0.024],
        [1.12, 1.18, 1.08],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0., -0.025, -0.002],
        [0., -0.028, -0.006],
        [0.015, 0.009, 0.033],
        [1.12, 1.0, 1.08],
        STEEL,
        COPPER,
        false,
        false
    ),
    part!(
        [0., 0.026, -0.026],
        [0., 0.030, -0.045],
        [0.012, 0.004, 0.075],
        [1.18, 1.0, 1.35],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0., 0.029, -0.032],
        [0., 0.033, -0.055],
        [0.003, 0.002, 0.055],
        [1.0, 1.0, 1.35],
        TEAL,
        AMBER,
        true,
        false
    ),
    part!(
        [-0.021, 0.002, 0.005],
        [-0.025, 0.002, 0.005],
        [0.005, 0.025, 0.065],
        [1.0, 1.10, 1.20],
        WHITE,
        COPPER,
        false,
        false
    ),
    part!(
        [0.021, 0.002, 0.005],
        [0.025, 0.002, 0.005],
        [0.005, 0.025, 0.065],
        [1.0, 1.10, 1.20],
        WHITE,
        COPPER,
        false,
        false
    ),
    part!(
        [-0.024, 0.002, -0.042],
        [-0.028, 0.002, -0.065],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [-0.024, 0.002, -0.030],
        [-0.028, 0.002, -0.049],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [-0.024, 0.002, -0.018],
        [-0.028, 0.002, -0.033],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [-0.024, 0.002, -0.006],
        [-0.028, 0.002, -0.017],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0.024, 0.002, -0.042],
        [0.028, 0.002, -0.065],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0.024, 0.002, -0.030],
        [0.028, 0.002, -0.049],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0.024, 0.002, -0.018],
        [0.028, 0.002, -0.033],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0.024, 0.002, -0.006],
        [0.028, 0.002, -0.017],
        [0.003, 0.018, 0.007],
        [1.0, 1.10, 1.0],
        DARK,
        DARK,
        false,
        false
    ),
    part!(
        [0., 0.023, 0.018],
        [0., 0.027, 0.020],
        [0.026, 0.007, 0.012],
        [1.15, 1.20, 1.12],
        DARK,
        STEEL,
        false,
        false
    ),
    part!(
        [0., 0.027, 0.018],
        [0., 0.032, 0.020],
        [0.010, 0.003, 0.008],
        [1.0, 1.0, 1.0],
        TEAL,
        AMBER,
        true,
        false
    ),
    part!(
        [0., -0.012, 0.064],
        [0., -0.013, 0.073],
        [0.030, 0.018, 0.028],
        [1.10, 1.10, 1.25],
        STEEL,
        DARK,
        false,
        false
    ),
    part!(
        [0., 0.004, -0.073],
        [0., 0.004, -0.095],
        [0.025, 0.025, 0.008],
        [1.10, 1.10, 1.10],
        TEAL,
        AMBER,
        true,
        false
    ),
    // 不开火时收进机匣；保持非零体积，避免不可逆矩阵和闪现。
    part!(
        [0., 0., -0.01],
        [0., 0., -0.02],
        [0.012, 0.012, 0.020],
        [1.15, 1.15, 1.20],
        AMBER,
        AMBER,
        true,
        true
    ),
];

// 在生成时构建切角网格及平面法线；后续换枪仅改矩阵、颜色，不重新分配几何。
pub(super) fn chamfered(size: [f32; 3]) -> Mesh {
    let [x, y, z] = size.map(|v| v * 0.5);
    let cut = x.min(z) * 0.28;
    let ring = [
        (-x + cut, -z),
        (x - cut, -z),
        (x, -z + cut),
        (x, z - cut),
        (x - cut, z),
        (-x + cut, z),
        (-x, z - cut),
        (-x, -z + cut),
    ];
    let mut mesh = Mesh::default();
    for i in 0..8 {
        let (ax, az) = ring[i];
        let (bx, bz) = ring[(i + 1) % 8];
        let n = math::normalize([bz - az, 0., ax - bx]).unwrap_or([0., 0., 1.]);
        let base = mesh.positions.len() as u32;
        mesh.positions
            .extend([[ax, -y, az], [ax, y, az], [bx, y, bz], [bx, -y, bz]]);
        mesh.normals.extend([n; 4]);
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    for (height, normal, top) in [(y, [0., 1., 0.], true), (-y, [0., -1., 0.], false)] {
        let base = mesh.positions.len() as u32;
        for &(x, z) in &ring {
            mesh.positions.push([x, height, z]);
            mesh.normals.push(normal);
        }
        for i in 1..7u32 {
            if top {
                mesh.indices.extend([base, base + i + 1, base + i]);
            } else {
                mesh.indices.extend([base, base + i, base + i + 1]);
            }
        }
    }
    mesh
}

pub(super) struct Weapon {
    pub(super) slot: usize,
}

fn tip(heavy: bool) -> [f32; 3] {
    [0., 0.001, if heavy { -0.21 } else { -0.17 }]
}

fn mount(view_inverse: Mat4, tick: u64, recoil: f32, motion: f32) -> Mat4 {
    let cycle = (tick % 240) as f32 * std::f32::consts::TAU / 240.;
    let sway = 0.0015 + motion * 0.002;
    view_inverse
        * Mat4::translation([
            0.100 + cycle.sin() * sway,
            -0.112 + (cycle * 2.).sin() * sway * 0.55 - recoil * 0.004,
            -0.26 + recoil * 0.012,
        ])
        * Quat::from_axis_x(-recoil * 0.045).to_mat4()
}

// 逻辑开火与绘制共享枪口变换，不依赖上一个显示帧或枪口闪光是否仍可见。
pub(super) fn muzzle(view_inverse: Mat4, heavy: bool, tick: u64, motion: f32) -> [f32; 3] {
    mount(view_inverse, tick, 1., motion.clamp(0., 1.)).transform_point(tip(heavy))
}

impl Weapon {
    pub fn spawn(scene: &mut scene::Scene) -> Self {
        let weapon = Self {
            slot: scene.objects.len(),
        };
        for part in PARTS {
            scene.objects.push(scene::DrawObject {
                id: String::new(),
                name: String::new(),
                kind: if part.light { "view-light" } else { "view" }.into(),
                pickable: false,
                color: part.compact_color,
                world: Mat4::IDENTITY,
                shape: scene::Shape::Solid {
                    mesh: chamfered(part.size),
                },
            });
        }
        weapon.pose(scene, Mat4::IDENTITY, false, 0, 0., 0.);
        weapon
    }

    pub fn pose(
        &self,
        scene: &mut scene::Scene,
        view_inverse: Mat4,
        heavy: bool,
        tick: u64,
        recoil: f32,
        motion: f32,
    ) {
        // 即使本次姿态不可用也不沿用上次的枪焰。
        scene.presentation.muzzle = None;
        if !view_inverse.is_finite() {
            return;
        }
        let Some(end) = self.slot.checked_add(PARTS.len()) else {
            return;
        };
        let Some(objects) = scene.objects.get_mut(self.slot..end) else {
            return;
        };
        let recoil = if recoil.is_finite() {
            recoil.clamp(0., 1.)
        } else {
            0.
        };
        let motion = if motion.is_finite() {
            motion.clamp(0., 1.)
        } else {
            0.
        };
        let mount = mount(view_inverse, tick, recoil, motion);
        for (object, part) in objects.iter_mut().zip(PARTS.iter()) {
            let mut location = if heavy { part.heavy } else { part.compact };
            if part.flame && recoil > 0. {
                // 闪焰只在开火回弹期位于枪口，结束后回到不透光机匣内部。
                location = tip(heavy);
            }
            object.world = mount
                * Mat4::translation(location)
                * Mat4::scaling(if heavy { part.heavy_scale } else { [1.; 3] });
            if part.flame && recoil > 0. {
                scene.presentation.muzzle = Some((object.world.transform_point([0.; 3]), recoil));
            }
            object.color = if heavy {
                part.heavy_color
            } else {
                part.compact_color
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_slots_are_valid_non_pickable_and_reused() {
        let mut scene = scene::Scene::default();
        let weapon = Weapon::spawn(&mut scene);
        assert!(scene.objects.len() <= 36);
        assert!(scene.objects.iter().all(|o| o.id.is_empty()
            && !o.pickable
            && (o.kind == "view" || o.kind == "view-light")
            && matches!(&o.shape, scene::Shape::Solid { mesh } if mesh.is_valid())));
        let before = scene.objects[0].world;
        let mesh = match &scene.objects[0].shape {
            scene::Shape::Solid { mesh } => mesh.clone(),
            _ => unreachable!(),
        };
        weapon.pose(&mut scene, Mat4::IDENTITY, true, 20, 0.8, 1.);
        assert_eq!(scene.objects.len(), PARTS.len());
        assert_ne!(before, scene.objects[0].world);
        assert!(
            matches!(&scene.objects[0].shape, scene::Shape::Solid { mesh: after } if *after == mesh)
        );
    }

    #[test]
    fn variants_and_flash_stay_in_lower_right_camera_quadrant() {
        let mut scene = scene::Scene::default();
        let weapon = Weapon::spawn(&mut scene);
        for heavy in [false, true] {
            for tick in [0, 30, 60, 120, 180] {
                for recoil in [0., 1.] {
                    weapon.pose(&mut scene, Mat4::IDENTITY, heavy, tick, recoil, 1.);
                    assert_eq!(scene.presentation.muzzle.is_some(), recoil > 0.);
                    if let Some((xyz, energy)) = scene.presentation.muzzle {
                        assert_eq!(energy, recoil);
                        let flame = PARTS.iter().position(|part| part.flame).unwrap();
                        assert_eq!(xyz, scene.objects[flame].world.transform_point([0.; 3]));
                    }
                    for object in &scene.objects {
                        assert!(object.world.inverse().is_some());
                        let scene::Shape::Solid { mesh } = &object.shape else {
                            panic!("武器必须是实体")
                        };
                        for &vertex in &mesh.positions {
                            let point = object.world.transform_point(vertex);
                            assert!(point[0] > 0. && point[1] < 0. && point[2] < -0.05);
                        }
                    }
                }
            }
        }
    }
}
