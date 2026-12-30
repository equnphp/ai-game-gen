//! 对手从已提交帧选择意图，不保存私有计时器，也不观察本步玩家输入。
use super::duel::{Contact, Input, Phase, Rules, State, Strike};
#[path = "duel_forecast.rs"]
mod forecast;

fn can_reach(r: &Rules, strike: &Strike, from: i32, to: i32, dy: i32) -> bool {
    let distance = i64::from((to - from).abs());
    let advance = i64::from(strike.lunge) * i64::from(strike.startup);
    distance + i64::from(r.hurt_radius) > i64::from(strike.forward[0])
        && distance - i64::from(r.hurt_radius) < i64::from(strike.forward[1]) + advance
        && i64::from(dy) + i64::from(r.body_height) > i64::from(strike.height[0])
        && i64::from(dy) < i64::from(strike.height[1])
}

pub(super) fn decide(r: &Rules, s: &State) -> Input {
    let mut input = Input::default();
    if s.outcome.is_some() || r.strikes.is_empty() {
        return input;
    }
    let [player, foe] = &s.fighters;
    // apply 先递增 tick，再处理硬直和取消窗口；这里以即将执行的步数判断。
    let next = s.tick.saturating_add(1);
    if next < foe.hit_until || next < foe.block_until {
        return input;
    }
    if let Some(attack) = foe.attack {
        if let Some(strike) = r.strikes.get(usize::from(attack.strike)) {
            let age = next.saturating_sub(attack.started);
            let duration =
                u32::from(strike.startup) + u32::from(strike.active) + u32::from(strike.recovery);
            if age < duration {
                // 只在真实命中确认、合法取消窗口和可触及时派生，避免提前缓存按键。
                if attack.contact == Some(Contact::Hit) {
                    if let Some(cancel) = &strike.cancel {
                        if (u32::from(cancel.first)..u32::from(cancel.end)).contains(&age) {
                            input.attack = cancel
                                .into
                                .iter()
                                .copied()
                                .find(|&id| forecast::confirms(r, s, id));
                        }
                    }
                }
                return input;
            }
        }
    }

    let toward = (player.x - foe.x).signum() as i8;
    let distance = i64::from((player.x - foe.x).abs());
    if let Some(attack) = player.attack {
        if let Some(strike) = r.strikes.get(usize::from(attack.strike)) {
            let age = next.saturating_sub(attack.started);
            let active_end = u32::from(strike.startup) + u32::from(strike.active);
            let facing = i64::from(player.x - foe.x) * i64::from(attack.facing) < 0;
            // 对可见重击作防御；轻击留出可反击窗口，不能预测当前帧的新按键。
            let strong = r
                .strikes
                .first()
                .is_some_and(|first| strike.damage > first.damage);
            let remaining_lunge =
                i64::from(strike.lunge) * i64::from(u32::from(strike.startup).saturating_sub(age));
            let distance = i64::from((player.x - foe.x).abs());
            if strong
                && facing
                && attack.contact.is_none()
                && age < active_end
                && distance + i64::from(r.hurt_radius) > i64::from(strike.forward[0])
                && distance - i64::from(r.hurt_radius)
                    < i64::from(strike.forward[1]) + remaining_lunge
                && i64::from(foe.y - player.y) + i64::from(r.body_height)
                    > i64::from(strike.height[0])
                && i64::from(foe.y - player.y) < i64::from(strike.height[1])
            {
                // 能用一次后撤让整段重击落空时保留反击空间；被墙挤住或撤不开则格挡。
                if age < u32::from(strike.startup)
                    && forecast::step_clear(r, s, -toward, active_end - age)
                {
                    input.axis = -toward;
                } else {
                    input.guard = true;
                }
                return input;
            }
        }
    }

    let jab = &r.strikes[0];
    let reachable = can_reach(r, jab, foe.x, player.x, player.y - foe.y);
    let committed_range = (i64::from(jab.forward[1]) + i64::from(r.hurt_radius)
        - i64::from(r.speed))
    .max(i64::from(2 * r.push_radius) + 1);
    let player_recovering = player.attack.is_some_and(|attack| {
        r.strikes.get(usize::from(attack.strike)).is_some_and(|k| {
            // 按即将执行的一步计算窗口，不能在收招首帧仍沿用上帧的有效段标记。
            let age = next.saturating_sub(attack.started);
            let end = u32::from(k.startup) + u32::from(k.active);
            (attack.phase == Phase::Recovery || age >= end) && age < end + u32::from(k.recovery)
        })
    }) || next < player.hit_until
        || next < player.block_until;
    if player.guarding
        && !player_recovering
        && distance < (i64::from(2 * r.push_radius) + i64::from(r.speed)).min(committed_range - 1)
    {
        // 只在贴身时退到安全间距，持续防御不会把对手引到场地另一端。
        let away = -toward;
        let next_x = i64::from(foe.x) + i64::from(away) * i64::from(r.speed);
        if away != 0
            && next_x >= i64::from(r.push_radius)
            && next_x <= i64::from(r.width - r.push_radius)
        {
            input.axis = away;
            return input;
        }
    }
    // 不按起手突进后的最远边抢先开招，留出观察和反应的空间。
    let player_attacking = player.attack.is_some_and(|attack| {
        r.strikes
            .get(usize::from(attack.strike))
            .is_some_and(|strike| {
                next.saturating_sub(attack.started)
                    < u32::from(strike.startup) + u32::from(strike.active)
            })
    });
    if player_attacking {
        // 已看到轻击时不再抢先开招；重击防御在上面单独裁决。
        return input;
    }
    if player_recovering {
        if let Some(reply) = forecast::punish(r, s) {
            return reply;
        }
        // 硬直过短、保护未消或目标在空中时不抢出必空的重击。
        if distance > committed_range {
            input.axis = toward;
        }
        return input;
    }
    if reachable && distance < committed_range && next >= player.protected_until {
        if s.tick % 12 == 0 {
            input.attack = Some(0);
        }
    } else if distance > i64::from(2 * r.push_radius) {
        input.axis = toward;
    }
    input
}

#[cfg(test)]
mod tests {
    use super::super::duel::{self, Action, Attack, Event};
    use super::*;

    fn fixture() -> (Rules, State) {
        let (rules, _) = duel::sample();
        let state = State::start(&rules).unwrap();
        (rules, state)
    }

    #[test]
    fn advance_and_attack_depend_on_reach_not_a_timer() {
        let (r, mut s) = fixture();
        s.fighters[1].x = 1800;
        assert_eq!(decide(&r, &s).axis, -1);
        s.fighters[1].x = 1100;
        assert_eq!(decide(&r, &s).attack, Some(0));
        s.tick = 24;
        assert_eq!(decide(&r, &s).attack, Some(0));
    }

    #[test]
    fn confirmed_hit_cancels_only_inside_actual_window() {
        let (r, mut s) = fixture();
        s.fighters[1].attack = Some(Attack {
            strike: 0,
            started: 1,
            phase: Phase::Active,
            facing: -1,
            contact: Some(Contact::Hit),
        });
        s.tick = 1;
        assert_eq!(decide(&r, &s).attack, None);
        s.tick = 2;
        assert_eq!(decide(&r, &s).attack, Some(1));
        s.fighters[1].attack.as_mut().unwrap().contact = Some(Contact::Block);
        assert_eq!(decide(&r, &s).attack, None);
    }

    #[test]
    fn visible_heavy_is_guarded_and_stun_cannot_generate_attacks() {
        let (mut r, mut s) = fixture();
        r.strikes[1].startup = 2;
        r.strikes[1].active = 3;
        s.tick = 1;
        s.fighters[0].attack = Some(Attack {
            strike: 1,
            started: 1,
            phase: Phase::Startup,
            facing: 1,
            contact: None,
        });
        s.fighters[1].x = 1800;
        assert!(!decide(&r, &s).guard);
        s.fighters[1].x = 1050;
        assert!(decide(&r, &s).guard);
        s.fighters[1].hit_until = 4;
        let idle = decide(&r, &s);
        assert!(!idle.guard && idle.attack.is_none() && idle.axis == 0);
    }

    #[test]
    fn sustained_guard_does_not_cause_endless_retreat() {
        let (r, mut s) = fixture();
        let mut attacked = false;
        for _ in 0..120 {
            let foe = decide(&r, &s);
            s.apply(
                &r,
                &Action::Tick {
                    round: s.round,
                    inputs: [
                        Input {
                            guard: true,
                            ..Input::default()
                        },
                        foe,
                    ],
                },
            )
            .unwrap();
            attacked |= s
                .events
                .iter()
                .any(|e| matches!(e, Event::Started { player: 1, .. }));
        }
        assert!(attacked);
        assert!((s.fighters[1].x - s.fighters[0].x).abs() < r.width / 2);
    }

    #[test]
    fn visible_light_startup_does_not_trigger_a_new_counterattack() {
        let (r, mut s) = fixture();
        s.fighters[1].x = 1050;
        s.fighters[0].attack = Some(Attack {
            strike: 0,
            started: 0,
            phase: Phase::Startup,
            facing: 1,
            contact: None,
        });
        let reaction = decide(&r, &s);
        assert!(reaction.attack.is_none());
        assert!(!reaction.guard);
    }

    #[test]
    fn deterministic_opponent_can_finish_an_idle_round() {
        let (r, mut a) = fixture();
        let mut b = a.clone();
        let mut saw_attack = false;
        for _ in 0..r.round_ticks {
            if a.outcome.is_some() {
                break;
            }
            let foe = decide(&r, &a);
            let other = decide(&r, &b);
            assert_eq!(
                (foe.axis, foe.guard, foe.jump, foe.attack),
                (other.axis, other.guard, other.jump, other.attack)
            );
            let action = Action::Tick {
                round: a.round,
                inputs: [Input::default(), foe],
            };
            a.apply(&r, &action).unwrap();
            b.apply(&r, &action).unwrap();
            saw_attack |= a
                .events
                .iter()
                .any(|e| matches!(e, Event::Started { player: 1, .. }));
            assert_eq!(
                (a.tick, a.fighters[0].hp, a.fighters[1].hp),
                (b.tick, b.fighters[0].hp, b.fighters[1].hp)
            );
        }
        assert!(saw_attack);
        assert_eq!(a.outcome, Some(duel::Outcome::Win(1)));
    }
}

#[cfg(test)]
#[path = "duel_forecast_tests.rs"]
mod duel_forecast_tests;
