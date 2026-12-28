//! 动态眼睑、凝视、眉骨、指节与肌肉沿用实际人物绑定空间，所有新增变形在部件局部完成。
use super::*;
use crate::viewport::skinning::{Influence, SkinInstance};

pub(super) fn shape(slot: usize, mesh: Mesh) -> scene::Shape {
    bind_detail(slot, mesh)
}

pub(super) fn pose(
    skin: &mut SkinInstance,
    slot: usize,
    state: Pose,
    root: Mat4,
    joints: &[Mat4; 24],
) {
    apply_detail(skin, slot, state, root, joints)
}

// 0..24 是已存在的角色槽位，后续编号只进入各自部件的小型调色板。
const SCLERA: usize = 24;
const IRIS: usize = 26;
const BROW: usize = 28;
const UPPER_LID: usize = 30;
const LOWER_LID: usize = 32;
const CHEEK: usize = 34;
const FLEX: usize = 36;
const DIGIT: usize = 37;

fn eye(i: usize) -> V {
    [if i == 0 { -0.0218 } else { 0.0418 }, 1.6757, 0.1265]
}

fn arm(slot: usize) -> (V, V) {
    let (shoulder, elbow, palm) = if slot % 2 == 0 {
        ([-0.21, 1.39, 0.01], [-0.2, 1.2, 0.23], [0.05, 1.391, 0.53])
    } else {
        ([0.21, 1.39, 0.01], [0.27, 1.17, 0.08], PALM)
    };
    if slot < 8 {
        (shoulder, elbow)
    } else {
        (elbow, palm)
    }
}

#[derive(Clone, Copy)]
struct Digit {
    knuckle: V,
    middle: V,
    distal: V,
    tip: V,
    axis: V,
}

fn digit(left: bool, i: usize) -> Digit {
    // 沿现有枪托和握把侧面的四个近节延伸中节及远节，拇指在掌面另一侧对握。
    let d = i as f32 * 0.0166 - 0.0245;
    let (knuckle, base, axis) = match (left, i == 4) {
        (true, false) => ([0.0886, 1.402, 0.53 + d], [0.0046, 0.0334, 0.], Z),
        (false, false) => ([0.072, 1.363 + d, 0.3383], [-0.038, 0., 0.], scale(Y, -1.)),
        (true, true) => ([0.029, 1.406, 0.51], [-0.007, 0.031, 0.002], scale(Z, -1.)),
        (false, true) => ([0.067, 1.38, 0.289], [-0.022, 0.016, -0.012], Y),
    };
    let middle = add(knuckle, base);
    let direction = math::normalize(base).unwrap_or(Y);
    let size = [0.017, 0.020, 0.023, 0.021, 0.022][i];
    let distal = add(
        middle,
        scale(Quat::from_axis_angle(axis, 0.91).rotate(direction), size),
    );
    let tip = add(
        distal,
        scale(
            Quat::from_axis_angle(axis, 1.72).rotate(direction),
            0.78 * size,
        ),
    );
    Digit {
        knuckle,
        middle,
        distal,
        tip,
        axis,
    }
}

// 只识别原网格里独立的近节截面。由几何判定，不依赖网格的顶点数量或排列顺序。
fn proximal(p: V, finger: Digit) -> bool {
    let axis = math::normalize(sub(finger.middle, finger.knuckle)).unwrap_or(Y);
    [finger.knuckle, finger.middle].iter().any(|&q| {
        let d = sub(p, q);
        math::dot(d, axis).abs() < 0.00002 && (0.0080..=0.0088).contains(&math::length(d))
    })
}

fn key(slot: usize, p: V) -> (usize, f32) {
    let side = usize::from(p[0] > 0.01);
    let c = eye(side);
    let d = sub(p, c);
    match slot {
        3 => {
            let cheek = ease(1. - (d[1] + 0.021).abs() / 0.019)
                * ease(1. - d[0].abs() / 0.04)
                * ease((p[2] - 0.08) / 0.04);
            (CHEEK + side, cheek)
        }
        4 if d[2] > 0.003 && d[1].abs() < 0.006 && d[0].abs() < 0.006 => (IRIS + side, 1.),
        4 if d[2] > -0.012 && (0.007..0.026).contains(&d[1]) && d[0].abs() < 0.023 => {
            (BROW + side, 1.)
        }
        5 => (SCLERA + side, 1.),
        6..=9 => {
            let (start, end) = arm(slot);
            let axis = sub(end, start);
            let t = math::dot(sub(p, start), axis) / math::dot(axis, axis);
            // 在肘部和腕部以外衰减，肌腹收缩不会牵动手套或衣袖接缝。
            let center = if slot < 8 { 0.55 } else { 0.32 };
            (FLEX, ease(1. - (t - center).abs() / 0.32))
        }
        10 | 11 => {
            for i in 0..4 {
                if proximal(p, digit(slot == 10, i)) {
                    return (DIGIT + i * 3, 1.);
                }
            }
            (slot, 0.)
        }
        _ => (slot, 0.),
    }
}

fn local(bones: &mut Vec<usize>, j: usize) -> u8 {
    if let Some(i) = bones.iter().position(|x| *x == j) {
        return i as u8;
    }
    bones.push(j);
    (bones.len() - 1) as u8
}
fn bind_detail(slot: usize, mut mesh: Mesh) -> scene::Shape {
    let mut bones = vec![slot];
    let mut weights = Vec::with_capacity(mesh.positions.len());
    for &p in &mesh.positions {
        let (neighbor, w) = super::super::blend_weights::influence(slot, p).unwrap_or((slot, 0.));
        let (extra, t) = key(slot, p);
        let blend = (1. - w) * t;
        weights.push(Influence {
            joints: [
                0,
                local(&mut bones, neighbor),
                if blend > 0. {
                    local(&mut bones, extra)
                } else {
                    0
                },
                0,
            ],
            weights: [(1. - w) * (1. - t), w, blend, 0.],
        });
    }
    let mut attach = |j: usize, n: usize| {
        let bone = local(&mut bones, j);
        weights.resize(
            n,
            Influence {
                joints: [bone, 0, 0, 0],
                weights: [1., 0., 0., 0.],
            },
        );
    };
    if slot == 3 {
        for i in 0..2 {
            let [x, y, _] = scale(eye(i), 100.);
            for (id, h) in [(UPPER_LID, 0.56), (LOWER_LID, -0.55)] {
                egg(&mut mesh, [x, y + h, 13.23], [1.53, 0.31, 0.43]);
                attach(id + i, mesh.positions.len());
            }
        }
    }
    if matches!(slot, 10 | 11) {
        for i in 0..5 {
            let d = digit(slot == 10, i);
            let points = [d.knuckle, d.middle, d.distal, d.tip];
            for k in (if i == 4 { 0 } else { 1 })..3 {
                let r = if i == 4 { 0.98 } else { 0.82 };
                limb(
                    &mut mesh,
                    scale(points[k], 100.),
                    scale(points[k + 1], 100.),
                    &[
                        [-0.23, r * 0.96],
                        [0.52, r],
                        [1.17, r * if k == 2 { 0.61 } else { 0.95 }],
                    ],
                );
                attach(DIGIT + i * 3 + k, mesh.positions.len());
            }
        }
    }
    let skin = SkinInstance::bind(mesh, weights, bones).expect("人体细节权重必须完整");
    scene::Shape::Skinned {
        skin: Box::new(skin),
    }
}

// 按头部真实变换把目标带回眼窝局部。眼白保持在眼眶，虹膜按各眼视线在球面转动。
fn expression(s: &Pose, target: V, j: usize, active: f32) -> Mat4 {
    let side = j % 2;
    let e = eye(side);
    let dir = sub(target, e);
    let sign = if side == 0 { -1. } else { 1. };
    let yaw = dir[0].atan2(dir[2].max(0.05)).clamp(-0.45, 0.45) * active;
    let pitch = -dir[1]
        .atan2(dir[2].hypot(dir[0]).max(0.05))
        .clamp(-0.28, 0.28)
        * active;
    let pain = ease(s.hurt_until.saturating_sub(s.tick) as f32 / 10.) * active;
    let focus = s.aim_blend.clamp(0., 1.) * active;
    let phase = std::f32::consts::TAU * (s.tick % 1800) as f32 / 1800.;
    let wave = (4. * phase + 0.13 * (3. * phase).sin() + 0.05 * s.phase.sin() + 0.78).sin();
    let blink = ease(1. - wave.abs() * 9.);
    let close = (1. - active)
        .max(blink)
        .max(0.79 * pain)
        .max(focus * if side == 0 { 0.31 } else { 0.09 });
    match j - side {
        SCLERA | IRIS => {
            let center = Mat4::translation(e);
            let gaze = if j - side == IRIS {
                Quat::from_axis_angle(Y, yaw).to_mat4() * Quat::from_axis_x(pitch).to_mat4()
            } else {
                Mat4::IDENTITY
            };
            center
                * Mat4::translation([0., -0.0006 * close, -0.017 * close.powi(3)])
                * Mat4::scaling([1., 1. - 0.96 * close, 1.])
                * gaze
                * Mat4::translation(scale(e, -1.))
        }
        UPPER_LID => Mat4::translation([0., -0.0049 * close, 0.0011 * close]),
        LOWER_LID => Mat4::translation([0., 0.0025 * close, 0.0008 * close]),
        BROW => {
            let center = add(e, [0., 0.016, 0.004]);
            Mat4::translation([-sign * 0.0014 * focus, 0.003 * pain - 0.0018 * focus, 0.])
                * turn(center, Z, sign * (0.17 * focus - 0.21 * pain))
        }
        CHEEK => Mat4::translation([0., 0.003 * pain + 0.001 * close, 0.0014 * close]),
        _ => Mat4::IDENTITY,
    }
}

fn contraction(slot: usize, joints: &[Mat4; 24], s: &Pose, active: f32) -> Mat4 {
    let i = slot % 2;
    let (shoulder, elbow) = arm(6 + i);
    let (_, hand) = arm(8 + i);
    let upper = joints[6 + i].transform_dir(sub(elbow, shoulder));
    let lower = joints[8 + i].transform_dir(sub(hand, elbow));
    let tension = match (math::normalize(upper), math::normalize(lower)) {
        (Some(a), Some(b)) => ease((1. - math::dot(a, b)) * 0.5),
        _ => 0.,
    };
    // 收缩来自实时关节夹角、瞄准和抓握，不让网格沿骨轴变长。
    let effort = if slot < 8 {
        0.087 * tension
    } else {
        0.039 * tension + 0.025 * s.aim_blend.clamp(0., 1.)
    };
    let radial = 1. + effort * active;
    let (pivot, end) = arm(slot);
    let axis = Quat::between(Y, sub(end, pivot));
    Mat4::translation(pivot)
        * axis.to_mat4()
        * Mat4::scaling([radial, 1., radial])
        * axis.conjugate().to_mat4()
        * Mat4::translation(scale(pivot, -1.))
}

fn grip(left: bool, joint: usize, s: &Pose, active: f32) -> Mat4 {
    let i = (joint - DIGIT) / 3;
    let part = (joint - DIGIT) % 3;
    let d = digit(left, i);
    // 投出时刻为动作中点；握枪手先放开指尖，回位再收拢。支撑手保持与护木接触。
    let release = if left {
        0.
    } else {
        let delay = 0.009 * (i as f32 - 2.);
        ease((s.throwing - 0.4 - delay) / 0.10) * ease((0.94 - s.throwing + delay) / 0.18)
    };
    let loose = (1. - active).max(release);
    let trigger = if !left && i == 3 {
        ease(s.flash_until.saturating_sub(s.tick) as f32 / 7.) * active * (1. - loose)
    } else {
        0.
    };
    let spread = if i == 4 { 0.32 } else { 0.51 + 0.04 * i as f32 };
    let mut m = turn(d.knuckle, d.axis, -spread * loose + 0.15 * trigger);
    if part >= 1 {
        m = m * turn(d.middle, d.axis, -0.82 * loose + 0.13 * trigger)
    }
    if part >= 2 {
        m = m * turn(d.distal, d.axis, -0.74 * loose)
    }
    m
}

fn apply_detail(skin: &mut SkinInstance, slot: usize, s: Pose, root: Mat4, joints: &[Mat4; 24]) {
    let active = s.down_at.map_or(1., |t| {
        1. - ease(s.tick.saturating_sub(t) as f32 / super::super::SETTLE_TICKS as f32)
    });
    let Some(inverse) = joints[slot].inverse() else {
        return;
    };
    let target = if slot <= 5 {
        let Some(view) = root.inverse() else { return };
        inverse.transform_point(view.transform_point(s.player))
    } else {
        Z
    };
    let valid = skin.update(|j| match j {
        _ if j == slot => Mat4::IDENTITY,
        0..=23 => inverse * joints[j],
        FLEX => contraction(slot, joints, &s, active),
        DIGIT.. => grip(slot == 10, j, &s, active),
        _ => expression(&s, target, j, active),
    });
    debug_assert!(valid, "人体细节调色板必须有限、可逆");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject() -> (scene::Scene, Pose) {
        let outfit = Outfit::read(&serde_json::json!({"outfit":"human_urban"}));
        let mut scene = scene::Scene::default();
        spawn(&mut scene, "close", outfit);
        let state = Pose {
            at: [0.; 3],
            player: [0., 1.69, 4.],
            travel: [0.; 3],
            throwing: 0.,
            aim_blend: 0.,
            phase: 0.,
            motion: 0.,
            tick: 0,
            flash_until: 0,
            hurt_until: 0,
            down_at: None,
            aiming: false,
            reaction: None,
            outfit,
        };
        (scene, state)
    }

    #[test]
    fn eyes_converge_blink_and_register_skin_controls() {
        let (mut model, mut s) = subject();
        for (slot, keys) in [
            (3, [UPPER_LID, LOWER_LID]),
            (4, [IRIS, BROW]),
            (5, [SCLERA, SCLERA]),
        ] {
            let scene::Shape::Skinned { skin } = &model.objects[slot].shape else {
                panic!()
            };
            for label in keys {
                for side in 0..2 {
                    assert!(skin.bind.bones.contains(&(label + side)))
                }
            }
        }
        let gaze = |x| {
            expression(&s, [x, 1.675, 2.], IRIS, 1.).transform_point(add(eye(0), [0., 0., 0.009]))
        };
        assert!(gaze(2.)[0] > gaze(-2.)[0] + 0.004);
        let mut closed = false;
        for t in 0..260 {
            s.tick = t;
            let transform = expression(&s, Z, SCLERA, 1.);
            closed |= transform.transform_dir(Y)[1] < 0.2;
        }
        assert!(closed);
        super::super::pose(&mut model.objects, s);
        let rest = model.objects[4].shape.mesh().unwrap().clone();
        s.hurt_until = s.tick + 15;
        super::super::pose(&mut model.objects, s);
        assert_ne!(&rest, model.objects[4].shape.mesh().unwrap());
    }

    #[test]
    fn grip_extends_only_throwing_hand_and_elbow_flex_drives_sleeve() {
        let (mut model, mut s) = subject();
        for slot in [10, 11] {
            let scene::Shape::Skinned { skin } = &model.objects[slot].shape else {
                panic!()
            };
            for i in 0..15 {
                assert!(skin.bind.bones.contains(&(DIGIT + i)));
            }
        }
        let right = digit(false, 1);
        s.throwing = 0.56;
        let tip = grip(false, DIGIT + 5, &s, 1.).transform_point(right.tip);
        assert!(math::length(sub(tip, right.tip)) > 0.01);
        let left = digit(true, 1);
        assert!(
            math::length(sub(
                grip(true, DIGIT + 5, &s, 1.).transform_point(left.tip),
                left.tip
            )) < 1e-5
        );
        let mut joints = [Mat4::IDENTITY; 24];
        let m = contraction(6, &joints, &s, 1.);
        joints[8] = Quat::from_axis_x(1.5).to_mat4();
        assert_ne!(m, contraction(6, &joints, &s, 1.));
        super::super::pose(&mut model.objects, s);
        for o in &model.objects[3..=11] {
            assert!(o.shape.mesh().unwrap().is_valid());
        }
    }
}
