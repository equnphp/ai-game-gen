use super::*;

#[test]
fn shots_require_continuous_visible_aim_and_respect_first_shot_delay() {
    for index in 0..4 {
        let mut brain = Brain::new(index);
        let mut aiming_ticks = 0usize;
        let mut shots = 0;
        for tick in 1..=3000u64 {
            let decision = brain.step(tick, 6.0, true, false);
            if decision.fire {
                assert!(tick >= 300 + 55 * index as u64, "index={index} tick={tick}");
                assert!(
                    aiming_ticks >= 30,
                    "index={index} tick={tick} charge={aiming_ticks}"
                );
                shots += 1;
            }
            if decision.aiming {
                assert_eq!(decision.movement, Motion::Hold);
                aiming_ticks += 1;
            } else {
                aiming_ticks = 0;
            }
        }
        assert!(shots > 0, "index={index} never fired");
    }
}

#[test]
fn losing_sight_or_taking_damage_interrupts_and_requires_new_aim() {
    for interruption in ["sight", "hurt"] {
        let mut brain = Brain::new(0);
        let mut prior_aim = 0;
        let mut first_shot = false;
        let mut interrupted = false;
        let mut fired_after = false;
        for tick in 1..=6000u64 {
            // 先获得一次射击，再等到新一轮已经瞄准数帧后触发中断。
            let trigger = first_shot && !interrupted && prior_aim >= 5;
            let visible = !(trigger && interruption == "sight");
            let hurt = trigger && interruption == "hurt";
            let decision = brain.step(tick, 6.0, visible, hurt);
            if trigger {
                assert!(!decision.fire, "fired on {interruption} interruption");
                assert!(!decision.aiming, "aim continued after {interruption}");
                interrupted = true;
                prior_aim = 0;
                continue;
            }
            if decision.fire {
                assert!(visible && !hurt);
                assert!(
                    prior_aim >= 30,
                    "{interruption} tick={tick} charge={prior_aim}"
                );
                if interrupted {
                    fired_after = true;
                }
                first_shot = true;
            }
            if decision.aiming {
                assert_eq!(decision.movement, Motion::Hold);
                prior_aim += 1;
            } else {
                prior_aim = 0;
            }
            if fired_after {
                break;
            }
        }
        assert!(
            first_shot && interrupted && fired_after,
            "{interruption} was not exercised"
        );
    }
}

#[test]
fn no_sight_out_of_range_and_invalid_distances_cannot_fire() {
    for distance in [
        15.0,
        16.0,
        100.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        let mut brain = Brain::new(0);
        for tick in 1..=1500 {
            let decision = brain.step(tick, distance, true, false);
            assert!(!decision.fire, "distance={distance:?} tick={tick}");
        }
    }
    let mut brain = Brain::new(0);
    for tick in 1..=1500 {
        let decision = brain.step(tick, 6.0, false, false);
        assert!(!decision.fire, "tick={tick}");
    }
}

#[test]
fn midrange_strafes_both_directions_and_close_range_never_advances() {
    let mut left = false;
    let mut right = false;
    for index in 0..6 {
        let mut brain = Brain::new(index);
        for tick in 1..=2000 {
            let decision = brain.step(tick, 6.0, true, false);
            left |= decision.movement == Motion::Left;
            right |= decision.movement == Motion::Right;
            if decision.aiming {
                assert_eq!(decision.movement, Motion::Hold);
            }
        }
    }
    assert!(
        left && right,
        "missing strafe direction: left={left} right={right}"
    );
    for distance in [0.0, 1.0, 2.99] {
        let mut brain = Brain::new(0);
        for tick in 1..=1200 {
            assert_ne!(
                brain.step(tick, distance, true, false).movement,
                Motion::Advance,
                "distance={distance} tick={tick}"
            );
        }
    }
}

#[test]
fn far_target_is_pursued_and_identical_inputs_are_deterministic() {
    let mut first = Brain::new(2);
    let mut second = Brain::new(2);
    let mut advanced = false;
    for tick in 1..=2000 {
        let distance = match tick % 400 {
            0..=99 => 20.0,
            100..=199 => 6.0,
            200..=299 => 2.0,
            _ => 10.0,
        };
        let visible = tick % 71 != 0;
        let hurt = tick % 173 == 0;
        let a = first.step(tick, distance, visible, hurt);
        let b = second.step(tick, distance, visible, hurt);
        assert_eq!(a.fire, b.fire, "tick={tick}");
        assert_eq!(a.aiming, b.aiming, "tick={tick}");
        assert_eq!(a.movement, b.movement, "tick={tick}");
        if distance == 20.0 && visible && a.movement == Motion::Advance {
            advanced = true;
        }
    }
    assert!(advanced, "far target was never pursued");
}
