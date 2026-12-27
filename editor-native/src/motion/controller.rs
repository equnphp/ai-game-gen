//! 静态区域的固定步控制。持有实际碰撞版本的借用，换区或重建障碍时必须重建控制器。
use super::{Error, Motion, Point, Space, diff, dot, offset};
use std::collections::VecDeque;

const HZ: f64 = 60.0;
const REST: Point = [0., 0.];

#[derive(Clone, Copy, Debug)]
pub struct Kinematics {
    pub speed_mm_s: u32,
    pub accel_mm_s2: u32,
    pub brake_mm_s2: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drive {
    /// 无手动输入时执行已接受的路线；无路线则制动。
    Continue,
    /// 包括摇杆归零在内的手动接管会永久取消本次目标。
    Manual(Point),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Idle,
    Following,
    Arrived,
    Blocked,
}

pub struct Controller<'a> {
    space: &'a Space,
    params: Kinematics,
    radius: u32,
    diagonal: bool,
    position: Point,
    velocity: Point,
    ticks: u64,
    waypoints: VecDeque<Point>,
    progress: Progress,
}

fn length(v: Point) -> f64 {
    v[0].hypot(v[1])
}

fn approach(from: Point, to: Point, step: f64) -> Point {
    let d = diff(to, from);
    let size = length(d);
    if size <= step {
        to
    } else {
        offset(from, d, step / size)
    }
}

// 反求当前步最大安全速度。n 步制动的总位移为
// (n*v - n*(n-1)*decrement/2)/60，使用离散和避免最后一帧越过转角。
fn speed_to_stop(distance: f64, decrement: f64) -> f64 {
    let n = ((0.25 + 2. * distance * HZ / decrement).sqrt() - 0.5)
        .ceil()
        .max(1.);
    distance * HZ / n + (n - 1.) * decrement * 0.5
}

impl<'a> Controller<'a> {
    pub fn new(
        space: &'a Space,
        spawn: Point,
        radius: u32,
        diagonal: bool,
        params: Kinematics,
    ) -> Result<Self, Error> {
        if !space.fit(spawn, radius)
            || !(1..=12000).contains(&params.speed_mm_s)
            || !(1..=120000).contains(&params.accel_mm_s2)
            || !(1..=120000).contains(&params.brake_mm_s2)
        {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            space,
            params,
            radius,
            diagonal,
            position: spawn,
            velocity: REST,
            ticks: 0,
            waypoints: VecDeque::new(),
            progress: Progress::Idle,
        })
    }

    pub fn position(&self) -> Point {
        self.position
    }
    pub fn velocity(&self) -> Point {
        self.velocity
    }
    pub fn ticks(&self) -> u64 {
        self.ticks
    }
    pub fn progress(&self) -> Progress {
        self.progress
    }

    /// 从当前静止位置规划，不接受外部计算的路径或旧版本的起点。
    pub fn follow_from_rest(&mut self, target: Point, budget: usize) -> Result<(), Error> {
        if self.velocity != REST {
            return Err(Error::InvalidInput);
        }
        self.cancel();
        let route = self
            .space
            .plan(self.position, target, self.radius, self.diagonal, budget)?;
        let mut origin = self.position;
        let mut points = route.points.into_iter().skip(1).peekable();
        while let Some(p) = points.next() {
            if let Some(&q) = points.peek() {
                let a = diff(p, origin);
                let b = diff(q, p);
                // 仅合并同向共线段，保留拐点，不能隔墙抄近路。
                if a[0] * b[1] == a[1] * b[0]
                    && dot(a, b) > 0.
                    && self.space.clear(origin, q, self.radius)
                {
                    continue;
                }
            }
            self.waypoints.push_back(p);
            origin = p;
        }
        self.progress = if self.waypoints.is_empty() {
            Progress::Arrived
        } else {
            Progress::Following
        };
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.waypoints.clear();
        self.progress = Progress::Idle;
    }

    /// 每次调用只提交一个固定步。无效输入不修改控制权、位置、速度或步号。
    pub fn step(&mut self, drive: Drive) -> Result<Motion, Error> {
        let tick = self.ticks.checked_add(1).ok_or(Error::Limited)?;
        let max = f64::from(self.params.speed_mm_s);
        let brake = f64::from(self.params.brake_mm_s2) / HZ;
        let accel = f64::from(self.params.accel_mm_s2) / HZ;
        let auto = drive == Drive::Continue && self.progress == Progress::Following;
        let desired = match drive {
            Drive::Manual(v) => {
                let len = length(v);
                if !len.is_finite() {
                    return Err(Error::InvalidInput);
                }
                v.map(|c| c / len.max(1.) * max)
            }
            Drive::Continue => match self.waypoints.front() {
                Some(&point) => {
                    let delta = diff(point, self.position);
                    let distance = length(delta);
                    if distance <= 1e-8 {
                        REST
                    } else {
                        let speed = speed_to_stop(distance, brake).min(max);
                        delta.map(|c| c / distance * speed)
                    }
                }
                None => REST,
            },
        };
        let change = if desired == REST || (auto && length(desired) < length(self.velocity)) {
            brake
        } else {
            accel
        };
        let mut velocity = approach(self.velocity, desired, change);
        let goal = offset(self.position, velocity, 1. / HZ);
        let motion = self
            .space
            .sweep_with_contacts(self.position, goal, self.radius, |hit| {
                velocity = offset(velocity, hit.normal, -dot(velocity, hit.normal).min(0.));
            })?;
        if motion.exhausted {
            velocity = REST;
        }
        if matches!(drive, Drive::Manual(_)) {
            self.cancel();
        }
        if auto {
            // 只有实际到达且完成制动才可转向或发布到达。相切终点不算被挡。
            if motion.exhausted || length(diff(motion.end, goal)) > 1e-8 {
                self.waypoints.clear();
                self.progress = Progress::Blocked;
            } else if velocity == REST
                && self
                    .waypoints
                    .front()
                    .is_some_and(|&p| length(diff(p, motion.end)) <= 1e-8)
            {
                self.waypoints.pop_front();
                if self.waypoints.is_empty() {
                    self.progress = Progress::Arrived;
                }
            }
        }
        self.position = motion.end;
        self.velocity = velocity;
        self.ticks = tick;
        Ok(motion)
    }
}
