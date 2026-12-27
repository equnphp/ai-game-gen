//! 基于真实 B 版地图的远程弹体、遮挡与结算回归。
use super::{combat_fixture::*, *};
use std::{
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, PI},
};

fn setup(rewards: Vec<DefeatReward>) -> ProgressionSetup {
    ProgressionSetup {
        items: vec![ItemDef {
            id: id(70),
            stack_limit: 99,
            kind: ItemKind::Material,
        }],
        characters: vec![CharacterKit {
            actor: id(1),
            capacity: 4,
            xp: 0,
            inventory: vec![],
            equipment: vec![],
            growth: GrowthTable::new(vec![
                LevelStep {
                    xp: 0,
                    bonus: StatBonus::default(),
                },
                LevelStep {
                    xp: 10,
                    bonus: StatBonus::default(),
                },
            ])
            .unwrap(),
        }],
        rewards,
        pickup_mm: 1000,
        gear_rules: BTreeMap::new(),
        remedy_cooldown: 0,
    }
}

fn start_projectile(
    members: Vec<Combatant>,
    speed: u32,
    active: u32,
    rewards: Vec<DefeatReward>,
) -> CombatSession {
    let (map, zone) = map();
    let mut ranged = skill();
    ranged.reach_mm = 10_000;
    ranged.active = active;
    let mut melee = skill();
    melee.id = id(91);
    let abilities = AdventureRules {
        skills: BTreeMap::from([(
            id(90),
            SkillBehavior {
                projectile: Some(ProjectileSpec {
                    speed_mm: speed,
                    radius_mm: 50,
                    lifetime: 20,
                }),
                effects: vec![],
            },
        )]),
        ..Default::default()
    };
    CombatSession::start_adventure(
        &map,
        &zone,
        members,
        vec![ranged, melee],
        None,
        setup(rewards),
        abilities,
    )
    .expect("真实快照和弹体配置应有效")
}

fn hit(frame: &CombatFrame, victim: u8) -> bool {
    frame.events.iter().any(|event| {
        matches!(event,
        CombatEvent::ProjectileEnd { actor, hit: Some(target), terrain: false, .. }
            if *actor == id(1) && *target == id(victim))
    })
}

#[test]
#[ignore = "需同次 Core 快照"]
fn fast_projectile_crosses_target_in_one_tick_and_preview_is_pure() {
    let mut game = start_projectile(
        vec![fighter(1, [1500., 3500.]), fighter(2, [4500., 3500.])],
        5000,
        1,
        vec![],
    );
    let token = game.token();
    let before = game.frame().clone();
    let orders = [strike(1, 2, FRAC_PI_2)];
    let candidate = game.preview(token, &orders).unwrap();
    assert_eq!(game.preview(token, &orders).unwrap(), candidate);
    assert_eq!(game.frame(), &before, "预演不能发布弹体、伤害或消耗");
    let frame = game.step(token, &orders).unwrap();
    assert_eq!(frame, &candidate);
    assert_eq!(frame.fighters[&id(2)].hp, 90);
    assert!(hit(frame, 2), "高速扫掠必须记录途中首碰");
    assert!(frame.adventure.projectiles.is_empty());
    assert!(
        frame
            .events
            .iter()
            .any(|e| matches!(e, CombatEvent::Fired { actor, serial: 1 } if *actor == id(1)))
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn actual_fence_stops_projectile_before_target() {
    // B 版 z=1500 的 x=5900..6100 为真实围栏，两人站在各自一侧。
    let mut game = start_projectile(
        vec![fighter(1, [5500., 1500.]), fighter(2, [6500., 1500.])],
        5000,
        1,
        vec![],
    );
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(2)].hp, 100);
    assert!(frame.events.iter().any(|e| matches!(e,
        CombatEvent::ProjectileEnd { actor, hit: None, terrain: true, .. } if *actor == id(1))));
    assert!(frame.adventure.projectiles.is_empty());
}

#[test]
#[ignore = "需同次 Core 快照"]
fn first_actor_intercepts_and_friendly_body_blocks_without_damage() {
    for friendly in [false, true] {
        let shooter = fighter(1, [1500., 3500.]);
        let target = fighter(2, [4500., 3500.]);
        let mut interceptor = fighter(3, [3000., 3500.]);
        if friendly {
            interceptor.stats.team = shooter.stats.team;
        }
        let mut game = start_projectile(vec![shooter, target, interceptor], 5000, 1, vec![]);
        let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        assert!(hit(frame, 3), "必须记录真实首个实体而非瞄准目标");
        assert_eq!(frame.fighters[&id(2)].hp, 100);
        assert_eq!(frame.fighters[&id(3)].hp, if friendly { 100 } else { 90 });
        assert!(frame.adventure.projectiles.is_empty());
        if friendly {
            assert!(
                !frame.events.iter().any(|e| matches!(e,
                CombatEvent::Contact { actor, target, .. } if *actor == id(1) && *target == id(3)))
            );
        }
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn multistep_active_window_emits_exactly_one_projectile() {
    let mut game = start_projectile(
        vec![fighter(1, [1500., 3500.]), fighter(2, [7500., 3500.])],
        1000,
        5,
        vec![],
    );
    let mut fired = 0;
    for tick in 0..9 {
        let orders = if tick == 0 {
            vec![strike(1, 2, FRAC_PI_2)]
        } else {
            vec![]
        };
        let frame = step(&mut game, &orders);
        fired += frame
            .events
            .iter()
            .filter(|e| matches!(e, CombatEvent::Fired { actor, .. } if *actor == id(1)))
            .count();
        assert!(frame.adventure.projectiles.len() <= 1);
        if tick == 0 {
            assert_eq!(frame.adventure.projectiles.len(), 1);
        }
    }
    assert_eq!(fired, 1);
    assert_eq!(game.frame().fighters[&id(2)].hp, 90);
    assert!(game.frame().adventure.projectiles.is_empty());
}

#[test]
#[ignore = "需同次 Core 快照"]
fn projectile_survives_shooter_death_and_still_credits_reward() {
    let mut shooter = fighter(1, [1500., 3500.]);
    shooter.stats.max_hp = 10;
    let mut target = fighter(2, [5500., 3500.]);
    target.stats.max_hp = 10;
    let mut attacker = fighter(3, [1500., 4400.]);
    attacker.skills = vec![id(91)];
    let rewards = vec![DefeatReward {
        victim: id(2),
        xp: 10,
        loot: vec![ItemGrant {
            item: id(70),
            count: 1,
        }],
    }];
    let mut game = start_projectile(vec![shooter, target, attacker], 1000, 1, rewards);
    let melee = CombatCommand {
        id: id(3),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(1),
            heading: PI,
        },
    };
    let frame = step(&mut game, &[melee, strike(1, 2, FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(1)].hp, 0);
    assert!(!frame.movement.members.contains_key(&id(1)));
    assert_eq!(
        frame.adventure.projectiles.len(),
        1,
        "已发射弹体不能随发射者死亡删除"
    );
    let mut struck = false;
    for _ in 0..8 {
        let frame = step(&mut game, &[]);
        assert_eq!(frame.fighters[&id(1)].hp, 0);
        assert!(!frame.movement.members.contains_key(&id(1)));
        if hit(frame, 2) {
            struck = true;
            break;
        }
    }
    assert!(struck, "弹体必须继续飞行并真实命中");
    let frame = game.frame();
    assert_eq!(frame.fighters[&id(2)].hp, 0);
    let progression = frame.progression.as_ref().unwrap();
    assert_eq!(
        (
            progression.characters[&id(1)].xp,
            progression.characters[&id(1)].level
        ),
        (10, 2)
    );
    assert_eq!(progression.settlements[&id(2)].killer, id(1));
    assert_eq!(progression.ground.len(), 1);
    assert_eq!(frame.fighters[&id(1)].hp, 0, "死亡后获得经验不能复活");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn simultaneous_knockback_crosses_the_ray_only_during_actual_flight() {
    let (map, zone) = map();
    for (speed, reach, expected_hit) in [(2800, 4000, true), (4000, 700, false)] {
        let mut pusher = fighter(3, [3900., 1500.]);
        pusher.skills = vec![id(91)];
        let push = MeleeSkill {
            id: id(91),
            knockback_mm: 2000,
            ..skill()
        };
        let ranged = MeleeSkill {
            reach_mm: reach,
            ..skill()
        };
        let rules = AdventureRules {
            skills: [(
                id(90),
                SkillBehavior {
                    projectile: Some(ProjectileSpec {
                        speed_mm: speed,
                        radius_mm: 25,
                        lifetime: 4,
                    }),
                    effects: vec![],
                },
            )]
            .into(),
            ..Default::default()
        };
        let mut game = CombatSession::start_adventure(
            &map,
            &zone,
            vec![
                fighter(1, [2500., 3500.]),
                fighter(2, [3900., 2500.]),
                pusher,
            ],
            vec![ranged, push],
            None,
            setup(vec![]),
            rules,
        )
        .unwrap();
        let f = step(
            &mut game,
            &[CombatCommand {
                id: id(3),
                order: CombatOrder::Strike {
                    skill: id(91),
                    target: id(2),
                    heading: 0.,
                },
            }],
        );
        assert_eq!(f.fighters[&id(2)].hp, 90);
        // 双方在步中点相交，两端均远离弹道。第二种设置下弹体只飞四分之一步。
        let f = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        assert_eq!(f.movement.members[&id(2)].position, [3900., 4500.]);
        assert_eq!(hit(f, 2), expected_hit);
        assert_eq!(f.fighters[&id(2)].hp, if expected_hit { 80 } else { 90 });
        println!("GG_ABILITY_SWEEP speed={speed} reach={reach} hit={expected_hit}");
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn projectile_reservations_refuse_without_charging_and_recover_after_expiry() {
    let (map, zone) = map();
    let ranged = MeleeSkill {
        reach_mm: 4000,
        stamina: 0,
        ..skill()
    };
    let rules = AdventureRules {
        skills: [(
            id(90),
            SkillBehavior {
                projectile: Some(ProjectileSpec {
                    speed_mm: 1,
                    radius_mm: 10,
                    lifetime: 130,
                }),
                effects: vec![],
            },
        )]
        .into(),
        ..Default::default()
    };
    let mut g = CombatSession::start_adventure(
        &map,
        &zone,
        vec![fighter(1, [2500., 3500.]), fighter(2, [4500., 3500.])],
        vec![ranged],
        None,
        setup(vec![]),
        rules,
    )
    .unwrap();
    for _ in 0..128 {
        step(&mut g, &[strike(1, 2, FRAC_PI_2)]);
    }
    let old = g.frame().fighters[&id(1)].ready_at.clone();
    let f = step(&mut g, &[strike(1, 2, FRAC_PI_2)]);
    assert!(f.events.contains(&CombatEvent::Refused {
        actor: id(1),
        reason: CombatRefusal::ProjectileLimit
    }));
    assert_eq!(f.fighters[&id(1)].serial, 128);
    assert_eq!(f.fighters[&id(1)].ready_at, old);
    assert_eq!(f.adventure.projectiles.len(), 128);
    step(&mut g, &[]);
    let f = step(&mut g, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(f.fighters[&id(1)].serial, 129);
}
