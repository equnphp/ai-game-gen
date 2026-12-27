use super::gate_tests::{body, load, named_id, sample};
use super::{NavStatus, NavigationOptions};
use crate::motion::{Drive, TravelCost};

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_ab_economic_route_detours_and_arrives_without_completing_game() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    for source in samples {
        let doc = body(source);
        let actor = named_id(doc, "actors", "小角色");
        let map = load(source).unwrap();
        // 目标位于终点传感器之前，避免将到达命令误当成游戏完成。
        let goal = [8500., 3500.];
        let mut direct = map.start(&actor).unwrap();
        let old = direct.token();
        let intent = direct
            .move_to(old, goal, NavigationOptions::default())
            .unwrap();
        assert_eq!(direct.navigation().intent_id, intent);
        assert_eq!(
            direct.step(old, Drive::Continue).map(|_| ()),
            Err("MOVE_INPUT_STALE")
        );
        let mut direct_deviation = 0_f64;
        let mut direct_cost = None;
        for _ in 0..1200 {
            let frame = direct.step(direct.token(), Drive::Continue).unwrap();
            assert!(!frame.completed);
            direct_deviation = direct_deviation.max((frame.position[1] - 3500.).abs());
            direct_cost = direct.navigation().route_cost.or(direct_cost);
            if matches!(direct.navigation().status, NavStatus::Arrived) {
                break;
            }
        }
        assert!(matches!(direct.navigation().status, NavStatus::Arrived));
        assert!((direct.frame().position[0] - goal[0]).abs() < 1e-6);
        assert!(direct_deviation < 1e-6, "默认最短路线应沿中线直行");
        assert_eq!(direct_cost, Some(60));

        // 只提高出生点前方的两格费用；墙面及门宽仍来自真实版本。
        let mut cells = vec![1_u16; 12 * 10];
        cells[3 * 12 + 3] = 1000;
        cells[3 * 12 + 4] = 1000;
        let mut economic = map.start(&actor).unwrap();
        let generation = economic.frame().generation;
        let revision = economic.navigation().cost_revision;
        economic
            .set_costs(
                economic.token(),
                TravelCost::economic(12, 10, &cells).unwrap(),
            )
            .unwrap();
        assert!(economic.navigation().cost_revision > revision);
        assert_eq!(
            economic.frame().generation,
            generation,
            "费用换代不改变几何代次"
        );
        let intent = economic
            .move_to(economic.token(), goal, NavigationOptions::default())
            .unwrap();
        assert_eq!(economic.navigation().intent_id, intent);
        let mut deviation = 0_f64;
        let mut route_cost = None;
        for _ in 0..1200 {
            let frame = economic.step(economic.token(), Drive::Continue).unwrap();
            assert!(!frame.completed);
            deviation = deviation.max((frame.position[1] - 3500.).abs());
            route_cost = economic.navigation().route_cost.or(route_cost);
            if matches!(economic.navigation().status, NavStatus::Arrived) {
                break;
            }
        }
        assert!(matches!(economic.navigation().status, NavStatus::Arrived));
        assert!((economic.frame().position[0] - goal[0]).abs() < 1e-6);
        assert!((economic.frame().position[1] - goal[1]).abs() < 1e-6);
        assert!(deviation > 400., "实际足点必须绕开高费用格");
        assert_eq!(route_cost, Some(80));
        // 在相同的费用表下，直走需要经过两个倍率为 1000 的格子，其余四格为 1。
        let straight = 2 * 10 * 1000 + 4 * 10;
        assert!(route_cost.unwrap() < straight);
        println!(
            "GG_ROUTE_TERRAIN=shortest:{} straight_weighted:{straight} detour_weighted:{} offset_mm:{} tick:{}",
            direct_cost.unwrap(),
            route_cost.unwrap(),
            deviation,
            economic.frame().tick
        );
    }
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_ab_cost_dimension_rejection_and_bounded_search() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let samples = samples.as_array().unwrap();
    assert_eq!(samples.len(), 2);
    for source in samples {
        let actor = named_id(body(source), "actors", "小角色");
        let map = load(source).unwrap();
        let mut game = map.start(&actor).unwrap();
        let token = game.token();
        let revision = game.navigation().cost_revision;
        let generation = game.frame().generation;
        let invalid = TravelCost::economic(2, 3, &[1; 6]).unwrap();
        assert!(game.set_costs(token, invalid).is_err());
        assert_eq!(game.token(), token, "错误尺寸不能消耗控制令牌");
        assert_eq!(game.navigation().cost_revision, revision);
        assert_eq!(game.frame().generation, generation);

        let cost = TravelCost::economic(12, 10, &[1; 120]).unwrap();
        game.set_costs(token, cost).unwrap();
        assert!(game.navigation().cost_revision > revision);
        assert_eq!(game.frame().generation, generation);
        let before = game.frame().position;
        let options = NavigationOptions {
            budget: 1,
            ..NavigationOptions::default()
        };
        let intent = game.move_to(game.token(), [8500., 3500.], options).unwrap();
        assert_eq!(game.navigation().intent_id, intent);
        for _ in 0..60 {
            let frame = game.step(game.token(), Drive::Continue).unwrap();
            assert!(!frame.completed);
            if matches!(game.navigation().status, NavStatus::Limited) {
                break;
            }
        }
        assert!(
            matches!(game.navigation().status, NavStatus::Limited),
            "受限搜索不能报告到达或不可达"
        );
        assert_eq!(game.frame().position, before, "搜索失败不能发布部分路线");
    }
}
#[test]
#[ignore = "需要同次 Core 地图快照"]
fn change_costs_while_running_replaces_only_the_route() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let b = &samples[1];
    let actor = named_id(body(b), "actors", "小角色");
    let mut game = load(b).unwrap().start(&actor).unwrap();
    let intent = game
        .move_to(game.token(), [8500., 3500.], NavigationOptions::default())
        .unwrap();
    for _ in 0..7 {
        game.step(game.token(), Drive::Continue).unwrap();
    }
    assert!(game.frame().velocity[0] > 0.);
    let before = game.frame().clone();
    let old = game.token();
    let mut costs = [1; 120];
    costs[3 * 12 + 4] = 1000;
    game.set_costs(old, TravelCost::economic(12, 10, &costs).unwrap())
        .unwrap();
    assert_eq!(&before, game.frame());
    assert_eq!(game.navigation().route_cost, None);
    assert_eq!(game.navigation().status, NavStatus::Braking);
    assert_eq!(
        game.step(old, Drive::Continue).unwrap_err(),
        "MOVE_INPUT_STALE"
    );
    let mut away = 0f64;
    for _ in 0..600 {
        let f = game.step(game.token(), Drive::Continue).unwrap();
        away = away.max((f.position[1] - 3500.).abs());
        assert_eq!(f.generation, before.generation);
        assert_eq!(game.navigation().intent_id, intent);
        if game.navigation().status == NavStatus::Arrived {
            break;
        }
    }
    assert_eq!(game.navigation().status, NavStatus::Arrived);
    assert!(away >= 999.);
    assert!((game.frame().position[0] - 8500.).abs() < 1e-6);
}
