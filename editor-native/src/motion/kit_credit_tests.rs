//! 在真实 B 版固定快照上检查击杀归属、成长及候选回滚。
use super::{combat_fixture::*, *};
use std::{collections::BTreeMap, f64::consts::FRAC_PI_2};

fn growth() -> GrowthTable {
    let bonus = |hp| StatBonus {
        max_hp: hp,
        ..StatBonus::default()
    };
    GrowthTable::new(vec![
        LevelStep {
            xp: 0,
            bonus: bonus(0),
        },
        LevelStep {
            xp: 10,
            bonus: bonus(10),
        },
        LevelStep {
            xp: 20,
            bonus: bonus(20),
        },
        LevelStep {
            xp: 30,
            bonus: bonus(40),
        },
    ])
    .unwrap()
}

fn setup(players: &[u8], rewards: Vec<DefeatReward>) -> ProgressionSetup {
    ProgressionSetup {
        items: vec![ItemDef {
            id: id(70),
            stack_limit: 99,
            kind: ItemKind::Material,
        }],
        characters: players
            .iter()
            .map(|&n| CharacterKit {
                actor: id(n),
                capacity: 4,
                growth: growth(),
                xp: 0,
                inventory: vec![],
                equipment: vec![],
            })
            .collect(),
        rewards,
        pickup_mm: 1000,
        gear_rules: BTreeMap::new(),
        remedy_cooldown: 0,
    }
}

fn reward(victim: u8, xp: u64) -> DefeatReward {
    DefeatReward {
        victim: id(victim),
        xp,
        loot: vec![ItemGrant {
            item: id(70),
            count: 1,
        }],
    }
}

fn heavy_strike(who: u8, target: u8, heading: f64) -> CombatCommand {
    CombatCommand {
        id: id(who),
        order: CombatOrder::Strike {
            skill: id(91),
            target: id(target),
            heading,
        },
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn highest_effective_damage_gets_one_reward_and_preview_is_pure() {
    let (map, zone) = map();
    let a = fighter(1, [3000., 3500.]);
    let mut b = fighter(2, [5000., 3500.]);
    b.skills = vec![id(91)];
    let mut victim = fighter(3, [4000., 3500.]);
    victim.stats.max_hp = 40;
    let mut heavy = skill();
    heavy.id = id(91);
    heavy.damage = 30;
    let mut game = CombatSession::start_with_progression(
        &map,
        &zone,
        vec![a, b, victim],
        vec![skill(), heavy],
        None,
        setup(&[1, 2], vec![reward(3, 100)]),
    )
    .expect("固定快照和角色装配应合法");
    // 输入倒序；受害者同帧打伤高伤害者，以验证升级最大生命不会自动回血。
    let commands = [
        strike(3, 2, FRAC_PI_2),
        heavy_strike(2, 3, -FRAC_PI_2),
        strike(1, 3, FRAC_PI_2),
    ];
    let token = game.token();
    let initial = game.frame().clone();
    let preview = game.preview(token, &commands).unwrap();
    assert_eq!(game.preview(token, &commands).unwrap(), preview);
    assert_eq!(game.frame(), &initial, "预演不能提前消费奖励或掉落");
    let frame = game.step(token, &commands).unwrap();
    assert_eq!(frame, &preview, "正式提交必须与同令牌候选一致");
    assert_eq!(frame.fighters[&id(3)].hp, 0);
    assert_eq!(
        frame.fighters[&id(2)].hp,
        90,
        "升级最大生命不能抹掉同帧伤害"
    );
    let state = frame.progression.as_ref().unwrap();
    assert_eq!(state.characters[&id(1)].xp, 0);
    assert_eq!(state.characters[&id(2)].xp, 30);
    assert_eq!(
        state.characters[&id(2)].level,
        4,
        "跨多级不能超过表中最高等级"
    );
    // 基础 100 加四级累计增量 40，只改变上限。
    assert_eq!(state.characters[&id(2)].derived.max_hp, 140);
    assert_eq!(state.settlements.len(), 1);
    assert_eq!(state.ground.len(), 1);
    let credited = state.characters[&id(2)].xp;
    println!("GG_KIT_CREDIT winner=2 xp={credited} level=4 hp=90/140 settlements=1 ground=1");
    for _ in 0..4 {
        let frame = step(&mut game, &[]);
        let state = frame.progression.as_ref().unwrap();
        assert_eq!(
            state.characters[&id(2)].xp,
            credited,
            "死亡结算不能逐帧重复发放"
        );
        assert_eq!(state.settlements.len(), 1);
        assert_eq!(state.ground.len(), 1);
        assert_eq!(frame.fighters[&id(2)].hp, 90);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn equal_damage_uses_smallest_uuid_not_command_order() {
    let (map, zone) = map();
    let a = fighter(1, [3000., 3500.]);
    let b = fighter(2, [5000., 3500.]);
    let mut victim = fighter(3, [4000., 3500.]);
    victim.stats.max_hp = 20;
    let mut game = CombatSession::start_with_progression(
        &map,
        &zone,
        vec![a, b, victim],
        vec![skill()],
        None,
        setup(&[1, 2], vec![reward(3, 7)]),
    )
    .unwrap();
    let frame = step(
        &mut game,
        &[strike(2, 3, -FRAC_PI_2), strike(1, 3, FRAC_PI_2)],
    );
    let state = frame.progression.as_ref().unwrap();
    assert_eq!(frame.fighters[&id(3)].hp, 0);
    assert_eq!(state.characters[&id(1)].xp, 7);
    assert_eq!(state.characters[&id(2)].xp, 0);
    assert_eq!(state.settlements.len(), 1);
    assert_eq!(state.ground.len(), 1);
    println!("GG_KIT_CREDIT tie_winner=1 xp=7 settlements=1 ground=1");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn simultaneous_deaths_credit_both_without_resurrection_or_duplicate_rewards() {
    let (map, zone) = map();
    let mut a = fighter(1, [2500., 3500.]);
    let mut b = fighter(2, [3500., 3500.]);
    a.stats.max_hp = 10;
    b.stats.max_hp = 10;
    let mut game = CombatSession::start_with_progression(
        &map,
        &zone,
        vec![a, b],
        vec![skill()],
        None,
        setup(&[1, 2], vec![reward(1, 10), reward(2, 20)]),
    )
    .unwrap();
    let commands = [strike(2, 1, -FRAC_PI_2), strike(1, 2, FRAC_PI_2)];
    let token = game.token();
    let preview = game.preview(token, &commands).unwrap();
    assert_eq!(
        game.frame().progression.as_ref().unwrap().settlements.len(),
        0
    );
    let frame = game.step(token, &commands).unwrap();
    assert_eq!(frame, &preview);
    assert_eq!(
        (frame.fighters[&id(1)].hp, frame.fighters[&id(2)].hp),
        (0, 0)
    );
    assert!(!frame.movement.members.contains_key(&id(1)));
    assert!(!frame.movement.members.contains_key(&id(2)));
    let state = frame.progression.as_ref().unwrap();
    assert_eq!(
        (state.characters[&id(1)].xp, state.characters[&id(1)].level),
        (20, 3)
    );
    assert_eq!(
        (state.characters[&id(2)].xp, state.characters[&id(2)].level),
        (10, 2)
    );
    assert_eq!(state.settlements.len(), 2);
    assert_eq!(state.ground.len(), 2);
    println!("GG_KIT_CREDIT mutual_xp=20,10 hp=0,0 settlements=2 ground=2");
    let frame = step(&mut game, &[]);
    let state = frame.progression.as_ref().unwrap();
    assert_eq!(
        (frame.fighters[&id(1)].hp, frame.fighters[&id(2)].hp),
        (0, 0)
    );
    assert_eq!(
        (state.characters[&id(1)].xp, state.characters[&id(2)].xp),
        (20, 10)
    );
    assert_eq!((state.settlements.len(), state.ground.len()), (2, 2));
}
