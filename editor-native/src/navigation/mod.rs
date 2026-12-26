//! RPG 点地移动与 FPS 追击复用基础寻路。路线跟随器不读取时钟；暂停、重开由世界控制。
pub mod grid;
use grid::{Access, Cell, MAX_STATES, route, search};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Travel {
    Idle,
    Moving,
    Arrived,
    Adjacent,
    Blocked,
}
pub struct Walker {
    size: Cell,
    costs: Vec<u8>,
    diagonal: bool,
    access: Vec<Access>,
    keyed: bool,
    current: Cell,
    returning_from: Option<Cell>,
    goal: Option<Cell>,
    path: Vec<Cell>,
    next: usize,
    fraction: f32,
    interaction: bool,
    pub state: Travel,
}
impl Walker {
    pub fn new(size: Cell, costs: Vec<u8>, spawn: Cell, diagonal: bool) -> Option<Self> {
        route(size.0, size.1, &costs, spawn, spawn, diagonal)?;
        Some(Self {
            size,
            costs,
            diagonal,
            access: Vec::new(),
            keyed: false,
            current: spawn,
            returning_from: None,
            goal: None,
            path: vec![spawn],
            next: 1,
            fraction: 0.,
            interaction: false,
            state: Travel::Idle,
        })
    }
    /// 由玩法显式启用通用钥匙规则。只在真实走到钥匙格时获得能力，规划和取消都不会先行拾取。
    pub fn with_access(mut self, access: Vec<Access>) -> Option<Self> {
        if access.len() != self.costs.len() || access.len() > MAX_STATES / 2 || self.goal.is_some()
        {
            return None;
        }
        let start = self.current.1 * self.size.0 + self.current.0;
        if access[start] == Access::Locked {
            return None;
        }
        self.keyed = access[start] == Access::Key;
        self.access = access;
        Some(self)
    }
    pub fn has_key(&self) -> bool {
        self.keyed
    }
    pub fn cell(&self) -> Cell {
        self.current
    }
    pub fn segment(&self) -> (Cell, Cell, f32) {
        (
            self.returning_from.unwrap_or(self.current),
            self.path.get(self.next).copied().unwrap_or(self.current),
            self.fraction,
        )
    }
    pub fn remaining(&self) -> &[Cell] {
        &self.path[self.next..]
    }
    pub fn cancel(&mut self) {
        self.returning_from = None;
        self.goal = None;
        self.state = Travel::Idle;
        self.path.clear();
        self.path.push(self.current);
        self.next = 1;
        self.fraction = 0.;
    }
    // 交互对象（箱、门）不可直接站立。只到代价最低的相邻可站格，不伪造已经开门或到达物体。
    pub fn walk_to(&mut self, goal: Cell, interaction: bool) -> Travel {
        let (from, to, t) = self.segment();
        let (partial, progress) = if self.returning_from.is_some() {
            (from, 1. - t)
        } else {
            (to, t)
        };
        self.cancel();
        self.interaction = interaction;
        let (w, h) = self.size;
        let (x, y) = goal;
        self.state = Travel::Blocked;
        // 无路径也保留当前的连续位置。退回到已提交格心后仍报告阻挡，不触发到达和拾取。
        if progress > 0. {
            self.returning_from = Some(partial);
            self.next = 0;
            self.fraction = 1. - progress;
        }
        if x >= w || y >= h {
            return self.state;
        }
        let solve = |p| {
            search(
                self.size,
                &self.costs,
                self.current,
                p,
                self.diagonal,
                &self.access,
                self.keyed,
            )
        };
        let planned = if interaction {
            [
                (x.wrapping_sub(1), y),
                (x, y.wrapping_sub(1)),
                (x + 1, y),
                (x, y + 1),
            ]
            .into_iter()
            .filter_map(solve)
            .min_by_key(|p| {
                p.windows(2)
                    .map(|s| {
                        let (u, v) = s[1];
                        (if s[0].0 != u && s[0].1 != v { 14 } else { 10 })
                            * self.costs[v * w + u] as usize
                    })
                    .sum::<usize>()
            })
        } else {
            solve(goal)
        };
        if let Some(path) = planned {
            self.path = path;
            self.goal = Some(goal);
            self.returning_from = None;
            self.next = 1;
            // 同方向改点保留已走距离。转弯时沿已走的线段退回上一个格心，
            // 不能瞬移、斜切墙角，或把尚未走到的钥匙格当作到达。
            if progress > 0. {
                if self.path.get(1) == Some(&partial) {
                    self.fraction = progress;
                } else {
                    self.returning_from = Some(partial);
                    self.next = 0;
                    self.fraction = 1. - progress;
                }
            }
            self.state = if self.next < self.path.len() {
                Travel::Moving
            } else if interaction {
                Travel::Adjacent
            } else {
                Travel::Arrived
            };
        }
        self.state
    }
    // 动态碰撞变化时废弃旧路线，不能沿旧路线跨过刚关的门。
    pub fn change(&mut self, p: Cell, cost: u8) -> bool {
        if p.0 >= self.size.0 || p.1 >= self.size.1 || p == self.current && cost == 0 {
            return false;
        }
        let i = p.1 * self.size.0 + p.0;
        if self.costs[i] != cost {
            self.costs[i] = cost;
            if self.state == Travel::Moving
                && let Some(g) = self.goal
            {
                self.walk_to(g, self.interaction);
            }
        }
        true
    }
    pub fn advance(&mut self, mut distance: f32) -> Travel {
        if !distance.is_finite() || distance <= 0. {
            return self.state;
        }
        while (self.state == Travel::Moving || self.returning_from.is_some()) && distance > 0. {
            let (from, target, _) = self.segment();
            let length = if from.0 != target.0 && from.1 != target.1 {
                std::f32::consts::SQRT_2
            } else {
                1.
            };
            let left = length * (1. - self.fraction);
            if distance < left {
                self.fraction += distance / length;
                break;
            }
            distance -= left;
            self.current = target;
            self.returning_from = None;
            if self.state == Travel::Blocked {
                self.next = self.path.len();
                self.fraction = 0.;
                break;
            }
            self.keyed |= self.access.get(target.1 * self.size.0 + target.0) == Some(&Access::Key);
            self.next += 1;
            self.fraction = 0.;
            if self.next == self.path.len() {
                self.state = if self.interaction {
                    Travel::Adjacent
                } else {
                    Travel::Arrived
                }
            }
        }
        self.state
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detour_and_stop() {
        let mut p = Walker::new((4, 2), vec![1; 8], (0, 0), false).unwrap();
        assert_eq!(p.walk_to((3, 0), false), Travel::Moving);
        p.advance(1.);
        p.change((2, 0), 0);
        assert_eq!(p.segment().1, (1, 1));
        p.change((2, 1), 0);
        assert_eq!(p.advance(100.), Travel::Blocked);
        assert_eq!(p.cell(), (1, 0));
        p.change((2, 1), 1);
        p.walk_to((3, 0), false);
        assert_eq!(p.advance(10.), Travel::Arrived);
        assert_eq!(p.cell(), (3, 0));
        p.walk_to((1, 1), false);
        p.cancel();
        assert_eq!(p.advance(10.), Travel::Idle);
    }
    #[test]
    fn interaction_and_speed() {
        let mut p = Walker::new((3, 2), vec![1, 1, 0, 1, 1, 1], (0, 0), true).unwrap();
        p.walk_to((1, 1), false);
        assert_eq!(p.advance(1.), Travel::Moving);
        assert_eq!(p.advance(0.42), Travel::Arrived);
        p.walk_to((2, 0), true);
        assert_eq!(p.advance(3.), Travel::Adjacent);
        assert_ne!(p.cell(), (2, 0));
        assert_eq!(p.walk_to((2, 0), false), Travel::Blocked);
    }

    #[test]
    fn retrieve_before_unlock_and_revisit() {
        use Access::*;
        // K.S.D.E 在一条直线上，路线须折返经过 S。中途改目标不会偷偷取得钥匙。
        let mut p = Walker::new((7, 1), vec![1; 7], (2, 0), false)
            .unwrap()
            .with_access(vec![Key, Open, Open, Open, Locked, Open, Open])
            .unwrap();
        assert_eq!(p.walk_to((6, 0), false), Travel::Moving);
        assert_eq!(
            p.remaining(),
            &[
                (1, 0),
                (0, 0),
                (1, 0),
                (2, 0),
                (3, 0),
                (4, 0),
                (5, 0),
                (6, 0)
            ]
        );
        p.advance(1.5);
        p.walk_to((3, 0), false);
        p.advance(5.);
        assert!(!p.has_key());
        p.walk_to((6, 0), false);
        p.advance(3.);
        assert!(p.has_key());
        p.change((4, 0), 0);
        assert_eq!(p.advance(10.), Travel::Blocked);
        assert_eq!(p.cell(), (0, 0));
        p.change((4, 0), 1);
        p.walk_to((6, 0), false);
        assert_eq!(p.advance(6.), Travel::Arrived);
    }
    #[test]
    fn cannot_collect_behind_a_lock_or_cut_corner() {
        use Access::*;
        let mut p = Walker::new((2, 2), vec![1; 4], (0, 0), true)
            .unwrap()
            .with_access(vec![Open, Locked, Locked, Key])
            .unwrap();
        assert_eq!(p.walk_to((1, 1), false), Travel::Blocked);
        assert_eq!(p.walk_to((0, 1), true), Travel::Adjacent);
        assert!(!p.has_key());
    }
    #[test]
    fn choose_cheapest_complete_trip() {
        use Access::*;
        let mut p = Walker::new((7, 1), vec![1; 7], (1, 0), false)
            .unwrap()
            .with_access(vec![Key, Open, Open, Key, Locked, Open, Open])
            .unwrap();
        p.walk_to((6, 0), false);
        assert_eq!(p.remaining().len(), 5);
        p.advance(5.);
        assert!(p.has_key());
        assert_eq!(p.cell(), (6, 0));
    }

    #[test]
    fn retarget_does_not_teleport_or_claim_key() {
        use Access::*;
        let mut w = Walker::new((3, 2), vec![1; 6], (0, 0), false)
            .unwrap()
            .with_access(vec![Open, Key, Open, Open, Open, Open])
            .unwrap();
        w.walk_to((2, 0), false);
        w.advance(0.75);
        w.walk_to((1, 0), false);
        assert_eq!(w.segment(), ((0, 0), (1, 0), 0.75));
        w.walk_to((0, 1), false);
        assert_eq!(w.segment(), ((1, 0), (0, 0), 0.25));
        w.advance(0.25);
        w.walk_to((1, 0), false);
        assert_eq!(w.segment(), ((0, 0), (1, 0), 0.5));
        w.walk_to((0, 0), false);
        assert_eq!(w.advance(0.5), Travel::Arrived);
        assert!(!w.has_key());
        w.walk_to((0, 1), false);
        assert_eq!(w.advance(1.), Travel::Arrived);
    }
    #[test]
    fn replan_same_first_edge_keeps_progress() {
        let mut w = Walker::new((4, 2), vec![1; 8], (0, 0), false).unwrap();
        w.walk_to((3, 0), false);
        w.advance(0.5);
        w.change((3, 1), 0);
        assert_eq!(w.segment(), ((0, 0), (1, 0), 0.5));
        w.change((1, 0), 0);
        assert_eq!(w.remaining()[..2], [(0, 0), (0, 1)]);
        assert_eq!(w.advance(0.5), Travel::Moving);
        assert_eq!(w.cell(), (0, 0));
        assert_eq!(w.advance(10.), Travel::Arrived);
    }
}

#[cfg(test)]
#[path = "route_oracle_tests.rs"]
mod route_oracle_tests;
