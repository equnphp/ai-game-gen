//! 用实际战斗槽、射线和离屏 GPU 检查替换人物后的表现，不修改手机工程。
use super::*;
use crate::viewport::{
    draw,
    effects::Batch,
    fps::{
        Gun,
        sentinel::{equip, pose_actor, spawn_dressed},
    },
    pick::BoundsCache,
};
use serde_json::json;
fn pose(tick: u64, x: f32, outfit: Outfit) -> Pose {
    Pose {
        at: [x, 0., 0.],
        player: [-1.0, 1.55, 5.],
        travel: [0., 0., 1.],
        throwing: 0.,
        aim_blend: 0.4,
        phase: tick as f32 * 0.115,
        motion: 1.,
        tick,
        flash_until: 0,
        hurt_until: 0,
        down_at: None,
        aiming: false,
        reaction: None,
        outfit,
    }
}
#[test]
fn bound_sections_follow_contacts_and_keep_weapons() {
    let obj = crate::asset3d::skin::rig_fixture();
    let outfit = Outfit::read(&json!({"outfit":"human_urban","armor":"black"}));
    let mut scene = scene::Scene::default();
    let rig = Performance::import(Some(&obj), None).unwrap().rig;
    let expected = rig.indices.len();
    let mut plates = vec![];
    for (i, name) in ["lean", "balanced", "heavy"].iter().enumerate() {
        let a =
            Actor::prepare(&json!({"build":name,"motion":"guard"}), Some(&obj), None, 3).unwrap();
        let slot = spawn_dressed(&mut scene, name, outfit);
        equip(&mut scene, slot, Gun::Ak47);
        let body = a.body.as_ref().unwrap();
        body.install(&mut scene, slot);
        let state = pose(3, (i as f32 - 1.) * 1.35, outfit);
        pose_actor(&mut scene, slot, state, 3., Some(&a));
        let parts = &scene.objects[slot..slot + 24];
        let mut n = 0;
        for k in SLOTS {
            let part = &parts[k];
            let m = part.shape.mesh().unwrap();
            assert!(part.pickable && m.is_valid() && part.world.is_finite());
            n += m.indices.len();
        }
        assert_eq!(n, expected);
        plates.push(parts[0].shape.mesh().unwrap().positions.clone());
        assert!(parts[13].pickable && parts[13].shape.mesh().is_some());
        let leg = parts[14].shape.mesh().unwrap().positions.clone();
        // 从背后穿过胸腔，避免正面武器干扰，命中必须归到当前实例。
        let ray = math::Ray {
            origin: [state.at[0], 1.16, -3.],
            dir: [0., 0., 1.],
        };
        let hit = BoundsCache::new(&scene)
            .pick_surface(&scene, &ray)
            .1
            .unwrap();
        assert_eq!(hit.slot, slot);
        pose_actor(
            &mut scene,
            slot,
            Pose {
                tick: 18,
                phase: 2.1,
                ..state
            },
            25.,
            Some(&a),
        );
        assert_ne!(
            scene.objects[slot + 14].shape.mesh().unwrap().positions,
            leg
        );
        pose_actor(
            &mut scene,
            slot,
            Pose {
                tick: 53,
                down_at: Some(22),
                ..state
            },
            4.,
            Some(&a),
        );
        assert!(scene.objects[slot..slot + 24].iter().all(|o| !o.pickable));
    }
    assert!(plates.windows(2).all(|w| w[0] != w[1]));
}
#[test]
#[ignore = "需要 0861 的外部 BVH 样本和 GPU"]
fn combat_cast_pixels() {
    let walk = std::fs::read_to_string(std::env::temp_dir().join("walk.bvh")).unwrap();
    let mut scene = scene::Scene::default();
    let mut actors = vec![];
    for (id, motion, uniform, gun) in [
        ("lean", "patrol", "human_desert", Gun::Mp5),
        ("balanced", "assault", "human_urban", Gun::Ak47),
        ("heavy", "guard", "human_woodland", Gun::Pulse),
    ] {
        let outfit = Outfit::read(&json!({"outfit":uniform,"armor":"black"}));
        let slot = spawn_dressed(&mut scene, id, outfit);
        equip(&mut scene, slot, gun);
        let a = Actor::prepare(&json!({"build":id,"motion":motion}), None, Some(&walk), 3).unwrap();
        actors.push((slot, outfit, a));
    }
    let (_instance, device, queue) = draw::tests::headless_device().unwrap();
    let mut gpu = draw::Gpu::new(&device, [960, 540]).unwrap();
    let eye = [0.2, 1.16, 3.];
    let view = Mat4::look_at(eye, [0., 0.94, 0.], Y).unwrap();
    let vp = Mat4::orthographic(3.84, 2.16, 0.02, 15.).unwrap() * view;
    let mut out = std::env::var_os("GG_CAST_CAPTURE")
        .map(|_| std::fs::File::create_new(std::env::temp_dir().join("cast.raw")).unwrap());
    let mut before = vec![];
    for f in 0..85 {
        if out.is_none() && !matches!(f, 0 | 20 | 50 | 84) {
            continue;
        }
        for (i, (slot, outfit, a)) in actors.iter().enumerate() {
            let mut state = pose(f * 2 + i as u64 * 19, (i as f32 - 1.) * 1.02, *outfit);
            state.aim_blend = (f as f32 / 16.).sin() * 0.4 + 0.5;
            assert!(a.steps(&state).is_some());
            pose_actor(&mut scene, *slot, state, 3., Some(a));
        }
        assert_eq!(
            gpu.render(
                &device,
                &queue,
                &scene,
                &[],
                &[],
                &[],
                1.,
                &vp,
                eye,
                1,
                Some(&Batch::default())
            ),
            (scene.objects.len(), false)
        );
        let pixels = draw::tests::read_pixels(&device, &queue, &gpu);
        if f == 0 {
            before = pixels.clone()
        } else if f == 20 {
            for col in 0..3 {
                let delta = pixels
                    .chunks_exact(4)
                    .zip(before.chunks_exact(4))
                    .enumerate()
                    .filter(|(i, (a, b))| i % 960 / 320 == col && a != b)
                    .count();
                eprintln!("cast column {col} changed {delta}");
                assert!(delta > 500)
            }
        }
        if let Some(file) = &mut out {
            use std::io::Write;
            file.write_all(&pixels).unwrap();
        }
    }
    // 同一战斗路径也要能同时绑定外部原件与动捕，并保留武器。
    let obj = crate::asset3d::skin::rig_fixture();
    let a = Actor::prepare(
        &json!({"build":"lean","motion":"guard"}),
        Some(&obj),
        Some(&walk),
        3,
    )
    .unwrap();
    let (slot, outfit, _) = &actors[1];
    a.body.as_ref().unwrap().install(&mut scene, *slot);
    let mut first = vec![];
    for tick in [2, 33] {
        pose_actor(&mut scene, *slot, pose(tick, 0., *outfit), 3., Some(&a));
        assert_eq!(
            gpu.render(
                &device,
                &queue,
                &scene,
                &[],
                &[],
                &[],
                1.,
                &vp,
                eye,
                2,
                Some(&Batch::default())
            ),
            (scene.objects.len(), false)
        );
        let rgba = draw::tests::read_pixels(&device, &queue, &gpu);
        if tick == 2 {
            first = rgba
        } else {
            assert!(rgba.iter().zip(&first).filter(|(a, b)| a != b).count() > 500)
        }
    }
}

// 固定几何、固定通道，不经对话或生成模型，直接测量重定向和鞋底在世界空间中的误差。
use crate::asset3d::skin::motion_fixture::human;
#[test]
fn fixed_source_twist_survives() {
    let clip = human(
        &[
            [0.; 8],
            [0., 60., 0., 0., 0., 0., 0., 0.],
            [35., 0., 0., 0., 0., 0., 0., 0.],
        ],
        0.25,
    );
    check_twist(&clip);
}
fn check_twist(clip: &str) {
    let perf = Performance::import(None, Some(clip)).unwrap();
    let a = perf.palette(0.).unwrap();
    let b = perf.palette(0.25).unwrap();
    let c = perf.palette(0.5).unwrap();
    let twist = (Mat4(b[4]) * Mat4(a[4]).inverse().unwrap()).transform_dir(Y);
    let chest = Mat4(c[1]).transform_dir(Z);
    eprintln!("twist={twist:?} chest={chest:?}");
    assert!(math::length(sub(twist, [0., 0.5, 0.8660254])) < 0.0001);
    assert!((chest[0] - 35f32.to_radians().sin()).abs() < 0.0001);
}
fn gait_sample() -> String {
    gait_with_chest(11.)
}
fn gait_with_chest(yaw_degrees: f32) -> String {
    let f: Vec<_> = (0..=64)
        .map(|i| {
            let p = i as f32 * std::f32::consts::TAU / 64.;
            let wave = p.cos();
            [
                yaw_degrees * wave,
                0.,
                0.,
                0.,
                -26. * wave,
                26. * wave,
                43. * (-p.sin()).max(0.),
                43. * p.sin().max(0.),
            ]
        })
        .collect();
    human(&f, 1. / 64.)
}
#[test]
fn combat_walk_blends_source_spine_without_duplicating_neck_or_foot_motion() {
    let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
    let actor = |degrees| {
        Actor::prepare(
            &json!({"build":"balanced","motion":"patrol"}),
            None,
            Some(&gait_with_chest(degrees)),
            3,
        )
        .unwrap()
    };
    // 左右腿完全相同，唯一区别来自 BVH 胸部通道。走战斗入口，比较真实槽位。
    let (still, turning) = (actor(0.), actor(24.));
    let mut scene = scene::Scene::default();
    let first = spawn_dressed(&mut scene, "still", outfit);
    let other = spawn_dressed(&mut scene, "turning", outfit);
    let mut state = pose(12, 0., outfit);
    state.phase = 0.16;
    state.aim_blend = 0.;
    let frame = turning.gait(&state).unwrap();
    assert!(math::length(frame.spine) > 0.08 && math::length(frame.spine) <= 0.21);
    assert!(math::length(frame.neck) < 1e-5, "不能把父级转肩再施加给颈部");
    let mut difference = |s| {
        pose_actor(&mut scene, first, s, 4., Some(&still));
        pose_actor(&mut scene, other, s, 4., Some(&turning));
        for slot in [1, 14, 15, 16, 17, 18, 19] {
            assert_eq!(scene.objects[first + slot].world, scene.objects[other + slot].world);
        }
        let forward = |slot: usize| scene.objects[slot + 2].world.transform_dir(Z);
        math::length(sub(forward(first), forward(other)))
    };
    let free = difference(state);
    let partial = difference(Pose { aim_blend: 0.5, ..state });
    assert!(free > 0.07 && (0.45..0.55).contains(&(partial / free)));
    for masked in [
        Pose { aim_blend: 1., ..state },
        Pose { motion: 0., ..state },
        Pose { throwing: 0.5, ..state },
        Pose { flash_until: state.tick + 8, ..state },
        Pose { down_at: Some(0), tick: 40, ..state },
    ] {
        assert!(difference(masked) < 1e-5);
    }
    assert!((difference(state) - free).abs() < 1e-5);
}

#[test]
fn fixed_source_stance_follows_distance() {
    check_foot(&gait_sample());
}
#[test]
#[ignore = "0861 同一对照样本"]
fn original_inputs_after_update() {
    let file = |name: &str| std::fs::read_to_string(std::env::temp_dir().join(name)).unwrap();
    check_twist(&file("axis.bvh"));
    check_foot(&file("walk.bvh"));
}
fn check_foot(walk: &str) {
    let outfit = Outfit::read(&json!({"outfit":"human_urban","armor":"black"}));
    let a = Actor::prepare(
        &json!({"build":"heavy","motion":"guard"}),
        None,
        Some(&walk),
        3,
    )
    .unwrap();
    let mut scene = scene::Scene::default();
    spawn_dressed(&mut scene, "walker", outfit);
    let mut drift = 0f32;
    for delay in [1, 2, 5] {
        let mut origin = None;
        for i in 0..=23 {
            let phase = 0.18 + i as f32 * 0.12;
            let mut s = pose(i * delay, 0., outfit);
            s.phase = phase;
            s.at = [0., 0., phase / 5.];
            s.player = add(s.at, [0., 1.55, 5.]);
            pose_actor(&mut scene, 0, s, 4., Some(&a));
            let foot = scene.objects[18]
                .world
                .transform_point([-0.1472, 0., 0.032]);
            drift = drift
                .max(math::length(sub(foot, *origin.get_or_insert(foot))))
                .max(foot[1].abs());
        }
    }
    eprintln!("gait drift={drift} metres");
    assert!(drift < 0.0001);
}

#[test]
fn captured_feet_keep_motion_in_swing_not_during_stance() {
    let walk = gait_sample();
    let a = Actor::prepare(
        &json!({"build":"balanced","motion":"patrol"}),
        None,
        Some(&walk),
        3,
    )
    .unwrap();
    let mut state = pose(1, 0., Outfit::read(&json!({"outfit":"human_urban"})));
    state.phase = 1.36;
    let early = a.steps(&state).unwrap();
    state.tick = 823;
    assert_eq!(a.steps(&state), Some(early));
    state.phase += std::f32::consts::PI;
    let late = a.steps(&state).unwrap();
    assert!((late[0][0] - early[0][0]).abs() > 0.04);
    state.phase += std::f32::consts::PI;
    for i in 0..2 {
        assert!(math::length(sub(a.steps(&state).unwrap()[i], early[i])) < 1e-5)
    }
}
#[test]
fn bvh_rotates_left_hand_and_ankle_without_moving_elbow_or_knee() {
    use super::super::motion_body::{preview_body, preview_motion};
    let clip = human(&[[0.; 8], [0., 0., 60., -40., 0., 0., 0., 0.]], 0.5);
    let actor = Performance::import(None, Some(&clip)).unwrap();
    let mut scene = preview_body();
    let mut output = vec![];
    for t in [0., 0.25, 0.5] {
        let (body, tips) = actor.sample(t).unwrap();
        assert!(preview_motion(&mut scene, &body, tips, 0));
        output.push(scene.objects.iter().map(|o| o.world).collect::<Vec<_>>());
    }
    // 预览不含两个枪械槽，左脚索引为 16。左右动作不得串到另一侧。
    for k in [8, 9, 11, 14, 15, 17] {
        assert_eq!(output[0][k].0, output[2][k].0);
    }
    for (k, pivot, axis, angle) in [
        (10, arm_bind(0)[2], Z, 60f32),
        (16, leg_bind(0)[2], [1., 0., 0.], -40f32),
    ] {
        let anchor = output[0][k].transform_point(pivot);
        for (n, frame) in output.iter().enumerate() {
            let m = frame[k];
            assert!(math::length(sub(m.transform_point(pivot), anchor)) < 1e-5);
            let delta = m * output[0][k].inverse().unwrap();
            let expected =
                Quat::from_axis_angle(axis, angle.to_radians() * 0.5 * n as f32).rotate(Y);
            assert!(math::length(sub(delta.transform_dir(Y), expected)) < 0.0001);
        }
    }
}
