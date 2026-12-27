use super::{combat_fixture::*, *};
use std::{collections::BTreeMap, f64::consts::FRAC_PI_2};

fn effect(n: u8, kind: EffectKind, magnitude: u32, duration: u32, interval: u32) -> EffectDef {
    EffectDef {
        id: id(n),
        kind,
        magnitude,
        duration,
        interval,
        max_stacks: 1,
    }
}

fn link(n: u8, trigger: EffectTrigger) -> EffectLink {
    EffectLink {
        effect: id(n),
        trigger,
        mode: StackMode::Stack,
    }
}

// 敌人使用第二个无附加效果的技能，保证自身效果只由被测角色施放。
fn adventure(
    defs: Vec<EffectDef>,
    links: Vec<EffectLink>,
    victim_hp: u32,
    reward: bool,
) -> CombatSession {
    duel(defs, links, victim_hp, reward, true)
}

fn duel(
    defs: Vec<EffectDef>,
    links: Vec<EffectLink>,
    victim_hp: u32,
    reward: bool,
    interruptible: bool,
) -> CombatSession {
    let (map, zone) = map();
    let mut victim = fighter(2, [2800., 3500.]);
    victim.stats.max_hp = victim_hp;
    victim.skills = vec![id(91)];
    let mut enemy_skill = skill();
    enemy_skill.id = id(91);
    enemy_skill.interruptible = interruptible;
    let growth = GrowthTable::new(vec![
        LevelStep {
            xp: 0,
            bonus: StatBonus::default(),
        },
        LevelStep {
            xp: 10,
            bonus: StatBonus::default(),
        },
    ])
    .unwrap();
    let setup = ProgressionSetup {
        items: vec![],
        characters: vec![CharacterKit {
            actor: id(1),
            capacity: 2,
            growth,
            xp: 0,
            inventory: vec![],
            equipment: vec![],
        }],
        rewards: if reward {
            vec![DefeatReward {
                victim: id(2),
                xp: 10,
                loot: vec![],
            }]
        } else {
            vec![]
        },
        pickup_mm: 1000,
        gear_rules: BTreeMap::new(),
        remedy_cooldown: 0,
    };
    let abilities = AdventureRules {
        effects: defs.into_iter().map(|def| (def.id, def)).collect(),
        skills: [(
            id(90),
            SkillBehavior {
                projectile: None,
                effects: links,
            },
        )]
        .into(),
        ..Default::default()
    };
    CombatSession::start_adventure(
        &map,
        &zone,
        vec![fighter(1, [2000., 3500.]), victim],
        vec![skill(), enemy_skill],
        None,
        setup,
        abilities,
    )
    .unwrap()
}

fn enemy_strike() -> CombatCommand {
    CombatCommand {
        id: id(2),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(1),
            heading: -FRAC_PI_2,
        },
    }
}

fn active(frame: &CombatFrame, actor: u8, effect: u8) -> ActiveEffect {
    frame.adventure.effects[&id(actor)]
        .iter()
        .find(|row| row.effect == id(effect))
        .unwrap()
        .active
}

#[test]
#[ignore = "需同次 Core 快照"]
fn poison_starts_next_tick_pulses_and_expires() {
    let poison = effect(60, EffectKind::Poison, 3, 5, 2);
    let mut game = adventure(
        vec![poison],
        vec![link(60, EffectTrigger::OnHit)],
        100,
        false,
    );
    let hit = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(hit.movement.tick, 1);
    assert_eq!(hit.fighters[&id(2)].hp, 90);
    let state = active(hit, 2, 60);
    assert_eq!(
        (
            state.source,
            state.serial,
            state.starts,
            state.until,
            state.stacks
        ),
        (id(1), 1, 2, 7, 1)
    );
    for (tick, hp) in [(2, 90), (3, 87), (4, 87), (5, 84), (6, 84), (7, 84)] {
        let frame = step(&mut game, &[]);
        assert_eq!((frame.movement.tick, frame.fighters[&id(2)].hp), (tick, hp));
        if tick < 7 {
            assert!(active(frame, 2, 60).active(tick));
        }
    }
    assert!(
        game.frame()
            .adventure
            .effects
            .get(&id(2))
            .is_none_or(|rows| rows.iter().all(|row| row.effect != id(60))),
        "不含 until 的过期状态不能继续发布"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn poison_defeat_is_credited_to_the_applying_actor() {
    let poison = effect(60, EffectKind::Poison, 3, 5, 1);
    let mut game = adventure(vec![poison], vec![link(60, EffectTrigger::OnHit)], 16, true);
    let hit = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(hit.fighters[&id(2)].hp, 6);
    assert_eq!(step(&mut game, &[]).fighters[&id(2)].hp, 3);
    let defeated = step(&mut game, &[]);
    assert_eq!(defeated.fighters[&id(2)].hp, 0);
    let progress = defeated.progression.as_ref().unwrap();
    let receipt = &progress.settlements[&id(2)];
    assert_eq!(
        (receipt.killer, receipt.serial, receipt.xp_granted),
        (id(1), 1, 10)
    );
    assert_eq!(
        (
            progress.characters[&id(1)].xp,
            progress.characters[&id(1)].level
        ),
        (10, 2)
    );
    let again = step(&mut game, &[]);
    assert_eq!(again.progression.as_ref().unwrap().settlements.len(), 1);
    assert_eq!(
        again.progression.as_ref().unwrap().characters[&id(1)].xp,
        10
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn on_cast_healing_and_attack_gain_begin_next_tick_and_preview_is_pure() {
    let regen = effect(60, EffectKind::Regeneration, 5, 3, 1);
    let boost = effect(61, EffectKind::AttackUp, 7, 3, 0);
    let mut game = adventure(
        vec![regen, boost],
        vec![
            link(60, EffectTrigger::OnCast),
            link(61, EffectTrigger::OnCast),
        ],
        100,
        false,
    );
    assert_eq!(step(&mut game, &[enemy_strike()]).fighters[&id(1)].hp, 90);
    let before = game.frame().clone();
    let token = game.token();
    let commands = [strike(1, 2, FRAC_PI_2)];
    let preview = game.preview(token, &commands).unwrap();
    assert_eq!(game.frame(), &before, "预演不能提前施加状态或消耗本局");
    assert_eq!(game.token(), token);
    assert_eq!(game.preview(token, &commands).unwrap(), preview);
    let cast = game.step(token, &commands).unwrap();
    assert_eq!(cast, &preview);
    assert_eq!(
        (
            cast.movement.tick,
            cast.fighters[&id(1)].hp,
            cast.fighters[&id(2)].hp
        ),
        (2, 90, 90)
    );
    assert_eq!(
        (active(cast, 1, 60).starts, active(cast, 1, 60).until),
        (3, 6)
    );
    assert_eq!(
        (active(cast, 1, 61).starts, active(cast, 1, 61).until),
        (3, 6)
    );
    let next = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(
        (
            next.movement.tick,
            next.fighters[&id(1)].hp,
            next.fighters[&id(2)].hp
        ),
        (3, 95, 73),
        "恢复与攻击强化只从下一固定步生效"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn on_hit_stun_rejects_commands_for_the_active_window() {
    let stun = effect(60, EffectKind::Stun, 0, 2, 0);
    let mut game = adventure(vec![stun], vec![link(60, EffectTrigger::OnHit)], 100, false);
    let hit = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(
        (active(hit, 2, 60).starts, active(hit, 2, 60).until),
        (2, 4)
    );
    for tick in 2..=3 {
        let frame = step(&mut game, &[enemy_strike()]);
        assert_eq!(frame.movement.tick, tick);
        assert!(frame.events.iter().any(|event| matches!(event,
            CombatEvent::Refused { actor, reason: CombatRefusal::Stunned } if *actor == id(2))));
        assert_eq!(
            (
                frame.fighters[&id(2)].stamina,
                frame.fighters[&id(2)].serial
            ),
            (100, 0)
        );
        assert_eq!(frame.fighters[&id(1)].hp, 100);
    }
    let after = step(&mut game, &[enemy_strike()]);
    assert_eq!(after.movement.tick, 4);
    assert_eq!(
        (
            after.fighters[&id(2)].stamina,
            after.fighters[&id(2)].serial
        ),
        (95, 1)
    );
    assert_eq!(after.fighters[&id(1)].hp, 90);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn stacked_poison_caps_layers_and_keeps_original_pulse_phase() {
    let mut poison = effect(60, EffectKind::Poison, 3, 12, 4);
    poison.max_stacks = 3;
    let mut game = adventure(
        vec![poison],
        vec![link(60, EffectTrigger::OnHit)],
        1000,
        false,
    );
    for (tick, stacks) in [(1, 1), (2, 2), (3, 3), (4, 3)] {
        let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        assert_eq!(frame.movement.tick, tick);
        let rows = &frame.adventure.effects[&id(2)];
        let selected: Vec<_> = rows.iter().filter(|row| row.effect == id(60)).collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].active.stacks, stacks);
        assert_eq!(selected[0].active.starts, tick + 1);
        assert_eq!(selected[0].active.until, tick + 13);
        assert_eq!(selected[0].active.serial, tick);
        assert_eq!(selected[0].pulse_start, 2);
        assert_eq!(frame.fighters[&id(2)].hp, 1000 - 10 * tick as u32);
    }
    let pulse = step(&mut game, &[]);
    assert_eq!((pulse.movement.tick, pulse.fighters[&id(2)].hp), (5, 951));
    assert!(pulse.events.iter().any(|event| matches!(event,
        CombatEvent::Pulse { actor, effect, healing: false, amount: 9, .. }
            if *actor == id(2) && *effect == id(60))));
}

#[test]
#[ignore = "需同次 Core 快照"]
fn independent_poison_instances_have_separate_pulses() {
    let poison = effect(60, EffectKind::Poison, 4, 5, 2);
    let link = EffectLink {
        effect: id(60),
        trigger: EffectTrigger::OnHit,
        mode: StackMode::Independent,
    };
    let mut game = adventure(vec![poison], vec![link], 1000, false);
    step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    let second = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    let rows: Vec<_> = second.adventure.effects[&id(2)]
        .iter()
        .filter(|row| row.effect == id(60))
        .collect();
    assert_eq!(rows.len(), 2);
    let mut serials: Vec<_> = rows.iter().map(|row| row.active.serial).collect();
    serials.sort_unstable();
    assert_eq!(serials, [1, 2]);
    assert!(rows.iter().all(|row| row.active.stacks == 1));
    assert_eq!(second.fighters[&id(2)].hp, 980);
    for (tick, hp) in [(3, 976), (4, 972), (5, 968), (6, 964)] {
        let frame = step(&mut game, &[]);
        assert_eq!((frame.movement.tick, frame.fighters[&id(2)].hp), (tick, hp));
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn refresh_preserves_pulse_phase_but_replace_restarts_it() {
    for mode in [StackMode::Refresh, StackMode::Replace] {
        let poison = effect(60, EffectKind::Poison, 3, 6, 3);
        let link = EffectLink {
            effect: id(60),
            trigger: EffectTrigger::OnHit,
            mode,
        };
        let mut game = adventure(vec![poison], vec![link], 1000, false);
        step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        let reapplied = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        let rows: Vec<_> = reapplied.adventure.effects[&id(2)]
            .iter()
            .filter(|row| row.effect == id(60))
            .collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].active.starts,
                rows[0].active.until,
                rows[0].active.stacks
            ),
            (3, 9, 1)
        );
        if mode == StackMode::Refresh {
            assert_eq!((rows[0].pulse_start, rows[0].active.serial), (2, 1));
        } else {
            assert_eq!((rows[0].pulse_start, rows[0].active.serial), (3, 2));
        }
        assert_eq!(step(&mut game, &[]).fighters[&id(2)].hp, 980);
        let fourth = step(&mut game, &[]);
        assert_eq!(
            fourth.fighters[&id(2)].hp,
            if mode == StackMode::Refresh { 977 } else { 980 }
        );
        assert_eq!(step(&mut game, &[]).fighters[&id(2)].hp, 977);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn attack_rate_applies_after_flat_attack_increase() {
    let flat = effect(60, EffectKind::AttackUp, 10, 10, 0);
    let rate = effect(61, EffectKind::AttackRate, 5000, 10, 0);
    let mut game = adventure(
        vec![flat, rate],
        vec![
            link(60, EffectTrigger::OnCast),
            link(61, EffectTrigger::OnCast),
        ],
        1000,
        false,
    );
    let cast = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(cast.fighters[&id(2)].hp, 990);
    let empowered = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(
        empowered.fighters[&id(2)].hp,
        960,
        "(10 基础 + 10 加值) × 1.5 应为 30"
    );
    assert!(empowered.events.iter().any(|event| matches!(event,
        CombatEvent::Contact { actor, target, result: CombatContact::Hit, damage: 30, .. }
            if *actor == id(1) && *target == id(2))));
}

#[test]
#[ignore = "需同次 Core 快照"]
fn weaken_and_armor_break_clamp_attack_and_defense_without_underflow() {
    let (map, zone) = map();
    let kit = |actor, equipment| CharacterKit {
        actor,
        capacity: 2,
        growth: GrowthTable::new(vec![LevelStep {
            xp: 0,
            bonus: StatBonus::default(),
        }])
        .unwrap(),
        xp: 0,
        inventory: vec![],
        equipment,
    };
    let armor = ItemDef {
        id: id(50),
        stack_limit: 1,
        kind: ItemKind::Gear {
            slot: GearSlot::Armor,
            bonus: StatBonus {
                defense: 20,
                ..Default::default()
            },
        },
    };
    let setup = ProgressionSetup {
        items: vec![armor],
        characters: vec![kit(id(1), vec![]), kit(id(2), vec![id(50)])],
        rewards: vec![],
        pickup_mm: 1000,
        gear_rules: BTreeMap::new(),
        remedy_cooldown: 0,
    };
    let weaken = effect(60, EffectKind::Weaken, 100_000, 5, 0);
    let broken = effect(61, EffectKind::ArmorBreak, 100_000, 5, 0);
    let rules = AdventureRules {
        effects: [(weaken.id, weaken), (broken.id, broken)].into(),
        skills: [(
            id(90),
            SkillBehavior {
                projectile: None,
                effects: vec![
                    link(60, EffectTrigger::OnHit),
                    link(61, EffectTrigger::OnHit),
                ],
            },
        )]
        .into(),
        ..Default::default()
    };
    let mut victim = fighter(2, [2800., 3500.]);
    victim.skills = vec![id(91)];
    let mut reply = skill();
    reply.id = id(91);
    let mut game = CombatSession::start_adventure(
        &map,
        &zone,
        vec![fighter(1, [2000., 3500.]), victim],
        vec![skill(), reply],
        None,
        setup,
        rules,
    )
    .unwrap();
    let hit = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(
        hit.fighters[&id(2)].hp,
        99,
        "20 防御对 10 攻击仍保留最小伤害 1"
    );
    assert_eq!(
        (active(hit, 2, 60).starts, active(hit, 2, 61).starts),
        (2, 2)
    );
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2), enemy_strike()]);
    assert_eq!(
        (frame.fighters[&id(1)].hp, frame.fighters[&id(2)].hp),
        (99, 89)
    );
    assert!(frame.events.iter().any(|event| matches!(event,
        CombatEvent::Contact { actor, target, result: CombatContact::Hit, damage: 1, .. }
            if *actor == id(2) && *target == id(1))));
    assert!(frame.events.iter().any(|event| matches!(event,
        CombatEvent::Contact { actor, target, result: CombatContact::Hit, damage: 10, .. }
            if *actor == id(1) && *target == id(2))));
}

#[test]
#[ignore = "需同次 Core 快照"]
fn expired_uninterruptible_action_does_not_absorb_next_ticks_stun() {
    let mut g = duel(
        vec![effect(60, EffectKind::Stun, 0, 1, 0)],
        vec![link(60, EffectTrigger::OnHit)],
        100,
        false,
        false,
    );
    let f = step(&mut g, &[strike(1, 2, FRAC_PI_2), enemy_strike()]);
    assert_eq!(f.fighters[&id(2)].serial, 1);
    let f = step(&mut g, &[enemy_strike()]);
    assert!(f.events.contains(&CombatEvent::Refused {
        actor: id(2),
        reason: CombatRefusal::Stunned
    }));
    let f = step(&mut g, &[enemy_strike()]);
    assert_eq!(f.fighters[&id(2)].serial, 2);
}
