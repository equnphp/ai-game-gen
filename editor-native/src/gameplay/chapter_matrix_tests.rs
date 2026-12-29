//! 十九类三关的结构、独立参数与回放绑定；不代替连续通关验收。
use super::{
    Game, Pad, Rules, View,
    blueprint::{self, Spec},
};
use uuid::Uuid;

fn chapter(genre: u8, view: View, seed: u16, title: &str) -> Spec {
    Spec {
        title: title.into(),
        genre,
        view,
        seed,
        difficulty: 2,
        length: 3,
        parameters: Default::default(),
        chapters: vec![],
    }
}

fn change_second(spec: &mut Spec) {
    let p = &mut spec.parameters;
    match spec.genre {
        1 => p.batch_minutes = Some(5),
        2 => p.stamina = Some(40),
        3 | 19 => p.top_speed = Some(600),
        4 | 5 | 15 => p.jump_buffer = Some(1),
        6 | 7 | 9 | 10 | 11 => p.health = Some(500),
        8 | 12 | 16 | 17 => p.team_health = Some(300),
        13 | 14 | 18 => p.seconds = Some(300),
        _ => panic!("未登记的玩法类型"),
    }
}

fn segments(game: &Game, starts: &[usize]) -> Vec<Vec<Vec<u8>>> {
    let Rules::Story(story) = &game.rules else {
        panic!("三关应编译成章节")
    };
    assert_eq!(starts.len(), 3);
    assert_eq!(starts[0], 0);
    assert!(starts[0] < starts[1] && starts[1] < starts[2]);
    assert!(starts[2] < story.scenes.len());
    (0..3)
        .map(|i| {
            let end = starts.get(i + 1).copied().unwrap_or(story.scenes.len());
            story.scenes[starts[i]..end]
                .iter()
                .map(|scene| serde_json::to_vec(&scene.rules).unwrap())
                .collect()
        })
        .collect()
}

fn first_input(genre: u8) -> Pad {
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

#[test]
fn three_chapters_are_independently_tunable_and_bind_replay() {
    for genre in 1..=19 {
        let mut source = chapter(genre, View::Side, 1, "第一关");
        source.chapters = vec![
            chapter(genre, View::Isometric, 2, "第二关"),
            chapter(genre, View::Spatial, 3, "第三关"),
        ];
        let text = serde_json::to_string(&source).unwrap();
        let parsed = blueprint::parse(&text)
            .unwrap_or_else(|error| panic!("类型 {genre} 原版解析：{error}"));
        assert_eq!(parsed, source, "类型 {genre} 原版回读不一致");
        let starts = parsed.chapter_starts().unwrap();
        let project = Uuid::from_u128(1);
        let snapshot = Uuid::from_u128(2);
        let run = Uuid::from_u128(3);
        let original = parsed.game(project, snapshot).unwrap();
        let Rules::Story(story) = &original.rules else {
            panic!("类型 {genre} 缺少章节")
        };
        for (i, &start) in starts.iter().enumerate() {
            assert_eq!(
                story.scenes[start].view,
                parsed.level(i).effective_view(),
                "类型 {genre} 第 {i} 关视角"
            );
        }
        assert_ne!(story.scenes[starts[0]].view, story.scenes[starts[1]].view);
        assert_ne!(story.scenes[starts[1]].view, story.scenes[starts[2]].view);
        assert_ne!(story.scenes[starts[0]].view, story.scenes[starts[2]].view);

        // 只通过第一关的真实输入产生回放，不能使用空存档冒充游玩。
        let mut session = original.clone().start(run).unwrap();
        assert_eq!(session.cursor().sequence, 0);
        assert!(
            session
                .control(first_input(genre))
                .unwrap_or_else(|error| panic!("类型 {genre} 输入：{error}"))
        );
        assert_eq!(session.cursor().sequence, 1, "类型 {genre} 首关输入未提交");
        let saved = session.save().unwrap();
        let restored = original.clone().resume(run, &saved).unwrap();
        assert_eq!(restored.cursor(), session.cursor(), "类型 {genre} 重开游标");
        assert_eq!(
            serde_json::to_value(restored.frame()).unwrap(),
            serde_json::to_value(session.frame()).unwrap(),
            "类型 {genre} 重开状态"
        );

        let mut edited = parsed.clone();
        change_second(&mut edited.chapters[0]);
        let edited_text = serde_json::to_string(&edited).unwrap();
        let reopened = blueprint::parse(&edited_text).unwrap();
        assert_eq!(reopened, edited, "类型 {genre} 修改版回读不一致");
        let edited_starts = reopened.chapter_starts().unwrap();
        assert_eq!(edited_starts, starts, "类型 {genre} 独立修改改变关段");
        let updated = reopened.game(project, snapshot).unwrap();
        let before = segments(&original, &starts);
        let after = segments(&updated, &edited_starts);
        assert_eq!(before[0], after[0], "类型 {genre} 第一关规则意外改变");
        assert_ne!(before[1], after[1], "类型 {genre} 第二关参数未改变实际规则");
        assert_eq!(before[2], after[2], "类型 {genre} 第三关规则意外改变");
        assert!(
            matches!(updated.resume(run, &saved), Err("GAMEPLAY_BINDING")),
            "类型 {genre} 修改规则后不应接受旧回放"
        );
    }
}
