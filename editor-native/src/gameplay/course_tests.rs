//! 所有动作都走宿主同一条 Pad 输入路径，不修改支撑、能力、战斗结果或章节事实。
use super::{Frame, Pad, Rules, Session, View, blueprint::Spec, duel, platform, story};
use uuid::Uuid;

fn chapter(s: &Session) -> &story::State {
    let Frame::Story(state) = s.frame() else {
        panic!("缺少章节")
    };
    state
}

fn stage(s: &Session) -> (&platform::Rules, &platform::State) {
    let (Rules::Platform(r), Frame::Platform(f)) = s.active() else {
        panic!("应处于平台关卡")
    };
    (r, f)
}

fn pad(s: &mut Session, right: bool, jump: bool) {
    let edge = jump && !stage(s).1.jump_held;
    assert!(
        s.control(Pad {
            axis: [if right { 1000 } else { 0 }, 0],
            held: [jump, false, false, false],
            press: edge.then_some(0),
            ..Pad::default()
        })
        .unwrap()
    );
}

// 在平台边缘前约三步起跳。一次性踩踏块和其底座共用一列，反弹后仍落回本列。
pub(super) fn next_column(s: &mut Session) {
    let (r, f) = stage(s);
    let source = f.support.unwrap();
    let from = &r.blocks[source];
    let target = r.blocks.iter().find(|b| b.min[0] > from.min[0]).unwrap();
    let target_x = target.min[0];
    let centre = (target.min[0] + target.max[0]) / 2;
    let double = from.kind == platform::Kind::DoubleJump;
    let failures = f.failures;
    for _ in 0..40 {
        let (r, f) = stage(s);
        let b = &r.blocks[source];
        let right = b.origin(f.tick)[0] + b.max[0] - b.min[0];
        if f.foot[0] >= right - 320 {
            break;
        }
        pad(s, true, false);
    }
    assert_eq!(stage(s).1.support, Some(source));
    assert!(!stage(s).1.jump_held);
    let mut used = false;
    for t in 0..100 {
        // 到达首次抛物线的下落段时松开一帧，再按下形成真实二段跳边沿。
        let right = stage(s).1.foot[0] < centre - 50;
        pad(s, right, !double || t != 22);
        let (r, f) = stage(s);
        assert_eq!(f.failures, failures);
        used |= f.air_used;
        if let Some(i) = f.support {
            assert_eq!(r.blocks[i].min[0], target_x);
            assert_eq!(used, double);
            return;
        }
    }
    panic!("没有落到下一列");
}

fn fall_and_recover(s: &mut Session, late_jump: bool) {
    let before = stage(s).1.failures;
    for _ in 0..40 {
        if stage(s).1.support.is_none() {
            break;
        }
        pad(s, true, false);
    }
    assert!(stage(s).1.support.is_none());
    if late_jump {
        // 把离台宽限用到最后一帧，单跳仍不应绕开能力要求。
        for _ in 0..5 {
            if stage(s).1.grace <= 1 {
                break;
            }
            pad(s, true, false);
        }
        assert_eq!(stage(s).1.grace, 1);
    }
    for _ in 0..90 {
        pad(s, late_jump, late_jump);
        let (_, f) = stage(s);
        assert!(!f.air_used);
        if f.failures > before {
            assert_eq!(f.support, Some(0));
            return;
        }
    }
    panic!("应落入间隙并恢复到安全点");
}

fn advance_scene(s: &mut Session) {
    assert_eq!(chapter(s).available, [0]);
    assert_eq!(s.commands(), ["前进"]);
    assert!(
        s.control(Pad {
            press: Some(0),
            ..Pad::default()
        })
        .unwrap()
    );
}

pub(super) fn win_duel(s: &mut Session) {
    // 从已看到的防住、收招与命中状态决定反击。对手已经不再按旧固定周期出招。
    let mut blocked = false;
    let mut followed = false;
    for _ in 0..600 {
        let (Rules::Duel(r), Frame::Duel(f)) = s.active() else {
            panic!("应转入格斗")
        };
        if let Some(outcome) = f.outcome {
            assert_eq!(outcome, duel::Outcome::Win(0));
            assert!(blocked && followed, "应完成防御反击和轻击确认追击");
            return;
        }
        let [a, b] = &f.fighters;
        let opening = b
            .attack
            .is_some_and(|hit| hit.contact == Some(duel::Contact::Block));
        blocked |= opening;
        let range = r.strikes[0].forward[1] + r.hurt_radius;
        let press = match a.attack {
            Some(hit) if hit.strike == 0 && hit.contact == Some(duel::Contact::Hit) => {
                followed = true;
                Some(1)
            }
            None if opening && (a.x - b.x).abs() < range && f.tick + 1 >= a.block_until => Some(0),
            _ => None,
        };
        assert!(
            s.control(Pad {
                press,
                held: [false, false, false, press.is_none()],
                ..Pad::default()
            })
            .unwrap()
        );
    }
    panic!("第二场未能结束");
}

fn run(genre: u8, difficulty: u8, length: u8, seed: u16, view: View, recover: bool) {
    let game = Spec {
        title: "攀越".into(),
        parameters: Default::default(),
        chapters: vec![],
        genre,
        difficulty,
        length,
        seed,
        view,
    }
    .game(Uuid::new_v4(), Uuid::new_v4())
    .unwrap();
    let run = Uuid::new_v4();
    let mut s = game.clone().start(run).unwrap();
    assert!(chapter(&s).available.is_empty());
    if recover {
        next_column(&mut s);
        if genre == 4 {
            next_column(&mut s);
            assert_eq!(stage(&s).1.stomped.len(), 1);
        }
        fall_and_recover(&mut s, genre == 15);
        s = game.clone().resume(run, &s.save().unwrap()).unwrap();
        assert_eq!(stage(&s).1.double, genre == 15);
        assert_eq!(stage(&s).1.stomped.len(), usize::from(genre == 4));
    }
    for _ in 0..=length {
        next_column(&mut s);
    }
    let (r, f) = stage(&s);
    assert_eq!(f.support, Some(r.blocks.len() - 1));
    assert_eq!(f.failures, u32::from(recover));
    assert_eq!(f.double, genre == 15);
    assert_eq!(f.stomped.len(), usize::from(genre == 4));
    advance_scene(&mut s);
    if genre == 4 {
        assert_eq!(chapter(&s).scene, 1);
        assert!(chapter(&s).facts.contains(&1));
        assert!(chapter(&s).available.is_empty());
        win_duel(&mut s);
        advance_scene(&mut s);
    }
    assert!(chapter(&s).complete);
    let restored = game.resume(run, &s.save().unwrap()).unwrap();
    assert!(chapter(&restored).complete);
    assert_eq!(restored.cursor(), s.cursor());
}

#[test]
fn reach_checkpoint_and_exit_through_pad() {
    for genre in [4, 5, 15] {
        for (difficulty, length) in [(1, 2), (3, 4), (5, 6)] {
            // 覆盖全部三种地形高度相位、种子上界及不同视图。
            for (seed, view) in [
                (0, View::Side),
                (1, View::Spatial),
                (2, View::Isometric),
                (u16::MAX, View::Top),
            ] {
                run(genre, difficulty, length, seed, view, false);
            }
        }
    }
}

#[test]
fn stomp_removal_and_missed_double_jump_survive_replay() {
    for genre in [4, 15] {
        run(genre, 1, 2, 1, View::Side, true);
        run(genre, 5, 6, u16::MAX, View::Spatial, true);
    }
}
