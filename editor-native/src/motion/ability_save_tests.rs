//! 在同一真实地图上连续演练学习、自动敌人、飞行、持续伤害和断开重开。
use super::{combat_fixture::*, resume_tests::TempRoot, *};
use std::{f64::consts::FRAC_PI_2 as EAST, fs};

pub(super) fn campaign(speed: u32) -> CombatSession {
    let (map, zone) = map();
    campaign_on(speed, map, zone)
}
fn campaign_on(speed: u32, map: StaticMap, zone: String) -> CombatSession {
    let player = fighter(1, [2500., 3500.]);
    let home = [3500., 3500.];
    let mut sentry = fighter(2, home);
    sentry.stats.max_hp = 13;
    sentry.member.behavior = CrowdBehavior::Guard {
        patrol: Patrol::new(vec![home], 0, 3000, 900, 8).unwrap(),
        target: Some(id(1)),
    };
    sentry.automatic = Some(id(90));
    let growth = GrowthTable::new(vec![
        LevelStep {
            xp: 0,
            bonus: StatBonus::default(),
        },
        LevelStep {
            xp: 12,
            bonus: StatBonus {
                max_hp: 20,
                ..Default::default()
            },
        },
    ])
    .unwrap();
    let setup = ProgressionSetup {
        characters: vec![CharacterKit {
            actor: id(1),
            growth,
            xp: 0,
            capacity: 3,
            inventory: vec![ItemGrant {
                item: id(73),
                count: 2,
            }],
            equipment: vec![],
        }],
        items: vec![
            ItemDef {
                id: id(71),
                kind: ItemKind::Gear {
                    slot: GearSlot::Weapon,
                    bonus: StatBonus {
                        attack: 3,
                        ..Default::default()
                    },
                },
                stack_limit: 1,
            },
            ItemDef {
                id: id(72),
                kind: ItemKind::Key,
                stack_limit: 1,
            },
            ItemDef {
                id: id(73),
                kind: ItemKind::Remedy { hp: 8, stamina: 1 },
                stack_limit: 5,
            },
        ],
        rewards: vec![DefeatReward {
            victim: id(2),
            xp: 12,
            loot: vec![
                ItemGrant {
                    item: id(71),
                    count: 1,
                },
                ItemGrant {
                    item: id(72),
                    count: 1,
                },
            ],
        }],
        gear_rules: Default::default(),
        remedy_cooldown: 60,
        pickup_mm: 1200,
    };
    let tree = SkillTree::new(
        vec![
            SkillNode {
                skill: id(91),
                requires: vec![],
                min_level: 1,
                cost: 1,
            },
            SkillNode {
                skill: id(92),
                requires: vec![id(91)],
                min_level: 2,
                cost: 1,
            },
        ],
        1,
        1,
    )
    .unwrap();
    let poison = EffectDef {
        id: id(51),
        kind: EffectKind::Poison,
        magnitude: 3,
        duration: 2,
        interval: 2,
        max_stacks: 1,
    };
    let rules = AdventureRules {
        trees: [(id(1), tree)].into(),
        effects: [(poison.id, poison)].into(),
        brains: [(
            id(2),
            EnemyBrain {
                skills: vec![id(90)],
                forget_ticks: 30,
            },
        )]
        .into(),
        skills: [(
            id(91),
            SkillBehavior {
                projectile: Some(ProjectileSpec {
                    speed_mm: speed,
                    radius_mm: 25,
                    lifetime: 60,
                }),
                effects: vec![EffectLink {
                    effect: id(51),
                    trigger: EffectTrigger::OnHit,
                    mode: StackMode::Refresh,
                }],
            },
        )]
        .into(),
    };
    let mut basic = skill();
    basic.cooldown = 20;
    let shot = MeleeSkill {
        id: id(91),
        reach_mm: 2000,
        cooldown: 120,
        ..basic
    };
    CombatSession::start_adventure(
        &map,
        &zone,
        vec![player, sentry],
        vec![
            basic,
            shot,
            MeleeSkill {
                id: id(92),
                ..basic
            },
        ],
        None,
        setup,
        rules,
    )
    .unwrap()
}

fn command(order: CombatOrder) -> CombatCommand {
    CombatCommand { id: id(1), order }
}
fn item(order: InventoryOrder) -> CombatCommand {
    command(CombatOrder::Item(order))
}
pub(super) fn victory(slot: &mut AdventureSlot) -> CombatSession {
    let mut g = campaign(250);
    let f = step(&mut g, &[command(CombatOrder::Learn(id(91)))]);
    assert_eq!(f.adventure.targets[&id(2)], id(1));
    assert_eq!(f.fighters[&id(1)].hp, 90);
    let f = step(
        &mut g,
        &[command(CombatOrder::Strike {
            skill: id(91),
            target: id(2),
            heading: EAST,
        })],
    );
    assert_eq!(f.adventure.projectiles.len(), 1);
    assert_eq!(slot.save(&mut g), Err("ADVENTURE_PROJECTILE_PENDING"));
    step(&mut g, &[]);
    let f = step(&mut g, &[]);
    assert_eq!(f.fighters[&id(2)].hp, 3);
    assert_eq!(slot.save(&mut g), Err("ADVENTURE_EFFECT_PENDING"));
    step(&mut g, &[]);
    let f = step(&mut g, &[]);
    assert_eq!(f.fighters[&id(2)].hp, 0);
    assert_eq!(f.adventure.points[&id(1)], 1);
    let p = f.progression.as_ref().unwrap();
    assert_eq!(p.settlements[&id(2)].damage, 3);
    let weapon = *p.ground.keys().next().unwrap();
    let f = step(&mut g, &[item(InventoryOrder::Pickup(weapon))]);
    let bag = &f.progression.as_ref().unwrap().characters[&id(1)].slots;
    let w = bag[1].unwrap().id;
    let medicine = bag[0].unwrap().id;
    step(&mut g, &[item(InventoryOrder::Equip(w))]);
    step(&mut g, &[item(InventoryOrder::Use(medicine))]);
    assert_eq!(slot.save(&mut g), Ok(1));
    g
}
pub(super) fn open(root: &TempRoot) -> AdventureSlot {
    AdventureSlot::open(&root.0, id(1), id(80)).unwrap()
}

#[test]
#[ignore = "需同次 Core 快照"]
fn campaign_survives_reopen_without_replaying_rewards_or_cooldowns() {
    let root = TempRoot::new();
    let mut slot = open(&root);
    let mut g = victory(&mut slot);
    let token = g.token();
    let old = g.frame().clone();
    assert_eq!(old.fighters[&id(1)].hp, 98);
    drop(slot);
    let mut slot = open(&root);
    let mut restored = campaign(250);
    assert_eq!(slot.restore(&mut restored), Ok(1));
    assert_eq!(restored.frame().progression, old.progression);
    assert_eq!(restored.frame().fighters, old.fighters);
    assert_eq!(restored.frame().adventure, old.adventure);
    assert_eq!(
        restored.frame().movement.members[&id(1)].position,
        old.movement.members[&id(1)].position
    );
    assert_eq!(restored.step(restored.token(), &[]), Err("MOVE_PAUSED"));
    restored.set_paused(false);
    assert_eq!(restored.step(token, &[]), Err("MOVE_INPUT_STALE"));
    let f = step(&mut restored, &[command(CombatOrder::Learn(id(92)))]);
    assert_eq!(
        (
            f.adventure.points[&id(1)],
            f.adventure.learned[&id(1)].len()
        ),
        (0, 2)
    );
    let p = f.progression.as_ref().unwrap();
    assert_eq!(p.settlements.len(), 1);
    assert_eq!(p.characters[&id(1)].xp, 12);
    assert_eq!(
        p.characters[&id(1)].equipped[&GearSlot::Weapon].item,
        id(71)
    );
    assert!(!f.movement.members.contains_key(&id(2)));
    let medicine = p.characters[&id(1)].slots[0].unwrap().id;
    let key = *p.ground.keys().next().unwrap();
    let f = step(&mut restored, &[item(InventoryOrder::Use(medicine))]);
    assert!(f.events.contains(&CombatEvent::Refused {
        actor: id(1),
        reason: CombatRefusal::Item(ItemError::Cooldown)
    }));
    step(&mut restored, &[item(InventoryOrder::Pickup(key))]);
    assert_eq!(slot.save(&mut restored), Ok(2));
    assert_eq!(slot.save(&mut g), Err("ADVENTURE_SAVE_STALE"));
    drop(slot);
    let mut reopened = campaign(250);
    assert_eq!(open(&root).restore(&mut reopened), Ok(2));
    assert_eq!(reopened.frame().progression, restored.frame().progression);
    assert!(
        reopened
            .frame()
            .progression
            .as_ref()
            .unwrap()
            .ground
            .is_empty()
    );
    println!(
        "GG_ABILITY_CAMPAIGN hp=98 xp=12 level=2 learned=2 points=0 generations=2 deaths=1 ground=0"
    );
}
#[test]
#[ignore = "需同次 Core 快照"]
fn torn_generation_falls_back_and_wrong_rules_never_replace_saved_state() {
    let root = TempRoot::new();
    let mut slot = open(&root);
    let mut g = victory(&mut slot);
    let first = g.frame().clone();
    step(&mut g, &[command(CombatOrder::Learn(id(92)))]);
    assert_eq!(slot.save(&mut g), Ok(2));
    let mut other = campaign(251);
    let initial = other.frame().clone();
    assert_eq!(slot.restore(&mut other), Err("ADVENTURE_SAVE_MISMATCH"));
    assert_eq!(&initial, other.frame());
    drop(slot);
    let dir = fs::read_dir(&root.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let file = |ending: &str| {
        fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().ends_with(ending))
            .unwrap()
            .path()
    };
    fs::write(file("-0.json"), b"{").unwrap();
    fs::write(dir.join(".pending.tmp"), b"partial").unwrap();
    let mut recovered = campaign(250);
    assert_eq!(open(&root).restore(&mut recovered), Ok(1));
    assert_eq!(recovered.frame().progression, first.progression);
    assert_eq!(recovered.frame().adventure.points[&id(1)], 1);
    fs::write(file("-1.json"), b"{}").unwrap();
    let mut empty = campaign(250);
    let before = empty.frame().clone();
    assert_eq!(
        open(&root).restore(&mut empty),
        Err("ADVENTURE_SAVE_INVALID")
    );
    assert_eq!(&before, empty.frame());
    println!(
        "GG_ABILITY_SAVE corrupt_newest=restore_1 corrupt_both=rejected changed_rules=rejected"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn independent_slots_keep_separate_progress_and_generations() {
    let root = TempRoot::new();
    let mut a = open(&root);
    let mut g = victory(&mut a);
    let mut b = AdventureSlot::open(&root.0, id(1), id(81)).unwrap();
    assert_eq!(b.save(&mut g), Ok(1));
    step(&mut g, &[command(CombatOrder::Learn(id(92)))]);
    assert_eq!(a.save(&mut g), Ok(2));
    let mut ga = campaign(250);
    let mut gb = campaign(250);
    assert_eq!(a.restore(&mut ga), Ok(2));
    assert_eq!(b.restore(&mut gb), Ok(1));
    assert_eq!(ga.frame().adventure.points[&id(1)], 0);
    assert_eq!(gb.frame().adventure.points[&id(1)], 1);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn another_process_can_read_the_checkpoint_after_its_writer_exits() {
    const KEY: &str = "GG_ADVENTURE_WRITER";
    if let Ok(suffix) = std::env::var(KEY) {
        let uuid = Uuid::parse_str(&suffix).unwrap();
        let samples = fs::canonicalize(std::env::var_os("GG_MOTION_SAMPLES").unwrap()).unwrap();
        let dir = samples
            .parent()
            .unwrap()
            .join(format!("motion-resume-{uuid}"));
        let mut slot = AdventureSlot::open(&dir, id(1), id(80)).unwrap();
        let _game = victory(&mut slot);
        // 模拟前一代完成后后一代只写入暂存文件就退出，不能依赖进程内对象或析构器。
        let slot_dir = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        fs::write(slot_dir.join(".pending.tmp"), b"torn").unwrap();
        std::process::exit(0)
    }
    let root = TempRoot::new();
    let key = root
        .0
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("motion-resume-")
        .unwrap();
    let status=std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored","--exact","motion_snapshot::ability_save_tests::another_process_can_read_the_checkpoint_after_its_writer_exits"])
        .env(KEY,key).output().unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let mut slot = open(&root);
    let mut g = campaign(250);
    assert_eq!(slot.restore(&mut g), Ok(1));
    assert_eq!(g.frame().fighters[&id(1)].hp, 98);
    let p = g.frame().progression.as_ref().unwrap();
    assert_eq!(
        (p.characters[&id(1)].xp, p.ground.len(), p.settlements.len()),
        (12, 1, 1)
    );
    let key = *p.ground.keys().next().unwrap();
    g.set_paused(false);
    let f = step(&mut g, &[item(InventoryOrder::Pickup(key))]);
    assert!(f.progression.as_ref().unwrap().ground.is_empty());
    assert_eq!(slot.save(&mut g), Ok(2));
    println!("GG_ABILITY_PROCESS writer_exit=ok reopened=1 hp=98 xp=12 pickup_once=1 next=2");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn another_core_snapshot_cannot_load_or_replace_the_slot() {
    let root = TempRoot::new();
    let mut slot = open(&root);
    let original = victory(&mut slot);
    let versions = super::gate_tests::sample("GG_MOTION_SAMPLES=");
    let other = super::gate_tests::load(&versions[0]).unwrap();
    let zone = super::gate_tests::body(&versions[0])["entryZoneId"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut different = campaign_on(250, other, zone);
    let before = different.frame().clone();
    assert_eq!(slot.restore(&mut different), Err("ADVENTURE_SAVE_MISMATCH"));
    assert_eq!(slot.save(&mut different), Err("ADVENTURE_SAVE_MISMATCH"));
    assert_eq!(different.frame(), &before);
    let mut correct = campaign(250);
    assert_eq!(slot.restore(&mut correct), Ok(1));
    assert_eq!(correct.frame().progression, original.frame().progression);
    println!("GG_ABILITY_BIND snapshot_a=rejected snapshot_b=restored");
}
