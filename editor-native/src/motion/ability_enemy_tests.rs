use super::{combat_fixture::*, *};
use std::{collections::BTreeMap, f64::consts::FRAC_PI_2};
use uuid::Uuid;

fn guard(position: [f64; 2], target: Option<Uuid>, stop: u32, skills: Vec<Uuid>) -> Combatant {
    let mut actor = fighter(1, position);
    actor.member.behavior = CrowdBehavior::Guard {
        patrol: Patrol::new(vec![position], 0, 10_000, stop, 12).unwrap(),
        target,
    };
    actor.skills = skills;
    actor.automatic = Some(id(90));
    actor
}

fn enemy_game(
    members: Vec<Combatant>,
    skills: Vec<MeleeSkill>,
    brain: EnemyBrain,
) -> Result<CombatSession, &'static str> {
    let (map, zone) = map();
    let setup = ProgressionSetup {
        items: vec![],
        characters: vec![CharacterKit {
            actor: id(2),
            capacity: 2,
            growth: GrowthTable::new(vec![LevelStep {
                xp: 0,
                bonus: StatBonus::default(),
            }])
            .unwrap(),
            xp: 0,
            inventory: vec![],
            equipment: vec![],
        }],
        rewards: vec![],
        pickup_mm: 1000,
        gear_rules: BTreeMap::new(),
        remedy_cooldown: 0,
    };
    let rules = AdventureRules {
        brains: [(id(1), brain)].into(),
        ..Default::default()
    };
    CombatSession::start_adventure(&map, &zone, members, skills, None, setup, rules)
}

fn brain(skills: Vec<Uuid>, forget_ticks: u32) -> EnemyBrain {
    EnemyBrain {
        skills,
        forget_ticks,
    }
}

fn first_starts(game: &mut CombatSession, count: usize) -> Vec<(u64, Uuid)> {
    let mut starts = Vec::new();
    for _ in 0..120 {
        let frame = step(game, &[]);
        for event in &frame.events {
            if let CombatEvent::Started { actor, skill, .. } = event {
                if *actor == id(1) {
                    starts.push((frame.movement.tick, *skill));
                }
            }
        }
        if starts.len() >= count {
            break;
        }
    }
    starts
}

#[test]
#[ignore = "需同次 Core 快照"]
fn brain_requires_bound_automatic_skill_and_initial_target() {
    let mut primary = skill();
    primary.reach_mm = 1000;
    let mut secondary = primary;
    secondary.id = id(91);
    let target = fighter(2, [3800., 3500.]);
    let mut no_auto = guard([3000., 3500.], Some(id(2)), 900, vec![id(90)]);
    no_auto.automatic = None;
    assert!(
        enemy_game(
            vec![no_auto, target.clone()],
            vec![primary],
            brain(vec![id(90)], 6)
        )
        .is_err()
    );
    let mut wrong_list = guard([3000., 3500.], Some(id(2)), 900, vec![id(90), id(91)]);
    wrong_list.automatic = Some(id(91));
    assert!(
        enemy_game(
            vec![wrong_list, target.clone()],
            vec![primary, secondary],
            brain(vec![id(90)], 6)
        )
        .is_err()
    );
    let missing_target = guard([3000., 3500.], None, 900, vec![id(90)]);
    assert!(
        enemy_game(
            vec![missing_target, target],
            vec![primary],
            brain(vec![id(90)], 6)
        )
        .is_err()
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn equal_distance_breaks_ties_by_uuid_and_hidden_target_is_ignored() {
    let mut primary = skill();
    primary.reach_mm = 10_000;
    primary.stamina = 100;
    primary.cooldown = 3600;
    let mut game = enemy_game(
        vec![
            fighter(3, [2200., 3500.]),
            guard([3000., 3500.], Some(id(3)), 5000, vec![id(90)]),
            fighter(2, [3800., 3500.]),
        ],
        vec![primary],
        brain(vec![id(90)], 6),
    )
    .unwrap();
    let frame = step(&mut game, &[]);
    assert_eq!(
        frame.adventure.targets.get(&id(1)),
        Some(&id(2)),
        "同距应选较小 UUID"
    );

    // B 版上侧围栏遮住 2，3 同侧可见；不能把较近的遮挡目标当成可见。
    let mut game = enemy_game(
        vec![
            guard([5500., 1500.], Some(id(2)), 5000, vec![id(90)]),
            fighter(2, [6500., 1500.]),
            fighter(3, [4500., 1500.]),
        ],
        vec![primary],
        brain(vec![id(90)], 6),
    )
    .unwrap();
    let frame = step(&mut game, &[]);
    assert_eq!(
        frame.adventure.targets.get(&id(1)),
        Some(&id(3)),
        "真实围栏后方不可选作可见目标"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn real_damage_threat_outranks_distance_until_it_expires() {
    let mut primary = skill();
    primary.reach_mm = 10_000;
    primary.stamina = 100;
    primary.cooldown = 3600;
    let mut stronger = skill();
    stronger.id = id(91);
    stronger.reach_mm = 1000;
    stronger.damage = 20;
    let mut far = fighter(3, [1800., 3500.]);
    far.skills = vec![id(91)];
    let mut game = enemy_game(
        vec![
            guard([3000., 3500.], Some(id(2)), 5000, vec![id(90)]),
            fighter(2, [3800., 3500.]),
            far,
        ],
        vec![primary, stronger],
        brain(vec![id(90)], 6),
    )
    .unwrap();
    let initial = step(&mut game, &[]);
    assert_eq!(
        initial.adventure.targets.get(&id(1)),
        Some(&id(2)),
        "无仇恨先选近者"
    );
    // 守卫首击耗尽体力，随后两次真实伤害分别建立 20 和 10 的仇恨。
    let strong = CombatCommand {
        id: id(3),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(1),
            heading: FRAC_PI_2,
        },
    };
    assert_eq!(step(&mut game, &[strong]).fighters[&id(1)].hp, 80);
    assert_eq!(
        step(&mut game, &[strike(2, 1, -FRAC_PI_2)]).fighters[&id(1)].hp,
        70
    );
    let ranked = step(&mut game, &[]);
    assert_eq!(
        ranked.adventure.targets.get(&id(1)),
        Some(&id(3)),
        "更高伤害仇恨优先于距离"
    );
    assert_eq!(ranked.movement.members[&id(1)].position, [3000., 3500.]);
    let mut returned = false;
    for _ in 0..15 {
        let frame = step(&mut game, &[]);
        assert_eq!(frame.movement.members[&id(1)].position, [3000., 3500.]);
        if frame.adventure.targets.get(&id(1)) == Some(&id(2)) {
            returned = true;
            break;
        }
    }
    assert!(returned, "高仇恨过期后应恢复近者优先");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn brain_falls_back_when_primary_is_unaffordable_or_cooling_down() {
    // 两种情况均从合法初始体力开始，第一击实际消耗或启动冷却。
    for exhausted in [true, false] {
        let mut primary = skill();
        primary.stamina = if exhausted { 5 } else { 1 };
        primary.cooldown = if exhausted { 0 } else { 30 };
        let mut backup = skill();
        backup.id = id(91);
        backup.stamina = if exhausted { 2 } else { 1 };
        let mut sentry = guard([3000., 3500.], Some(id(2)), 900, vec![id(90), id(91)]);
        if exhausted {
            sentry.stats.max_stamina = 7;
            // 该夹具只考查攻击资源，防御成本也不能超过角色的体力上限。
            sentry.stats.block_cost = 5;
        }
        let mut game = enemy_game(
            vec![sentry, fighter(2, [3800., 3500.])],
            vec![primary, backup],
            brain(vec![id(90), id(91)], 6),
        )
        .unwrap();
        let starts = first_starts(&mut game, 2);
        assert_eq!(starts.len(), 2);
        assert_eq!((starts[0].1, starts[1].1), (id(90), id(91)));
        if exhausted {
            assert_eq!(game.frame().fighters[&id(1)].stamina, 0);
        } else {
            assert!(starts[1].0 < starts[0].0 + u64::from(primary.cooldown));
            assert_eq!(game.frame().fighters[&id(1)].stamina, 98);
        }
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn brain_uses_reachable_backup_instead_of_short_primary() {
    let mut primary = skill();
    primary.reach_mm = 100;
    let mut backup = skill();
    backup.id = id(91);
    backup.reach_mm = 500;
    // 中心距 800，两个半径之和 600；短招表面射程 100 不够，长招 500 足够。
    let mut game = enemy_game(
        vec![
            guard([3000., 3500.], Some(id(2)), 700, vec![id(90), id(91)]),
            fighter(2, [3800., 3500.]),
        ],
        vec![primary, backup],
        brain(vec![id(90), id(91)], 6),
    )
    .unwrap();
    let starts = first_starts(&mut game, 1);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].1, id(91));
    assert_eq!(game.frame().adventure.targets.get(&id(1)), Some(&id(2)));
}
