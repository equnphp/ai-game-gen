//! 收集与摆锤只通过作者参数、正式手柄输入和回放核对。
use super::{Frame, Pad, Rules, Session, View, blueprint, tap_jump::Flight};
use std::collections::BTreeSet;
use uuid::Uuid;

fn source(genre: u8, view: &str, params: &str) -> String {
    format!(
        r#"{{"title":"跳台挑战","genre":{genre},"view":"{view}","seed":7,"difficulty":1,"length":3,"parameters":{params}}}"#
    )
}

fn platform(session: &Session) -> (&super::platform::Rules, &super::platform::State) {
    let (Rules::Platform(rules), Frame::Platform(state)) = session.active() else {
        panic!("应处于平台关卡");
    };
    (rules, state)
}

fn move_to(session: &mut Session, target: usize) {
    let mut flight = Flight::begin(session, target);
    assert!(flight.is_some(), "平台 {target} 必须可通过正常起跳到达");
    let mut steps = 0;
    while let Some(pad) = Flight::next(&mut flight, session, false) {
        let before = session.cursor();
        assert!(
            session.control(pad).unwrap(),
            "平台 {target} 第 {steps} 步未提交"
        );
        assert_eq!(session.cursor().sequence, before.sequence + 1);
        steps += 1;
        assert!(steps <= 96, "单次起跳超过有界步数");
    }
    assert!(steps > 0);
    assert_eq!(platform(session).1.support, Some(target), "应落在目标平台");
    assert_eq!(platform(session).1.failures, 0, "掉落复位不能算落地");
}

#[test]
fn collects_once_on_real_landings_and_survives_each_reload() {
    for view in [View::Side, View::Isometric, View::Spatial] {
        let view_name = match view {
            View::Side => "Side",
            View::Isometric => "Isometric",
            View::Spatial => "Spatial",
            _ => unreachable!(),
        };
        let spec =
            blueprint::parse(&source(5, view_name, r#"{"pickups":4,"pendulums":0}"#)).unwrap();
        let game = spec.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
        let run = Uuid::from_u128(3);
        let mut session = game.clone().start(run).unwrap();
        assert_eq!(
            (platform(&session).0.pickups, platform(&session).0.pendulums),
            (4, 0)
        );
        assert!(platform(&session).1.collected.is_empty());
        for target in 1..=4 {
            move_to(&mut session, target);
            let expected: BTreeSet<usize> = (1..=target).collect();
            assert_eq!(
                platform(&session).1.collected,
                expected,
                "{view:?} 第 {target} 台的收集结果"
            );
            if target == 1 {
                // 在同一固定台原地再次跳起落地，不应重复记账。
                assert!(
                    session
                        .control(Pad {
                            press: Some(0),
                            ..Pad::default()
                        })
                        .unwrap()
                );
                for _ in 0..96 {
                    if platform(&session).1.support == Some(1) {
                        break;
                    }
                    assert!(session.control(Pad::default()).unwrap());
                }
                assert_eq!(platform(&session).1.support, Some(1));
                assert_eq!(platform(&session).1.collected, expected);
            }
            let bytes = session.save().unwrap();
            let cursor = session.cursor();
            session = game.clone().resume(run, &bytes).unwrap();
            assert_eq!(session.cursor(), cursor);
            assert_eq!(
                platform(&session).1.collected,
                expected,
                "读档后收集进度变化"
            );
        }
        assert_eq!(session.commands(), ["前进"]);
        assert!(
            session
                .control(Pad {
                    press: Some(0),
                    ..Pad::default()
                })
                .unwrap()
        );
        assert_eq!(session.verdict(), Some("完成"));
    }
}

#[test]
fn challenge_counts_are_bounded_and_specific_to_genre_five() {
    for params in [
        r#"{"pickups":0,"pendulums":0}"#,
        r#"{"pickups":4,"pendulums":4}"#,
    ] {
        assert!(blueprint::parse(&source(5, "Side", params)).is_ok());
    }
    for params in [
        r#"{"pickups":5}"#,
        r#"{"pendulums":5}"#,
        r#"{"pickups":-1}"#,
        r#"{"pendulums":true}"#,
        r#"{"pickups":1.5}"#,
    ] {
        assert!(
            blueprint::parse(&source(5, "Side", params)).is_err(),
            "应拒绝 {params}"
        );
    }
    for genre in (1..=19).filter(|&genre| genre != 5) {
        for params in [r#"{"pickups":0}"#, r#"{"pendulums":1}"#] {
            assert!(
                blueprint::parse(&source(genre, "Isometric", params)).is_err(),
                "类型 {genre} 不应接受 {params}"
            );
        }
    }
}

#[test]
fn one_pendulum_is_bound_to_rules_and_survives_reload() {
    let spec = blueprint::parse(&source(5, "Side", r#"{"pickups":0,"pendulums":1}"#)).unwrap();
    let game = spec.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
    let run = Uuid::from_u128(3);
    let mut session = game.clone().start(run).unwrap();
    assert_eq!(platform(&session).0.pendulums, 1);
    assert!(session.control(Pad::default()).unwrap());
    let restored = game.resume(run, &session.save().unwrap()).unwrap();
    assert_eq!(platform(&restored).0.pendulums, 1);
    assert_eq!(
        serde_json::to_value(restored.frame()).unwrap(),
        serde_json::to_value(session.frame()).unwrap()
    );
}
