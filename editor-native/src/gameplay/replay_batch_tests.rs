//! 批次回放与迟到请求的纯内存回归，不使用设备或外部存档。
use super::*;

fn game() -> Game {
    Game {
        project: Uuid::from_u128(1),
        snapshot: Uuid::from_u128(2),
        view: View::Top,
        rules: Rules::Arena(arena::Rules {
            squad: None,
            arena_xp: None,
            width: 4,
            open: vec![true; 16],
            actors: vec![arena::Actor {
                id: 1,
                team: 1,
                role: arena::Role::Player { slot: 0 },
                spawn: [1500, 1500],
                hp: 100,
                sight: 1000,
                hearing: 1000,
                speed: 100,
                power: 10,
                cooldown: 5,
            }],
            checkpoints: vec![],
            memory: 4,
            respawn: None,
            score_limit: None,
        }),
    }
}

// 两种都是合法固定步，但编码不同，便于验证压缩块的边界。
fn action(player: bool) -> Action {
    Action::Arena(arena::Action {
        inputs: if player {
            vec![arena::Input {
                slot: 0,
                actor: 1,
                stick: [0, 0],
                shoot: None,
            }]
        } else {
            vec![]
        },
    })
}

fn append(session: &mut Session, input: Action, count: u32) {
    for _ in 0..count {
        let before = session.cursor();
        let receipt = session
            .advance(&Request {
                expected: before,
                action: input.clone(),
            })
            .unwrap();
        assert!(!receipt.duplicate);
        assert_eq!(receipt.committed.sequence, before.sequence + 1);
        assert_eq!(receipt.committed, session.cursor());
    }
}

fn same(a: &Session, b: &Session) {
    assert_eq!(a.cursor(), b.cursor());
    assert_eq!(
        serde_json::to_vec(a.frame()).unwrap(),
        serde_json::to_vec(b.frame()).unwrap()
    );
    assert_eq!(a.save().unwrap(), b.save().unwrap());
}

fn retry(session: &mut Session, sequence: u32, original: Action, different: Action) {
    let before_cursor = session.cursor();
    let before_frame = serde_json::to_vec(session.frame()).unwrap();
    let before_save = session.save().unwrap();
    let expected = Cursor {
        run: before_cursor.run,
        sequence,
    };
    let receipt = session
        .advance(&Request {
            expected,
            action: original,
        })
        .unwrap();
    assert!(receipt.duplicate, "旧序号 {sequence} 应按原请求返回");
    assert_eq!(
        receipt.committed,
        Cursor {
            run: before_cursor.run,
            sequence: sequence + 1
        }
    );
    assert_eq!(
        session
            .advance(&Request {
                expected,
                action: different
            })
            .unwrap_err(),
        "GAMEPLAY_REPLAY_CONFLICT"
    );
    assert_eq!(session.cursor(), before_cursor);
    assert_eq!(serde_json::to_vec(session.frame()).unwrap(), before_frame);
    assert_eq!(session.save().unwrap(), before_save);
}

#[test]
fn long_repeated_block_survives_reload_and_appends_to_same_block() {
    let game = game();
    let run = Uuid::from_u128(3);
    let mut original = game.clone().start(run).unwrap();
    append(&mut original, action(false), 4096);
    assert_eq!(original.cursor().sequence, 4096);
    let initial = original.save().unwrap();
    let log: Save = serde_json::from_slice(&initial).unwrap();
    assert_eq!(log.replay.entries.len(), 1);
    assert_eq!(log.replay.entries[0].count, 4096);
    let mut restored = game.resume(run, &initial).unwrap();
    same(&original, &restored);
    for sequence in [0, 2048, 4095] {
        retry(&mut restored, sequence, action(false), action(true));
    }
    append(&mut original, action(false), 37);
    append(&mut restored, action(false), 37);
    same(&original, &restored);
    let log: Save = serde_json::from_slice(&restored.save().unwrap()).unwrap();
    assert_eq!(log.replay.entries.len(), 1);
    assert_eq!(log.replay.entries[0].count, 4133);
}

#[test]
fn alternating_blocks_retain_exact_old_sequences_and_merge_only_the_last() {
    let game = game();
    let run = Uuid::from_u128(3);
    let mut original = game.clone().start(run).unwrap();
    for (player, count) in [(false, 17), (true, 23), (false, 1), (true, 14), (false, 9)] {
        append(&mut original, action(player), count);
    }
    let saved = original.save().unwrap();
    let mut restored = game.clone().resume(run, &saved).unwrap();
    same(&original, &restored);
    let log: Save = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        log.replay
            .entries
            .iter()
            .map(|entry| entry.count)
            .collect::<Vec<_>>(),
        [17, 23, 1, 14, 9]
    );
    // 覆盖各块的首尾及长度为一的块，不把块号当作动作序号。
    for (sequence, player) in [
        (0, false),
        (16, false),
        (17, true),
        (39, true),
        (40, false),
        (41, true),
        (54, true),
        (55, false),
        (63, false),
    ] {
        retry(&mut restored, sequence, action(player), action(!player));
    }
    append(&mut original, action(false), 1);
    append(&mut restored, action(false), 1);
    append(&mut original, action(true), 1);
    append(&mut restored, action(true), 1);
    same(&original, &restored);
    let final_save = restored.save().unwrap();
    let log: Save = serde_json::from_slice(&final_save).unwrap();
    assert_eq!(
        log.replay
            .entries
            .iter()
            .map(|entry| entry.count)
            .collect::<Vec<_>>(),
        [17, 23, 1, 14, 10, 1]
    );
    same(&restored, &game.resume(run, &final_save).unwrap());
}

#[test]
fn adjacent_equivalent_runs_are_merged_and_failures_inside_a_run_are_preserved() {
    let mut game = game();
    let run = Uuid::from_u128(3);
    let mut s = game.clone().start(run).unwrap();
    append(&mut s, action(true), 18);
    let mut save: Save = serde_json::from_slice(&s.save().unwrap()).unwrap();
    save.replay.entries[0].count = 7;
    save.replay.entries.push(Entry {
        count: 11,
        action: action(true),
    });
    save.checksum = digest(&save.replay).unwrap();
    let normalized = game.clone().resume(run, &bytes(&save).unwrap()).unwrap();
    same(&s, &normalized);
    assert_eq!(normalized.ends, vec![18]);
    // 第二步已经通关。同一段的第三步仍须触发运行时拒绝，前两步不能以成功读档返回。
    let Rules::Arena(r) = &mut game.rules else {
        unreachable!()
    };
    r.checkpoints = vec![arena::Checkpoint {
        pads: vec![[1500, 1500]],
        radius: 100,
        hold: 2,
        require_clear: false,
    }];
    let mut completed = game.clone().start(run).unwrap();
    append(&mut completed, action(true), 2);
    let valid = completed.save().unwrap();
    let mut bad: Save = serde_json::from_slice(&valid).unwrap();
    bad.replay.entries[0].count = 3;
    bad.checksum = digest(&bad.replay).unwrap();
    assert!(matches!(
        game.clone().resume(run, &bytes(&bad).unwrap()),
        Err("ARENA_COMPLETE")
    ));
    same(&completed, &game.resume(run, &valid).unwrap());
}
