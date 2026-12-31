//! 真实地块、跨界保留以及可见区和可交互区的隔离。
use super::super::{budget::Tier, data::fixture};
use super::*;

#[test]
fn disconnected_channels_keep_synchronous_world_complete() {
    let mut game = Sim::new(fixture(), Default::default()).unwrap();
    let mut map = Landscape::streaming(&game.spec, std::path::Path::new(""));
    map.prepare(&game);
    map.stream.as_mut().unwrap().disconnect_for_test();
    assert!(!map.stream.as_ref().unwrap().congested());
    // 旧异步线程随发送端退出，后续缺页只能同步补齐，仍不能提交半张地图。
    for at in [[16., 16.], [31., 17.], [-100., 100.]] {
        game.state.pos = at;
        map.prepare(&game);
        let (a, b) = sim::chunk(at);
        let expected = (a - 2..=a + 2)
            .flat_map(|x| (b - 2..=b + 2).map(move |z| (x, z)))
            .filter(|&k| stream::inside(&game.spec, k))
            .count();
        assert_eq!(map.tiles.len(), expected);
        assert!(
            map.tiles
                .keys()
                .all(|&k| map.ground(&game.spec, k).h.is_finite())
        );
    }
}

#[test]
fn immediate_diagonal_return_recovers_the_same_grid_and_decoration() {
    for view in [View::Flat, View::Iso, View::Third] {
        let mut spec = fixture();
        spec.view = view;
        let mut game = Sim::new(spec, Default::default()).unwrap();
        // 不启用临时磁盘缓存，确保只验证内存折返与异步预取的协作。
        let mut map = Landscape::streaming(&game.spec, std::path::Path::new(""));
        map.prepare(&game);
        let before = Arc::clone(&map.tiles[&(-2, 0)].grid);
        let detail = map.tiles[&(-1, 0)].near.as_ref().map(|objects| {
            let Shape::Shared { mesh, .. } = &objects[0].shape else {
                panic!()
            };
            Arc::clone(mesh)
        });
        // 连续两帧过角、折返，不能依赖工作线程已经完成回访文件读写。
        game.state.pos = [16., 16.];
        map.prepare(&game);
        let cache = &map.stream.as_ref().unwrap().revisit;
        assert_eq!(cache.bases.len(), 9);
        assert_eq!(cache.details.len(), if view == View::Flat { 0 } else { 5 });
        assert!(!map.tiles.contains_key(&(-2, 0)));
        assert!(!map.tiles.contains_key(&(-2, -2)));
        game.state.pos = [15.9, 15.9];
        map.prepare(&game);
        assert!(Arc::ptr_eq(&before, &map.tiles[&(-2, 0)].grid));
        if let Some(layer) = detail {
            let Shape::Shared { mesh, .. } = &map.tiles[&(-1, 0)].near.as_ref().unwrap()[0].shape
            else {
                panic!()
            };
            assert!(Arc::ptr_eq(&layer, mesh));
        }
        assert_eq!(map.tiles.len(), 25);
        map.set_suspended(true);
        let cache = &map.stream.as_ref().unwrap().revisit;
        assert!(cache.bases.is_empty() && cache.details.is_empty());
    }
}

#[test]
fn the_next_forecast_reserves_real_slots_and_jump_drops_old_ring() {
    let mut game = Sim::new(fixture(), Default::default()).unwrap();
    let mut map = Landscape::streaming(&game.spec, std::path::Path::new(""));
    map.prepare(&game);
    for (at, base, near) in [
        ([16., 16.], 9, 5),
        ([31., 17.], 6, 4),
        ([31.5, 31.5], 0, 0),
        ([-100., 100.], 0, 0),
    ] {
        game.state.pos = at;
        map.prepare(&game);
        let cache = &map.stream.as_ref().unwrap().revisit;
        assert_eq!((cache.bases.len(), cache.details.len()), (base, near));
        assert!(map.tiles.len() <= 25);
    }
}

#[test]
fn quality_drop_reduces_real_distant_faces_without_replacing_gameplay_grids() {
    let mut spec = fixture();
    spec.radius = 512;
    let game = Sim::new(spec, Default::default()).unwrap();
    let mut map = Landscape::default();
    map.prepare(&game);
    let active = Arc::clone(&map.tiles[&(0, 0)].grid);
    // 从场景的远景槽位统计真实三角形，不能把近处植被降档误算成远景节省。
    let faces = |land: &Landscape| {
        land.scene
            .objects
            .iter()
            .filter(|o| {
                o.kind == "soil"
                    && o.shape.mesh().is_some_and(|m| {
                        m.positions
                            .iter()
                            .any(|p| p[0] < -32. || p[2] < -32. || p[0] > 48. || p[2] > 48.)
                    })
            })
            .map(|o| o.shape.mesh().unwrap().indices.len() / 3)
            .sum::<usize>()
    };
    assert_eq!(faces(&map), 1048);
    for n in 0..54 {
        map.begin_frame(0.038, true, game.state.pos, n as f32 * 0.01);
        map.prepare(&game);
    }
    assert_eq!(map.tier(), Tier::Lean);
    // 96 个粗方格各两面，20 条贴近场的边各增加 15 面。
    assert_eq!(faces(&map), 492);
    assert!(Arc::ptr_eq(&active, &map.tiles[&(0, 0)].grid));
    assert_eq!(map.tiles.len(), 25);
}

#[test]
fn distant_surface_is_clipped_stitched_and_never_takes_ground_input() {
    for view in [View::Iso, View::Third] {
        let mut w = fixture();
        w.view = view;
        let g = Sim::new(w, Default::default()).unwrap();
        let mut map = Landscape::default();
        map.prepare(&g);
        let ray = Ray::between([55., 12., 1.], [55., -1., 1.]).unwrap();
        assert_eq!(map.hit_ground(&ray), None);
        let parts = map.horizon.parts(&g.spec, (0, 0), Tier::Full);
        assert_eq!(parts.len(), 4);
        assert!(parts.iter().all(|p| !p.pickable && p.kind == "soil"));
        let Shape::Shared { mesh, .. } = &parts[0].shape else {
            panic!()
        };
        let mesh = Arc::clone(mesh);
        assert!(
            map.scene
                .objects
                .iter()
                .any(|o| matches!(&o.shape,Shape::Shared{mesh:m,..} if Arc::ptr_eq(m,&mesh)))
        );
        let again = map.horizon.parts(&g.spec, (0, 0), Tier::Full);
        assert!(matches!(&again[0].shape,Shape::Shared{mesh:m,..} if Arc::ptr_eq(m,&mesh)));
        // 只查远景网格，活动区自身的逐米顶点不能替远景遮掩缺口。
        let far = again.to_vec();
        for i in -32..=48 {
            for (x, z) in [(i, -32), (i, 48), (-32, i), (48, i)] {
                let ground = map.ground(&g.spec, (x, z));
                assert!(far.iter().any(|o| {
                    o.kind == "soil"
                        && o.shape.mesh().is_some_and(|m| {
                            m.positions.iter().zip(&m.normals).any(|(&v, &n)| {
                                v == [x as f32, ground.h, z as f32] && n == ground.normal
                            })
                        })
                }));
            }
        }
    }
}
