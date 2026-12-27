//! 真实 Core B 版地图上的学习、升级和战斗候选事务。
use super::{combat_fixture::*, *};
use std::{collections::BTreeMap, f64::consts::FRAC_PI_2};

fn tree() -> SkillTree {
    SkillTree::new(
        vec![
            SkillNode {
                skill: id(91),
                requires: vec![],
                min_level: 1,
                cost: 2,
            },
            SkillNode {
                skill: id(92),
                requires: vec![id(91)],
                min_level: 1,
                cost: 1,
            },
            SkillNode {
                skill: id(93),
                requires: vec![id(91)],
                min_level: 2,
                cost: 1,
            },
        ],
        2,
        1,
    )
    .unwrap()
}

fn setup(rewards: Vec<DefeatReward>) -> ProgressionSetup {
    ProgressionSetup {
        items: vec![],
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
                LevelStep {
                    xp: 20,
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

fn rules(tree: SkillTree) -> AdventureRules {
    AdventureRules {
        trees: BTreeMap::from([(id(1), tree)]),
        ..Default::default()
    }
}

fn skills() -> Vec<MeleeSkill> {
    [90, 91, 92, 93]
        .into_iter()
        .map(|n| {
            let mut s = skill();
            s.id = id(n);
            s
        })
        .collect()
}

fn learn(n: u8) -> CombatCommand {
    CombatCommand {
        id: id(1),
        order: CombatOrder::Learn(id(n)),
    }
}

fn cast(n: u8, target: u8, heading: f64) -> CombatCommand {
    CombatCommand {
        id: id(1),
        order: CombatOrder::Strike {
            skill: id(n),
            target: id(target),
            heading,
        },
    }
}

fn start_test(members: Vec<Combatant>, rewards: Vec<DefeatReward>) -> CombatSession {
    let (map, zone) = map();
    CombatSession::start_adventure(
        &map,
        &zone,
        members,
        skills(),
        None,
        setup(rewards),
        rules(tree()),
    )
    .expect("真实快照上的技能树装配应成功")
}

fn refused(frame: &CombatFrame, reason: CombatRefusal) {
    assert!(
        frame.events.contains(&CombatEvent::Refused {
            actor: id(1),
            reason
        }),
        "{:?}",
        frame.events
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn prerequisites_level_points_and_learned_attack_use_real_combat() {
    let mut game = start_test(
        vec![fighter(1, [3500., 3500.]), fighter(2, [4500., 3500.])],
        vec![],
    );
    let frame = step(&mut game, &[learn(92)]);
    refused(frame, CombatRefusal::Learn(LearnError::Prerequisite));
    assert_eq!(frame.adventure.points[&id(1)], 2);
    refused(
        step(&mut game, &[learn(93)]),
        CombatRefusal::Learn(LearnError::LevelRequired),
    );
    refused(
        step(&mut game, &[learn(94)]),
        CombatRefusal::Learn(LearnError::Unknown),
    );
    let frame = step(&mut game, &[cast(91, 2, FRAC_PI_2)]);
    refused(frame, CombatRefusal::Locked);
    assert_eq!(
        (frame.fighters[&id(1)].stamina, frame.fighters[&id(2)].hp),
        (100, 100)
    );
    assert!(frame.adventure.learned[&id(1)].is_empty());

    let frame = step(&mut game, &[learn(91)]);
    assert!(frame.adventure.learned[&id(1)].contains(&id(91)));
    assert_eq!(frame.adventure.points[&id(1)], 0);
    refused(
        step(&mut game, &[learn(92)]),
        CombatRefusal::Learn(LearnError::NotEnoughPoints),
    );
    refused(
        step(&mut game, &[learn(91)]),
        CombatRefusal::Learn(LearnError::AlreadyLearned),
    );
    let frame = step(&mut game, &[cast(91, 2, FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(2)].hp, 90, "学会后下一步必须可实际命中");
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    assert_eq!(frame.adventure.points[&id(1)], 0);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn preview_invalid_batch_and_stale_token_never_spend_points() {
    let mut game = start_test(
        vec![fighter(1, [3500., 3500.]), fighter(2, [4500., 3500.])],
        vec![],
    );
    let token = game.token();
    let before = game.frame().clone();
    // 同一角色重复命令是硬错误；即便首条有效也不能部分学习。
    let duplicate = [learn(91), cast(90, 2, FRAC_PI_2)];
    assert!(game.preview(token, &duplicate).is_err());
    assert!(game.step(token, &duplicate).is_err());
    assert_eq!(game.frame(), &before);
    let preview = game.preview(token, &[learn(91)]).unwrap();
    assert_eq!(game.preview(token, &[learn(91)]).unwrap(), preview);
    assert_eq!(game.frame(), &before, "预演不能修改学习集合或余额");
    assert_eq!(game.step(token, &[learn(91)]).unwrap(), &preview);
    let committed = game.frame().clone();
    assert!(
        game.step(token, &[learn(91)]).is_err(),
        "旧令牌不能重复消费"
    );
    assert_eq!(game.frame(), &committed);
    assert_eq!(committed.adventure.points[&id(1)], 0);
    assert_eq!(committed.adventure.learned[&id(1)].len(), 1);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn defeat_experience_unlocks_next_level_and_new_skill() {
    let hero = fighter(1, [3500., 3500.]);
    let target = fighter(2, [2500., 3500.]);
    let mut victim = fighter(3, [4500., 3500.]);
    victim.stats.max_hp = 10;
    let mut game = start_test(
        vec![hero, target, victim],
        vec![DefeatReward {
            victim: id(3),
            xp: 10,
            loot: vec![],
        }],
    );
    step(&mut game, &[learn(91)]);
    assert_eq!(game.frame().adventure.points[&id(1)], 0);
    let frame = step(&mut game, &[strike(1, 3, FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(3)].hp, 0);
    let progress = frame.progression.as_ref().unwrap();
    assert_eq!(
        (
            progress.characters[&id(1)].xp,
            progress.characters[&id(1)].level
        ),
        (10, 2)
    );
    assert_eq!(frame.adventure.points[&id(1)], 1);
    assert!(!frame.adventure.learned[&id(1)].contains(&id(93)));
    let frame = step(&mut game, &[learn(93)]);
    assert!(frame.adventure.learned[&id(1)].contains(&id(93)));
    assert_eq!(frame.adventure.points[&id(1)], 0);
    let frame = step(&mut game, &[cast(93, 2, -FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(2)].hp, 90);
    assert_eq!(frame.fighters[&id(1)].stamina, 90);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn bindings_reject_missing_or_already_builtin_tree_skills() {
    let (map, zone) = map();
    let members = vec![fighter(1, [3500., 3500.]), fighter(2, [4500., 3500.])];
    let overlapping = SkillTree::new(
        vec![SkillNode {
            skill: id(90),
            requires: vec![],
            min_level: 1,
            cost: 1,
        }],
        1,
        0,
    )
    .unwrap();
    assert!(
        CombatSession::start_adventure(
            &map,
            &zone,
            members.clone(),
            skills(),
            None,
            setup(vec![]),
            rules(overlapping)
        )
        .is_err()
    );
    let absent = SkillTree::new(
        vec![SkillNode {
            skill: id(94),
            requires: vec![],
            min_level: 1,
            cost: 1,
        }],
        1,
        0,
    )
    .unwrap();
    assert!(
        CombatSession::start_adventure(
            &map,
            &zone,
            members,
            skills(),
            None,
            setup(vec![]),
            rules(absent)
        )
        .is_err()
    );
}
