//! 使用正式输入和回放路径核对跨类型续玩；不依赖设备、文件或模型。
use super::{Game, Pad, Save, Session, View, blueprint::Spec, digest};
use serde_json::Value;
use uuid::Uuid;

fn game(genre: u8, seed: u16) -> Game {
    Spec {
        title: "存档回归".into(),
        genre,
        view: if matches!(genre, 2 | 4 | 5 | 15 | 18) {
            View::Side
        } else {
            View::Isometric
        },
        seed,
        difficulty: 2,
        length: 4,
        parameters: Default::default(),
        chapters: vec![],
    }
    .game(Uuid::from_u128(1), Uuid::from_u128(2))
    .unwrap_or_else(|error| panic!("类型 {genre} 种子 {seed} 无法创建规则：{error}"))
}

fn initial_pad(genre: u8) -> Pad {
    // 各类型使用实际主交互：运球传球、赛车起步、移动或推荐操作。
    match genre {
        13 | 14 => Pad {
            press: Some(1),
            ..Pad::default()
        },
        19 => Pad {
            axis: [0, -1000],
            ..Pad::default()
        },
        4 | 5 | 15 => Pad {
            axis: [700, 0],
            press: Some(0),
            ..Pad::default()
        },
        6 | 7 | 9 | 10 | 11 => Pad {
            axis: [500, 0],
            other: [0, 500],
            press: Some(0),
            ..Pad::default()
        },
        _ => Pad {
            press: Some(0),
            ..Pad::default()
        },
    }
}

fn continue_pad(genre: u8) -> Pad {
    match genre {
        13 | 14 => Pad::default(), // 传球飞行使用固定步继续。
        19 => Pad {
            axis: [0, -1000],
            ..Pad::default()
        },
        4 | 5 | 15 => Pad {
            axis: [700, 0],
            ..Pad::default()
        },
        6 | 7 | 9 | 10 | 11 => Pad {
            axis: [500, 0],
            other: [0, 500],
            ..Pad::default()
        },
        _ => Pad {
            press: Some(0),
            ..Pad::default()
        },
    }
}

fn world(session: &Session) -> Value {
    serde_json::to_value(session.frame()).expect("世界帧必须可序列化")
}

fn assert_nonempty_world(frame: &Value, genre: u8, seed: u16) {
    let state = frame
        .as_object()
        .and_then(|outer| outer.values().next())
        .and_then(Value::as_object)
        .expect("世界帧必须带有结构化状态");
    assert!(!state.is_empty(), "类型 {genre} 种子 {seed} 世界状态为空");
}

fn advance(session: &mut Session, pad: Pad, genre: u8, seed: u16, phase: &str) {
    let before = session.cursor();
    let changed = session
        .control(pad)
        .unwrap_or_else(|error| panic!("类型 {genre} 种子 {seed} {phase} 输入失败：{error}"));
    assert!(changed, "类型 {genre} 种子 {seed} {phase} 未产生有效交互");
    assert_eq!(
        session.cursor().run,
        before.run,
        "类型 {genre} 种子 {seed} 运行号改变"
    );
    assert_eq!(
        session.cursor().sequence,
        before.sequence + 1,
        "类型 {genre} 种子 {seed} {phase} 游标不连续"
    );
}

#[test]
fn all_nineteen_genres_resume_and_continue_from_real_pad_input() {
    for genre in 1..=19 {
        for seed in [0, 27, u16::MAX] {
            let game = game(genre, seed);
            let run = Uuid::from_u128(3);
            let mut original = game
                .clone()
                .start(run)
                .unwrap_or_else(|error| panic!("类型 {genre} 种子 {seed} 无法启动：{error}"));
            let initial = world(&original);
            assert_nonempty_world(&initial, genre, seed);
            advance(&mut original, initial_pad(genre), genre, seed, "首次交互");
            let saved_world = world(&original);
            assert_nonempty_world(&saved_world, genre, seed);
            assert_ne!(
                saved_world, initial,
                "类型 {genre} 种子 {seed} 首次交互没有改变世界"
            );
            let saved = original.save().expect("已提交交互应可保存");
            assert!(!saved.is_empty(), "类型 {genre} 种子 {seed} 存档为空");
            let mut resumed = game
                .clone()
                .resume(run, &saved)
                .unwrap_or_else(|error| panic!("类型 {genre} 种子 {seed} 读档失败：{error}"));
            assert_eq!(
                resumed.cursor(),
                original.cursor(),
                "类型 {genre} 种子 {seed} 读档游标不同"
            );
            assert_eq!(
                world(&resumed),
                saved_world,
                "类型 {genre} 种子 {seed} 读档世界不同"
            );
            assert_eq!(
                resumed.poses(),
                original.poses(),
                "类型 {genre} 种子 {seed} 读档姿态不同"
            );

            let before = world(&resumed);
            advance(&mut original, continue_pad(genre), genre, seed, "原局续玩");
            advance(&mut resumed, continue_pad(genre), genre, seed, "读档续玩");
            assert_eq!(
                resumed.cursor(),
                original.cursor(),
                "类型 {genre} 种子 {seed} 续玩游标不同"
            );
            assert_eq!(
                world(&resumed),
                world(&original),
                "类型 {genre} 种子 {seed} 续玩世界不同"
            );
            assert_ne!(
                world(&resumed),
                before,
                "类型 {genre} 种子 {seed} 续玩未改变世界"
            );
            assert_eq!(
                resumed.save().unwrap(),
                original.save().unwrap(),
                "类型 {genre} 种子 {seed} 续玩存档不同"
            );
        }
    }
}

#[test]
fn every_genre_rejects_wrong_snapshot_project_run_and_replay_version() {
    for genre in 1..=19 {
        let game = game(genre, 27);
        let run = Uuid::from_u128(3);
        let mut session = game.clone().start(run).unwrap();
        advance(&mut session, initial_pad(genre), genre, 27, "绑定前交互");
        let saved = session.save().unwrap();
        assert!(
            matches!(
                game.clone().resume(Uuid::from_u128(4), &saved),
                Err("GAMEPLAY_BINDING")
            ),
            "类型 {genre} 接受了错误运行号"
        );
        let mut other = game.clone();
        other.snapshot = Uuid::from_u128(5);
        assert!(
            matches!(other.resume(run, &saved), Err("GAMEPLAY_BINDING")),
            "类型 {genre} 接受了其他快照"
        );
        let mut other = game.clone();
        other.project = Uuid::from_u128(6);
        assert!(
            matches!(other.resume(run, &saved), Err("GAMEPLAY_BINDING")),
            "类型 {genre} 接受了其他工程"
        );
        // 重算校验和以隔离版本校验，避免只测到文件损坏。
        let mut altered: Save = serde_json::from_slice(&saved).unwrap();
        altered.replay.format = "gg-gameplay-replay/2".into();
        altered.checksum = digest(&altered.replay).unwrap();
        let wrong_version = serde_json::to_vec(&altered).unwrap();
        assert!(
            matches!(game.resume(run, &wrong_version), Err("GAMEPLAY_BINDING")),
            "类型 {genre} 接受了错误回放版本"
        );
    }
}
