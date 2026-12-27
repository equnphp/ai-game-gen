//! 同一角色在两个独立战斗区反复进出，按磁盘实档而非内存快照验证。
use super::{adventure_id as id, recipe::Recipe, resume_tests::TempRoot, *};
fn command(g: &mut AdventureWorld, order: CombatOrder) {
    g.step(&[CombatCommand { id: id(1), order }]).unwrap();
}
fn walk(g: &mut AdventureWorld, x: f64) {
    command(g, CombatOrder::Move(CrowdBehavior::MoveTo([x, 4500.])));
    for _ in 0..2400 {
        g.step(&[]).unwrap();
        if (g.frame().movement.members[&id(1)].position[0] - x).abs() < 80. {
            return;
        }
    }
    panic!(
        "未到出口 {x} {:?}",
        g.frame().movement.members[&id(1)].position
    )
}
fn fight(g: &mut AdventureWorld) {
    let target = id(2 + g.active() as u8);
    let hp = g.frame().fighters[&target].hp;
    assert!(hp > 0);
    command(
        g,
        CombatOrder::Strike {
            skill: id(91),
            target,
            heading: std::f64::consts::FRAC_PI_2,
        },
    );
    assert!(g.checkpoint(None).is_err());
    // 预留飞行时间及最多十二个半秒毒伤周期。
    for _ in 0..410 {
        g.step(&[]).unwrap();
        if g.frame().fighters[&target].hp == 0 {
            break;
        }
    }
    assert_eq!(g.frame().fighters[&target].hp, 0);
}
#[test]
fn adventure_cross_reopen_return() {
    let root = TempRoot::new();
    let r = Recipe::default();
    let open = || AdventureWorld::open(Some(&root.0), "test-project/branch/1", &r).unwrap();
    let mut g = open();
    command(&mut g, CombatOrder::Learn(id(91)));
    fight(&mut g);
    command(&mut g, CombatOrder::Learn(id(92)));
    walk(&mut g, 6500.);
    let drop_id = *g
        .frame()
        .progression
        .as_ref()
        .unwrap()
        .ground
        .iter()
        .find(|(_, d)| d.grant.item == id(71))
        .unwrap()
        .0;
    command(&mut g, CombatOrder::Item(InventoryOrder::Pickup(drop_id)));
    let weapon = g.frame().progression.as_ref().unwrap().characters[&id(1)]
        .slots
        .iter()
        .flatten()
        .find(|s| s.item == id(71))
        .unwrap()
        .id;
    command(&mut g, CombatOrder::Item(InventoryOrder::Equip(weapon)));
    assert!(g.checkpoint(Some(1)).is_err());
    assert_eq!(g.active(), 0);
    walk(&mut g, 10500.);
    assert!(g.checkpoint(Some(2)).is_err());
    g.checkpoint(Some(1)).unwrap();
    let tick = g.frame().movement.tick;
    drop(g);
    let mut g = open();
    assert_eq!(
        (g.generation(), g.active(), g.frame().movement.tick),
        (1, 1, tick)
    );
    assert!(g.step(&[]).is_err());
    g.pause(false);
    assert!(g.frame().adventure.learned[&id(1)].contains(&id(92)));
    assert_eq!(
        g.frame().progression.as_ref().unwrap().characters[&id(1)].equipped[&GearSlot::Weapon].id,
        weapon
    );
    assert!(g.frame().progression.as_ref().unwrap().ground.is_empty());
    fight(&mut g);
    walk(&mut g, 1500.);
    g.checkpoint(Some(0)).unwrap();
    drop(g);
    let mut g = open();
    g.pause(false);
    assert_eq!(g.active(), 0);
    assert_eq!(g.cleared(), 2);
    assert_eq!(g.frame().fighters[&id(2)].hp, 0);
    let p = g.frame().progression.as_ref().unwrap();
    assert_eq!(p.characters[&id(1)].level, 3);
    assert_eq!(p.ground.len(), 1);
    assert_eq!(p.characters[&id(1)].xp, 40);
    assert_eq!(p.settlements.len(), 1);
    g.checkpoint(None).unwrap();
    drop(g);
    let mut changed = r.clone();
    changed.hp += 1;
    assert_eq!(
        AdventureWorld::open(Some(&root.0), "test-project/branch/1", &changed)
            .unwrap()
            .generation(),
        0
    );
    assert_eq!(open().generation(), 3);
    println!("GG_ADVENTURE_A_B_A restored tick={tick} hp/gear/skills xp=40");
}
#[test]
fn damaged_slot_prevents_reset() {
    let root = TempRoot::new();
    let r = Recipe::default();
    let mut g = AdventureWorld::open(Some(&root.0), "damaged", &r).unwrap();
    g.checkpoint(None).unwrap();
    g.step(&[]).unwrap();
    g.checkpoint(None).unwrap();
    drop(g);
    let slot = std::fs::read_dir(&root.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let key = slot.file_name().unwrap().to_str().unwrap();
    for i in 0..2 {
        std::fs::write(slot.join(format!("{key}-{i}.json")), b"broken").unwrap();
        let game = AdventureWorld::open(Some(&root.0), "damaged", &r);
        if i == 0 {
            assert_eq!(game.unwrap().generation(), 1)
        } else {
            assert!(game.is_err())
        }
    }
}

#[test]
fn pinned_terrain_and_long_route() {
    let root = TempRoot::new();
    let mut r = Recipe::default();
    r.title = "Whisperwood Quest".into();
    assert_eq!(
        Recipe::parse(&serde_json::to_string(&r).unwrap()).unwrap(),
        r
    );
    let atlas = Atlas::landscape(&r, 48).unwrap();
    let open = || AdventureWorld::open_on(Some(&root.0), "linked", &r, Some(&atlas)).unwrap();
    let mut game = open();
    assert_eq!(game.dimensions(), [48, 32]);
    command(&mut game, CombatOrder::Learn(id(91)));
    fight(&mut game);
    let end = game.right_exit();
    command(
        &mut game,
        CombatOrder::Move(CrowdBehavior::MoveTo([end, 4500.])),
    );
    game.checkpoint(None).unwrap();
    let x = game.frame().movement.members[&id(1)].position[0];
    for _ in 0..30 {
        game.step(&[]).unwrap();
    }
    assert!(game.frame().movement.members[&id(1)].position[0] > x + 100.);
    walk(&mut game, end);
    game.checkpoint(Some(1)).unwrap();
    drop(game);
    let restored = open();
    assert_eq!((restored.active(), restored.cleared()), (1, 1));
    assert_eq!(
        AdventureWorld::open(Some(&root.0), "linked", &r)
            .unwrap()
            .generation(),
        0
    );
}
