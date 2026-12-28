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
