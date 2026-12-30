//! 受控帧间隔驱动真实 Landscape，断言只变表现成本。这里不把输入的间隔当成设备性能结果。
use super::super::{
    budget::{Budget, Tier},
    data::fixture,
};
use super::*;

fn frames(b: &mut Budget, count: usize, dt: f64, backlog: bool) {
    for i in 0..count {
        b.update(
            dt,
            true,
            [0., 0.],
            if i % 2 == 0 { 0.2 } else { 0.1 },
            backlog,
        );
    }
}

#[test]
fn slow_fast_debounce_and_queue_pressure_have_separate_thresholds() {
    let mut b = Budget::default();
    b.update(0.016, true, [0.; 2], 0., false);
    frames(&mut b, 11, 0.04, false);
    assert_eq!(b.tier, Tier::Full);
    b.update(0.04, true, [0.; 2], 0.1, false);
    assert_eq!(b.tier, Tier::Balanced);
    frames(&mut b, 130, 0.025, false);
    assert_eq!(b.tier, Tier::Balanced);
    frames(&mut b, 88, 0.016, false);
    assert_eq!(b.tier, Tier::Balanced);
    frames(&mut b, 2, 0.016, false);
    assert_eq!(b.tier, Tier::Full);
    frames(&mut b, 96, 0.016, true);
    assert_eq!(b.tier, Tier::Lean);
    frames(&mut b, 250, 0.016, false);
    assert_eq!(b.tier, Tier::Full);
}

#[test]
fn idle_pause_resize_and_background_spike_do_not_change_tier() {
    let mut b = Budget::default();
    for _ in 0..500 {
        b.update(0.07, true, [2., 4.], 0., true);
    }
    assert_eq!(b.tier, Tier::Full);
    for _ in 0..6 {
        frames(&mut b, 10, 0.04, false);
        b.update(1.3, true, [1.; 2], 0., true);
        frames(&mut b, 10, 0.04, true);
        b.update(0.05, false, [1.; 2], 0., true);
    }
    assert_eq!(b.tier, Tier::Full);
    frames(&mut b, 60, 0.04, false);
    assert_eq!(b.tier, Tier::Lean);
    for _ in 0..400 {
        b.update(0.016, true, [1.; 2], 0., false);
    }
    assert_eq!(b.tier, Tier::Lean);
    for _ in 0..4 {
        frames(&mut b, 80, 0.016, false);
        for _ in 0..12 {
            b.update(0.016, true, [1.; 2], 0., false);
        }
    }
    assert_eq!(b.tier, Tier::Lean);
}

fn decorated(map: &Landscape) -> usize {
    map.tiles.values().filter(|p| p.near.is_some()).count()
}

#[test]
fn prime_and_repeated_prepare_share_bounded_work_then_switch_geometry_once() {
    let g = Sim::new(fixture(), Default::default()).unwrap();
    let mut map = Landscape {
        source: Some(g.spec.clone()),
        ..Default::default()
    };
    let ray = Ray::between([1., 12., 1.], [1., -1., 1.]).unwrap();
    for n in 1..=9 {
        map.prime(&g);
        assert_eq!(map.tiles.len(), (n * 3).min(25));
        assert_eq!(map.hit_ground(&ray), None);
    }
    let grid = Arc::clone(&map.tiles[&(0, 0)].grid);
    map.begin_frame(0.016, true, g.state.pos, 0.);
    map.prepare(&g);
    assert_eq!(map.loaded, 25);
    assert_eq!(decorated(&map), 2);
    assert!(Arc::ptr_eq(&grid, &map.tiles[&(0, 0)].grid));
    let key = map.key;
    for _ in 0..6 {
        map.pose(&g);
    }
    assert_eq!(decorated(&map), 2);
    assert_eq!(map.hit_ground(&ray), Some([1., 1.]));
    map.set_suspended(true);
    map.begin_frame(0.05, true, g.state.pos, 0.);
    map.prepare(&g);
    assert_eq!(decorated(&map), 2);
    map.set_suspended(false);
    for n in [4, 6, 8, 9] {
        map.begin_frame(0.016, true, g.state.pos, 0.);
        map.pose(&g);
        assert_eq!(decorated(&map), n);
        assert_eq!(map.key == key, n < 9);
    }
    // 后台预取不可用时，跨区先补足地表，下一帧再继续构造近景。
    let mut next = g;
    next.state.pos = [17., 1.];
    map.begin_frame(0.016, true, next.state.pos, 0.);
    map.pose(&next);
    assert_eq!(map.loaded, 30);
    assert_eq!(map.tiles.len(), 25);
    assert_eq!(decorated(&map), 6);
    map.begin_frame(0.016, true, next.state.pos, 0.);
    map.pose(&next);
    assert_eq!(decorated(&map), 8);
}

#[test]
fn all_three_views_keep_state_routes_footprints_and_exact_terrain_across_tiers() {
    for view in [View::Flat, View::Iso, View::Third] {
        let mut spec = fixture();
        spec.view = view;
        let mut g = Sim::new(spec, Default::default()).unwrap();
        assert!(g.plan((25, 25)));
        let state = g.state.clone();
        let path = g.route.clone();
        let mut map = Landscape::default();
        map.prepare(&g);
        let grid = Arc::clone(&map.tiles[&(-1, 0)].grid);
        let shot = Ray::between([-0.125, 12., 2.], [-0.125, -1., 2.]).unwrap();
        let hit = map.hit_ground(&shot);
        let ring = map.ground(&g.spec, (-16, 1));
        let count = map.scene.objects.len();
        for (dt, n, tier, near, radius) in [
            (0.036, 55, Tier::Lean, 1, 4),
            (0.016, 260, Tier::Full, 9, 12),
        ] {
            for i in 0..n {
                map.begin_frame(dt, true, g.state.pos, i as f32 * 0.01);
                map.prepare(&g);
            }
            assert_eq!(map.tier(), tier);
            assert_eq!(map.tier().flat_radius(), radius);
            if view == View::Flat {
                assert_eq!(decorated(&map), 0);
            } else {
                assert_eq!(decorated(&map), near);
                assert_eq!(map.scene.objects.len() < count, tier == Tier::Lean);
            }
            assert_eq!(g.state, state);
            assert_eq!(g.route, path);
            assert_eq!(map.loaded, 25);
            assert_eq!(map.hit_ground(&shot), hit);
            assert_eq!(map.ground(&g.spec, (-16, 1)), ring);
            assert!(Arc::ptr_eq(&grid, &map.tiles[&(-1, 0)].grid));
        }
    }
}

#[test]
fn offscreen_target_uses_device_budget_and_preserves_aspect() {
    for (tier, target) in [
        (Tier::Full, [1000, 500]),
        (Tier::Balanced, [850, 425]),
        (Tier::Lean, [700, 350]),
    ] {
        assert_eq!(tier.target([4000, 2000], 1000), target);
        assert_eq!(tier.target([0, 0], 0), [1, 1]);
    }
}
