//! 以独立视线空间检查交互距离与遮挡，不使用物理层的角色体积。
use super::{Point, Space, diff};

impl Space {
    /// 目标实体已由调用方从本视线空间移除；阻挡地格仍参与检查。
    pub(crate) fn can_approach(&self, foot: Point, center: Point, reach_mm: u32) -> bool {
        let extent = self.extent();
        if reach_mm == 0
            || !(0..2).all(|i| {
                foot[i].is_finite()
                    && center[i].is_finite()
                    && (0.0..=extent[i]).contains(&foot[i])
                    && (0.0..=extent[i]).contains(&center[i])
            })
        {
            return false;
        }
        let delta = diff(center, foot);
        if delta[0].hypot(delta[1]) > f64::from(reach_mm) {
            return false;
        }
        !self.visit(foot, center, 0., |body| {
            // 视线端点不受角色 fit 保证；起点在内部时普通进入扫掠可能没有命中。
            body.contains_point(foot)
                || body.contains_point(center)
                || body.sweep(foot, delta, 0.).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Shape;

    fn map(shapes: &[Shape]) -> Space {
        Space::new(8, 8, &vec![true; 64], shapes).unwrap()
    }
    fn circle(x: i32, z: i32, radius: u32) -> Shape {
        Shape::Circle {
            center: [x, z],
            radius,
        }
    }
    fn rect(x: i32, z: i32, width: u32, depth: u32, yaw: i32) -> Shape {
        Shape::Box {
            center: [x, z],
            size: [width, depth],
            yaw_mdeg: yaw,
        }
    }

    #[test]
    fn range_and_nonblocking_point() {
        let s = map(&[]);
        assert!(s.can_approach([2500., 2500.], [4000., 2500.], 1500));
        assert!(!s.can_approach([2500., 2500.], [4000., 2500.], 1499));
        assert!(s.can_approach([1000., 1000.], [1000., 1000.], 1));
    }

    #[test]
    fn circle_box_and_blocked_tile_occlude() {
        let circle = map(&[circle(4000, 3000, 400)]);
        assert!(!circle.can_approach([2000., 3000.], [6000., 3000.], 4000));
        assert!(circle.can_approach([2000., 3500.], [6000., 3500.], 4000));
        let wall = map(&[rect(4000, 3000, 400, 1500, 45000)]);
        assert!(!wall.can_approach([2000., 3000.], [6000., 3000.], 4000));
        let mut walkable = vec![true; 64];
        walkable[3 + 3 * 8] = false;
        let tile = Space::new(8, 8, &walkable, &[]).unwrap();
        assert!(!tile.can_approach([2500., 3500.], [4500., 3500.], 2000));
        assert!(tile.can_approach([2500., 2500.], [4500., 2500.], 2000));
    }

    #[test]
    fn rejects_start_end_and_both_inside_box_or_circle() {
        for shape in [rect(4000, 4000, 1200, 800, 45000), circle(4000, 4000, 500)] {
            let s = map(&[shape]);
            assert!(!s.can_approach([4000., 4000.], [6000., 4000.], 2000));
            assert!(!s.can_approach([2000., 4000.], [4000., 4000.], 2000));
            assert!(!s.can_approach([4000., 4000.], [4000., 4000.], 1));
            assert!(!s.can_approach([3900., 4000.], [4100., 4000.], 200));
        }
    }

    #[test]
    fn zero_radius_box_corner_and_endpoint_contact() {
        let s = map(&[rect(3000, 2000, 1000, 1000, 0)]);
        // 角点命中沿用既有扫掠判定，不用零半径跳过矩形。
        assert!(!s.can_approach([1500., 1500.], [4500., 4500.], 5000));
        assert!(!s.can_approach([1500., 2000.], [2500., 2000.], 1000));
        assert!(s.can_approach([1500., 1400.], [4500., 1400.], 3000));
    }

    #[test]
    fn rejects_invalid_coordinates() {
        let s = map(&[]);
        assert!(!s.can_approach([1000., 1000.], [1000., 1000.], 0));
        assert!(!s.can_approach([f64::NAN, 1000.], [1000., 1000.], 1000));
        assert!(!s.can_approach([1000., 1000.], [f64::INFINITY, 1000.], 1000));
        assert!(!s.can_approach([1000., 1000.], [8001., 1000.], 8000));
    }
}
