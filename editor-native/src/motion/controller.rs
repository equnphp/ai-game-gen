//! 静态区域的固定步控制。持有实际碰撞版本的借用，换区或重建障碍时必须重建控制器。
use super::{Destination, Error, Motion, Point, Space, TravelCost, diff, dot, offset};
use std::{ops::Deref, sync::Arc};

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

// 已有静态调用者继续借用；动态运行代共享不可变投影，候选失败时直接丢弃新代。
#[derive(Clone)]
enum Surface<'a> {
    Borrowed(&'a Space),
    Shared(Arc<Space>),
}
impl Deref for Surface<'_> {
    type Target = Space;
    fn deref(&self) -> &Space {
        match self {
            Self::Borrowed(s) => s,
            Self::Shared(s) => s,
        }
    }
}

#[derive(Clone)]
pub struct Controller<'a> {
    space: Surface<'a>,
    params: Kinematics,
    radius: u32,
    diagonal: bool,
    position: Point,
    velocity: Point,
    ticks: u64,
    // 候选帧只复制游标，长路线不需要每步复制。
    waypoints: Arc<[Point]>,
    waypoint: usize,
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
        Self::from_surface(Surface::Borrowed(space), spawn, radius, diagonal, params)
    }

    pub(crate) fn shared(
        space: Arc<Space>,
        spawn: Point,
        radius: u32,
        diagonal: bool,
        params: Kinematics,
    ) -> Result<Controller<'static>, Error> {
        Controller::from_surface(Surface::Shared(space), spawn, radius, diagonal, params)
    }

    pub(crate) fn replace_space(&mut self, space: Arc<Space>) -> Result<(), Error> {
        if !space.fit(self.position, self.radius) {
            return Err(Error::InvalidInput);
        }
        self.space = Surface::Shared(space);
        self.cancel();
        Ok(())
    }

    fn from_surface(
        space: Surface<'a>,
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
            waypoints: Arc::default(),
            waypoint: 0,
            progress: Progress::Idle,
        })
    }

    /// 读档只恢复已发布的物理量。自动目标、路径及手动输入均不可跨实例复用。
    pub(crate) fn resume_motion(&mut self, velocity: Point, tick: u64) -> Result<(), Error> {
        let max_speed = self.params.speed_mm_s as f64;
        // 只容纳单位化和沿墙投影的浮点尾差，拒绝非有限数及超出角色能力的速度。
        if !velocity.iter().all(|n| n.is_finite()) || length(velocity) > max_speed + 1e-8 {
            return Err(Error::InvalidInput);
        }
        self.cancel();
        self.velocity = velocity;
        self.ticks = tick;
        Ok(())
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
    pub fn follow_from_rest(&mut self, target: Point, mut budget: usize) -> Result<(), Error> {
        self.start_route(
            Destination::Exact(target),
            &mut budget,
            &TravelCost::Shortest,
        )
        .map(|_| ())
    }

    pub(crate) fn cost_grid_valid(&self, cost: &TravelCost) -> bool {
        cost.validate(self.space.width, self.space.height).is_ok()
    }
    pub(crate) fn within_map(&self, point: Point) -> bool {
        (0..2).all(|axis| (0.0..self.space.extent()[axis]).contains(&point[axis]))
    }

    // 选路先在当前物理版本完整求解。失败保留旧控制，是否取消由上层命令事务决定。
    pub(crate) fn start_route(
        &mut self,
        target: Destination<'_>,
        budget: &mut usize,
        policy: &TravelCost,
    ) -> Result<u32, Error> {
        self.start_avoiding(target, budget, policy, &[])
    }
    pub(crate) fn start_avoiding(
        &mut self,
        target: Destination<'_>,
        budget: &mut usize,
        policy: &TravelCost,
        occupied: &[(Point, u32)],
    ) -> Result<u32, Error> {
        if self.velocity != REST {
            return Err(Error::InvalidInput);
        }
        let view = self.space.planner(occupied);
        let route = view.route(
            self.position,
            target,
            self.radius,
            self.diagonal,
            budget,
            policy,
        )?;
        let mut waypoints = Vec::new();
        let mut origin = self.position;
        let mut points = route.points.into_iter().skip(1).peekable();
        while let Some(p) = points.next() {
            if let Some(&q) = points.peek() {
                let a = diff(p, origin);
                let b = diff(q, p);
                // 仅合并同向共线段，保留拐点，不能隔墙抄近路。
                if a[0] * b[1] == a[1] * b[0]
                    && dot(a, b) > 0.
                    && view.clear(origin, q, self.radius)
                {
                    continue;
                }
            }
            waypoints.push(p);
            origin = p;
        }
        self.cancel();
        self.waypoints = waypoints.into();
        self.progress = if self.waypoints.is_empty() {
            Progress::Arrived
        } else {
            Progress::Following
        };
        Ok(route.cost)
    }

    // 近战沿两角色中心连线核实各自的物理阻挡，独立于可见性和导航脚印。
    // 弹体在实体响应层和视线层各做一次连续扫掠，发射者死亡后仍用同一份静态空间。
    pub(crate) fn projectile_hit(&self, from: Point, to: Point, r: u32) -> Option<f64> {
        self.space.projectile_hit(from, to, r)
    }

    pub(crate) fn restore_foot(&mut self, p: Point, tick: u64) -> Result<(), Error> {
        if !self.fits(p) {
            return Err(Error::InvalidInput);
        }
        self.stop();
        self.position = p;
        self.resume_motion([0.; 2], tick)
    }

    pub(crate) fn attack_clear(&self, target: Point) -> bool {
        self.space.can_approach(self.position, target, u32::MAX)
    }

    // 强制位移仍走静态地形的完整扫掠。外层会把每段再送入同一步的角色相对碰撞。
    pub(crate) fn displace_traced(
        &mut self,
        delta: Point,
        contact: impl FnMut(super::Hit, Point, Point, Point),
    ) -> Result<Motion, Error> {
        let tick = self.ticks.checked_add(1).ok_or(Error::Limited)?;
        let motion = self.space.sweep_with_contacts(
            self.position,
            offset(self.position, delta, 1.),
            self.radius,
            contact,
        )?;
        self.stop();
        self.position = motion.end;
        self.ticks = tick;
        Ok(motion)
    }

    // 窄道只读查询当前控制器已经选定的路线，不允许从外部写入路点。
    pub(crate) fn route_intersects(&self, mut crosses: impl FnMut(Point, Point) -> bool) -> bool {
        let mut from = self.position;
        for &to in &self.waypoints[self.waypoint..] {
            if crosses(from, to) {
                return true;
            }
            from = to;
        }
        false
    }
    pub(crate) fn line_clear(&self, from: Point, to: Point) -> bool {
        self.space.clear(from, to, self.radius)
    }

    pub(crate) fn fits(&self, at: Point) -> bool {
        self.space.fit(at, self.radius)
    }
    pub(crate) fn block_route(&mut self) {
        self.cancel();
        self.progress = Progress::Blocked;
    }
    pub(crate) fn stop(&mut self) {
        self.cancel();
        self.velocity = REST;
    }

    pub fn cancel(&mut self) {
        self.waypoints = Arc::default();
        self.waypoint = 0;
        self.progress = Progress::Idle;
    }

    /// 每次调用只提交一个固定步。无效输入不修改控制权、位置、速度或步号。
    pub fn step(&mut self, drive: Drive) -> Result<Motion, Error> {
        self.step_traced(drive, |_, _, _, _| {})
    }

    // 记录扫掠真正经过的每段终点。预留的 0.1 mm 退距只用于接触，不可延长感应轨迹。
    pub(crate) fn step_traced(
        &mut self,
        drive: Drive,
        mut contact: impl FnMut(super::Hit, Point, Point, Point),
    ) -> Result<Motion, Error> {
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
            Drive::Continue => match self.waypoints.get(self.waypoint) {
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
        let motion = self.space.sweep_with_contacts(
            self.position,
            goal,
            self.radius,
            |hit, end, impact, intended| {
                contact(hit, end, impact, intended);
                velocity = offset(velocity, hit.normal, -dot(velocity, hit.normal).min(0.));
            },
        )?;
        if motion.exhausted {
            velocity = REST;
        }
        if matches!(drive, Drive::Manual(_)) {
            self.cancel();
        }
        if auto {
            // 只有实际到达且完成制动才可转向或发布到达。相切终点不算被挡。
            if motion.exhausted || length(diff(motion.end, goal)) > 1e-8 {
                self.waypoints = Arc::default();
                self.waypoint = 0;
                self.progress = Progress::Blocked;
            } else if velocity == REST
                && self
                    .waypoints
                    .get(self.waypoint)
                    .is_some_and(|&p| length(diff(p, motion.end)) <= 1e-8)
            {
                self.waypoint += 1;
                if self.waypoint == self.waypoints.len() {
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
