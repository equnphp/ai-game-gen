//! 单区静态角色路线：以相同的足点半径检查格心、接入线和逐条边。
use super::{Error, Point, Route, Space, TravelCost};
use std::{cmp::Reverse, collections::BinaryHeap};

const CELL: f64 = 1000.;
const MAX_EXPANDED: usize = 100_000;

#[derive(Clone, Copy)]
struct Link {
    index: usize,
    cost: u32,
}

fn center(width: usize, index: usize) -> Point {
    [
        ((index % width) as f64 + 0.5) * CELL,
        ((index / width) as f64 + 0.5) * CELL,
    ]
}

/// 互动目标用独立的视线层判定，物理层始终保留目标本身的体积。
#[derive(Clone, Copy)]
pub(crate) enum Destination<'a> {
    Exact(Point),
    Nearby {
        center: Point,
        reach: u32,
        sight: &'a Space,
    },
}
impl Destination<'_> {
    fn point(self) -> Point {
        match self {
            Self::Exact(p) => p,
            Self::Nearby { center, .. } => center,
        }
    }

    // 交互圈可能完全位于格心之间。补充从邻近格心向圈边的短接入线，
    // 仍须逐边检查碰撞、斜角和费用。不能从远端跳过中间的地形代价。
    fn landing(self, space: &Planner<'_>, at: Point, radius: u32) -> Option<Point> {
        let Self::Nearby {
            center,
            reach,
            sight,
        } = self
        else {
            return None;
        };
        if sight.can_approach(at, center, reach) {
            return Some(at);
        }
        let delta = super::diff(at, center);
        let len = delta[0].hypot(delta[1]);
        let range = f64::from(reach);
        if len <= range || len - range > CELL * std::f64::consts::SQRT_2 {
            return None;
        }
        let endpoint = super::offset(center, delta, range / len);
        // 恰好落在交互圆周时，仅对舍入到圆外的候选向内重试，最终用真实距离核验。
        for p in [endpoint, super::offset(center, delta, (range - 1e-7) / len)] {
            if !sight.can_approach(p, center, reach) || !space.clear(at, p, radius) {
                continue;
            }
            let cell = |v: f64| (v / CELL).floor() as usize;
            let [x, y] = p.map(cell);
            let [col, row] = at.map(cell);
            if x.abs_diff(col) > 1 || y.abs_diff(row) > 1 {
                continue;
            }
            if x != col
                && y != row
                && (!space.fit([at[0], (y as f64 + 0.5) * CELL], radius)
                    || !space.fit([(x as f64 + 0.5) * CELL, at[1]], radius))
            {
                continue;
            }
            return Some(p);
        }
        None
    }
}

fn links(
    space: &Planner<'_>,
    point: Point,
    radius: u32,
    entering: bool,
    policy: &TravelCost,
) -> Result<Vec<Link>, Error> {
    let x = (point[0] / CELL).floor() as usize;
    let y = (point[1] / CELL).floor() as usize;
    let exact = point == center(space.width, y * space.width + x);
    let mut result = Vec::new();
    let low_y = if exact { y } else { y.saturating_sub(1) };
    let high_y = if exact {
        y
    } else {
        y.saturating_add(1).min(space.height - 1)
    };
    let low_x = if exact { x } else { x.saturating_sub(1) };
    let high_x = if exact {
        x
    } else {
        x.saturating_add(1).min(space.width - 1)
    };
    for row in low_y..=high_y {
        for col in low_x..=high_x {
            let index = row * space.width + col;
            let candidate = center(space.width, index);
            // 偏离格心的起终点同样不能从两侧不通的对角缝接入。
            if row != y
                && col != x
                && (!space.fit(center(space.width, y * space.width + col), radius)
                    || !space.fit(center(space.width, row * space.width + x), radius))
            {
                continue;
            }
            let (a, b) = if entering {
                (point, candidate)
            } else {
                (candidate, point)
            };
            if space.clear(a, b, radius) {
                result.push(Link {
                    index,
                    cost: policy.connector(a, b)?,
                });
            }
        }
    }
    Ok(result)
}

fn heuristic(width: usize, index: usize, goals: &[Link], diagonal: bool, minimum: u32) -> u32 {
    let (x, y) = (index % width, index / width);
    goals
        .iter()
        .map(|goal| {
            let dx = x.abs_diff(goal.index % width) as u32;
            let dy = y.abs_diff(goal.index / width) as u32;
            let estimate = if diagonal {
                14 * dx.min(dy) + 10 * dx.abs_diff(dy)
            } else {
                10 * (dx + dy)
            };
            estimate * minimum + goal.cost
        })
        .min()
        .unwrap_or(0)
}

impl Space {
    /// 起终点保持调用方的真实足点；失败只返回原因，不发布局部路线。
    pub fn plan(
        &self,
        from: Point,
        to: Point,
        radius: u32,
        diagonal: bool,
        budget: usize,
    ) -> Result<Route, Error> {
        self.plan_with_cost(from, to, radius, diagonal, budget, &TravelCost::Shortest)
    }

    pub fn plan_with_cost(
        &self,
        from: Point,
        to: Point,
        radius: u32,
        diagonal: bool,
        mut budget: usize,
        policy: &TravelCost,
    ) -> Result<Route, Error> {
        self.planner(&[]).route(
            from,
            Destination::Exact(to),
            radius,
            diagonal,
            &mut budget,
            policy,
        )
    }

    // 同屏玩家寻路与普通地图寻路复用同一格心图、临时占位和逐边扫掠。
    pub(crate) fn plan_occupied(
        &self,
        from: Point,
        to: Point,
        radius: u32,
        occupied: &[(Point, u32)],
    ) -> Result<Route, Error> {
        let mut budget = 4096;
        self.planner(occupied).route(
            from,
            Destination::Exact(to),
            radius,
            true,
            &mut budget,
            &TravelCost::Shortest,
        )
    }
    pub(super) fn planner<'a>(&'a self, occupied: &'a [(Point, u32)]) -> Planner<'a> {
        Planner {
            terrain: self,
            occupied,
        }
    }
}

// 临时脚印只参与这次求解，不写回静态形状、寻路代价或快照，也不挤占作者形状额度。
pub(super) struct Planner<'a> {
    terrain: &'a Space,
    occupied: &'a [(Point, u32)],
}
impl std::ops::Deref for Planner<'_> {
    type Target = Space;
    fn deref(&self) -> &Space {
        self.terrain
    }
}
impl Planner<'_> {
    fn free(&self, from: Point, to: Point, radius: u32) -> bool {
        self.occupied
            .iter()
            .all(|&(p, r)| !super::pair_sweep::conflicts(from, to, radius, p, p, r))
    }
    fn fit(&self, p: Point, radius: u32) -> bool {
        self.terrain.fit(p, radius) && self.free(p, p, radius)
    }
    pub(super) fn clear(&self, from: Point, to: Point, radius: u32) -> bool {
        self.terrain.clear(from, to, radius) && self.free(from, to, radius)
    }

    pub(super) fn route(
        &self,
        from: Point,
        destination: Destination<'_>,
        radius: u32,
        diagonal: bool,
        budget: &mut usize,
        policy: &TravelCost,
    ) -> Result<Route, Error> {
        policy.validate(self.width, self.height)?;
        let to = destination.point();
        let Some(count) = self.width.checked_mul(self.height) else {
            return Err(Error::InvalidInput);
        };
        if self.width == 0
            || self.height == 0
            || !(50..=2000).contains(&radius)
            || from.iter().chain(to.iter()).any(|v| !v.is_finite())
        {
            return Err(Error::InvalidInput);
        }
        // 作者首档每轴最多 128 格；保留额外上限以避免异常调用无界分配。
        if count > MAX_EXPANDED {
            return Err(Error::Limited);
        }
        let in_bounds = |p: Point| {
            p[0] >= 0.
                && p[1] >= 0.
                && p[0] < self.width as f64 * CELL
                && p[1] < self.height as f64 * CELL
        };
        if !in_bounds(from) || !self.fit(from, radius) {
            return Err(Error::InvalidInput);
        }
        if !in_bounds(to)
            || matches!(destination,Destination::Exact(_) if !self.fit(to,radius))
            || matches!(destination, Destination::Nearby { reach: 0, .. })
        {
            return Err(Error::InvalidTarget);
        }
        *budget = (*budget).min(MAX_EXPANDED);
        if *budget == 0 {
            return Err(Error::Limited);
        }
        if match destination {
            Destination::Exact(_) => from == to,
            Destination::Nearby {
                center,
                reach,
                sight,
            } => sight.can_approach(from, center, reach),
        } {
            // 脚点已核实可站立。站在柜台前无需具备走进柜台中心的物理净空。
            return Ok(Route {
                points: vec![from],
                visited: 0,
                cost: 0,
            });
        }
        let starts = links(self, from, radius, true, policy)?;
        // 交互圈内有多个候选，不能拿物体中心当作启发式下界。
        let goals = match destination {
            Destination::Exact(_) => links(self, to, radius, false, policy)?,
            Destination::Nearby { .. } => Vec::new(),
        };
        if starts.is_empty() || (matches!(destination, Destination::Exact(_)) && goals.is_empty()) {
            return Err(Error::Limited);
        }
        self.search(
            starts,
            &goals,
            from,
            destination,
            radius,
            diagonal,
            budget,
            policy,
        )
    }

    fn search(
        &self,
        starts: Vec<Link>,
        goals: &[Link],
        from: Point,
        destination: Destination<'_>,
        radius: u32,
        diagonal: bool,
        budget: &mut usize,
        policy: &TravelCost,
    ) -> Result<Route, Error> {
        let count = self.width * self.height;
        let mut distances = vec![u32::MAX; count];
        let mut parents = vec![None; count];
        // 单层无连接 ID；其余平局顺序是总代价、启发值、行、列。
        let mut open = BinaryHeap::new();
        for start in starts {
            if start.cost < distances[start.index] {
                distances[start.index] = start.cost;
                let h = heuristic(
                    self.width,
                    start.index,
                    goals,
                    diagonal,
                    policy.lower_bound(),
                );
                open.push(Reverse((
                    start.cost.checked_add(h).ok_or(Error::Limited)?,
                    h,
                    start.index / self.width,
                    start.index % self.width,
                    start.cost,
                )));
            }
        }
        let directions: [(isize, isize); 8] = [
            (-1, 0),
            (0, -1),
            (1, 0),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ];
        let mut visited = 0usize;
        let mut best: Option<(u32, usize, Point)> = None;
        while let Some(Reverse((f, _, row, col, cost))) = open.pop() {
            let current = row * self.width + col;
            if distances[current] != cost {
                continue;
            }
            // 已有完整路线且队首下界不更优，避免因等价候选耗尽预算而丢弃已证最优解。
            if best.is_some_and(|(known, ..)| f >= known) {
                break;
            }
            if *budget == 0 {
                return Err(Error::Limited);
            }
            *budget -= 1;
            visited += 1;
            let at = center(self.width, current);
            let landing = match destination {
                Destination::Exact(to) => goals
                    .iter()
                    .find(|v| v.index == current)
                    .map(|g| (to, g.cost)),
                Destination::Nearby { .. } => match destination.landing(self, at, radius) {
                    Some(p) => Some((p, policy.connector(at, p)?)),
                    None => None,
                },
            };
            if let Some((p, last)) = landing {
                let total = cost.checked_add(last).ok_or(Error::Limited)?;
                if best.is_none_or(|(prior, id, _)| (total, current) < (prior, id)) {
                    best = Some((total, current, p));
                }
            }
            for &(dx, dy) in &directions[..if diagonal { 8 } else { 4 }] {
                let (Some(nx), Some(ny)) = (col.checked_add_signed(dx), row.checked_add_signed(dy))
                else {
                    continue;
                };
                if nx >= self.width || ny >= self.height {
                    continue;
                }
                let next = ny * self.width + nx;
                let p = center(self.width, next);
                let corner = dx != 0 && dy != 0;
                let edge = policy.step(next, if corner { 14 } else { 10 })?;
                let next_cost = cost.checked_add(edge).ok_or(Error::Limited)?;
                if next_cost > distances[next] {
                    continue;
                }
                if corner
                    && (!self.fit(center(self.width, row * self.width + nx), radius)
                        || !self.fit(center(self.width, ny * self.width + col), radius))
                {
                    continue;
                }
                if !self.clear(at, p, radius) {
                    continue;
                }
                if next_cost == distances[next] && parents[next].is_some_and(|old| current < old) {
                    parents[next] = Some(current);
                }
                if next_cost < distances[next] {
                    distances[next] = next_cost;
                    parents[next] = Some(current);
                    let h = heuristic(self.width, next, goals, diagonal, policy.lower_bound());
                    open.push(Reverse((
                        next_cost.checked_add(h).ok_or(Error::Limited)?,
                        h,
                        ny,
                        nx,
                        next_cost,
                    )));
                }
            }
        }
        let Some((cost, index, to)) = best else {
            return Err(Error::Limited);
        };
        Ok(reconstruct(
            self.width, from, to, cost, visited, index, &parents,
        ))
    }
}
fn reconstruct(
    width: usize,
    from: Point,
    to: Point,
    cost: u32,
    visited: usize,
    mut index: usize,
    parents: &[Option<usize>],
) -> Route {
    let mut cells = Vec::new();
    loop {
        cells.push(center(width, index));
        match parents[index] {
            Some(parent) => index = parent,
            None => break,
        }
    }
    cells.reverse();
    let mut points = Vec::with_capacity(cells.len() + 2);
    points.push(from);
    for p in cells {
        if points.last() != Some(&p) {
            points.push(p);
        }
    }
    if points.last() != Some(&to) {
        points.push(to);
    }
    Route {
        points,
        visited,
        cost,
    }
}
