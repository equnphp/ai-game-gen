//! 内置成人角色的接缝权重，单位为米。仅在绑定姿态计算，不根据当前弯曲后的顶点重选骨骼。
//! 每点最多增加一个同侧相邻骨骼，部件槽和受击分区仍由原网格持有。
use super::math::{add, dot, normalize, scale, sub};

type V = [f32; 3];

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// 朝相邻骨方向作有符号投影，两侧使用同一平面和相反法线。
// 关节中心两骨各占一半。过渡带在两端一阶连续，径向再衰减，避免卷入远端手指和口袋。
fn seam(p: V, other: usize, pivot: V, towards: V, width: f32, radius: f32) -> Option<(usize, f32)> {
    let d = sub(p, pivot);
    let r2 = dot(d, d);
    let edge = radius + 0.015;
    if r2 >= edge * edge {
        return None;
    }
    let t = 0.5 + 0.5 * dot(d, towards) / width;
    let weight = ease(t) * ease((edge * edge - r2) / (edge * edge - radius * radius));
    (weight > 0.).then_some((other, weight))
}

fn arm(slot: usize, p: V, i: usize) -> Option<(usize, f32)> {
    // 手臂朝前屈曲，不能用世界高度切片。袖口与肘窝沿两段骨轴的角平分线过渡。
    let (shoulder, elbow, palm) = if i == 0 {
        (
            [-0.21, 1.39, 0.01],
            [-0.20, 1.20, 0.23],
            [0.05, 1.391, 0.53],
        )
    } else {
        ([0.21, 1.39, 0.01], [0.27, 1.17, 0.08], super::human::PALM)
    };
    let upper = normalize(sub(elbow, shoulder))?;
    let lower = normalize(sub(palm, elbow))?;
    let crease = normalize(add(upper, lower))?;
    let wrist = add(elbow, scale(sub(palm, elbow), 0.86));
    match slot {
        // 槽 0 仅作为肩部附加骨。其胸口原点偏移由调用方在绑定调色板消除。
        6 | 7 => seam(p, 0, shoulder, scale(upper, -1.), 0.113, 0.107)
            .or_else(|| seam(p, 8 + i, elbow, crease, 0.088, 0.102)),
        8 | 9 => seam(p, 6 + i, elbow, scale(crease, -1.), 0.088, 0.102)
            .or_else(|| seam(p, 10 + i, wrist, lower, 0.037, 0.069)),
        10 | 11 => seam(p, 8 + i, wrist, scale(lower, -1.), 0.037, 0.069),
        _ => None,
    }
}

fn leg(slot: usize, p: V, i: usize) -> Option<(usize, f32)> {
    // 绑定位的裤管截面与鞋口均为水平环。膝盖前移、脚底错位分别取自同侧绑定点。
    let side = if i == 0 { -1. } else { 1. };
    let hip = [side * 0.095, 0.91, 0.];
    let knee = [side * 0.115, 0.47, 0.02 - side * 0.032];
    let ankle = [side * 0.1472, 0.13, -side * 0.032];
    let up = [0., 1., 0.];
    let down = [0., -1., 0.];
    match slot {
        // 腰带槽 1 跟随骨盆；护膝 20/21 保持刚性，靴底不混合，保留落地锚点。
        14 | 15 => {
            seam(p, 1, hip, up, 0.103, 0.134).or_else(|| seam(p, 16 + i, knee, down, 0.092, 0.128))
        }
        16 | 17 => seam(p, 14 + i, knee, up, 0.092, 0.128)
            .or_else(|| seam(p, 18 + i, ankle, down, 0.058, 0.108)),
        18 | 19 => seam(p, 16 + i, ankle, up, 0.058, 0.108),
        _ => None,
    }
}

/// 仅供真人部件使用。调用方以 1-weight 作为主骨权重；无相邻影响时直接保留刚性变换。
pub(super) fn influence(slot: usize, p: V) -> Option<(usize, f32)> {
    if !p.into_iter().all(f32::is_finite) {
        return None;
    }
    match slot {
        6..=11 => arm(slot, p, slot % 2),
        14..=19 => leg(slot, p, slot % 2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Outfit, Pose, human, math::length, pose, scene};
    use super::*;

    #[test]
    fn rigid_slots_invalid_points_and_far_caps_have_no_weight() {
        for slot in [0, 1, 2, 3, 4, 5, 12, 13, 20, 21, 22, 23, 24, usize::MAX] {
            assert!(influence(slot, [-0.21, 1.39, 0.01]).is_none());
            assert!(influence(slot, [0.115, 0.47, -0.012]).is_none());
        }
        for slot in 0..24 {
            for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
                assert!(influence(slot, [x, 0.47, 0.02]).is_none());
            }
        }
        assert!(influence(18, [-0.1472, 0., 0.032]).is_none());
        assert!(influence(19, [0.1472, 0.028, -0.032]).is_none());
        assert!(influence(10, [0.05, 1.391, 0.53]).is_none());
        assert!(influence(11, human::PALM).is_none());
    }

    #[test]
    fn knee_seam_is_smooth_complementary_and_one_sided() {
        for i in 0..2 {
            let s = if i == 0 { -1. } else { 1. };
            let mut prev = 0.;
            for mm in -100..=100 {
                let p = [s * 0.115, 0.47 + mm as f32 / 1000., 0.02 - s * 0.032];
                let tibia = influence(16 + i, p).map_or(0., |(slot, w)| {
                    assert_eq!(slot, 14 + i);
                    w
                });
                let thigh = influence(14 + i, p).map_or(0., |(slot, w)| {
                    assert_eq!(slot, 16 + i);
                    w
                });
                assert!((tibia + thigh - 1.).abs() < 1e-5);
                assert!(tibia >= prev && (tibia - prev) < 0.009);
                if mm == 0 {
                    assert!((tibia - 0.5).abs() < 1e-6);
                }
                prev = tibia;
            }
            assert_eq!(prev, 1.);
        }
        assert!(influence(6, [0.21, 1.39, 0.01]).is_none());
        assert!(influence(15, [-0.095, 0.91, 0.]).is_none());
    }

    #[test]
    fn original_human_vertices_cover_all_six_joints_per_side() {
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&serde_json::json!({"outfit":"human_urban"}));
        human::spawn(&mut scene, "actor", outfit);
        let mut links = [[false; 24]; 24];
        for (slot, o) in scene.objects.iter().enumerate() {
            let mesh = o.shape.mesh().unwrap();
            for &vertex in &mesh.positions {
                if let Some((other, w)) = influence(slot, vertex) {
                    assert!(other < 24 && other != slot && w.is_finite() && w > 0. && w <= 1.);
                    assert!(other < 2 || slot % 2 == other % 2);
                    if w < 1. {
                        links[slot][other] = true;
                    }
                }
            }
        }
        let mut expected = [[false; 24]; 24];
        for i in 0..2 {
            expected[6 + i][0] = true;
            expected[14 + i][1] = true;
            for (a, b) in [(6, 8), (8, 10), (14, 16), (16, 18)] {
                expected[a + i][b + i] = true;
                expected[b + i][a + i] = true;
            }
        }
        assert_eq!(links, expected);
    }

    fn actor() -> (scene::Scene, Pose) {
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&serde_json::json!({"outfit":"human_desert"}));
        human::spawn(&mut scene, "actor", outfit);
        let pose = Pose {
            at: [3., 0., -2.],
            player: [1., 1.55, 5.],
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
        (scene, pose)
    }

    #[test]
    fn sleeve_bends_across_edges_while_gun_stays_rigid() {
        let (mut scene, mut s) = actor();
        // 固定看右上臂同一网格。比较局部增量和同一条三角边，不能只看物体的世界矩阵。
        let bind = scene.objects[7].shape.mesh().unwrap().clone();
        let gun = [12, 13].map(|i| scene.objects[i].shape.mesh().unwrap().clone());
        let mut previous = bind.positions.clone();
        for (tick, aim, toss) in [(8, 1., 0.), (18, 0., 0.29), (27, 0., 0.5)] {
            s.tick = tick;
            s.aiming = aim > 0.;
            s.aim_blend = aim;
            s.throwing = toss;
            // 由正式分派进入 human::pose，覆盖姿态解算之后的蒙皮回写。
            pose(&mut scene, 0, s);
            let drawn = scene.objects[7].shape.mesh().unwrap();
            assert_eq!(drawn.indices, bind.indices);
            assert_eq!(drawn.positions.len(), bind.positions.len());
            let delta = |i: u32| sub(drawn.positions[i as usize], previous[i as usize]);
            assert!(drawn.indices.iter().any(|&i| length(delta(i)) > 1e-5));
            assert!(drawn.indices.chunks_exact(3).any(|tri| {
                let a = delta(tri[0]);
                length(sub(a, delta(tri[1]))) > 1e-5 || length(sub(a, delta(tri[2]))) > 1e-5
            }));
            previous.clone_from(&drawn.positions);
            for o in &scene.objects {
                let mesh = o.shape.mesh().unwrap();
                assert!(mesh.is_valid());
                for n in &mesh.normals {
                    assert!((length(*n) - 1.).abs() < 0.001, "未归一的法线 {n:?}");
                }
            }
            for (i, rest) in gun.iter().enumerate() {
                let shape = &scene.objects[12 + i].shape;
                assert!(matches!(shape, scene::Shape::Solid { .. }));
                assert_eq!(shape.mesh().unwrap(), rest);
            }
        }
    }

    #[test]
    fn local_bounds_contain_the_current_pose_including_moving_seams() {
        let (mut scene, mut s) = actor();
        let original = scene::local_bounds(&scene.objects[7].shape);
        let mut left_bind_box = false;
        for step in 0..=42 {
            s.tick = step;
            s.throwing = step as f32 / 42.;
            s.phase = s.throwing * std::f32::consts::TAU;
            s.travel = [0.6, 0., 0.8];
            s.motion = 1.;
            pose(&mut scene, 0, s);
            for (i, o) in scene.objects.iter().enumerate() {
                let [lo, hi] = scene::local_bounds(&o.shape);
                for axis in 0..3 {
                    assert!(lo[axis].is_finite() && hi[axis].is_finite() && lo[axis] <= hi[axis]);
                }
                for v in &o.shape.mesh().unwrap().positions {
                    for axis in 0..3 {
                        let x = v[axis];
                        assert!(
                            x >= lo[axis] - 1e-6 && x <= hi[axis] + 1e-6,
                            "第 {step} 帧第 {i} 槽越界"
                        );
                        left_bind_box |= i == 7
                            && (x < original[0][axis] - 1e-5 || x > original[1][axis] + 1e-5);
                    }
                }
            }
        }
        // 若采样没有到达原包围盒外，这组数据就不能区分旧静态缓存与动态包围盒。
        assert!(left_bind_box);
    }
}
