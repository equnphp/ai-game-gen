//! plan_with_cost 与 TravelCost 的地形代价回归：只覆盖格心四方向与整数总价。
//! 平局场景只断言结构不变量，不断言具体绕行方向。
use super::{Error, Point, Route, Shape, Space, TravelCost};

const BUDGET: usize = 100_000;
const R: u32 = 200;

/// 按行优先生成全 1 地价，再把指定格改成泥地代价；行列序与 Space::new 的可走数组一致。
fn terrain(width: usize, height: usize, mud: &[(usize, usize, u16)]) -> Vec<u16> {
    let mut cells = vec![1u16; width * height];
    for &(col, row, cost) in mud {
        cells[row * width + col] = cost;
    }
    cells
}

/// 结构校验：首尾保留真实输入、每个路点可站立、每段可实走，整数总价交给调用方断言。
fn check(space: &Space, from: Point, to: Point, policy: &TravelCost) -> Route {
    let route = space
        .plan_with_cost(from, to, R, false, BUDGET, policy)
        .unwrap();
    assert_eq!(route.points.first(), Some(&from));
    assert_eq!(route.points.last(), Some(&to));
    for &p in &route.points {
        assert!(space.fit(p, R), "路点不可站立：{p:?}");
    }
    for segment in route.points.windows(2) {
        assert!(
            space.clear(segment[0], segment[1], R),
            "路径穿过障碍：{segment:?}"
        );
    }
    route
}

#[test]
fn economic_detour_avoids_mud_and_moves_away_first() {
    // 横穿三格泥地(每格5)的短路总价 3×50+10=160，全干净绕行只要 6 步×10=60：
    // 宁可第一步先远离目标也要绕开泥地。上下两侧绕行是等价平局，只断言纵向离开目标行。
    let space = Space::new(5, 3, &[true; 15], &[]).unwrap();
    let mud = terrain(5, 3, &[(1, 1, 5), (2, 1, 5), (3, 1, 5)]);
    let policy = TravelCost::economic(5, 3, &mud).unwrap();
    let from = [500.0, 1500.0];
    let to = [4500.0, 1500.0];
    let route = check(&space, from, to, &policy);
    assert_eq!(route.cost, 60);
    assert!(route.cost < 160, "短路穿泥必须更贵");
    let first = route.points[1];
    assert_eq!(first[0], 500.0);
    assert!(first[1] == 500.0 || first[1] == 2500.0);
    // 进泥地每格多付 40，任何 60 总价的最优路线都不得踩进泥地行中段。
    for p in &route.points {
        assert!(
            p[1] != 1500.0 || p[0] < 1000.0 || p[0] > 4000.0,
            "最优路线踩进泥地：{p:?}"
        );
    }
}

#[test]
fn entering_mud_charges_the_target_cell_but_leaving_it_does_not() {
    // 同一条格边正向进泥地(7)收 10×7=70，反向出泥地只收 10：
    // 东西与南北两个轴都验证按目标格计价的反向不对称。
    let space = Space::new(3, 3, &[true; 9], &[]).unwrap();
    let mud = terrain(3, 3, &[(1, 0, 7), (0, 1, 7)]);
    let policy = TravelCost::economic(3, 3, &mud).unwrap();
    let center = [500.0, 500.0];
    for (target, into_mud) in [([1500.0, 500.0], 70u32), ([500.0, 1500.0], 70)] {
        let there = space
            .plan_with_cost(center, target, R, false, BUDGET, &policy)
            .unwrap();
        assert_eq!(there.points, vec![center, target]);
        assert_eq!(there.cost, into_mud);
        let back = space
            .plan_with_cost(target, center, R, false, BUDGET, &policy)
            .unwrap();
        assert_eq!(back.points, vec![target, center]);
        assert_eq!(back.cost, 10);
    }
}

#[test]
fn blocked_wall_forces_the_muddy_gate_and_never_cuts_through() {
    // 第 2 列上下封死，仅剩 (2,1) 泥门(代价 255)：唯一路线总价 10+2550+10+10=2580，
    // 路点逐个可断言（无平局），同时验证高倍率不能绕过通行条件。
    let mut open = [true; 15];
    open[2] = false;
    open[12] = false;
    let space = Space::new(5, 3, &open, &[]).unwrap();
    let mud = terrain(5, 3, &[(2, 1, 255)]);
    let policy = TravelCost::economic(5, 3, &mud).unwrap();
    assert!(!space.fit([2500.0, 500.0], R));
    assert!(!space.fit([2500.0, 2500.0], R));
    let route = check(&space, [500.0, 1500.0], [4500.0, 1500.0], &policy);
    assert_eq!(route.cost, 2580);
    assert_eq!(
        route.points,
        vec![
            [500.0, 1500.0],
            [1500.0, 1500.0],
            [2500.0, 1500.0],
            [3500.0, 1500.0],
            [4500.0, 1500.0],
        ]
    );
}

#[test]
fn shortest_policy_and_all_ones_economy_match_the_old_plan() {
    // 同一地图同一端点：Shortest 与旧 plan 逐字段（含 visited）一致；
    // 全 1 经济图每步同价，也应与旧 plan 完全一致。
    let shapes = [
        Shape::Box {
            center: [6000, 1550],
            size: [200, 3100],
            yaw_mdeg: 0,
        },
        Shape::Box {
            center: [6000, 5950],
            size: [200, 4100],
            yaw_mdeg: 0,
        },
    ];
    let space = Space::new(12, 10, &[true; 120], &shapes).unwrap();
    let start = [2500.0, 3500.0];
    let end = [9500.0, 3500.0];
    for diagonal in [false, true] {
        assert_eq!(
            space.plan_with_cost(start, end, 300, diagonal, BUDGET, &TravelCost::Shortest),
            space.plan(start, end, 300, diagonal, BUDGET)
        );
    }
    let mud_space = Space::new(5, 3, &[true; 15], &[]).unwrap();
    let ones = TravelCost::economic(5, 3, &[1; 15]).unwrap();
    assert_eq!(
        mud_space.plan_with_cost([500.0, 1500.0], [4500.0, 1500.0], R, false, BUDGET, &ones),
        mud_space.plan([500.0, 1500.0], [4500.0, 1500.0], R, false, BUDGET)
    );
}

#[test]
fn insufficient_budget_reports_limited_without_a_partial_route() {
    // 预算 0 或 1 都不足以跨过一格泥地，只能报 Limited，绝不返回残缺路线。
    let space = Space::new(5, 3, &[true; 15], &[]).unwrap();
    let policy = TravelCost::economic(5, 3, &terrain(5, 3, &[(1, 1, 5)])).unwrap();
    let from = [500.0, 1500.0];
    let to = [4500.0, 1500.0];
    for budget in [0usize, 1] {
        assert!(matches!(
            space.plan_with_cost(from, to, R, false, budget, &policy),
            Err(Error::Limited)
        ));
    }
}

#[test]
fn cost_map_dimensions_must_match_the_space_even_at_equal_area() {
    // economic 只校验长度与取值范围；等面积换宽高（3×5 的表套在 5×3 空间）
    // 无法在构造期发现，须由 plan_with_cost 按空间尺寸拒绝为 InvalidInput。
    let space = Space::new(5, 3, &[true; 15], &[]).unwrap();
    let transposed = TravelCost::economic(3, 5, &terrain(5, 3, &[(1, 1, 5)])).unwrap();
    assert!(matches!(
        space.plan_with_cost(
            [500.0, 1500.0],
            [4500.0, 1500.0],
            R,
            false,
            BUDGET,
            &transposed
        ),
        Err(Error::InvalidInput)
    ));
    // 长度不等于宽×高、或出现 0 代价，都应在构造时拒绝。
    assert!(matches!(
        TravelCost::economic(5, 3, &[1; 14]),
        Err(Error::InvalidInput)
    ));
    let mut zero = terrain(5, 3, &[]);
    zero[7] = 0;
    assert!(matches!(
        TravelCost::economic(5, 3, &zero),
        Err(Error::InvalidInput)
    ));
}
