//! 角色足点与静态障碍的连续相交。仅处理脚点所在平面，禁止用投影推断其他楼层。
use super::{Blocker, Error, Hit, Point, Shape, diff, dot};

pub(super) struct Body {
    center: Point,
    half: Point,
    radius: f64,
    sin: f64,
    cos: f64,
    id: Blocker,
}

impl Body {
    pub(super) fn new(shape: Shape, id: Blocker) -> Result<Self, Error> {
        // 圆按半边为零且有圆角半径的盒处理，角色半径与障碍半径相加。
        let (center, half, radius, yaw) = match shape {
            Shape::Circle { center, radius } if (1..=128000).contains(&radius) => {
                (center, [0.; 2], radius as f64, 0)
            }
            Shape::Box {
                center,
                size,
                yaw_mdeg,
            } if size.iter().all(|v| (1..=128000).contains(v))
                && (-180000..180000).contains(&yaw_mdeg) =>
            {
                (center, size.map(|v| v as f64 / 2.), 0., yaw_mdeg)
            }
            _ => return Err(Error::InvalidInput),
        };
        // 整直角直接取精确分量，贴边矩形不会因 cos(π/2) 的舍入伸出地图。
        let (sin, cos) = match yaw {
            0 => (0., 1.),
            90000 => (1., 0.),
            -90000 => (-1., 0.),
            -180000 => (0., -1.),
            _ => (yaw as f64 / 1000.).to_radians().sin_cos(),
        };
        Ok(Self {
            center: center.map(f64::from),
            half,
            radius,
            sin,
            cos,
            id,
        })
    }
    pub(super) fn bounds(&self) -> (Point, Point) {
        let h: Point = std::array::from_fn(|i| {
            self.cos.abs() * self.half[i] + self.sin.abs() * self.half[1 - i] + self.radius
        });
        (
            diff(self.center, h),
            [self.center[0] + h[0], self.center[1] + h[1]],
        )
    }
    fn local(&self, [x, z]: Point) -> Point {
        [self.cos * x - self.sin * z, self.sin * x + self.cos * z]
    }
    // 视线使用无厚度的点。矩形没有圆角半径，不能拿半径为零的圆脚穿透判定代替。
    pub(super) fn contains_point(&self, point: Point) -> bool {
        let p = self.local(diff(point, self.center));
        if self.radius > 0. {
            dot(p, p) < self.radius * self.radius
        } else {
            p[0].abs() <= self.half[0] && p[1].abs() <= self.half[1]
        }
    }
    pub(super) fn overlap(&self, at: Point, r: f64) -> bool {
        let p = self.local(diff(at, self.center));
        let gap: Point = std::array::from_fn(|i| (p[i].abs() - self.half[i]).max(0.));
        dot(gap, gap) < (r + self.radius).powi(2)
    }
    pub(super) fn sweep(&self, from: Point, delta: Point, r: f64) -> Option<Hit> {
        let p = self.local(diff(from, self.center));
        let d = self.local(delta);
        let radius = r + self.radius;
        let mut best: Option<Hit> = None;
        let mut add = |t: f64, [x, z]: Point| {
            if (0.0..=1.).contains(&t) && best.is_none_or(|old| t < old.time) {
                best = Some(Hit {
                    time: t,
                    normal: [self.cos * x + self.sin * z, self.cos * z - self.sin * x],
                    blocker: self.id,
                });
            }
        };
        if self.radius == 0. {
            for i in 0..2 {
                if d[i] == 0. {
                    continue;
                }
                let side = -d[i].signum();
                let time = (side * (self.half[i] + radius) - p[i]) / d[i];
                if (p[1 - i] + time * d[1 - i]).abs() <= self.half[1 - i] {
                    let mut n = [0.; 2];
                    n[i] = side;
                    add(time, n);
                }
            }
        }
        // 二次根只取向内进入者。判别式为零时是纯切线，恰好等宽仍可通过。
        let a = dot(d, d);
        let mut arc = |m: Point, quadrant: Option<Point>| {
            let b = dot(m, d);
            if b >= 0. {
                return;
            }
            let cross = m[0] * d[1] - m[1] * d[0];
            let disc = a * radius * radius - cross * cross;
            if disc <= 0. {
                return;
            }
            // 有效起点在圆外，取等价的有理式防止接近相切点时两个大数相减。
            let time = (dot(m, m) - radius * radius).max(0.) / (disc.sqrt() - b);
            let n = [(m[0] + time * d[0]) / radius, (m[1] + time * d[1]) / radius];
            if quadrant.is_none_or(|q| n[0] * q[0] >= 0. && n[1] * q[1] >= 0.) {
                add(time, n);
            }
        };
        if self.radius != 0. {
            arc(p, None);
        } else {
            for x in [-1., 1.] {
                for z in [-1., 1.] {
                    arc(diff(p, [x * self.half[0], z * self.half[1]]), Some([x, z]));
                }
            }
        }
        best
    }
}
