//! 首档二维静态几何与路线的边界回归，尺寸单位均为毫米。
use super::*;

const START: Point = [2500.0, 3500.0];
const END: Point = [9500.0, 3500.0];
const BUDGET: usize = 100_000;

fn doorway(wide: bool) -> Space {
    // A 门宽 800，B 门宽 1200；两版其余地图、角色和端点相同。
    let (first_height, second_start) = if wide { (2900, 4100) } else { (3100, 3900) };
    let shapes = [
        Shape::Box {
            center: [6000, first_height / 2],
            size: [200, first_height as u32],
            yaw_mdeg: 0,
        },
        Shape::Box {
            center: [6000, (second_start + 8000) / 2],
            size: [200, (8000 - second_start) as u32],
            yaw_mdeg: 0,
        },
    ];
    Space::new(12, 10, &[true; 120], &shapes).unwrap()
}

fn check_route(space: &Space, from: Point, to: Point, radius: u32, diagonal: bool) -> Route {
    let result = space.plan(from, to, radius, diagonal, BUDGET).unwrap();
    assert_eq!(result.points.first(), Some(&from));
    assert_eq!(result.points.last(), Some(&to));
    assert!(result.points.len() >= 2);
    assert!(result.visited <= BUDGET);
    for &p in &result.points {
        assert!(space.fit(p, radius), "路点不可站立：{p:?}");
    }
    for segment in result.points.windows(2) {
        assert!(
            space.clear(segment[0], segment[1], radius),
            "路径穿过障碍：{segment:?}"
        );
    }
    result
}

#[test]
fn doorway_versions_respect_body_radius() {
    let narrow = doorway(false);
    let wide = doorway(true);
    for space in [&narrow, &wide] {
        assert!(space.fit(START, 300));
        assert!(space.fit(END, 500));
    }
    assert!(narrow.clear(START, END, 300));
    assert!(!narrow.clear(START, END, 500));
    assert!(wide.clear(START, END, 300));
    assert!(wide.clear(START, END, 500));
    check_route(&narrow, START, END, 300, false);
    let detour = check_route(&narrow, START, END, 500, false);
    assert!(
        detour.points.iter().any(|p| p[1] > 8000.0),
        "大角色应绕过墙尾"
    );
    check_route(&wide, START, END, 500, false);
}

#[test]
fn contact_at_exact_width_is_allowed_but_one_mm_too_large_is_not() {
    let narrow = doorway(false);
    // 零间隙平行通过；直径增加 2 mm 后与墙体内部相交。
    assert!(narrow.fit([6000.0, 3500.0], 400));
    assert!(narrow.clear(START, END, 400));
    assert!(!narrow.fit([6000.0, 3500.0], 401));
    assert!(!narrow.clear(START, END, 401));
}

#[test]
fn off_center_start_is_preserved_and_each_segment_has_clearance() {
    let space = doorway(false);
    let actual = [2375.0, 3610.0];
    assert!(space.fit(actual, 300));
    check_route(&space, actual, END, 300, true);
    // 起点和终点相同仍须保留真实输入，不能挪到格心。
    let at = [2312.0, 3417.0];
    let same = space.plan(at, at, 300, true, BUDGET).unwrap();
    assert_eq!(same.points.first(), Some(&at));
    assert_eq!(same.points.last(), Some(&at));
}

#[test]
fn thin_wall_blocks_edge_even_if_both_cell_centers_fit() {
    let wall = [Shape::Box {
        center: [2000, 1500],
        size: [50, 3000],
        yaw_mdeg: 0,
    }];
    let space = Space::new(4, 3, &[true; 12], &wall).unwrap();
    let left = [1500.0, 1500.0];
    let right = [2500.0, 1500.0];
    assert!(space.fit(left, 100));
    assert!(space.fit(right, 100));
    assert!(!space.clear(left, right, 100));
    // 墙从边界到边界：不得返回只覆盖一部分的路线。
    assert!(space.plan(left, right, 100, false, BUDGET).is_err());
}

#[test]
fn circular_obstacle_and_equal_tangency() {
    let shape = [Shape::Circle {
        center: [2500, 1500],
        radius: 400,
    }];
    let space = Space::new(5, 4, &[true; 20], &shape).unwrap();
    let from = [1500.0, 1500.0];
    let to = [3500.0, 1500.0];
    assert!(space.fit(from, 300));
    assert!(space.fit(to, 300));
    assert!(!space.clear(from, to, 300));
    assert!(space.fit([2500.0, 2200.0], 300));
    assert!(!space.fit([2500.0, 2199.0], 300));
    check_route(&space, from, to, 300, false);
}

#[test]
fn irregular_walkable_edge_and_rectangular_world_bounds() {
    let mut cells = [true; 20];
    // 非矩形可走区域：挖去右上角一格，按真实格边界核角色半径。
    cells[8] = false;
    let space = Space::new(5, 4, &cells, &[]).unwrap();
    assert!(space.fit([300.0, 500.0], 300));
    assert!(!space.fit([299.0, 500.0], 300));
    assert!(space.fit([2700.0, 1500.0], 300));
    assert!(!space.fit([2701.0, 1500.0], 300));
    assert!(space.fit([4500.0, 3500.0], 300));
    assert!(!space.fit([4500.0, 3701.0], 300));
    assert!(!space.fit([3500.0, 1500.0], 300));
}

#[test]
fn budget_limit_and_invalid_or_unreachable_targets_never_return_partial_route() {
    let narrow = doorway(false);
    assert!(matches!(
        narrow.plan(START, END, 500, false, 1),
        Err(Error::Limited)
    ));
    assert!(matches!(
        narrow.plan(START, [-1.0, 3500.0], 300, false, BUDGET),
        Err(Error::InvalidTarget)
    ));
    assert!(matches!(
        narrow.plan([f64::NAN, 1.0], END, 300, false, BUDGET),
        Err(Error::InvalidInput)
    ));
    let wall = [Shape::Box {
        center: [2000, 1500],
        size: [100, 3000],
        yaw_mdeg: 0,
    }];
    let blocked = Space::new(4, 3, &[true; 12], &wall).unwrap();
    assert!(
        blocked
            .plan([500.0, 1500.0], [3500.0, 1500.0], 200, true, BUDGET)
            .is_err()
    );
}

// 按 3000 mm/s、60 Hz 的单步上限走完整条路线。规划不改变角色位置。
#[test]
fn doorway_replay_matches_the_actual_body_and_edited_geometry() {
    for wide in [false, true] {
        let map = doorway(wide);
        for r in [300, 500] {
            let straight = wide || r == 300;
            let direct = map.sweep(START, END, r).unwrap();
            assert_eq!(direct.first.is_none(), straight);
            assert_eq!(direct.end == END, straight);
            let route = check_route(&map, START, END, r, false);
            assert_eq!(route.cost == 70, straight);
            assert_eq!(
                map.plan(START, END, r, false, BUDGET),
                Ok(Route {
                    points: route.points.clone(),
                    visited: route.visited,
                    cost: route.cost
                })
            );
            let mut at = START;
            for point in route.points.into_iter().skip(1) {
                let from = at;
                let delta = diff(point, from);
                let ticks = (delta[0].hypot(delta[1]) / 50.).ceil() as usize;
                for i in 1..=ticks {
                    let target = offset(from, delta, i as f64 / ticks as f64);
                    let step = map.sweep(at, target, r).unwrap();
                    assert!(!step.exhausted && map.fit(step.end, r));
                    assert_eq!(step.end, target);
                    at = step.end;
                }
            }
            assert_eq!(at, END);
        }
    }
}

#[test]
fn rotation_and_large_objects_are_indexed_by_extent() {
    let map = Space::new(
        24,
        24,
        &[true; 576],
        &[Shape::Box {
            center: [12000, 12000],
            size: [16000, 100],
            yaw_mdeg: 45000,
        }],
    )
    .unwrap();
    // 长条两端分别落在远离中心的不同空间桶。
    for at in [[7000., 17000.], [17000., 7000.]] {
        assert!(!map.fit(at, 100));
    }
    assert!(map.fit([17000., 17000.], 100));
    let run = map.sweep([2000., 17000.], [18000., 17000.], 100).unwrap();
    let hit = run.first.unwrap();
    assert_eq!(hit.blocker, Blocker::Shape(0));
    assert!((hit.normal[0] + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-10);
    assert!(map.fit(run.end, 100) && run.end[1] < 17000.);
    assert!(!map.clear([2000., 17000.], [18000., 17000.], 100));
}

#[test]
fn first_contact_stops_high_speed_motion_and_allows_tangent_departure() {
    let map = Space::new(
        12,
        6,
        &[true; 72],
        &[
            Shape::Box {
                center: [9000, 3000],
                size: [2, 6000],
                yaw_mdeg: 0,
            },
            Shape::Circle {
                center: [5000, 3000],
                radius: 500,
            },
        ],
    )
    .unwrap();
    let hit = map.sweep([1000., 3000.], [11000., 3000.], 500).unwrap();
    let contact = hit.first.unwrap();
    assert_eq!(contact.blocker, Blocker::Shape(1));
    assert!((contact.time - 0.3).abs() < 1e-10);
    assert!((hit.end[0] - 3999.9).abs() < 1e-7);
    assert!(map.clear([4000., 3000.], [4000., 1000.], 500));
    assert!(!map.clear([4000., 3000.], [4000.01, 3000.], 500));
    let wall = map.sweep([6000., 3000.], [11000., 3000.], 500).unwrap();
    assert_eq!(wall.first.unwrap().blocker, Blocker::Shape(0));
    assert!((wall.end[0] - 8498.9).abs() < 1e-7);
    assert!(matches!(
        map.sweep([5000., 3000.], [1., 1.], 500),
        Err(Error::InvalidInput)
    ));
}

#[test]
fn invalid_geometry_cannot_enter_the_index() {
    for bad in [
        Shape::Box {
            center: [1500, 1500],
            size: [1, 0],
            yaw_mdeg: 0,
        },
        Shape::Box {
            center: [100, 100],
            size: [200, 200],
            yaw_mdeg: 45000,
        },
        Shape::Circle {
            center: [1, 500],
            radius: 2,
        },
    ] {
        assert!(matches!(
            Space::new(3, 3, &[true; 9], &[bad]),
            Err(Error::InvalidInput)
        ));
    }
    assert!(Space::new(129, 2, &[true; 258], &[]).is_err());
    assert!(Space::new(3, 2, &[true; 5], &[]).is_err());
}

#[test]
fn diagonal_approach_cannot_bypass_two_blocked_side_cells() {
    let map = Space::new(
        2,
        2,
        &[true; 4],
        &[
            Shape::Circle {
                center: [500, 1500],
                radius: 60,
            },
            Shape::Circle {
                center: [1500, 500],
                radius: 60,
            },
        ],
    )
    .unwrap();
    // 前后两点物理上可直连，八向地图仍明确禁止穿封闭斜角，非格心接入也须服从。
    for p in [[500., 500.], [501., 501.]] {
        assert!(map.clear(p, [1500., 1500.], 100));
        assert_eq!(
            map.plan(p, [1500., 1500.], 100, true, BUDGET),
            Err(Error::Limited)
        );
    }
}
