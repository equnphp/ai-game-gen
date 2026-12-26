//! 第一人称战斗使用的原创机械哨兵；几何只在生成时构造。
use super::super::{
    math::{self, Mat4, Quat},
    mesh::Mesh,
    scene,
};

#[derive(Clone, Copy)]
pub(super) struct Pose {
    pub(super) at: [f32; 3],
    pub(super) player: [f32; 3],
    pub(super) phase: f32,
    pub(super) motion: f32,
    pub(super) tick: u64,
    pub(super) flash_until: u64,
    pub(super) hurt_until: u64,
    pub(super) down_at: Option<u64>,
    pub(super) aiming: bool,
}

#[derive(Clone, Copy)]
struct Part {
    center: [f32; 3],
    size: [f32; 3],
    color: [f32; 3],
    joint: Joint,
    light: bool,
}

#[derive(Clone, Copy)]
enum Joint {
    Body,
    Head,
    LeftArm,
    RightArm,
    LeftThigh,
    RightThigh,
    LeftShin,
    RightShin,
}

const RED: [f32; 3] = [0.72, 0.16, 0.10];
const WHITE: [f32; 3] = [0.82, 0.86, 0.86];
const DARK: [f32; 3] = [0.12, 0.16, 0.19];
const METAL: [f32; 3] = [0.31, 0.36, 0.38];
const AMBER: [f32; 3] = [1.0, 0.52, 0.08];

// 槽 0 的中心固定为 1.2 米；躯干轮廓位于寻路半径内，枪管可向前伸出。
const PARTS: [Part; 24] = [
    Part {
        center: [0., 1.20, 0.],
        size: [0.55, 0.55, 0.35],
        color: RED,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 0.88, 0.],
        size: [0.39, 0.22, 0.29],
        color: DARK,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 1.31, -0.22],
        size: [0.38, 0.39, 0.13],
        color: METAL,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 1.66, 0.],
        size: [0.40, 0.36, 0.38],
        color: WHITE,
        joint: Joint::Head,
        light: false,
    },
    Part {
        center: [0., 1.68, 0.20],
        size: [0.33, 0.14, 0.06],
        color: DARK,
        joint: Joint::Head,
        light: false,
    },
    Part {
        center: [0., 1.68, 0.235],
        size: [0.23, 0.055, 0.025],
        color: AMBER,
        joint: Joint::Head,
        light: true,
    },
    Part {
        center: [-0.34, 1.40, 0.],
        size: [0.23, 0.20, 0.33],
        color: WHITE,
        joint: Joint::LeftArm,
        light: false,
    },
    Part {
        center: [0.34, 1.40, 0.],
        size: [0.23, 0.20, 0.33],
        color: WHITE,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [-0.34, 1.18, 0.],
        size: [0.16, 0.32, 0.20],
        color: METAL,
        joint: Joint::LeftArm,
        light: false,
    },
    Part {
        center: [0.34, 1.18, 0.],
        size: [0.16, 0.32, 0.20],
        color: METAL,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [-0.34, 1.04, 0.12],
        size: [0.16, 0.16, 0.37],
        color: WHITE,
        joint: Joint::LeftArm,
        light: false,
    },
    Part {
        center: [0.34, 1.04, 0.12],
        size: [0.16, 0.16, 0.37],
        color: WHITE,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [0.34, 1.09, 0.34],
        size: [0.14, 0.16, 0.38],
        color: DARK,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [0.34, 1.09, 0.59],
        size: [0.09, 0.09, 0.17],
        color: METAL,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [-0.16, 0.69, 0.],
        size: [0.23, 0.35, 0.25],
        color: WHITE,
        joint: Joint::LeftThigh,
        light: false,
    },
    Part {
        center: [0.16, 0.69, 0.],
        size: [0.23, 0.35, 0.25],
        color: WHITE,
        joint: Joint::RightThigh,
        light: false,
    },
    Part {
        center: [-0.16, 0.32, 0.],
        size: [0.19, 0.36, 0.22],
        color: METAL,
        joint: Joint::LeftShin,
        light: false,
    },
    Part {
        center: [0.16, 0.32, 0.],
        size: [0.19, 0.36, 0.22],
        color: METAL,
        joint: Joint::RightShin,
        light: false,
    },
    Part {
        center: [-0.16, 0.08, 0.07],
        size: [0.25, 0.16, 0.36],
        color: RED,
        joint: Joint::LeftShin,
        light: false,
    },
    Part {
        center: [0.16, 0.08, 0.07],
        size: [0.25, 0.16, 0.36],
        color: RED,
        joint: Joint::RightShin,
        light: false,
    },
    Part {
        center: [-0.16, 0.49, 0.12],
        size: [0.21, 0.15, 0.10],
        color: RED,
        joint: Joint::LeftShin,
        light: false,
    },
    Part {
        center: [0.16, 0.49, 0.12],
        size: [0.21, 0.15, 0.10],
        color: RED,
        joint: Joint::RightShin,
        light: false,
    },
    Part {
        center: [0., 1.20, 0.19],
        size: [0.31, 0.31, 0.08],
        color: DARK,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 1.20, 0.24],
        size: [0.13, 0.13, 0.03],
        color: AMBER,
        joint: Joint::Body,
        light: true,
    },
];

// 八边形截面让装甲具有切角与真实硬边法线，避免每块都呈现同样的直角盒。
fn armor(size: [f32; 3]) -> Mesh {
    let [x, y, z] = size.map(|v| v * 0.5);
    let c = (x.min(z) * 0.28).min(0.045);
    let ring = [
        (-x + c, -z),
        (x - c, -z),
        (x, -z + c),
        (x, z - c),
        (x - c, z),
        (-x + c, z),
        (-x, z - c),
        (-x, -z + c),
    ];
    let mut mesh = Mesh::default();
    for i in 0..8 {
        let (ax, az) = ring[i];
        let (bx, bz) = ring[(i + 1) % 8];
        let normal = math::normalize([bz - az, 0., ax - bx]).unwrap_or([0., 0., 1.]);
        let base = mesh.positions.len() as u32;
        mesh.positions
            .extend([[ax, -y, az], [ax, y, az], [bx, y, bz], [bx, -y, bz]]);
        mesh.normals.extend([normal; 4]);
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    for (height, normal, top) in [(y, [0., 1., 0.], true), (-y, [0., -1., 0.], false)] {
        let base = mesh.positions.len() as u32;
        for &(px, pz) in &ring {
            mesh.positions.push([px, height, pz]);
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

pub(super) fn spawn(scene: &mut scene::Scene, id: &str) -> usize {
    let slot = scene.objects.len();
    for part in PARTS {
        scene.objects.push(scene::DrawObject {
            id: id.to_owned(),
            name: String::new(),
            kind: if part.light {
                "sentinel-light"
            } else {
                "sentinel"
            }
            .into(),
            color: part.color,
            world: Mat4::translation(part.center),
            pickable: true,
            shape: scene::Shape::Solid {
                mesh: armor(part.size),
            },
        });
    }
    slot
}

fn around(pivot: [f32; 3], angle: f32) -> Mat4 {
    Mat4::translation(pivot)
        * Quat::from_axis_x(angle).to_mat4()
        * Mat4::translation([-pivot[0], -pivot[1], -pivot[2]])
}

pub(super) fn pose(scene: &mut scene::Scene, slot: usize, state: Pose) {
    let Some(end) = slot.checked_add(PARTS.len()) else {
        return;
    };
    let Some(objects) = scene.objects.get_mut(slot..end) else {
        return;
    };
    let to = math::sub(state.player, state.at);
    let yaw = to[0].atan2(to[2]);
    let fall = state
        .down_at
        .map_or(0., |t| (state.tick.saturating_sub(t) as f32 / 22.).min(1.));
    let root = Mat4::from_trs(
        math::add(state.at, [0., 0.25 * fall, 0.]),
        Quat::from_axis_angle([0., 1., 0.], yaw),
        [1.; 3],
    ) * around([0., 0., 0.], -1.55 * fall);
    let gait = state.phase.sin() * state.motion.clamp(0., 1.) * (1. - fall);
    let swing = 0.48 * gait;
    let idle = (state.tick as f32 * 0.025).sin() * 0.025 * (1. - state.motion.clamp(0., 1.));
    let recoil = if state.tick < state.flash_until {
        (state.flash_until.saturating_sub(state.tick) as f32 / 8.).min(1.)
    } else {
        0.
    };
    let pitch = if state.aiming {
        (to[1] - 1.09)
            .atan2((to[0] * to[0] + to[2] * to[2]).sqrt())
            .clamp(-0.5, 0.5)
    } else {
        0.
    };
    let left_hip = around([-0.16, 0.87, 0.], swing);
    let right_hip = around([0.16, 0.87, 0.], -swing);
    let left_knee = left_hip * around([-0.16, 0.50, 0.], -0.65 * gait.max(0.));
    let right_knee = right_hip * around([0.16, 0.50, 0.], -0.65 * (-gait).max(0.));
    let left_arm = around([-0.34, 1.40, 0.], -0.24 * gait + idle);
    let right_arm = around([0.34, 1.40, 0.], 0.20 * gait + idle - pitch - recoil * 0.23);

    for (index, (object, part)) in objects.iter_mut().zip(PARTS.iter()).enumerate() {
        let joint = match part.joint {
            Joint::Body | Joint::Head => Mat4::IDENTITY,
            Joint::LeftArm => left_arm,
            Joint::RightArm => right_arm,
            Joint::LeftThigh => left_hip,
            Joint::RightThigh => right_hip,
            Joint::LeftShin => left_knee,
            Joint::RightShin => right_knee,
        };
        object.world = root * joint * Mat4::translation(part.center);
        object.pickable = state.down_at.is_none();
        object.color = if state.down_at.is_some() {
            [
                part.color[0] * 0.35,
                part.color[1] * 0.35,
                part.color[2] * 0.35,
            ]
        } else if state.tick < state.hurt_until {
            [1., 0.72, 0.52]
        } else if (part.light && state.aiming) || (index == 13 && recoil > 0.) {
            [1., 0.88, 0.32]
        } else {
            part.color
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Pose {
        Pose {
            at: [1., 0., 2.],
            player: [1., 1.6, 8.],
            phase: 0.,
            motion: 0.,
            tick: 20,
            flash_until: 0,
            hurt_until: 0,
            down_at: None,
            aiming: false,
        }
    }

    #[test]
    fn spawn_is_contiguous_and_keeps_chest_target() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "alpha");
        let second = spawn(&mut scene, "beta");
        assert_eq!(
            (first, second, scene.objects.len()),
            (0, PARTS.len(), 2 * PARTS.len())
        );
        assert!(
            scene.objects[first..second]
                .iter()
                .all(|o| o.id == "alpha" && o.pickable)
        );
        pose(&mut scene, first, state());
        assert_eq!(
            scene.objects[first].world.transform_point([0.; 3]),
            [1., 1.2, 2.]
        );
        assert!(
            scene.objects[first..second]
                .iter()
                .all(|o| matches!(&o.shape, scene::Shape::Solid { mesh } if mesh.is_valid()))
        );
    }

    #[test]
    fn gait_recoil_and_fall_change_only_the_selected_sentinel() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "alpha");
        let other = spawn(&mut scene, "beta");
        let untouched = scene.objects[other].world;
        let mut s = state();
        pose(&mut scene, first, s);
        let resting_foot = scene.objects[first + 18].world;
        let resting_gun = scene.objects[first + 13].world;
        s.phase = std::f32::consts::FRAC_PI_2;
        s.motion = 1.;
        s.flash_until = s.tick + 8;
        pose(&mut scene, first, s);
        assert_ne!(scene.objects[first + 18].world, resting_foot);
        assert_ne!(scene.objects[first + 13].world, resting_gun);
        s.down_at = Some(s.tick);
        pose(&mut scene, first, s);
        let start = scene.objects[first].world;
        assert!(scene.objects[first..other].iter().all(|o| !o.pickable));
        s.tick += 22;
        pose(&mut scene, first, s);
        let fallen = scene.objects[first].world;
        assert_ne!(start, fallen);
        s.tick += 10;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first].world, fallen);
        assert_eq!(scene.objects[other].world, untouched);
    }
}
