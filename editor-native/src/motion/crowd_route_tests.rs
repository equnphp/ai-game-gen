//! 从普通 B 版的同一固定快照启动真实多角色会话，所有坐标单位为毫米。
use super::{
    gate_tests::{body, load, named_id, sample},
    *,
};
use crate::motion::Point;
use uuid::Uuid;
const WEST: Point = [3500., 3500.];
const EAST: Point = [8500., 3500.];

fn id(n: u8) -> Uuid {
    Uuid::from_u128(0x629ab67f_26fd_4846_828e_110b4566dc00 + u128::from(n))
}
fn lane() -> NarrowPassage {
    NarrowPassage {
        id: id(9),
        ends: [[5500., 3500.], [6500., 3500.]],
        half_width_mm: 600,
        bays: [[4500., 5500.], [7500., 5500.]],
    }
}

fn map() -> (StaticMap, String, String, String) {
    let samples = sample("GG_MOTION_SAMPLES=");
    let b = &samples[1];
    let scene = body(b);
    (
        load(b).unwrap(),
        scene["entryZoneId"].as_str().unwrap().into(),
        named_id(scene, "actors", "小角色"),
        named_id(scene, "actors", "大角色"),
    )
}
fn member(n: u8, actor: &str, position: Point, behavior: CrowdBehavior) -> CrowdMember {
    CrowdMember {
        id: id(n),
        actor_id: actor.into(),
        position,
        heading: 0.,
        priority: 0,
        behavior,
        wait_ticks: 360,
    }
}
fn start_pair(reversed: bool, other_wait: u32) -> CrowdSession {
    let (scene, zone, small, large) = map();
    let mut list = vec![
        member(1, &small, WEST, CrowdBehavior::MoveTo(EAST)),
        member(2, &large, EAST, CrowdBehavior::MoveTo(WEST)),
    ];
    list[1].wait_ticks = other_wait;
    if reversed {
        list.reverse();
    }
    CrowdSession::start(&scene, &zone, list, Some(lane())).unwrap()
}
fn gap(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn advance(game: &mut CrowdSession, commands: &[CrowdCommand]) {
    let old = game.frame().clone();
    let new = game.step(game.token(), commands).unwrap();
    for (key, actor) in &new.members {
        assert!(
            gap(actor.position, old.members[key].position) <= 50. + 1e-7,
            "超出脚点速度上限"
        );
        for (other, b) in &new.members {
            if key < other {
                assert!(
                    gap(actor.position, b.position) >= f64::from(actor.radius_mm + b.radius_mm),
                    "角色实体重叠"
                );
            }
        }
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn opposite_traffic_is_stable_and_both_actors_cross() {
    let mut first = start_pair(false, 360);
    let mut second = start_pair(true, 360);
    let mut entered = Vec::new();
    let mut min_gap = f64::INFINITY;
    let mut peak_wait = 0;
    let mut prior = None;
    for _ in 0..700 {
        advance(&mut first, &[]);
        advance(&mut second, &[]);
        let f = first.frame();
        assert_eq!(f.members, second.frame().members);
        assert_eq!(f.owner, second.frame().owner);
        assert_eq!(f.occupant, second.frame().occupant);
        let a = &f.members[&id(1)];
        let b = &f.members[&id(2)];
        peak_wait = peak_wait.max(b.waited);
        min_gap = min_gap.min(gap(a.position, b.position));
        if let Some(in_lane) = f.occupant {
            let permit = f.permit.as_ref().unwrap();
            assert_eq!(permit.owner, in_lane);
            assert_eq!(permit.intent_id, f.members[&in_lane].intent_id);
            if prior != Some(in_lane) {
                entered.push((in_lane, f.tick, permit.generation));
            }
        }
        prior = f.occupant;
        if f.all_arrived {
            break;
        }
    }
    let f = first.frame();
    println!(
        "GG_CROWD_PASSAGE=tick:{} entered:{entered:?} min_mm:{min_gap} wait:{} final:{:?}",
        f.tick,
        peak_wait,
        f.members.values().map(|a| a.position).collect::<Vec<_>>()
    );
    assert!(f.all_arrived, "{f:?}");
    assert_eq!(
        entered.iter().map(|v| v.0).collect::<Vec<_>>(),
        [id(1), id(2)]
    );
    assert!(entered[1].2 > entered[0].2 && peak_wait > 0 && f.members[&id(2)].waited == 0);
    assert!(gap(f.members[&id(1)].position, EAST) < 1e-6);
    assert!(gap(f.members[&id(2)].position, WEST) < 1e-6);
    assert_eq!((f.owner, f.occupant), (None, None));
}

#[test]
#[ignore = "需同次 Core 快照"]
fn cancellation_never_removes_physical_occupancy() {
    let mut game = start_pair(false, 360);
    for _ in 0..150 {
        advance(&mut game, &[]);
        if game.frame().members[&id(1)].position[0] >= 5900. {
            break;
        }
    }
    assert_eq!(game.frame().occupant, Some(id(1)));
    advance(
        &mut game,
        &[CrowdCommand::Assign {
            id: id(1),
            behavior: CrowdBehavior::Idle,
        }],
    );
    for _ in 0..70 {
        advance(&mut game, &[]);
        assert_eq!(game.frame().occupant, Some(id(1)));
        assert_eq!(game.frame().owner, None);
        assert_eq!(game.frame().members[&id(2)].status, CrowdStatus::Waiting);
    }
    advance(&mut game, &[CrowdCommand::Remove(id(1))]);
    assert_eq!(game.frame().owner, Some(id(2)));
    for _ in 0..400 {
        advance(&mut game, &[]);
        if game.frame().all_arrived {
            break;
        }
    }
    assert!(game.frame().all_arrived);
    assert_eq!(game.frame().occupant, None);
}

#[test]
#[ignore = "需同次 Core 快照"]
fn early_cancel_and_timeout_are_distinct_from_team_arrival() {
    let mut game = start_pair(false, 8);
    advance(&mut game, &[]);
    assert_eq!(game.frame().owner, Some(id(1)));
    assert_eq!(game.frame().occupant, None);
    advance(
        &mut game,
        &[CrowdCommand::Assign {
            id: id(1),
            behavior: CrowdBehavior::Idle,
        }],
    );
    assert_eq!(game.frame().owner, Some(id(2)));
    let mut timed = start_pair(false, 8);
    let party = timed.track_party(&[id(1), id(2)]).unwrap();
    assert_eq!(game.party_state(&party), PartyState::Superseded);
    for _ in 0..8 {
        advance(&mut timed, &[]);
    }
    let at = timed.frame().clone();
    assert_eq!(at.members[&id(2)].waited, 8);
    assert_eq!(timed.party_state(&party), PartyState::Waiting);
    timed.set_paused(true);
    assert!(timed.step(timed.token(), &[]).is_err());
    timed.set_paused(false);
    assert_eq!(timed.frame(), &at);
    for _ in 0..20 {
        advance(&mut timed, &[]);
        assert_eq!(timed.frame().members[&id(2)].status, CrowdStatus::Timeout);
        assert!(!timed.frame().all_arrived);
        assert_eq!(
            timed.party_state(&party),
            PartyState::Failed {
                member: id(2),
                reason: CrowdStatus::Timeout
            }
        );
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn leader_and_two_companions_stop_in_single_file() {
    let (scene, zone, small, _) = map();
    let follow = |n| CrowdBehavior::Follow {
        target: id(n),
        distance_mm: 1000,
    };
    let mut game = CrowdSession::start(
        &scene,
        &zone,
        vec![
            member(1, &small, [2500., 3500.], CrowdBehavior::MoveTo(EAST)),
            member(2, &small, [1500., 3500.], follow(1)),
            member(3, &small, [500., 3500.], follow(2)),
        ],
        None,
    )
    .unwrap();
    for _ in 0..900 {
        advance(&mut game, &[]);
        if game.frame().all_arrived {
            break;
        }
    }
    let f = game.frame();
    println!(
        "GG_CROWD_FOLLOW=tick:{} pos:{:?}",
        f.tick,
        f.members.values().map(|a| a.position).collect::<Vec<_>>()
    );
    assert!(f.all_arrived, "{f:?}");
    for n in [1, 2] {
        let lead = f.members[&id(n)].position;
        let rear = f.members[&id(n + 1)].position;
        assert!(lead[0] > rear[0] && gap(lead, rear) <= 1000.);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn opposing_patrols_do_not_swap_through_one_another() {
    let (scene, zone, small, _) = map();
    let patrol = |p| CrowdBehavior::Guard {
        patrol: Patrol::new(vec![p], 0, 3000, 700, 30).unwrap(),
        target: None,
    };
    let mut members = vec![
        member(1, &small, WEST, patrol(EAST)),
        member(2, &small, EAST, patrol(WEST)),
    ];
    for a in &mut members {
        a.wait_ticks = 10;
    }
    // B 版围栏在南侧留有绕行口，显式堵住它才能验证确实无路时的等待上限。

    for i in 0..3u8 {
        members.push(member(
            i + 3,
            &small,
            [6000., 8400. + 600. * f64::from(i)],
            CrowdBehavior::Idle,
        ));
    }
    let mut game = CrowdSession::start(&scene, &zone, members, None).unwrap();
    for _ in 0..130 {
        advance(&mut game, &[]);
        let f = game.frame();
        assert!(f.members[&id(1)].position[0] < f.members[&id(2)].position[0]);
    }
    assert!(
        [id(1), id(2)]
            .iter()
            .all(|k| game.frame().members[k].status == CrowdStatus::Timeout),
        "{:?}",
        game.frame()
    );
}

#[test]
#[ignore = "需同次 Core 快照"]
fn open_meeting_uses_a_detour_and_keeps_each_destination() {
    let (scene, zone, small, _) = map();
    let a = [1500., 5500.];
    let b = [4500., 5500.];
    let mut members = vec![
        member(1, &small, a, CrowdBehavior::MoveTo(b)),
        member(2, &small, b, CrowdBehavior::MoveTo(a)),
    ];
    let mut first = CrowdSession::start(&scene, &zone, members.clone(), None).unwrap();
    members.reverse();
    let mut second = CrowdSession::start(&scene, &zone, members, None).unwrap();
    let mut deviation = 0_f64;
    let mut min_gap = f64::INFINITY;
    for _ in 0..420 {
        advance(&mut first, &[]);
        advance(&mut second, &[]);
        assert_eq!(first.frame(), second.frame());
        let f = first.frame();
        for actor in f.members.values() {
            deviation = deviation.max((actor.position[1] - a[1]).abs());
        }
        min_gap = min_gap.min(gap(f.members[&id(1)].position, f.members[&id(2)].position));
        if f.all_arrived {
            break;
        }
    }
    let f = first.frame();
    println!(
        "GG_CROWD_OPEN=tick:{} lateral_mm:{deviation} min_mm:{min_gap}",
        f.tick
    );
    assert!(f.all_arrived && deviation >= 600., "{f:?}");
    assert!(gap(f.members[&id(1)].position, b) < 1e-6 && gap(f.members[&id(2)].position, a) < 1e-6);
    assert!(
        f.members
            .values()
            .all(|m| m.waited == 0 && m.intent_id == 1)
    );
}
#[test]
#[ignore = "需同次 Core 快照"]
fn four_way_meeting_makes_progress_in_both_orders() {
    let (scene, zone, small, _) = map();
    let points = [
        [500., 3500.],
        [4500., 3500.],
        [2500., 1500.],
        [2500., 5500.],
    ];
    let mut list: Vec<_> = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            member(
                (i + 1) as u8,
                &small,
                *p,
                CrowdBehavior::MoveTo(points[i ^ 1]),
            )
        })
        .collect();
    let mut game = CrowdSession::start(&scene, &zone, list.clone(), None).unwrap();
    list.reverse();
    let mut again = CrowdSession::start(&scene, &zone, list, None).unwrap();
    for _ in 0..750 {
        advance(&mut game, &[]);
        advance(&mut again, &[]);
        assert_eq!(game.frame(), again.frame());
        if game.frame().all_arrived {
            break;
        }
    }
    let f = game.frame();
    println!(
        "GG_CROWD_CROSS=tick:{} pos:{:?}",
        f.tick,
        f.members.values().map(|a| a.position).collect::<Vec<_>>()
    );
    assert!(f.all_arrived, "{f:?}");
    for (i, &goal) in points.iter().enumerate() {
        assert!(gap(f.members[&id((i ^ 1) as u8 + 1)].position, goal) < 1e-6);
    }
}

#[test]
#[ignore = "需同次 Core 快照"]
fn unmarked_passage_can_use_an_open_alternative() {
    let (scene, zone, small, _) = map();
    let members = vec![
        member(1, &small, WEST, CrowdBehavior::MoveTo(EAST)),
        member(2, &small, EAST, CrowdBehavior::MoveTo(WEST)),
    ];
    let mut game = CrowdSession::start(&scene, &zone, members, None).unwrap();
    let mut south = false;
    for _ in 0..650 {
        advance(&mut game, &[]);
        south |= game
            .frame()
            .members
            .values()
            .any(|a| a.position[1] >= 8300.);
        if game.frame().all_arrived {
            break;
        }
    }
    assert!(south && game.frame().all_arrived, "{:?}", game.frame());
}
#[test]
#[ignore = "需同次 Core 快照"]
fn wall_side_is_never_used_as_a_shortcut() {
    let (scene, zone, small, _) = map();
    let a = [1500., 500.];
    let b = [4500., 500.];
    let members = vec![
        member(1, &small, a, CrowdBehavior::MoveTo(b)),
        member(2, &small, b, CrowdBehavior::MoveTo(a)),
    ];
    let mut game = CrowdSession::start(&scene, &zone, members, None).unwrap();
    let mut inside = false;
    for _ in 0..420 {
        advance(&mut game, &[]);
        for actor in game.frame().members.values() {
            assert!(actor.position[1] >= f64::from(actor.radius_mm));
            inside |= actor.position[1] >= 1100.;
        }
        if game.frame().all_arrived {
            break;
        }
    }
    assert!(inside && game.frame().all_arrived, "{:?}", game.frame());
}

#[test]
#[ignore = "需同次 Core 快照"]
fn party_gathers_around_one_leader_without_counting_an_unrelated_guard() {
    let (scene, zone, small, large) = map();
    let follow = CrowdBehavior::Follow {
        target: id(1),
        distance_mm: 1100,
    };
    let mut game = CrowdSession::start(
        &scene,
        &zone,
        vec![
            member(1, &large, [2500., 3500.], CrowdBehavior::MoveTo(EAST)),
            member(2, &small, [1500., 3500.], follow.clone()),
            member(3, &small, [500., 3500.], follow),
            member(
                4,
                &small,
                [1500., 6500.],
                CrowdBehavior::Guard {
                    patrol: Patrol::new(vec![[1500., 6500.], [3500., 6500.]], 4, 2500, 900, 30)
                        .unwrap(),
                    target: None,
                },
            ),
        ],
        None,
    )
    .unwrap();
    for invalid in [vec![], vec![id(1), id(1)], vec![id(4)], vec![id(9)]] {
        assert!(game.track_party(&invalid).is_err());
    }
    let team = game.track_party(&[id(2), id(1), id(3)]).unwrap();
    assert_eq!(game.party_state(&team), PartyState::EnRoute);
    for _ in 0..700 {
        advance(&mut game, &[]);
        if game.party_state(&team) == PartyState::Arrived {
            break;
        }
    }
    let f = game.frame();
    println!(
        "GG_CROWD_PARTY=tick:{} pos:{:?}",
        f.tick,
        f.members.values().map(|a| a.position).collect::<Vec<_>>()
    );
    assert_eq!(game.party_state(&team), PartyState::Arrived, "{f:?}");
    assert!(!f.all_arrived);
    for n in [2, 3] {
        assert!(gap(f.members[&id(n)].position, EAST) <= 1100.);
    }
    advance(
        &mut game,
        &[CrowdCommand::Assign {
            id: id(1),
            behavior: CrowdBehavior::MoveTo(WEST),
        }],
    );
    assert_eq!(game.party_state(&team), PartyState::Superseded);
    let new_team = game.track_party(&[id(1), id(3)]).unwrap();
    advance(&mut game, &[CrowdCommand::Remove(id(3))]);
    assert_eq!(game.party_state(&new_team), PartyState::Superseded);
}
