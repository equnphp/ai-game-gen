//! 用真实手柄输入验证多关衔接和关中回放，不直接写入世界状态。
use super::{Frame, Pad, Session, View, blueprint::Spec, sports};
use uuid::Uuid;

fn spec(genre: u8, view: View, seed: u16) -> Spec {
    Spec {
        title: "连续玩法".into(),
        genre,
        view,
        seed,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: vec![],
    }
}

fn tap(index: usize) -> Pad {
    Pad {
        press: Some(index),
        ..Pad::default()
    }
}

fn step(game: &mut Session, input: Pad, phase: &str) {
    let before = game.cursor();
    assert!(
        game.control(input)
            .unwrap_or_else(|error| panic!("{phase} 输入失败：{error}")),
        "{phase} 未产生有效动作"
    );
    assert_eq!(
        game.cursor().sequence,
        before.sequence + 1,
        "{phase} 游标未前进"
    );
}

fn scene(game: &Session) -> &super::story::State {
    let Frame::Story(state) = game.frame() else {
        panic!("多关游戏应是章节帧")
    };
    state
}

#[test]
fn workshop_then_resumed_race_reaches_playable_sports() {
    for sport in [13, 14] {
        for seed in [0, 27] {
            let mut config = spec(1, View::Top, seed);
            config.chapters = vec![
                spec(19, View::Isometric, seed),
                spec(sport, View::Spatial, seed),
            ];
            let game = config.game(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap();
            let run = Uuid::from_u128(3);
            let mut session = game.clone().start(run).unwrap();
            assert_eq!(session.view(), View::Top);
            assert!(matches!(session.active().1, Frame::Campaign(_)));
            assert!(session.commands().contains(&"安排制作"));
            assert!(scene(&session).available.is_empty());

            // 第一个推荐键按实际状态依次安排、推进并交付，不能跳过订单。
            for _ in 0..40 {
                if !scene(&session).available.is_empty() {
                    break;
                }
                assert_ne!(session.commands(), ["前进"], "订单未完成不能提前进入赛车");
                step(&mut session, tap(0), "生活模拟");
            }
            let Frame::Campaign(campaign) = session.active().1 else {
                panic!("仍应在生活模拟")
            };
            assert_eq!(campaign.stage, 100, "订单未真实交付");
            assert!(
                !scene(&session).available.is_empty(),
                "订单完成后应开放出口"
            );
            assert_eq!(session.commands(), ["前进"]);
            step(&mut session, tap(0), "进入赛车");
            assert_eq!(scene(&session).scene, 1);
            assert_eq!(session.view(), View::Isometric);
            assert!(matches!(session.active().1, Frame::Road(_)));
            assert_eq!(session.commands(), ["均衡车", "竞速车", "稳控车", "锦标赛"]);

            let gas = Pad {
                axis: [0, -1000],
                ..Pad::default()
            };
            for _ in 0..10 {
                step(&mut session, gas, "赛车起步");
                assert_eq!(session.commands(), ["油门", "漂移", "加速", "复位"]);
            }
            assert!(
                scene(&session).available.is_empty(),
                "不足一圈时不能进入球场"
            );
            let saved = session.save().unwrap();
            let cursor = session.cursor();
            let before = serde_json::to_value(session.frame()).unwrap();
            session = game.clone().resume(run, &saved).expect("赛车中途应可恢复");
            assert_eq!(session.cursor(), cursor);
            assert_eq!(serde_json::to_value(session.frame()).unwrap(), before);
            for _ in 0..1000 {
                if !scene(&session).available.is_empty() {
                    break;
                }
                step(&mut session, gas, "赛车续玩");
            }
            let Frame::Road(road) = session.active().1 else {
                panic!("仍应在赛车")
            };
            assert!(road.laps >= 1, "完成整圈后才能前进");
            assert_eq!(session.commands(), ["前进"]);
            step(&mut session, tap(0), "进入球场");
            assert_eq!(scene(&session).scene, 2);
            assert_eq!(session.view(), View::Spatial);
            assert!(matches!(session.active().1, Frame::Sports(_)));
            assert_eq!(
                session.commands()[0],
                if sport == 13 { "投篮" } else { "射门" }
            );
            assert_eq!(session.commands()[1], "传球");
            step(&mut session, tap(1), "球场传球");
            assert!(
                matches!(session.active().1, Frame::Sports(s) if matches!(s.ball, sports::Ball::Flight { .. })),
                "球场必须真实进入传球飞行状态"
            );
        }
    }
}
