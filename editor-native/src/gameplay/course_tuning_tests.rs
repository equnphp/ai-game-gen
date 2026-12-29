//! 通过作者配置与真实手柄步进核对跳跃和检查点，不直接修改帧。
use super::{
    Frame, Game, Pad, Rules, Session,
    blueprint::{self, Spec},
    platform,
    tap_jump::Flight,
};
use uuid::Uuid;

fn source(genre: u8, view: &str, params: &str) -> String {
    format!(
        r#"{{"title":"跳跃参数","genre":{genre},"view":"{view}","seed":7,"difficulty":1,"length":3,"parameters":{params}}}"#
    )
}

fn open(spec: &Spec) -> (Game, Session) {
    let game = spec.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
    let session = game.clone().start(Uuid::from_u128(3)).unwrap();
    (game, session)
}

fn state(session: &Session) -> (&platform::Rules, &platform::State) {
    let (Rules::Platform(rules), Frame::Platform(frame)) = session.active() else {
        panic!("应处于平台关卡")
    };
    (rules, frame)
}

fn step(session: &mut Session, pad: Pad) {
    let previous = session.cursor();
    assert!(session.control(pad).unwrap(), "手柄步应提交");
    assert_eq!(session.cursor().sequence, previous.sequence + 1);
}

#[test]
fn parameter_limits_and_genre_scope() {
    for speed in [170, 186, 210] {
        for checkpoint in [0, 1, 3] {
            let raw = source(
                5,
                "Side",
                &format!(r#"{{"jumpSpeed":{speed},"checkpoint":{checkpoint}}}"#),
            );
            let spec = blueprint::parse(&raw).unwrap();
            let (_, session) = open(&spec);
            let (rules, _) = state(&session);
            assert_eq!(rules.jump, speed);
            if checkpoint > 0 {
                let block = &rules.blocks[checkpoint as usize];
                assert_eq!(block.kind, platform::Kind::Checkpoint);
                assert_eq!((block.travel, block.half), ([0; 3], 0));
            } else {
                assert!(
                    rules.blocks[1..=3]
                        .iter()
                        .all(|b| b.kind != platform::Kind::Checkpoint)
                );
            }
        }
    }
    let (_, default) = open(&blueprint::parse(&source(5, "Side", "{}")).unwrap());
    assert_eq!(state(&default).0.jump, 186);
    for params in [
        r#"{"jumpSpeed":169}"#,
        r#"{"jumpSpeed":211}"#,
        r#"{"jumpSpeed":true}"#,
        r#"{"jumpSpeed":186.0}"#,
        r#"{"checkpoint":-1}"#,
        r#"{"checkpoint":4}"#,
        r#"{"checkpoint":false}"#,
    ] {
        assert!(
            blueprint::parse(&source(5, "Side", params)).is_err(),
            "必须拒绝 {params}"
        );
    }
    for genre in (1..=19).filter(|&id| id != 5) {
        for params in [r#"{"jumpSpeed":186}"#, r#"{"checkpoint":0}"#] {
            assert!(
                blueprint::parse(&source(genre, "Isometric", params)).is_err(),
                "类型 {genre} 不应接收 {params}"
            );
        }
    }
}

#[test]
fn chapter_configuration_is_independent() {
    let first =
        blueprint::parse(&source(5, "Side", r#"{"jumpSpeed":170,"checkpoint":1}"#)).unwrap();
    let second = blueprint::parse(&source(
        5,
        "Isometric",
        r#"{"jumpSpeed":210,"checkpoint":2}"#,
    ))
    .unwrap();
    let mut both = first.clone();
    both.chapters.push(second.clone());
    let starts = both.chapter_starts().unwrap();
    assert_eq!(starts.len(), 2);
    let (game, _) = open(&both);
    let Rules::Story(story) = &game.rules else {
        panic!("应编译为章节")
    };
    for (index, jump, checkpoint) in [(0, 170, 1), (1, 210, 2)] {
        let Rules::Platform(r) = &story.scenes[starts[index]].rules else {
            panic!("平台规则缺失")
        };
        assert_eq!(r.jump, jump);
        assert_eq!(r.blocks[checkpoint].kind, platform::Kind::Checkpoint);
        assert_eq!(
            (r.blocks[checkpoint].travel, r.blocks[checkpoint].half),
            ([0; 3], 0)
        );
    }
    let first_rule = serde_json::to_vec(&story.scenes[starts[0]].rules).unwrap();
    let mut changed = both.clone();
    changed.chapters[0] = blueprint::parse(&source(
        5,
        "Isometric",
        r#"{"jumpSpeed":180,"checkpoint":3}"#,
    ))
    .unwrap();
    let (new_game, _) = open(&changed);
    let Rules::Story(edited) = &new_game.rules else {
        panic!("应编译为章节")
    };
    assert_eq!(
        serde_json::to_vec(&edited.scenes[starts[0]].rules).unwrap(),
        first_rule
    );
    assert_ne!(
        serde_json::to_vec(&story.scenes[starts[1]].rules).unwrap(),
        serde_json::to_vec(&edited.scenes[starts[1]].rules).unwrap()
    );
}

fn peak(view: &str, speed: u16, hold: usize) -> i32 {
    let spec = blueprint::parse(&source(5, view, &format!(r#"{{"jumpSpeed":{speed}}}"#))).unwrap();
    let (_, mut session) = open(&spec);
    let mut highest = state(&session).1.foot[1];
    let mut airborne = false;
    for tick in 0..96 {
        step(
            &mut session,
            Pad {
                held: [tick < hold, false, false, false],
                ..Pad::default()
            },
        );
        let frame = state(&session).1;
        highest = highest.max(frame.foot[1]);
        airborne |= frame.support.is_none();
        if airborne && frame.support == Some(0) {
            return highest;
        }
    }
    panic!("{view} 跳跃未落回起始台");
}

#[test]
fn jump_hold_and_speed_affect_height_in_side_and_isometric_views() {
    for view in ["Side", "Isometric"] {
        for speed in [170, 210] {
            let short = peak(view, speed, 1);
            let long = peak(view, speed, 96);
            assert!(long > short, "{view} 速度 {speed} 长按应比短按跳得高");
        }
        assert!(
            peak(view, 210, 96) > peak(view, 170, 96),
            "{view} 更高起跳速度应提升高度"
        );
    }
}

#[test]
fn falling_recovers_at_checkpoint_without_duplicate_pickups() {
    for view in ["Side", "Isometric"] {
        let spec = blueprint::parse(&source(
            5,
            view,
            r#"{"jumpSpeed":186,"checkpoint":1,"pickups":2}"#,
        ))
        .unwrap();
        let (game, mut session) = open(&spec);
        let mut flight = Flight::begin(&session, 1);
        assert!(flight.is_some(), "检查点应可从出生台到达");
        let mut count = 0;
        while let Some(pad) = Flight::next(&mut flight, &session, false) {
            step(&mut session, pad);
            count += 1;
            assert!(count <= 96);
        }
        let frame = state(&session).1;
        assert_eq!(frame.support, Some(1));
        assert_eq!(frame.collected.iter().copied().collect::<Vec<_>>(), [1]);
        let checkpoint = frame.checkpoint;
        for _ in 0..40 {
            if state(&session).1.support.is_none() {
                break;
            }
            step(
                &mut session,
                Pad {
                    axis: [-1000, 0],
                    ..Pad::default()
                },
            );
        }
        assert!(
            state(&session).1.support.is_none(),
            "必须真实离开检查点落入间隙"
        );
        for _ in 0..100 {
            if state(&session).1.failures > 0 {
                break;
            }
            step(&mut session, Pad::default());
        }
        let frame = state(&session).1;
        assert_eq!(frame.failures, 1);
        assert_eq!(frame.support, Some(1));
        assert_eq!(frame.foot, checkpoint);
        assert_eq!(frame.collected.iter().copied().collect::<Vec<_>>(), [1]);
        step(&mut session, Pad::default());
        assert_eq!(
            state(&session)
                .1
                .collected
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            [1]
        );
        let restored = game
            .resume(session.cursor().run, &session.save().unwrap())
            .unwrap();
        assert_eq!(restored.cursor(), session.cursor());
        assert_eq!(state(&restored).1.failures, 1);
        assert_eq!(
            state(&restored)
                .1
                .collected
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(state(&restored).1.foot, checkpoint);
    }
}
