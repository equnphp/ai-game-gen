//! 探索世界长途规划的路线净空回归；与单步碰撞用例分开。
use super::{
    contact,
    data::{self, View},
    sim::{self, Cell, Point, Sim, State},
};
use std::collections::BTreeSet;

fn game(radius: u16, position: Point, view: View) -> Sim {
    let mut spec = data::fixture();
    spec.radius = radius;
    spec.goal = 128;
    spec.view = view;
    Sim::new(
        spec,
        State {
            pos: position,
            ..State::default()
        },
    )
    .unwrap()
}

// 从实际脚点开始核查，包括接入第一格的线段，不只检查目的格。
fn check_route(game: &Sim, target: Cell) {
    assert_eq!(game.route.back(), Some(&target));
    let mut prior = game.state.pos;
    assert!(!contact::blocked(&game.spec, prior));
    let interior = i32::from(game.spec.radius) - 1;
    for &cell in &game.route {
        assert!(
            cell.0.abs() <= interior && cell.1.abs() <= interior,
            "越出内圈: {cell:?}"
        );
        let next = sim::point(cell);
        assert!(!contact::blocked(&game.spec, next), "落点被阻挡: {cell:?}");
        assert!(
            contact::clear(&game.spec, prior, next),
            "线段不净空: {prior:?} -> {next:?}"
        );
        prior = next;
    }
}

fn run_to_end(game: &mut Sim, target: Cell) {
    // 大地图斜穿及避障需要多帧；上限只用来暴露卡住或旧路误消费。
    for _ in 0..45_000 {
        if game.route.is_empty() {
            break;
        }
        let before = game.state.pos;
        game.step([0., 0.]);
        let after = game.state.pos;
        assert!(
            !contact::blocked(&game.spec, after),
            "移动落入障碍: {after:?}"
        );
        assert!(sim::distance(before, after) <= 5.2 * sim::STEP + 0.001);
    }
    assert!(game.route.is_empty(), "长途自动路径未结束");
    assert!(
        sim::distance(game.state.pos, sim::point(target)) < 0.001,
        "路径提前结束: {:?} -> {target:?}",
        game.state.pos
    );
}

#[test]
fn maximum_radius_opposite_corners_have_clear_cross_chunk_routes() {
    // 两条对角线分别覆盖正负坐标组合；端点在世界边缘的内圈。
    for (start, target) in [([-511., -511.], (511, 511)), ([-511., 511.], (511, -511))] {
        let mut game = game(512, start, View::Third);
        assert!(game.plan(target), "无法规划 {start:?} -> {target:?}");
        assert!(game.route.len() >= 1022);
        check_route(&game, target);
        assert_ne!(sim::chunk(start), sim::chunk(sim::point(target)));
        run_to_end(&mut game, target);
    }
}

#[test]
fn manual_override_cancels_long_route_then_new_target_is_clear() {
    let mut game = game(512, [-511., -511.], View::Third);
    let old_target = (511, 511);
    assert!(game.plan(old_target));
    check_route(&game, old_target);
    for _ in 0..37 {
        game.step([0., 0.]);
    }
    assert!(!game.route.is_empty());
    let before = game.state.pos;
    game.step([0., -1.]);
    assert!(game.route.is_empty(), "手动输入应立即取消旧路线");
    assert!(!contact::blocked(&game.spec, game.state.pos));
    assert!(sim::distance(before, game.state.pos) <= 5.2 * sim::STEP + 0.001);
    let target = (-503, -501);
    assert!(game.plan(target), "手动中断后的新目标应可规划");
    check_route(&game, target);
    run_to_end(&mut game, target);
}

#[test]
fn smallest_even_and_odd_worlds_keep_all_goals_inside_and_plannable() {
    for radius in [16, 17] {
        let mut game = game(radius, [0., 0.], View::Iso);
        let goals = game.goals.clone();
        assert_eq!(goals.len(), 128);
        assert_eq!(goals.iter().copied().collect::<BTreeSet<_>>().len(), 128);
        for goal in goals {
            assert!(
                goal.0.abs() < i32::from(radius) && goal.1.abs() < i32::from(radius),
                "目标落在边界: radius={radius}, goal={goal:?}"
            );
            assert!(
                game.plan(goal),
                "目标不可规划: radius={radius}, goal={goal:?}"
            );
            check_route(&game, goal);
        }
    }
}

#[test]
fn ex2_04_extreme_parameters_edges_targets_and_pickup() {
    for (radius, outer) in [(16_u16, 15_i32), (17, 15), (511, 509), (512, 511)] {
        for seed in [0_u32, u32::MAX] {
            for goal_count in [1_u8, 128] {
                let mut spec = data::fixture();
                spec.radius = radius;
                spec.seed = seed;
                spec.goal = goal_count;
                let mut game = Sim::new(spec.clone(), State::default()).unwrap();
                let goals = game.goals.clone();
                assert_eq!(goals.len(), usize::from(goal_count));
                assert_eq!(
                    goals.iter().copied().collect::<BTreeSet<_>>().len(),
                    goals.len()
                );
                assert!(
                    goals
                        .iter()
                        .all(|&(x, z)| x.abs() <= outer && z.abs() <= outer),
                    "目标越出许可环: R={radius}, seed={seed}, goal={goal_count}"
                );
                let far = *goals
                    .iter()
                    .max_by_key(|&&(x, z)| x.abs().max(z.abs()))
                    .unwrap();
                // 一个目标时只要求合法；128 个目标应确实覆盖最外许可环。
                if goal_count == 128 {
                    assert_eq!(far.0.abs().max(far.1.abs()), outer);
                }
                assert!(
                    game.plan(far),
                    "远点不可规划: R={radius}, seed={seed}, goal={goal_count}"
                );
                check_route(&game, far);

                // 从墙内安全点分别朝四边和四角施加输入，不重复整条远路的实走。
                let edge = f32::from(radius) - contact::RADIUS;
                for (position, direction) in [
                    ([-edge + 0.01, 1.], [-1., 0.]),
                    ([edge - 0.01, 1.], [1., 0.]),
                    ([1., -edge + 0.01], [0., -1.]),
                    ([1., edge - 0.01], [0., 1.]),
                    ([-edge + 0.01, -edge + 0.01], [-1., -1.]),
                    ([-edge + 0.01, edge - 0.01], [-1., 1.]),
                    ([edge - 0.01, -edge + 0.01], [1., -1.]),
                    ([edge - 0.01, edge - 0.01], [1., 1.]),
                ] {
                    let mut wall = Sim::new(
                        spec.clone(),
                        State {
                            pos: position,
                            ..State::default()
                        },
                    )
                    .unwrap();
                    for _ in 0..3 {
                        wall.step(direction);
                        assert!(
                            wall.state.pos.iter().all(|x| x.abs() <= edge + 0.0001),
                            "越过墙内面: R={radius}, position={position:?}"
                        );
                        assert!(!contact::blocked(&spec, wall.state.pos));
                    }
                }

                // 目标坐标是奇数格，沿同一行从阈值外进入，确认一次拾取及重入不重发。
                let toward = if far.0 < 0 { -1. } else { 1. };
                let start = [far.0 as f32 - toward * 0.90, far.1 as f32];
                let mut pickup = Sim::new(
                    spec.clone(),
                    State {
                        pos: start,
                        ..State::default()
                    },
                )
                .unwrap();
                assert!(sim::distance(start, sim::point(far)) > 0.84);
                assert!(!pickup.step([0., 0.]));
                assert!(pickup.state.collected.is_empty());
                assert!(pickup.step([toward, 0.]));
                assert!(sim::distance(pickup.state.pos, sim::point(far)) <= 0.84);
                assert_eq!(pickup.state.collected.len(), 1);
                assert!(!pickup.step([0., 0.]));
                if goal_count > 1 {
                    for _ in 0..3 {
                        assert!(!pickup.step([-toward, 0.]));
                    }
                    for _ in 0..3 {
                        assert!(!pickup.step([toward, 0.]));
                    }
                    assert_eq!(pickup.state.collected.len(), 1);
                }
            }
        }
    }
}
