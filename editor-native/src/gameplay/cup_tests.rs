//! 编号 19 的真实作者配方。锦标赛只发送手柄输入，不替换帧、跳过检查点或代填成绩。
use super::{Action, Frame, Game, Pad, Request, Session, View, blueprint::Spec, road};
use uuid::Uuid;

fn circuit(view: View, seed: u16) -> Spec {
    Spec {
        title: format!("环湖赛 {seed}"),
        genre: 19,
        view,
        seed,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: vec![],
    }
}

fn start(spec: Spec) -> (Game, Session) {
    let game = spec
        .game(Uuid::from_u128(191), Uuid::from_u128(192))
        .unwrap();
    let session = game.clone().start(Uuid::from_u128(193)).unwrap();
    (game, session)
}

fn race(s: &Session) -> &road::State {
    let Frame::Road(state) = s.active().1 else {
        panic!("应处于赛车关")
    };
    state
}

fn resume(game: &Game, s: &mut Session) {
    let raw = s.save().unwrap();
    let restored = game.clone().resume(s.cursor().run, &raw).unwrap();
    assert_eq!(restored.cursor(), s.cursor());
    assert_eq!(restored.save().unwrap(), raw);
    assert_eq!(
        super::bytes(restored.frame()).unwrap(),
        super::bytes(s.frame()).unwrap()
    );
    // 积分、对手和动力学通过回放重新计算，单看序列化帧无法发现派生数据丢失。
    assert_eq!(race(&restored).cup_status(), race(s).cup_status());
    assert_eq!(race(&restored).race_telemetry(), race(s).race_telemetry());
    assert_eq!(race(&restored).standings(), race(s).standings());
    assert_eq!(restored.readout(), s.readout());
    assert_eq!(restored.commands(), s.commands());
    assert_eq!(restored.verdict(), s.verdict());
    *s = restored;
}

fn press(button: usize) -> Pad {
    Pad {
        press: Some(button),
        ..Default::default()
    }
}

fn drive(s: &mut Session, pad: Pad) {
    let before = s.cursor();
    assert!(
        s.control(pad).unwrap(),
        "输入未推进 {before:?} {:?}",
        s.commands()
    );
    assert_eq!(s.cursor().sequence, before.sequence + 1);
    assert_eq!(s.cursor().run, before.run);
}

// 每条边都是一道门，最后回到 0 才通过终点。限步使卡在某条边时能报告真实进度。
fn lap(game: &Game, s: &mut Session) {
    let gas = Pad {
        axis: [0, -1000],
        ..Default::default()
    };
    let mut gates = Vec::new();
    for tick in 0..1200 {
        assert!(s.verdict().is_none());
        if let Frame::Story(story) = s.frame() {
            assert!(story.available.is_empty(), "未过终点不得开放关卡出口");
        }
        let before = race(s).next_gate;
        drive(s, gas);
        let after = race(s).next_gate;
        if before != after {
            gates.push(after);
            if after == 0 {
                break;
            }
        }
        if tick == 0 {
            assert!(race(s).offset > 0, "首个驾驶步应已驶离起点");
            resume(game, s);
        }
    }
    assert_eq!(gates, [1, 2, 3, 0], "未按顺序过门 {:?}", s.readout());
    assert!(race(s).route.is_empty());
    assert_eq!(race(s).speed, 0);
}

fn finish_cup(game: &Game, s: &mut Session) {
    let chapter = s.scene_index();
    assert!(race(s).selecting_car());
    assert_eq!(s.commands().get(3), Some(&"锦标赛"));
    drive(s, press(3));
    let mut points = [0u16; 4];
    let mut wins = [0u8; 4];
    for round in 1..=3 {
        if round > 1 {
            // 压住油门过线不能误触下一站，必须重新按下按钮 0。
            let saved = s.save().unwrap();
            let held_gas = Pad {
                held: [true, false, false, false],
                ..Default::default()
            };
            assert!(!s.control(held_gas).unwrap());
            assert!(!s.control(press(3)).unwrap());
            assert_eq!(s.save().unwrap(), saved);
            drive(s, press(0));
        }
        assert_eq!(s.scene_index(), chapter);
        let started = race(s).cup_status().unwrap();
        assert_eq!(started.round, round);
        assert_eq!(started.points, points);
        assert!(!started.can_next && !started.finished);
        assert!(race(s).race_telemetry().is_some());
        assert_eq!(race(s).route.front(), Some(&0));
        lap(game, s);
        let status = race(s).cup_status().unwrap();
        assert_eq!(status.round, round);
        assert_eq!(status.can_next, round < 3);
        assert_eq!(status.finished, round == 3);
        assert_eq!(race(s).laps, if round == 3 { 3 } else { 0 });
        let mut awards = [0u16; 4];
        for (id, award) in awards.iter_mut().enumerate() {
            *award = status.points[id].checked_sub(points[id]).unwrap();
            wins[id] += u8::from(*award == 10);
        }
        awards.sort_unstable();
        assert_eq!(awards, [2, 4, 6, 10]);
        points = status.points;
        assert_eq!(status.total_points, points[0]);
        let ahead = (1..4)
            .filter(|&i| (points[i], wins[i]) > (points[0], wins[0]))
            .count();
        assert_eq!(status.rank, 1 + ahead);
        if round < 3 {
            assert!(s.verdict().is_none());
            if let Frame::Story(story) = s.frame() {
                assert!(story.available.is_empty(), "分站结算不能解锁下一关");
            }
            assert_eq!(s.commands(), ["下一站"]);
        }
        resume(game, s);
    }
}

#[test]
fn single_race_cup_only_finishes_after_three_recorded_rounds() {
    let (game, mut s) = start(circuit(View::Spatial, 7));
    finish_cup(&game, &mut s);
    assert!(s.verdict().is_some());
    assert!(s.commands().is_empty());
    let saved = s.save().unwrap();
    assert!(!s.control(press(0)).unwrap());
    assert_eq!(s.save().unwrap(), saved);
}

#[test]
fn series_requires_all_rounds_before_each_chapter_exit() {
    let mut spec = circuit(View::Top, 0);
    spec.chapters.push(circuit(View::Isometric, 27));
    let (game, mut s) = start(spec);
    for chapter in 0..2 {
        assert_eq!(s.scene_index(), chapter);
        assert!(race(&s).cup_status().is_none());
        finish_cup(&game, &mut s);
        assert_eq!(s.commands(), ["前进"]);
        assert!(s.verdict().is_none());
        drive(&mut s, press(0));
        resume(&game, &mut s);
    }
    assert_eq!(s.verdict(), Some("完成"));
}

#[test]
fn old_start_race_and_take_replays_remain_single_lap() {
    // 旧动作从当时的 JSON 形状解码，避免由新按键生成器悄悄升级首条回放。
    for raw in [
        r#"{"Road":{"StartRace":{"edge":0,"driver":1}}}"#,
        r#"{"Road":{"Take":{"edge":0}}}"#,
    ] {
        let (game, mut s) = start(circuit(View::Spatial, 7));
        let action: Action = serde_json::from_str(raw).unwrap();
        s.advance(&Request {
            expected: s.cursor(),
            action,
        })
        .unwrap();
        resume(&game, &mut s);
        lap(&game, &mut s);
        assert_eq!(race(&s).laps, 1);
        assert!(race(&s).cup_status().is_none());
        assert!(race(&s).race_telemetry().is_none());
        assert_eq!(s.verdict(), Some("到达终点"));
        resume(&game, &mut s);
    }
}
