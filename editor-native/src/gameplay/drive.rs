//! 从已提交的动作玩法帧生成下一条意图。保持无私有计时器，回放恢复后控制与对手节奏不漂移。
use super::{Action, Frame, Rules, assembly, duel, road, sports};

pub(super) fn labels(r: &Rules, f: &Frame) -> Vec<&'static str> {
    match (r, f) {
        (Rules::Assembly(_), Frame::Assembly(_)) => vec!["搭桥", "攀爬", "向右", "向左"],
        (Rules::Road(r), Frame::Road(s)) if r.checkpoints.is_empty() => vec![
            "前进",
            if s.driving { "下车" } else { "上车" },
            if s.closed.contains(&1) {
                "通路"
            } else {
                "封路"
            },
            "制动",
        ],
        (Rules::Road(_), Frame::Road(_)) => vec!["油门", "漂移", "加速", "复位"],
        (Rules::Sports(r), Frame::Sports(s)) => match s.ball {
            // 对方自行开球、篮球压哨球还在飞行时，比赛继续演算，但没有可接受的按键。
            sports::Ball::Dead { team: 1, .. } => vec![],
            sports::Ball::Flight { .. } if s.left == 0 => vec![],
            sports::Ball::Dead { .. } => vec!["开球"],
            sports::Ball::End => vec!["终场"],
            _ => vec![
                if matches!(r.field, sports::Field::Basket { .. }) {
                    "投篮"
                } else {
                    "射门"
                },
                "传球",
                "争抢",
                "冲刺",
            ],
        },
        (Rules::Duel(_), Frame::Duel(s)) if s.outcome.is_some() => vec!["下一局"],
        (Rules::Duel(_), Frame::Duel(_)) => vec!["轻击", "重击", "跳跃", "防御"],
        _ => vec![],
    }
}

pub(super) fn step(
    r: &Rules,
    f: &Frame,
    axis: [i16; 2],
    mut held: [bool; 4],
    press: Option<usize>,
) -> Option<Action> {
    let axis = axis.map(|v| v.clamp(-1000, 1000));
    if let Some(i) = press {
        *held.get_mut(i)? = true;
    }
    match (r, f) {
        (Rules::Assembly(r), Frame::Assembly(s)) => Some(Action::Assembly(cross(r, s, axis, held))),
        (Rules::Road(r), Frame::Road(s)) if r.checkpoints.is_empty() => {
            city(r, s, axis, held, press).map(Action::Road)
        }
        (Rules::Road(_), Frame::Road(s)) => race(s, axis, held, press).map(Action::Road),
        (Rules::Sports(r), Frame::Sports(s)) => play(r, s, axis, held, press).map(Action::Sports),
        (Rules::Duel(r), Frame::Duel(s)) => fight(r, s, axis, held, press).map(Action::Duel),
        _ => None,
    }
}

fn cross(
    r: &assembly::Rules,
    s: &assembly::State,
    axis: [i16; 2],
    held: [bool; 4],
) -> assembly::Action {
    use assembly::Action::*;
    let [x, y, _] = s.actor;
    let width = r.actor_size[0];
    // 施力和连接分属相邻两步。第二步只读实际锚点高度，松键或中途读档都能衔接。
    if !s.links.contains(&1) && s.support == Some(1) {
        if let Some((plate, board)) = r
            .parts
            .iter()
            .zip(&s.parts)
            .find(|(_, m)| m.id == 2 && x + width <= m.at[0])
        {
            if board.at[1] + plate.size[1] == r.spawn[1] {
                return Connect { joint: 1 };
            }
            if held[0] && board.at[1] == 0 {
                return Force {
                    part: 2,
                    force: [0, r.max_force, 0],
                };
            }
        }
    }
    if let Some(id) = s.climbing {
        if let Some(p) = r.parts.iter().find(|p| p.id == id) {
            return if y < p.at[1] + p.size[1] {
                Climb { part: id }
            } else {
                Walk {
                    dx: r.walk_step,
                    dz: 0,
                }
            };
        }
    }
    if s.support.is_none() {
        return Tick;
    }
    if held[1] || axis[1] < -300 {
        if let Some(p) = r.parts.iter().find(|p| {
            p.at[0] == x + width
                && y < p.at[1] + p.size[1]
                && p.climb.contains(&assembly::Face::NegX)
        }) {
            return Climb { part: p.id };
        }
    }
    let dx = if held[2] || axis[0] > 250 {
        r.walk_step
    } else if held[3] || axis[0] < -250 {
        -r.walk_step
    } else {
        return Tick;
    };
    // 贴面时空走会被执行器拒绝，改为原地休息。桥板的位置以当前物理帧为准。
    if x + dx < 0
        || x + width + dx > r.world[0]
        || r.parts.iter().zip(&s.parts).any(|(p, m)| {
            y < m.at[1] + p.size[1]
                && y + r.actor_size[1] > m.at[1]
                && x + dx < m.at[0] + p.size[0]
                && x + width + dx > m.at[0]
        })
    {
        Tick
    } else {
        Walk { dx, dz: 0 }
    }
}

fn city(
    r: &road::Rules,
    s: &road::State,
    axis: [i16; 2],
    held: [bool; 4],
    press: Option<usize>,
) -> Option<road::Action> {
    use road::Action::*;
    let on_main = s.offset != 0 && s.route.front() == Some(&1);
    if press == Some(2) && !on_main {
        return Some(Closure {
            edge: 1,
            closed: !s.closed.contains(&1),
        });
    }
    if press == Some(1)
        && s.node == s.vehicle
        && s.offset == 0
        && s.speed == 0
        && r.nodes.get(usize::from(s.node))?.safe_stop
    {
        return Some(if s.driving { Exit } else { Board });
    }
    if s.route.is_empty() {
        if !held[0] && axis[0] <= 250 && axis[1] >= -250 {
            return None;
        }
        let to = match (s.node, s.driving) {
            (0, false) => 1,
            (1, true) => 2,
            (2, false) => 3,
            _ => return None,
        };
        return Some(Route { to });
    }
    // 一次前进只走到下一换控站，松手后仍沿已选路径行进。下车必须另行确认。
    Some(if s.driving {
        Tick {
            throttle: if held[3] || axis[1] > 250 {
                -1000
            } else {
                1000
            },
            steer: 0,
            drift: false,
        }
    } else {
        Walk
    })
}

fn race(
    s: &road::State,
    axis: [i16; 2],
    held: [bool; 4],
    press: Option<usize>,
) -> Option<road::Action> {
    use road::Action::*;
    if press == Some(3) {
        return Some(Reset);
    }
    if press == Some(2) && s.boost_ticks == 0 && s.held.contains(&1) {
        return Some(UseBoost { node: 1 });
    }
    let gas = held[0] || axis[1] < -250;
    if s.route.is_empty() {
        if !gas {
            return None;
        }
        // 起点左打并漂移选择桥下岔路，其余情况沿检查点前进。
        let edge = match s.node {
            0 if held[1] && axis[0] < -750 => 4,
            0..=3 => s.node,
            4 => 5,
            5 => 6,
            _ => return None,
        };
        return Some(Take { edge });
    }
    Some(Tick {
        throttle: if axis[1] > 250 {
            -1000
        } else if gas {
            1000
        } else {
            0
        },
        steer: axis[0] / 3,
        drift: held[1],
    })
}

fn fight(
    r: &duel::Rules,
    s: &duel::State,
    axis: [i16; 2],
    held: [bool; 4],
    press: Option<usize>,
) -> Option<duel::Action> {
    use duel::{Action, Input};
    if s.outcome.is_some() {
        return (press == Some(0)).then_some(Action::NextRound { round: s.round });
    }
    let mut player = Input {
        axis: if axis[0].unsigned_abs() > 250 {
            axis[0].signum() as i8
        } else {
            0
        },
        ..Input::default()
    };
    match press {
        Some(i @ 0..=1) => player.attack = Some(i as u8),
        Some(2) => player.jump = true,
        _ => player.guard = held[3],
    }
    // 靠近后按固定节奏攻防，给玩家可观察的格挡与反击窗口。
    let [a, b] = &s.fighters;
    let period = 24 + 4 * u32::from(r.buffer_ticks);
    let mut foe = Input::default();
    if (a.x - b.x).abs() > 1100 {
        foe.axis = (a.x - b.x).signum() as i8;
    } else if s.tick % period == 0 {
        foe.attack = Some(((s.tick / period) % 2) as u8);
    } else {
        foe.guard = (12..20).contains(&(s.tick % period));
    }
    Some(Action::Tick {
        round: s.round,
        inputs: [player, foe],
    })
}

// 采用整数投影，球员移动上限和出手速度由执行器再次核查。
fn toward([x, z]: [i32; 2], [tx, tz]: [i32; 2], speed: i32) -> [i16; 2] {
    [
        (tx - x).clamp(-speed, speed) as i16,
        (tz - z).clamp(-speed, speed) as i16,
    ]
}

fn shot(r: &sports::Rules, [x, z]: [i32; 2], team: u8) -> [i16; 3] {
    let dz = r.width / 2 - z;
    match r.field {
        sports::Field::Basket { inset, .. } => {
            let basket = if team == 0 { r.length - inset } else { inset };
            // 本档重力 10，从 1500 起抛，第 30 步由上而下穿过 3000。
            [((basket - x) / 30) as i16, 195, (dz / 30) as i16]
        }
        sports::Field::Soccer { .. } => {
            let distance = if team == 0 { r.length - x } else { x };
            let angle = (dz * 600 / (distance + r.radius)).clamp(-600, 600);
            [if team == 0 { 600 } else { -600 }, 100, angle as i16]
        }
    }
}

fn play(
    r: &sports::Rules,
    s: &sports::State,
    axis: [i16; 2],
    held: [bool; 4],
    press: Option<usize>,
) -> Option<sports::Action> {
    use sports::{Action, Ball};
    if s.left == 0 {
        // 篮球压哨出手后只允许球继续飞行，不能再移动或争抢。
        return matches!(s.ball, Ball::Flight { .. }).then_some(Action::Tick {
            moves: vec![],
            contest: vec![],
            release: None,
        });
    }
    let target = match &s.ball {
        Ball::End => return None,
        Ball::Dead { team, .. } => {
            return (*team == 1 || press == Some(0)).then_some(Action::Restart {
                player: if *team == 0 { 1 } else { 3 },
            });
        }
        Ball::Held(id) => *s.positions.get(id)?,
        Ball::Flight { position, .. } => [position[0] as i32, position[2] as i32],
    };
    let distance = |id: &u16| {
        let [x, z] = s.positions[id];
        (x - target[0]).abs() + (z - target[1]).abs()
    };
    let controlled = match s.ball {
        Ball::Held(id @ 1..=2) => id,
        _ => [1, 2].into_iter().min_by_key(distance)?,
    };
    let mut moves = vec![];
    let mut release = None;
    let mut contest = vec![1, 2, 3, 4];
    let speed = if held[3] { 170 } else { 110 };
    let mut movement = axis.map(|v| (i32::from(v) * speed / 1000) as i16);
    if held[2] && !matches!(s.ball, Ball::Held(1 | 2)) {
        movement = toward(s.positions[&controlled], target, 170);
    }
    moves.push((controlled, movement));
    if let Ball::Held(id) = s.ball {
        let [x, z] = target;
        if id <= 2 {
            // 执行器先限制移动后的场内坐标，再从该位置出手。若按摇杆期望值瞄准，
            // 在底线同时冲刺、射门时可能使距门线的有符号距离等于 -radius，导致除零。
            let from = [
                (x + i32::from(movement[0])).clamp(0, r.length),
                (z + i32::from(movement[1])).clamp(0, r.width),
            ];
            let mate = 3 - id;
            if press == Some(0) {
                release = Some((id, shot(r, from, 0)));
            } else if press == Some(1) {
                let [tx, tz] = s.positions[&mate];
                let dx = ((tx - from[0]) / 10).clamp(-2000, 2000);
                let dz = ((tz - from[1]) / 10).clamp(-2000, 2000);
                release = Some((id, [dx as i16, 45, dz as i16]));
            }
            // 每两秒的末十步贴防，最后一步尝试抢断。换手后先给新持球者留出保护时间，
            // 再由最近的对手尝试一次反抢；两个窗口不叠加，传球、出手始终优先。
            let phase = r.ticks.saturating_sub(s.left) % 120;
            let age = s.since_steal();
            let challenge_at = sports::STEAL_LOCK + 12;
            let counter = age.is_some_and(|t| t <= challenge_at);
            let press_window = phase >= 110 && age.is_none_or(|t| t >= 60);
            let marker = if counter {
                [3, 4].into_iter().min_by_key(distance)?
            } else {
                3
            };
            let cover = 7 - marker;
            let mark = if counter || press_window {
                target
            } else {
                [x + 900, z]
            };
            moves.push((marker, toward(s.positions[&marker], mark, 65)));
            moves.push((cover, toward(s.positions[&cover], s.positions[&mate], 50)));
            let challenge = age == Some(challenge_at) || press_window && phase == 119;
            if release.is_none() && s.steal_ready() && challenge {
                return Some(Action::Steal {
                    moves,
                    defender: marker,
                    holder: id,
                });
            }
        } else {
            let centre = r.width / 2;
            if x <= 7900 && (z - centre).abs() < 120 {
                release = Some((id, shot(r, target, 1)));
            } else {
                moves.push((id, toward(target, [7600, centre], 85)));
                // 按住争抢仍要执行带球者的跑动。保护期间只追防，出手步交回飞行球争抢。
                if held[2] && s.steal_ready() {
                    return Some(Action::Steal {
                        moves,
                        defender: controlled,
                        holder: id,
                    });
                }
            }
        }
        // 出手步禁止抛球者立即抢回短传。随后由球高、距离和越位规则裁决。
        if release.is_some() {
            contest.retain(|&p| p != id);
        }
    } else if let Ball::Flight { team, velocity, .. } = &s.ball {
        if velocity[1] > 0. {
            contest.retain(|&id| (id <= 2) != (*team == 0));
        }
        let chaser = [3, 4].into_iter().min_by_key(distance)?;
        moves.push((chaser, toward(s.positions[&chaser], target, 80)));
    }
    Some(Action::Tick {
        moves,
        contest,
        release,
    })
}

#[cfg(test)]
pub(super) fn status(r: &Rules, f: &Frame) -> String {
    status_in(r, f, 1)
}

/// 状态直接按当帧数值排版，译文只换短词。数字、单位和检查点进度不从整句反向解析。
pub(super) fn status_in(r: &Rules, f: &Frame, i: usize) -> String {
    let word = |key: &'static str| super::control_copy::label(key, i);
    let gap = if matches!(i, 1..=3) { "" } else { " " };
    match (r, f) {
        (Rules::Assembly(r), Frame::Assembly(s)) => {
            let goal = r.parts.last().map_or(0, |p| p.id);
            let part = s.climbing.or(s.support).unwrap_or(0);
            let stage = word(if s.support == Some(goal) {
                "登顶"
            } else {
                "台"
            });
            format!(
                "{stage}{gap}{part}/{goal} {}{gap}{}/{}",
                word("体力"),
                s.stamina,
                r.stamina
            )
        }
        (Rules::Road(r), Frame::Road(s)) if r.checkpoints.is_empty() => {
            let mode = word(if s.node == 3 {
                "到达"
            } else if s.driving {
                "驾车"
            } else {
                "步行"
            });
            let route = word(if s.closed.contains(&1) {
                "绕行"
            } else {
                "直行"
            });
            format!("{mode} {}→{} {route}", s.node, s.destination.unwrap_or(3))
        }
        (Rules::Road(r), Frame::Road(s)) => {
            let boost = if s.held.contains(&1) {
                word("可加速")
            } else if s.boost_ticks > 0 {
                word("加速中")
            } else {
                ""
            };
            let laps = match i {
                1..=4 => format!("{}{}", s.laps, word("圈")),
                _ => format!("{} {}", word("圈"), s.laps),
            };
            format!(
                "{laps} {}{gap}{}/{} {}km/h {boost}",
                word("门"),
                s.next_gate,
                r.checkpoints.len(),
                s.speed * 216 / 1000
            )
        }
        (Rules::Sports(_), Frame::Sports(s)) => {
            let phase = word(match s.ball {
                sports::Ball::Held(1 | 2) => "进攻",
                sports::Ball::Held(_) => "防守",
                sports::Ball::Flight { .. } => "争抢",
                sports::Ball::Dead { .. } => "开球",
                sports::Ball::End => "终场",
            });
            format!(
                "{}-{} {}{} {phase}",
                s.score[0],
                s.score[1],
                s.left.div_ceil(60),
                word("秒")
            )
        }
        (Rules::Duel(r), Frame::Duel(s)) => {
            let round = match i {
                1 | 2 => format!("第{}{}", s.round, word("局")),
                3 | 4 => format!("{}{}", s.round, word("局")),
                _ => format!("{} {}", word("局"), s.round),
            };
            let phase = match s.outcome {
                Some(duel::Outcome::Win(0)) => word("胜"),
                Some(duel::Outcome::Win(_)) => word("负"),
                Some(duel::Outcome::Draw) => word("平"),
                None => "",
            };
            let space = if phase.is_empty() || matches!(i, 1 | 2) {
                ""
            } else {
                " "
            };
            format!(
                "{round} {}-{} {}{}{space}{phase}",
                s.fighters[0].hp,
                s.fighters[1].hp,
                r.round_ticks.saturating_sub(s.tick).div_ceil(60),
                word("秒")
            )
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Pad, Session, View, arcade, blueprint::Spec};
    use super::*;
    use uuid::Uuid;

    fn spec(genre: u8, difficulty: u8, length: u8) -> Spec {
        Spec {
            title: "动作输入".into(),
            genre,
            view: View::Spatial,
            seed: 30,
            difficulty,
            length,
            parameters: Default::default(),
        }
    }

    fn session(s: Spec) -> Session {
        s.game(Uuid::from_u128(1), Uuid::from_u128(2))
            .unwrap()
            .start(Uuid::from_u128(3))
            .unwrap()
    }

    fn start(genre: u8) -> (Rules, Frame) {
        let r = arcade::build(&spec(genre, 5, 6)).unwrap();
        let f = r.start().unwrap();
        assert!((1..=4).contains(&labels(&r, &f).len()));
        assert!(!status(&r, &f).is_empty());
        assert!(step(&r, &f, [0, 0], [false; 4], Some(4)).is_none());
        (r, f)
    }

    fn input(r: &Rules, f: &mut Frame, held: [bool; 4], press: Option<usize>) {
        if let Some(a) = step(r, f, [0, 0], held, press) {
            r.perform(f, &a).unwrap();
        }
    }

    fn tap(i: usize) -> Pad {
        Pad {
            press: Some(i),
            ..Pad::default()
        }
    }

    fn stopped(run: &mut Session, verdict: &str) {
        assert_eq!(run.verdict(), Some(verdict));
        assert!(run.commands().is_empty());
        let cursor = run.cursor();
        assert!(!run.control(tap(0)).unwrap());
        assert_eq!(run.cursor(), cursor);
    }

    #[test]
    fn status_localizes_tokens_with_the_same_committed_values() {
        for (genre, zh, en) in [
            (2, "台1/9 体力", "Platform 1/9 Stamina "),
            (3, "步行 0→3 直行", "Walking 0→3 Straight"),
            (13, "0-0 45秒 进攻", "0-0 45s Attack"),
            (14, "0-0 45秒 进攻", "0-0 45s Attack"),
            (18, "第1局 140-140 50秒", "Round 1 140-140 50s"),
            (19, "0圈 门0/4 0km/h ", "Lap 0 Gate 0/4 0km/h "),
        ] {
            let (r, f) = start(genre);
            assert!(status(&r, &f).starts_with(zh));
            assert_eq!(status_in(&r, &f, 1), status(&r, &f));
            assert!(status_in(&r, &f, 0).starts_with(en));
            assert_eq!(status_in(&r, &f, usize::MAX), status_in(&r, &f, 0));
            let digits = |text: String| {
                text.chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>()
            };
            for locale in 0..7 {
                assert_eq!(digits(status_in(&r, &f, locale)), digits(status(&r, &f)));
            }
        }
    }

    #[test]
    fn pad_finishes_the_bridge_city_and_track_at_each_difficulty() {
        for difficulty in 1..=5 {
            let mut bridge = session(spec(2, difficulty, 6));
            bridge.control(tap(0)).unwrap();
            let mut city = session(spec(3, difficulty, 6));
            let mut race = session(spec(19, difficulty, 6));
            for _ in 0..600 {
                if bridge.verdict().is_none() {
                    bridge
                        .control(Pad {
                            axis: [700, -700],
                            ..Pad::default()
                        })
                        .unwrap();
                }
                if city.verdict().is_none() {
                    let Frame::Road(road) = city.frame() else {
                        panic!()
                    };
                    let key = match (road.node, road.driving) {
                        (1, false) | (2, true) => 1,
                        _ => 0,
                    };
                    let pad = if road.route.is_empty() {
                        tap(key)
                    } else {
                        Pad::default()
                    };
                    city.control(pad).unwrap();
                }
                if race.verdict().is_none() {
                    race.control(Pad {
                        axis: [0, -1000],
                        ..Pad::default()
                    })
                    .unwrap();
                }
                if [&bridge, &city, &race]
                    .iter()
                    .all(|s| s.verdict().is_some())
                {
                    break;
                }
            }
            for run in [&mut bridge, &mut city, &mut race] {
                stopped(run, "到达终点");
            }
        }
    }

    #[test]
    fn sprint_and_shoot_at_goal_line_uses_the_clamped_position() {
        // 开局距底线 11500，104 步后余 60。边冲刺边射门的期望落点超线 110，恰好等于球半径。
        let mut run = session(spec(14, 5, 6));
        let mut pad = Pad {
            axis: [1000, 0],
            ..Pad::default()
        };
        for _ in 0..104 {
            run.control(pad).unwrap();
        }
        pad.press = Some(0);
        pad.held[3] = true;
        run.control(pad).unwrap();
        let Frame::Sports(s) = run.frame() else {
            panic!()
        };
        assert_eq!(s.score, [1, 0]);
        assert!(matches!(s.ball, sports::Ball::Dead { team: 1, .. }));
        assert!(run.commands().is_empty());
        run.control(Pad::default()).unwrap();
        assert!(matches!(run.frame(), Frame::Sports(s) if matches!(s.ball, sports::Ball::Held(3))));
    }

    // 时钟用例要求同一方一直持球。逼抢时后退十步，之后回到原位；另测静止不动会被断球。
    fn protect_ball(tick: u32) -> Pad {
        let x = match tick % 120 {
            110..=119 => -1000,
            0..=9 if tick >= 120 => 1000,
            _ => 0,
        };
        Pad {
            axis: [x, 0],
            ..Pad::default()
        }
    }

    fn sports_state(s: &Session) -> &sports::State {
        let Frame::Sports(state) = s.frame() else {
            panic!()
        };
        state
    }

    #[test]
    fn idle_pad_is_pressured_only_at_the_end_of_the_two_second_window() {
        for genre in [13, 14] {
            let mut run = session(spec(genre, 5, 6));
            for _ in 0..110 {
                run.control(Pad::default()).unwrap();
            }
            let s = sports_state(&run);
            assert_eq!(s.positions[&3][0] - s.positions[&1][0], 900);
            for _ in 0..9 {
                run.control(Pad::default()).unwrap();
                assert!(matches!(sports_state(&run).ball, sports::Ball::Held(1)));
            }
            let s = sports_state(&run);
            assert!(s.positions[&3][0] - s.positions[&1][0] < 550);
            run.control(Pad::default()).unwrap();
            let s = sports_state(&run);
            assert!(matches!(s.ball, sports::Ball::Held(3)));
            assert_eq!(s.since_steal(), Some(0));
            assert_eq!(s.left, 45 * 60 - 120);
        }
    }

    #[test]
    fn holding_contest_chases_then_steals_and_counterpress_survives_reload() {
        let settings = spec(14, 5, 6);
        let mut run = session(settings.clone());
        run.control(tap(0)).unwrap();
        for _ in 0..20 {
            run.control(Pad::default()).unwrap();
        }
        assert!(matches!(sports_state(&run).ball, sports::Ball::Held(3)));
        let chase = Pad {
            held: [false, false, true, false],
            ..Pad::default()
        };
        let (r, f) = run.active();
        assert!(matches!(
            step(r, f, chase.axis, chase.held, None),
            Some(Action::Sports(sports::Action::Steal { holder: 3, .. }))
        ));
        // 按住争抢不能暂停对方带球。双方接近到触球距离后才换手。
        let before = sports_state(&run).positions[&3][0];
        run.control(chase).unwrap();
        assert!(sports_state(&run).positions[&3][0] < before);
        assert!(matches!(sports_state(&run).ball, sports::Ball::Held(3)));
        for _ in 0..50 {
            if matches!(sports_state(&run).ball, sports::Ball::Held(1 | 2)) {
                break;
            }
            run.control(chase).unwrap();
        }
        assert_eq!(sports_state(&run).since_steal(), Some(0));
        let game = settings
            .game(Uuid::from_u128(1), Uuid::from_u128(2))
            .unwrap();
        let mut restored = game.resume(run.cursor().run, &run.save().unwrap()).unwrap();
        for age in 0..=sports::STEAL_LOCK + 12 {
            for s in [&mut run, &mut restored] {
                assert_eq!(sports_state(s).since_steal(), Some(age));
                assert!(matches!(sports_state(s).ball, sports::Ball::Held(1 | 2)));
                s.control(chase).unwrap();
            }
        }
        assert!(matches!(sports_state(&run).ball, sports::Ball::Held(3 | 4)));
        assert_eq!(sports_state(&run).since_steal(), Some(0));
        assert_eq!(run.save().unwrap(), restored.save().unwrap());
        run.control(chase).unwrap();
        assert!(matches!(sports_state(&run).ball, sports::Ball::Held(3 | 4)));
    }

    #[test]
    fn possession_clock_and_match_clock_have_distinct_deadlines() {
        for difficulty in 1..=5 {
            let mut run = session(spec(13, difficulty, 2));
            let clock = 900 - 100 * u32::from(difficulty);
            for tick in 0..clock {
                run.control(protect_ball(tick)).unwrap();
            }
            let Frame::Sports(s) = run.frame() else {
                panic!()
            };
            assert!(matches!(
                s.ball,
                sports::Ball::Dead {
                    reason: "shot_clock",
                    team: 1
                }
            ));
            assert_eq!((s.left, s.clock), (1500 - clock, 0));
            run.control(Pad::default()).unwrap();
            let Frame::Sports(s) = run.frame() else {
                panic!()
            };
            assert_eq!((s.left, u32::from(s.clock)), (1500 - clock, clock));
        }
    }

    #[test]
    fn only_a_basketball_buzzer_shot_continues_past_the_final_tick() {
        for genre in [13, 14] {
            let mut settings = spec(genre, 1, 6);
            settings.parameters.seconds = Some(10);
            let mut run = session(settings);
            for tick in 0..599 {
                run.control(protect_ball(tick)).unwrap();
            }
            run.control(tap(0)).unwrap();
            if genre == 13 {
                assert!(run.verdict().is_none());
                assert!(run.commands().is_empty());
                for _ in 1..30 {
                    // 即便按钮边沿在终场时到达，也只能推进已出手的球。
                    assert!(run.control(tap(1)).unwrap());
                }
                assert!(matches!(run.frame(), Frame::Sports(s) if s.score == [3, 0]));
                stopped(&mut run, "胜利");
            } else {
                stopped(&mut run, "平局");
            }
        }
    }

    #[test]
    fn duel_timeout_waits_for_a_new_press_and_resets_the_round_clock() {
        let mut settings = spec(18, 5, 2);
        settings.parameters.seconds = Some(10);
        let mut run = session(settings);
        let guard = Pad {
            held: [false, false, false, true],
            ..Pad::default()
        };
        for _ in 0..600 {
            run.control(guard).unwrap();
        }
        assert!(matches!(run.frame(), Frame::Duel(s) if s.outcome == Some(duel::Outcome::Draw)));
        assert_eq!(run.commands(), ["下一局"]);
        let cursor = run.cursor();
        assert!(!run.control(guard).unwrap());
        assert_eq!(run.cursor(), cursor);
        run.control(tap(0)).unwrap();
        assert!(
            matches!(run.frame(), Frame::Duel(s) if s.round == 2 && s.tick == 0 && s.outcome.is_none())
        );
    }

    #[test]
    fn one_bridge_press_then_hold_right_and_climb() {
        let (r, mut f) = start(2);
        input(&r, &mut f, [false; 4], Some(0));
        input(&r, &mut f, [false; 4], None);
        assert!(matches!(&f, Frame::Assembly(s) if s.links.contains(&1)));
        for _ in 0..320 {
            input(&r, &mut f, [false, true, true, false], None);
        }
        assert!(status(&r, &f).contains("登顶"));
    }

    #[test]
    fn street_closure_and_safe_stops() {
        let (r, mut f) = start(3);
        for press in [0, 1, 2, 0, 1, 0] {
            input(&r, &mut f, [false; 4], Some(press));
            for _ in 0..450 {
                if matches!(&f, Frame::Road(s) if s.route.is_empty()) {
                    break;
                }
                input(&r, &mut f, [false; 4], None);
            }
        }
        assert!(matches!(&f, Frame::Road(s) if s.node == 3 && !s.driving
            && s.vehicle == 2 && s.closed.contains(&1)));
    }

    #[test]
    fn drifting_and_boost_reach_finish() {
        let (r, mut f) = start(19);
        let Rules::Road(track) = &r else { panic!() };
        let mut exceeded = false;
        for _ in 0..600 {
            let boost = matches!(&f, Frame::Road(s) if s.held.contains(&1));
            input(&r, &mut f, [true, true, false, false], boost.then_some(2));
            exceeded |= matches!(&f, Frame::Road(s) if s.speed > u32::from(track.max_speed));
            if matches!(&f, Frame::Road(s) if s.laps > 0) {
                break;
            }
        }
        assert!(exceeded);
        assert!(matches!(&f, Frame::Road(s) if s.laps == 1 && s.spent.contains(&1)));
    }

    #[test]
    fn opening_shot_then_opponent_restarts() {
        for (genre, points) in [(13, 3), (14, 1)] {
            let (r, mut f) = start(genre);
            input(&r, &mut f, [false; 4], Some(0));
            for _ in 0..35 {
                if matches!(&f, Frame::Sports(s) if matches!(s.ball, sports::Ball::Dead { .. })) {
                    break;
                }
                input(&r, &mut f, [false; 4], None);
            }
            assert!(matches!(&f, Frame::Sports(s) if s.score == [points, 0]));
            input(&r, &mut f, [false; 4], None);
            assert!(matches!(&f, Frame::Sports(s) if matches!(s.ball, sports::Ball::Held(3))));
        }
    }

    #[test]
    fn idle_fighter_can_lose_then_start_another_round() {
        let (r, mut f) = start(18);
        for _ in 0..600 {
            input(&r, &mut f, [false; 4], None);
        }
        assert!(matches!(&f, Frame::Duel(s) if s.outcome == Some(duel::Outcome::Win(1))));
        input(&r, &mut f, [false; 4], Some(0));
        assert!(matches!(&f, Frame::Duel(s) if s.round == 2 && s.outcome.is_none()));
    }
}
