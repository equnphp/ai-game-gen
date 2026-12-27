//! 从同一次 Core 地图快照推进完整战斗，交叉检查物品、运动、结算与候选发布。
use super::{combat_fixture::*, *};
use std::f64::consts::FRAC_PI_2 as EAST;

fn grant(n: u8, count: u32) -> ItemGrant {
    ItemGrant { item: id(n), count }
}
fn give(actor: u8, order: InventoryOrder) -> CombatCommand {
    CombatCommand {
        id: id(actor),
        order: CombatOrder::Item(order),
    }
}
fn state(f: &CombatFrame) -> &ProgressFrame {
    f.progression.as_deref().unwrap()
}
fn row(n: u8) -> CharacterKit {
    let growth = GrowthTable::new(vec![
        LevelStep {
            xp: 0,
            bonus: StatBonus::default(),
        },
        LevelStep {
            xp: 10,
            bonus: StatBonus {
                attack: 3,
                max_hp: 20,
                ..Default::default()
            },
        },
    ])
    .unwrap();
    CharacterKit {
        actor: id(n),
        capacity: 2,
        growth,
        xp: 0,
        inventory: vec![],
        equipment: vec![],
    }
}
fn setup(loot: Vec<ItemGrant>) -> ProgressionSetup {
    let gear = |n, slot, attack, defense| ItemDef {
        id: id(n),
        stack_limit: 1,
        kind: ItemKind::Gear {
            slot,
            bonus: StatBonus {
                attack,
                defense,
                max_stamina: 30,
                ..Default::default()
            },
        },
    };
    ProgressionSetup {
        items: vec![
            gear(30, GearSlot::Weapon, 8, 0),
            gear(31, GearSlot::Armor, 0, 5),
            ItemDef {
                id: id(32),
                stack_limit: 5,
                kind: ItemKind::Material,
            },
            ItemDef {
                id: id(33),
                stack_limit: 1,
                kind: ItemKind::Key,
            },
            ItemDef {
                id: id(34),
                stack_limit: 4,
                kind: ItemKind::Remedy {
                    hp: 5,
                    stamina: 100,
                },
            },
        ],
        characters: vec![row(1), row(2)],
        rewards: vec![DefeatReward {
            victim: id(3),
            xp: 10,
            loot,
        }],
        pickup_mm: 1000,
        gear_rules: [(
            id(30),
            GearRule {
                min_level: 2,
                reach_mm: 400,
                stamina_discount: 3,
            },
        )]
        .into(),
        remedy_cooldown: 8,
    }
}
fn play(conf: ProgressionSetup, x: [f64; 3], z: f64, s: MeleeSkill) -> CombatSession {
    let (map, zone) = map();
    let mut target = fighter(3, [x[2], z]);
    target.stats.max_hp = 10;
    CombatSession::start_with_progression(
        &map,
        &zone,
        vec![fighter(2, [x[1], z]), target, fighter(1, [x[0], z])],
        vec![s],
        None,
        conf,
    )
    .unwrap()
}

#[test]
#[ignore = "需同次 Core 快照"]
fn defeat_pick_equip_reach_and_use_recovery_without_resource_reset() {
    let mut conf = setup(vec![grant(30, 1)]);
    conf.characters[0].inventory.push(grant(34, 1));
    conf.characters[1].equipment.push(id(31));
    let mut s = skill();
    s.cooldown = 3;
    let mut g = play(conf, [2500., 3900., 1500.], 3500., s);
    let f = step(&mut g, &[strike(1, 3, -EAST)]);
    let st = state(f);
    let receipt = st.settlements[&id(3)];
    assert_eq!(
        (
            receipt.killer,
            receipt.damage,
            receipt.serial,
            receipt.xp_granted,
            receipt.drops
        ),
        (id(1), 10, 1, 10, 1)
    );
    let drop = ReceiptId {
        ordinal: 1,
        ..receipt.id
    };
    assert_eq!(st.ground[&drop].position, [1500., 3500.]);
    assert_eq!(
        (f.fighters[&id(1)].hp, st.characters[&id(1)].derived.max_hp),
        (100, 120)
    );
    let pick = give(1, InventoryOrder::Pickup(drop));
    let token = g.token();
    let preview = g.preview(token, std::slice::from_ref(&pick)).unwrap();
    assert_eq!(state(g.frame()).ground.len(), 1);
    assert_eq!(g.step(token, &[pick]).unwrap(), &preview);
    let weapon = state(g.frame()).characters[&id(1)].slots[1].unwrap();
    assert_eq!(weapon.id.receipt, drop);
    let f = step(&mut g, &[give(1, InventoryOrder::Equip(weapon.id))]);
    let c = &state(f).characters[&id(1)];
    assert_eq!((c.derived.attack, c.derived.max_stamina), (11, 130));
    assert_eq!(f.fighters[&id(1)].stamina, 95);
    assert_eq!(f.fighters[&id(1)].ready_at[&id(90)], 4);
    let potion = c.slots[0].unwrap().id;
    let f = step(&mut g, &[strike(1, 2, EAST)]);
    let a = f.fighters[&id(1)].action.unwrap();
    assert_eq!((a.power, a.reach_mm), (21, 900));
    assert_eq!(
        (f.fighters[&id(1)].stamina, f.fighters[&id(2)].hp),
        (93, 84)
    );
    let consume = give(1, InventoryOrder::Use(potion));
    let before = g.frame().clone();
    let token = g.token();
    for _ in 0..2 {
        let f = g.preview(token, std::slice::from_ref(&consume)).unwrap();
        assert_eq!(
            (f.fighters[&id(1)].stamina, f.fighters[&id(1)].hp),
            (130, 105)
        );
        assert_eq!(g.frame(), &before);
    }
    let f = step(&mut g, &[consume]);
    let used = state(f).ledger.back().unwrap();
    assert_eq!((used.healed, used.recovered), (5, 37));
    let f = step(
        &mut g,
        &[give(1, InventoryOrder::Unequip(GearSlot::Weapon))],
    );
    assert_eq!(f.fighters[&id(1)].stamina, 100);
    let f = step(&mut g, &[give(1, InventoryOrder::Equip(weapon.id))]);
    assert_eq!(f.fighters[&id(1)].stamina, 100);
    assert_eq!(state(f).characters[&id(1)].remedy_ready_at, 13);
    println!("GG_KIT_PLAY level=2 reach=900 damage=16 paid=2 heal=5 stamina=93,130,100,100");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn drop_competition_uses_first_eligible_without_partial_transfer() {
    let mut conf = setup(vec![grant(32, 2), grant(33, 1)]);
    conf.characters[0].capacity = 1;
    conf.characters[0].inventory.push(grant(32, 4));
    let mut g = play(conf, [2500., 4500., 3500.], 3500., skill());
    let f = step(&mut g, &[strike(1, 3, EAST)]);
    let mut keys = state(f).ground.keys().copied();
    let first = keys.next().unwrap();
    let last = keys.next().unwrap();
    let take = |n, key| give(n, InventoryOrder::Pickup(key));
    let f = step(&mut g, &[take(1, first)]);
    assert!(f.events.contains(&CombatEvent::Refused {
        actor: id(1),
        reason: CombatRefusal::Item(ItemError::Full)
    }));
    assert_eq!(state(f).ground[&first].grant.count, 2);
    let stack = state(f).characters[&id(1)].slots[0].unwrap();
    assert_eq!(stack.count, 4);
    let f = step(&mut g, &[take(2, first), take(1, first)]);
    assert_eq!(state(f).characters[&id(1)].slots[0], Some(stack));
    assert_eq!(state(f).characters[&id(2)].slots[0].unwrap().count, 2);
    step(
        &mut g,
        &[give(
            1,
            InventoryOrder::Discard {
                stack: stack.id,
                count: 4,
            },
        )],
    );
    let f = step(&mut g, &[take(2, last), take(1, last)]);
    assert!(state(f).ground.is_empty());
    assert_eq!(state(f).characters[&id(1)].slots[0].unwrap().item, id(33));
    assert!(state(f).characters[&id(2)].slots[1].is_none());
    let after = state(f).clone();
    let f = step(&mut g, &[take(2, first), take(1, last)]);
    assert_eq!(&after, state(f));
    println!("GG_KIT_LOOT full_kept=2 first=2 tie=1 duplicate=0");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn line_of_sight_and_range_are_both_required() {
    for (x, z) in [
        ([5500., 7500., 6500.], 1500.),
        ([2499., 4500., 3500.], 3500.),
    ] {
        let mut g = play(setup(vec![grant(33, 1)]), x, z, skill());
        let f = step(&mut g, &[strike(2, 3, -EAST)]);
        let drop = *state(f).ground.keys().next().unwrap();
        let f = step(&mut g, &[give(1, InventoryOrder::Pickup(drop))]);
        assert!(f.events.contains(&CombatEvent::Refused {
            actor: id(1),
            reason: CombatRefusal::Item(ItemError::OutOfReach)
        }));
        assert!(state(f).ground.contains_key(&drop));
        let f = step(&mut g, &[give(2, InventoryOrder::Pickup(drop))]);
        assert!(state(f).ground.is_empty());
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn partial_stacks_merge_before_free_slots_and_illegal_batches_roll_back() {
    let mut conf = setup(vec![grant(32, 5)]);
    conf.characters[0].capacity = 3;
    conf.characters[0].inventory.push(grant(32, 13));
    let mut g = play(conf, [2500., 4500., 3500.], 3500., skill());
    let f = step(&mut g, &[strike(1, 3, EAST)]);
    let orig = state(f).characters[&id(1)].slots.clone();
    let drop = *state(f).ground.keys().next().unwrap();
    for (index, count) in [(0, 5), (1, 2)] {
        step(
            &mut g,
            &[give(
                1,
                InventoryOrder::Discard {
                    stack: orig[index].unwrap().id,
                    count,
                },
            )],
        );
    }
    let take = give(1, InventoryOrder::Pickup(drop));
    let saved = g.frame().clone();
    let token = g.token();
    let mut foreign = drop;
    foreign.run = Uuid::nil();
    for bad in [
        vec![take.clone(), take.clone()],
        vec![take.clone(), give(2, InventoryOrder::Pickup(foreign))],
        vec![take.clone(), strike(2, 1, f64::NAN)],
    ] {
        assert!(g.step(token, &bad).is_err());
        assert_eq!(g.frame(), &saved);
    }
    let f = g.step(token, &[take]).unwrap();
    let slots = &state(f).characters[&id(1)].slots;
    assert!(slots[0].is_some());
    assert_eq!(
        (
            slots[0].unwrap().count,
            slots[1].unwrap().count,
            slots[2].unwrap().count
        ),
        (1, 5, 5)
    );
    for i in 1..3 {
        assert_eq!(slots[i].unwrap().id, orig[i].unwrap().id)
    }
    let saved = f.clone();
    assert!(g.step(token, &[]).is_err());
    assert_eq!(g.frame(), &saved);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn compare_same_guard_with_weapon_armor_and_level() {
    let (map, zone) = map();
    let mut rows = Vec::new();
    for (weapon, armor, levelled) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, true, true),
    ] {
        let mut conf = setup(vec![]);
        conf.rewards.clear();
        conf.gear_rules.get_mut(&id(30)).unwrap().min_level = 1;
        if weapon {
            conf.characters[0].equipment.push(id(30))
        }
        if armor {
            conf.characters[0].equipment.push(id(31))
        }
        if levelled {
            conf.characters[0].xp = 10
        }
        let home = [3500., 3500.];
        let mut guard = fighter(2, home);
        guard.member.behavior = CrowdBehavior::Guard {
            patrol: Patrol::new(vec![home], 0, 6000, 900, 12).unwrap(),
            target: Some(id(1)),
        };
        guard.automatic = Some(id(90));
        let mut g = CombatSession::start_with_progression(
            &map,
            &zone,
            vec![guard, fighter(1, [2500., 3500.])],
            vec![skill()],
            None,
            conf,
        )
        .unwrap();
        // 自动守卫可使用初始装配和等级，外部无法替它发出物品命令。
        assert!(
            g.preview(
                g.token(),
                &[give(2, InventoryOrder::Unequip(GearSlot::Weapon))]
            )
            .is_err()
        );
        let f = step(&mut g, &[strike(1, 2, EAST)]);
        rows.push((100 - f.fighters[&id(2)].hp, f.fighters[&id(1)].hp));
    }
    assert_eq!(rows, [(10, 90), (18, 90), (10, 95), (13, 110), (21, 115)]);
    println!("GG_KIT_GUARD damage_and_hp={rows:?}");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn potion_applies_before_lethal_hit_and_never_after_death() {
    let mut conf = setup(vec![]);
    conf.characters[0].inventory = vec![grant(34, 2)];
    let (map, zone) = map();
    let mut rival = fighter(2, [3500., 3500.]);
    rival.skills.push(id(91));
    let heavy = MeleeSkill {
        id: id(91),
        damage: 100,
        ..skill()
    };
    let mut g = CombatSession::start_with_progression(
        &map,
        &zone,
        vec![
            fighter(1, [2500., 3500.]),
            rival,
            fighter(3, [4500., 3500.]),
        ],
        vec![skill(), heavy],
        None,
        conf,
    )
    .unwrap();
    let f = step(&mut g, &[strike(2, 1, -EAST)]);
    let potion = state(f).characters[&id(1)].slots[0].unwrap().id;
    let use_it = give(1, InventoryOrder::Use(potion));
    let hit = CombatCommand {
        id: id(2),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(1),
            heading: -EAST,
        },
    };
    let token = g.token();
    assert!(
        g.step(token, &[use_it.clone(), strike(1, 2, EAST), hit.clone()])
            .is_err()
    );
    let f = g.step(token, &[hit, use_it.clone()]).unwrap();
    assert_eq!(f.fighters[&id(1)].hp, 0);
    assert_eq!(state(f).ledger.back().unwrap().healed, 5);
    assert_eq!(state(f).characters[&id(1)].slots[0].unwrap().count, 1);
    let state_after = state(f).clone();
    let f = step(&mut g, &[use_it]);
    assert!(f.events.contains(&CombatEvent::Refused {
        actor: id(1),
        reason: CombatRefusal::Dead
    }));
    assert_eq!(state(f), &state_after);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn locked_strike_rejects_swaps_and_other_peoples_equipment() {
    let mut conf = setup(vec![]);
    conf.characters[0].inventory.push(grant(31, 1));
    conf.characters[0].xp = 10;
    conf.characters[0].equipment.push(id(30));
    let s = MeleeSkill {
        windup: 2,
        active: 2,
        recovery: 1,
        ..skill()
    };
    let mut g = play(conf, [2500., 3500., 4500.], 3500., s);
    let armor = state(g.frame()).characters[&id(1)].slots[0].unwrap().id;
    let f = step(
        &mut g,
        &[strike(1, 2, EAST), give(2, InventoryOrder::Equip(armor))],
    );
    assert!(f.events.contains(&CombatEvent::Refused {
        actor: id(2),
        reason: CombatRefusal::Item(ItemError::Missing)
    }));
    let swap = give(1, InventoryOrder::Unequip(GearSlot::Weapon));
    for hp in [100, 79, 79, 79] {
        let f = step(&mut g, std::slice::from_ref(&swap));
        assert!(f.events.contains(&CombatEvent::Refused {
            actor: id(1),
            reason: CombatRefusal::Busy
        }));
        assert_eq!(f.fighters[&id(2)].hp, hp);
        assert!(state(f).ledger.is_empty());
    }
    let f = step(&mut g, &[swap]);
    assert!(state(f).characters[&id(1)].equipped.is_empty());
    assert_eq!(f.fighters[&id(1)].stamina, 100);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn armor_on_this_step_applies_before_hit_and_protection_keeps_zero_damage() {
    let mut conf = setup(vec![]);
    conf.characters[1].inventory.push(grant(31, 1));
    let ItemKind::Gear { ref mut bonus, .. } = conf.items[1].kind else {
        unreachable!()
    };
    bonus.defense = 1_000_000;
    let (map, zone) = map();
    let mut b = fighter(2, [3500., 3500.]);
    b.stats.protection_ticks = 1;
    let mut g = CombatSession::start_with_progression(
        &map,
        &zone,
        vec![fighter(1, [2500., 3500.]), b, fighter(3, [4500., 3500.])],
        vec![skill()],
        None,
        conf,
    )
    .unwrap();
    let armor = state(g.frame()).characters[&id(2)].slots[0].unwrap().id;
    let f = step(
        &mut g,
        &[strike(1, 2, EAST), give(2, InventoryOrder::Equip(armor))],
    );
    assert_eq!(f.fighters[&id(2)].hp, 99);
    let f = step(&mut g, &[strike(1, 2, EAST)]);
    assert_eq!(f.fighters[&id(2)].hp, 99);
    let f = step(&mut g, &[strike(1, 2, EAST), defend(2, -EAST)]);
    assert_eq!(f.fighters[&id(2)].hp, 99);
    assert_eq!(f.fighters[&id(2)].stamina, 90);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn guard_validates_effective_stamina_and_reach_before_publication() {
    let (map, zone) = map();
    let new_game = |stop, cost, armed| {
        let mut conf = setup(vec![]);
        conf.rewards.clear();
        let home = [3900., 3500.];
        let mut guard = fighter(2, home);
        guard.member.behavior = CrowdBehavior::Guard {
            patrol: Patrol::new(vec![home], 0, 6000, stop, 12).unwrap(),
            target: Some(id(1)),
        };
        guard.automatic = Some(id(90));
        conf.characters[1].xp = 10;
        if armed {
            conf.characters[1].equipment.push(id(30));
        }
        CombatSession::start_with_progression(
            &map,
            &zone,
            vec![guard, fighter(1, [2500., 3500.])],
            vec![MeleeSkill {
                stamina: cost,
                ..skill()
            }],
            None,
            conf,
        )
    };
    // 双方半径各 300，技能 500，武器加 400。武器提高体力上限 30、减免消耗 3。
    assert!(new_game(1501, 133, true).is_err());
    assert!(new_game(1500, 134, true).is_err());
    assert!(new_game(1500, 100, false).is_err());
    let mut g = new_game(1500, 133, true).unwrap();
    let f = step(&mut g, &[]);
    assert_eq!(f.fighters[&id(1)].hp, 79);
    assert_eq!(f.fighters[&id(2)].stamina, 0);
}
