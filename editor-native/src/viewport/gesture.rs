//! 拖动平移的纯逻辑：屏幕尺寸固定的三个轴向手柄、射线与手柄的命中、沿轴约束的拖动。
//! 手柄在世界空间里按「每像素世界长度」换算长度，远近不同的对象在屏幕上看到的手柄一样大。

use super::{
    math::{Ray, dot, length, sub},
    scene::Placement,
};

/// 手柄长度、箭头长度与半径、命中容差（逻辑像素，设计裁定）：
/// 侧视时枢轴到端点 72，箭头 12 × 9，鼠标命中带 14；触控命中区不小于 44 × 44，所以容差取 22。
pub(crate) const HANDLE_PIXELS: f32 = 72.;
pub(crate) const TIP_PIXELS: f32 = 9.;
pub(crate) const TIP_RADIUS_PIXELS: f32 = 6.;
pub(crate) const HIT_PIXELS: f32 = 14.;
pub(crate) const TOUCH_HIT_PIXELS: f32 = 22.;
/// 射线与手柄轴夹角小于这个正弦值时拖动无法稳定解算，停用该轴。
pub(crate) const PARALLEL_SINE: f32 = 0.0523;

/// 当前输入是否按触控命中区处理（Android 与收到过多点触控的桌面触屏）。
pub(crate) fn hit_tolerance(touch: bool) -> f32 {
    if touch { TOUCH_HIT_PIXELS } else { HIT_PIXELS }
}

/// 射线与轴方向近乎平行时返回 false。
pub(crate) fn axis_stable(ray: &Ray, direction: [f32; 3]) -> bool {
    let cross = [ray.dir[1] * direction[2] - ray.dir[2] * direction[1], ray.dir[2] * direction[0] - ray.dir[0] * direction[2], ray.dir[0] * direction[1] - ray.dir[1] * direction[0]];
    (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt() >= PARALLEL_SINE
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    /// 该轴的单位方向（手柄自己的坐标系）。
    pub fn direction(self) -> [f32; 3] {
        match self {
            Axis::X => [1., 0., 0.],
            Axis::Y => [0., 1., 0.],
            Axis::Z => [0., 0., 1.],
        }
    }

    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }
}

/// 三个手柄的世界线段：共同起点、各自方向、长度与箭头尺寸（米）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Handles {
    pub origin: [f32; 3],
    pub directions: [[f32; 3]; 3],
    pub length: f32,
    pub tip_length: f32,
    pub tip_radius: f32,
}

/// 透视与正交下「每像素世界长度」：透视随深度变化，正交恒定。
pub(crate) fn world_per_pixel(perspective: bool, depth: f32, fov_y: f32, view_height: f32, viewport_height: f32) -> Option<f32> {
    if !(depth.is_finite() && view_height.is_finite() && viewport_height.is_finite()) || viewport_height <= 0. || depth <= 0. || view_height <= 0. {
        return None;
    }
    if perspective {
        Some(2. * depth * (fov_y * 0.5).tan() / viewport_height)
    } else {
        Some(view_height / viewport_height)
    }
}

/// 按对象落位生成手柄。world_axes 为真用世界轴，否则用对象自身世界朝向下的局部轴。
pub(crate) fn handles(placement: &Placement, world_axes: bool, world_per_pixel: f32) -> Option<Handles> {
    if !(world_per_pixel.is_finite() && world_per_pixel > 0.) || placement.world_translation.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let mut directions = [Axis::X.direction(), Axis::Y.direction(), Axis::Z.direction()];
    if !world_axes {
        directions = [placement.world_rotation.rotate(directions[0]), placement.world_rotation.rotate(directions[1]), placement.world_rotation.rotate(directions[2])];
    }
    Some(Handles {
        origin: placement.world_translation,
        directions,
        length: HANDLE_PIXELS * world_per_pixel,
        tip_length: TIP_PIXELS * world_per_pixel,
        tip_radius: TIP_RADIUS_PIXELS * world_per_pixel,
    })
}

/// 射线与线段所在直线的最近点参数：(沿射线 t, 沿线段 s)。两线平行时返回 None。
pub(crate) fn ray_line(ray: &Ray, origin: [f32; 3], direction: [f32; 3]) -> Option<(f32, f32)> {
    let w0 = sub(origin, ray.origin);
    let b = dot(direction, ray.dir);
    let d = dot(direction, w0);
    let e = dot(ray.dir, w0);
    let denominator = 1. - b * b;
    if denominator.abs() <= 1e-6 {
        return None;
    }
    let s = (b * e - d) / denominator;
    let t = (e - b * d) / denominator;
    (s.is_finite() && t.is_finite()).then_some((t, s))
}

/// 命中的手柄轴：射线到手柄线段的屏幕距离不超过容差时取最近者，返回 (轴, 屏幕距离, 沿轴抓取点)。
/// 手柄必须位于相机前方（t > 0）。
pub(crate) fn hit_handle(ray: &Ray, handles: &Handles, world_per_pixel: f32, tolerance: f32) -> Option<(Axis, f32, f32)> {
    if !(world_per_pixel.is_finite() && world_per_pixel > 0.) {
        return None;
    }
    let mut best: Option<(Axis, f32, f32)> = None;
    for (axis, direction) in [Axis::X, Axis::Y, Axis::Z].iter().zip(handles.directions) {
        let Some((t, s)) = ray_line(ray, handles.origin, direction) else { continue };
        if t <= 0. {
            continue;
        }
        // 把 s 夹到线段上，再求射线到该点的距离。
        let s = s.clamp(0., handles.length);
        let closest = [handles.origin[0] + direction[0] * s, handles.origin[1] + direction[1] * s, handles.origin[2] + direction[2] * s];
        let along = sub(closest, ray.origin);
        let t = dot(along, ray.dir);
        if t <= 0. {
            continue;
        }
        let perpendicular = sub(along, [ray.dir[0] * t, ray.dir[1] * t, ray.dir[2] * t]);
        let pixels = length(perpendicular) / world_per_pixel;
        if pixels <= tolerance && best.is_none_or(|(_, current, _)| pixels < current) {
            best = Some((*axis, pixels, s));
        }
    }
    best
}

/// 沿手柄轴拖动：grab 是按住时抓取点沿轴的参数，新位置 = 起点 + (当前参数 − grab) × 方向，
/// 对象不会在按下的瞬间跳到指针处。
pub(crate) fn drag_along(ray: &Ray, handles: &Handles, axis: Axis, grab: f32) -> Option<[f32; 3]> {
    let direction = handles.directions[axis.index()];
    let (_, s) = ray_line(ray, handles.origin, direction)?;
    let along = s - grab;
    let moved = [
        handles.origin[0] + direction[0] * along,
        handles.origin[1] + direction[1] * along,
        handles.origin[2] + direction[2] * along,
    ];
    moved.iter().all(|value| value.is_finite()).then_some(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ray(origin: [f32; 3], dir: [f32; 3]) -> Ray {
        Ray::between(origin, [origin[0] + dir[0], origin[1] + dir[1], origin[2] + dir[2]]).unwrap()
    }

    fn placement(translation: [f32; 3], rotation: super::super::math::Quat) -> Placement {
        Placement { index: 0, world_translation: translation, world_rotation: rotation, parent: None, local_translation: translation, local_rotation: rotation, local_scale: [1.; 3] }
    }

    #[test]
    fn world_per_pixel_scales_with_depth_for_perspective_only() {
        let far = world_per_pixel(true, 10., 0.8, 8., 400.).unwrap();
        let near = world_per_pixel(true, 5., 0.8, 8., 400.).unwrap();
        assert!((far / near - 2.).abs() < 1e-5);
        assert_eq!(world_per_pixel(false, 10., 0.8, 8., 400.), Some(0.02));
        assert_eq!(world_per_pixel(true, 0., 0.8, 8., 400.), None);
        assert_eq!(world_per_pixel(false, 10., 0.8, 8., 0.), None);
    }

    #[test]
    fn handles_follow_object_rotation_in_local_mode() {
        let identity = super::super::math::Quat { x: 0., y: 0., z: 0., w: 1. };
        let world = handles(&placement([1., 2., 3.], identity), true, 0.01).unwrap();
        assert_eq!(world.directions, [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
        assert!((world.length - 0.72).abs() < 1e-6 && (world.tip_length - 0.09).abs() < 1e-6 && (world.tip_radius - 0.06).abs() < 1e-6);
        let quarter = super::super::math::Quat::from_axis_x(std::f32::consts::FRAC_PI_2);
        let local = handles(&placement([0.; 3], quarter), false, 0.01).unwrap();
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);
        // 绕 X 轴转 90°：对象的 Y 轴指向世界 +Z，Z 轴指向世界 -Y。
        assert!(close(local.directions[1], [0., 0., 1.]) && close(local.directions[2], [0., -1., 0.]));
        assert_eq!(handles(&placement([f32::NAN, 0., 0.], identity), true, 0.01), None);
        assert_eq!(handles(&placement([0.; 3], identity), true, 0.), None);
    }

    #[test]
    fn ray_line_finds_closest_points_and_reports_parallel() {
        let r = ray([0., 0., 5.], [0., 0., -1.]);
        assert_eq!(ray_line(&r, [2., 0., 0.], [0., 1., 0.]).unwrap(), (5., 0.));
        assert_eq!(ray_line(&r, [0., 3., 1.], [1., 0., 0.]).unwrap(), (4., 0.));
        assert_eq!(ray_line(&r, [0., 0., 9.], [0., 0., 1.]), None);
    }

    #[test]
    fn hit_handle_picks_nearest_axis_within_pixel_tolerance() {
        let identity = super::super::math::Quat { x: 0., y: 0., z: 0., w: 1. };
        let h = handles(&placement([0.; 3], identity), true, 0.01).unwrap();
        // 正对 X 手柄中点：射线到 X 轴距离 0，到 Y、Z 轴的距离是 0.45 米 = 45 像素，超出容差。
        let r = ray([0.45, 0., 5.], [0., 0., -1.]);
        assert_eq!(hit_handle(&r, &h, 0.01, HIT_PIXELS).map(|(axis, _, _)| axis), Some(Axis::X));
        // 离 X 轴 8 像素仍命中，16 像素不命中。
        assert!(hit_handle(&ray([0.45, 0.08, 5.], [0., 0., -1.]), &h, 0.01, HIT_PIXELS).is_some());
        assert_eq!(hit_handle(&ray([0.45, 0.16, 5.], [0., 0., -1.]), &h, 0.01, HIT_PIXELS), None);
        // 触控命中区 22 像素：同一位置在触控下仍命中。
        assert!(hit_handle(&ray([0.45, 0.16, 5.], [0., 0., -1.]), &h, 0.01, hit_tolerance(true)).is_some());
        // 从上方俯视：射线在 z = 0.6 处（手柄长 0.72）离 Z 轴 3 像素、离 X 与 Y 轴 60 像素，取最近的 Z 轴。
        let near_z = hit_handle(&ray([0.03, 5., 0.6], [0., -1., 0.]), &h, 0.01, HIT_PIXELS).unwrap();
        assert_eq!(near_z.0, Axis::Z);
        assert!((near_z.1 - 3.).abs() < 0.1);
        assert!((near_z.2 - 0.6).abs() < 1e-4, "抓取点沿轴的参数");
        // 手柄在相机身后时不命中。
        assert_eq!(hit_handle(&ray([0.45, 0., -5.], [0., 0., -1.]), &h, 0.01, HIT_PIXELS), None);
        // 超出手柄长度末端之外仍按线段端点计算距离。
        assert_eq!(hit_handle(&ray([2., 0., 5.], [0., 0., -1.]), &h, 0.01, HIT_PIXELS), None);
        // 射线几乎沿 X 轴：与 X 手柄近乎平行，拖动不稳定。
        assert!(!axis_stable(&ray([5., 0., 0.], [-1., 0., 0.]), [1., 0., 0.]));
        assert!(axis_stable(&ray([0.45, 0., 5.], [0., 0., -1.]), [1., 0., 0.]));
        assert_eq!(hit_tolerance(true), 22.);
        assert_eq!(hit_tolerance(false), 14.);
    }

    #[test]
    fn drag_along_keeps_the_point_on_the_axis() {
        let identity = super::super::math::Quat { x: 0., y: 0., z: 0., w: 1. };
        let h = handles(&placement([1., 1., 1.], identity), true, 0.01).unwrap();
        // 相机在 +Z 方向、掠过 X 轴上方 0.3 米处：射线离轴最近的点在 x = 0（轴参数 -1，起点在 x = 1）；
        // 抓取点参数 0.5（x = 1.5）时，对象沿轴移动 -1.5 米到 x = -0.5。
        let moved = drag_along(&ray([0., 1.3, 5.], [0., 0., -1.]), &h, Axis::X, 0.5).unwrap();
        assert!((moved[0] - (-0.5)).abs() < 1e-4 && moved[1] == 1. && moved[2] == 1., "{moved:?}");
        // 射线在 x = -5 处与轴相交（轴参数 -6）；抓取点参数 -6.5 时对象移动 0.5 米。
        let along = drag_along(&ray([-5., 1., 5.], [0., 0., -1.]), &h, Axis::X, -6.5).unwrap();
        assert_eq!(along, [1.5, 1., 1.]);
        assert_eq!(drag_along(&ray([0., 1., 1.], [0., 1., 0.]), &h, Axis::Y, 0.), None);
    }
}
