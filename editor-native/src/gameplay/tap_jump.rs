//! 点台起跳只规划一次普通跳。控制器逐步消费普通过程输入，不写角色位置或关卡状态。
use super::{
    Cursor, Frame, Pad, Session,
    platform::{Action, Rules, State},
};
const HORIZON: usize = 96;
const WAIT_LIMIT: usize = 144;

pub(crate) fn plan(r: &Rules, s: &State, target: usize) -> Option<Vec<Action>> {
    plan_with_wait(r, s, target, r.pendulums > 0)
}

fn plan_with_wait(r: &Rules, s: &State, target: usize, allow_wait: bool) -> Option<Vec<Action>> {
    r.blocks.get(target)?;
    let support = s.support?;
    if support == target
        || s.stomped.contains(&target)
        || s.jump_held
        || s.foot[1] <= r.kill_y
        || r.speed <= 0
    {
        return None;
    }
    // 所有等待与预测共用旧版的执行预算，不因摆锤增加每次点击的工作上限。
    let mut budget = 65536 / r.blocks.len();
    let mut waiting = s.clone();
    let mut prefix = Vec::new();
    for wait in 0..=if allow_wait { WAIT_LIMIT } else { 0 } {
        if let Some(jump) = jump_from(r, &waiting, target, &mut budget, allow_wait) {
            prefix.extend(jump);
            return Some(prefix);
        }
        if wait == WAIT_LIMIT || !allow_wait || budget == 0 {
            break;
        }
        let idle = Action {
            stick: [0, 0],
            jump: false,
            drop: false,
            strike: false,
        };
        budget -= 1;
        waiting.apply(r, &idle).ok()?;
        // 等待也是实际物理步；危险复位、踩碎平台或离开支撑都不能隐藏。
        if waiting.failures != s.failures
            || waiting.stomped != s.stomped
            || waiting.support != Some(support)
        {
            break;
        }
        prefix.push(idle);
    }
    None
}

fn jump_from(
    r: &Rules,
    s: &State,
    target: usize,
    budget: &mut usize,
    charge_estimate: bool,
) -> Option<Vec<Action>> {
    let b = r.blocks.get(target)?;
    // 抛物线只用来估计拦截移动台的时刻。可达性必须由同版本执行器逐步证实。
    let mut y = s.foot[1];
    let mut vy = r.jump;
    let mut intercept = None;
    for n in 1..=HORIZON {
        // 有等待分支时重复估算也记入总预算；旧无摆锤路径保持原有行为。
        if charge_estimate {
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
        }
        vy = (vy - r.gravity).max(-3000);
        y += vy;
        let origin = b.origin(s.tick.checked_add(n as u32)?);
        let deck = origin[1] + b.max[1] - b.min[1];
        if vy <= 0 && y <= deck {
            intercept = Some((
                n,
                [
                    origin[0] + (b.max[0] - b.min[0]) / 2,
                    origin[2] + (b.max[2] - b.min[2]) / 2,
                ],
            ));
            break;
        }
    }
    let (ticks, point) = intercept?;
    // 匀速接近、提前对正，以及最后一段跟随平台。限制大地图单次点击的碰撞工作。
    for strategy in 0..3 {
        let mut f = s.clone();
        let mut inputs = Vec::with_capacity(ticks);
        for i in 0..HORIZON {
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            let aim = if strategy == 2 {
                let o = b.origin(f.tick.checked_add(1)?);
                [
                    o[0] + (b.max[0] - b.min[0]) / 2,
                    o[2] + (b.max[2] - b.min[2]) / 2,
                ]
            } else {
                point
            };
            let dt = if strategy == 0 {
                ticks.saturating_sub(i).max(1)
            } else {
                1
            };
            let dx = f64::from(aim[0] - f.foot[0]);
            let dz = if r.depth {
                f64::from(aim[1] - f.foot[2])
            } else {
                0.
            };
            let gain = 1000. / dx.hypot(dz).max(dt as f64 * f64::from(r.speed));
            let a = Action {
                stick: [dx, dz].map(|x| (x * gain).round() as i16),
                jump: i == 0 || f.vertical > 0,
                drop: false,
                strike: false,
            };
            let old_velocity = f.vertical;
            f.apply(r, &a).ok()?;
            if f.failures != s.failures
                || f.stomped != s.stomped
                || (i > 0 && f.vertical > 0 && old_velocity <= 0)
            {
                break;
            }
            inputs.push(a);
            if let Some(landed) = f.support {
                if landed == target && i > 0 {
                    return Some(inputs);
                }
                break;
            }
        }
    }
    None
}

pub(crate) struct Flight {
    expected: Cursor,
    steps: Vec<Action>,
    index: usize,
}

impl Flight {
    pub fn begin(s: &Session, target: usize) -> Option<Self> {
        if s.verdict().is_some() || matches!(s.frame(),Frame::Story(v) if !v.available.is_empty()) {
            return None;
        }
        let (super::Rules::Platform(r), Frame::Platform(f)) = s.active() else {
            return None;
        };
        Some(Self {
            expected: s.cursor(),
            steps: plan(r, f, target)?,
            index: 0,
        })
    }
    pub fn remaining(&self) -> &[Action] {
        &self.steps[self.index..]
    }
    pub fn next(order: &mut Option<Self>, s: &Session, manual: bool) -> Option<Pad> {
        let v = order.as_mut()?;
        if manual
            || v.expected != s.cursor()
            || s.verdict().is_some()
            || !matches!(s.active().1, Frame::Platform(_))
            || matches!(s.frame(),Frame::Story(st) if !st.available.is_empty())
        {
            *order = None;
            return None;
        }
        let a = &v.steps[v.index];
        let p = Pad {
            axis: a.stick,
            held: [a.jump, false, false, false],
            ..Pad::default()
        };
        v.index += 1;
        if v.index == v.steps.len() {
            *order = None
        } else {
            v.expected.sequence = v.expected.sequence.checked_add(1)?;
        }
        Some(p)
    }
}

#[cfg(test)]
#[path = "tap_jump_tests.rs"]
mod tests;

#[cfg(test)]
mod pad_tests {
    use super::*;
    use crate::gameplay::{View, blueprint::Spec};
    use uuid::Uuid;
    fn course(view: View, difficulty: u8) -> (crate::gameplay::Game, Session) {
        let g = Spec {
            title: "山径".into(),
            seed: 7,
            length: 4,
            difficulty,
            view,
            genre: 5,
            parameters: Default::default(),
            chapters: vec![],
        }
        .game(Uuid::new_v4(), Uuid::new_v4())
        .unwrap();
        let s = g.clone().start(Uuid::new_v4()).unwrap();
        (g, s)
    }
    #[test]
    fn taps_use_world_controls_and_finish_across_moving_decks() {
        for view in [View::Side, View::Isometric, View::Spatial] {
            for difficulty in 1..=5 {
                let (g, mut s) = course(view, difficulty);
                for b in 1..=5 {
                    let mut order = Flight::begin(&s, b);
                    assert!(
                        order.is_some(),
                        "{view:?}, difficulty {difficulty}, target {b}"
                    );
                    while let Some(p) = Flight::next(&mut order, &s, false) {
                        assert!(s.control(p).unwrap())
                    }
                    let (_, Frame::Platform(f)) = s.active() else {
                        panic!()
                    };
                    assert_eq!((f.support, f.failures), (Some(b), 0));
                    let saved = s.save().unwrap();
                    s = g.clone().resume(s.cursor().run, &saved).unwrap();
                }
                assert_eq!(s.commands().len(), 1);
                assert!(
                    s.control(Pad {
                        press: Some(0),
                        ..Pad::default()
                    })
                    .unwrap()
                );
                assert_eq!(s.verdict(), Some("完成"));
            }
        }
    }
    #[test]
    fn authored_depth_requires_steering_and_replays_exactly() {
        use crate::gameplay::blueprint::parse;
        for view in ["Isometric", "Spatial"] {
            for seed in 0..3 {
                let spec=parse(&format!(r#"{{"title":"峡谷","genre":5,"view":"{view}","seed":{seed},"length":6,"difficulty":3,"parameters":{{"platformGap":1000,"depthShift":900}}}}"#)).unwrap();
                assert!(spec.describe().contains("depthShift=900"));
                let g = spec.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
                let mut s = g.clone().start(Uuid::new_v4()).unwrap();
                let (super::super::Rules::Platform(r), Frame::Platform(v)) = s.active() else {
                    panic!()
                };
                assert_eq!(r.blocks[1].min[0], 3200);
                assert_eq!(r.blocks[1].max[2], 800);
                assert_eq!(r.blocks[2].min[2], 1800);
                // 沿中心线只向前跳，脚底宽度不足以跨到前后两侧的窄台。
                let mut flat = v.clone();
                for i in 0..55 {
                    flat.apply(
                        r,
                        &Action {
                            stick: [900, 0],
                            jump: i < 18,
                            drop: false,
                            strike: false,
                        },
                    )
                    .unwrap();
                    assert_ne!(flat.support, Some(1));
                    if flat.failures > 0 {
                        break;
                    }
                }
                assert!(flat.failures > 0);
                for b in 1..=7 {
                    let mut order = Flight::begin(&s, b);
                    assert!(order.is_some(), "{view}/{seed}/{b}");
                    while let Some(p) = Flight::next(&mut order, &s, false) {
                        s.control(p).unwrap();
                        assert!(!s.readout().starts_with("0 /"));
                    }
                    let (_, Frame::Platform(f)) = s.active() else {
                        panic!()
                    };
                    assert_eq!((f.support, f.failures), (Some(b), 0));
                    if b % 2 == 1 {
                        assert!(f.foot[2] < 950)
                    } else {
                        assert!(f.foot[2] > 1650)
                    }
                }
                let restored = g.resume(s.cursor().run, &s.save().unwrap()).unwrap();
                assert_eq!(restored.poses(), s.poses());
                assert_eq!(restored.readout(), s.readout());
            }
        }
    }

    #[test]
    fn rejects_foreign_course_fields_and_preserves_old_gap() {
        use crate::gameplay::blueprint::parse;
        let input = |g, view: &str, params: &str| {
            format!(
                r#"{{"title":"跳台","genre":{g},"view":"{view}","seed":1,"length":3,"difficulty":2,"parameters":{params}}}"#
            )
        };
        for (g, v, p) in [
            (5, "Side", r#"{"depthShift":100}"#),
            (5, "Top", r#"{"depthShift":100}"#),
            (5, "Isometric", r#"{"depthShift":901}"#),
            (5, "Side", r#"{"platformGap":349}"#),
            (5, "Spatial", r#"{"platformGap":1001}"#),
            (4, "Isometric", r#"{"platformGap":450}"#),
            (1, "Isometric", r#"{"depthShift":50}"#),
        ] {
            assert!(parse(&input(g, v, p)).is_err());
        }
        for (p, gap) in [("{}", 660), (r#"{"platformGap":350}"#, 350)] {
            let spec = parse(&input(5, "Side", p)).unwrap();
            let g = spec.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
            let s = g.start(Uuid::new_v4()).unwrap();
            let (super::super::Rules::Platform(r), _) = s.active() else {
                panic!()
            };
            assert_eq!(r.blocks[1].min[0] - r.blocks[0].max[0], gap);
            assert!(r.blocks.iter().all(|b| b.min[2] == 0 && b.max[2] == 2600));
        }
    }
    #[test]
    fn manual_control_and_stale_cursor_invalidate_unused_steps() {
        let (_, mut s) = course(View::Isometric, 1);
        let mut order = Flight::begin(&s, 1);
        assert!(order.is_some());
        let p = Flight::next(&mut order, &s, false).unwrap();
        s.control(p).unwrap();
        assert!(Flight::next(&mut order, &s, true).is_none() && order.is_none());
        let (_, mut s) = course(View::Side, 1);
        let mut order = Flight::begin(&s, 1);
        s.control(Pad::default()).unwrap();
        assert!(Flight::next(&mut order, &s, false).is_none() && order.is_none());
    }
}
