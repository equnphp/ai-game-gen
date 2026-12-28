//! 从真实拾取到效果实例字节的回归，不依赖图形设备。
use super::{Impact, Impacts, Surface};
use crate::viewport::{
    effects::{Batch, STRIDE, Style},
    math::{Mat4, Ray},
    mesh::Mesh,
    pick::{BoundsCache, PickOutcome},
    scene::{DrawObject, Scene, Shape},
};

fn object(id: &str, kind: &str, center: [f32; 3]) -> DrawObject {
    DrawObject {
        id: id.into(),
        name: String::new(),
        kind: kind.into(),
        world: Mat4::translation(center),
        shape: Shape::Solid { mesh: Mesh::box_mesh([2., 2., 1.]) },
        color: [0.4, 0.5, 0.6],
        pickable: true,
    }
}

fn shot(scene: &Scene, cache: &BoundsCache, eye: [f32; 3], tick: u64) -> (String, Impact) {
    let ray = Ray::between(eye, [eye[0], eye[1], -10.]).unwrap();
    let (outcome, contact) = cache.pick_surface(scene, &ray);
    let PickOutcome::Hit(hit) = outcome else { panic!("射线必须命中测试盒体") };
    let impact = Impact::record(scene, contact.expect("命中必须有有效接触面"), hit.world_hit, tick, false)
        .expect("测试材质必须支持反馈");
    (hit.object_id, impact)
}

fn styles(batch: &Batch) -> Vec<u8> {
    assert_eq!(batch.bytes().len() % STRIDE, 0);
    batch.bytes().chunks_exact(STRIDE).map(|row| {
        f32::from_le_bytes(row[12..16].try_into().unwrap()) as u8
    }).collect()
}

fn alpha(batch: &Batch) -> f32 {
    assert!(batch.bytes().len() >= STRIDE);
    f32::from_le_bytes(batch.bytes()[28..32].try_into().unwrap())
}

fn colors(batch: &Batch) -> Vec<[f32; 3]> {
    batch.bytes().chunks_exact(STRIDE).map(|row| {
        [64, 68, 72].map(|offset| f32::from_le_bytes(row[offset..offset + 4].try_into().unwrap()))
    }).collect()
}

fn scene_state(scene: &Scene) -> Vec<(String, String, String, Mat4, Shape, [f32; 3], bool)> {
    scene.objects.iter().map(|o| (
        o.id.clone(), o.name.clone(), o.kind.clone(), o.world, o.shape.clone(), o.color, o.pickable,
    )).collect()
}

#[test]
fn closest_cover_blocks_armor_and_feedback_never_changes_scene_or_pick() {
    let scene = Scene {
        objects: vec![object("cover", "range-wall", [0., 0., 2.]),
                      object("bot", "sentinel", [0., 0., 0.])],
        ..Default::default()
    };
    let cache = BoundsCache::new(&scene);
    let eye = [0., 0., 10.];
    let ray = Ray::between(eye, [0., 0., -10.]).unwrap();
    let before_scene = scene_state(&scene);
    let before_pick = cache.pick_surface(&scene, &ray);
    let (id, hit) = shot(&scene, &cache, eye, 20);
    assert_eq!(id, "cover");
    assert_eq!(hit.slot, 0);
    assert_eq!(hit.surface, Surface::Steel);
    let mut impacts = Impacts::default();
    impacts.push(hit);
    let mut batch = Batch::default();
    impacts.draw(&scene, eye, 20, &mut batch);
    assert!(!batch.bytes().is_empty());
    assert!(styles(&batch).contains(&(Style::Metal as u8)));
    assert_eq!(scene_state(&scene), before_scene);
    assert_eq!(cache.pick_surface(&scene, &ray), before_pick);
    assert_eq!(cache.pick(&scene, &ray), before_pick.0);
}

#[test]
fn static_marks_pause_redraw_backface_fade_and_clear() {
    for (kind, expected_surface, expected_style) in [
        ("range-floor", Surface::Concrete, Style::Concrete),
        ("range-cover", Surface::Steel, Style::Metal),
    ] {
        let scene = Scene { objects: vec![object("surface", kind, [0., 0., 0.])], ..Default::default() };
        let cache = BoundsCache::new(&scene);
        let eye = [0., 0., 10.];
        let (_, hit) = shot(&scene, &cache, eye, 100);
        assert_eq!(hit.surface, expected_surface);
        let mut impacts = Impacts::default();
        impacts.push(hit);
        let mut batch = Batch::default();
        impacts.draw(&scene, eye, 100, &mut batch);
        let frozen = batch.bytes().to_vec();
        assert!(!frozen.is_empty());
        assert!(styles(&batch).contains(&(expected_style as u8)));
        // 暂停期间固定 tick、相机和场景时，重复生成的实例字节完全一致。
        impacts.draw(&scene, eye, 100, &mut batch);
        assert_eq!(batch.bytes(), frozen.as_slice());
        impacts.draw(&scene, [0., 0., -10.], 100, &mut batch);
        assert!(batch.bytes().is_empty(), "背面不可见且必须清掉上一帧");
        impacts.draw(&scene, eye, 116, &mut batch);
        assert_eq!(styles(&batch), vec![expected_style as u8]);
        let early = alpha(&batch);
        impacts.draw(&scene, eye, 339, &mut batch);
        assert_eq!(styles(&batch), vec![expected_style as u8]);
        assert!(alpha(&batch) > 0. && alpha(&batch) < early);
        impacts.draw(&scene, eye, 340, &mut batch);
        assert!(batch.bytes().is_empty(), "静态痕迹到期后输出空帧");

        // 新一局清空记录后复用原批次，不能留下上一局的实例。
        let mut populated = Impacts::default();
        populated.push(Impact { tick: 340, ..hit });
        populated.draw(&scene, eye, 340, &mut batch);
        assert!(!batch.bytes().is_empty());
        Impacts::default().draw(&scene, eye, 340, &mut batch);
        assert!(batch.bytes().is_empty());
    }
}

#[test]
fn armor_sparks_expire_before_static_marks_and_hide_from_back() {
    let scene = Scene { objects: vec![object("bot", "sentinel", [0., 0., 0.])], ..Default::default() };
    let cache = BoundsCache::new(&scene);
    let eye = [0., 0., 10.];
    let (_, hit) = shot(&scene, &cache, eye, 200);
    assert_eq!(hit.surface, Surface::Armor);
    let mut impacts = Impacts::default();
    impacts.push(hit);
    let mut batch = Batch::default();
    impacts.draw(&scene, eye, 200, &mut batch);
    assert!(!batch.bytes().is_empty());
    assert!(!styles(&batch).contains(&(Style::Metal as u8)));
    assert!(!styles(&batch).contains(&(Style::Concrete as u8)));
    impacts.draw(&scene, [0., 0., -10.], 200, &mut batch);
    assert!(batch.bytes().is_empty());
    assert_eq!(impacts.active(215).count(), 1);
    impacts.draw(&scene, eye, 216, &mut batch);
    assert_eq!(impacts.active(216).count(), 0);
    assert!(batch.bytes().is_empty());
}

#[test]
fn same_tick_marks_precede_material_specific_spray() {
    let scene = Scene {
        objects: vec![object("floor", "range-floor", [-3., 0., 0.]),
                      object("steel", "range-cover", [0., 0., 0.]),
                      object("armor", "sentinel", [3., 0., 0.])],
        ..Default::default()
    };
    let cache = BoundsCache::new(&scene);
    let mut impacts = Impacts::default();
    for x in [-3., 0., 3.] {
        let (_, hit) = shot(&scene, &cache, [x, 0., 10.], 100);
        impacts.push(hit);
        impacts.push(hit);
    }
    assert_eq!(impacts.active(100).count(), 3);
    let mut batch = Batch::default();
    impacts.draw(&scene, [0., 0., 10.], 100, &mut batch);
    let style = styles(&batch);
    assert_eq!(&style[..2], &[Style::Concrete as u8, Style::Metal as u8]);
    assert!(style[2..].contains(&(Style::Mist as u8)));
    assert!(style[2..].contains(&(Style::Spark as u8)));
    let colors = colors(&batch);
    assert!(colors.contains(&[0.76, 0.69, 0.57]));
    assert!(colors.contains(&[1., 0.67, 0.18]));
    assert!(colors.contains(&[0.56, 0.94, 1.]));
    assert!(batch.bytes().len() <= STRIDE * 16 * 14);
}

#[test]
fn material_transients_expire_at_different_times() {
    let scene = Scene {
        objects: vec![object("floor", "range-floor", [-3., 0., 0.]),
                      object("steel", "range-cover", [0., 0., 0.]),
                      object("armor", "sentinel", [3., 0., 0.])],
        ..Default::default()
    };
    let cache = BoundsCache::new(&scene);
    let mut batch = Batch::default();
    for (x, kind) in [(-3., Surface::Concrete), (0., Surface::Steel), (3., Surface::Armor)] {
        let (_, hit) = shot(&scene, &cache, [x, 0., 10.], 100);
        assert_eq!(hit.surface, kind);
        let mut impacts = Impacts::default();
        impacts.push(hit);
        impacts.draw(&scene, [x, 0., 10.], 109, &mut batch);
        let current = styles(&batch);
        match kind {
            Surface::Concrete => assert!(current.contains(&(Style::Mist as u8))),
            Surface::Steel => assert_eq!(current, [Style::Metal as u8]),
            Surface::Armor => assert!(!current.contains(&(Style::Flash as u8))),
        }
    }
}
