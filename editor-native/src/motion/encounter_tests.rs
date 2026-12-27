//! 配方投影使用合成内存地图，但战斗、碰撞和成长均经过真实运行接口。
use super::{adventure_id, encounter, projection::build_adventure, recipe::Recipe, *};
use crate::motion::Drive;

fn recipe(count: usize, maximum: bool) -> Recipe {
    Recipe {
        title: "冒险".into(),
        regions: (0..count).map(|i| format!("区域{}", i + 1)).collect(),
        hp: if maximum { 300 } else { 80 },
        enemy_hp: if maximum { 90 } else { 12 },
        damage: if maximum { 48 } else { 8 },
        poison: if maximum { 6 } else { 1 },
        stacks: if maximum { 3 } else { 1 },
        speed: if maximum { 18_000 } else { 6_000 },
        cooldown: if maximum { 100 } else { 20 },
        aggro: if maximum { 7_000 } else { 2_500 },
        enemy_damage: if maximum { 14 } else { 2 },
        xp: if maximum { 50 } else { 8 },
        level_xp: if maximum { 50 } else { 1 },
        bonus: if maximum { 10 } else { 1 },
        unlock: if maximum { 3 } else { 2 },
    }
}

fn zone(index: usize) -> String {
    adventure_id(20 + index as u8).to_string()
}

fn advance<'a>(game: &'a mut CombatSession, commands: &[CombatCommand]) -> &'a CombatFrame {
    game.step(game.token(), commands).expect("真实固定步应成功")
}

#[test]
fn every_region_starts_at_both_recipe_limits() {
    for count in 2..=4 {
        for maximum in [false, true] {
            let r = recipe(count, maximum);
            r.validate().unwrap();
            let map = build_adventure("synthetic-recipe-test".into(), count).unwrap();
            for index in 0..count {
                let game = encounter::build(&map, &zone(index), &r, index).unwrap();
                let frame = game.frame();
                let player = adventure_id(1);
                let enemy = adventure_id(2 + index as u8);
                assert_eq!(frame.fighters.len(), 2);
                assert_eq!(frame.fighters[&player].hp, r.hp);
                assert_eq!(frame.fighters[&enemy].hp, r.enemy_hp);
                assert_eq!(frame.movement.members[&player].position, [2500., 4500.]);
                assert_eq!(frame.movement.members[&enemy].position, [6500., 4500.]);
                assert_eq!(frame.adventure.points[&player], 1);
                assert!(frame.adventure.learned[&player].is_empty());
            }
        }
    }
}

#[test]
fn generated_map_collision_and_sight_use_the_same_obstacle_tiles() {
    let map = build_adventure("synthetic-collision-test".into(), 2).unwrap();
    let opened = map.initial_gates().unwrap();
    let actor = adventure_id(10).to_string();
    let zone = zone(0);
    // 在 (5,3) 阻挡格左侧前进，控制器必须实际停在角色半径之外。
    let projection = map.at_foot(&actor, &zone, [4500., 3500.], &opened).unwrap();
    let mut controller = projection.controller().unwrap();
    let mut end = [4500., 3500.];
    let mut collided = false;
    for _ in 0..120 {
        let result = controller.step(Drive::Manual([1., 0.])).unwrap();
        end = result.end;
        collided |= result.first.is_some();
    }
    assert!(collided);
    assert!(end[0] <= 5000. - f64::from(projection.radius_mm()) + 0.001);
    assert_eq!(end[1], 3500.);

    let sight = map.sight(&zone, &opened, None).unwrap();
    assert!(!sight.can_approach([4500., 3500.], [6500., 3500.], 2000));
    assert!(sight.can_approach([4500., 4500.], [6500., 4500.], 2000));
}

#[test]
fn learned_projectile_defeats_enemy_awards_xp_and_unlocks_next_skill() {
    let mut r = recipe(2, true);
    // 一次胜利足以到二级，以验证真实结算后的技能学习。
    r.unlock = 2;
    let map = build_adventure("synthetic-growth-test".into(), 2).unwrap();
    let mut game = encounter::build(&map, &zone(0), &r, 0).unwrap();
    let player = adventure_id(1);
    let enemy = adventure_id(2);
    let shot = adventure_id(91);
    let ultimate = adventure_id(92);
    let learn = CombatCommand {
        id: player,
        order: CombatOrder::Learn(shot),
    };
    let token = game.token();
    let original = game.frame().clone();
    let candidate = game.preview(token, &[learn.clone()]).unwrap();
    assert_eq!(game.frame(), &original);
    assert_eq!(game.step(token, &[learn]).unwrap(), &candidate);
    assert!(game.step(token, &[]).is_err());
    assert!(game.frame().adventure.learned[&player].contains(&shot));

    for _ in 0..600 {
        if game.frame().fighters[&enemy].hp == 0 {
            break;
        }
        let positions = &game.frame().movement.members;
        let p = positions[&player].position;
        let q = positions[&enemy].position;
        let command = CombatCommand {
            id: player,
            order: CombatOrder::Strike {
                skill: shot,
                target: enemy,
                heading: (q[0] - p[0]).atan2(q[1] - p[1]),
            },
        };
        advance(&mut game, &[command]);
    }
    let frame = game.frame();
    assert_eq!(frame.fighters[&enemy].hp, 0, "生成的敌人应可被真实战斗击败");
    let progress = frame.progression.as_ref().unwrap();
    assert_eq!(progress.characters[&player].xp, u64::from(r.xp));
    assert_eq!(progress.characters[&player].level, 2);
    assert_eq!(progress.settlements[&enemy].killer, player);
    assert_eq!(frame.adventure.points[&player], 1);
    let frame = advance(
        &mut game,
        &[CombatCommand {
            id: player,
            order: CombatOrder::Learn(ultimate),
        }],
    );
    assert!(frame.adventure.learned[&player].contains(&ultimate));
    assert_eq!(frame.adventure.points[&player], 0);
}

#[test]
fn invalid_region_and_recipe_bounds_are_rejected() {
    assert!(build_adventure("synthetic-invalid-test".into(), 1).is_err());
    assert!(build_adventure("synthetic-invalid-test".into(), 5).is_err());
    let map = build_adventure("synthetic-invalid-test".into(), 2).unwrap();
    let mut r = recipe(2, false);
    assert!(encounter::build(&map, &zone(0), &r, 2).is_err());
    assert!(encounter::build(&map, &zone(3), &r, 0).is_err());
    r.speed = 5_999;
    assert!(encounter::build(&map, &zone(0), &r, 0).is_err());
    r = recipe(2, true);
    r.level_xp = r.xp + 1;
    assert!(encounter::build(&map, &zone(0), &r, 0).is_err());
    r = recipe(2, false);
    r.regions[1] = r.regions[0].clone();
    // 名称唯一性属于配方解析器；装配入口只接收已验证配方。
    assert!(r.validate().is_err());
}
