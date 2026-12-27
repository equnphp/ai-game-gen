//! 传感区与阻挡体使用相同的圆脚几何。命中区间只针对实际走过的一段，不外推理想位移。
use super::{Blocker, Body, Error, Point, Shape, diff, offset};

pub(crate) struct Volume(Body);
impl Volume {
    pub(crate) fn new(shape: Shape) -> Result<Self, Error> {
        Body::new(shape, Blocker::Shape(0)).map(Self)
    }
    // 同一距离同时撞到多个作者形状，必须使用与原扫掠相同的位移和半径，不能扩大触发边界。
    pub(crate) fn normal_at(&self, from: Point, delta: Point, r: u32, t: f64) -> Option<Point> {
        self.0
            .sweep(from, delta, r as f64)
            .filter(|hit| hit.time == t)
            .map(|hit| hit.normal)
    }

    pub(crate) fn inside(&self, p: Point, r: u32) -> bool {
        self.0.overlap(p, r as f64)
    }

    // 已发生的接触允许保留退距。只在分离判定使用，不用于首次命中或实际通行。
    pub(crate) fn touching(&self, p: Point, r: u32) -> bool {
        self.0.overlap(p, r as f64 + 0.1 + 1e-9)
    }
    pub(crate) fn separation(&self, a: Point, b: Point, r: u32) -> Option<f64> {
        if self.touching(b, r) {
            return None;
        }
        let delta = diff(a, b);
        Some(
            self.0
                .sweep(b, delta, r as f64 + 0.1 + 1e-9)
                .map_or(0., |h| 1. - h.time),
        )
    }

    // 圆和旋转盒是凸体。正反方向的首次命中给出同一开区间的两端。
    // 端点相切没有内部，纯擦边或只碰到最后一点不能派发 enter。
    pub(crate) fn interval(&self, a: Point, b: Point, r: u32) -> Option<(f64, f64)> {
        let delta = diff(b, a);
        let inside_a = self.inside(a, r);
        let inside_b = self.inside(b, r);
        // 已有严格在内的端点即证明穿过内部。仅差一个浮点刻度时，中点可能舍入到
        // 边界上，不能因此丢掉离开事件（活动集会一直错误地保留该感应区）。
        if inside_a && inside_b {
            return Some((0., 1.));
        }
        if inside_a != inside_b {
            let (outside, inside) = if inside_a { (b, a) } else { (a, b) };
            let toward = diff(inside, outside);
            let time = self.0.sweep(outside, toward, r as f64).map_or_else(
                || {
                    // 两端归属已经证明相交。解析根超出可表示范围时才按相同几何二分，
                    // 不扩大半径，也不把纯擦边当作进入。
                    let (mut lo, mut hi) = (0., 1.);
                    for _ in 0..54 {
                        let mid = (lo + hi) * 0.5;
                        if self.inside(offset(outside, toward, mid), r) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    hi
                },
                |hit| hit.time,
            );
            return Some(if inside_a {
                (0., 1. - time)
            } else {
                (time, 1.)
            });
        }
        let start = self.0.sweep(a, delta, r as f64)?.time;
        let end = 1. - self.0.sweep(b, diff(a, b), r as f64)?.time;
        (start < end && self.inside(offset(a, delta, (start + end) * 0.5), r))
            .then_some((start, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_crossing_and_true_tangent() {
        let v = Volume::new(Shape::Circle {
            center: [100, 100],
            radius: 10,
        })
        .unwrap();
        let (start, end) = v.interval([0., 100.], [200., 100.], 50).unwrap();
        assert!((start - 0.2).abs() < 1e-10 && (end - 0.8).abs() < 1e-10);
        assert_eq!(v.interval([0., 160.], [200., 160.], 50), None);
        assert_eq!(v.interval([0., 100.], [40., 100.], 50), None);
        assert!(v.interval([40., 100.], [80., 100.], 50).is_some());
    }

    #[test]
    fn one_ulp_inside_keeps_both_crossing_directions() {
        let sensor = Volume::new(Shape::Circle {
            center: [4200, 3500],
            radius: 200,
        })
        .unwrap();
        let interior = [3700_f64.next_up(), 3500.];
        let outside = [3650_f64.next_up(), 3500.];
        assert!(sensor.inside(interior, 300));
        assert!(sensor.interval(interior, outside, 300).is_some());
        assert!(sensor.interval(outside, interior, 300).is_some());
        assert_eq!(sensor.interval(outside, [3700., 3500.], 300), None);
        assert_eq!(sensor.interval([3700., 3500.], outside, 300), None);
    }

    #[test]
    fn box_shell_does_not_increase_sensing_radius() {
        let v = Volume::new(Shape::Box {
            center: [1000, 1000],
            size: [100, 600],
            yaw_mdeg: 90000,
        })
        .unwrap();
        assert!(v.touching([1000., 899.9], 50));
        assert!(!v.inside([1000., 899.9], 50));
        assert_eq!(v.interval([500., 900.], [1500., 900.], 50), None);
        assert!(v.interval([500., 901.], [1500., 901.], 50).is_some());
        assert!(!v.touching([1000., 899.89], 50));
    }
}
