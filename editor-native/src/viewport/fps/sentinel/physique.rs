//! 人物模板在绑定前重塑，网格索引、挂点、接缝和衣摆拓扑不变。
use super::*;
fn morph(slot: usize, v: V, amount: f32) -> V {
    match slot {
        0 | 1 | 2 | 22 | 23 => {
            let y = if slot == 0 { v[1] + CHEST[1] } else { v[1] };
            // 腰、胸廓、肩带分别加权，衣摆与袖口保留原位。
            let waist = ease((y - 0.97) / 0.06) * ease((1.13 - y) / 0.08);
            let chest = ease((y - 1.07) / 0.09) * ease((1.41 - y) / 0.09);
            let shoulder = ease((y - 1.29) / 0.07) * ease((1.465 - y) / 0.055);
            let gain = amount * (0.62 * waist + chest + 0.62 * shoulder);
            [v[0] * (1. + gain), v[1], v[2] * (1. + gain * 0.82)]
        }
        6..=9 | 14..=17 => {
            let bind = if slot < 10 {
                arm_bind(slot % 2)
            } else {
                leg_bind(slot % 2)
            };
            let k = usize::from(matches!(slot, 8 | 9 | 16 | 17));
            let axis = sub(bind[k + 1], bind[k]);
            let t = math::dot(sub(v, bind[k]), axis) / math::dot(axis, axis);
            if !(0.0..1.0).contains(&t) {
                return v;
            }
            let radial = sub(v, add(bind[k], scale(axis, t)));
            let w = ease(t * 3.) * ease((1. - t) * 2.4);
            add(v, scale(radial, w * amount * 1.19))
        }
        _ => v,
    }
}
pub(super) fn shape(slot: usize, build: &str, mesh: &mut Mesh) {
    let gain = match build {
        "lean" => -0.113,
        "heavy" => 0.149,
        _ => return,
    };
    if !matches!(slot,0..=2|6..=9|14..=17|22|23) {
        return;
    }
    for (i, (v, n)) in mesh.positions.iter_mut().zip(&mut mesh.normals).enumerate() {
        if slot == 0 && i < 2 * HEM_COUNT {
            continue;
        }
        let dst = morph(slot, *v, gain);
        if dst == *v {
            continue;
        }
        // 两条切向导数的叉积对应非线性形变后的几何法线，保留原始硬边。
        let hint = if n[0].abs() < 0.7 { [1., 0., 0.] } else { Y };
        let Some(u) = math::normalize(math::cross(*n, hint)) else {
            continue;
        };
        let tangent = |a| {
            let d = scale(a, 0.001);
            sub(morph(slot, add(*v, d), gain), morph(slot, sub(*v, d), gain))
        };
        if let Some(normal) = math::normalize(math::cross(tangent(u), tangent(math::cross(*n, u))))
        {
            *n = normal;
            *v = dst
        }
    }
}
#[test]
fn preserves_anchors_and_chest_normals() {
    let mut parts = Default::default();
    uniform(&mut parts);
    let mut a = parts[0].clone();
    shape(0, "heavy", &mut a);
    assert!(a.is_valid());
    assert_eq!(
        &parts[0].positions[..2 * HEM_COUNT],
        &a.positions[..2 * HEM_COUNT]
    );
    assert_ne!(parts[0].positions, a.positions);
    assert_eq!(parts[0].indices, a.indices);
    for n in a.normals {
        assert!((math::length(n) - 1.).abs() < 1e-4);
    }
}
