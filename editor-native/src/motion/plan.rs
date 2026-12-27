//! 单区静态角色路线：以相同的足点半径检查格心、接入线和逐条边。
use super::{Error, Point, Route, Space};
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

// 接入线按实际长度折算至每米 10 的整数代价，向上取整避免非零线段免费。
fn link_cost(a: Point, b: Point) -> u32 {
    ((a[0] - b[0]).hypot(a[1] - b[1]) / 100.).ceil() as u32
}

fn links(space: &Space, point: Point, radius: u32, entering: bool) -> Vec<Link> {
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
                    cost: link_cost(point, candidate),
                });
            }
        }
    }
    result
}

fn heuristic(width: usize, index: usize, goals: &[Link], diagonal: bool) -> u32 {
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
            estimate + goal.cost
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
        if !in_bounds(to) || !self.fit(to, radius) {
            return Err(Error::InvalidTarget);
        }
        let budget = budget.min(MAX_EXPANDED);
        if budget == 0 {
            return Err(Error::Limited);
        }
        if from == to {
            return if self.clear(from, to, radius) {
                Ok(Route {
                    points: vec![from],
                    visited: 0,
                    cost: 0,
                })
            } else {
                Err(Error::Limited)
            };
        }
        let starts = links(self, from, radius, true);
        let goals = links(self, to, radius, false);
        if starts.is_empty() || goals.is_empty() {
            return Err(Error::Limited);
        }
        let mut distances = vec![u32::MAX; count];
        let mut parents = vec![None; count];
        // 单层无连接 ID；其余平局顺序是总代价、启发值、行、列。
        let mut open = BinaryHeap::new();
        for start in starts {
            if start.cost < distances[start.index] {
                distances[start.index] = start.cost;
                let h = heuristic(self.width, start.index, &goals, diagonal);
                open.push(Reverse((
                    start.cost + h,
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
        let mut best: Option<(u32, usize)> = None;
        while let Some(Reverse((f, _, row, col, cost))) = open.pop() {
            let current = row * self.width + col;
            if distances[current] != cost {
                continue;
            }
            // 已有完整路线且队首下界不更优，避免因等价候选耗尽预算而丢弃已证最优解。
            if best.is_some_and(|(known, _)| f >= known) {
                break;
            }
            if visited == budget {
                return Err(Error::Limited);
            }
            visited += 1;
            if let Some(goal) = goals.iter().find(|goal| goal.index == current) {
                let candidate = (cost + goal.cost, current);
                if best.is_none_or(|previous| candidate < previous) {
                    best = Some(candidate);
                }
            }
            let at = center(self.width, current);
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
                let next_cost = cost + if corner { 14 } else { 10 };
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
                    let h = heuristic(self.width, next, &goals, diagonal);
                    open.push(Reverse((next_cost + h, h, ny, nx, next_cost)));
                }
            }
        }
        let Some((cost, mut index)) = best else {
            return Err(Error::Limited);
        };
        let mut cells = Vec::new();
        loop {
            cells.push(center(self.width, index));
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
        Ok(Route {
            points,
            visited,
            cost,
        })
    }
}
