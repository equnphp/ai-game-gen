//! 六类玩法共用手机的按下沿、长按和摇杆入口。读档后继续操作，不改帧或直接派发动作。
use super::{
    Frame, Game, Pad, Rules, Session, View, assembly, blueprint::Spec, duel, road, sports,
};
use uuid::Uuid;

fn start(genre: u8, length: u8, difficulty: u8, seed: u16) -> (Game, Session) {
    let game = Spec {
        title: "向前".into(),
        genre,
        view: if matches!(genre, 2 | 18) {
            View::Side
        } else {
            View::Spatial
        },
        seed,
        difficulty,
        length,
        parameters: Default::default(),
        chapters: vec![],
    }
    .game(Uuid::new_v4(), Uuid::new_v4())
    .unwrap();
    let s = game.clone().start(Uuid::new_v4()).unwrap();
    (game, s)
}

fn press(i: usize) -> Pad {
    Pad {
        press: Some(i),
        ..Pad::default()
    }
}

fn step(s: &mut Session, pad: Pad) {
    let before = s.cursor();
    assert!(s.control(pad).unwrap(), "输入未推进 {before:?}");
    assert_eq!(s.cursor().sequence, before.sequence + 1);
}

fn reload(game: &Game, s: &Session) -> Session {
    let bytes = s.save().unwrap();
    let restored = game.clone().resume(s.cursor().run, &bytes).unwrap();
    assert_eq!(restored.cursor(), s.cursor());
    assert_eq!(restored.save().unwrap(), bytes);
    assert_eq!(restored.poses(), s.poses());
    assert_eq!(restored.readout(), s.readout());
    assert_eq!(
        serde_json::to_vec(restored.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    restored
}

fn crossing(s: &Session) -> &assembly::State {
    let Frame::Assembly(state) = s.frame() else {
        panic!("应进入物理探索")
    };
    state
}

#[test]
fn climb_from_the_valley_or_connect_the_lifted_bridge_after_reload() {
    for bridge in [false, true] {
        let (game, mut s) = start(2, 4, 3, 3);
        let Rules::Assembly(r) = &game.rules else {
            panic!()
        };
        if bridge {
            // 刻意在施力与连接之间存档，松手后仍应根据两个锚点自动完成连接。
            step(&mut s, press(0));
            assert!(!crossing(&s).links.contains(&1));
            assert_eq!(crossing(&s).parts[1].at[1] + r.parts[1].size[1], r.spawn[1]);
            s = reload(&game, &s);
            step(&mut s, Pad::default());
            assert!(crossing(&s).links.contains(&1));
        }
        let mut valley = false;
        let mut climbed = false;
        for _ in 0..320 {
            if s.verdict().is_some() {
                break;
            }
            step(
                &mut s,
                Pad {
                    axis: [800, -500],
                    ..Pad::default()
                },
            );
            assert!(crossing(&s).recovery.is_none());
            valley |= crossing(&s).actor[1] == r.parts[1].size[1];
            if !climbed && crossing(&s).climbing.is_some() {
                s = reload(&game, &s);
                climbed = true;
            }
        }
        assert!(climbed);
        assert_eq!(valley, !bridge);
        assert_eq!(crossing(&s).support, Some(r.parts.last().unwrap().id));
        assert_eq!(s.verdict(), Some("到达终点"));
        assert!(!s.control(press(2)).unwrap());
    }
}

fn street(s: &Session) -> &road::State {
    let Frame::Road(state) = s.frame() else {
        panic!("应进入道路")
    };
    state
}

fn finish_route(s: &mut Session, pad: Pad, destination: u16) {
    for _ in 0..600 {
        if street(s).route.is_empty() {
            break;
        }
        step(s, pad);
    }
    assert!(street(s).route.is_empty(), "路线未走完 {:?}", street(s));
    assert_eq!(street(s).node, destination);
}

#[test]
fn city_requires_safe_transfers_and_resumes_a_braked_detour() {
    let (game, mut s) = start(3, 4, 3, 3);
    let idle = Pad::default();
    assert!(!s.control(press(1)).unwrap());
    step(&mut s, press(0));
    finish_route(&mut s, idle, 1);
    assert!(!s.control(press(0)).unwrap());
    step(&mut s, press(1));
    step(&mut s, press(0));
    assert_eq!(street(&s).route.front(), Some(&1));
    // 选好目的地后再封路，必须保留目的地并重算整条绕行路线。
    step(&mut s, press(2));
    assert_eq!(street(&s).destination, Some(2));
    assert_eq!(street(&s).route.front(), Some(&3));
    assert!(!street(&s).route.contains(&1));
    for _ in 0..3 {
        step(&mut s, idle);
    }
    step(&mut s, press(1));
    assert!(street(&s).driving && street(&s).speed > 0);
    for _ in 0..5 {
        step(
            &mut s,
            Pad {
                held: [false, false, false, true],
                ..idle
            },
        );
    }
    assert_eq!(street(&s).speed, 0);
    assert!(street(&s).offset > 0);
    s = reload(&game, &s);
    finish_route(&mut s, idle, 2);
    assert!(!s.control(press(0)).unwrap());
    step(&mut s, press(1));
    step(&mut s, press(0));
    finish_route(&mut s, idle, 3);
    assert!(!street(&s).driving && street(&s).closed.contains(&1));
    assert_eq!(street(&s).vehicle, 2);
    assert_eq!(s.verdict(), Some("到达终点"));
}

#[test]
fn underpass_skips_gate_then_boost_survives_reload_without_duplication() {
    let (game, mut s) = start(19, 6, 5, 30);
    let Rules::Road(r) = &game.rules else {
        panic!()
    };
    let gas = Pad {
        axis: [0, -1000],
        held: [false, true, false, false],
        ..Pad::default()
    };
    // 岔路入口左打，随后回正。桥下节点 4 与道具点 1 平面重合，不能拾取或算过门。
    for node in [4, 5, 2, 3, 0] {
        step(
            &mut s,
            if node == 4 {
                Pad {
                    axis: [-800, -550],
                    ..gas
                }
            } else {
                gas
            },
        );
        finish_route(&mut s, gas, node);
        assert_eq!((street(&s).next_gate, street(&s).laps), (0, 0));
        assert!(street(&s).held.is_empty());
    }
    step(&mut s, gas);
    finish_route(&mut s, gas, 1);
    assert_eq!(street(&s).next_gate, 1);
    assert!(street(&s).held.contains(&1));
    step(&mut s, press(2));
    for _ in 0..6 {
        step(&mut s, gas);
    }
    assert!(street(&s).drifting && street(&s).boost_ticks > 0);
    s = reload(&game, &s);
    let mut exceeded = false;
    for _ in 0..500 {
        if s.verdict().is_some() {
            break;
        }
        step(&mut s, gas);
        exceeded |= street(&s).speed > u32::from(r.max_speed);
    }
    assert!(exceeded);
    assert_eq!(
        (street(&s).node, street(&s).laps, street(&s).next_gate),
        (0, 1, 0)
    );
    assert!(street(&s).held.is_empty() && street(&s).spent.contains(&1));
    assert_eq!(s.verdict(), Some("到达终点"));
    assert!(!s.control(gas).unwrap());
}

fn field(s: &Session) -> &sports::State {
    let Frame::Sports(state) = s.frame() else {
        panic!("应进入球场")
    };
    state
}

fn score_and_restart(genre: u8, ticks: usize, points: u32) {
    use sports::Ball;
    let (game, mut s) = start(genre, 6, 5, 30);
    // 与开球直接打门对照，同一初始场地按传球应由接应队友控制球。
    let mut pass = game.clone().start(Uuid::new_v4()).unwrap();
    step(&mut pass, press(1));
    assert!(matches!(field(&pass).ball, Ball::Flight { .. }));
    for _ in 0..12 {
        if !matches!(field(&pass).ball, Ball::Flight { .. }) {
            break;
        }
        step(&mut pass, Pad::default());
    }
    assert!(matches!(field(&pass).ball, Ball::Held(2)));
    assert_eq!(field(&pass).score, [0, 0]);

    step(&mut s, press(0));
    for i in 1..ticks {
        assert!(
            matches!(field(&s).ball, Ball::Flight { .. }),
            "飞行中断于第 {i} 步"
        );
        assert_eq!(field(&s).score, [0, 0]);
        if i == ticks / 2 {
            s = reload(&game, &s);
        }
        step(&mut s, Pad::default());
    }
    assert_eq!(field(&s).score, [points, 0]);
    assert!(matches!(
        field(&s).ball,
        Ball::Dead {
            team: 1,
            reason: "score"
        }
    ));
    step(&mut s, Pad::default());
    assert!(matches!(field(&s).ball, Ball::Held(3)));
    assert_eq!(field(&s).score, [points, 0]);
}

#[test]
fn basketball_pass_and_three_pointer() {
    score_and_restart(13, 30, 3);
}

#[test]
fn soccer_pass_and_goal() {
    score_and_restart(14, 20, 1);
}

#[test]
fn basketball_baseline_sprint_aims_from_the_clamped_position() {
    let (game, mut s) = start(13, 6, 5, 30);
    let sprint = Pad {
        axis: [-1000, 0],
        held: [false, false, false, true],
        ..Pad::default()
    };
    for _ in 0..46 {
        step(&mut s, sprint);
    }
    assert_eq!(field(&s).positions[&1][0], 0);
    assert!(matches!(field(&s).ball, sports::Ball::Held(1)));
    // 同一底线点松手投与持续向外冲刺投，实际出手点相同。误用期望位置会偏出小篮圈。
    let mut moving = reload(&game, &s);
    step(&mut s, press(0));
    step(
        &mut moving,
        Pad {
            press: Some(0),
            ..sprint
        },
    );
    for run in [&mut s, &mut moving] {
        let sports::Ball::Flight { velocity, .. } = &field(run).ball else {
            panic!("未出手")
        };
        assert_eq!(velocity[0], 560.);
        for _ in 1..30 {
            step(run, Pad::default());
        }
        assert_eq!(field(run).score, [3, 0]);
    }
}

fn ring(s: &Session) -> &duel::State {
    let Frame::Duel(state) = s.frame() else {
        panic!("应进入格斗")
    };
    state
}

#[test]
fn confirmed_jab_cancels_into_heavy_after_reload_then_new_round_keeps_score() {
    let (game, mut s) = start(18, 2, 1, 0);
    let mut confirmed = false;
    let mut cancelled = false;
    for _ in 0..240 {
        if ring(&s).outcome.is_some() {
            break;
        }
        let [a, b] = &ring(&s).fighters;
        let input = match a.attack {
            Some(hit) if hit.strike == 0 && hit.contact == Some(duel::Contact::Hit) => press(1),
            Some(_) => Pad::default(),
            None if b.x - a.x > 1100 => Pad {
                axis: [1000, 0],
                ..Pad::default()
            },
            None => press(0),
        };
        // 仅在已看到轻击命中后才追击，保存时还未发出重击意图。
        if input.press == Some(1) && !confirmed {
            s = reload(&game, &s);
            confirmed = true;
        }
        step(&mut s, input);
        cancelled |= ring(&s).events.iter().any(|event| {
            matches!(
                event,
                duel::Event::Started {
                    player: 0,
                    strike: 1,
                    cancelled: Some(0)
                }
            )
        });
    }
    assert!(confirmed && cancelled);
    assert_eq!(ring(&s).outcome, Some(duel::Outcome::Win(0)));
    assert_eq!(ring(&s).fighters[1].hp, 0);
    assert_eq!(ring(&s).score, [1, 0]);
    assert!(!s.control(Pad::default()).unwrap());
    step(&mut s, press(0));
    assert_eq!((ring(&s).round, ring(&s).tick), (2, 0));
    assert!(ring(&s).outcome.is_none() && ring(&s).fighters[1].hp > 0);
    assert_eq!(ring(&s).score, [1, 0]);
}
