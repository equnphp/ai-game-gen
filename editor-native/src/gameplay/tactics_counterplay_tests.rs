//! 直接用战棋执行器走完每一条计划，费用和射线不依赖表现层。
use super::*;
fn board(hp: u16) -> Rules {
    let unit = |id, team, cell, reach| Unit {
        id,
        team,
        cell,
        initiative: if team == 1 { 5 } else { 1 },
        hp,
        ap: 3,
        strike_cost: 2,
        reach,
        power: 8,
        affinity: 0,
    };
    Rules {
        width: 7,
        costs: vec![1; 7],
        exits: vec![15; 7],
        elevation: vec![0; 7],
        units: vec![unit(101, 1, 0, 2), unit(1, 0, 6, 1)],
    }
}
fn plan(s: &State, r: &Rules) -> Action {
    s.counterplay(r, s.active, &s.range(r, s.active).unwrap())
        .expect("应能形成合法指令")
}
#[test]
fn ranged_unit_stops_at_a_lower_firing_cell_and_preserves_ap() {
    let mut r = board(8);
    r.elevation[5] = 200;
    let mut s = State::start(&r).unwrap();
    let first = plan(&s, &r);
    assert!(matches!(
        first,
        Action::Move {
            to: 3,
            expected_cost: 3,
            ..
        }
    ));
    s.apply(&r, &first).unwrap();
    assert_eq!(s.active, 1);
    s.apply(&r, &Action::End { unit: 1 }).unwrap();
    let second = plan(&s, &r);
    s.apply(&r, &second).unwrap();
    assert_eq!(s.last_path, [3, 4]);
    assert_eq!(s.remaining, 2);
    let finish = plan(&s, &r);
    s.apply(&r, &finish).unwrap();
    assert_eq!(s.winner, Some(1));
}

#[test]
fn ranged_unit_can_backstep_out_of_a_lethal_counterattack() {
    let mut r = board(20);
    r.units[0].cell = 3;
    r.units[1].cell = 4;
    r.units[1].power = 30;
    let mut s = State::start(&r).unwrap();
    let step = plan(&s, &r);
    assert!(matches!(
        step,
        Action::Move {
            to: 2,
            expected_cost: 1,
            ..
        }
    ));
    s.apply(&r, &step).unwrap();
    let before = serde_json::to_vec(&s).unwrap();
    assert_eq!(
        s.apply(
            &r,
            &Action::Move {
                unit: 101,
                to: 1,
                expected_cost: 9
            }
        ),
        Err(STALE)
    );
    assert_eq!(before, serde_json::to_vec(&s).unwrap());
    let shot = plan(&s, &r);
    s.apply(&r, &shot).unwrap();
    assert_eq!(s.active, 1);
    assert_eq!(
        s.apply(
            &r,
            &Action::Strike {
                unit: 1,
                target: 101
            }
        ),
        Err(BLOCKED)
    );
}
