use super::{combat_fixture::*, *};
use std::collections::BTreeMap;
use uuid::Uuid;

fn growth_table() -> GrowthTable {
    GrowthTable::new(vec![
        LevelStep {
            xp: 0,
            bonus: StatBonus::default(),
        },
        LevelStep {
            xp: 100,
            bonus: StatBonus::default(),
        },
    ])
    .unwrap()
}

fn item(n: u8, limit: u32, kind: ItemKind) -> ItemDef {
    ItemDef {
        id: id(n),
        stack_limit: limit,
        kind,
    }
}

fn gear(n: u8) -> ItemDef {
    item(
        n,
        1,
        ItemKind::Gear {
            slot: GearSlot::Weapon,
            bonus: StatBonus::default(),
        },
    )
}

fn make_game(
    items: Vec<ItemDef>,
    capacity: u16,
    inventory: Vec<ItemGrant>,
    equipment: Vec<Uuid>,
    gear_rules: BTreeMap<Uuid, GearRule>,
    remedy_cooldown: u32,
) -> CombatSession {
    let (map, zone) = map();
    let setup = ProgressionSetup {
        items,
        characters: vec![CharacterKit {
            actor: id(1),
            capacity,
            growth: growth_table(),
            xp: 0,
            inventory,
            equipment,
        }],
        rewards: vec![],
        pickup_mm: 1000,
        gear_rules,
        remedy_cooldown,
    };
    CombatSession::start_with_progression(
        &map,
        &zone,
        vec![fighter(1, [2800., 3500.]), fighter(2, [2000., 3500.])],
        vec![skill()],
        None,
        setup,
    )
    .unwrap()
}

fn grant(n: u8, count: u32) -> ItemGrant {
    ItemGrant { item: id(n), count }
}

fn command(order: InventoryOrder) -> CombatCommand {
    CombatCommand {
        id: id(1),
        order: CombatOrder::Item(order),
    }
}

fn character(game: &CombatSession) -> &CharacterState {
    &game.frame().progression.as_ref().unwrap().characters[&id(1)]
}

fn stack(game: &CombatSession, item: Uuid) -> StackId {
    character(game)
        .slots
        .iter()
        .flatten()
        .find(|stack| stack.item == item)
        .unwrap()
        .id
}

macro_rules! refused {
    ($frame:expr, $reason:ident) => {
        assert!($frame.events.iter().any(|event| matches!(event,
            CombatEvent::Refused { actor, reason: CombatRefusal::Item(ItemError::$reason) } if *actor == id(1)
        )), "缺少预期物品拒绝回执：{}", stringify!($reason));
    };
}

#[test]
#[ignore = "需同次 Core 快照"]
fn full_bag_swaps_equipment_without_changing_stack_identity() {
    let mut game = make_game(
        vec![gear(20), gear(21), item(22, 99, ItemKind::Material)],
        2,
        vec![grant(21, 1), grant(22, 1)],
        vec![id(20)],
        BTreeMap::new(),
        0,
    );
    let equipped_a = character(&game).equipped[&GearSlot::Weapon];
    assert_eq!(equipped_a.item, id(20));
    let b = stack(&game, id(21));
    assert!(character(&game).slots.iter().all(Option::is_some));

    let before_slots = character(&game).slots.clone();
    let before_equipped = character(&game).equipped.clone();
    let frame = step(
        &mut game,
        &[command(InventoryOrder::Unequip(GearSlot::Weapon))],
    );
    refused!(frame, Full);
    assert_eq!(character(&game).slots, before_slots);
    assert_eq!(character(&game).equipped, before_equipped);

    step(&mut game, &[command(InventoryOrder::Equip(b))]);
    assert_eq!(character(&game).equipped[&GearSlot::Weapon].id, b);
    assert_eq!(stack(&game, id(20)), equipped_a.id);
    assert!(character(&game).slots.iter().all(Option::is_some));
    step(&mut game, &[command(InventoryOrder::Equip(equipped_a.id))]);
    assert_eq!(
        character(&game).equipped[&GearSlot::Weapon].id,
        equipped_a.id
    );
    assert_eq!(stack(&game, id(21)), b);
    assert!(character(&game).slots.iter().all(Option::is_some));
}

#[test]
#[ignore = "需同次 Core 快照"]
fn equipment_level_requirement_rejects_without_losing_item() {
    let mut rules = BTreeMap::new();
    rules.insert(
        id(20),
        GearRule {
            min_level: 2,
            reach_mm: 500,
            stamina_discount: 0,
        },
    );
    let mut game = make_game(vec![gear(20)], 1, vec![grant(20, 1)], vec![], rules, 0);
    assert_eq!(character(&game).level, 1);
    let equipment = stack(&game, id(20));
    let frame = step(&mut game, &[command(InventoryOrder::Equip(equipment))]);
    refused!(frame, LevelRequired);
    assert_eq!(stack(&game, id(20)), equipment);
    assert!(character(&game).equipped.is_empty());
}

#[test]
#[ignore = "需同次 Core 快照"]
fn remedy_checks_actual_health_consumption_and_tick_cooldown() {
    let mut game = make_game(
        vec![item(30, 5, ItemKind::Remedy { hp: 20, stamina: 0 })],
        1,
        vec![grant(30, 3)],
        vec![],
        BTreeMap::new(),
        10,
    );
    let potion = stack(&game, id(30));
    let full = step(&mut game, &[command(InventoryOrder::Use(potion))]);
    refused!(full, NoEffect);
    assert_eq!(
        character(&game)
            .slots
            .iter()
            .flatten()
            .next()
            .unwrap()
            .count,
        3
    );
    assert_eq!(game.frame().fighters[&id(1)].hp, 100);

    step(&mut game, &[strike(2, 1, std::f64::consts::FRAC_PI_2)]);
    assert_eq!(game.frame().fighters[&id(1)].hp, 90);
    let used = step(&mut game, &[command(InventoryOrder::Use(potion))]);
    let used_tick = used.movement.tick;
    assert_eq!(used.fighters[&id(1)].hp, 100);
    assert_eq!(character(&game).remedy_ready_at, used_tick + 10);
    assert_eq!(
        character(&game)
            .slots
            .iter()
            .flatten()
            .next()
            .unwrap()
            .count,
        2
    );
    step(&mut game, &[strike(2, 1, std::f64::consts::FRAC_PI_2)]);
    assert_eq!(game.frame().fighters[&id(1)].hp, 90);
    let refused_frame = step(&mut game, &[command(InventoryOrder::Use(potion))]);
    refused!(refused_frame, Cooldown);
    assert_eq!(game.frame().fighters[&id(1)].hp, 90);
    assert_eq!(
        character(&game)
            .slots
            .iter()
            .flatten()
            .next()
            .unwrap()
            .count,
        2
    );
    while game.frame().movement.tick + 1 < used_tick + 10 {
        step(&mut game, &[]);
    }
    let ready = step(&mut game, &[command(InventoryOrder::Use(potion))]);
    assert_eq!(ready.movement.tick, used_tick + 10);
    assert_eq!(ready.fighters[&id(1)].hp, 100);
    assert_eq!(
        character(&game)
            .slots
            .iter()
            .flatten()
            .next()
            .unwrap()
            .count,
        1
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn protected_key_cannot_be_discarded() {
    let mut game = make_game(
        vec![item(40, 1, ItemKind::Key)],
        1,
        vec![grant(40, 1)],
        vec![],
        BTreeMap::new(),
        0,
    );
    let key = stack(&game, id(40));
    let frame = step(
        &mut game,
        &[command(InventoryOrder::Discard {
            stack: key,
            count: 1,
        })],
    );
    refused!(frame, KeyProtected);
    assert_eq!(stack(&game, id(40)), key);
    assert_eq!(
        character(&game)
            .slots
            .iter()
            .flatten()
            .next()
            .unwrap()
            .count,
        1
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn same_material_is_split_into_distinct_bounded_stacks() {
    let mut game = make_game(
        vec![item(50, 3, ItemKind::Material)],
        3,
        vec![grant(50, 8)],
        vec![],
        BTreeMap::new(),
        0,
    );
    let stacks: Vec<_> = character(&game).slots.iter().flatten().copied().collect();
    assert_eq!(stacks.len(), 3);
    assert!(stacks.iter().all(|stack| stack.item == id(50)));
    assert_ne!(stacks[0].id, stacks[1].id);
    assert_ne!(stacks[0].id, stacks[2].id);
    assert_ne!(stacks[1].id, stacks[2].id);
    let mut counts: Vec<_> = stacks.iter().map(|stack| stack.count).collect();
    counts.sort_unstable();
    assert_eq!(counts, [2, 3, 3]);
    let full = stacks.iter().find(|stack| stack.count == 3).unwrap().id;
    step(
        &mut game,
        &[command(InventoryOrder::Discard {
            stack: full,
            count: 1,
        })],
    );
    let remaining = character(&game)
        .slots
        .iter()
        .flatten()
        .find(|stack| stack.id == full)
        .unwrap();
    assert_eq!(remaining.item, id(50));
    assert_eq!(remaining.count, 2);
    assert_eq!(
        character(&game)
            .slots
            .iter()
            .flatten()
            .map(|stack| stack.count)
            .sum::<u32>(),
        7
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn progression_setup_rejects_invalid_bindings_and_capacity() {
    // 每个负例只修改同一份合法配置中的一个条件，避免失败由其他字段掩盖。
    let (map, zone) = map();
    let base = ProgressionSetup {
        items: vec![gear(20), item(21, 3, ItemKind::Material)],
        characters: vec![CharacterKit {
            actor: id(1),
            capacity: 2,
            growth: growth_table(),
            xp: 0,
            inventory: vec![grant(21, 1)],
            equipment: vec![],
        }],
        rewards: vec![DefeatReward {
            victim: id(2),
            xp: 1,
            loot: vec![grant(21, 3)],
        }],
        pickup_mm: 1000,
        gear_rules: BTreeMap::new(),
        remedy_cooldown: 10,
    };
    let start = |setup| {
        CombatSession::start_with_progression(
            &map,
            &zone,
            vec![fighter(1, [2800., 3500.]), fighter(2, [2000., 3500.])],
            vec![skill()],
            None,
            setup,
        )
    };
    assert!(start(base.clone()).is_ok());
    let mut edge = base.clone();
    edge.rewards[0].loot = vec![grant(21, 6); 32];
    assert!(start(edge).is_ok(), "单行恰好装满空包及 32 行应可配置");

    let mut cases = Vec::new();
    let mut c = base.clone();
    c.items.push(c.items[0]);
    cases.push(("重复物品", c));
    let mut c = base.clone();
    c.characters.push(c.characters[0].clone());
    cases.push(("重复角色配置", c));
    let mut c = base.clone();
    c.rewards.push(c.rewards[0].clone());
    cases.push(("重复被击败奖励", c));
    let mut c = base.clone();
    c.characters[0].actor = id(99);
    cases.push(("角色不在参战名单", c));
    let mut c = base.clone();
    c.rewards[0].victim = id(99);
    cases.push(("奖励目标不在参战名单", c));
    let mut c = base.clone();
    c.characters[0].inventory[0] = grant(99, 1);
    cases.push(("初始背包引用未知物品", c));
    let mut c = base.clone();
    c.characters[0].equipment = vec![id(99)];
    cases.push(("初始装备引用未知物品", c));
    let mut c = base.clone();
    c.characters[0].equipment = vec![id(21)];
    cases.push(("材料不能作为装备", c));
    let mut c = base.clone();
    c.characters[0].equipment = vec![id(20), id(20)];
    cases.push(("同一装备槽重复配置", c));
    let mut c = base.clone();
    c.characters[0].xp = 101;
    cases.push(("经验超过成长表上界", c));
    let mut c = base.clone();
    c.characters[0].capacity = 1;
    c.characters[0].inventory = vec![grant(21, 4)];
    c.rewards.clear();
    cases.push(("初始物品超过背包容量", c));
    let mut c = base.clone();
    c.rewards[0].loot = vec![grant(21, 7)];
    cases.push(("单行掉落超过空包容量", c));
    let mut c = base.clone();
    c.rewards[0].loot = vec![grant(21, 1); 33];
    cases.push(("单个奖励超过 32 行", c));
    let mut c = base.clone();
    c.rewards[0].loot = vec![grant(21, 0)];
    cases.push(("掉落数量为零", c));
    let mut c = base.clone();
    c.rewards[0].loot = vec![grant(99, 1)];
    cases.push(("掉落引用未知物品", c));
    let mut c = base.clone();
    c.gear_rules.insert(
        id(21),
        GearRule {
            min_level: 1,
            reach_mm: 0,
            stamina_discount: 0,
        },
    );
    cases.push(("装备规则引用材料", c));
    let mut c = base.clone();
    c.pickup_mm = 0;
    cases.push(("拾取距离为零", c));
    let mut c = base.clone();
    c.remedy_cooldown = 3601;
    cases.push(("药品冷却超上界", c));
    for (reason, config) in cases {
        assert!(start(config).is_err(), "非法启动配置未拒绝：{reason}");
    }
}
