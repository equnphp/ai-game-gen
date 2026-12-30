//! 一局内完成三关，不调用调试跳关。每次实际达成出口后保存、恢复，再按键进入下一幕。
use super::{Frame, Game, Pad, Session, View, blueprint::Spec, course_tests, sports, story};
use uuid::Uuid;
fn world(s: &Session) -> &story::State {
    let Frame::Story(w) = s.frame() else {
        panic!("不是同一故事")
    };
    w
}
fn input(s: &mut Session, p: Pad) {
    let before = s.cursor();
    assert!(
        s.control(p).unwrap(),
        "输入未执行 {:?} {:?}",
        before,
        s.commands()
    );
    assert_eq!(s.cursor().run, before.run);
    assert_eq!(s.cursor().sequence, before.sequence + 1);
}
fn tap(s: &mut Session, i: usize) {
    assert!(i < s.commands().len());
    input(
        s,
        Pad {
            press: Some(i),
            ..Default::default()
        },
    )
}
fn resume(g: &Game, s: &mut Session) {
    let cursor = s.cursor();
    let raw = s.save().unwrap();
    let restored = g.clone().resume(cursor.run, &raw).unwrap();
    assert_eq!(restored.cursor(), cursor);
    assert_eq!(restored.save().unwrap(), raw);
    assert_eq!(restored.commands(), s.commands());
    assert_eq!(
        super::bytes(restored.frame()).unwrap(),
        super::bytes(s.frame()).unwrap()
    );
    *s = restored;
}
fn play_scene(s: &mut Session) {
    // 平台和格斗与单章的按键逻辑共用，真实执行二段跳、踩踏、格挡和出招。
    if matches!(s.active().1, Frame::Duel(_)) {
        course_tests::win_duel(s);
        return;
    }
    for _ in 0..2200 {
        if !world(s).available.is_empty() {
            return;
        }
        let pad = match s.active().1 {
            Frame::Platform(_) => {
                course_tests::next_column(s);
                continue;
            }
            Frame::Assembly(_) => Pad {
                axis: [800, -500],
                ..Default::default()
            },
            Frame::Campaign(_) => {
                tap(s, 0);
                continue;
            }
            Frame::Road(r) => {
                if matches!(s.active().0,super::Rules::Road(rules) if !rules.checkpoints.is_empty())
                {
                    Pad {
                        axis: [0, -1000],
                        held: [true, true, false, false],
                        press: r.held.contains(&1).then_some(2),
                        ..Default::default()
                    }
                } else if r.route.is_empty() {
                    let transfer = matches!((r.node, r.driving), (1, false) | (2, true));
                    tap(s, usize::from(transfer));
                    continue;
                } else {
                    Pad::default()
                }
            }
            Frame::Sports(f) => {
                // 持球出手或死球重新开球；失去球权后追防抢断，裁判和时钟由真实场地推进。
                let shoot = matches!(
                    f.ball,
                    sports::Ball::Held(1 | 2) | sports::Ball::Dead { team: 0, .. }
                );
                Pad {
                    held: [false, false, !shoot, false],
                    press: shoot.then_some(0),
                    ..Default::default()
                }
            }
            _ => panic!("不应进入其他规则"),
        };
        input(s, pad);
    }
    panic!("超出单幕预算：{:?}", s.readout());
}

// 每种玩法独立验证原混合视角，以及三种视角各自的完整三关。
// 只更新作者投影，规则、地图、难度、存档路径和输入策略完全相同。
pub(super) fn run_views(mut spec: Spec, mut play: impl FnMut(&Spec)) {
    play(&spec);
    for view in [View::Side, View::Isometric, View::Spatial] {
        spec.view = view;
        for level in &mut spec.chapters {
            level.view = view;
        }
        play(&spec);
    }
}

fn run(genre: u8) {
    let make = |i: u8| {
        let mut l = Spec {
            genre,
            view: [View::Side, View::Isometric, View::Spatial][i as usize],
            title: format!("第{}段", i + 1),
            difficulty: 1,
            length: 2,
            seed: i.into(),
            parameters: Default::default(),
            chapters: Vec::new(),
        };
        if matches!(genre, 13 | 14) {
            l.parameters.seconds = Some(10 + u16::from(i));
        }
        if genre == 1 {
            l.parameters.batch_minutes = Some(10 + u16::from(i) * 5)
        }
        if matches!(genre, 3 | 19) {
            l.parameters.top_speed = Some(400 + 50 * u16::from(i))
        }
        if genre == 2 {
            l.parameters.stamina = Some(180 + 10 * u16::from(i))
        }
        l
    };
    let mut spec = make(0);
    spec.chapters = vec![make(1), make(2)];
    run_views(spec, play_book);
}

fn play_book(spec: &Spec) {
    let genre = spec.genre;
    let starts = spec.chapter_starts().unwrap();
    let g = spec
        .game(Uuid::from_u128(900), Uuid::from_u128(901))
        .unwrap();
    let run = Uuid::from_u128(902);
    let mut s = g.clone().start(run).unwrap();
    let count = if genre == 4 { 6 } else { 3 };
    for scene in 0..count {
        assert_eq!(s.scene_index(), scene);
        assert!(world(&s).available.is_empty());
        let chapter = starts.partition_point(|v| *v <= scene) - 1;
        assert_eq!(s.view(), spec.level(chapter).effective_view());
        play_scene(&mut s);
        assert_eq!(world(&s).available, [0]);
        assert_eq!(s.commands(), ["前进"]);
        resume(&g, &mut s);
        tap(&mut s, 0);
        assert_eq!(world(&s).transitions as usize, scene + 1);
    }
    assert_eq!(s.cursor().run, run);
    assert_eq!(s.verdict(), Some("完成"));
    resume(&g, &mut s);
    assert!(s.commands().is_empty());
    assert!(world(&s).complete);
}
macro_rules! series { ($($name:ident=$id:literal),+) => { $(#[test]fn $name(){run($id)})+ } }
series!(
    workshop = 1,
    bridge = 2,
    city = 3,
    castle = 4,
    platform = 5,
    basketball = 13,
    football = 14,
    ability = 15,
    duel = 18,
    race = 19
);
