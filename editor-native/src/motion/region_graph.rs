//! 区域图：面向 2..=4 区世界的确定性无向连通与路线校验；仅依赖 std，构造时拒绝非法输入。

/// 确定性无向区域图（邻接表按升序存储），支持 Clone/Debug/PartialEq/Eq。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionGraph {
    /// 区域数量，限定在 2..=4；adj 为升序邻接表。
    count: usize,
    adj: Vec<Vec<usize>>,
}

impl RegionGraph {
    /// 关联构造函数：校验 count 范围、索引越界、自环、正反重复边与整体连通性。
    pub fn new(count: usize, edges: &[[usize; 2]]) -> Result<Self, &'static str> {
        // 区域数量必须落在 2..=4，否则拒绝。
        if !(2..=4).contains(&count) {
            return Err("count 必须在 2..=4");
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); count];
        for &[a, b] in edges {
            if a >= count || b >= count {
                return Err("边索引越界");
            }
            if a == b {
                return Err("不允许自环");
            }
            // 无向边登记时双向写入，故只查 a→b 即可覆盖正反重复。
            if adj[a].contains(&b) {
                return Err("不允许重复边");
            }
            adj[a].push(b);
            adj[b].push(a);
        }
        for list in &mut adj {
            // 升序排序，保证 neighbors 输出与 BFS 平手判定确定。
            list.sort_unstable();
        }
        // 从 0 号区域出发 BFS，访问数不足 count 即非连通。
        let (mut visited, mut queue, mut head) = (vec![false; count], vec![0usize], 0usize);
        visited[0] = true;
        let mut seen = 1usize;
        while head < queue.len() {
            for &n in &adj[queue[head]] {
                if !visited[n] {
                    visited[n] = true;
                    seen += 1;
                    queue.push(n);
                }
            }
            head += 1;
        }
        if seen != count {
            return Err("图必须连通");
        }
        Ok(Self { count, adj })
    }

    /// 返回 from 的相邻区域（升序）；越界时返回空切片。
    pub fn neighbors(&self, from: usize) -> &[usize] {
        self.adj.get(from).map(Vec::as_slice).unwrap_or(&[])
    }

    /// BFS 最短路线，含两端点；同点单项、越界 None；邻接升序+先发现先入队 ⇒ 平手取字典序最小。
    pub fn path(&self, from: usize, to: usize) -> Option<Vec<usize>> {
        if from >= self.count || to >= self.count {
            return None;
        }
        if from == to {
            return Some(vec![from]);
        }
        // prev 存首次发现时的前驱；order 兼作 BFS 队列，head 为出队指针。
        let mut prev: Vec<Option<usize>> = vec![None; self.count];
        let mut visited = vec![false; self.count];
        let (mut order, mut head) = (vec![from], 0usize);
        visited[from] = true;
        while head < order.len() {
            let cur = order[head];
            head += 1;
            for &n in &self.adj[cur] {
                if visited[n] {
                    continue;
                }
                visited[n] = true;
                prev[n] = Some(cur);
                if n == to {
                    // 命中目标：沿前驱回溯再反转，得到从 from 到 to 的路线。
                    let (mut route, mut node) = (vec![to], to);
                    while let Some(p) = prev[node] {
                        route.push(p);
                        node = p;
                    }
                    route.reverse();
                    return Some(route);
                }
                order.push(n);
            }
        }
        // 构造已保证连通，正常输入不会到达此处，仅作完备兜底。
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn 正例_构造邻接与路线() {
        let g = RegionGraph::new(3, &[[0, 1], [1, 2], [0, 2]]).unwrap();
        assert_eq!(g.neighbors(1), &[0, 2]);
        assert!(g.neighbors(9).is_empty()); // 越界查询为空
        assert_eq!(g.clone(), g); // Clone/PartialEq/Eq
        assert!(format!("{:?}", g).contains("RegionGraph")); // Debug
        let d = RegionGraph::new(4, &[[0, 1], [0, 2], [1, 3], [2, 3]]).unwrap();
        assert_eq!(d.path(0, 0), Some(vec![0])); // 同点单项
        assert_eq!(d.path(0, 3), Some(vec![0, 1, 3])); // 平手取字典序较小
        assert_eq!(d.path(3, 0), Some(vec![3, 1, 0]));
        assert_eq!(d.path(2, 3), Some(vec![2, 3]));
        assert_eq!(d.path(0, 4), None); // 端点越界为 None
        assert_eq!(d.path(9, 0), None);
    }

    #[test]
    fn 负例_非法构造被拒() {
        assert!(RegionGraph::new(1, &[]).is_err()); // count 过小
        assert!(RegionGraph::new(5, &[]).is_err()); // count 过大
        assert!(RegionGraph::new(2, &[[0, 2]]).is_err()); // 边索引越界
        assert!(RegionGraph::new(2, &[[1, 1]]).is_err()); // 自环
        assert!(RegionGraph::new(2, &[[0, 1], [1, 0]]).is_err()); // 正反重复边
        assert!(RegionGraph::new(3, &[[0, 1]]).is_err()); // 非连通
    }
}
