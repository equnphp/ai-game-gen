//! 静态盒体上的弹痕裁切；不创建渲染对象，也不改变命中位置。
use super::{Mat4, math};

/// 返回长度均为 radius 的世界切线与切线坐标范围。
/// 使用 0.1 毫米面距容差吸收浮点变换误差；其余方向不得越过盒面边界。
pub(super) fn clipped_axes(
    world: &Mat4,
    bounds: [[f32; 3]; 2],
    point: [f32; 3],
    normal: [f32; 3],
    radius: f32,
) -> Option<([f32; 3], [f32; 3], [f32; 4])> {
    if !world.is_finite()
        || !point.iter().chain(normal.iter()).all(|v| v.is_finite())
        || !bounds.iter().flatten().all(|v| v.is_finite())
        || !radius.is_finite()
        || radius <= 0.
        || world.0[3] != 0.
        || world.0[7] != 0.
        || world.0[11] != 0.
        || world.0[15] != 1.
        || (0..3).any(|i| bounds[0][i] >= bounds[1][i])
    {
        return None;
    }
    let n_len = math::length(normal);
    if !n_len.is_finite() || (n_len - 1.).abs() > 0.005 {
        return None;
    }
    let n = math::normalize(normal)?;
    let mut basis = [[0.; 3]; 3];
    let mut scales = [0.; 3];
    for i in 0..3 {
        let column = [world.0[i * 4], world.0[i * 4 + 1], world.0[i * 4 + 2]];
        scales[i] = math::length(column);
        if !scales[i].is_finite() || scales[i] <= 1e-6 {
            return None;
        }
        basis[i] = math::scale(column, 1. / scales[i]);
    }
    // 列向量必须相互正交；带剪切的盒面不能用本函数的矩形裁切。
    if math::dot(basis[0], basis[1]).abs() > 1e-5
        || math::dot(basis[0], basis[2]).abs() > 1e-5
        || math::dot(basis[1], basis[2]).abs() > 1e-5
    {
        return None;
    }
    let relative = math::sub(point, [world.0[12], world.0[13], world.0[14]]);
    let local = std::array::from_fn::<_, 3, _>(|i| math::dot(relative, basis[i]) / scales[i]);
    if !local.iter().all(|v| v.is_finite()) {
        return None;
    }

    // 面的符号不限定法线方向：射手位于盒内时命中法线也可以朝向内侧。
    let mut face: Option<(usize, f32)> = None;
    for axis in 0..3 {
        if math::dot(n, basis[axis]).abs() < 0.995 {
            continue;
        }
        if (0..3).any(|i| i != axis && (local[i] < bounds[0][i] || local[i] > bounds[1][i])) {
            continue;
        }
        for side in 0..2 {
            let distance = ((local[axis] - bounds[side][axis]) * scales[axis]).abs();
            if distance <= 0.0001 && face.is_none_or(|(_, old)| distance < old) {
                face = Some((axis, distance));
            }
        }
    }
    let (axis, _) = face?;
    let (u_axis, v_axis) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    let u = math::scale(basis[u_axis], radius);
    let mut v = math::scale(basis[v_axis], radius);
    let interval = |i: usize| -> Option<(f32, f32)> {
        let lo = (bounds[0][i] - local[i]) * scales[i] / radius;
        let hi = (bounds[1][i] - local[i]) * scales[i] / radius;
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        Some((lo.max(-1.), hi.min(1.)))
    };
    let (u_min, u_max) = interval(u_axis)?;
    let (mut v_min, mut v_max) = interval(v_axis)?;
    // 镜像及背面命中也维持 U × V 朝命中法线，区间同步反转。
    if math::dot(math::cross(basis[u_axis], basis[v_axis]), n) < 0. {
        v = math::scale(v, -1.);
        (v_min, v_max) = (-v_max, -v_min);
    }
    Some((u, v, [u_min, v_min, u_max, v_max]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::math::Quat;

    const BOX: [[f32; 3]; 2] = [[-1.; 3], [1.; 3]];

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn check_corners(
        world: &Mat4,
        point: [f32; 3],
        u: [f32; 3],
        v: [f32; 3],
        rect: [f32; 4],
        face: usize,
    ) {
        let inv = world.inverse().unwrap();
        for a in [rect[0], rect[2]] {
            for b in [rect[1], rect[3]] {
                let p = math::add(point, math::add(math::scale(u, a), math::scale(v, b)));
                let local = inv.transform_point(p);
                for i in 0..3 {
                    assert!(local[i] >= BOX[0][i] - 1e-4 && local[i] <= BOX[1][i] + 1e-4);
                }
                assert!(close(local[face].abs(), 1.));
            }
        }
    }

    #[test]
    fn clips_corner_without_moving_the_impact() {
        let point = [1., 1., 0.9];
        let (u, v, rect) = clipped_axes(&Mat4::IDENTITY, BOX, point, [1., 0., 0.], 0.5).unwrap();
        assert!(close(math::length(u), 0.5) && close(math::length(v), 0.5));
        assert!(close(rect[0], -1.) && close(rect[1], -1.));
        assert!(close(rect[2], 0.) && close(rect[3], 0.2));
        check_corners(&Mat4::IDENTITY, point, u, v, rect, 0);
    }

    #[test]
    fn rotates_scales_and_mirrors_face_axes() {
        for scale in [[2., 0.5, 1.5], [-2., 0.5, 1.5]] {
            let rotation = Quat::from_axis_angle([0., 1., 0.], 0.7);
            let world = Mat4::from_trs([4., 2., -3.], rotation, scale);
            let point = world.transform_point([1., 0.8, 0.9]);
            let normal = math::normalize(world.transform_dir([1., 0., 0.])).unwrap();
            let (u, v, rect) = clipped_axes(&world, BOX, point, normal, 0.4).unwrap();
            assert!(close(math::length(u), 0.4) && close(math::length(v), 0.4));
            assert!(math::dot(math::cross(u, v), normal) > 0.);
            assert!(rect.iter().all(|x| (-1. ..=1.).contains(x)));
            check_corners(&world, point, u, v, rect, 0);
            let inward = math::scale(normal, -1.);
            let (u, v, rect) = clipped_axes(&world, BOX, point, inward, 0.4).unwrap();
            assert!(math::dot(math::cross(u, v), inward) > 0.);
            check_corners(&world, point, u, v, rect, 0);
        }
    }

    #[test]
    fn rejects_shear_degenerate_off_face_and_wrong_normal() {
        let mut shear = Mat4::IDENTITY;
        shear.0[4] = 0.1;
        let mut degenerate = Mat4::IDENTITY;
        degenerate.0[0] = 0.;
        for (world, point, normal, radius) in [
            (shear, [1., 0., 0.], [1., 0., 0.], 0.2),
            (degenerate, [1., 0., 0.], [1., 0., 0.], 0.2),
            (Mat4::IDENTITY, [0.99, 0., 0.], [1., 0., 0.], 0.2),
            (Mat4::IDENTITY, [1., 1.01, 0.], [1., 0., 0.], 0.2),
            (Mat4::IDENTITY, [1., 0., 0.], [0., 1., 0.], 0.2),
            (Mat4::IDENTITY, [1., 0., 0.], [f32::NAN, 0., 0.], 0.2),
            (Mat4::IDENTITY, [1., 0., 0.], [1., 0., 0.], 0.),
        ] {
            assert!(clipped_axes(&world, BOX, point, normal, radius).is_none());
        }
    }
}
