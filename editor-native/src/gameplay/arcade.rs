//! 六类动作玩法只生成既有执行器的规则。目标、按键和显示由宿主根据已提交的帧解释。
use super::{Rules, assembly, blueprint::Spec, duel, road, sports};

pub(super) fn build(s: &Spec) -> Result<Rules, &'static str> {
    if !(1..=5).contains(&s.difficulty) || !(2..=6).contains(&s.length) {
        return Err(super::BAD);
    }
    Ok(match s.genre {
        2 => Rules::Assembly(crossing(s)),
        3 => Rules::Road(city(s)),
        13 | 14 => Rules::Sports(field(s)),
        18 => Rules::Duel(ring(s)),
        19 => Rules::Road(circuit(s)),
        _ => return Err(super::MISMATCH),
    })
}

fn crossing(s: &Spec) -> assembly::Rules {
    use assembly::{Face, Joint, Part};

    // 1 是起点，2、3 是连成一体的桥板，4 是对岸，后续台阶依次编号。
    // 桥板平放在谷底，等待不会错过装配时机。也可落到桥板上走到对岸再爬上去。
    let difficulty = i32::from(s.difficulty);
    let bank = 800 + 100 * difficulty;
    let span = 900 + 200 * i32::from(s.length) + 100 * i32::from(s.seed % 5);
    let gravity = 10 + difficulty;
    let part = |id, x, width, height, fixed| Part {
        id,
        at: [x, 0, 0],
        size: [width, height, 800],
        fixed,
        mass: 2,
        friction: 800,
        climb: if id >= 4 { vec![Face::NegX] } else { vec![] },
    };
    let mut parts = vec![
        part(1, 0, 1600, bank, true),
        part(2, 1600, span, 200, false),
        part(3, 1600 + span, span, 200, false),
        part(4, 1600 + 2 * span, 1200, bank, true),
    ];
    let mut end = 2800 + 2 * span;
    let mut top = bank;
    for i in 1..s.length {
        let variation = i32::from(s.seed.rotate_right(u32::from(i)) % 4);
        let width = 1000 + 100 * variation;
        top += 100 * (3 + difficulty + variation);
        parts.push(part(4 + u16::from(i), end, width, top, true));
        end += width;
    }
    assembly::Rules {
        world: [end, top + 1800, 800],
        spawn: [400, bank, 200],
        actor_size: [400, 1100, 400],
        walk_step: 100,
        climb_step: 100,
        // 从谷底一路不休息也能登顶。每档留有不同的额外体力。
        stamina: ((top - 200) / 100 + 6 - difficulty) as u16,
        climb_cost: 1,
        gravity,
        // 两块板总质量为 4，一次最大上推恰让锚点对齐，下一步即可连接 1。
        max_force: 4 * (bank - 200 + gravity),
        parts,
        joints: vec![
            Joint {
                id: 1,
                a: 1,
                b: 2,
                anchor_a: [1600, bank - 100, 400],
                anchor_b: [0, 100, 400],
            },
            Joint {
                id: 2,
                a: 2,
                b: 3,
                anchor_a: [span, 100, 400],
                anchor_b: [0, 100, 400],
            },
        ],
        initial_links: vec![2],
    }
}

fn node(x: i32, z: i32, safe_stop: bool) -> road::Node {
    road::Node {
        position: [x, 0, z],
        layer: 0,
        safe_stop,
        boost: None,
    }
}

fn lane(from: u16, to: u16, difficulty: u8) -> road::Edge {
    road::Edge {
        from,
        to,
        cost: 1,
        width: 8400 - 400 * u16::from(difficulty),
        walk: false,
        drive: true,
        ramp: false,
        grip: 1000 - 65 * u16::from(difficulty),
        bend: 0,
    }
}

fn road_rules(
    s: &Spec,
    nodes: Vec<road::Node>,
    edges: Vec<road::Edge>,
    checkpoints: Vec<u16>,
) -> road::Rules {
    let racing = !checkpoints.is_empty();
    road::Rules {
        nodes,
        edges,
        spawn: 0,
        vehicle: if racing { 0 } else { 1 },
        driving: racing,
        pedestrian_width: 650,
        walk_speed: 100,
        car_width: 1800,
        max_speed: if racing { 480 } else { 340 },
        // 每站都会停车。即使在短边漂移，也要能在到站之前用到提升后的速度上限。
        acceleration: if racing {
            64 - 4 * u16::from(s.difficulty)
        } else {
            24 - 2 * u16::from(s.difficulty)
        },
        brake: 32,
        steering: 1000,
        checkpoints,
    }
}

fn city(s: &Spec) -> road::Rules {
    // 0→1 与 2→3 是人行道。停车点 1、2 之间只有机动车道，不能徒步跳过换控。
    let length = i32::from(s.length);
    let block = 4000 + 200 * i32::from(s.seed % 11);
    let street = block * (length + 1);
    let side = if s.seed & 1 == 0 { 1 } else { -1 };
    let mut nodes = vec![
        node(-block, 0, false),
        node(0, 0, true),
        node(street, 0, true),
        node(street + block, 0, false),
    ];
    let foot = |from, to| road::Edge {
        walk: true,
        drive: false,
        width: 1200,
        ..lane(from, to, s.difficulty)
    };
    let mut edges = vec![foot(0, 1), lane(1, 2, s.difficulty), foot(2, 3)];
    // 主路编号 1。封路后仍保留通往同一目的地的单向绕行道路。
    let mut previous = 1;
    for i in 1..=s.length {
        let next = nodes.len() as u16;
        nodes.push(node(i32::from(i) * block, side * 9000, false));
        edges.push(lane(previous, next, s.difficulty));
        previous = next;
    }
    edges.push(lane(previous, 2, s.difficulty));
    road_rules(s, nodes, edges, vec![])
}

fn circuit(s: &Spec) -> road::Rules {
    // 四个有向检查点与节点同序。支路经过桥下的 4、5，驶回 2 不算过门。
    let long = 12_000 + i32::from(s.length) * 2000;
    let short = 10_000 + i32::from(s.seed % 31) * 100;
    let mut nodes = vec![
        node(0, 0, false),
        node(long, 0, false),
        node(long, short, false),
        node(0, short, false),
        node(long, 0, false),
        node(long + 8000, short / 2, false),
    ];
    nodes[1].boost = Some(road::Boost {
        ticks: 55 + s.seed % 31,
        speed_bonus: 160,
    });
    for n in &mut nodes[4..] {
        n.layer = -1;
        n.position[1] = -3500;
    }
    let mut edges = Vec::new();
    for from in 0..4 {
        // 中性转向有过弯余量，手动转向仍可漂移或撞到路缘。
        let mut edge = lane(from, (from + 1) % 4, s.difficulty);
        edge.bend = (25 + 8 * i16::from(s.difficulty)) * if from % 2 == 0 { 1 } else { -1 };
        edges.push(edge);
    }
    for (from, to) in [(0, 4), (4, 5), (5, 2)] {
        let mut edge = lane(from, to, s.difficulty);
        edge.ramp = from == 0 || to == 2;
        edges.push(edge);
    }
    road_rules(s, nodes, edges, vec![0, 1, 2, 3])
}

fn field(s: &Spec) -> sports::Rules {
    use sports::{Field, Player};

    let difficulty = i32::from(s.difficulty);
    let basketball = s.genre == 13;
    // 以进攻目标为参照布阵，所有场长下开球点到目标的距离一致，便于复用蓄力刻度。
    let (field, length, width, shot) = if basketball {
        (
            Field::Basket {
                inset: 1000,
                height: 3000,
                hoop: 460 - 45 * difficulty,
                arc: 6750,
                shot_clock: 900 - 100 * u16::from(s.difficulty),
            },
            13_000 + 800 * i32::from(s.length),
            9000 + 200 * i32::from(s.seed % 13),
            10_000,
        )
    } else {
        (
            Field::Soccer {
                half_goal: 2400 - 200 * difficulty,
                height: 2300,
            },
            15_000 + 1000 * i32::from(s.length),
            11_000 + 200 * i32::from(s.seed % 13),
            11_500,
        )
    };
    let centre = width / 2;
    let wing = 2200 + 100 * i32::from(s.seed % 9);
    let side = if s.seed & 1 == 0 { 1 } else { -1 };
    let player = |id, team, x, z| Player {
        id,
        team,
        at: [x, z],
    };
    sports::Rules {
        length,
        width,
        radius: if basketball { 120 } else { 110 },
        gravity: 10,
        ticks: 60 * (15 + 5 * u32::from(s.length)),
        field,
        // 1、2 攻正 X，3、4 攻负 X。两侧接应点均在持球人身后，开场可安全回传。
        players: vec![
            player(1, 0, length - shot, centre),
            player(2, 0, length - shot - 1500, centre - side * wing),
            player(3, 1, shot, centre + side * 1000),
            player(4, 1, shot + 1500, centre - side * wing),
        ],
        starter: 1,
    }
}

fn ring(s: &Spec) -> duel::Rules {
    let difficulty = u16::from(s.difficulty);
    let width = 8500 + i32::from(s.length) * 500;
    let spacing = 1000 + 50 * i32::from(s.seed % 13);
    let jab = duel::Strike {
        startup: 4,
        active: 3,
        recovery: 11,
        lunge: 60,
        forward: [0, 950],
        height: [650, 1500],
        damage: 12,
        knockback: 90,
        hit_stun: 15,
        block_stun: 6,
        block_push: 80,
        // 只有轻击实际命中后才能取消收招接重击，难度越高确认窗口越短。
        cancel: Some(duel::Cancel {
            first: 5,
            end: 16 - difficulty,
            into: vec![1],
        }),
    };
    let heavy = duel::Strike {
        startup: 7,
        active: 4,
        recovery: 18,
        lunge: 40,
        forward: [0, 1200],
        height: [300, 1350],
        damage: 24,
        knockback: 450,
        hit_stun: 18,
        block_stun: 9,
        block_push: 150,
        cancel: None,
    };
    duel::Rules {
        width,
        spawn: [width / 2 - spacing, width / 2 + spacing],
        push_radius: 300,
        hurt_radius: 260,
        body_height: 1650,
        speed: 80,
        jump_speed: 230,
        gravity: 12,
        hp: 48 + 12 * u16::from(s.length) + 4 * difficulty,
        round_ticks: 60 * (20 + 5 * u32::from(s.length)),
        buffer_ticks: 8 - s.difficulty,
        protection_ticks: 3,
        strikes: vec![jab, heavy],
    }
}

#[cfg(test)]
mod tests {
    use super::super::View;
    use super::*;

    const GENRES: [u8; 6] = [2, 3, 13, 14, 18, 19];

    fn spec(genre: u8, difficulty: u8, length: u8, seed: u16) -> Spec {
        Spec {
            title: "动作玩法".into(),
            parameters: Default::default(),
            chapters: vec![],
            genre,
            view: View::Isometric,
            seed,
            difficulty,
            length,
        }
    }

    #[test]
    fn every_band_starts_and_generation_is_repeatable() {
        for genre in GENRES {
            for difficulty in 1..=5 {
                for length in 2..=6 {
                    for seed in [0, 1234, u16::MAX] {
                        let s = spec(genre, difficulty, length, seed);
                        let rules = build(&s).unwrap();
                        rules.start().unwrap();
                        assert_eq!(
                            serde_json::to_vec(&rules).unwrap(),
                            serde_json::to_vec(&build(&s).unwrap()).unwrap()
                        );
                    }
                }
            }
            let encode =
                |d, n, seed| serde_json::to_vec(&build(&spec(genre, d, n, seed)).unwrap()).unwrap();
            let baseline = encode(1, 2, 0);
            assert_ne!(baseline, encode(1, 2, 1));
            assert_ne!(baseline, encode(2, 2, 0));
            assert_ne!(baseline, encode(1, 3, 0));
        }
        for genre in 0..=20 {
            if !GENRES.contains(&genre) {
                assert!(build(&spec(genre, 1, 2, 0)).is_err());
            }
        }
        for (d, n) in [(0, 2), (6, 2), (1, 1), (1, 7)] {
            assert!(build(&spec(2, d, n, 0)).is_err());
        }
    }

    #[test]
    fn both_bridge_and_valley_reach_the_last_ledge() {
        use assembly::Action::*;
        for difficulty in 1..=5 {
            for length in 2..=6 {
                let r = crossing(&spec(2, difficulty, length, u16::MAX));
                let goal = r.parts.last().unwrap().id;
                for bridge in [false, true] {
                    let mut state = assembly::State::start(&r).unwrap();
                    state.apply(&r, &Tick).unwrap();
                    if bridge {
                        state
                            .apply(
                                &r,
                                &Force {
                                    part: 2,
                                    force: [0, r.max_force, 0],
                                },
                            )
                            .unwrap();
                        state.apply(&r, &Connect { joint: 1 }).unwrap();
                    }
                    let mut reached_valley = false;
                    for _ in 0..400 {
                        if state.support == Some(goal) {
                            break;
                        }
                        let [x, y, _] = state.actor;
                        reached_valley |= y == 200;
                        let wall = r.parts.iter().find(|p| {
                            p.at[0] == x + r.actor_size[0]
                                && y < p.at[1] + p.size[1]
                                && !p.climb.is_empty()
                        });
                        let action = if let Some(p) = wall {
                            Climb { part: p.id }
                        } else if state.support.is_none() && state.climbing.is_none() {
                            Tick
                        } else {
                            Walk {
                                dx: r.walk_step,
                                dz: 0,
                            }
                        };
                        state.apply(&r, &action).unwrap();
                        assert_eq!(state.recovery, None);
                    }
                    assert_eq!(state.support, Some(goal));
                    assert_eq!(reached_valley, !bridge);
                }
            }
        }
    }

    fn travel(r: &road::Rules, state: &mut road::State, to: u16, drift: bool) {
        state.apply(r, &road::Action::Route { to }).unwrap();
        for _ in 0..600 {
            let input = if state.driving {
                road::Action::Tick {
                    throttle: 1000,
                    steer: 0,
                    drift,
                }
            } else {
                road::Action::Walk
            };
            state.apply(r, &input).unwrap();
            if state.destination.is_none() {
                assert_eq!((state.node, state.offset, state.speed), (to, 0, 0));
                return;
            }
        }
        panic!("未能到站");
    }

    #[test]
    fn city_requires_both_control_changes_even_after_closure() {
        use road::Action::*;
        let r = city(&spec(3, 5, 6, 10));
        let mut state = road::State::start(&r).unwrap();
        assert!(state.apply(&r, &Board).is_err());
        travel(&r, &mut state, 1, false);
        assert!(state.apply(&r, &Route { to: 2 }).is_err());
        state.apply(&r, &Board).unwrap();
        state.apply(&r, &Route { to: 2 }).unwrap();
        assert_eq!(state.route, [1]);
        state
            .apply(
                &r,
                &Closure {
                    edge: 1,
                    closed: true,
                },
            )
            .unwrap();
        assert_eq!(state.route.front(), Some(&3));
        travel(&r, &mut state, 2, false);
        assert!(state.apply(&r, &Route { to: 3 }).is_err());
        state.apply(&r, &Exit).unwrap();
        travel(&r, &mut state, 3, false);
        assert_eq!(state.vehicle, 2);
    }

    #[test]
    fn only_ordered_laps_count_and_boost_is_consumed_once() {
        use road::Action::*;
        let r = circuit(&spec(19, 5, 6, 30));
        let mut state = road::State::start(&r).unwrap();
        for to in [4, 5, 2, 3, 0] {
            travel(&r, &mut state, to, false);
        }
        assert_eq!((state.laps, state.next_gate), (0, 0));
        assert!(state.held.is_empty());
        state.apply(&r, &Take { edge: 0 }).unwrap();
        state
            .apply(
                &r,
                &Tick {
                    throttle: 1000,
                    steer: 0,
                    drift: true,
                },
            )
            .unwrap();
        assert!(state.drifting);
        state.apply(&r, &Reset).unwrap();
        travel(&r, &mut state, 1, true);
        state.apply(&r, &UseBoost { node: 1 }).unwrap();
        for to in [2, 3, 0, 1] {
            travel(&r, &mut state, to, true);
        }
        assert_eq!((state.laps, state.next_gate), (1, 1));
        assert!(state.spent.contains(&1));
        assert!(state.held.is_empty());
    }

    #[test]
    fn passing_scoring_and_restart_use_real_possession() {
        use sports::{Action, Ball};
        for genre in [13, 14] {
            for seed in [0, u16::MAX] {
                let r = field(&spec(genre, 5, 6, seed));
                let mut state = sports::State::start(&r).unwrap();
                let mut pass = state.clone();
                let [x, z] = pass.positions[&1];
                let [tx, tz] = pass.positions[&2];
                let velocity = [((tx - x) / 10) as i16, 45, ((tz - z) / 10) as i16];
                for step in 0..10 {
                    pass.apply(
                        &r,
                        &Action::Tick {
                            moves: vec![],
                            contest: vec![2, 3, 4],
                            release: (step == 0).then_some((1, velocity)),
                        },
                    )
                    .unwrap();
                    if matches!(pass.ball, Ball::Held(2)) {
                        break;
                    }
                }
                assert!(matches!(pass.ball, Ball::Held(2)));

                // 篮球第 30 步下降穿圈，足球第 20 步整球过线。都由执行器计算分值。
                let (shot, steps, points) = if genre == 13 {
                    ([300, 195, 0], 30, 3)
                } else {
                    ([600, 100, 0], 20, 1)
                };
                for step in 0..steps {
                    state
                        .apply(
                            &r,
                            &Action::Tick {
                                moves: vec![],
                                contest: vec![2, 3, 4],
                                release: (step == 0).then_some((1, shot)),
                            },
                        )
                        .unwrap();
                }
                assert_eq!(state.score, [points, 0]);
                assert!(matches!(state.ball, Ball::Dead { team: 1, .. }));
                assert!(state.apply(&r, &Action::Restart { player: 1 }).is_err());
                state.apply(&r, &Action::Restart { player: 3 }).unwrap();
                assert!(matches!(state.ball, Ball::Held(3)));
            }
        }
    }

    #[test]
    fn confirmed_jab_can_chain_into_heavy_and_finish_a_round() {
        use duel::{Action, Event, Input, Outcome};
        let r = ring(&spec(18, 5, 6, 12));
        let mut state = duel::State::start(&r).unwrap();
        let mut chained = false;
        for _ in 0..600 {
            let [a, b] = &state.fighters;
            let mut input = Input::default();
            if let Some(attack) = a.attack {
                if attack.strike == 0 && attack.contact == Some(duel::Contact::Hit) {
                    input.attack = Some(1);
                }
            } else if b.x - a.x > 1000 {
                input.axis = 1;
            } else {
                input.attack = Some(0);
            }
            state
                .apply(
                    &r,
                    &Action::Tick {
                        round: state.round,
                        inputs: [input, Input::default()],
                    },
                )
                .unwrap();
            chained |= state.events.iter().any(|event| {
                matches!(
                    event,
                    Event::Started {
                        player: 0,
                        strike: 1,
                        cancelled: Some(0)
                    }
                )
            });
            if state.outcome.is_some() {
                break;
            }
        }
        assert!(chained);
        assert_eq!(state.outcome, Some(Outcome::Win(0)));
        assert_eq!(state.fighters[1].hp, 0);
        state.apply(&r, &Action::NextRound { round: 1 }).unwrap();
        assert_eq!((state.round, state.score), (2, [1, 0]));
    }
}
