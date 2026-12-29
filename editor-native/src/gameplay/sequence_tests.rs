//! 组合验收走真实动作、游标与存档。没有设置胜负、传送或替换当前帧的测试接口。
use super::{
    Action, Frame, Pad, Rules, Session, View,
    blueprint::{Spec, parse},
    story::{self, Goal},
    tap_jump::Flight,
};
use uuid::Uuid;

fn level(genre: u8) -> Spec {
    Spec {
        title: format!("第{genre}关"),
        genre,
        view: View::Isometric,
        seed: 0,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: vec![],
    }
}
fn start(spec: &Spec) -> Session {
    spec.game(Uuid::from_u128(1), Uuid::from_u128(2))
        .unwrap()
        .start(Uuid::from_u128(3))
        .unwrap()
}
fn press(s: &mut Session, key: usize) {
    assert!(
        s.control(Pad {
            press: Some(key),
            ..Pad::default()
        })
        .unwrap()
    )
}
fn state(s: &Session) -> &story::State {
    let Frame::Story(st) = s.frame() else {
        panic!()
    };
    st
}
#[test]
fn locked_and_stale_exits_cannot_replace_progress() {
    let mut spec = level(5);
    spec.chapters.push(level(12));
    let mut s = start(&spec);
    let exit = super::Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Exit { scene: 0, index: 0 }),
    };
    let initial = s.save().unwrap();
    assert!(matches!(s.advance(&exit), Err("STORY_LOCKED")));
    assert_eq!(s.save().unwrap(), initial);
    assert!(s.control(Pad::default()).unwrap());
    let moved = s.save().unwrap();
    assert!(s.advance(&exit).is_err());
    assert_eq!(s.save().unwrap(), moved);
    assert_eq!(state(&s).transitions, 0);
}
#[test]
fn reject_more_mandatory_match_time_than_a_run_can_hold() {
    let mut ball = level(13);
    ball.parameters.seconds = Some(300);
    ball.chapters = vec![ball.clone(); 10];
    assert!(ball.rules().is_ok());
    ball.chapters.push(ball.chapters[0].clone());
    assert!(matches!(ball.rules(), Err("GAMEPLAY_LIMIT")));
}
#[test]
fn all_nineteen_compile_as_both_first_and_last() {
    for genre in 1..=19 {
        let mut spec = level(genre);
        spec.chapters = vec![level(genre)];
        let s = start(&spec);
        assert_eq!(s.scene_index(), 0);
        assert!(!state(&s).complete);
        let json = serde_json::to_string(&spec).unwrap();
        assert_eq!(parse(&json).unwrap(), spec);
        assert_eq!(spec.describe(), json);
    }
}
#[test]
fn local_facts_are_not_scene_or_level_numbers() {
    let mut spec = level(4);
    spec.chapters = vec![level(4), level(3), level(12)];
    assert_eq!(spec.chapter_starts().unwrap(), [0, 2, 4, 5]);
    let Rules::Story(r) = spec.rules().unwrap() else {
        panic!()
    };
    let edges = r.scenes.iter().map(|s| &s.exits[0]).collect::<Vec<_>>();
    assert_eq!(
        edges.iter().map(|e| e.to).collect::<Vec<_>>(),
        [Some(1), Some(2), Some(3), Some(4), Some(5), None]
    );
    assert_eq!((edges[0].grant, edges[1].requires), (Some(1), Some(1)));
    assert_eq!((edges[2].grant, edges[3].requires), (Some(2), Some(2)));
    assert!(matches!(edges[4].goal, Goal::FootArrived(3)));
    assert!(matches!(edges[5].goal, Goal::TacticsWin(0)));
    start(&spec);
}
#[test]
fn no_implicit_tuning_and_no_nested_or_empty_tail() {
    let mut spec = level(7);
    spec.parameters.health = Some(310);
    spec.chapters.push(level(11));
    spec.chapters[0].parameters.health = Some(410);
    let Rules::Story(r) = spec.rules().unwrap() else {
        panic!()
    };
    for (scene, hp) in r.scenes.iter().zip([310, 410]) {
        let Rules::Arena(a) = &scene.rules else {
            panic!()
        };
        assert_eq!(a.actors[0].hp, hp)
    }
    let mut v = serde_json::to_value(&spec).unwrap();
    for bad in [
        serde_json::json!(null),
        serde_json::json!([]),
        serde_json::json!([spec.clone()]),
        serde_json::json!([{"id":1}]),
    ] {
        v["chapters"] = bad;
        assert!(parse(&v.to_string()).is_err());
    }
    spec.chapters = vec![level(4); 15];
    start(&spec);
    spec.chapters.push(level(4));
    assert!(spec.validate().is_err());
}
#[test]
fn city_requires_walking_after_parking_then_board_uses_the_current_scene() {
    let mut spec = level(3);
    spec.view = View::Top;
    spec.chapters.push(level(12));
    let mut s = start(&spec);
    for key in [0, 1, 0, 1, 0] {
        assert!(state(&s).available.is_empty());
        press(&mut s, key);
        for _ in 0..500 {
            if matches!(s.active().1,Frame::Road(st) if st.route.is_empty()) {
                break;
            }
            s.control(Pad::default()).unwrap();
        }
    }
    assert!(matches!(s.active().1,Frame::Road(st) if st.vehicle==2 && st.node==3 && !st.driving));
    assert_eq!(state(&s).available, [0]);
    press(&mut s, 0);
    assert_eq!(s.view(), View::Isometric);
    let cell = s.board().unwrap().1.roster[0].cell + 2;
    let chosen = s.select_cell(cell).unwrap();
    assert!(
        matches!(&chosen.request.action,Action::Story(story::Action::Play{scene:1,input}) if matches!(**input,Action::Tactics(_)))
    );
    let committed = s.advance(&chosen.request).unwrap();
    assert!(!committed.duplicate);
    assert!(s.advance(&chosen.request).unwrap().duplicate);
    assert_eq!(s.cursor(), committed.committed);
}
#[test]
fn lose_duel_and_retry_does_not_repeat_finished_platform() {
    let mut spec = level(5);
    spec.view = View::Side;
    let mut fight = level(18);
    fight.parameters.health = Some(20);
    spec.chapters.push(fight);
    let mut s = start(&spec);
    for block in 1..=3 {
        let mut path = Flight::begin(&s, block);
        assert!(path.is_some());
        while let Some(p) = Flight::next(&mut path, &s, false) {
            assert!(s.control(p).unwrap())
        }
    }
    press(&mut s, 0);
    let id = s.cursor().run;
    for _ in 0..2000 {
        if s.retry_scene() {
            break;
        }
        assert!(s.control(Pad::default()).unwrap());
    }
    assert!(s.retry_scene());
    assert_eq!(s.commands(), ["下一局", "重试"]);
    let old = s.cursor();
    assert!(!s.control(Pad::default()).unwrap());
    press(&mut s, 1);
    assert_eq!(s.cursor().sequence, old.sequence + 1);
    assert!(!s.retry_scene());
    assert!(matches!(s.active().1,Frame::Duel(d) if d.tick==0 && d.outcome.is_none()));
    let saved = s.save().unwrap();
    let recovered = spec
        .game(Uuid::from_u128(1), Uuid::from_u128(2))
        .unwrap()
        .resume(id, &saved)
        .unwrap();
    assert_eq!(recovered.save().unwrap(), saved);
    assert_eq!(state(&recovered).transitions, 1);
    assert_eq!(state(&recovered).scene, 1);
    assert!(state(&recovered).facts.contains(&1));
}
