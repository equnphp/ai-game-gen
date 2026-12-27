use super::*;

fn params() -> Kinematics {
    Kinematics {
        speed_mm_s: 3000,
        accel_mm_s2: 12000,
        brake_mm_s2: 12000,
    }
}

#[test]
fn manual_control_invalidates_goal_and_bad_input_is_atomic() {
    let map = Space::new(6, 6, &[true; 36], &[]).unwrap();
    let mut actor = Controller::new(&map, [500., 500.], 100, false, params()).unwrap();
    actor.follow_from_rest([5500., 500.], 1000).unwrap();
    assert_eq!(
        actor.step(Drive::Manual([f64::NAN, 0.])),
        Err(Error::InvalidInput)
    );
    assert_eq!(actor.ticks(), 0);
    assert_eq!(actor.progress(), Progress::Following);
    actor.step(Drive::Continue).unwrap();
    assert_eq!(actor.velocity(), [200., 0.]);
    actor.step(Drive::Manual([0., 0.])).unwrap();
    assert_eq!(actor.progress(), Progress::Idle);
    let stopped = actor.position();
    for _ in 0..60 {
        actor.step(Drive::Continue).unwrap();
    }
    assert_eq!(actor.position(), stopped);
    for _ in 0..20 {
        actor.step(Drive::Manual([3., 4.])).unwrap();
    }
    assert!(
        (actor.velocity()[0] - 1800.).abs() < 1e-7 && (actor.velocity()[1] - 2400.).abs() < 1e-7
    );
    assert_eq!(
        actor.follow_from_rest([4000., 4000.], 2000),
        Err(Error::InvalidInput)
    );
}

#[test]
fn contact_removes_inward_speed_without_killing_tangent() {
    let map = Space::new(
        3,
        4,
        &[true; 12],
        &[Shape::Box {
            center: [1500, 2000],
            size: [100, 4000],
            yaw_mdeg: 0,
        }],
    )
    .unwrap();
    let mut actor = Controller::new(&map, [1000., 500.], 200, false, params()).unwrap();
    let mut hits = 0;
    for _ in 0..36 {
        let step = actor.step(Drive::Manual([1., 1.])).unwrap();
        if step.first.is_some() {
            hits += 1;
            assert_eq!(actor.velocity()[0], 0.);
            assert!(actor.velocity()[1] > 0.);
        }
        assert!(actor.position()[0] <= 1250.);
    }
    assert!(hits > 1 && actor.position()[1] > 1000.);
}

#[test]
fn precise_braking_for_short_diagonal_and_asymmetric_rates() {
    let map = Space::new(8, 8, &[true; 64], &[]).unwrap();
    for (accel, brake) in [(50_000, 2400), (2700, 60_000), (480, 480)] {
        let mut actor = Controller::new(
            &map,
            [500., 500.],
            100,
            true,
            Kinematics {
                speed_mm_s: 8500,
                accel_mm_s2: accel,
                brake_mm_s2: brake,
            },
        )
        .unwrap();
        for destination in [[500.03, 500.04], [2380.5, 3200.25], [5500., 5500.]] {
            actor.follow_from_rest(destination, 10000).unwrap();
            for _ in 0..1200 {
                actor.step(Drive::Continue).unwrap();
                if actor.progress() == Progress::Arrived {
                    break;
                }
            }
            assert_eq!(
                actor.progress(),
                Progress::Arrived,
                "{accel}/{brake} {destination:?} {:?} {:?}",
                actor.position(),
                actor.velocity()
            );
            assert_eq!(actor.velocity(), [0., 0.]);
            assert!(
                (actor.position()[0] - destination[0]).hypot(actor.position()[1] - destination[1])
                    < 1e-7
            );
        }
    }
}
