use super::*;
use crate::viewport::{math::Mat4, mesh::Mesh};

fn box_object(id: &str, center: V, size: V) -> scene::DrawObject {
    scene::DrawObject {
        id: id.into(),
        name: id.into(),
        kind: "static".into(),
        color: [0.5; 3],
        world: Mat4::translation(center),
        shape: scene::Shape::Solid {
            mesh: Mesh::box_mesh(size),
        },
        pickable: true,
    }
}

fn arena(
    anchors: &[(&str, V)],
    obstacles: Vec<scene::DrawObject>,
    player: V,
) -> (scene::Scene, Battle) {
    arena_with_player_size(anchors, obstacles, player, [0.44, 1.8])
}

fn arena_with_player_size(
    anchors: &[(&str, V)],
    obstacles: Vec<scene::DrawObject>,
    player: V,
    player_size: [f32; 2],
) -> (scene::Scene, Battle) {
    let mut scene = scene::Scene::default();
    scene
        .objects
        .push(box_object("floor", [0., -0.5, 0.], [20., 1., 20.]));
    scene.objects.extend(obstacles);
    for &(id, at) in anchors {
        scene.objects.push(box_object(id, at, [0.3; 3]));
    }
    let ids = anchors.iter().map(|(id, _)| (*id).to_owned()).collect();
    let battle = Battle::open(
        &mut scene,
        &ids,
        player,
        player_size,
        sentinel::Outfit::default(),
    )
    .expect("合成场地与出生点应有效");
    (scene, battle)
}

#[test]
fn range_floor_uses_top_surface_instead_of_thickness() {
    for thickness in [0.1, 0.4, 1.0] {
        let slab = box_object("base", [0., -0.5 * thickness, 0.], [20., thickness, 20.]);
        assert!(is_floor(&bounds(&slab).unwrap()));
    }
    let ledge = box_object("ledge", [0., 1.5, 0.], [8., 0.1, 1.]);
    assert!(!is_floor(&bounds(&ledge).unwrap()));
}

fn chest_at(battle: &Battle, index: usize) -> V {
    math::add(battle.bots[index].at, [0., 1.20, 0.])
}

fn picked(scene: &scene::Scene, eye: V, point: V, expected: &str) {
    let ray = Ray::between(eye, point).expect("射线两端应不同");
    match pick::pick(scene, &ray) {
        pick::PickOutcome::Hit(hit) => assert_eq!(hit.object_id, expected),
        other => panic!("预期拾取 {expected}，实际为 {other:?}"),
    }
}

#[test]
fn visible_sentinel_really_damages_stationary_player() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut battle) = arena(&[("bot", [0., 0., 6.])], vec![], eye);
    picked(&scene, eye, chest_at(&battle, 0), "bot");
    let mut shots = 0u32;
    for tick in 1..=2400 {
        shots += u32::from(battle.step(&mut scene, eye, tick));
        if shots > 0 {
            break;
        }
    }
    assert!(shots > 0, "可见哨兵在有限帧内应实际开火");
    assert_eq!(battle.hp, 93);
}

#[test]
fn cover_blocks_fire_while_ray_is_occluded() {
    let eye = [0., 1.6, 0.];
    let cover = box_object("cover", [0., 1.25, 3.], [4., 2.5, 0.4]);
    let (mut scene, mut battle) = arena(&[("bot", [0., 0., 6.])], vec![cover], eye);
    let fixed = battle.bots[0].at;
    // 固定哨兵站位并重新投影每帧姿态，避免绕开掩体后误判为隔墙射击。
    for tick in 1..=1200 {
        battle.bots[0].at = fixed;
        battle.animate(&mut scene, eye, tick);
        picked(&scene, eye, chest_at(&battle, 0), "cover");
        assert_eq!(battle.step(&mut scene, eye, tick), 0, "tick={tick}");
        assert_eq!(battle.hp, 100);
    }
}

#[test]
fn moved_sentinel_pose_can_be_picked_and_fire() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut battle) = arena(&[("bot", [0., 0., 6.])], vec![], eye);
    let initial = battle.bots[0].at;
    let mut moved = false;
    let mut fired_after_moving = false;
    for tick in 1..=2400 {
        let shots = battle.step(&mut scene, eye, tick);
        if math::length(math::sub(battle.bots[0].at, initial)) > 0.15 {
            moved = true;
            // 槽首是胸部，世界坐标必须跟随真实当前位置。
            let chest = scene.objects[battle.bots[0].slot]
                .world
                .transform_point([0.; 3]);
            assert!(math::length(math::sub(chest, chest_at(&battle, 0))) < 0.001);
            picked(&scene, eye, chest_at(&battle, 0), "bot");
            if shots > 0 {
                fired_after_moving = true;
                break;
            }
        }
    }
    assert!(moved && fired_after_moving);
    assert!(battle.hp < 100);
}

#[test]
fn defeated_sentinel_stops_firing_and_cannot_be_picked() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut battle) = arena(&[("bot", [0., 0., 6.])], vec![], eye);
    assert!(battle.damage("bot", 100, 1));
    assert_eq!(battle.health("bot"), Some(0));
    for tick in 2..=1200 {
        assert_eq!(battle.step(&mut scene, eye, tick), 0);
        assert_eq!(battle.hp, 100);
    }
    assert!(
        scene
            .objects
            .iter()
            .filter(|o| o.id == "bot")
            .all(|o| !o.pickable)
    );
    assert!(!battle.damage("bot", 1, 1201));
}

#[test]
fn sideways_and_pursuit_movement_respect_wall_collision() {
    let eye = [-1.5, 1.6, 0.];
    let wall = box_object("wall", [0., 1., 5.], [0.3, 2., 4.]);
    let (mut scene, mut battle) = arena(&[("bot", [-1.5, 0., 5.])], vec![wall], eye);
    let original = battle.bots[0].at;
    let goal = battle.arena.nearest(eye).unwrap();
    for tick in 1..=600 {
        let motion = if tick <= 300 {
            Motion::Left
        } else {
            Motion::Advance
        };
        battle.move_agent(0, eye, goal, motion, tick);
        battle.animate(&mut scene, eye, tick);
        let p = battle.bots[0].at;
        // 允许绕过墙体两端，禁止角色中心进入实际墙体内部。
        assert!(
            !(p[0].abs() < 0.15 && p[2] > 3.0 && p[2] < 7.0),
            "tick={tick} at={p:?}"
        );
    }
    assert!(math::length(math::sub(battle.bots[0].at, original)) > 0.1);
}

#[test]
fn two_living_sentinels_do_not_overlap_during_movement() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut battle) = arena(
        &[("left", [-1., 0., 6.]), ("right", [1., 0., 6.])],
        vec![],
        eye,
    );
    let initial = [battle.bots[0].at, battle.bots[1].at];
    for tick in 1..=1500 {
        battle.step(&mut scene, eye, tick);
        let separation = math::length(math::sub(battle.bots[0].at, battle.bots[1].at));
        assert!(
            separation >= 0.94 - 0.0001,
            "tick={tick} separation={separation}"
        );
    }
    assert!(
        battle
            .bots
            .iter()
            .zip(initial)
            .any(|(bot, start)| math::length(math::sub(bot.at, start)) > 0.1)
    );
}

#[test]
fn expanded_obstacle_rejects_near_edge_and_allows_parallel_motion() {
    let eye = [3., 1.6, -4.];
    let wall = box_object("thin-wall", [0., 1., 0.], [0.5, 2., 2.]);
    let (_scene, battle) = arena(&[("bot", [4., 0., 4.])], vec![wall], eye);
    let start = [0.75, 0., 0.];
    // 网格中心仍可通行，但候选点落在障碍右缘加 0.46 米的扩张范围内。
    assert!(!battle.free(start, [0.5, 0., 0.], 0));
    // 范围外沿墙平行移动不能被误判为碰撞。
    assert!(battle.free(start, [0.75, 0., 0.1], 0));
}

#[test]
fn player_motion_respects_living_sentinel_and_releases_when_down() {
    let eye = [3., 1.6, -4.];
    let (_scene, mut battle) = arena(&[("bot", [0., 0., 0.])], vec![], eye);
    let bot = battle.bots[0].at;
    let player = [bot[0] + 1.1, 0., bot[2]];
    let step = 0.4;
    let toward = [-1., 0.];
    let adjusted = battle.player_motion(player, toward, step);
    let next = [
        player[0] + adjusted[0] * step,
        player[2] + adjusted[1] * step,
    ];
    let distance = (next[0] - bot[0]).hypot(next[1] - bot[2]);
    // 按实际返回的水平输入换算位置，验证本步不能侵入保护圆。
    assert!(
        distance >= 0.9 - 0.0001,
        "adjusted={adjusted:?} distance={distance}"
    );
    assert_eq!(battle.player_motion(player, [1., 0.], step), [1., 0.]);
    assert!(battle.damage("bot", 100, 1));
    assert_eq!(battle.player_motion(player, toward, step), toward);
}

#[test]
fn larger_player_collision_uses_radius_and_vertical_overlap() {
    let eye = [4., 1.6, -4.];
    let (_scene, battle) =
        arena_with_player_size(&[("bot", [0., 0., 0.])], vec![], eye, [0.72, 2.0]);
    let bot = battle.bots[0].at;
    let toward = [-1., 0.];
    let away = [1., 0.];
    let step = 0.4;
    // 角色脚底与哨兵竖直区间有交集时，使用两个实际半径之和裁剪。
    for foot_y in [0.0, 1.94, -1.99] {
        let player = [bot[0] + 1.4, foot_y, bot[2]];
        let adjusted = battle.player_motion(player, toward, step);
        let next_x = player[0] + adjusted[0] * step;
        let next_z = player[2] + adjusted[1] * step;
        let separation = (next_x - bot[0]).hypot(next_z - bot[2]);
        assert!(
            separation >= 0.72 + 0.46 - 0.0001,
            "脚底高度={foot_y} 间距={separation}"
        );
        assert!(
            adjusted[0] > -1.0 && adjusted[0] < 0.0,
            "脚底高度={foot_y} 输入={adjusted:?}"
        );
        assert_eq!(battle.player_motion(player, away, step), away);
    }
    // 完全高于或低于哨兵时，水平投影重叠不应阻止通过。
    for foot_y in [1.96, -2.01] {
        let player = [bot[0] + 1.4, foot_y, bot[2]];
        assert_eq!(
            battle.player_motion(player, toward, step),
            toward,
            "脚底高度={foot_y}"
        );
        assert_eq!(battle.player_motion(player, away, step), away);
    }
}

// 同一真实寻路、火线遮挡与固定步入口。测试几何只存在于内存，不写工程或生成关卡。
fn operation() -> (scene::Scene, Battle) {
    let (mut scene, mut b) = arena(
        &[("one", [-4., 1., -5.]), ("two", [4., 1., -6.])],
        vec![box_object("screen", [0., 1.5, 4.], [16., 3., 0.5])],
        [0., 0., 7.],
    );
    b.configure(&mut scene,&serde_json::json!({"sites":[[-4,0],[4,0]],"roundsToWin":2,"plan":"split","fuseSeconds":20}),Default::default()).unwrap();
    (scene, b)
}
#[test]
fn attackers_plant_and_deadline_is_terminal_once() {
    let (mut scene, mut b) = operation();
    for t in 1..=450 {
        b.step(&mut scene, [0., 1.6, 7.], t);
    }
    assert_eq!(b.hp, 100);
    let end = b.mission.as_ref().unwrap().deadline.expect("未安放");
    for t in 451..=end + 2 {
        b.step(&mut scene, [0., 1.6, 7.], t);
    }
    let m = b.mission.unwrap();
    assert_eq!(m.outcome, Some(mission::ResultKind::Detonated));
    assert_eq!(m.score.them, 1);
}
#[test]
fn all_down_after_plant_still_requires_continuous_disarm() {
    let (mut scene, mut b) = operation();
    for t in 1..=430 {
        b.step(&mut scene, [0., 1.6, 7.], t);
    }
    for bot in &mut b.bots {
        bot.hp = 0;
    }
    let at = [-4., 1.6, 0.];
    b.mission.as_mut().unwrap().holding = true;
    for t in 431..=500 {
        b.step(&mut scene, at, t);
    }
    assert_eq!(b.mission.as_ref().unwrap().progress, 70);
    b.step(&mut scene, [0., 1.6, 7.], 501);
    assert_eq!(b.mission.as_ref().unwrap().progress, 0);
    for t in 502..712 {
        b.step(&mut scene, at, t);
    }
    let m = b.mission.unwrap();
    assert_eq!(m.outcome, Some(mission::ResultKind::Defused));
    assert_eq!(m.score.us, 1);
}
#[test]
fn dropped_objective_is_retrieved_before_planting() {
    let (mut scene, mut b) = operation();
    b.bots[0].hp = 0;
    for t in 1..=800 {
        b.step(&mut scene, [0., 1.6, 7.], t);
    }
    assert!(b.mission.unwrap().deadline.is_some());
}

// 三维开阔场：实际固定步由侦测、警戒到呼叫，至少一名队友侧移。
#[test]
fn nearby_squad_flanks_and_decoy_is_rate_limited() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut b) = arena(
        &[("one", [-2., 0., 7.]), ("two", [2., 0., 7.])],
        vec![],
        eye,
    );
    let origin = b.bots[1].at;
    for t in 1..=44 {
        b.step(&mut scene, eye, t);
    }
    assert_eq!(b.cue("two", 1), Some("包抄"));
    for t in 45..=100 {
        b.step(&mut scene, eye, t);
    }
    assert!(math::length(math::sub(b.bots[1].at, origin)) > 0.3);
    b.noisy_action(eye, [0., 0., 1.], 101, true, false);
    let first = b.decoy;
    assert!(first.is_some());
    b.noisy_action(eye, [1., 0., 0.], 102, true, false);
    assert_eq!(b.decoy, first);
    assert!(!b.ready_to_throw(370) && b.ready_to_throw(371));
}

// 枪声跟随实际发射，不把余晖误当新子弹。不同弹种按飞行阶段保存的枪种扣血。
#[test]
fn squad_damage_and_sound_are_bound_to_fired_round() {
    let eye = [0., 1.6, 0.];
    let (_, mut b) = arena(&[("a", [-3., 0., 7.]), ("b", [3., 0., 7.])], vec![], eye);
    assert!(b.squad.is_none());
    assert_eq!(incoming_damage(Gun::Pulse), 7);
    assert_eq!(incoming_damage(Gun::Mp5), 6);
    assert_eq!(incoming_damage(Gun::Ak47), 11);
    assert_eq!(incoming_damage(Gun::Rail), 18);
    b.equipment[1].gun = Gun::Ak47;
    b.bots[1].flash = 38;
    assert_eq!(b.fired_this_tick(30).next().unwrap().1, Gun::Ak47);
    assert_eq!(b.fired_this_tick(31).count(), 0);
    b.bots[1].hp = 0;
    assert_eq!(b.fired_this_tick(30).count(), 0);
}

#[test]
fn squad_cannot_track_through_cover_even_when_hurt() {
    let initial = [0., 1.6, 3.8];
    let wall = box_object("wall", [0., 1.5, 2.], [15., 3., 0.4]);
    let (mut scene, mut b) = arena(&[("one", [0., 0., 6.])], vec![wall], initial);
    b.enable_squad(true);
    b.step(&mut scene, initial, 1);
    assert_eq!(b.bots[0].sense.gaze(), initial);
    b.bots[0].hurt = 18;
    b.equipment[0].grenade = true;
    b.next_throw = 1;
    for tick in 2..=60 {
        let hidden = [if tick % 2 == 0 { -3. } else { 3. }, 1.6, -1.];
        b.step(&mut scene, hidden, tick);
        assert_eq!(b.bots[0].sense.gaze(), initial);
        assert_eq!(b.fired_this_tick(tick).count(), 0);
        assert!(b.take_throw().is_none());
    }
}

#[test]
fn squad_rear_blind_spot_and_sound_are_distinct_from_sight() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut b) = arena(&[("one", [0., 0., 6.])], vec![], eye);
    b.enable_squad(true);
    b.bots[0]
        .sense
        .direct(0, [0., 1.4, 9.], false, false, false);
    b.step(&mut scene, eye, 1);
    assert!(!b.squad.as_ref().unwrap().visible(0));
    let sound = [2., 1.6, 5.];
    b.shot = Some(sound);
    b.bots[0]
        .sense
        .direct(1, [0., 1.4, 9.], false, false, false);
    b.step(&mut scene, eye, 2);
    assert_eq!(b.cue("one", 1), Some("查探"));
    assert_ne!(b.bots[0].sense.gaze(), eye);
    assert_eq!(b.fired_this_tick(2).count(), 0);
}

#[test]
fn squad_one_grenade_per_carrier_and_no_throw_without_inventory() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut b) = arena(&[("one", [0., 0., 8.])], vec![], eye);
    b.enable_squad(true);
    b.equipment[0].grenade = true;
    let mut thrown = 0;
    let mut shots = 0;
    for tick in 1..=740 {
        b.step(&mut scene, eye, tick);
        shots += b.fired_this_tick(tick).count();
        if let Some((origin, target)) = b.take_throw() {
            assert!(tick >= 210);
            assert!((origin[1] - 1.63).abs() < 0.001);
            assert_eq!(target, eye);
            assert!(b.take_throw().is_none());
            thrown += 1;
        }
    }
    assert!(shots > 0);
    assert_eq!(thrown, 1);
}

#[test]
fn blast_respects_cover_and_can_hurt_the_thrower_and_the_player() {
    let eye = [0., 1.6, -1.];
    let wall = box_object("wall", [0., 1.5, 0.], [10., 3., 0.4]);
    let (scene, mut b) = arena(
        &[("one", [0., 0., 1.]), ("far", [7., 0., 1.])],
        vec![wall],
        eye,
    );
    let bounds = pick::BoundsCache::new(&scene);
    b.blast([0., 1.1, 1.], 18, &scene, &bounds, eye);
    assert_eq!(b.hp, 100);
    assert_eq!(b.health("one"), Some(0));
    assert_eq!(b.health("far"), Some(100));
    b.blast([3., 1.1, -1.], 19, &scene, &bounds, eye);
    assert!(b.hp > 0 && b.hp < 100);
    assert_eq!(b.damage_until, 37);
    b.blast([0., 1.1, -1.], 20, &scene, &bounds, eye);
    assert_eq!(b.hp, 0);
}

#[test]
fn squad_continuous_noise_does_not_restart_the_reaction_timer() {
    let eye = [0., 1.6, -3.];
    let wall = box_object("wall", [0., 1.5, 0.], [12., 3., 0.4]);
    let (mut scene, mut b) = arena(&[("one", [0., 0., 6.])], vec![wall], eye);
    b.enable_squad(true);
    let origin = b.bots[0].at;
    for t in 1..=60 {
        if t % 5 == 1 {
            b.shot = Some(eye);
        }
        b.step(&mut scene, eye, t);
        if t == 5 {
            assert_eq!(b.cue("one", 1), Some("查探"));
        }
        assert_eq!(b.fired_this_tick(t).count(), 0);
    }
    assert!(math::length(math::sub(origin, b.bots[0].at)) > 0.2);
    assert_eq!(b.cue("one", 1), Some("搜索"));
}

#[test]
fn squad_covering_role_rotates_and_replaces_downed_members() {
    let eye = [0., 1.6, 0.];
    let (scene, mut b) = arena(&[("a", [-3., 0., 6.]), ("b", [3., 0., 6.])], vec![], eye);
    let bounds = pick::BoundsCache::new(&scene);
    b.enable_squad(true);
    let squad = b.squad.as_mut().unwrap();
    for t in 1..=148 {
        squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, t, None);
        assert!(squad.visible(0) && squad.visible(1));
        assert_eq!(squad.support(), Some(if t < 148 { 0 } else { 1 }));
    }
    b.bots[1].hp = 0;
    squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, 149, None);
    assert_eq!(squad.support(), Some(0));
}

#[test]
fn squad_eyes_and_muzzle_use_separate_segments_and_reacquire_after_obstruction() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut b) = arena(&[("a", [0., 0., 6.]), ("b", [4., 0., 6.])], vec![], eye);
    b.enable_squad(true);
    let squad = b.squad.as_mut().unwrap();
    // 冻结射手位置，只改变真实场景的遮挡物。玩家背后的墙不能阻挡有限视线。
    scene
        .objects
        .push(box_object("behind", [0., 1.4, -1.], [2., 3., 0.2]));
    let bounds = pick::BoundsCache::new(&scene);
    for tick in 1..78 {
        squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, tick, None);
        assert_eq!(squad.support(), Some(0));
        let (_, _, aim, fire, _) = squad.decide(0, &mut b.bots[0], &b.arena, Gun::Mp5, tick);
        assert!(!fire);
        if tick == 77 {
            assert!(aim);
        }
    }
    // 低墙只挡枪口，原掩护手仍能向队友报告位置，但不得继续累计开火锁定。
    scene
        .objects
        .push(box_object("parapet", [0., 0.75, 3.], [1.8, 1.5, 0.25]));
    let bounds = pick::BoundsCache::new(&scene);
    squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, 78, None);
    assert!(squad.visible(0));
    assert_eq!(squad.support(), Some(1));
    let (_, _, aim, fire, _) = squad.decide(0, &mut b.bots[0], &b.arena, Gun::Mp5, 78);
    assert!(!aim && !fire);
    scene.objects.pop();
    b.bots[1].hp = 0;
    let bounds = pick::BoundsCache::new(&scene);
    for tick in 79..=97 {
        squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, tick, None);
        let (_, _, _, fire, _) = squad.decide(0, &mut b.bots[0], &b.arena, Gun::Mp5, tick);
        assert_eq!(fire, tick == 97);
    }
    // 横梁只挡眼睛，胸口仍然露出。不能再从玩家挑中敌人身体就推断敌人看见玩家。
    scene
        .objects
        .push(box_object("beam", [0., 1.64, 3.], [1.8, 0.18, 0.25]));
    let bounds = pick::BoundsCache::new(&scene);
    squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, 98, None);
    assert!(!squad.visible(0));
    assert_eq!(squad.support(), None);
}

#[test]
fn squad_radio_overrides_decoy_and_one_healthy_scout_investigates_after_loss() {
    let eye = [0., 1.6, 0.];
    let screen = box_object("screen", [1.6, 1.5, 3.], [1.8, 3., 0.25]);
    let (mut scene, mut b) = arena(
        &[("a", [-3., 0., 6.]), ("b", [3., 0., 6.])],
        vec![screen],
        eye,
    );
    b.enable_squad(true);
    let squad = b.squad.as_mut().unwrap();
    let bounds = pick::BoundsCache::new(&scene);
    for tick in 1..=12 {
        squad.observe(
            &b.arena,
            &b.bots,
            &scene,
            &bounds,
            eye,
            tick,
            Some(([7., 1.4, 0.], true)),
        );
        assert!(squad.visible(0) && !squad.visible(1));
        let (_, _, _, fire, _) = squad.decide(1, &mut b.bots[1], &b.arena, Gun::Pulse, tick);
        assert!(!fire);
        assert_eq!(b.bots[1].sense.gaze() == eye, tick == 12);
    }
    scene
        .objects
        .push(box_object("shutter", [0., 1.5, 1.5], [12., 3., 0.3]));
    let bounds = pick::BoundsCache::new(&scene);
    let hidden = [-4., 1.6, -1.];
    let mark = b.arena.nearest(eye).unwrap();
    for tick in 13..=80 {
        if tick == 80 {
            b.bots[0].hurt = 90;
        }
        squad.observe(&b.arena, &b.bots, &scene, &bounds, hidden, tick, None);
        for i in 0..2 {
            assert!(!squad.visible(i));
            let (goal, _, _, fire, _) = squad.decide(i, &mut b.bots[i], &b.arena, Gun::Pulse, tick);
            assert!(!fire);
            assert_ne!(b.bots[i].sense.gaze(), hidden);
            if tick >= 79 {
                assert_eq!(goal == mark, i == usize::from(tick == 80));
            }
        }
    }
}

#[test]
fn squad_protects_nearby_ally_before_spending_grenade() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut b) = arena(&[("a", [0., 0., 8.]), ("b", [3., 0., 2.])], vec![], eye);
    b.enable_squad(true);
    b.equipment[0].grenade = true;
    b.equipment[0].spotted = 54;
    b.next_throw = 1;
    b.step(&mut scene, eye, 1);
    assert!(b.squad.as_ref().unwrap().visible(0));
    assert!(b.equipment[0].grenade && b.bots[0].locomotion.toss.is_none());
    assert_eq!(b.next_throw, 1);
    assert_eq!(b.equipment[0].spotted, 0);
    b.bots[1].hp = 0;
    b.equipment[0].spotted = 54;
    b.step(&mut scene, eye, 2);
    assert!(!b.equipment[0].grenade);
    assert_eq!(b.bots[0].locomotion.toss, Some((2, eye)));
}

#[test]
fn squad_message_does_not_turn_the_receiver_instantly_and_cover_passes_after_fire() {
    let eye = [0., 1.6, 0.];
    let (scene, mut b) = arena(&[("a", [-3., 0., 6.]), ("b", [3., 0., 6.])], vec![], eye);
    b.enable_squad(true);
    b.bots[1].locomotion.heading = Some(0.);
    let squad = b.squad.as_mut().unwrap();
    let bounds = pick::BoundsCache::new(&scene);
    for tick in 1..=79 {
        squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, tick, None);
        let (_, _, _, fire, _) = squad.decide(0, &mut b.bots[0], &b.arena, Gun::Pulse, tick);
        assert_eq!(fire, tick == 78);
        assert_eq!(squad.support(), Some(usize::from(tick == 79)));
        let second = &mut b.bots[1];
        squad.decide(1, second, &b.arena, Gun::Pulse, tick);
        if tick >= 12 {
            assert_eq!(second.sense.gaze(), eye);
            if tick < 16 {
                assert!(!squad.visible(1));
            }
            second
                .locomotion
                .blend([0.; 3], false, math::sub(second.sense.gaze(), second.at));
        }
    }
    assert!(squad.visible(1));
}

#[test]
fn squad_repeated_fixed_steps_have_identical_positions_fire_and_handoffs() {
    let play = || {
        let eye = [0., 1.6, -2.];
        let (mut scene, mut b) = arena(
            &[
                ("a", [-4., 0., 6.]),
                ("b", [4., 0., 6.]),
                ("c", [0., 0., 7.]),
            ],
            vec![box_object("wall", [0., 1.5, 2.], [2., 3., 0.4])],
            eye,
        );
        b.enable_squad(true);
        b.equipment[0].gun = Gun::Mp5;
        b.equipment[1].gun = Gun::Ak47;
        let mut trace = vec![];
        for tick in 1..=160 {
            if tick == 8 {
                b.shot = Some(eye);
            }
            if tick == 95 {
                b.bots[0].hurt = tick + 18;
            }
            b.step(&mut scene, eye, tick);
            let squad = b.squad.as_ref().unwrap();
            for (i, bot) in b.bots.iter().enumerate() {
                let fired = bot.flash == tick + 8;
                assert!(!fired || squad.visible(i));
                trace.push((
                    bot.at.map(f32::to_bits),
                    bot.goal,
                    bot.aiming,
                    fired,
                    squad.support(),
                    b.hp,
                ));
            }
        }
        trace
    };
    let first = play();
    assert!(first.iter().any(|frame| frame.3));
    assert_eq!(first, play());
}

#[test]
fn gait_uses_world_displacement_and_turns_across_the_wrap() {
    let mut a = Locomotion::default();
    a.blend([0.04, 0., 0.], true, [0.01, 0., -1.]);
    assert_eq!(a.travel, [1., 0., 0.]);
    let first = a.heading.unwrap();
    a.blend([0.; 3], true, [-0.01, 0., -1.]);
    assert!(a.heading.unwrap() > first && a.heading.unwrap() - first < 0.04);
    assert!(a.aim > 0. && a.aim < 1.);
    a.toss = Some((18, [0.; 3]));
    assert_eq!(a.phase(18 + Locomotion::RELEASE), 0.5);
    assert_eq!(a.phase(18), 0.);
}

// 真正从战斗层推进到离手帧，检查出手前受击、出手后移动目标以及枪与雷的互斥。
#[test]
fn human_throw_releases_once_from_the_palm_and_can_be_interrupted() {
    let seen = [0., 1.6, 0.];
    let player = [1., 1.6, 0.];
    let outfit = sentinel::Outfit::read(&serde_json::json!({"outfit":"human_urban"}));
    for interrupt in [false, true] {
        let mut scene = scene::Scene::default();
        scene
            .objects
            .push(box_object("base", [0., -0.5, 0.], [20., 1., 20.]));
        scene
            .objects
            .push(box_object("guard", [0., 0., 8.], [0.3; 3]));
        let mut b = Battle::open(
            &mut scene,
            &["guard".to_owned()].into_iter().collect(),
            seen,
            [0.44, 1.8],
            outfit,
        )
        .unwrap();
        b.enable_squad(true);
        b.bots[0].locomotion.toss = Some((0, seen));
        b.bots[0].disarm_until = 43;
        let slot = b.bots[0].slot;
        let mut released = 0;
        for tick in 1..=42 {
            if interrupt && tick == 20 {
                b.strike("guard", slot, Gun::Mp5, tick).unwrap();
            }
            b.step(&mut scene, player, tick);
            assert_eq!(b.fired_this_tick(tick).count(), 0);
            assert_eq!(
                b.held_grenade(&scene, tick).is_some(),
                (3..21).contains(&tick) && !(interrupt && tick >= 20)
            );
            if let Some((point, target)) = b.take_throw() {
                assert_eq!(tick, 21);
                assert_eq!(target, seen);
                let palm = sentinel::throw_palm(&scene, slot, outfit).unwrap();
                assert!(math::length(math::sub(point, palm)) < 0.001);
                released += 1;
            }
        }
        assert_eq!(released, usize::from(!interrupt));
    }
}

#[test]
fn armed_grenade_breaks_squad_aim_without_seeing_through_walls() {
    let eye = [0.,1.6,-3.];
    for blocked in [true,false] {
        let mut obstacles = vec![];
        if blocked {
            let mut wall = box_object("barrier", [0.,1.5,3.], [12.,3.,0.35]);
            wall.kind = "range-cover".into();
            obstacles.push(wall);
        }
        let (mut scene, mut b) = arena(&[("one",[0.,0.,4.5]),("two",[1.1,0.,4.5])],obstacles,eye);
        let mut frags = Frags::setup(&scene,true).unwrap();
        // 本步出手的投掷物未到危险阶段。用同一实例核对临爆与遮挡分支。
        assert!(frags.player([0.,1.2,2.], [0.,0.,1.], 1));
        let due = 1 + super::super::frags::FUSE;
        assert!(b.escapes(eye,due-4,&frags).is_empty());
        b.enable_squad(true);
        assert!(b.escapes(eye,1,&frags).iter().all(Option::is_none));
        let moves = b.escapes(eye,due-4,&frags);
        if blocked {
            assert!(moves.iter().all(Option::is_none));
        } else {
            let bounds = pick::BoundsCache::new(&scene);
            let mut impacts = impacts::Impacts::default();
            for tick in due-4..due {
                b.step_with_bounds(&mut scene,eye,tick,&bounds,&mut impacts,&frags).unwrap();
                assert!(b.bots.iter().all(|bot| !bot.aiming && bot.at[2] > 4.5));
                assert_eq!(b.fired_this_tick(tick).count(),0);
                assert!(math::length(math::sub(b.bots[0].at,b.bots[1].at)) >= 0.94);
            }
            assert!(b.escapes(eye,due+1,&frags).iter().all(Option::is_none));
        }
    }
}

#[test]
fn live_bounce_runs_the_fuse_then_releases_the_escort_from_evasion() {
    let eye = [0.,1.6,-4.];
    let (mut scene, mut b) = arena(&[("one",[0.,0.,2.])],vec![],eye);
    b.enable_squad(true);
    let bounds = pick::BoundsCache::new(&scene);
    let mut effects = impacts::Impacts::default();
    let mut audio = super::super::gun_audio::GunAudio::default();
    let mut frags = Frags::setup(&scene,true).unwrap();
    // 垂直投掷让手雷在地面真实反弹，直到同一引信到期。避险中不能向玩家发射。
    assert!(frags.player([0.,1.5,1.5], [0.,-1.,0.], 0));
    let mut moved = 0.;
    let mut detonations = 0;
    for t in 1..=super::super::frags::FUSE {
        let before = b.bots[0].at;
        let dodging = b.escapes(eye,t,&frags).first().is_some_and(Option::is_some);
        b.step_with_bounds(&mut scene,eye,t,&bounds,&mut effects,&frags).unwrap();
        if dodging {
            moved += math::length(math::sub(b.bots[0].at,before));
            assert_eq!(b.fired_this_tick(t).count(),0);
        }
        for center in frags.advance(t,eye,[0.,0.,1.],&mut audio) {
            b.blast(center,t,&scene,&bounds,eye);
            detonations += 1;
        }
    }
    assert_eq!(detonations,1);
    assert!(moved > 1., "避险距离 {moved}");
    assert!(b.escapes(eye,200,&frags).is_empty());
}

#[test]
fn mixed_squad_hands_off_support_and_spaces_visible_shots() {
    let eye = [0., 1.6, 0.];
    let (mut scene, mut b) = arena(&[("a", [-3., 0., 8.]), ("b", [3., 0., 8.])], vec![], eye);
    b.enable_squad(true);
    b.equip_squad(&mut scene, &[Gun::Mp5, Gun::Ak47], false);
    assert!(b.policy == evasion::Policy::MixedV3);
    let bounds = pick::BoundsCache::new(&scene);
    let squad = b.squad.as_mut().unwrap();
    let mut shots = Vec::new();
    for tick in 1..=405 {
        squad.observe(&b.arena, &b.bots, &scene, &bounds, eye, tick, None);
        if tick == 1 { assert_eq!(squad.support(), Some(1)); }
        if tick == 2 { assert_eq!(squad.support(), Some(0)); }
        for (idx, bot) in b.bots.iter_mut().enumerate() {
            let (_, _, _, fired, _) = squad.decide(idx, bot, &b.arena, b.equipment[idx].gun, tick);
            if fired {
                assert!(squad.visible(idx) && bot.hp > 0);
                shots.push((tick, idx));
            }
        }
        if tick == 1 { b.bots[1].disarm_until = 20; }
    }
    assert!(shots.iter().any(|v| v.1 == 0) && shots.iter().any(|v| v.1 == 1), "{shots:?}");
    assert!(shots.windows(2).all(|p| p[1].0 - p[0].0 >= 12), "{shots:?}");
    b.equip_squad(&mut scene, &[Gun::Pulse], false);
    assert!(b.policy == evasion::Policy::SquadV2);
}

#[test]
fn mixed_search_surrounds_report_and_reassigns_without_using_hidden_player() {
    let eye = [0., 1.6, -5.];
    let wall = box_object("wall", [0., 1.5, -2.], [16., 3., 0.4]);
    let (mut scene, mut b) = arena(&[
        ("first", [0., 0., 7.]), ("west", [-4., 0., 6.]), ("east", [4., 0., 6.])
    ], vec![wall], eye);
    b.enable_squad(true);
    b.equip_squad(&mut scene, &[Gun::Mp5, Gun::Rail, Gun::Ak47], false);
    let cache = pick::BoundsCache::new(&scene);
    let squad = b.squad.as_mut().unwrap();
    squad.observe(&b.arena, &b.bots, &scene, &cache, eye, 1, Some(([0., 1.4, 1.5], true)));
    assert!(squad.sector(0).is_none());
    squad.observe(&b.arena, &b.bots, &scene, &cache, eye, 20, None);
    let assigned = [0, 1, 2].map(|i| squad.sector(i).unwrap());
    assert_eq!(assigned[0].1, 0);
    let cells = assigned.map(|s| s.2.unwrap());
    assert!(cells[1].0 < cells[0].0 && cells[2].0 > cells[0].0 ||
        cells[2].0 < cells[0].0 && cells[1].0 > cells[0].0);
    squad.observe(&b.arena, &b.bots, &scene, &cache, [2., 1.6, -5.], 21, None);
    for i in 0..3 {
        assert_eq!(squad.sector(i), Some(assigned[i]));
        assert!(!squad.visible(i));
        let (_, _, _, fire, _) = squad.decide(i, &mut b.bots[i], &b.arena, b.equipment[i].gun, 21);
        assert!(!fire);
    }
    b.bots[0].hp = 0;
    squad.observe(&b.arena, &b.bots, &scene, &cache, eye, 22, None);
    assert!(squad.sector(0).is_none());
    assert_eq!(squad.sector(1).unwrap().0, 2);
    squad.observe(&b.arena, &b.bots, &scene, &cache, eye, 362, None);
    assert!((0..3).all(|i| squad.sector(i).is_none()));
}

#[test]
fn pose_velocity_settles_and_stays_bounded_when_input_changes() {
    let mut rate = 0.;
    let mut value = 0.;
    for target in [1., 0., 1., 0.35, 0.] {
        for _ in 0..90 {
            let next = Locomotion::approach(value, &mut rate, target);
            assert!((0.0..=1.).contains(&next) && (next - value).abs() <= 0.18);
            value = next;
        }
        assert_eq!(value, target);
        assert_eq!(rate, 0.);
    }
}
