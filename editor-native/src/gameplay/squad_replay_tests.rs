//! 直接生成原四字段回放，不依赖现版写入器替我们构造旧档。
use super::*;

fn battle(story_mode: bool, squad: Option<u16>) -> (Game, Action) {
    let player = |slot| arena::Role::Player { slot };
    let actor = |id, team, role, spawn| arena::Actor {
        id,
        team,
        role,
        spawn,
        hp: 10,
        speed: 0,
        power: 10,
        sight: 7000,
        hearing: 0,
        cooldown: 10,
    };
    let board = Rules::Arena(arena::Rules {
        width: 8,
        open: vec![true; 64],
        actors: vec![
            actor(1, 1, player(0), [3500, 3000]),
            actor(2, 1, player(1), [1500, 5000]),
            actor(10, 2, arena::Role::Guard, [5500, 2500]),
            actor(11, 2, arena::Role::Guard, [5500, 4000]),
        ],
        squad,
        arena_xp: None,
        respawn: None,
        memory: 6,
        score_limit: Some(2),
        checkpoints: vec![],
    });
    let action = Action::Arena(arena::Action { inputs: vec![] });
    let (rules, action) = if story_mode {
        let scene = story::Scene {
            view: View::Top,
            rules: board,
            exits: vec![story::Exit {
                goal: story::Goal::ArenaWin(2),
                to: None,
                requires: None,
                grant: None,
            }],
        };
        (
            Rules::Story(story::Rules {
                scenes: vec![scene],
                quest: None,
                chain: None,
                encounters: None,
                guides: None,
            }),
            Action::Story(story::Action::Play {
                scene: 0,
                input: Box::new(action),
            }),
        )
    } else {
        (board, action)
    };
    (
        Game {
            project: Uuid::from_u128(111),
            snapshot: Uuid::from_u128(222),
            view: View::Top,
            rules,
        },
        action,
    )
}

fn historical(game: &Game, run: Uuid, action: &Action, count: u32) -> Vec<u8> {
    #[derive(Serialize)]
    struct Old {
        format: &'static str,
        binding: [u8; 32],
        run: Uuid,
        entries: Vec<Entry>,
    }
    #[derive(Serialize)]
    struct Archive {
        replay: Old,
        checksum: [u8; 32],
    }
    let replay = Old {
        format: "gg-gameplay-replay/1",
        binding: digest(game).unwrap(),
        run,
        entries: if count == 0 {
            vec![]
        } else {
            vec![Entry {
                count,
                action: action.clone(),
            }]
        },
    };
    bytes(&Archive {
        checksum: digest(&replay).unwrap(),
        replay,
    })
    .unwrap()
}

fn score(frame: &Frame) -> u16 {
    let active = if let Frame::Story(story) = frame {
        story.current.as_ref()
    } else {
        frame
    };
    let Frame::Arena(arena) = active else {
        panic!()
    };
    arena.scores[&2]
}

#[test]
fn previous_policy_survives_reload_preview_retry_and_continuation() {
    let run = Uuid::from_u128(333);
    for nested in [false, true] {
        let (game, action) = battle(nested, Some(2));
        let request = Request {
            expected: Cursor { run, sequence: 0 },
            action: action.clone(),
        };
        let old = historical(&game, run, &action, 0);
        let mut legacy = game.clone().resume(run, &old).unwrap();
        let mut modern = game.clone().start(run).unwrap();
        assert_eq!(score(&legacy.preview(&request).unwrap()), 1);
        assert_eq!(score(&modern.preview(&request).unwrap()), 2);
        assert_eq!(legacy.save().unwrap(), old);
        legacy.advance(&request).unwrap();
        modern.advance(&request).unwrap();
        assert!(legacy.advance(&request).unwrap().duplicate);
        assert_eq!(legacy.save().unwrap(), historical(&game, run, &action, 1));
        assert_eq!(score(legacy.frame()), 1);
        assert_eq!(score(modern.frame()), 2);
        if let (Frame::Story(a), Frame::Story(b)) = (legacy.frame(), modern.frame()) {
            assert!(a.available.is_empty());
            assert_eq!(b.available, [0]);
        }
        // 首步新版已结束；老版仍有一位玩家，第二步必须能恢复且能合并同一批次。
        legacy
            .advance(&Request {
                expected: legacy.cursor(),
                action: action.clone(),
            })
            .unwrap();
        assert_eq!(legacy.save().unwrap(), historical(&game, run, &action, 2));
        for session in [&legacy, &modern] {
            let raw = session.save().unwrap();
            let reopened = game.clone().resume(run, &raw).unwrap();
            assert_eq!(reopened.save().unwrap(), raw);
            assert_eq!(
                bytes(reopened.frame()).unwrap(),
                bytes(session.frame()).unwrap()
            );
        }
    }
}

#[test]
fn plain_games_keep_their_bytes_and_reject_foreign_or_unknown_policies() {
    let run = Uuid::from_u128(444);
    for squad in [None, Some(1), Some(2)] {
        let (game, action) = battle(false, squad);
        let current = game.clone().start(run).unwrap().save().unwrap();
        if squad.is_none() {
            assert_eq!(current, historical(&game, run, &action, 0));
        }
        let mut save: Save = serde_json::from_slice(&current).unwrap();
        assert_eq!(
            save.replay.squad_ai,
            squad.map(|s| if s == 2 { 3 } else { 2 })
        );
        save.replay.squad_ai = Some(match squad {
            None => 2,
            Some(1) => 3,
            _ => 4,
        });
        save.checksum = digest(&save.replay).unwrap();
        assert!(matches!(
            game.clone().resume(run, &bytes(&save).unwrap()),
            Err(WRONG)
        ));
        let mut value: serde_json::Value = serde_json::from_slice(&current).unwrap();
        value["replay"]["squad_ai"] = serde_json::Value::Null;
        assert!(matches!(
            game.resume(run, &bytes(&value).unwrap()),
            Err(BAD)
        ));
    }
}

/// 首个居民日程动作已存在于旧版。新小队策略不能改变另一幕的当班身份与任务记忆。
#[test]
fn world_play_clock_and_later_squad_select_independent_replay_rules() {
    let input = serde_json::json!({
        "title":"河岸散步","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
        "parameters":{"guides":[
            {"chapter":1,"speaker":"青禾","greeting":"你好。","topics":[{"label":"路线","reply":"向东。"}],
             "life":{"faction":"河谷","rival":"高山","job":"信使","pace":25}},
            {"chapter":2,"speaker":"明川","greeting":"你好。","topics":[{"label":"路标","reply":"向南。"}],
             "life":{"faction":"高山","rival":"河谷","job":"守卫","pace":25}}
        ]},
        "chapters":[{"title":"桥头","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}]
    });
    let spec = blueprint::parse_current_chain_fixture(&input.to_string()).unwrap();
    let mut game = spec
        .game(Uuid::from_u128(555), Uuid::from_u128(666))
        .unwrap();
    let Rules::Story(path) = &mut game.rules else {
        panic!()
    };
    let Rules::Story(arena) = battle(true, Some(2)).0.rules else {
        panic!()
    };
    path.scenes[1].exits[0].to = Some(2);
    path.scenes.extend(arena.scenes);
    let run = Uuid::from_u128(777);
    let mut current = game.clone().start(run).unwrap();
    assert!(current.control(Pad::default()).unwrap());
    assert_eq!(current.squad_ai, Some(3));
    let initial = &current.entries[0].action;
    assert!(matches!(
        initial,
        Action::Story(story::Action::WorldPlay { .. })
    ));
    let old = historical(&game, run, initial, 1);
    let mut legacy = game.clone().resume(run, &old).unwrap();
    assert_eq!(legacy.save().unwrap(), old);
    for session in [&mut current, &mut legacy] {
        for _ in 1..1200 {
            assert!(session.control(Pad::default()).unwrap());
        }
        assert_eq!(session.local_guide().unwrap().0.speaker, "明川");
        let raw = session.save().unwrap();
        let recovered = game.clone().resume(run, &raw).unwrap();
        assert_eq!(recovered.squad_ai, session.squad_ai);
        assert_eq!(recovered.save().unwrap(), raw);
        assert_eq!(recovered.local_guide().unwrap().0.speaker, "明川");
    }
    assert_eq!(
        bytes(current.frame()).unwrap(),
        bytes(legacy.frame()).unwrap()
    );
}

// 用同一场地的已记录首帧验证第二版确实按原决策继续。只检查版本号无法发现偷偷切换新策略的错误。
#[test]
fn v2_and_v3_campaigns_resume_their_actual_movement() {
    let run = Uuid::from_u128(628);
    for nested in [false, true] {
        let (mut game, action) = battle(nested, Some(2));
        let r = match &mut game.rules {
            Rules::Story(story) => &mut story.scenes[0].rules,
            other => other,
        };
        let Rules::Arena(board) = r else { panic!() };
        for a in &mut board.actors {
            a.hp = 500;
            if a.team == 2 {
                a.speed = 80;
            }
        }
        board.actors[2].spawn = [5500, 3000];
        let mut modern = game.clone().start(run).unwrap();
        let mut saved: Save = serde_json::from_slice(&modern.save().unwrap()).unwrap();
        assert_eq!(saved.replay.squad_ai, Some(3));
        saved.replay.squad_ai = Some(2);
        saved.replay.entries.push(Entry {
            count: 1,
            action: action.clone(),
        });
        saved.checksum = digest(&saved.replay).unwrap();
        let archive = bytes(&saved).unwrap();
        let mut old = game.clone().resume(run, &archive).unwrap();
        let position = |s: &Session| {
            let Frame::Arena(b) = s.active().1 else {
                panic!()
            };
            b.bodies[&10].position
        };
        modern
            .advance(&Request {
                expected: modern.cursor(),
                action: action.clone(),
            })
            .unwrap();
        assert_eq!(old.save().unwrap(), archive);
        assert_eq!(position(&old), [5580., 3000.]);
        assert_eq!(position(&modern), [5500., 3000.]);
        for s in [&mut old, &mut modern] {
            for _ in 0..8 {
                let request = Request {
                    expected: s.cursor(),
                    action: action.clone(),
                };
                let expected = bytes(&s.preview(&request).unwrap()).unwrap();
                s.advance(&request).unwrap();
                assert_eq!(expected, bytes(s.frame()).unwrap());
            }
            let raw = s.save().unwrap();
            let again = game.clone().resume(run, &raw).unwrap();
            assert_eq!(raw, again.save().unwrap());
            assert_eq!(again.squad_ai, s.squad_ai);
            assert_eq!(bytes(again.frame()).unwrap(), bytes(s.frame()).unwrap());
        }
        assert_eq!(old.squad_ai, Some(2));
        assert_eq!(modern.squad_ai, Some(3));
    }
}
