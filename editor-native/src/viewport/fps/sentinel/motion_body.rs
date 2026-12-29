//! 只读动捕预览。输入为标准人形的 11 个蒙皮矩阵；按内置人物的实际骨段长度重建关节。
//! 与战斗角色共用绑定网格、手指、表情、衣摆和材质，不创建玩法实体或写入存档。
use super::*;
fn outfit() -> Outfit {
    Outfit {
        cloth: super::super::Cloth::HumanUrban,
        ..Outfit::default()
    }
}
pub(in crate::viewport) fn preview_body() -> scene::Scene {
    let mut scene = scene::Scene::default();
    spawn(&mut scene, "motion", outfit());
    residency::select(&mut scene, 0, 2.);
    // 预览没有装备，保留原关节编号，仅从绘制列表摘掉两个枪械槽。
    scene.objects.drain(12..14);
    scene
}
fn chain(bind: [V; 3], parent: Mat4, source: [Mat4; 2]) -> [Mat4; 2] {
    let mut start = parent.transform_point(bind[0]);
    std::array::from_fn(|i| {
        let a = bind[i];
        let b = bind[i + 1];
        // 标准骨架四肢在绑定姿势下沿 -Y。去掉来源平移，以目标上段末端作为下一段起点。
        let align = Quat::between(sub(b, a), [0., -1., 0.]);
        let r = source[i] * Mat4::from_trs([0.; 3], align, [1.; 3]);
        let m = Mat4::translation(sub(start, r.transform_point(a))) * r;
        start = m.transform_point(b);
        m
    })
}
fn map(p: &[Mat4; 11]) -> [Mat4; 24] {
    // 角色槽 0 是上衣、槽 1 是腰带，顺序与标准骨架的骨盆和脊柱相反。
    let mut j = [p[1]; 24];
    j[1] = p[0];
    j[3..6].fill(p[2]);
    for i in 0..2 {
        let a = 3 + i * 2;
        let l = 7 + i * 2;
        let [upper, fore] = chain(arm_bind(i), p[1], [p[a], p[a + 1]]);
        j[6 + i] = upper;
        j[8 + i] = fore;
        j[10 + i] = fore;
        let [thigh, shin] = chain(leg_bind(i), p[0], [p[l], p[l + 1]]);
        j[14 + i] = thigh;
        j[16 + i] = shin;
        j[18 + i] = shin;
        j[20 + i] = shin;
    }
    j
}
pub(in crate::viewport) fn preview_motion(
    scene: &mut scene::Scene,
    palette: &[[f32; 16]],
    tips: [Quat; 4],
    tick: u64,
) -> bool {
    let Ok(p): Result<&[[f32; 16]; 11], _> = palette.try_into() else {
        return false;
    };
    if scene.objects.len() != 22 {
        return false;
    }
    let mut joints = map(&p.map(Mat4));
    // 末端用自身的转轴。握拳与眼部等细节仍沿用相同的局部解算。
    for i in 0..2 {
        for (k, b, r) in [
            (10 + i, arm_bind(i), tips[i]),
            (18 + i, leg_bind(i), tips[2 + i]),
        ] {
            joints[k] = crate::viewport::skinning::limb_ends::rotate_tip(joints[k], b[2], r);
        }
    }
    let state = Pose {
        at: [0.; 3],
        player: [0., 1.67, 6.],
        travel: [0.; 3],
        throwing: 0.,
        aim_blend: 0.,
        phase: 0.,
        motion: 0.,
        tick,
        flash_until: 0,
        hurt_until: 0,
        down_at: None,
        aiming: false,
        reaction: None,
        outfit: outfit(),
    };
    for (k, o) in scene.objects.iter_mut().enumerate() {
        let i = if k >= 12 { k + 2 } else { k };
        deform(o, i, state, Mat4::IDENTITY, &joints);
        o.pickable = false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_anchors_keep_both_elbows_and_knees_closed() {
        let mut scene = preview_body();
        assert!(scene.objects.iter().all(|o| o.kind != "sentinel-mp5"));
        assert!(!preview_motion(&mut scene, &[], [Quat::IDENTITY; 4], 0));
        for t in 0..48 {
            let p = std::array::from_fn(|i| {
                Mat4::from_trs(
                    [0.04 * i as f32, 0.01, -0.1],
                    Quat::from_axis_angle(Y, 0.04 * (t + i) as f32)
                        .mul(Quat::from_axis_x((t as f32 * 0.13 + i as f32).sin())),
                    [1.; 3],
                )
            });
            let j = map(&p);
            for i in 0..2 {
                for (bind, parent, a) in [(arm_bind(i), 0, 6 + i), (leg_bind(i), 1, 14 + i)] {
                    for (point, x, y) in [
                        (bind[0], parent, a),
                        (bind[1], a, a + 2),
                        (bind[2], a + 2, a + 4),
                    ] {
                        assert!(
                            math::length(sub(
                                j[x].transform_point(point),
                                j[y].transform_point(point)
                            )) < 1e-5
                        );
                    }
                }
            }
            assert!(preview_motion(
                &mut scene,
                &p.map(|x| x.0),
                [Quat::IDENTITY; 4],
                t as u64
            ));
        }
    }
}
