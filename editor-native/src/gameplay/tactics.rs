//! 战棋与队伍回合战。地块由固定地图按角色半径采样，投影视角不参与距离与扣点。
use crate::motion::Space;
#[path = "tactics_counterplay.rs"]
mod counterplay;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap},
};

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "BATTLE_RULES";
const BLOCKED: &str = "BATTLE_BLOCKED";
const TURN: &str = "BATTLE_TURN";
const STALE: &str = "BATTLE_PREVIEW_CHANGED";
const DIR: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub width: u8,
    /// 行主序，0 为不可站立。出口位依次为东、南、西、北。
    pub costs: Vec<u16>,
    pub exits: Vec<u8>,
    pub elevation: Vec<i16>,
    pub units: Vec<Unit>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub id: u16,
    pub team: u8,
    pub cell: u16,
    pub initiative: u8,
    pub hp: u16,
    pub ap: u16,
    pub strike_cost: u16,
    pub reach: u8,
    pub power: u16,
    /// 关系不足时该角色不能出战。0 表示不设条件。
    pub affinity: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Move {
        unit: u16,
        to: u16,
        expected_cost: u16,
    },
    Strike {
        unit: u16,
        target: u16,
    },
    End {
        unit: u16,
    },
}
#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub roster: Vec<Unit>,
    pub turn: u32,
    pub active: u16,
    pub remaining: u16,
    pub winner: Option<u8>,
    pub last_path: Vec<u16>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reach {
    pub cell: u16,
    pub cost: u16,
    pub path: Vec<u16>,
}

impl Rules {
    /// 从普通地图的实际通行体投影，细墙即使未占格心也能挡住整条边。
    pub fn from_space(
        space: &Space,
        radius: u32,
        width: u8,
        costs: Vec<u16>,
        units: Vec<Unit>,
    ) -> Result<Self> {
        let n = costs.len();
        let mut grid = Self {
            width,
            costs,
            exits: vec![0; n],
            elevation: vec![0; n],
            units,
        };
        grid.dimensions()?;
        let point = |c: usize| {
            [
                (c % width as usize) as f64 * 1000. + 500.,
                (c / width as usize) as f64 * 1000. + 500.,
            ]
        };
        for i in 0..n {
            if !space.fit(point(i), radius) {
                grid.costs[i] = 0;
            }
        }
        for i in 0..n {
            if grid.costs[i] == 0 {
                continue;
            }
            for dir in 0..4 {
                if let Some(j) = grid.neighbor(i, dir) {
                    if grid.costs[j] > 0 && space.clear(point(i), point(j), radius) {
                        grid.exits[i] |= 1 << dir;
                    }
                }
            }
        }
        grid.check()?;
        Ok(grid)
    }
    fn dimensions(&self) -> Result<()> {
        let n = self.costs.len();
        if !(1..=128).contains(&self.width)
            || n == 0
            || n > 128 * self.width as usize
            || n % self.width as usize != 0
            || self.exits.len() != n
            || self.elevation.len() != n
        {
            return Err(INVALID);
        }
        Ok(())
    }
    fn check(&self) -> Result<()> {
        self.dimensions()?;
        if !(2..=64).contains(&self.units.len()) || self.exits.iter().any(|&v| v > 15) {
            return Err(INVALID);
        }
        let (mut cells, mut ids, mut teams) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for u in &self.units {
            if u.id == 0
                || !ids.insert(u.id)
                || !cells.insert(u.cell)
                || self.costs.get(u.cell as usize).copied().unwrap_or(0) == 0
                || u.hp == 0
                || u.power == 0
                || u.strike_cost == 0
                || u.strike_cost > u.ap
                || !(1..=32).contains(&u.reach)
            {
                return Err(INVALID);
            }
            teams.insert(u.team);
        }
        if teams.len() < 2 {
            return Err(INVALID);
        }
        Ok(())
    }
    fn neighbor(&self, i: usize, d: usize) -> Option<usize> {
        let w = i32::from(self.width);
        let (dx, dz) = DIR[d];
        let x = i as i32 % w + dx;
        let z = i as i32 / w + dz;
        (x >= 0 && x < w && z >= 0 && z * w + x < self.costs.len() as i32)
            .then_some((z * w + x) as usize)
    }
    // 正反向搜索统一从实际起点算上坡费用，禁止把下坡当作返还行动点。
    fn fee(&self, from: usize, to: usize) -> u32 {
        let rise = i32::from(self.elevation[to]) - i32::from(self.elevation[from]);
        u32::from(self.costs[to]) + rise.max(0) as u32
    }
    fn edge(&self, i: usize, dir: usize) -> Option<usize> {
        if self.exits[i] & (1 << dir) == 0 {
            return None;
        }
        self.neighbor(i, dir).filter(|&j| self.costs[j] != 0)
    }
    /// 射程为四邻域格距。射线穿过格角时，两条侧边都必须通，不能隔墙斜打。
    fn line(&self, a: u16, b: u16, range: u8, occupied: &BTreeSet<u16>) -> bool {
        let w = i32::from(self.width);
        let dx = i32::from(b) % w - i32::from(a) % w;
        let dz = i32::from(b) / w - i32::from(a) / w;
        let (nx, nz) = (dx.abs(), dz.abs());
        if nx + nz > i32::from(range) {
            return false;
        }
        let (mut ix, mut iz, mut at) = (0, 0, usize::from(a));
        let (hx, hz) = (if dx > 0 { 0 } else { 2 }, if dz > 0 { 1 } else { 3 });
        let edge = |at, d| {
            self.edge(at, d)
                .filter(|&v| v == b as usize || !occupied.contains(&(v as u16)))
        };
        while ix < nx || iz < nz {
            let v = (1 + 2 * ix) * nz - (1 + 2 * iz) * nx;
            let next = if v == 0 {
                ix += 1;
                iz += 1;
                let x = edge(at, hx).and_then(|p| edge(p, hz));
                let z = edge(at, hz).and_then(|p| edge(p, hx));
                if x != z {
                    return false;
                }
                x
            } else if v < 0 {
                ix += 1;
                edge(at, hx)
            } else {
                iz += 1;
                edge(at, hz)
            };
            let Some(n) = next else { return false };
            at = n;
        }
        at == b as usize
    }
}

impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        r.check()?;
        let mut roster = r.units.clone();
        roster.sort_by_key(|u| (Reverse(u.initiative), u.id));
        Ok(Self {
            active: roster[0].id,
            remaining: roster[0].ap,
            roster,
            turn: 1,
            winner: None,
            last_path: vec![],
        })
    }
    fn current(&self, unit: u16) -> Result<usize> {
        if self.winner.is_some() || self.active != unit {
            return Err(TURN);
        }
        self.roster
            .iter()
            .position(|u| u.id == unit && u.hp > 0)
            .ok_or(TURN)
    }
    fn occupied(&self) -> BTreeSet<u16> {
        self.roster
            .iter()
            .filter(|u| u.hp > 0)
            .map(|u| u.cell)
            .collect()
    }
    // 正代价 Dijkstra；同费按行主序稳定取第一条路径。只存父指针，避免大图复制整条路径。
    fn search(&self, r: &Rules, unit: u16, stop: Option<u16>) -> Result<(Vec<u32>, Vec<usize>)> {
        let start = self.roster[self.current(unit)?].cell as usize;
        let occupied = self.occupied();
        let mut costs = vec![u32::MAX; r.costs.len()];
        let mut parent = vec![usize::MAX; r.costs.len()];
        let mut queue = BinaryHeap::from([Reverse((0u32, start))]);
        costs[start] = 0;
        while let Some(Reverse((cost, i))) = queue.pop() {
            if cost != costs[i] {
                continue;
            }
            // 正代价保证出堆时路径已确定。单点预演无需再展开整个可达区。
            if stop == Some(i as u16) {
                break;
            }
            for d in 0..4 {
                let Some(j) = r.edge(i, d) else { continue };
                if occupied.contains(&(j as u16)) {
                    continue;
                }
                let candidate = cost + r.fee(i, j);
                if candidate < costs[j] && candidate <= self.remaining as u32 {
                    costs[j] = candidate;
                    parent[j] = i;
                    queue.push(Reverse((candidate, j)))
                }
            }
        }
        Ok((costs, parent))
    }
    pub(super) fn range(&self, r: &Rules, unit: u16) -> Result<Vec<(u16, u16)>> {
        let (costs, _) = self.search(r, unit, None)?;
        Ok(costs
            .into_iter()
            .enumerate()
            .filter(|&(_, c)| c != u32::MAX && c > 0)
            .map(|(i, c)| (i as u16, c as u16))
            .collect())
    }
    pub(super) fn preview(&self, r: &Rules, unit: u16, to: u16) -> Result<Reach> {
        let (costs, parents) = self.search(r, unit, Some(to))?;
        let mut i = to as usize;
        let cost = *costs.get(i).ok_or(BLOCKED)?;
        if cost == u32::MAX || cost == 0 {
            return Err(BLOCKED);
        }
        let mut path = vec![to];
        while parents[i] != usize::MAX {
            i = parents[i];
            path.push(i as u16)
        }
        path.reverse();
        Ok(Reach {
            cell: to,
            cost: cost as u16,
            path,
        })
    }
    fn advance(&mut self, i: usize) -> Result<()> {
        let n = self.roster.len();
        let next = (1..=n)
            .map(|d| &self.roster[(i + d) % n])
            .find(|u| u.hp > 0)
            .ok_or(TURN)?;
        self.active = next.id;
        self.remaining = next.ap;
        self.turn = self.turn.checked_add(1).ok_or(TURN)?;
        Ok(())
    }
    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        let i = self.current(self.active)?;
        match *a {
            Action::Move {
                unit,
                to,
                expected_cost,
            } => {
                let route = self.preview(r, unit, to)?;
                if route.cost != expected_cost {
                    return Err(STALE);
                }
                self.roster[i].cell = to;
                self.last_path = route.path;
                self.remaining -= route.cost;
            }
            Action::Strike { unit, target } => {
                self.current(unit)?;
                let me = &self.roster[i];
                let j = self
                    .roster
                    .iter()
                    .position(|v| v.id == target && v.hp > 0 && v.team != me.team)
                    .ok_or(BLOCKED)?;
                if self.remaining < me.strike_cost
                    || !r.line(me.cell, self.roster[j].cell, me.reach, &self.occupied())
                {
                    return Err(BLOCKED);
                }
                let team = me.team;
                self.last_path.clear();
                self.remaining -= me.strike_cost;
                self.roster[j].hp = self.roster[j].hp.saturating_sub(me.power);
                if self.roster.iter().all(|u| u.hp == 0 || u.team == team) {
                    self.winner = Some(team);
                    self.remaining = 0;
                    return Ok(());
                }
            }
            Action::End { unit } => {
                self.current(unit)?;
                self.last_path.clear();
                return self.advance(i);
            }
        }
        if self.remaining == 0 {
            self.advance(i)?
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tactics_counterplay_tests.rs"]
mod tactics_counterplay_tests;
