//! 同一帧的 CPU 三角形拾取：屏幕像素 → 世界射线 → 先过对象包围盒，再做逐三角形求交。
//! 渲染与拾取共用同一份绘制列表和相机，命中结果按对象 UUID 接到场景树。

use super::{
    math::{Ray, cross, dot, normalize, sub},
    mesh::Mesh,
    scene::{PickHit, Scene, Shape, world_bounds},
};

/// 单次拾取的三角形求交上限；超过即返回 Limit，界面按 VIEWPORT_PICK_LIMIT 处理。
pub(crate) const TRIANGLE_BUDGET: u64 = 4_000_000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PickOutcome {
    Hit(PickHit),
    Miss,
    Limit,
}

/// 仅由调用方在当前场景中使用；slot 对应实际命中的绘制对象。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Contact {
    pub slot: usize,
    pub normal: [f32; 3],
}

/// Möller–Trumbore：返回射线参数 t（> 0）；平行、背面延长线或非有限输入返回 None。
pub(crate) fn ray_triangle(ray: &Ray, a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Option<f32> {
    let e1 = sub(b, a);
    let e2 = sub(c, a);
    let p = cross(ray.dir, e2);
    let det = dot(e1, p);
    if !det.is_finite() || det.abs() <= 1e-9 {
        return None;
    }
    let inverse = 1. / det;
    let t_vec = sub(ray.origin, a);
    let u = dot(t_vec, p) * inverse;
    if !(0. ..=1.).contains(&u) {
        return None;
    }
    let q = cross(t_vec, e1);
    let v = dot(ray.dir, q) * inverse;
    if !(0f32..=1.).contains(&v) || u + v > 1. {
        return None;
    }
    let t = dot(e2, q) * inverse;
    (t.is_finite() && t > 1e-5).then_some(t)
}

/// 射线与轴对齐包围盒（滑动平面法）。
pub(crate) fn hits_bounds(ray: &Ray, bounds: [[f32; 3]; 2]) -> bool {
    intersects_box(ray, bounds, f32::MAX)
}

fn intersects_box(ray: &Ray, bounds: [[f32; 3]; 2], mut far: f32) -> bool {
    let mut near = 0f32;
    for axis in 0..3 {
        if ray.dir[axis].abs() <= 1e-9 {
            if ray.origin[axis] < bounds[0][axis] || ray.origin[axis] > bounds[1][axis] {
                return false;
            }
            continue;
        }
        let mut a = (bounds[0][axis] - ray.origin[axis]) / ray.dir[axis];
        let mut b = (bounds[1][axis] - ray.origin[axis]) / ray.dir[axis];
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        near = near.max(a);
        far = far.min(b);
        if near > far {
            return false;
        }
    }
    true
}

pub(super) fn local_bounds(mesh: &Mesh) -> [[f32; 3]; 2] {
    let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
    for position in &mesh.positions {
        for axis in 0..3 {
            bounds[0][axis] = bounds[0][axis].min(position[axis]);
            bounds[1][axis] = bounds[1][axis].max(position[axis]);
        }
    }
    bounds
}

/// 仅用于列表顺序和网格冻结的场景；矩阵、颜色与拾取开关仍按每次调用读取。
pub(crate) struct BoundsCache {
    bounds: Vec<Option<[[f32; 3]; 2]>>,
}

impl BoundsCache {
    pub(crate) fn new(scene: &Scene) -> Self {
        Self {
            // 即使当前不可拾取也要缓存：战斗中的开关可随后发生变化。
            bounds: scene.objects.iter().map(|object| match &object.shape {
                Shape::Solid { mesh } => Some(local_bounds(mesh)),
                Shape::Skinned { .. } => None,
                Shape::Shared { bounds, .. } => Some(*bounds),
                Shape::Wire { .. } => None,
            }).collect(),
        }
    }

    pub(crate) fn pick(&self, scene: &Scene, ray: &Ray) -> PickOutcome {
        self.pick_with_budget(scene, ray, TRIANGLE_BUDGET)
    }

    /// 返回同一条拾取射线最终命中的表面；预算耗尽时不暴露部分结果。
    pub(crate) fn pick_surface(&self, scene: &Scene, ray: &Ray) -> (PickOutcome, Option<Contact>) {
        self.pick_surface_with_budget(scene, ray, TRIANGLE_BUDGET)
    }

    /// 只查询本固定步的有限线段。哨兵的所有关节共享对象 ID，发射者整体排除。
    pub(super) fn segment(
        &self, scene: &Scene, ray: &Ray, length: f32, shooter: Option<&str>,
    ) -> (PickOutcome, Option<Contact>) {
        if !length.is_finite() || length <= 0. {
            return (PickOutcome::Miss, None);
        }
        let cached = (self.bounds.len() == scene.objects.len()).then_some(self.bounds.as_slice());
        pick_impl::<true>(scene, ray, TRIANGLE_BUDGET, cached, Some((length, shooter)))
    }

    fn pick_with_budget(&self, scene: &Scene, ray: &Ray, budget: u64) -> PickOutcome {
        // 长度变化不能再按槽位对应；不猜测新布局，退回原始路径。
        let cached = (self.bounds.len() == scene.objects.len()).then_some(self.bounds.as_slice());
        pick_impl::<false>(scene, ray, budget, cached, None).0
    }

    fn pick_surface_with_budget(&self, scene: &Scene, ray: &Ray, budget: u64) -> (PickOutcome, Option<Contact>) {
        let cached = (self.bounds.len() == scene.objects.len()).then_some(self.bounds.as_slice());
        pick_impl::<true>(scene, ray, budget, cached, None)
    }
}

/// 用给定三角形预算拾取；命中取离相机最近的对象。
pub(crate) fn pick_with_budget(scene: &Scene, ray: &Ray, budget: u64) -> PickOutcome {
    pick_impl::<false>(scene, ray, budget, None, None).0
}

fn pick_impl<const SURFACE: bool>(scene: &Scene, ray: &Ray, mut budget: u64,
             cached: Option<&[Option<[[f32; 3]; 2]>]>,
             segment: Option<(f32, Option<&str>)>) -> (PickOutcome, Option<Contact>) {
    let (far, skip) = segment.unwrap_or((f32::MAX, None));
    let mut best: Option<PickHit> = None;
    let mut best_t = f32::MAX;
    let mut winning_triangle = None;
    for (index, object) in scene.objects.iter().enumerate() {
        if !object.pickable || skip == Some(object.id.as_str()) {
            continue;
        }
        // 宽相位先用当前骨骼保守包围盒。只有射线真正进入时才在 CPU 展开这一部件。
        let local = match &object.shape {
            Shape::Shared { bounds, .. } => *bounds,
            Shape::Skinned { skin } => skin.bounds,
            Shape::Solid { mesh } => cached.and_then(|bounds| bounds[index]).unwrap_or_else(|| local_bounds(mesh)),
            Shape::Wire { .. } => continue,
        };
        if !intersects_box(ray, world_bounds(&object.world, local), far) {
            continue;
        }
        let Some(mesh) = object.shape.mesh() else { continue };
        for triangle in mesh.triangles() {
            if budget == 0 {
                return (PickOutcome::Limit, None);
            }
            budget -= 1;
            let a = object.world.transform_point(triangle[0]);
            let b = object.world.transform_point(triangle[1]);
            let c = object.world.transform_point(triangle[2]);
            if let Some(t) = ray_triangle(ray, a, b, c)
                && t <= far && t < best_t
            {
                best_t = t;
                best = Some(PickHit { object_id: object.id.clone(), world_hit: ray.point(t) });
                if SURFACE {
                    // 只保留最终胜出三角形的数据；旧拾取不做法线计算。
                    winning_triangle = Some((index, a, b, c));
                }
            }
        }
    }
    match best {
        Some(hit) => {
            let contact = winning_triangle.and_then(|(slot, a, b, c)| {
                if !ray.dir.iter().chain(a.iter()).chain(b.iter()).chain(c.iter()).all(|v| v.is_finite()) {
                    return None;
                }
                let mut normal = normalize(cross(sub(b, a), sub(c, a)))?;
                let facing = dot(normal, ray.dir);
                if !facing.is_finite() { return None; }
                if facing > 0. { normal = normal.map(|v| -v); }
                Some(Contact { slot, normal })
            });
            (PickOutcome::Hit(hit), contact)
        }
        None => (PickOutcome::Miss, None),
    }
}

pub(crate) fn pick(scene: &Scene, ray: &Ray) -> PickOutcome {
    pick_with_budget(scene, ray, TRIANGLE_BUDGET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::{math::unproject, scene::build};
    use serde_json::json;

    const FRONT: &str = "11111111-1111-4111-8111-111111111111";
    const BACK: &str = "22222222-2222-4222-8222-222222222222";

    fn box_object(id: &str, center: [f64; 3], size: [f64; 3]) -> serde_json::Value {
        json!({"id": id, "name": id, "kind": "static", "collider": {"shape": "box", "size": size},
            "transform": {"translation": center, "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}})
    }

    fn ray_from(origin: [f32; 3], dir: [f32; 3]) -> Ray {
        Ray::between(origin, [origin[0] + dir[0], origin[1] + dir[1], origin[2] + dir[2]]).unwrap()
    }

    #[test]
    fn ray_triangle_hits_inside_and_rejects_outside_or_behind() {
        let ray = ray_from([0., 0., 5.], [0., 0., -1.]);
        let a = [-1., -1., 0.];
        let b = [1., -1., 0.];
        let c = [0., 1., 0.];
        assert!((ray_triangle(&ray, a, b, c).unwrap() - 5.).abs() < 1e-5);
        assert!((ray_triangle(&ray, c, b, a).unwrap() - 5.).abs() < 1e-5, "绕序不影响命中");
        assert_eq!(ray_triangle(&ray, a, b, c), Some(5.));
        let beside = ray_from([2., 0., 5.], [0., 0., -1.]);
        assert_eq!(ray_triangle(&beside, a, b, c), None);
        let away = ray_from([0., 0., 5.], [0., 0., 1.]);
        assert_eq!(ray_triangle(&away, a, b, c), None);
        let parallel = ray_from([0., 0., 5.], [1., 0., 0.]);
        assert_eq!(ray_triangle(&parallel, a, b, c), None);
        assert_eq!(ray_triangle(&ray, [f32::NAN, 0., 0.], b, c), None);
    }

    #[test]
    fn bounds_test_accepts_overlap_and_rejects_miss() {
        let bounds = [[-1., -1., -1.], [1., 1., 1.]];
        assert!(hits_bounds(&ray_from([0., 0., 5.], [0., 0., -1.]), bounds));
        assert!(hits_bounds(&ray_from([0., 0., 0.], [0., 0., -1.]), bounds));
        assert!(hits_bounds(&ray_from([0.5, 0., 5.], [0., 0., -1.]), bounds));
        assert!(!hits_bounds(&ray_from([2., 0., 5.], [0., 0., -1.]), bounds));
        assert!(!hits_bounds(&ray_from([0., 2., 5.], [1., 0., 0.]), bounds));
        assert!(hits_bounds(&ray_from([0., 0.5, 0.], [1., 0., 0.]), bounds));
        assert!(!hits_bounds(&ray_from([0., 0.5, 5.], [1., 0., 0.]), bounds));
    }

    #[test]
    fn pick_returns_nearest_pickable_object_and_ignores_wires() {
        let model = json!({"id": "33333333-3333-4333-8333-333333333333", "name": "m", "kind": "model",
            "model": {"resourceId": "44444444-4444-4444-8444-444444444444"},
            "transform": {"translation": [0, 0, 3], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}});
        let scene = build(Some(&json!({"body": {"objects": [
            box_object(FRONT, [0., 0., 2.], [2., 2., 2.]), box_object(BACK, [0., 0., -2.], [2., 2., 2.]), model]}})), None);
        let ray = ray_from([0., 0., 10.], [0., 0., -1.]);
        // 模型占位线框在射线正前方，但它不可拾取；最近的可拾取对象是前面那个盒子。
        match pick(&scene, &ray) {
            PickOutcome::Hit(hit) => {
                assert_eq!(hit.object_id, FRONT);
                assert_eq!(hit.world_hit, [0., 0., 3.]);
            }
            _ => panic!("front box must be hit"),
        }
        let PickOutcome::Hit(hit) = pick(&scene, &ray_from([0., 0., 1.], [0., 0., -1.])) else { panic!("back box must be hit") };
        assert_eq!(hit.object_id, BACK);
        assert_eq!(hit.world_hit, [0., 0., -1.]);
        assert_eq!(pick(&scene, &ray_from([0., 5., 10.], [0., 0., -1.])), PickOutcome::Miss);
        assert_eq!(pick_with_budget(&scene, &ray, 0), PickOutcome::Limit);
        assert_eq!(pick_with_budget(&scene, &ray_from([0., 5., 10.], [0., 0., -1.]), 0), PickOutcome::Miss);
    }

    #[test]
    fn cached_bounds_follow_motion_rotation_and_pickable_state() {
        use crate::viewport::math::{Mat4, Quat};
        let mut scene = build(Some(&json!({"body": {"objects": [
            box_object(FRONT, [0., 0., 2.], [2., 1., 1.]),
            box_object(BACK, [0., 0., -2.], [1., 2., 2.])
        ]}})), None);
        scene.objects[1].pickable = false;
        let cache = BoundsCache::new(&scene);
        let rays = [ray_from([0., 0., 10.], [0., 0., -1.]),
                    ray_from([2., 0., 10.], [0., 0., -1.]),
                    ray_from([0., 5., 10.], [0., 0., -1.])];
        // 缓存建立之后允许变换、颜色和拾取开关变化，结果及预算必须与旧入口一致。
        for turn in 0..4 {
            scene.objects[0].world = Mat4::from_trs([turn as f32 * 0.5, 0., 2.],
                Quat::from_axis_angle([0., 1., 0.], turn as f32 * 0.4), [1.; 3]);
            scene.objects[1].pickable = turn % 2 != 0;
            scene.objects[0].color = [0.1 * turn as f32, 0.2, 0.3];
            for ray in &rays {
                assert_eq!(cache.pick(&scene, ray), pick(&scene, ray));
                for budget in [0, 1, 11, 12, 23, 24, 48] {
                    assert_eq!(cache.pick_with_budget(&scene, ray, budget),
                               pick_with_budget(&scene, ray, budget));
                }
            }
        }
        scene.objects[0].world = Mat4::translation([0., 0., 1.]);
        scene.objects[1].world = scene.objects[0].world;
        scene.objects[1].pickable = true;
        // 让两份几何完全一致，等距命中仍由原始列表中较早的对象获胜。
        scene.objects[1].shape = scene.objects[0].shape.clone();
        // 改动网格后必须重建缓存；生产战斗列表在缓存生命周期内不允许这种变更。
        let cache = BoundsCache::new(&scene);
        let hit = cache.pick(&scene, &rays[0]);
        assert!(matches!(hit, PickOutcome::Hit(ref h) if h.object_id == FRONT));
        assert_eq!(hit, pick(&scene, &rays[0]));
    }

    #[test]
    fn changed_object_count_falls_back_to_uncached_path() {
        use crate::viewport::math::Mat4;
        let mut scene = build(Some(&json!({"body": {"objects": [
            box_object(FRONT, [0., 0., -2.], [2., 2., 2.])
        ]}})), None);
        let cache = BoundsCache::new(&scene);
        let mut near = scene.objects[0].clone();
        near.id = BACK.into();
        near.world = Mat4::translation([0., 0., 2.]);
        scene.objects.push(near);
        let ray = ray_from([0., 0., 10.], [0., 0., -1.]);
        assert!(matches!(cache.pick(&scene, &ray), PickOutcome::Hit(h) if h.object_id == BACK));
        for budget in [0, 1, 12, 24, 48] {
            assert_eq!(cache.pick_with_budget(&scene, &ray, budget),
                       pick_with_budget(&scene, &ray, budget));
        }
        scene.objects.clear();
        assert_eq!(cache.pick(&scene, &ray), PickOutcome::Miss);
    }

    fn assert_normal(actual: [f32; 3], expected: [f32; 3]) {
        assert!(actual.iter().zip(expected).all(|(a, b)| (*a - b).abs() < 1e-4),
                "法线 {actual:?} 与预期 {expected:?} 不一致");
    }

    #[test]
    fn surface_normals_face_ray_source_from_both_sides() {
        let scene = build(Some(&json!({"body": {"objects": [
            box_object(FRONT, [0., 0., 0.], [2., 2., 2.])
        ]}})), None);
        let cache = BoundsCache::new(&scene);
        for (origin, direction, expected) in [
            ([0., 0., 5.], [0., 0., -1.], [0., 0., 1.]),
            ([0., 0., -5.], [0., 0., 1.], [0., 0., -1.]),
        ] {
            let ray = ray_from(origin, direction);
            let (outcome, contact) = cache.pick_surface(&scene, &ray);
            assert_eq!(outcome, cache.pick(&scene, &ray));
            let contact = contact.expect("命中盒体应有表面");
            assert_eq!(contact.slot, 0);
            assert_normal(contact.normal, expected);
            assert!(dot(contact.normal, ray.dir) < 0.);
        }
    }

    #[test]
    fn surface_uses_current_pose_and_world_space_nonuniform_scale() {
        use crate::viewport::math::{Mat4, Quat};
        let mut scene = build(Some(&json!({"body": {"objects": [
            box_object(FRONT, [0., 0., 0.], [2., 2., 2.])
        ]}})), None);
        // 斜三角形的法线在非均匀缩放下不能只旋转原法线。
        scene.objects[0].shape = Shape::Solid { mesh: Mesh {
            positions: vec![[-1., 0., 0.], [1., 0., 0.], [0., 1., 1.]],
            normals: vec![[0., -0.707, 0.707]; 3],
            indices: vec![0, 1, 2],
        }};
        let cache = BoundsCache::new(&scene);
        for angle in [0.4_f32, -0.9] {
            let rotation = Quat::from_axis_angle([0., 1., 0.], angle);
            scene.objects[0].world = Mat4::from_trs([1., 2., 3.], rotation, [2., 0.5, 3.]);
            let normal = normalize(rotation.rotate([0., -2., 1. / 3.])).unwrap();
            let point = scene.objects[0].world.transform_point([0., 1. / 3., 1. / 3.]);
            let origin = [point[0] + normal[0] * 4., point[1] + normal[1] * 4., point[2] + normal[2] * 4.];
            let ray = ray_from(origin, [-normal[0], -normal[1], -normal[2]]);
            let (outcome, contact) = cache.pick_surface(&scene, &ray);
            assert_eq!(outcome, cache.pick(&scene, &ray));
            assert_normal(contact.expect("旋转后的表面必须可见").normal, normal);
        }
    }

    #[test]
    fn surface_keeps_actual_slot_tie_order_and_drops_partial_budget_results() {
        use crate::viewport::math::Mat4;
        let mut scene = build(Some(&json!({"body": {"objects": [
            box_object(FRONT, [0., 0., -2.], [2., 2., 2.])
        ]}})), None);
        // 两个零件共享对象 ID，但命中必须返回真实槽位。
        let mut near = scene.objects[0].clone();
        near.world = Mat4::translation([0., 0., 2.]);
        scene.objects.push(near);
        let cache = BoundsCache::new(&scene);
        let ray = ray_from([0., 0., 10.], [0., 0., -1.]);
        let (outcome, contact) = cache.pick_surface(&scene, &ray);
        assert_eq!(outcome, cache.pick(&scene, &ray));
        assert_eq!(contact.expect("应命中靠近的第二个零件").slot, 1);
        // 第一件有命中后，第二件预算不足也不能泄漏之前的接触点。
        assert_eq!(cache.pick_surface_with_budget(&scene, &ray, 12), (PickOutcome::Limit, None));
        scene.objects[1].world = scene.objects[0].world;
        assert_eq!(cache.pick_surface(&scene, &ray).1.expect("应命中重合零件").slot, 0);
        let miss = ray_from([0., 6., 10.], [0., 0., -1.]);
        assert_eq!(cache.pick_surface_with_budget(&scene, &miss, 0), (PickOutcome::Miss, None));
    }

    #[test]
    fn screen_ray_through_projection_hits_projected_object_center() {
        let scene = build(Some(&json!({"body": {"objects": [box_object(FRONT, [1., 2., -4.], [1., 1., 1.])]}})), None);
        let view = crate::viewport::math::Mat4::look_at([0., 0., 0.], [1., 2., -4.], [0., 1., 0.]).unwrap();
        let projection = crate::viewport::math::Mat4::perspective(0.8, 1.5, 0.1, 100.).unwrap();
        let inverse = projection.mul(&view).inverse().unwrap();
        let ray = unproject(&inverse, [0., 0.]).unwrap();
        let PickOutcome::Hit(hit) = pick(&scene, &ray) else { panic!("center of the object must be hit") };
        assert_eq!(hit.object_id, FRONT);
        // 命中点落在盒子朝向相机的那一面附近：三轴都在盒子范围内，且在相机与中心之间。
        assert!(hit.world_hit.iter().zip([1f32, 2., -4.]).all(|(value, center)| (value - center).abs() <= 0.5 + 1e-3));
        let length = |p: [f32; 3]| p.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(length(hit.world_hit) < length([1., 2., -4.]));
        assert_eq!(pick(&scene, &unproject(&inverse, [1., 1.]).unwrap()), PickOutcome::Miss);
    }
}
