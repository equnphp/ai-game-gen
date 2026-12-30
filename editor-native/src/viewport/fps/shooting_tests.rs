//! 从关卡转换、Jolt 角色和触屏输入走实际试玩步。测试快照不接触任何用户目录。
use super::*;
use crate::viewport::{draw, mesh::Mesh};

// 传入战斗参数时生成第二版规则，否则与旧规则完全一致。
fn level_with(combat: Option<Value>) -> Level {
    let mut recipe = json!({"format":"gg-scene3d-target-range-proposal/1","name":"信号场",
        "arena":{"widthM":20,"depthM":24,"cover":[]},
        "spawn":{"xM":0.25,"zM":4.25,"yawCdeg":0},
        "targets":[{"xM":0.25,"zM":-1.75,"centerYM":1.6,"halfExtentM":0.45},
        {"xM":4.25,"zM":-3.75,"centerYM":1.6,"halfExtentM":0.45}]});
    if let Some(value) = combat {
        recipe["format"] = json!("gg-scene3d-target-range-proposal/2");
        recipe["combat"] = value;
    }
    let (body, rules) = crate::range_objects::convert(
        &recipe,
        "13131313-3333-4333-8333-000000000001",
        uuid::Uuid::nil(),
    )
    .unwrap();
    Level {
        actor:None,
        source: super::Source::Committed,
        consumer: "test".into(),
        snapshot: format!("sha256:{}", "1".repeat(64)),
        rules,
        scene: json!({"kind":"scene3d","schemaVersion":1,"body":body}),
    }
}

fn open(battle: bool) -> Run {
    Run::open(&level_with(None), battle).unwrap()
}

// 对话给出的模式、武器、后坐力和敌人外观要真正进入试玩；切枪顺序、场景对象数和胸口灯保持不变。
#[test]
fn rules_v2_sets_starting_weapon_recoil_and_enemy_outfit() {
    let combat = json!({"mode":"combat","weapon":"mp5","recoil":"strong","ballistics":"projectile",
        "hitReaction":"regional","enemy":{"outfit":"desert","goggles":"smoke","armor":"black"}});
    let level = level_with(Some(combat.clone()));
    assert!(starts_in_combat(&level));
    assert!(!starts_in_combat(&level_with(None)));
    let mut r = Run::open(&level, true).unwrap();
    let plain = open(true);
    assert_eq!(r.gun, Gun::Mp5);
    // MP5 按材质合并网格，持枪时场景对象更少；两把模型合计与旧规则一致。
    assert_eq!(
        r.scene.objects.len() + r.reserve.len(),
        plain.scene.objects.len() + plain.reserve.len()
    );
    assert_eq!(
        r.reserve.len(),
        plain.scene.objects.len() - plain.weapon.slot
    );
    r.cycle_weapon();
    assert_eq!(r.gun, Gun::Rail);
    r.cycle_weapon();
    assert_eq!(r.gun, Gun::Pulse);
    assert_eq!(r.scene.objects.len(), plain.scene.objects.len());
    assert_eq!(r.reserve.len(), mp5::model().len());
    let first = |run: &Run| {
        run.scene
            .objects
            .iter()
            .enumerate()
            .find(|(_, o)| o.kind.starts_with("sentinel"))
            .unwrap()
            .0
    };
    let (a, b) = (first(&r), first(&plain));
    let outfit = sentinel::Outfit::read(&level.rules["combat"]["enemy"]);
    assert_eq!(r.scene.objects[a + 5].color, outfit.lens.color());
    assert_ne!(
        r.scene.objects[a + 5].color,
        plain.scene.objects[b + 5].color
    );
    assert_eq!(
        r.scene.objects[a + 23].color,
        plain.scene.objects[b + 23].color
    );
    assert_eq!(r.scene.objects[a + 3].color, outfit.cloth.color());
    assert_eq!(r.scene.objects[a + 2].color, outfit.plate.color());
    assert_eq!(r.scene.objects[a].color, plain.scene.objects[b].color);
    // 哨兵以外的可拾取场景与旧规则逐项相同，手持模型之前没有多余或缺失的对象。
    let world = |run: &Run| -> Vec<_> {
        run.scene.objects[..run.weapon.slot]
            .iter()
            .filter(|o| !o.kind.starts_with("sentinel"))
            .map(|o| (o.id.clone(), o.kind.clone(), o.color))
            .collect()
    };
    assert_eq!(world(&r), world(&plain));
    let rise = |scale: f32| {
        let mut kick = recoil::Recoil::scaled(scale);
        kick.kick(Gun::Mp5);
        kick.angles()[1]
    };
    assert!(rise(1.35) > rise(1.) && rise(0.7) < rise(1.));
    assert_eq!(rise(0.), rise(1.));
    assert_eq!(rise(f32::NAN), rise(1.));
    // 第二版规则写明打靶模式时不开局交战，武器与后坐力仍然生效。
    let mut range = combat.clone();
    range["mode"] = json!("range");
    let mut r = Run::open(&level_with(Some(range)), false).unwrap();
    assert!(r.battle.is_none());
    assert_eq!(r.gun, Gun::Mp5);
    assert_eq!(r.kick.angles(), [0.; 2]);
    assert_ne!(r.key, open(false).key);
}

fn press(run: &mut Run, down: bool) {
    let phase = if down {
        egui::TouchPhase::Start
    } else {
        egui::TouchPhase::End
    };
    run.controls
        .touch((1, 2), phase, Pos2::ZERO, Role::Fire, Pos2::ZERO);
}
fn step(run: &mut Run) {
    run.step(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024., 512.)))
        .unwrap();
}

#[test]
fn shot_arrives_after_switch_and_only_once() {
    let mut r = open(false);
    r.cycle_weapon();
    press(&mut r, true);
    step(&mut r);
    press(&mut r, false);
    assert_eq!(r.hits.len(), 0);
    assert_eq!(r.events[0]["type"], "shot.fired");
    r.cycle_weapon();
    for _ in 0..10 {
        step(&mut r);
    }
    assert_eq!(r.hits.len(), 1);
    let records: Vec<_> = r.impacts.active(r.tick).collect();
    assert_eq!(records.len(), 1);
    assert!(!records[0].0.heavy);
    assert!(records[0].0.tick > 1);
    assert_eq!(r.events.last().unwrap()["type"], "target.hit");
    assert_eq!(r.events.last().unwrap()["tick"], records[0].0.tick);
    assert_eq!(r.shots, 1);
}

#[test]
fn mp5_spray_changes_contact_points_and_recovers() {
    let mut r = open(false);
    let start = r.camera().1;
    r.cycle_weapon();
    press(&mut r, true);
    // 装甲粒子只保留 16 步，逐步记录真实接触，不把最后两颗误当作连发的前两颗。
    let mut marks = Vec::new();
    let mut up = start;
    for tick in 1..=58 {
        if tick == 47 {
            press(&mut r, false);
        }
        step(&mut r);
        if tick == 46 {
            up = r.camera().1;
        }
        marks.extend(
            r.impacts
                .active(r.tick)
                .filter(|(_, age)| *age == 0)
                .map(|(i, _)| i.point),
        );
    }
    assert_eq!(r.shots, 10);
    assert!(up[1] > start[1] + 0.03 && up[0] != start[0]);
    eprintln!(
        "GG_BURST shots={} forward={:?} impacts={:?}",
        r.shots, up, marks
    );
    assert_eq!(marks.len(), 10);
    assert!(marks[1][1] > marks[0][1] + 0.025);
    for _ in 0..128 {
        step(&mut r);
    }
    assert_eq!(r.camera().1, start);
    assert_eq!(r.shots, 10);
}

#[test]
fn animated_mesh_decides_part_not_a_height_threshold() {
    for (part, expected, damage) in [
        (3, "head", 56),
        (0, "torso", 30),
        (6, "leftArm", 18),
        (7, "rightArm", 18),
        (16, "leftLeg", 22),
        (17, "rightLeg", 22),
        (13, "weapon", 9),
    ] {
        let mut r = open(true);
        let base = r
            .scene
            .objects
            .iter()
            .position(|o| o.kind == "sentinel" && o.world.transform_point([0.; 3])[0] < 1.)
            .unwrap();
        let at = r.scene.objects[base + part].world.transform_point([0.; 3]);
        let id = r.scene.objects[base].id.clone();
        let eye = r.camera().0;
        let origin = [at[0], at[1], eye[2]];
        r.rounds.launch(origin, origin, at, Gun::Mp5, None).unwrap();
        for tick in 1..=6 {
            r.tick = tick;
            for stop in r.rounds.advance(&r.scene, &r.bounds, tick, None).unwrap() {
                let flight::Stop::World {
                    contact,
                    point,
                    gun,
                } = stop
                else {
                    panic!()
                };
                r.resolve(contact, point, gun).unwrap();
            }
        }
        let event = r.events.last().unwrap();
        eprintln!("GG_HIT expected={expected} actual={event}");
        assert_eq!(event["part"], expected);
        assert_eq!(event["damage"], damage);
        assert_eq!(r.battle.as_ref().unwrap().health(&id), Some(100 - damage));
    }
}

#[test]
fn sweep_stops_on_thin_cover_even_before_the_muzzle() {
    let mut scene = scene::Scene::default();
    scene.objects.push(scene::DrawObject {
        id: "thin".into(),
        name: String::new(),
        kind: "range-wall".into(),
        color: [1.; 3],
        world: Mat4::IDENTITY,
        pickable: true,
        shape: scene::Shape::Solid {
            mesh: Mesh::box_mesh([1., 1., 0.002]),
        },
    });
    let cache = pick::BoundsCache::new(&scene);
    for z in [0.6, -0.1] {
        let mut f = flight::Volley::default();
        f.launch([0., 0., 1.], [0., 0., z], [0., 0., -2.], Gun::Rail, None)
            .unwrap();
        let stops = f.advance(&scene, &cache, 1, None).unwrap();
        let [flight::Stop::World { point, .. }] = &stops[..] else {
            panic!()
        };
        assert!((point[2] - 0.001).abs() < 0.0001);
        assert!(f.advance(&scene, &cache, 2, None).unwrap().is_empty());
    }
}

#[test]
fn dodging_after_launch_prevents_damage() {
    let scene = scene::Scene::default();
    let cache = pick::BoundsCache::new(&scene);
    for dodge in [true, false] {
        let mut f = flight::Volley::default();
        f.launch([0., 1., 5.], [0., 1., 5.], [0., 1., 0.], Gun::Mp5, None)
            .unwrap();
        let mut hits = 0;
        for i in 0..7 {
            let feet = if dodge && i >= 1 {
                [1., 0., 0.]
            } else {
                [0.; 3]
            };
            let avatar = flight::Player {
                feet,
                previous: feet,
                size: [0.35, 1.8],
            };
            let stops = f.advance(&scene, &cache, i, Some(avatar)).unwrap();
            if i == 0 {
                assert!(stops.is_empty());
            }
            hits += stops.len();
        }
        assert_eq!(hits, usize::from(!dodge));
    }
}

// 输出每个时刻的原始 GPU 像素用于人工核对。没有临时槽时仅校验渲染、模型切换及像素差异。
#[test]
#[ignore = "需要可回读的 Android GPU"]
fn device_burst_and_recovery() {
    let (_instance, device, queue) = draw::tests::headless_device().unwrap();
    let mut gpu = draw::Gpu::new(&device, [1024, 512]).unwrap();
    let mut r = open(true);
    let export = std::env::var("GG_FPS_FRAMES").as_deref() == Ok("1");
    let mut last = None;
    for tick in 0..=96 {
        if tick == 1 {
            r.cycle_weapon();
        }
        if tick == 4 {
            press(&mut r, true);
        }
        if tick == 35 {
            press(&mut r, false);
        }
        if tick > 0 {
            step(&mut r);
        }
        if !export && ![0, 1, 4, 5, 7, 9, 12, 18, 24, 34, 41, 60, 90, 94, 96].contains(&tick) {
            continue;
        }
        if tick == 94 || tick == 96 {
            r.cycle_weapon();
        }
        let (eye, dir) = r.camera();
        let view = Mat4::look_at(eye, math::add(eye, dir), [0., 1., 0.]).unwrap();
        r.present_shots(eye, view, r.tick).unwrap();
        let vp = Mat4::perspective(FOV, 2., 0.05, 160.).unwrap() * view;
        let key = r.render_key();
        assert_eq!(
            gpu.render(
                &device,
                &queue,
                &r.scene,
                &[],
                &[],
                &[],
                2.,
                &vp,
                eye,
                key,
                Some(&r.effects)
            ),
            (r.scene.objects.len(), false)
        );
        let rgba = draw::tests::read_pixels(&device, &queue, &gpu);
        assert!(last.as_ref() != Some(&rgba), "重复帧 {tick}");
        if export {
            use std::io::Write;
            let path = std::env::temp_dir().join(format!("burst-{tick}.rgba"));
            std::fs::File::create_new(path)
                .unwrap()
                .write_all(&rgba)
                .unwrap();
        }
        eprintln!(
            "GG_FPS tick={tick} gun={:?} offset={:?} shots={}",
            r.gun,
            r.kick.angles(),
            r.shots
        );
        last = Some(rgba);
    }
    assert_eq!(r.shots, 7);
    assert!(r.events.iter().any(|e| e["type"] == "enemy.hit"));
}

// 第四代读取的是本次模型给出的整组战斗配置，不能因切枪重置弹道、角色或冷却。
#[test]
fn tuned_preview_uses_stable_people_switches_and_one_grenade() {
    let mut l = level_with(None);
    l.rules["combat"] = json!({"mode":"combat","weapon":"mp5","recoil":"standard",
        "enemy":{"outfit":"human_urban","armor":"black","goggles":"smoke"},
        "ak47":true,"squad":true,"enemyWeapons":["ak47","mp5"],"shotAudio":true,
        "playerGrenades":true,"enemyGrenades":true});
    let mut r = Run::open(&l, true).unwrap();
    let size = r.scene.objects.len();
    assert!(r.scene.objects.iter().any(|o| o.kind == "sentinel-skin"));
    let start = r.render_key();
    for _ in 0..3 {
        r.cycle_weapon();
        assert_eq!(r.gun, Gun::Ak47);
        assert_ne!(r.render_key(), start);
        assert_eq!(r.scene.objects.len() - r.weapon.slot, ak47::model().len());
        r.cycle_weapon();
        assert_eq!(r.gun, Gun::Rail);
        r.cycle_weapon();
        assert_eq!(r.gun, Gun::Pulse);
        r.cycle_weapon();
        assert_eq!(r.gun, Gun::Mp5);
        assert_eq!(r.scene.objects.len(), size);
    }
    r.cycle_weapon();
    r.controls.frag = true;
    for _ in 0..153 {
        step(&mut r)
    }
    assert_eq!(r.frags.left, 1);
    assert_eq!(
        r.events
            .iter()
            .filter(|e| e["type"] == "grenade.blast")
            .count(),
        1
    );
}

// 用合成场地和真实关节、持枪网格及 GPU 做近景校对。镜头只存在于测试，不读写用户工程。
#[test]
#[ignore = "需要可回读的 Android GPU"]
fn device_human_gait() {
    use sentinel::{Outfit, Pose, Reaction, Zone};
    use std::io::Write;
    let (_instance, device, queue) = draw::tests::headless_device().unwrap();
    let mut gpu = draw::Gpu::new(&device, [640, 512]).unwrap();
    let mut r = open(false);
    r.scene.objects.truncate(r.weapon.slot);
    r.scene.objects.retain(|o| !r.targets.contains(&o.id));
    let outfit = Outfit::read(&json!({"outfit":"human_urban","armor":"black","goggles":"smoke"}));
    let slot = sentinel::spawn_dressed(&mut r.scene, "walk-probe", outfit);
    sentinel::equip(&mut r.scene, slot, Gun::Ak47);
    // 近距离镜头与实际玩法采用同一档位选择，避免错误使用中景网格。
    sentinel::select_detail(&mut r.scene,slot,2.);
    let record = std::env::var("GG_GAIT_CAPTURE").as_deref() == Ok("1");
    let mut out =
        record.then(|| std::fs::File::create_new(std::env::temp_dir().join("walk.rgba")).unwrap());
    let mut last: Option<Vec<u8>> = None;
    let mut at = [-0.9, 0., 0.];
    let mut phase = 0.;
    for tick in 0..360u64 {
        let dir = match tick {
            0..80 => [0., 0., 1.],
            80..152 => [1., 0., 0.],
            _ => [0., 0., -1.],
        };
        let k = tick as f32;
        let speed = match tick {
            0..80 => (k.min(80. - k) / 8.).min(1.),
            80..152 => ((k - 80.).min(152. - k) / 8.).min(1.),
            152..228 => ((k - 152.).min(228. - k) / 8.).min(1.),
            _ => 0.,
        };
        let distance = speed * 1.58 / 60.;
        at = math::add(at, math::scale(dir, distance));
        phase += distance * 5.;
        let throwing = ((k - 232.) / 42.).clamp(0., 1.);
        let aim = ((k - 53.) / 10.).clamp(0., 1.) * (1. - ((k - 222.) / 10.).clamp(0., 1.))
            + ((k - 274.) / 10.).clamp(0., 1.);
        let hurt = (292..310).contains(&tick);
        sentinel::pose(
            &mut r.scene,
            slot,
            Pose {
                at,
                player: math::add(at, [0., 1.5, 6.]),
                travel: dir,
                throwing,
                aim_blend: aim,
                phase,
                motion: speed,
                tick,
                flash_until: if (108..128).contains(&tick) {
                    tick + (8 - tick % 8)
                } else {
                    0
                },
                hurt_until: if hurt { 310 } else { 0 },
                down_at: (tick >= 318).then_some(318),
                aiming: aim > 0.5,
                reaction: hurt.then_some(Reaction {
                    zone: Zone::LeftLeg,
                    tick: 292,
                    heavy: true,
                }),
                outfit,
            },
        );
        if tick == 253 {
            let hand = sentinel::throw_palm(&r.scene, slot, outfit).unwrap();
            let release = sentinel::throw_origin(at, math::add(at, [0., 1.5, 6.]), outfit);
            assert!(math::length(math::sub(hand, release)) < 0.001);
            r.frags.enemy(release, math::add(at, [0., 1.5, 8.]), tick);
        }
        if tick >= 253 {
            r.frags
                .advance(tick, [0., 1.5, 8.], [0., 0., -1.], &mut r.audio);
        }
        if tick % 2 != 0
            || (!record
                && ![0, 18, 52, 90, 138, 174, 222, 246, 252, 274, 292, 332, 358].contains(&tick))
        {
            continue;
        }
        let tilt = ((k - 317.) / 31.).clamp(0., 1.);
        let target = math::add(at, [0., 0.94 - 0.51 * tilt, -0.70 * tilt]);
        let eye = math::add(
            target,
            [1.10 + 0.69 * tilt, 0.30 + 0.93 * tilt, 1.94 - 0.67 * tilt],
        );
        let view = Mat4::look_at(eye, target, [0., 1., 0.]).unwrap();
        let vp = Mat4::perspective(FOV, 1.25, 0.05, 160.).unwrap() * view;
        let mut fx = crate::viewport::effects::Batch::default();
        r.frags.draw(&mut fx, eye, tick);
        if (235..253).contains(&tick) {
            blast_fx::grenade(
                &mut fx,
                eye,
                sentinel::throw_palm(&r.scene, slot, outfit).unwrap(),
                [0.; 3],
                frags::FUSE,
            );
        }
        assert_eq!(
            gpu.render(
                &device,
                &queue,
                &r.scene,
                &[],
                &[],
                &[],
                1.25,
                &vp,
                eye,
                r.render_key(),
                Some(&fx)
            ),
            (r.scene.objects.len(), false)
        );
        let rgba = draw::tests::read_pixels(&device, &queue, &gpu);
        assert_eq!(rgba.len(), 640 * 512 * 4);
        if tick < 318 && tick % 18 == 0 {
            assert!(
                last.as_deref() != Some(&rgba[..]),
                "动作没有改变画面 {tick}"
            );
            last = Some(rgba.clone());
        }
        if let Some(f) = out.as_mut() {
            f.write_all(&rgba).unwrap();
        }
    }
}
