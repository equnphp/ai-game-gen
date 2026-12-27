//! 基于同次 Core 固定快照的近战时序、消费和事务边界回归。
use super::{combat_fixture::*, *};
use std::f64::consts::FRAC_PI_2;

#[test]
#[ignore = "需同次 Core 快照"]
fn pause_stale_token_and_duplicate_commands_preserve_the_whole_frame() {
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [3500., 3500.])],
        vec![skill()],
    );
    let old = game.token();
    let tick = game.frame().movement.tick;
    game.set_paused(true);
    assert!(game.step(old, &[]).is_err());
    assert_eq!(game.frame().movement.tick, tick);
    game.set_paused(false);
    assert!(game.step(old, &[]).is_err(), "恢复后不能继续使用暂停前令牌");
    let before = game.frame();
    let state = (
        before.movement.tick,
        before.fighters[&id(1)].hp,
        before.fighters[&id(1)].stamina,
        before.fighters[&id(1)].serial,
        before.fighters[&id(2)].hp,
        before.movement.members[&id(1)].position,
    );
    let token = game.token();
    assert!(
        game.step(token, &[strike(1, 2, FRAC_PI_2), strike(1, 2, FRAC_PI_2)])
            .is_err()
    );
    let after = game.frame();
    assert_eq!(
        (
            after.movement.tick,
            after.fighters[&id(1)].hp,
            after.fighters[&id(1)].stamina,
            after.fighters[&id(1)].serial,
            after.fighters[&id(2)].hp,
            after.movement.members[&id(1)].position
        ),
        state
    );
    // 硬拒绝未发布任何候选，原 token 仍可提交一次合法命令。
    let frame = game.step(token, &[strike(1, 2, FRAC_PI_2)]).unwrap();
    assert_eq!(frame.movement.tick, tick + 1);
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
    assert_eq!(frame.fighters[&id(2)].hp, 90);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn action_phases_hit_once_and_soft_rejections_do_not_reconsume() {
    let mut s = skill();
    s.windup = 2;
    s.active = 2;
    s.recovery = 2;
    s.cooldown = 8;
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [3500., 3500.])],
        vec![s],
    );
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    let started = frame.movement.tick;
    assert_eq!(
        frame.fighters[&id(1)].action.unwrap().phase,
        StrikePhase::Windup
    );
    assert_eq!(frame.fighters[&id(1)].ready_at[&id(90)], started + 8);
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
    assert_eq!(frame.fighters[&id(2)].hp, 100);

    // 已有招式或尚在冷却的软拒绝仍推进时钟，不再扣体力，也不重复起招。
    let expected = [
        (Some(StrikePhase::Windup), 100),
        (Some(StrikePhase::Active), 90),
        (Some(StrikePhase::Active), 90),
        (Some(StrikePhase::Recovery), 90),
        (Some(StrikePhase::Recovery), 90),
        (None, 90),
        (None, 90),
    ];
    for (offset, (phase, hp)) in expected.into_iter().enumerate() {
        let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        assert_eq!(frame.movement.tick, started + offset as u64 + 1);
        assert_eq!(
            frame.fighters[&id(1)].action.map(|action| action.phase),
            phase
        );
        assert_eq!(frame.fighters[&id(1)].stamina, 95);
        assert_eq!(frame.fighters[&id(1)].serial, 1);
        assert_eq!(frame.fighters[&id(2)].hp, hp, "同一招式多生效步只命中一次");
    }
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(frame.movement.tick, started + 8);
    assert_eq!(frame.fighters[&id(1)].serial, 2);
    assert_eq!(frame.fighters[&id(1)].stamina, 90);
    assert_eq!(
        frame.fighters[&id(1)].action.unwrap().phase,
        StrikePhase::Windup
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn insufficient_stamina_is_soft_and_cannot_create_an_action() {
    let mut attacker = fighter(1, [2500., 3500.]);
    attacker.stats.max_stamina = 4;
    attacker.stats.block_cost = 0;
    let mut game = start(vec![attacker, fighter(2, [3500., 3500.])], vec![skill()]);
    for expected_tick in 1..=3 {
        let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
        assert_eq!(frame.movement.tick, expected_tick);
        assert_eq!(frame.fighters[&id(1)].stamina, 4);
        assert_eq!(frame.fighters[&id(1)].serial, 0);
        assert!(frame.fighters[&id(1)].action.is_none());
        assert_eq!(frame.fighters[&id(2)].hp, 100);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn uninterruptible_windup_survives_a_hit_and_reaches_active() {
    let mut s = skill();
    s.windup = 2;
    s.hitstun = 4;
    s.interruptible = false;
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [3500., 3500.])],
        vec![s],
    );
    step(&mut game, &[strike(2, 1, -FRAC_PI_2)]);
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(
        frame.fighters[&id(1)].action.unwrap().phase,
        StrikePhase::Windup
    );
    let frame = step(&mut game, &[]);
    assert_eq!(frame.fighters[&id(1)].hp, 90, "前一招已真实命中");
    assert_eq!(
        frame.fighters[&id(1)].action.unwrap().phase,
        StrikePhase::Windup,
        "不可打断的前摇不能被命中抹除"
    );
    assert_eq!(frame.fighters[&id(1)].serial, 1);
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    let frame = step(&mut game, &[]);
    assert_eq!(
        frame.fighters[&id(1)].action.unwrap().phase,
        StrikePhase::Active
    );
    assert_eq!(frame.fighters[&id(2)].hp, 90, "保留的招式应实际生效");
}

#[test]
#[ignore = "需同次 Core 快照"]
fn interruptible_windup_is_cancelled_and_hitstun_soft_rejects_new_attack() {
    let mut s = skill();
    s.windup = 2;
    s.hitstun = 4;
    s.interruptible = true;
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [3500., 3500.])],
        vec![s],
    );
    step(&mut game, &[strike(2, 1, -FRAC_PI_2)]);
    step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    let frame = step(&mut game, &[]);
    assert_eq!(frame.fighters[&id(1)].hp, 90);
    assert!(
        frame.fighters[&id(1)].action.is_none(),
        "可打断前摇应在命中后取消"
    );
    let previous_tick = frame.movement.tick;
    let frame = step(&mut game, &[strike(1, 2, FRAC_PI_2)]);
    assert_eq!(
        frame.movement.tick,
        previous_tick + 1,
        "硬直软拒绝仍推进一帧"
    );
    assert!(frame.fighters[&id(1)].action.is_none());
    assert_eq!(frame.fighters[&id(1)].serial, 1);
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    assert_eq!(frame.fighters[&id(2)].hp, 100);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn simultaneous_attacks_can_defeat_both_without_erasing_their_receipts() {
    let mut a = fighter(1, [2500., 3500.]);
    let mut b = fighter(2, [3500., 3500.]);
    a.stats.max_hp = 10;
    b.stats.max_hp = 10;
    let mut game = start(vec![a, b], vec![skill()]);
    let frame = step(
        &mut game,
        &[strike(1, 2, FRAC_PI_2), strike(2, 1, -FRAC_PI_2)],
    );
    assert_eq!(frame.fighters[&id(1)].hp, 0);
    assert_eq!(frame.fighters[&id(2)].hp, 0);
    assert_eq!(frame.fighters[&id(1)].serial, 1);
    assert_eq!(frame.fighters[&id(2)].serial, 1);
    assert_eq!(frame.fighters[&id(1)].stamina, 95);
    assert_eq!(frame.fighters[&id(2)].stamina, 95);
    assert!(!frame.movement.members.contains_key(&id(1)));
    assert!(!frame.movement.members.contains_key(&id(2)));
}
