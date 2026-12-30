//! AI 的短时预演使用同一套整数推框和判定。只读取公开的已提交状态，不读按键缓冲区。
use super::super::duel::{Action, Event};
use super::{Contact, Input, Rules, State};
use std::cmp::Reverse;

const LOOKAHEAD: u32 = 18;

fn project(r: &Rules, s: &State, input: Input, steps: u32) -> Option<(u32, u16)> {
    let mut probe = s.visible_projection();
    for n in 1..=steps.min(LOOKAHEAD) {
        let action = Action::Tick {
            round: probe.round,
            inputs: [
                Input::default(),
                if n == 1 { input } else { Input::default() },
            ],
        };
        probe.apply(r, &action).ok()?;
        if probe.fighters[1].hp != s.fighters[1].hp {
            return None;
        }
        for e in &probe.events {
            if let Event::Impact {
                player: 1,
                damage,
                blocked: false,
                ..
            } = *e
            {
                return Some((n, damage));
            }
        }
        if probe.outcome.is_some() || probe.fighters[1].attack.is_none() {
            break;
        }
    }
    None
}

pub(super) fn punish(r: &Rules, s: &State) -> Option<Input> {
    let player = &s.fighters[0];
    let mut end = player.hit_until.max(player.block_until);
    if let Some(hit) = player.attack {
        let k = r.strikes.get(usize::from(hit.strike))?;
        let age = s.tick + 1 - hit.started;
        if age < u32::from(k.startup) + u32::from(k.active) && hit.contact.is_none() {
            return None;
        }
        // 对方已有命中确认且仍可能取消时，不把整个收招时间当作确定空档。
        if hit.contact == Some(Contact::Hit)
            && k.cancel.as_ref().is_some_and(|c| age < u32::from(c.end))
        {
            return None;
        }
        end = end
            .max(hit.started + u32::from(k.startup) + u32::from(k.active) + u32::from(k.recovery));
    }
    let available = end
        .saturating_sub(s.tick + 1)
        .min(LOOKAHEAD)
        .min(r.round_ticks.saturating_sub(s.tick));
    if available == 0 || player.protected_until > s.tick + available {
        return None;
    }
    // 非标准角色可有多于两招。按伤害、首次实际接触步、收招时间和编号稳定决策。
    let mut best = None;
    for (id, move_) in r.strikes.iter().enumerate() {
        if u32::from(move_.startup) >= available {
            continue;
        }
        let attack = Input {
            attack: Some(id as u8),
            ..Default::default()
        };
        let Some((arrival, damage)) = project(r, s, attack, available) else {
            continue;
        };
        let score = (Reverse(damage), arrival, move_.recovery, id);
        if best.is_none_or(|old| score < old) {
            best = Some(score);
        }
    }
    best.map(|(_, _, _, id)| Input {
        attack: Some(id as u8),
        ..Default::default()
    })
}

pub(super) fn step_clear(r: &Rules, s: &State, axis: i8, remaining: u32) -> bool {
    if axis == 0 || remaining == 0 || remaining > LOOKAHEAD || s.fighters[1].y > 0 {
        return false;
    }
    let mut probe = s.visible_projection();
    for n in 0..remaining {
        let action = Action::Tick {
            round: probe.round,
            inputs: [
                Input::default(),
                Input {
                    axis: if n == 0 { axis } else { 0 },
                    ..Default::default()
                },
            ],
        };
        if probe.apply(r, &action).is_err() || probe.fighters[1].hp != s.fighters[1].hp {
            return false;
        }
        if probe.outcome.is_some() {
            break;
        }
    }
    probe.fighters[1].x != s.fighters[1].x
}

pub(super) fn confirms(r: &Rules, s: &State, id: u8) -> bool {
    let Some(k) = r.strikes.get(usize::from(id)) else {
        return false;
    };
    if u32::from(k.startup) >= LOOKAHEAD {
        return super::can_reach(
            r,
            k,
            s.fighters[1].x,
            s.fighters[0].x,
            s.fighters[0].y - s.fighters[1].y,
        );
    }
    project(
        r,
        s,
        Input {
            attack: Some(id),
            ..Default::default()
        },
        u32::from(k.startup) + u32::from(k.active),
    )
    .is_some()
}
