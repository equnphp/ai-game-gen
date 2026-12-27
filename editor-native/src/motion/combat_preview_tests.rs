//! 预演只能读取候选。以相同命令正式执行时，校验完整战斗和移动帧一致。
use super::{combat_fixture::*, *};
use std::f64::consts::FRAC_PI_2 as EAST;

#[test]
#[ignore = "需同次 Core 快照"]
fn preview_repeats_real_motion_and_combat_without_consuming_inputs() {
    let mut s = skill();
    s.windup = 2;
    s.cooldown = 20;
    s.knockback_mm = 2000;
    let mut game = start(
        vec![fighter(1, [3500., 1500.]), fighter(2, [4500., 1500.])],
        vec![s],
    );
    for i in 0..5 {
        let before = game.frame().clone();
        let token = game.token();
        let cmd = if i == 0 {
            vec![strike(1, 2, EAST)]
        } else {
            Vec::new()
        };
        let expected = game.preview(token, &cmd).unwrap();
        assert_eq!(game.preview(token, &cmd).unwrap(), expected);
        assert_eq!(game.frame(), &before);
        assert_eq!(game.token(), token);
        assert_eq!(game.step(token, &cmd).unwrap(), &expected);
        assert!(game.preview(token, &cmd).is_err());
        if i == 3 {
            assert!(matches!(
                expected.events.as_slice(),
                [CombatEvent::Knockback {
                    blocked: Some(KnockbackBlock::Terrain),
                    expected_mm: 2000,
                    ..
                }]
            ));
        }
    }
    assert_eq!(game.frame().fighters[&id(1)].stamina, 95);
    assert_eq!(game.frame().fighters[&id(2)].hp, 90);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn invalid_motion_cannot_hide_behind_a_valid_windup() {
    let mut s = skill();
    s.windup = 4;
    let mut game = start(
        vec![fighter(1, [2500., 3500.]), fighter(2, [3500., 3500.])],
        vec![s],
    );
    step(&mut game, &[strike(1, 2, EAST)]);
    let before = game.frame().clone();
    let orders = [CombatCommand {
        id: id(1),
        order: CombatOrder::Move(CrowdBehavior::Manual([f64::NAN, 0.])),
    }];
    assert!(game.preview(game.token(), &orders).is_err());
    assert!(game.step(game.token(), &orders).is_err());
    assert_eq!(game.frame(), &before);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn recovery_uses_only_committed_ticks_and_never_resurrects() {
    let mut a = fighter(1, [2500., 3500.]);
    a.stats.stamina_regen_per_second = 3;
    let mut b = fighter(2, [3500., 3500.]);
    b.stats.hp_regen_per_second = 1;
    let mut game = start(vec![a, b], vec![skill()]);
    step(&mut game, &[strike(1, 2, EAST)]);
    for _ in 0..59 {
        game.preview(game.token(), &[]).unwrap();
        step(&mut game, &[]);
    }
    assert_eq!(game.frame().fighters[&id(2)].hp, 90);
    let f = step(&mut game, &[]);
    assert_eq!(
        (f.fighters[&id(2)].hp, f.fighters[&id(1)].stamina),
        (91, 98)
    );
    let mut doomed = fighter(2, [3500., 3500.]);
    doomed.stats.max_hp = 10;
    doomed.stats.hp_regen_per_second = 100;
    let mut game = start(vec![fighter(1, [2500., 3500.]), doomed], vec![skill()]);
    step(&mut game, &[strike(1, 2, EAST)]);
    for _ in 0..60 {
        let f = step(&mut game, &[]);
        assert_eq!(f.fighters[&id(2)].hp, 0);
        assert!(!f.movement.members.contains_key(&id(2)));
    }
}
