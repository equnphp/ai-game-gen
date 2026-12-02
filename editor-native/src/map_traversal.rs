//! 地图可达性遍历：由 text_map 以 `#[path] mod map_traversal;` 引入。
//! 单次四邻接 BFS，扩展顺序按右、左、下、上；Wall 永远阻挡，
//! Door/Chest 仅在 conditional 为真时放行。地图已由 parse 约束为
//! 128x128 内的有界矩形，越界查询一律按不可达处理。

use std::collections::VecDeque;

use super::{Cell, Tile};

/// 从起点出发的可达树：按扁平索引 y * width + x 缓存每个格位的前驱。
pub(super) struct Tree {
    /// None 表示不可达；起点的前驱指向自身，作为回溯终点标记。
    parent: Vec<Option<Cell>>,
    width: usize,
    height: usize,
}

impl Tree {
    /// 以 start 为根做一次同层 BFS，构建可达树。
    pub(super) fn walk(rows: &[Vec<Tile>], start: Cell, conditional: bool) -> Self {
        let width = rows.first().map_or(0, |row| row.len());
        let height = rows.len();
        let mut tree = Self {
            parent: vec![None; width * height],
            width,
            height,
        };
        // 起点越界或地图为空时整棵树不可达，此处不视为错误。
        if rows.get(start.1).and_then(|row| row.get(start.0)).is_none() {
            return tree;
        }
        let mut queue = VecDeque::from([start]);
        tree.parent[start.1 * width + start.0] = Some(start);
        while let Some((x, y)) = queue.pop_front() {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (Some(nx), Some(ny)) = (x.checked_add_signed(dx), y.checked_add_signed(dy))
                else {
                    continue;
                };
                let Some(&tile) = rows.get(ny).and_then(|row| row.get(nx)) else {
                    continue;
                };
                if tile == Tile::Wall
                    || (matches!(tile, Tile::Door | Tile::Chest) && !conditional)
                    || tree.parent[ny * width + nx].is_some()
                {
                    continue;
                }
                tree.parent[ny * width + nx] = Some((x, y));
                queue.push_back((nx, ny));
            }
        }
        tree
    }

    /// 判断格位是否可达；先校验两轴范围再做扁平索引，避免坐标溢出。
    pub(super) fn reaches(&self, cell: Cell) -> bool {
        cell.0 < self.width
            && cell.1 < self.height
            && self.parent[cell.1 * self.width + cell.0].is_some()
    }

    /// 回溯起点到格位的路径，含两端；越界或不通时返回空路径。
    pub(super) fn path_to(&self, cell: Cell) -> Vec<Cell> {
        if !self.reaches(cell) {
            return Vec::new();
        }
        let mut path = Vec::new();
        let mut cell = cell;
        while let Some(previous) = self.parent[cell.1 * self.width + cell.0] {
            path.push(cell);
            if previous == cell {
                break;
            }
            cell = previous;
        }
        path.reverse();
        path
    }
}
