//! 真实 B 版围栏、通道和脚印上的连续近战回归，逐步核对位置、动作、消耗及死亡清理。
use super::{combat_fixture::*, *};
use std::f64::consts::FRAC_PI_2 as EAST;

fn walk(who: u8, point: [f64; 2]) -> CombatCommand {
    CombatCommand {
        id: id(who),
        order: CombatOrder::Move(CrowdBehavior::MoveTo(point)),
    }
}
fn sentry(p: [f64; 2]) -> Combatant {
    let mut a = fighter(1, p);
    a.member.behavior = CrowdBehavior::Guard {
        patrol: Patrol::new(vec![p], 0, 6000, 900, 12).unwrap(),
        target: Some(id(2)),
    };
    a.automatic = Some(id(90));
    a
}

#[test]
#[ignore = "需同次 Core 快照"]
fn guard_closes_attacks_twice_and_returns_after_a_kill() {
    let home = [1500., 3500.];
    let mut s = skill();
    s.damage = 55;
    s.windup = 3;
    s.active = 3;
    s.recovery = 4;
    s.cooldown = 20;
    let mut game = start(vec![sentry(home), fighter(2, [4500., 3500.])], vec![s]);
    let mut hits = Vec::new();
    let mut deaths = 0;
    let mut back = false;
    let mut saw_chase = false;
    for _ in 0..380 {
        let f = step(&mut game, &[]);
        let guard = &f.movement.members[&id(1)];
        saw_chase |= guard.phase == Some(PatrolPhase::Chase);
        for event in &f.events {
            match *event {
                CombatEvent::Contact {
                    result: CombatContact::Hit,
                    serial,
                    ..
                } => {
                    assert!(4500. - guard.position[0] <= 1100.);
                    hits.push((f.movement.tick, serial));
                }
                CombatEvent::Death { actor } => {
                    assert_eq!(actor, id(2));
                    deaths += 1;
                }
                _ => {}
            }
        }
        if f.fighters[&id(2)].hp == 0 {
            assert!(!f.movement.members.contains_key(&id(2)));
            assert!(f.fighters[&id(1)].action.is_none_or(|a| a.target_lost));
            if (guard.position[0] - home[0]).abs() < 1e-6 && guard.velocity == [0.; 2] {
                back = true;
                break;
            }
        }
    }
    let f = game.frame();
    println!(
        "GG_COMBAT_GUARD=hits:{hits:?} deaths:{deaths} home:{} tick:{}",
        back, f.movement.tick
    );
    assert!(saw_chase && back, "{f:?}");
    assert_eq!((hits.len(), deaths), (2, 1));
    assert_eq!((hits[0].1, hits[1].1), (1, 2));
    assert!(hits[1].0 - hits[0].0 >= 20);
    assert_eq!(f.fighters[&id(1)].stamina, 90);
    for _ in 0..60 {
        assert!(step(&mut game, &[]).events.is_empty());
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn attack_window_samples_live_positions_and_respects_walls_and_heading() {
    for (p, q, angle) in [
        ([5500., 1500.], [6500., 1500.], EAST),
        ([2500., 3500.], [3500., 3500.], -EAST),
    ] {
        let mut game = start(vec![fighter(1, p), fighter(2, q)], vec![skill()]);
        let f = step(&mut game, &[strike(1, 2, angle)]);
        assert_eq!(f.fighters[&id(2)].hp, 100);
        assert_eq!(f.fighters[&id(1)].stamina, 95);
        let f = step(&mut game, &[]);
        assert!(matches!(
            f.events.as_slice(),
            [CombatEvent::Missed { serial: 1, .. }]
        ));
    }
    // 攻击发起时恰好在边缘；本步对方已走出，即使距离只差几毫米也必须挥空。
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [3600., 3500.])],
        vec![skill()],
    );
    let f = step(&mut game, &[strike(1, 2, EAST), walk(2, [4500., 3500.])]);
    assert!(f.movement.members[&id(2)].position[0] > 3600.);
    assert_eq!(f.fighters[&id(2)].hp, 100);
    let mut s = skill();
    s.active = 30;
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [4000., 3500.])],
        vec![s],
    );
    let f = step(&mut game, &[strike(1, 2, EAST), walk(2, [3500., 3500.])]);
    assert_eq!(f.fighters[&id(2)].hp, 100);
    for _ in 0..31 {
        step(&mut game, &[]);
    }
    assert_eq!(game.frame().fighters[&id(2)].hp, 90);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn next_tick_knockback_cannot_cross_a_fence_or_a_bystander() {
    let mut s = skill();
    s.knockback_mm = 3000;
    for third in [false, true] {
        let mut list = vec![fighter(1, [3400., 1500.]), fighter(2, [4300., 1500.])];
        if third {
            list.push(fighter(3, [5000., 1500.]))
        }
        let mut game = start(list, vec![s]);
        let f = step(&mut game, &[strike(1, 2, EAST)]);
        assert_eq!(f.movement.members[&id(2)].position[0], 4300.);
        game.set_paused(true);
        assert!(game.step(game.token(), &[]).is_err());
        game.set_paused(false);
        let f = step(&mut game, &[walk(2, [1500., 1500.])]);
        let x = f.movement.members[&id(2)].position[0];
        println!("GG_COMBAT_PUSH=third:{third} end_mm:{x}");
        if third {
            assert_eq!(x, 4300.)
        } else {
            assert!((5599.8..=5600.).contains(&x))
        }
        assert_eq!(step(&mut game, &[]).movement.members[&id(2)].position[0], x);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn defeated_occupant_frees_the_lane_and_stale_followers_stop() {
    let (scene, zone) = map();
    let mut s = skill();
    s.damage = 100;
    s.reach_mm = 1000;
    let lane = NarrowPassage {
        id: id(7),
        ends: [[5500., 3500.], [6500., 3500.]],
        half_width_mm: 600,
        bays: [[4500., 5500.], [7500., 5500.]],
    };
    let mut victim = fighter(2, [6000., 3500.]);
    victim.member.behavior = CrowdBehavior::MoveTo([8500., 3500.]);
    let mut follower = fighter(3, [9500., 3500.]);
    follower.member.behavior = CrowdBehavior::Follow {
        target: id(2),
        distance_mm: 1100,
    };
    let mut game = CombatSession::start(
        &scene,
        &zone,
        vec![fighter(1, [4500., 3500.]), victim, follower],
        vec![s],
        Some(lane),
    )
    .unwrap();
    let first = step(&mut game, &[]);
    assert_eq!(first.movement.owner, Some(id(2)));
    assert_eq!(first.movement.occupant, Some(id(2)));
    let f = step(&mut game, &[strike(1, 2, EAST)]);
    assert_eq!(f.fighters[&id(2)].hp, 0);
    assert_eq!(f.movement.members[&id(3)].status, CrowdStatus::TargetLost);
    assert!(f.movement.permit.is_none() && f.movement.occupant.is_none());
    step(&mut game, &[walk(1, [8500., 3500.])]);
    for _ in 0..230 {
        step(&mut game, &[]);
    }
    assert_eq!(
        game.frame().movement.members[&id(1)].status,
        CrowdStatus::Arrived
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn bad_batch_rolls_back_earlier_cost_and_movement_and_ai() {
    let mut game = start(
        vec![fighter(1, [1500., 3500.]), fighter(2, [2500., 3500.])],
        vec![skill()],
    );
    let token = game.token();
    let before = game.frame().clone();
    assert!(
        game.step(token, &[strike(1, 2, EAST), walk(2, [-1., 0.])])
            .is_err()
    );
    assert_eq!(game.frame(), &before);
    assert_eq!(
        game.step(token, &[strike(1, 2, EAST)]).unwrap().fighters[&id(1)].serial,
        1
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn two_equipped_skills_use_independent_cooldowns_and_directional_checks() {
    let mut light = skill();
    light.cooldown = 90;
    let mut heavy = skill();
    heavy.id = id(91);
    heavy.stamina = 35;
    heavy.cooldown = 45;
    heavy.damage = 36;
    heavy.windup = 2;
    let mut hero = fighter(1, [2500., 3500.]);
    hero.skills.push(heavy.id);
    let mut game = start(vec![hero, fighter(2, [3500., 3500.])], vec![light, heavy]);
    step(&mut game, &[strike(1, 2, EAST)]);
    let attack = CombatCommand {
        id: id(1),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(2),
            heading: EAST,
        },
    };
    let before = step(&mut game, &[attack]).clone();
    game.set_paused(true);
    for _ in 0..25 {
        assert!(game.step(game.token(), &[]).is_err())
    }
    game.set_paused(false);
    assert_eq!(game.frame(), &before);
    assert_eq!(step(&mut game, &[]).fighters[&id(2)].hp, 90);
    let f = step(&mut game, &[]);
    let hero = &f.fighters[&id(1)];
    assert_eq!(f.fighters[&id(2)].hp, 54);
    assert_eq!(
        (hero.ready_at[&id(90)], hero.ready_at[&id(91)], hero.stamina),
        (91, 47, 60)
    );
    println!(
        "GG_COMBAT_SKILLS=tick:{} target_hp:{} stamina:{} ready:{},{}",
        f.movement.tick,
        f.fighters[&id(2)].hp,
        hero.stamina,
        hero.ready_at[&id(90)],
        hero.ready_at[&id(91)]
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn contact_spent_during_protection_cannot_fire_after_expiry() {
    let mut s = skill();
    s.active = 6;
    let mut defender = fighter(2, [2500., 3500.]);
    defender.stats.protection_ticks = 1;
    let mut game = start(
        vec![
            fighter(1, [1500., 3500.]),
            defender,
            fighter(3, [3500., 3500.]),
        ],
        vec![s],
    );
    step(&mut game, &[strike(1, 2, EAST)]);
    let before = step(&mut game, &[strike(3, 2, -EAST)]);
    assert_eq!(
        before.fighters[&id(3)].action.unwrap().contact,
        Some(CombatContact::Protected)
    );
    for _ in 0..7 {
        let f = step(&mut game, &[]);
        assert_eq!(f.fighters[&id(2)].hp, 90);
        assert!(
            !f.events
                .iter()
                .any(|e| matches!(e, CombatEvent::Missed { .. } | CombatEvent::Contact { .. }))
        );
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn death_during_windup_cancels_target_lock_and_does_not_refund() {
    let mut heavy = skill();
    heavy.windup = 3;
    heavy.id = id(91);
    heavy.cooldown = 120;
    let mut light = skill();
    light.damage = 100;
    let mut first = fighter(1, [1500., 3500.]);
    first.skills.push(heavy.id);
    let mut game = start(
        vec![
            first,
            fighter(2, [2500., 3500.]),
            fighter(3, [3500., 3500.]),
        ],
        vec![light, heavy],
    );
    let attack = CombatCommand {
        id: id(1),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(2),
            heading: EAST,
        },
    };
    let f = step(&mut game, &[attack, strike(3, 2, -EAST)]);
    assert!(f.events.contains(&CombatEvent::TargetLost {
        actor: id(1),
        serial: 1
    }));
    let hero = &f.fighters[&id(1)];
    assert!(hero.action.unwrap().target_lost);
    assert_eq!((hero.stamina, hero.ready_at[&id(91)]), (95, 121));
    let f = step(&mut game, &[strike(2, 3, EAST), strike(1, 2, EAST)]);
    assert_eq!(
        f.events,
        vec![
            CombatEvent::Refused {
                actor: id(1),
                reason: CombatRefusal::Busy
            },
            CombatEvent::Refused {
                actor: id(2),
                reason: CombatRefusal::Dead
            }
        ]
    );
    assert_eq!(f.fighters[&id(2)].hp, 0);
    assert_eq!(f.fighters[&id(1)].serial, 1);
    for _ in 0..3 {
        assert!(step(&mut game, &[]).events.is_empty());
    }
    assert!(matches!(
        step(&mut game, &[strike(1, 2, EAST)]).events.as_slice(),
        [CombatEvent::Refused {
            reason: CombatRefusal::TargetLost,
            ..
        }]
    ));
}

#[test]
#[ignore = "需同次 Core 快照"]
fn stable_block_budget_and_mutual_damage_are_not_input_order_dependent() {
    let mut defender = fighter(2, [2500., 3500.]);
    defender.stats.max_stamina = 10;
    defender.stats.block_half_angle_deg = 180;
    let mut members = vec![
        fighter(1, [1500., 3500.]),
        defender,
        fighter(3, [3500., 3500.]),
    ];
    let mut orders = [strike(1, 2, EAST), defend(2, EAST), strike(3, 2, -EAST)];
    let mut game = start(members.clone(), vec![skill()]);
    members.reverse();
    let mut reverse = start(members, vec![skill()]);
    let first = step(&mut game, &orders);
    orders.reverse();
    assert_eq!(first, step(&mut reverse, &orders));
    assert_eq!(
        first.fighters[&id(1)].action.unwrap().contact,
        Some(CombatContact::Blocked)
    );
    assert_eq!(
        first.fighters[&id(3)].action.unwrap().contact,
        Some(CombatContact::Hit)
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn loadout_and_commands_cannot_cross_binding_boundaries() {
    let (scene, zone) = map();
    let a = fighter(1, [1500., 3500.]);
    let b = fighter(2, [2500., 3500.]);
    let mut s = skill();
    assert!(
        CombatSession::start(&scene, &zone, vec![a.clone(), b.clone()], vec![s, s], None).is_err()
    );
    let mut other = b.clone();
    other.stats.team = a.stats.team;
    let mut game = start(vec![a.clone(), other], vec![s]);
    assert!(game.step(game.token(), &[strike(1, 2, EAST)]).is_err());
    let mut game = start(vec![a, b.clone()], vec![s]);
    let before = game.frame().clone();
    for cmd in [
        strike(1, 2, f64::NAN),
        strike(1, 1, 0.),
        strike(1, 5, EAST),
        strike(9, 1, EAST),
        CombatCommand {
            id: id(2),
            order: CombatOrder::Strike {
                skill: id(91),
                target: id(1),
                heading: 0.,
            },
        },
    ] {
        assert!(game.step(game.token(), &[cmd]).is_err());
        assert_eq!(game.frame(), &before);
    }
    s.reach_mm = 100;
    assert!(
        CombatSession::start(
            &scene,
            &zone,
            vec![sentry([1500., 3500.]), b],
            vec![s],
            None
        )
        .is_err()
    );
}

fn passage() -> NarrowPassage {
    NarrowPassage {
        id: id(7),
        ends: [[5500., 3500.], [6500., 3500.]],
        half_width_mm: 600,
        bays: [[4500., 5500.], [7500., 5500.]],
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn knockback_enters_an_empty_but_not_an_occupied_passage() {
    let (scene, zone) = map();
    let mut s = skill();
    s.knockback_mm = 1000;
    for mode in 0..4 {
        let mut fighters = vec![fighter(1, [4300., 3500.]), fighter(2, [5100., 3500.])];
        if mode == 2 {
            fighters.push(fighter(3, [6750., 3500.]));
        }
        if mode == 3 {
            let mut traveller = fighter(4, [2300., 3500.]);
            traveller.member.behavior = CrowdBehavior::MoveTo([8500., 3500.]);
            fighters.push(traveller);
        }
        let mut game =
            CombatSession::start(&scene, &zone, fighters, vec![s], (mode != 0).then(passage))
                .unwrap();
        step(&mut game, &[strike(1, 2, EAST)]);
        let result = step(&mut game, &[]);
        let moved = result.movement.members[&id(2)].position[0] - 5100.;
        println!("GG_COMBAT_GATE=mode:{mode} displacement:{moved}");
        assert_eq!(result.fighters[&id(2)].hp, 90);
        assert_eq!(moved, if mode >= 2 { 0. } else { 1000. });
        let reason = match mode {
            2 => Some(KnockbackBlock::Occupied),
            3 => Some(KnockbackBlock::Permit),
            _ => None,
        };
        assert!(result.events.contains(&CombatEvent::Knockback {
            actor: id(2),
            source: id(1),
            serial: 1,
            expected_mm: 1000,
            actual_mm: moved,
            blocked: reason
        }));
        assert_eq!(
            result.movement.occupant,
            match mode {
                0 | 3 => None,
                1 => Some(id(2)),
                _ => Some(id(3)),
            }
        );
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn defeating_the_first_target_cannot_skip_the_remaining_recovery() {
    let mut s = skill();
    s.damage = 100;
    s.recovery = 4;
    let mut game = start(
        vec![
            fighter(1, [2500., 3500.]),
            fighter(2, [3500., 3500.]),
            fighter(3, [1500., 3500.]),
        ],
        vec![s],
    );
    let f = step(&mut game, &[strike(1, 2, EAST)]);
    assert_eq!(f.fighters[&id(2)].hp, 0);
    let killed = f.fighters[&id(1)].action.unwrap();
    assert!(killed.target_lost && killed.contact == Some(CombatContact::Hit));
    for _ in 0..4 {
        let f = step(&mut game, &[strike(1, 3, -EAST)]);
        assert_eq!(f.fighters[&id(3)].hp, 100);
        assert_eq!(f.fighters[&id(1)].serial, 1);
    }
    assert_eq!(
        step(&mut game, &[strike(1, 3, -EAST)]).fighters[&id(3)].hp,
        0
    );
}
#[test]
#[ignore = "需同次 Core 快照"]
fn simultaneous_pushes_grant_one_pass_by_entry_time_then_instance() {
    let (scene, zone) = map();
    let mut s = skill();
    s.knockback_mm = 900;
    for (x, winner) in [(5050., 4), (5100., 2)] {
        let bodies = vec![
            fighter(4, [6900., 3500.]),
            fighter(3, [7700., 3500.]),
            fighter(2, [x, 3500.]),
            fighter(1, [4300., 3500.]),
        ];
        let mut game =
            CombatSession::start(&scene, &zone, bodies, vec![s], Some(passage())).unwrap();
        step(&mut game, &[strike(3, 4, -EAST), strike(1, 2, EAST)]);
        let f = step(&mut game, &[]);
        assert_eq!(f.movement.occupant, Some(id(winner)), "{f:?}");
        assert_eq!(
            f.events
                .iter()
                .filter(|e| matches!(
                    e,
                    CombatEvent::Knockback {
                        blocked: Some(KnockbackBlock::Permit),
                        ..
                    }
                ))
                .count(),
            1
        );
        assert!(f.movement.permit.is_none());
        assert_eq!(step(&mut game, &[]).movement.occupant, Some(id(winner)));
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn winding_guard_updates_sight_once_per_step_while_immobile() {
    let home = [2500., 3500.];
    let mut guard = sentry(home);
    guard.member.behavior = CrowdBehavior::Guard {
        patrol: Patrol::new(vec![home], 0, 1250, 900, 6).unwrap(),
        target: Some(id(2)),
    };
    let mut game = start(
        vec![guard, fighter(2, [3500., 3500.])],
        vec![MeleeSkill {
            windup: 90,
            ..skill()
        }],
    );
    let mut hidden = 0;
    for tick in 1..=80 {
        // 感知以推进前的足点为准。目标脱离视野后应调查六步，再转返岗，前摇尚未结束。
        let target = game.frame().movement.members[&id(2)].position;
        if target[0] - home[0] > 1250. {
            hidden += 1
        }
        let cmd = if tick == 1 {
            vec![walk(2, [5300., 3500.])]
        } else {
            vec![]
        };
        let f = step(&mut game, &cmd);
        let actor = &f.movement.members[&id(1)];
        assert_eq!(actor.position, home);
        assert_eq!(
            f.fighters[&id(1)].action.unwrap().phase,
            StrikePhase::Windup
        );
        assert_eq!(
            actor.phase,
            Some(match hidden {
                0 => PatrolPhase::Chase,
                1..=6 => PatrolPhase::Investigate,
                _ => PatrolPhase::Return,
            }),
            "固定步 {tick}"
        );
    }
    assert!(hidden > 6);
}
