//! 比较同一个已经提交的动作状态；玩家未生效的按键缓冲不能作为 AI 情报。
use super::super::duel::{self, Action, Event};
use super::*;

fn advance(s: &mut State, r: &Rules, a: Input, b: Input) {
    s.apply(
        r,
        &Action::Tick {
            round: s.round,
            inputs: [a, b],
        },
    )
    .unwrap();
}
#[test]
fn recovery_uses_the_hit_that_fits_not_the_heaviest_move() {
    let (mut r, _) = duel::sample();
    r.strikes[1].startup = 5;
    r.strikes[1].active = 2;
    let mut s = State::start(&r).unwrap();
    advance(
        &mut s,
        &r,
        Input {
            attack: Some(0),
            ..Default::default()
        },
        Input {
            guard: true,
            ..Default::default()
        },
    );
    for _ in 0..3 {
        advance(
            &mut s,
            &r,
            Input::default(),
            Input {
                guard: true,
                ..Default::default()
            },
        );
    }
    // 下一步起有两帧收招；轻击启动一帧，重击需要五帧。
    assert_eq!(s.fighters[0].attack.unwrap().contact, Some(Contact::Block));
    let reply = decide(&r, &s);
    assert_eq!(reply.attack, Some(0));
    advance(&mut s, &r, Input::default(), reply);
    advance(&mut s, &r, Input::default(), Input::default());
    assert!(s.events.iter().any(|e| matches!(
        e,
        Event::Impact {
            player: 1,
            blocked: false,
            ..
        }
    )));
}

#[test]
fn a_single_legal_retreat_dodges_the_whole_committed_heavy() {
    let (mut r, _) = duel::sample();
    r.strikes[1].startup = 3;
    r.strikes[1].lunge = 0;
    let mut s = State::start(&r).unwrap();
    advance(
        &mut s,
        &r,
        Input {
            attack: Some(1),
            ..Default::default()
        },
        Input::default(),
    );
    let step = decide(&r, &s);
    assert!(!step.guard && step.axis == 1);
    advance(&mut s, &r, Input::default(), step);
    for _ in 0..2 {
        advance(&mut s, &r, Input::default(), Input::default());
    }
    assert_eq!(s.fighters[1].hp, r.hp);
    assert_eq!(s.fighters[0].attack.unwrap().contact, Some(Contact::Miss));
}
