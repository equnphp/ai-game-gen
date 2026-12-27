use super::combat_fixture::*;
use std::f64::consts::{FRAC_PI_2, PI};

#[test]
#[ignore = "需同次 Core 快照"]
fn frontal_block_spends_stamina_and_prevents_damage() {
    let mut game = start(
        vec![fighter(1, [2000., 3500.]), fighter(2, [2800., 3500.])],
        vec![skill()],
    );
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2), defend(2, -FRAC_PI_2)]);
    assert_eq!(frame.movement.tick, 1);
    assert_eq!(frame.fighters[&id(2)].hp, 100);
    assert_eq!(frame.fighters[&id(2)].stamina, 90);
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn attack_from_behind_bypasses_block_without_spending_defense_stamina() {
    let mut game = start(
        vec![fighter(1, [2000., 3500.]), fighter(2, [2800., 3500.])],
        vec![skill()],
    );
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2), defend(2, FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(2)].hp, 90);
    assert_eq!(frame.fighters[&id(2)].stamina, 100);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn insufficient_defense_stamina_does_not_block_or_charge() {
    let mut defender = fighter(2, [2800., 3500.]);
    defender.stats.block_cost = 100;
    let mut game = start(vec![fighter(1, [2000., 3500.]), defender], vec![skill()]);
    // 通过真实起招消耗体力，保持配置本身合法。
    let first = step(&mut game, &[strike(2, 1, -FRAC_PI_2)]);
    assert_eq!(first.fighters[&id(2)].stamina, 95);
    assert_eq!(first.fighters[&id(1)].hp, 90);
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2), defend(2, -FRAC_PI_2)]);
    assert_eq!(frame.movement.tick, 2);
    assert_eq!(frame.fighters[&id(2)].hp, 90);
    assert_eq!(frame.fighters[&id(2)].stamina, 95);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn unblockable_skill_ignores_frontal_block_without_charging_it() {
    let mut unblockable = skill();
    unblockable.blockable = false;
    let mut game = start(
        vec![fighter(1, [2000., 3500.]), fighter(2, [2800., 3500.])],
        vec![unblockable],
    );
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2), defend(2, -FRAC_PI_2)]);
    assert_eq!(frame.fighters[&id(2)].hp, 90);
    assert_eq!(frame.fighters[&id(2)].stamina, 100);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn simultaneous_attacks_share_finite_block_stamina() {
    let mut defender = fighter(2, [2500., 3500.]);
    defender.stats.max_stamina = 10;
    defender.stats.block_cost = 10;
    let mut game = start(
        vec![
            fighter(1, [1700., 3500.]),
            defender,
            fighter(3, [2500., 2700.]),
        ],
        vec![skill()],
    );
    // 朝向左下方，两名攻击者均位于 60 度半角内。
    let frame = step(
        &mut game,
        &[
            strike(1, 2, FRAC_PI_2),
            strike(3, 2, 0.),
            defend(2, -3. * PI / 4.),
        ],
    );
    assert_eq!(frame.movement.tick, 1);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
    assert_eq!(frame.fighters[&id(3)].serial, 1);
    assert_eq!(frame.fighters[&id(2)].stamina, 0);
    assert_eq!(
        frame.fighters[&id(2)].hp,
        90,
        "仅有一次格挡体力时，另一次攻击必须生效"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn protection_covers_full_following_ticks_then_expires() {
    let mut defender = fighter(2, [2500., 3500.]);
    defender.stats.protection_ticks = 2;
    let mut game = start(
        vec![
            fighter(1, [1700., 3500.]),
            defender,
            fighter(3, [3300., 3500.]),
            fighter(4, [2500., 2700.]),
            fighter(5, [2500., 4300.]),
        ],
        vec![skill()],
    );
    // 四次独立招式分别落在 T、T+1、T+2、T+3，不用同一招式去重代替保护验证。
    let t = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(t.movement.tick, 1);
    assert_eq!(t.fighters[&id(2)].hp, 90);
    let t1 = step(&mut game, &[strike(3, 2, -FRAC_PI_2)]);
    assert_eq!(t1.movement.tick, 2);
    assert_eq!(t1.fighters[&id(3)].serial, 1);
    assert_eq!(t1.fighters[&id(2)].hp, 90);
    let t2 = step(&mut game, &[strike(4, 2, 0.)]);
    assert_eq!(t2.movement.tick, 3);
    assert_eq!(t2.fighters[&id(4)].serial, 1);
    assert_eq!(t2.fighters[&id(2)].hp, 90);
    let t3 = step(&mut game, &[strike(5, 2, PI)]);
    assert_eq!(t3.movement.tick, 4);
    assert_eq!(t3.fighters[&id(5)].serial, 1);
    assert_eq!(
        t3.fighters[&id(2)].hp,
        80,
        "完整两步保护结束后新招式必须生效"
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn multi_tick_strike_does_not_repeat_damage_on_one_target() {
    let mut long = skill();
    long.active = 4;
    let mut defender = fighter(2, [2800., 3500.]);
    defender.stats.protection_ticks = 2;
    let mut game = start(vec![fighter(1, [2000., 3500.]), defender], vec![long]);
    let first = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(first.fighters[&id(2)].hp, 90);
    assert_eq!(first.fighters[&id(1)].serial, 1);
    for expected_tick in 2..=5 {
        let frame = step(&mut game, &[]);
        assert_eq!(frame.movement.tick, expected_tick);
        assert_eq!(
            frame.fighters[&id(2)].hp,
            90,
            "同一多帧招式不能重复结算同一目标"
        );
        assert_eq!(frame.fighters[&id(1)].serial, 1);
    }
}
