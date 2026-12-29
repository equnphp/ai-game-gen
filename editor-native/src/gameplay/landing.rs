//! 只从同一规则的已提交帧读取落点提示。脚下投影描述此刻的几何，不能代替未来着陆判定。
use super::platform::{Action, Rules, State};

const MAX_STEPS: usize = 96;
const BLOCK_STEPS: usize = 4096;
const SAMPLE_EVERY: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guide {
    /// 保留脚底中心的 X、Z，Y 取当前与脚底投影有正面积重叠的最高台面。
    pub floor: Option<[i32; 3]>,
    /// 不含当前帧，每四个固定步采一个足点；落地即收尾。
    pub trajectory: Vec<[i32; 3]>,
    /// 仅空中预测出现真实支撑时填写。弹簧、踩踏反弹和死亡回档均不算着陆。
    pub landing: Option<[i32; 3]>,
}

fn floor(r: &Rules, s: &State) -> Option<[i32; 3]> {
    let [x, y, z] = s.foot;
    let mut highest = None;
    for (i, block) in r.blocks.iter().enumerate() {
        if s.ignored == Some(i) || s.stomped.contains(&i) {
            continue;
        }
        let min = block.origin(s.tick);
        let max: [i32; 3] = std::array::from_fn(|a| min[a] + block.max[a] - block.min[a]);
        // 与平台执行器相同，贴边不算支撑。从下方上穿单向板时头顶高度不影响脚下投影。
        if max[1] > r.kill_y
            && max[1] <= y
            && x + r.radius > min[0]
            && x - r.radius < max[0]
            && z + r.radius > min[2]
            && z - r.radius < max[2]
        {
            highest = Some(max[1].max(highest.unwrap_or(i32::MIN)));
        }
    }
    highest.map(|h| [x, h, z])
}

/// 延续已提交的摇杆方向和跳跃键状态，不制造新的跳跃边沿或下穿请求。
pub fn guide(r: &Rules, s: &State) -> Guide {
    guided(r, s, &[])
}
// 已接受点台指令时预览的是剩余的逐帧输入，手动接管后再使用当前方向。
pub(crate) fn guided(r: &Rules, s: &State, steps_left: &[Action]) -> Guide {
    let mut result = Guide {
        floor: floor(r, s),
        ..Guide::default()
    };
    if s.support.is_some() || s.foot[1] <= r.kill_y {
        return result;
    }

    // 固定步与平台数的乘积限制大图开销。预算耗尽后停止，不把末次采样推断为落点。
    let steps = MAX_STEPS.min(BLOCK_STEPS / r.blocks.len().max(1));
    let mut future = s.clone();
    let input = Action {
        stick: s.stick,
        jump: s.jump_held,
        drop: false,
        strike: false,
    };
    for n in 1..=steps {
        if future
            .apply(r, steps_left.get(n - 1).unwrap_or(&input))
            .is_err()
            || future.failures != s.failures
        {
            break;
        }
        if future.support.is_some() {
            result.landing = Some(future.foot);
            result.trajectory.push(future.foot);
            break;
        }
        if n % SAMPLE_EVERY == 0 {
            result.trajectory.push(future.foot);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::platform::{Block, Kind};
    use super::*;

    const HOLD: Action = Action {
        stick: [0; 2],
        jump: true,
        drop: false,
        strike: false,
    };

    fn deck(top: i32, kind: Kind) -> Block {
        Block {
            min: [0, top - 20, 0],
            max: [2200, top, 2200],
            kind,
            half: 0,
            travel: [0; 3],
        }
    }

    fn rules() -> Rules {
        Rules {
            spawn: [1000, 0, 1000],
            radius: 50,
            height: 200,
            kill_y: -1000,
            pickups: 0,
            pendulums: 0,
            respawn_index: 0,
            combat: None,
            depth: true,
            jump: 160,
            speed: 200,
            gravity: 40,
            grace: 2,
            buffer: 2,
            blocks: vec![deck(0, Kind::Solid)],
        }
    }

    fn jump(r: &Rules, ticks: usize) -> State {
        let mut s = State::start(r).unwrap();
        for _ in 0..ticks {
            s.apply(r, &HOLD).unwrap();
        }
        s
    }

    #[test]
    fn standing_has_no_flight_and_preview_preserves_held_jump() {
        let mut r = rules();
        r.depth = false;
        let mut s = State::start(&r).unwrap();
        assert_eq!(
            guide(&r, &s),
            Guide {
                floor: Some(r.spawn),
                ..Guide::default()
            }
        );
        s.apply(&r, &HOLD).unwrap();
        let before = serde_json::to_vec(&s).unwrap();
        let predicted = guide(&r, &s);
        assert_eq!(serde_json::to_vec(&s).unwrap(), before);
        for _ in 0..SAMPLE_EVERY {
            s.apply(&r, &HOLD).unwrap();
        }
        assert_eq!(predicted.trajectory.first(), Some(&s.foot));
        assert_eq!(predicted.landing, Some(r.spawn));
        assert_eq!(predicted.trajectory.last(), predicted.landing.as_ref());
    }

    #[test]
    fn forecast_uses_actual_depth_input_and_adapts_when_released() {
        let r = rules();
        let mut s = State::start(&r).unwrap();
        let drift = Action {
            stick: [300, 400],
            ..HOLD
        };
        s.apply(&r, &drift).unwrap();
        let hit = guide(&r, &s).landing.unwrap();
        let mut free = s.clone();
        while free.support.is_none() && free.tick < 30 {
            free.apply(&r, &drift).unwrap();
        }
        assert_eq!(free.foot, hit);
        s.apply(&r, &HOLD).unwrap();
        let neutral = guide(&r, &s).landing.unwrap();
        assert!(hit[0] > neutral[0] && hit[2] > neutral[2]);
        assert_eq!(neutral, [s.foot[0], 0, s.foot[2]]);
    }

    #[test]
    fn moving_deck_projects_now_and_lands_at_a_later_height() {
        let mut r = rules();
        let mut lift = deck(50, Kind::OneWay);
        lift.travel = [0, 80, 0];
        lift.half = 8;
        let mut adjacent = deck(230, Kind::OneWay);
        adjacent.min[2] = r.spawn[2] + r.radius;
        r.blocks.extend([
            lift,
            deck(60, Kind::OneWay),
            adjacent,
            deck(260, Kind::OneWay),
        ]);
        let mut s = jump(&r, 3);
        let predicted = guide(&r, &s);
        assert_eq!(predicted.floor, Some([1000, 80, 1000]));
        for _ in 0..4 {
            s.apply(&r, &HOLD).unwrap();
        }
        assert_eq!(s.support, Some(1));
        assert_eq!(s.foot[1], 120);
        assert_eq!(predicted.landing, Some(s.foot));
        assert_eq!(predicted.trajectory, [s.foot]);
    }

    #[test]
    fn descending_one_way_is_skipped_while_drop_is_active() {
        let mut r = rules();
        let mut deck = deck(-140, Kind::OneWay);
        deck.travel = [0, 300, 0];
        deck.half = 6;
        r.blocks.push(deck);
        let mut s = jump(&r, 6);
        assert_eq!(s.support, Some(1));
        s.apply(
            &r,
            &Action {
                jump: false,
                drop: true,
                strike: false,
                stick: [0; 2],
            },
        )
        .unwrap();
        // 台面比脚降得更快，仍在脚下；这次主动下穿不能再投影到它。
        assert_eq!(s.ignored, Some(1));
        let predicted = guide(&r, &s);
        assert_eq!(predicted.floor, Some(r.spawn));
        assert_eq!(predicted.landing, Some(r.spawn));
    }

    #[test]
    fn transient_contact_is_not_a_landing_or_an_edit() {
        for kind in [Kind::Stomp, Kind::Spring] {
            let mut r = rules();
            let mut pad = deck(160, kind);
            pad.min[0] = 1200;
            r.blocks.push(pad);
            let mut s = jump(&r, 3);
            s.apply(
                &r,
                &Action {
                    stick: [1000, 0],
                    ..HOLD
                },
            )
            .unwrap();
            // 位于弹板上方后松开方向，按实际输入预测原地反弹。
            s.apply(&r, &HOLD).unwrap();
            let predicted = guide(&r, &s);
            assert_eq!(predicted.floor, Some([1200, 160, 1000]));
            assert!(s.stomped.is_empty());
            if kind == Kind::Spring {
                assert_eq!(predicted.landing, None);
                assert_eq!(predicted.trajectory.len(), MAX_STEPS / SAMPLE_EVERY);
            } else {
                assert_eq!(predicted.landing, Some([1200, 0, 1000]));
                for _ in 0..2 {
                    s.apply(&r, &HOLD).unwrap();
                }
                assert!(s.stomped.contains(&1));
                assert_eq!(guide(&r, &s).floor, Some([1200, 0, 1000]));
            }
        }
    }

    #[test]
    fn void_and_crush_never_report_the_recovery_point() {
        let mut r = rules();
        r.blocks[0].max[0] = 1100;
        let mut s = State::start(&r).unwrap();
        s.apply(
            &r,
            &Action {
                stick: [1000, 0],
                jump: false,
                drop: false,
                strike: false,
            },
        )
        .unwrap();
        let predicted = guide(&r, &s);
        assert_eq!(predicted.floor, None);
        assert_eq!(predicted.landing, None);
        assert!(!predicted.trajectory.is_empty());
        assert!(predicted.trajectory.iter().enumerate().all(|(i, p)| p[0]
            == 1200 + ((i + 1) * SAMPLE_EVERY) as i32 * r.speed
            && p[1] > r.kill_y));

        let mut r = rules();
        r.blocks.push(Block {
            min: [1100, 660, 0],
            max: [1600, 670, 2000],
            kind: Kind::Solid,
            half: 2,
            travel: [0, -500, 0],
        });
        let mut s = State::start(&r).unwrap();
        s.apply(
            &r,
            &Action {
                stick: [1000, 0],
                ..HOLD
            },
        )
        .unwrap();
        let predicted = guide(&r, &s);
        assert!(predicted.trajectory.is_empty());
        assert_eq!(predicted.landing, None);
        s.apply(&r, &HOLD).unwrap();
        assert_eq!((s.foot, s.failures), (r.spawn, 1));
    }

    #[test]
    fn large_map_budget_stops_before_unconfirmed_ground() {
        let mut r = rules();
        r.gravity = 20;
        let small = jump(&r, 1);
        assert_eq!(guide(&r, &small).landing, Some(r.spawn));
        let mut far = deck(0, Kind::Solid);
        far.min[0] = 4000;
        far.max[0] = 5000;
        r.blocks.resize(512, far);
        let large = jump(&r, 1);
        let predicted = guide(&r, &large);
        assert_eq!(predicted.floor, Some(r.spawn));
        assert_eq!(predicted.landing, None);
        assert_eq!(predicted.trajectory.len(), BLOCK_STEPS / 512 / SAMPLE_EVERY);
    }
}
