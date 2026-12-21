//! 有界单层网格。按调用方的移动规则使用四或八邻接；屏幕投影与可通行性无关。
use std::{cmp::Reverse, collections::BinaryHeap};
pub type Cell = (usize, usize);
// 全量驻留首版只收下能在单次 100000 个展开状态内穷尽的网格，不能把超限结果当成到达。
pub const MAX_STATES: usize = 100_000;

pub fn route(
    w: usize,
    h: usize,
    costs: &[u8],
    start: Cell,
    goal: Cell,
    diagonal: bool,
) -> Option<Vec<Cell>> {
    search((w, h), costs, start, goal, diagonal, &[], false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Access {
    #[default]
    Open,
    Key,
    Locked,
}

/// 带钥匙和未带钥匙是同格的两个不同状态。这样可以经过同一条走廊折返，
/// 并在多个钥匙之间按到最终目标的总代价选路。普通网格只分配单层。
pub(super) fn search(
    (w, h): Cell,
    costs: &[u8],
    start: Cell,
    goal: Cell,
    diagonal: bool,
    access: &[Access],
    has_key: bool,
) -> Option<Vec<Cell>> {
    let n = w.checked_mul(h)?;
    if n > MAX_STATES / (if access.is_empty() { 1 } else { 2 })
        || n != costs.len()
        || !access.is_empty() && access.len() != n
        || [start, goal]
            .iter()
            .any(|&(x, y)| x >= w || y >= h || costs[y * w + x] == 0)
    {
        return None;
    }
    let index = |(x, y): Cell| y * w + x;
    // 使用最低地形代价的欧氏下界。对角代价为 14，单位距离的下界取 14/√2。
    let cheapest = costs.iter().copied().filter(|&v| v > 0).min()? as f64;
    let unit = if diagonal {
        14.0 / std::f64::consts::SQRT_2
    } else {
        10.
    };
    let heuristic = |(x, y): Cell| {
        let (a, b) = (x.abs_diff(goal.0), y.abs_diff(goal.1));
        ((a as f64).hypot(b as f64) * cheapest * unit).floor() as usize
    };
    let gated = !access.is_empty();
    let kind = |i: usize| access.get(i).copied().unwrap_or_default();
    let keyed = gated && (has_key || kind(index(start)) == Access::Key);
    if !keyed && kind(index(start)) == Access::Locked {
        return None;
    }
    let size = if gated { n * 2 } else { n };
    let first = index(start) + n * usize::from(keyed);
    let mut g = vec![usize::MAX; size];
    let mut parent = vec![usize::MAX; size];
    g[first] = 0;
    let mut open = BinaryHeap::from([Reverse((heuristic(start), 0usize, start, keyed))]);
    let dirs = [
        (-1isize, 0isize),
        (0, -1),
        (0, 1),
        (1, 0),
        (-1, -1),
        (-1, 1),
        (1, -1),
        (1, 1),
    ];
    while let Some(Reverse((_, d, p @ (x, y), key))) = open.pop() {
        let current = index(p) + n * usize::from(key);
        if d != g[current] {
            continue;
        }
        if p == goal {
            let mut cells = vec![goal];
            let mut i = current;
            while i != first {
                i = parent[i];
                cells.push((i % w, (i % n) / w));
            }
            cells.reverse();
            return Some(cells);
        }
        for &(dx, dy) in &dirs[..if diagonal { 8 } else { 4 }] {
            let (Some(a), Some(b)) = (x.checked_add_signed(dx), y.checked_add_signed(dy)) else {
                continue;
            };
            if a >= w || b >= h {
                continue;
            }
            let ni = b * w + a;
            let corner = dx != 0 && dy != 0;
            let blocked = |i: usize| costs[i] == 0 || !key && kind(i) == Access::Locked;
            if blocked(ni) || (corner && (blocked(y * w + a) || blocked(b * w + x))) {
                continue;
            }
            let score = d + (if corner { 14 } else { 10 }) * costs[ni] as usize;
            let next_key = key || kind(ni) == Access::Key;
            let ni = ni + n * usize::from(next_key);
            // 同价时使用逻辑格坐标的字典序，避免把行主序的存储下标当作节点顺序。
            if score == g[ni] && parent[ni] != usize::MAX {
                let old = parent[ni];
                if (p, key) < ((old % w, (old % n) / w), old >= n) {
                    parent[ni] = current;
                }
            }
            if score < g[ni] {
                g[ni] = score;
                parent[ni] = current;
                open.push(Reverse((
                    score + heuristic((a, b)),
                    score,
                    (a, b),
                    next_key,
                )));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weight_and_determinism() {
        for _ in 0..4 {
            assert_eq!(
                route(3, 2, &[1, 20, 1, 1, 1, 1], (0, 0), (2, 0), false).unwrap(),
                [(0, 0), (0, 1), (1, 1), (2, 1), (2, 0)]
            );
        }
    }
    #[test]
    fn edges_and_corners() {
        assert!(route(2, 2, &[1, 0, 0, 1], (0, 0), (1, 1), true).is_none());
        assert_eq!(
            route(2, 2, &[1, 0, 1, 1], (0, 0), (1, 1), true)
                .unwrap()
                .len(),
            3
        );
        assert_eq!(route(2, 2, &[1; 4], (0, 0), (1, 1), true).unwrap().len(), 2);
        assert_eq!(route(1, 1, &[1], (0, 0), (0, 0), false).unwrap(), [(0, 0)]);
        assert!(route(usize::MAX, 2, &[], (0, 0), (1, 1), false).is_none());
        assert!(route(1, 1, &[0], (0, 0), (0, 0), false).is_none());
    }
}
