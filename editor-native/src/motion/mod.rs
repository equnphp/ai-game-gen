//! 普通正交地图的静态通行内核，单位为毫米。只消费已经为角色筛选过的阻挡形状。
//! 不读取作者工程或探索种子。动态门切换时由调用方在固定步边界替换整个通行版本。
mod approach;
#[cfg(test)]
mod control_regression;
mod controller;
#[cfg(test)]
mod route_cost_tests;
mod travel_cost;
pub(crate) use plan::Destination;
pub use travel_cost::TravelCost;
#[cfg(test)]
mod controller_tests;
mod geometry;
mod sensing;
pub use controller::{Controller, Drive, Kinematics, Progress};
pub(crate) use sensing::Volume;
#[cfg(test)]
mod geometry_tests;
pub(crate) mod pair_sweep;
mod plan;
#[cfg(test)]
mod tests;
use geometry::Body;

pub type Point = [f64; 2];
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box {
        center: [i32; 2],
        size: [u32; 2],
        yaw_mdeg: i32,
    },
    Circle {
        center: [i32; 2],
        radius: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    InvalidTarget,
    /// 已达预算或格心图不能证明实际可达性。
    Limited,
}
#[derive(Debug, PartialEq)]
pub struct Route {
    pub points: Vec<Point>,
    pub visited: usize,
    pub cost: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Blocker {
    Boundary(usize),
    Tile(usize),
    /// 输入数组下标，调用方负责按稳定对象 ID 排序和映射。
    Shape(usize),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub time: f64,
    pub normal: Point,
    pub blocker: Blocker,
}
#[derive(Debug, PartialEq)]
pub struct Motion {
    pub end: Point,
    pub first: Option<Hit>,
    pub exhausted: bool,
}

const CELL_MM: f64 = 1000.;
const BIN_MM: f64 = CELL_MM * 4.;
pub struct Space {
    width: usize,
    height: usize,
    bodies: Vec<Body>,
    // 每 4×4 格一个桶。用真实的旋转后范围登记，不能只查角色附近一格。
    bins: Vec<Vec<u16>>,
}

fn offset(p: Point, d: Point, t: f64) -> Point {
    [p[0] + t * d[0], p[1] + t * d[1]]
}
fn diff(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

impl Space {
    pub fn new(
        width: usize,
        height: usize,
        walkable: &[bool],
        shapes: &[Shape],
    ) -> Result<Self, Error> {
        if !(1..=128).contains(&width)
            || !(1..=128).contains(&height)
            || walkable.len() != width * height
            || shapes.len() > 512
        {
            return Err(Error::InvalidInput);
        }
        let mut space = Self {
            width,
            height,
            bodies: Vec::new(),
            bins: vec![Vec::new(); width.div_ceil(4) * height.div_ceil(4)],
        };
        for (idx, &open) in walkable.iter().enumerate() {
            if !open {
                space.add(Body::new(
                    Shape::Box {
                        center: [idx % width, idx / width].map(|n| n as i32 * 1000 + 500),
                        size: [1000; 2],
                        yaw_mdeg: 0,
                    },
                    Blocker::Tile(idx),
                )?)?;
            }
        }
        for (idx, &shape) in shapes.iter().enumerate() {
            space.add(Body::new(shape, Blocker::Shape(idx))?)?;
        }
        Ok(space)
    }

    fn extent(&self) -> Point {
        [self.width as f64 * CELL_MM, self.height as f64 * CELL_MM]
    }

    fn bins_for(&self, low: Point, high: Point) -> impl Iterator<Item = usize> + use<> {
        let w = self.width.div_ceil(4);
        let h = self.height.div_ceil(4);
        let col = |x: f64| ((x / BIN_MM).floor() as usize).min(w - 1);
        let row = |z: f64| ((z / BIN_MM).floor() as usize).min(h - 1);
        let cols = col(low[0])..=col(high[0]);
        (row(low[1])..=row(high[1])).flat_map(move |z| cols.clone().map(move |x| z * w + x))
    }

    fn add(&mut self, body: Body) -> Result<(), Error> {
        let (low, high) = body.bounds();
        if (0..2).any(|i| low[i] < 0. || high[i] > self.extent()[i]) {
            return Err(Error::InvalidInput);
        }
        // 128² 个地块加 512 个作者形状，索引一定可以放入 u16。
        for idx in self.bins_for(low, high) {
            self.bins[idx].push(self.bodies.len() as u16);
        }
        self.bodies.push(body);
        Ok(())
    }

    fn visit(&self, from: Point, to: Point, r: f64, mut f: impl FnMut(&Body) -> bool) -> bool {
        let low = std::array::from_fn(|i| from[i].min(to[i]) - r);
        let high = std::array::from_fn(|i| from[i].max(to[i]) + r);
        // 等待中的导航任务不会在 Space 上留下可变访问标记。
        let mut seen = [0u64; (128 * 128 + 512) / 64];
        for b in self.bins_for(low, high) {
            for &id in &self.bins[b] {
                let n = usize::from(id);
                let bit = 1u64 << (n % 64);
                if seen[n / 64] & bit == 0 {
                    seen[n / 64] |= bit;
                    if f(&self.bodies[n]) {
                        return true;
                    }
                }
            }
        }
        false
    }
    pub fn fit(&self, p: Point, radius: u32) -> bool {
        let r = radius as f64;
        (50..=2000).contains(&radius)
            && (0..2).all(|i| p[i] >= r && p[i] <= self.extent()[i] - r)
            && !self.visit(p, p, r, |body| body.overlap(p, r))
    }
    fn first(&self, from: Point, to: Point, r: f64) -> Option<Hit> {
        let d = diff(to, from);
        let mut best: Option<Hit> = None;
        let mut consider = |hit: Hit| {
            if (0.0..=1.).contains(&hit.time)
                && best.is_none_or(|old| {
                    hit.time < old.time || hit.time == old.time && hit.blocker < old.blocker
                })
            {
                best = Some(hit);
            }
        };
        for i in 0..2 {
            if d[i] == 0. {
                continue;
            }
            let limit = if d[i] > 0. { self.extent()[i] - r } else { r };
            let mut normal = [0.; 2];
            normal[i] = -d[i].signum();
            consider(Hit {
                time: (limit - from[i]) / d[i],
                normal,
                blocker: Blocker::Boundary(i),
            });
        }
        self.visit(from, to, r, |body| {
            if let Some(hit) = body.sweep(from, d, r) {
                consider(hit);
            }
            false
        });
        best
    }
    pub(crate) fn projectile_hit(&self, from: Point, to: Point, radius: u32) -> Option<f64> {
        let r = f64::from(radius);
        if (0..2).any(|i| from[i] < r || from[i] > self.extent()[i] - r)
            || self.visit(from, from, r, |b| b.overlap(from, r))
        {
            return Some(0.);
        }
        self.first(from, to, r).map(|hit| hit.time)
    }

    pub fn clear(&self, from: Point, to: Point, radius: u32) -> bool {
        self.fit(from, radius)
            && self.fit(to, radius)
            && self
                .first(from, to, radius as f64)
                .is_none_or(|hit| hit.time >= 1.)
    }

    /// 一次指令最多响应四个表面。碰撞后的滑行终点不能充当原路线可直达的证明。
    pub fn sweep(&self, from: Point, to: Point, radius: u32) -> Result<Motion, Error> {
        self.sweep_with_contacts(from, to, radius, |_, _, _, _| {})
    }

    // 同一组接触法线用于滑动和下一步速度，不能只保留首撞后让第二面墙的法向速度复活。
    fn sweep_with_contacts(
        &self,
        from: Point,
        to: Point,
        radius: u32,
        mut contact: impl FnMut(Hit, Point, Point, Point),
    ) -> Result<Motion, Error> {
        if !self.fit(from, radius) || !to.into_iter().all(|x| x.is_finite() && x.abs() <= 1e9) {
            return Err(Error::InvalidInput);
        }
        let mut end = from;
        let mut first = None;
        let mut delta = diff(to, from);
        for _ in 0..4 {
            let len = delta[0].hypot(delta[1]);
            if len < 1e-9 {
                return Ok(Motion {
                    end,
                    first,
                    exhausted: false,
                });
            }
            let next = offset(end, delta, 1.);
            let Some(hit) = self.first(end, next, radius as f64) else {
                if !self.fit(next, radius) {
                    break;
                }
                return Ok(Motion {
                    end: next,
                    first,
                    exhausted: false,
                });
            };
            first.get_or_insert(hit);
            let intended = diff(next, end);
            let impact = offset(end, intended, hit.time);
            // 合法的接触终点必须能实走抵达，否则精确贴边的下一段会发生漂移。
            if hit.time >= 1. && self.fit(next, radius) {
                contact(hit, next, impact, intended);
                return Ok(Motion {
                    end: next,
                    first,
                    exhausted: false,
                });
            }
            let stop = offset(end, delta, (hit.time - 0.1 / len).max(0.));
            if !self.fit(stop, radius) {
                break;
            }
            contact(hit, stop, impact, intended);
            end = stop;
            delta = offset(delta, hit.normal, -dot(delta, hit.normal).min(0.))
                .map(|d| d * (1. - hit.time));
        }
        Ok(Motion {
            end,
            first,
            exhausted: delta[0].hypot(delta[1]) >= 1e-9,
        })
    }
}
