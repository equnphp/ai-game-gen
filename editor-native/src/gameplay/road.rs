//! 分层道路上的单车与步行控制。一个 Tick 是 1/60 秒，长度用毫米，速度用毫米/步。
//! 节点与有向路段使用规则数组下标，坐标只供呈现，不会因投影重合而换层或过线。
use serde::{Deserialize, Serialize};
#[path = "race_rivals.rs"]
mod race_rivals;
#[path = "race_contact.rs"]
mod race_contact;
#[path = "race_dynamics.rs"]
mod race_dynamics;
pub(crate) use race_dynamics::RaceTelemetry;
#[path = "race_cup.rs"]
mod race_cup;
pub(crate) use race_cup::CupStatus;
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap, VecDeque},
    sync::Arc,
};

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "ROAD_RULES";
const BLOCKED: &str = "ROAD_BLOCKED";
const CONTROL: &str = "ROAD_CONTROL";
const ITEM: &str = "ROAD_ITEM";
const OVERFLOW: &str = "ROAD_OVERFLOW";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub position: [i32; 3],
    pub layer: i16,
    pub safe_stop: bool,
    /// 同一节点的道具在本局只生成一次。
    pub boost: Option<Boost>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boost {
    pub ticks: u16,
    pub speed_bonus: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: u16,
    pub to: u16,
    pub cost: u32,
    pub width: u16,
    pub walk: bool,
    pub drive: bool,
    pub ramp: bool,
    /// 抓地为千分比，弯道为维持中心线所需的有符号转向量。
    pub grip: u16,
    pub bend: i16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub spawn: u16,
    pub vehicle: u16,
    pub driving: bool,
    pub pedestrian_width: u16,
    pub walk_speed: u16,
    pub car_width: u16,
    pub max_speed: u16,
    pub acceleration: u16,
    pub brake: u16,
    pub steering: u16,
    /// 依次通过的有向路段，末项为终点线。空表表示普通道路。
    pub checkpoints: Vec<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Route {
        to: u16,
    },
    /// 手动选择下一条有向路段，允许选择同端点、不同代价的支路。
    Take {
        edge: u16,
    },
    Closure {
        edge: u16,
        closed: bool,
    },
    Access {
        node: u16,
        occupied: bool,
        resident: bool,
    },
    Board,
    Exit,
    Walk,
    /// 油门与转向都用 [-1000, 1000]，负油门制动，反向行驶必须有合法反向路段。
    Tick {
        throttle: i16,
        steer: i16,
        drift: bool,
    },
    UseBoost {
        node: u16,
    },
    /// 开局显式记录新版赛车物理与玩家驾驶风格；旧回放没有该动作。
    RacePhysics { driver: u8 },
    // 用同一个动作绑定车型和首段，不能吞掉第一步转向，也不能消耗两个剧情时钟。
    StartRace { edge: u16, driver: u8 },
    /// 新版动力学与选车、首段合为一次已记录动作，不改变历史 StartRace。
    StartRaceV2 { edge: u16, driver: u8 },
    /// 锦标赛与普通比赛分开记录，旧回放不进入分站状态。
    StartCup { edge: u16, driver: u8 },
    NextRound,
    Reset,
}

#[derive(Debug)]
struct Graph {
    outgoing: Vec<Vec<u16>>,
    length: Vec<u32>,
    gate_at: Vec<Option<usize>>,
    reverse: BTreeSet<(u16, u16)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct State {
    // 候选帧共享经校验的只读索引。恢复时由绑定的规则重建。
    #[serde(skip)]
    graph: Arc<Graph>,
    // 对手是固定步的衍生状态，由相同输入回放重建，不改变旧状态的序列化字节。
    #[serde(skip)]
    race: Option<race_rivals::Race>,
    // 新物理由已记录的开局动作恢复，不改变历史帧的序列化字节。
    #[serde(skip)]
    race_physics: Option<u8>,
    #[serde(skip)]
    race_ticked: bool,
    #[serde(skip)]
    race_player_started: bool,
    #[serde(skip)]
    race_dynamics: Option<race_dynamics::Dynamics>,
    #[serde(skip)]
    dynamics_active: bool,
    #[serde(skip)]
    cup: Option<race_cup::Cup>,
    /// 行进中为当前段起点，route 首项和 offset 唯一确定段上位置。
    pub node: u16,
    pub vehicle: u16,
    pub driving: bool,
    pub destination: Option<u16>,
    pub route: VecDeque<u16>,
    pub offset: u32,
    pub speed: u32,
    pub lateral: i32,
    pub slip: i32,
    pub drifting: bool,
    pub closed: BTreeSet<u16>,
    pub occupied: BTreeSet<u16>,
    pub unloaded: BTreeSet<u16>,
    pub laps: u32,
    pub next_gate: usize,
    pub anchor: u16,
    pub held: BTreeSet<u16>,
    pub spent: BTreeSet<u16>,
    pub boost_ticks: u16,
    pub bonus: u16,
}

impl Edge {
    fn fits(&self, r: &Rules, car: bool) -> bool {
        if car {
            self.drive && self.width >= r.car_width && self.bend.unsigned_abs() <= r.steering
        } else {
            self.walk && self.width >= r.pedestrian_width
        }
    }
}

impl Graph {
    fn build(r: &Rules) -> Result<Self> {
        let n = r.nodes.len();
        if !(2..=1024).contains(&n)
            || !(1..=4096).contains(&r.edges.len())
            || r.spawn as usize >= n
            || r.vehicle as usize >= n
            || (r.driving && r.spawn != r.vehicle)
            || (!r.driving && !r.nodes[r.vehicle as usize].safe_stop)
            || [
                r.car_width,
                r.pedestrian_width,
                r.walk_speed,
                r.max_speed,
                r.acceleration,
                r.brake,
            ]
            .contains(&0)
            || !(1..=1000).contains(&r.steering)
            || r.checkpoints.len() == 1
            || r.checkpoints.len() > n
            || r.nodes.iter().any(|v| {
                v.boost
                    .as_ref()
                    .is_some_and(|b| b.ticks == 0 || b.speed_bonus == 0)
            })
        {
            return Err(INVALID);
        }
        let mut graph = Self {
            outgoing: vec![Vec::new(); n],
            length: Vec::with_capacity(r.edges.len()),
            gate_at: vec![None; n],
            reverse: BTreeSet::new(),
        };
        for (id, e) in r.edges.iter().enumerate() {
            let from = r.nodes.get(e.from as usize).ok_or(INVALID)?;
            let to = r.nodes.get(e.to as usize).ok_or(INVALID)?;
            if e.cost == 0
                || e.width == 0
                || (!e.drive && !e.walk)
                || e.ramp != (from.layer != to.layer)
                || !(1..=1000).contains(&e.grip)
                || e.bend.unsigned_abs() > 1000
            {
                return Err(INVALID);
            }
            // 极端坐标差的平方可超过 i64。向上取整，不能让零长度或过长段绕过预算。
            let squared: i128 = (0..3)
                .map(|a| (i128::from(from.position[a]) - i128::from(to.position[a])).pow(2))
                .sum();
            if squared == 0 {
                return Err(INVALID);
            }
            graph
                .length
                .push(u32::try_from((squared - 1).isqrt() + 1).map_err(|_| OVERFLOW)?);
            graph.outgoing[e.from as usize].push(id as u16);
        }
        for (i, &id) in r.checkpoints.iter().enumerate() {
            let e = r.edges.get(id as usize).ok_or(INVALID)?;
            if !e.fits(r, true)
                || graph.gate_at[e.to as usize].replace(i).is_some()
                || graph.reverse.contains(&(e.from, e.to))
                || (i + 1 == r.checkpoints.len() && e.to != r.vehicle)
            {
                return Err(INVALID);
            }
            graph.reverse.insert((e.to, e.from));
        }
        graph.validate_circuit(r)?;
        Ok(graph)
    }

    // 逐段证明从上一个合法锚点能到达下一检查点的入口，不能借逆行或漏点连通。
    // 临时封路和占用只影响运行时改道，不回写作者路网。
    fn validate_circuit(&self, r: &Rules) -> Result<()> {
        let mut start = r.vehicle;
        for &id in &r.checkpoints {
            let gate = &r.edges[id as usize];
            let mut seen = vec![false; r.nodes.len()];
            let mut queue = VecDeque::from([start]);
            seen[start as usize] = true;
            while let Some(node) = queue.pop_front() {
                if node == gate.from {
                    break;
                }
                for &next in &self.outgoing[node as usize] {
                    let e = &r.edges[next as usize];
                    if !seen[e.to as usize]
                        && self.gate_at[e.to as usize].is_none()
                        && !self.reverse.contains(&(e.from, e.to))
                        && e.fits(r, true)
                    {
                        seen[e.to as usize] = true;
                        queue.push_back(e.to);
                    }
                }
            }
            if !seen[gate.from as usize] {
                return Err(INVALID);
            }
            start = gate.to;
        }
        Ok(())
    }
}

impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        let graph = Arc::new(Graph::build(r)?);
        let race = race_rivals::Race::new(r, &graph);
        Ok(Self {
            graph,
            race,
            race_physics: None,
            race_ticked: false,
            race_player_started: false,
            race_dynamics: None,
            dynamics_active: false,
            cup: None,
            node: r.spawn,
            vehicle: r.vehicle,
            driving: r.driving,
            destination: None,
            route: VecDeque::new(),
            offset: 0,
            speed: 0,
            lateral: 0,
            slip: 0,
            drifting: false,
            closed: BTreeSet::new(),
            occupied: BTreeSet::new(),
            unloaded: BTreeSet::new(),
            laps: 0,
            next_gate: 0,
            anchor: r.vehicle,
            held: BTreeSet::new(),
            spent: BTreeSet::new(),
            boost_ticks: 0,
            bonus: 0,
        })
    }

    fn free(&self, node: u16) -> bool {
        !self.occupied.contains(&node) && !self.unloaded.contains(&node)
    }

    // 正代价 Dijkstra，平局按节点号和规则中的边顺序决定，不能受哈希表枚举顺序影响。
    fn plan(&self, r: &Rules, start: u16, goal: u16) -> Option<VecDeque<u16>> {
        let mut cost = vec![u64::MAX; r.nodes.len()];
        let mut parent = vec![None; r.nodes.len()];
        let mut queue = BinaryHeap::from([Reverse((0u64, start))]);
        cost[start as usize] = 0;
        while let Some(Reverse((d, node))) = queue.pop() {
            if d != cost[node as usize] {
                continue;
            }
            if node == goal {
                let mut path = VecDeque::new();
                let mut cursor = goal;
                while cursor != start {
                    let edge = parent[cursor as usize]?;
                    path.push_front(edge);
                    cursor = r.edges[edge as usize].from;
                }
                return Some(path);
            }
            for &id in &self.graph.outgoing[node as usize] {
                let e = &r.edges[id as usize];
                if self.closed.contains(&id) || !self.free(e.to) || !e.fits(r, self.driving) {
                    continue;
                }
                // 最短简单路径最多 1023 段，每段最多 u32::MAX。
                let next = d + u64::from(e.cost);
                if next < cost[e.to as usize] {
                    cost[e.to as usize] = next;
                    parent[e.to as usize] = Some(id);
                    queue.push(Reverse((next, e.to)));
                }
            }
        }
        None
    }

    fn stop(&mut self) {
        self.speed = 0;
        self.slip = 0;
        self.drifting = false;
    }

    fn replan(&mut self, r: &Rules) {
        let Some(goal) = self.destination else { return };
        // 已在路上时锁定当前段，禁止重算从段首瞬移。后续无路就停在下一安全节点等候。
        let active = self.route.front().copied().filter(|_| self.offset > 0);
        let start = active.map_or(self.node, |id| r.edges[id as usize].to);
        self.route = self.plan(r, start, goal).unwrap_or_default();
        if let Some(id) = active {
            self.route.push_front(id);
        }
        if self.route.is_empty() || !self.free(start) {
            self.stop();
        }
    }

    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        if self.cup.as_ref().is_some_and(|cup| {
            let status = cup.status();
            (status.can_next && !matches!(a, Action::NextRound | Action::Closure { .. } | Action::Access { .. }))
                || (status.finished && !matches!(a, Action::NextRound))
        }) {
            return Err(CONTROL);
        }
        match *a {
            Action::Route { to } => {
                if self.offset != 0 || to == self.node || to as usize >= r.nodes.len() {
                    return Err(CONTROL);
                }
                self.route = self.plan(r, self.node, to).ok_or(BLOCKED)?;
                self.destination = Some(to);
            }
            Action::Take { edge } | Action::StartRace { edge, .. } | Action::StartRaceV2 { edge, .. }
                | Action::StartCup { edge, .. } => {
                let e = r.edges.get(edge as usize).ok_or(INVALID)?;
                if self.offset != 0
                    || e.from != self.node
                    || !e.fits(r, self.driving)
                    || self.closed.contains(&edge)
                    || !self.free(e.to)
                {
                    return Err(BLOCKED);
                }
                if let Action::StartRace { driver, .. } | Action::StartRaceV2 { driver, .. }
                    | Action::StartCup { driver, .. } = *a {
                    if driver > 2 || !self.selecting_car() { return Err(CONTROL); }
                    if matches!(a, Action::StartCup { .. }) && (self.node != r.vehicle || self.laps != 0) {
                        return Err(CONTROL);
                    }
                    self.race_physics = Some(driver);
                    if matches!(a, Action::StartRaceV2 { .. } | Action::StartCup { .. }) {
                        self.race_dynamics = Some(race_dynamics::Dynamics::default());
                        self.dynamics_active = true;
                    }
                    if matches!(a, Action::StartCup { .. }) {
                        self.cup = Some(race_cup::Cup::new(edge, driver));
                    }
                }
                self.route = VecDeque::from([edge]);
                self.destination = Some(e.to);
            }
            Action::Closure { edge, closed } => {
                if edge as usize >= r.edges.len() {
                    return Err(INVALID);
                }
                // 不能在当前车身下关路，等车辆离开后再请求。
                if closed && self.offset != 0 && self.route.front() == Some(&edge) {
                    return Err(BLOCKED);
                }
                if closed {
                    self.closed.insert(edge);
                } else {
                    self.closed.remove(&edge);
                }
                self.replan(r);
            }
            Action::Access {
                node,
                occupied,
                resident,
            } => {
                if node as usize >= r.nodes.len() {
                    return Err(INVALID);
                }
                if !resident && (self.node == node || self.vehicle == node) {
                    return Err(BLOCKED);
                }
                if occupied {
                    self.occupied.insert(node);
                } else {
                    self.occupied.remove(&node);
                }
                if resident {
                    self.unloaded.remove(&node);
                } else {
                    self.unloaded.insert(node);
                }
                self.replan(r);
            }
            Action::Board | Action::Exit => {
                let board = matches!(a, Action::Board);
                if board == self.driving
                    || self.node != self.vehicle
                    || self.offset != 0
                    || self.speed != 0
                    || !r.nodes[self.node as usize].safe_stop
                    || !self.free(self.node)
                {
                    return Err(CONTROL);
                }
                self.driving = board;
                self.route.clear();
                self.destination = None;
            }
            Action::Walk => {
                if self.driving {
                    return Err(CONTROL);
                }
                self.advance(r, u32::from(r.walk_speed), 0, false)?;
            }
            Action::Tick {
                throttle,
                steer,
                drift,
            } => {
                if !self.driving || throttle.unsigned_abs() > 1000 || steer.unsigned_abs() > 1000 {
                    return Err(CONTROL);
                }
                let edge = &r.edges[*self.route.front().ok_or(BLOCKED)? as usize];
                if !self.free(edge.to) {
                    return Err(BLOCKED);
                }
                let mut grip = self.cup_grip(race_grip(edge.grip, drift, self.race_physics));
                let mut corner_cap = u32::MAX;
                if self.dynamics_active && let Some(dynamics) = &mut self.race_dynamics {
                    let base = self.race_physics.map_or(u32::from(r.max_speed), |driver| {
                        u32::from(r.max_speed) * race_contact::profile(driver).3 / 100
                    });
                    corner_cap = dynamics.tick(edge.bend, grip as u16, self.speed, base, throttle < 0);
                    grip = i64::from(dynamics.telemetry().grip);
                }
                let rate = if throttle > 0 {
                    r.acceleration
                } else {
                    r.brake
                };
                let rate = if let Some(driver) = self.race_physics {
                    let (accel, brake, _, _, _) = race_contact::profile(driver);
                    u32::from(rate) * if throttle > 0 { accel } else { brake } / 100
                } else { u32::from(rate) };
                let change = (i64::from(rate) * i64::from(throttle.unsigned_abs()) * grip)
                    .div_euclid(1_000_000)
                    .max(1) as u32;
                // 零油门保留滚动，负油门只制动，不能越过零直接逆行。
                let speed = match throttle.cmp(&0) {
                    std::cmp::Ordering::Greater => {
                        self.speed.checked_add(change).ok_or(OVERFLOW)?
                    }
                    std::cmp::Ordering::Less => self.speed.saturating_sub(change),
                    std::cmp::Ordering::Equal => self.speed,
                };
                let max_speed = self.race_physics.map_or(u32::from(r.max_speed), |driver| {
                    u32::from(r.max_speed) * race_contact::profile(driver).3 / 100
                });
                self.speed = speed.min(max_speed.min(corner_cap) + u32::from(self.bonus));
                if self.speed > 0 {
                    self.advance(r, self.speed, steer, drift)?;
                    self.race_player_started = true;
                } else {
                    self.stop();
                }
                self.race_ticked = true;
                if self.boost_ticks > 0 {
                    self.boost_ticks -= 1;
                    if self.boost_ticks == 0 {
                        self.bonus = 0;
                    }
                }
            }
            Action::UseBoost { node } => {
                if !self.driving || self.boost_ticks != 0 || !self.held.contains(&node) {
                    return Err(ITEM);
                }
                let boost = r.nodes[node as usize].boost.as_ref().ok_or(ITEM)?;
                self.boost_ticks = boost.ticks;
                self.bonus = boost.speed_bonus;
                self.held.remove(&node);
                self.spent.insert(node);
            }
            Action::RacePhysics { driver } => {
                if driver > 2 || self.race.is_none() || self.race_ticked || self.race_physics.is_some() {
                    return Err(CONTROL);
                }
                self.race_physics = Some(driver);
            }
            Action::NextRound => {
                let mut cup = self.cup.clone().ok_or(CONTROL)?;
                if !cup.next() { return Err(CONTROL); }
                // 新站维修并重建比赛；保留已有封路、驻留和消耗，不能用下一站绕过限制。
                let mut next = Self::start(r)?;
                next.closed = self.closed.clone();
                next.occupied = self.occupied.clone();
                next.unloaded = self.unloaded.clone();
                next.held = self.held.clone();
                next.spent = self.spent.clone();
                next.node = r.vehicle;
                next.driving = true;
                if !next.free(r.vehicle) { return Err(BLOCKED); }
                next.apply(r, &Action::StartRaceV2 { edge: cup.edge, driver: cup.driver })?;
                next.cup = Some(cup);
                *self = next;
            }
            Action::Reset => {
                if !self.driving || r.checkpoints.is_empty() || !self.free(self.anchor) {
                    return Err(BLOCKED);
                }
                // 回到最后合法路段的终点，不合成任何进入事件，不恢复已消耗的道具。
                self.node = self.anchor;
                self.vehicle = self.anchor;
                self.offset = 0;
                self.lateral = 0;
                self.destination = None;
                self.route.clear();
                self.stop();
            }
        }
        if let Some(mut race) = self.race.take() {
            // 只有成功提交的驾驶固定步推动其他车辆；菜单与路线命令不偷跑时间。
            race.update(r, self, matches!(a, Action::Tick { .. }),
                matches!(a, Action::Closure { .. } | Action::Access { .. }));
            let damage = race.take_damage();
            if self.dynamics_active && let Some(dynamics) = &mut self.race_dynamics {
                for (i, magnitude) in damage.into_iter().enumerate() {
                    dynamics.impact(i, None, magnitude);
                }
            }
            if let Some((speed, side)) = race.take_player_impact() {
                self.speed = speed;
                if side != 0 && let Some(&id) = self.route.front() {
                    let half = i32::from(r.edges[id as usize].width.saturating_sub(r.car_width)) / 2;
                    self.lateral = (self.lateral + i32::from(side) * (i32::from(r.car_width) / 5).max(1))
                        .clamp(-half, half);
                }
            }
            if matches!(a, Action::Tick { .. }) && self.laps > 0
                && let Some(cup) = &mut self.cup
            {
                cup.settle(race.cup_order());
                // 前两站不触发外部旧 Laps 终章；最终站报告已完成的三圈。
                self.laps = if cup.status().finished { 3 } else { 0 };
            }
            self.race = Some(race);
        }
        Ok(())
    }

    pub(crate) fn standings(&self) -> Option<(usize, usize)> {
        self.race.as_ref().map(race_rivals::Race::standings)
    }

    pub(crate) fn cup_status(&self) -> Option<CupStatus> {
        self.cup.as_ref().map(race_cup::Cup::status)
    }

    fn cup_grip(&self, grip: i64) -> i64 {
        self.cup.as_ref().map_or(grip, |cup| (grip * i64::from(cup.grip_percent()) / 100).max(1))
    }

    pub(crate) fn race_telemetry(&self) -> Option<RaceTelemetry> {
        self.dynamics_active.then(|| self.race_dynamics.as_ref().map(|d| d.telemetry())).flatten()
    }

    pub(crate) fn selecting_car(&self) -> bool {
        self.driving && self.race.is_some() && self.race_physics.is_none()
            && !self.race_ticked && self.route.is_empty()
    }

    pub(crate) fn rival_positions(&self, r: &Rules) -> Vec<[f64; 3]> {
        self.race.as_ref().map_or_else(Vec::new, |race| race.positions(r, &self.graph))
    }

    fn advance(&mut self, r: &Rules, mut distance: u32, steer: i16, drift: bool) -> Result<()> {
        if self.route.is_empty() {
            return Err(BLOCKED);
        }
        // 一步可经过多个短路段，每段按实际通过顺序处理，不只检查最终落点。
        while distance != 0 {
            let Some(&id) = self.route.front() else { break };
            let e = &r.edges[id as usize];
            // 不信任缓存路线。对每一段复核方向、净空、封路和驻留，失败由父会话丢弃候选帧。
            if e.from != self.node
                || !e.fits(r, self.driving)
                || self.closed.contains(&id)
                || !self.free(e.to)
            {
                return Err(BLOCKED);
            }
            let length = self.graph.length[id as usize];
            let mut step = distance.min(length - self.offset);
            distance -= step;
            if self.driving {
                let grip = if self.dynamics_active {
                    self.race_dynamics.as_ref().map_or(self.cup_grip(race_grip(e.grip, drift, self.race_physics)), |d| {
                        self.cup_grip(race_grip(e.grip, drift, self.race_physics)).min(i64::from(d.telemetry().grip))
                    })
                } else { race_grip(e.grip, drift, self.race_physics) };
                let bend = if self.dynamics_active {
                    self.race_dynamics.as_ref().map_or(e.bend, |d| d.telemetry().curve)
                } else { e.bend };
                let demand = i64::from(steer) * i64::from(r.steering) / 1000 - i64::from(bend);
                // 相对中心线的横向速度按抓地追随转向。漂移降低响应，保留先前的侧滑。
                let slip = (i64::from(self.slip) * (1000 - grip) + demand * grip) / 1000;
                self.slip = slip as i32;
                self.drifting = drift && slip != 0;
                let limit = i64::from(e.width - r.car_width) / 2;
                let previous = i64::from(self.lateral).clamp(-limit, limit);
                let offset = previous + slip * i64::from(step) / 1000;
                self.lateral = offset.clamp(-limit, limit) as i32;
                if offset.abs() > limit {
                    // 只推进到首次碰到路缘的位置，不能把余量带过检查点。越界必有非零侧滑。
                    let available = limit - previous * slip.signum();
                    step = step.min((available * 1000 / slip.abs()) as u32);
                    if self.dynamics_active && let Some(dynamics) = &mut self.race_dynamics {
                        dynamics.impact(0, None, self.speed);
                    }
                    self.stop();
                    distance = 0;
                }
                if let Some(driver) = self.race_physics
                    && self.race_player_started
                    && let Some(hit) = self.race.as_ref().and_then(|race| {
                        let valid = |next: u16| {
                            let edge = &r.edges[next as usize];
                            !self.closed.contains(&next) && edge.fits(r, true) && self.free(edge.to)
                                && race_contact::connected(r, id, next)
                        };
                        let next = if let Some(&next) = self.route.get(1) {
                            valid(next).then_some(next)
                        } else {
                            // 单段手动导航停在节点时，只在唯一合法直行后继存在时检查其车尾。
                            let mut choices = self.graph.outgoing[e.to as usize].iter().copied().filter(|&n| valid(n));
                            let first = choices.next();
                            if choices.next().is_none() { first } else { None }
                        };
                        race.player_contact(r, &self.graph, id, self.offset, previous as i32,
                            self.lateral, self.speed, step, driver, next)
                    })
                {
                    // 撞击只改变本次已走距离和接触两车，不代替合法过门事件。
                    step = step.min(hit.distance);
                    self.lateral = if hit.side == 0 {
                        (previous + slip * i64::from(step) / 1000).clamp(-limit, limit) as i32
                    } else {
                        hit.lateral.clamp(-(limit as i32), limit as i32)
                    };
                    if self.dynamics_active && let Some(dynamics) = &mut self.race_dynamics {
                        dynamics.impact(0, Some(hit.other + 1), hit.impulse);
                    }
                    self.speed = hit.speed;
                    if hit.side != 0 { self.slip = 0; }
                    distance = 0;
                    if let Some(race) = &mut self.race { race.hit_rival(r, hit); }
                }
            }
            self.offset += step;
            if self.offset != length {
                break;
            }
            self.route.pop_front();
            self.offset = 0;
            self.node = e.to;
            if self.driving {
                self.vehicle = e.to;
                self.arrive(r, id)?;
                if self.cup.is_some() && self.laps > 0 {
                    // 分站终点立即停表，不能用同一步剩余速度提前进入下一圈。
                    self.route.clear();
                    self.destination = None;
                    self.stop();
                    break;
                }
            }
            if self.destination == Some(e.to) {
                self.destination = None;
            }
            if self.route.is_empty() {
                self.stop();
                self.lateral = 0;
                break;
            }
        }
        Ok(())
    }

    fn arrive(&mut self, r: &Rules, id: u16) -> Result<()> {
        let e = &r.edges[id as usize];
        if r.nodes[e.to as usize].boost.is_some() && !self.spent.contains(&e.to) {
            self.held.insert(e.to);
        }
        // 到达同一节点也要核对入口。逆向过线、漏点或走错入口作废未完成的圈。
        let gate = self.graph.gate_at[e.to as usize];
        if self.graph.reverse.contains(&(e.from, e.to))
            || gate.is_some_and(|i| i != self.next_gate || r.checkpoints[i] != id)
        {
            self.anchor = r.vehicle;
            self.next_gate = 0;
        } else if gate.is_some() {
            self.anchor = e.to;
            self.next_gate += 1;
            if self.next_gate == r.checkpoints.len() {
                self.laps = self.laps.checked_add(1).ok_or(OVERFLOW)?;
                self.next_gate = 0;
            }
        }
        Ok(())
    }

    /// 从段上里程得到三维坐标；换层只在显式坡道末端发生，视觉插值不反写逻辑。
    pub(super) fn position(&self, r: &Rules) -> [f64; 3] {
        let start = r.nodes[self.node as usize].position.map(f64::from);
        let Some(&id) = self.route.front() else {
            return start;
        };
        let end = r.nodes[r.edges[id as usize].to as usize]
            .position
            .map(f64::from);
        let t = f64::from(self.offset) / f64::from(self.graph.length[id as usize]);
        let mut pos = std::array::from_fn(|a| start[a] + (end[a] - start[a]) * t);
        let dx = end[0] - start[0];
        let dz = end[2] - start[2];
        let flat = dx.hypot(dz);
        if flat > 0.0 {
            pos[0] -= f64::from(self.lateral) * dz / flat;
            pos[2] += f64::from(self.lateral) * dx / flat;
        }
        pos
    }
}

fn traction(grip: u16, drift: bool) -> i64 {
    if drift {
        (i64::from(grip) / 2).max(1)
    } else {
        i64::from(grip)
    }
}

fn race_grip(grip: u16, drift: bool, driver: Option<u8>) -> i64 {
    let Some(driver) = driver else { return traction(grip, drift) };
    // 新版漂移保留侧滑但不再直接砍半，驾驶配置再影响抓地响应。
    let grip = i64::from(grip) * i64::from(race_contact::profile(driver).2) / 100;
    (if drift { grip * 65 / 100 } else { grip }).clamp(1, 1000)
}

#[cfg(test)]
pub(super) fn sample() -> (Rules, Action) {
    let mut nodes: Vec<_> = [
        [0, 0, 0],
        [100, 0, 0],
        [100, 0, 100],
        [0, 0, 100],
        [100, -200, 0],
        [100, -200, 100],
    ]
    .into_iter()
    .enumerate()
    .map(|(i, position)| Node {
        position,
        layer: if i >= 4 { -1 } else { 0 },
        safe_stop: i == 0 || i == 2 || i == 3,
        boost: None,
    })
    .collect();
    nodes[1].boost = Some(Boost {
        ticks: 2,
        speed_bonus: 80,
    });
    let edge = |from, to, cost| Edge {
        from,
        to,
        cost,
        width: 3000,
        walk: true,
        drive: true,
        ramp: (from >= 4) != (to >= 4),
        grip: 1000,
        bend: 0,
    };
    let mut edges = vec![
        edge(0, 1, 1),
        edge(1, 2, 1),
        edge(2, 3, 1),
        edge(3, 0, 1),
        edge(0, 4, 2),
        edge(4, 5, 2),
        edge(5, 2, 2),
        edge(1, 0, 1),
        edge(0, 3, 10),
        edge(0, 2, 1),
    ];
    edges[9].width = 900;
    (
        Rules {
            nodes,
            edges,
            spawn: 0,
            vehicle: 0,
            driving: false,
            pedestrian_width: 700,
            walk_speed: 200,
            car_width: 1800,
            max_speed: 120,
            acceleration: 40,
            brake: 20,
            steering: 1000,
            checkpoints: vec![0, 3],
        },
        Action::Board,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAS: Action = Action::Tick {
        throttle: 1000,
        steer: 0,
        drift: false,
    };

    fn driver(r: &Rules) -> State {
        let mut s = State::start(r).unwrap();
        s.apply(r, &Action::Board).unwrap();
        s
    }

    fn drive(s: &mut State, r: &Rules, to: u16) {
        s.apply(r, &Action::Route { to }).unwrap();
        for _ in 0..32 {
            s.apply(r, &GAS).unwrap();
            if s.destination.is_none() {
                assert_eq!(s.node, to);
                return;
            }
        }
        panic!("车辆未在预期步数内到达");
    }

    #[test]
    fn cheaper_path_then_bridge_detour_and_wait_for_loading() {
        let (r, _) = sample();
        let mut s = driver(&r);
        s.apply(&r, &Action::Route { to: 3 }).unwrap();
        assert_eq!(s.route, [0, 1, 2]);
        s.apply(
            &r,
            &Action::Closure {
                edge: 0,
                closed: true,
            },
        )
        .unwrap();
        assert_eq!(s.route, [4, 5, 6, 2]);
        s.apply(
            &r,
            &Action::Closure {
                edge: 8,
                closed: true,
            },
        )
        .unwrap();
        s.apply(
            &r,
            &Action::Access {
                node: 4,
                occupied: false,
                resident: false,
            },
        )
        .unwrap();
        assert!(s.route.is_empty());
        assert_eq!(s.apply(&r, &GAS), Err(BLOCKED));
        assert_eq!(s.node, 0);
        s.apply(
            &r,
            &Action::Access {
                node: 4,
                occupied: false,
                resident: true,
            },
        )
        .unwrap();
        assert_eq!(s.route, [4, 5, 6, 2]);
        s.apply(&r, &GAS).unwrap();
        assert!(s.position(&r)[1] < 0.0);
        assert_eq!(
            s.apply(
                &r,
                &Action::Closure {
                    edge: 4,
                    closed: true
                }
            ),
            Err(BLOCKED)
        );
        s.apply(
            &r,
            &Action::Access {
                node: 4,
                occupied: true,
                resident: true,
            },
        )
        .unwrap();
        let before = s.position(&r);
        assert_eq!(s.apply(&r, &GAS), Err(BLOCKED));
        assert_eq!(s.position(&r), before);
    }

    #[test]
    fn fast_vehicle_cannot_cross_new_closure_or_occupied_node() {
        let (mut r, _) = sample();
        r.max_speed = 1000;
        r.acceleration = 300;
        for block in [
            Action::Closure {
                edge: 1,
                closed: true,
            },
            Action::Access {
                node: 2,
                occupied: true,
                resident: true,
            },
            Action::Access {
                node: 2,
                occupied: false,
                resident: false,
            },
        ] {
            let mut s = driver(&r);
            s.apply(&r, &Action::Route { to: 3 }).unwrap();
            s.apply(
                &r,
                &Action::Tick {
                    throttle: 100,
                    steer: 0,
                    drift: false,
                },
            )
            .unwrap();
            assert_eq!((s.node, s.offset), (0, 30));
            s.apply(&r, &block).unwrap();
            assert_eq!(s.route.get(1), Some(&7));
            assert!(!s.route.contains(&1));
            s.apply(&r, &GAS).unwrap();
            // 第一段已进入，下一路口只能经 1→0 退出，不能穿进 2。
            assert!(!s.route.contains(&1));
            assert_ne!(s.node, 2);
            assert_ne!(s.vehicle, 2);
            assert_eq!(s.next_gate, 0);
        }
    }

    #[test]
    fn parking_requires_stationary_driver_and_free_legal_stop() {
        let (r, _) = sample();
        let mut s = driver(&r);
        assert_eq!(s.apply(&r, &Action::Board), Err(CONTROL));
        s.apply(&r, &Action::Route { to: 1 }).unwrap();
        s.apply(&r, &GAS).unwrap();
        assert_eq!(s.apply(&r, &Action::Exit), Err(CONTROL));
        s.apply(&r, &GAS).unwrap();
        assert_eq!(s.node, 1);
        assert_eq!(s.apply(&r, &Action::Exit), Err(CONTROL));
        drive(&mut s, &r, 2);
        s.apply(
            &r,
            &Action::Access {
                node: 2,
                occupied: true,
                resident: true,
            },
        )
        .unwrap();
        assert_eq!(s.apply(&r, &Action::Exit), Err(CONTROL));
        s.apply(
            &r,
            &Action::Access {
                node: 2,
                occupied: false,
                resident: true,
            },
        )
        .unwrap();
        s.apply(&r, &Action::Exit).unwrap();
        s.apply(&r, &Action::Route { to: 3 }).unwrap();
        s.apply(&r, &Action::Walk).unwrap();
        assert_eq!((s.node, s.vehicle), (3, 2));
        assert_eq!(s.apply(&r, &Action::Board), Err(CONTROL));
        assert_eq!(s.apply(&r, &GAS), Err(CONTROL));
    }

    #[test]
    fn foot_path_cannot_advance_race_or_move_car() {
        let (r, _) = sample();
        let mut s = State::start(&r).unwrap();
        s.apply(&r, &Action::Route { to: 2 }).unwrap();
        assert_eq!(s.route, [9]);
        s.apply(&r, &Action::Walk).unwrap();
        s.apply(&r, &Action::Route { to: 0 }).unwrap();
        s.apply(&r, &Action::Walk).unwrap();
        assert_eq!((s.laps, s.next_gate, s.vehicle), (0, 0, 0));
        s.apply(&r, &Action::Board).unwrap();
        assert_eq!(s.apply(&r, &Action::Walk), Err(CONTROL));
    }

    #[test]
    fn traction_drift_braking_and_lateral_boundary() {
        let (mut r, _) = sample();
        let steer = Action::Tick {
            throttle: 1000,
            steer: 1000,
            drift: false,
        };
        let mut s = driver(&r);
        s.apply(&r, &Action::Route { to: 2 }).unwrap();
        let mut drifting = s.clone();
        s.apply(&r, &steer).unwrap();
        assert_eq!((s.offset, s.speed, s.lateral), (40, 40, 40));
        drifting
            .apply(
                &r,
                &Action::Tick {
                    throttle: 1000,
                    steer: 1000,
                    drift: true,
                },
            )
            .unwrap();
        assert!(drifting.drifting);
        assert_eq!((drifting.speed, drifting.lateral), (20, 10));
        s.apply(
            &r,
            &Action::Tick {
                throttle: -1000,
                steer: 0,
                drift: false,
            },
        )
        .unwrap();
        assert_eq!((s.speed, s.offset), (20, 60));

        r.edges[0].width = r.car_width + 10;
        r.edges[0].grip = 500;
        let mut narrow = driver(&r);
        narrow.apply(&r, &Action::Route { to: 1 }).unwrap();
        narrow.apply(&r, &steer).unwrap();
        assert_eq!((narrow.speed, narrow.offset, narrow.lateral), (0, 10, 5));
        assert_eq!(
            narrow.apply(
                &r,
                &Action::Tick {
                    throttle: i16::MIN,
                    steer: 0,
                    drift: false
                }
            ),
            Err(CONTROL)
        );
    }

    #[test]
    fn bridge_under_gate_missed_gate_and_reverse_never_score() {
        let (r, _) = sample();
        let mut s = driver(&r);
        drive(&mut s, &r, 1);
        assert_eq!(s.next_gate, 1);
        drive(&mut s, &r, 0);
        assert_eq!((s.next_gate, s.laps), (0, 0));
        s.apply(
            &r,
            &Action::Closure {
                edge: 0,
                closed: true,
            },
        )
        .unwrap();
        drive(&mut s, &r, 4);
        assert_eq!(s.next_gate, 0);
        drive(&mut s, &r, 3);
        drive(&mut s, &r, 0);
        assert_eq!(s.laps, 0);
        s.apply(
            &r,
            &Action::Closure {
                edge: 0,
                closed: false,
            },
        )
        .unwrap();
        drive(&mut s, &r, 3);
        drive(&mut s, &r, 0);
        assert_eq!((s.next_gate, s.laps), (0, 1));
        s.apply(&r, &Action::Reset).unwrap();
        s.apply(
            &r,
            &Action::Closure {
                edge: 0,
                closed: true,
            },
        )
        .unwrap();
        drive(&mut s, &r, 3);
        drive(&mut s, &r, 0);
        assert_eq!(s.laps, 1);
    }

    #[test]
    fn reset_restores_anchor_not_pickup_and_boost_expires() {
        let (r, _) = sample();
        let mut s = driver(&r);
        let use_item = Action::UseBoost { node: 1 };
        assert_eq!(s.apply(&r, &use_item), Err(ITEM));
        drive(&mut s, &r, 2);
        s.apply(&r, &Action::Reset).unwrap();
        assert_eq!((s.node, s.next_gate, s.laps), (1, 1, 0));
        s.apply(&r, &use_item).unwrap();
        assert_eq!(s.apply(&r, &use_item), Err(ITEM));
        drive(&mut s, &r, 0);
        assert_eq!((s.boost_ticks, s.bonus), (0, 0));
        drive(&mut s, &r, 1);
        assert!(s.held.is_empty());
        assert_eq!(s.apply(&r, &use_item), Err(ITEM));
    }

    #[test]
    fn parallel_entrance_does_not_imply_forward_gate_crossing() {
        let (mut r, _) = sample();
        let mut parallel = r.edges[0].clone();
        parallel.cost = 10;
        r.edges.push(parallel);
        let mut s = driver(&r);
        assert_eq!(s.apply(&r, &Action::Take { edge: 3 }), Err(BLOCKED));
        s.apply(&r, &Action::Take { edge: 10 }).unwrap();
        s.apply(&r, &GAS).unwrap();
        s.apply(&r, &GAS).unwrap();
        assert_eq!((s.node, s.next_gate), (1, 0));
        drive(&mut s, &r, 3);
        drive(&mut s, &r, 0);
        assert_eq!(s.laps, 0);
    }

    #[test]
    fn boost_increases_maximum_speed_for_exactly_its_drive_ticks() {
        let (mut r, _) = sample();
        r.max_speed = 20;
        r.acceleration = 40;
        let mut s = driver(&r);
        drive(&mut s, &r, 1);
        s.apply(&r, &Action::UseBoost { node: 1 }).unwrap();
        s.apply(&r, &Action::Route { to: 3 }).unwrap();
        s.apply(&r, &GAS).unwrap();
        assert_eq!((s.speed, s.boost_ticks), (40, 1));
        s.apply(&r, &GAS).unwrap();
        assert_eq!((s.speed, s.boost_ticks), (80, 0));
        s.apply(&r, &GAS).unwrap();
        assert_eq!(s.speed, 20);
    }

    #[test]
    fn racing_physics_is_explicit_and_profiles_change_real_drive() {
        let (mut r, _) = sample();
        r.nodes[1].position = [20000, 0, 0];
        r.driving = true;
        let mut legacy = State::start(&r).unwrap();
        let mut agile = State::start(&r).unwrap();
        let mut stable = State::start(&r).unwrap();
        assert!(legacy.selecting_car());
        assert_eq!(legacy.apply(&r, &Action::RacePhysics { driver: 3 }), Err(CONTROL));
        agile.apply(&r, &Action::RacePhysics { driver: 1 }).unwrap();
        stable.apply(&r, &Action::RacePhysics { driver: 2 }).unwrap();
        assert!(!agile.selecting_car());
        for state in [&mut legacy, &mut agile, &mut stable] {
            state.apply(&r, &Action::Take { edge: 0 }).unwrap();
            state.apply(&r, &GAS).unwrap();
        }
        assert!(agile.speed > legacy.speed && legacy.speed > stable.speed);
        assert!(!legacy.selecting_car());
        assert_eq!(legacy.apply(&r, &Action::RacePhysics { driver: 0 }), Err(CONTROL));
        assert_eq!(agile.apply(&r, &Action::RacePhysics { driver: 2 }), Err(CONTROL));
        assert!(race_grip(1000, true, Some(0)) > traction(1000, true));
        let mut old_drift = State::start(&r).unwrap();
        let mut new_drift = State::start(&r).unwrap();
        new_drift.apply(&r, &Action::RacePhysics { driver: 0 }).unwrap();
        let corner = Action::Tick { throttle: 1000, steer: 500, drift: true };
        for state in [&mut old_drift, &mut new_drift] {
            state.apply(&r, &Action::Take { edge: 0 }).unwrap();
            state.apply(&r, &corner).unwrap();
        }
        assert!(new_drift.drifting && new_drift.speed > old_drift.speed);
        assert!(new_drift.slip > old_drift.slip);
        let old = serde_json::to_value(&legacy).unwrap();
        assert!(old.get("race_physics").is_none() && old.get("race_ticked").is_none());
        r.checkpoints.clear();
        let mut city = State::start(&r).unwrap();
        assert!(!city.selecting_car());
        assert_eq!(city.apply(&r, &Action::RacePhysics { driver: 0 }), Err(CONTROL));
    }

    #[test]
    fn enabled_contact_actions_are_restored_by_real_session_replay() {
        use crate::gameplay::{Action as Input, Frame, Game, Request, Rules as GameRules, View};
        let (mut r, _) = sample();
        r.driving = true;
        r.nodes[1].position = [20000, 0, 0];
        let game = Game {
            project: uuid::Uuid::from_u128(1), snapshot: uuid::Uuid::from_u128(2),
            view: View::Spatial, rules: GameRules::Road(r.clone()),
        };
        let run = uuid::Uuid::from_u128(3);
        let mut session = game.clone().start(run).unwrap();
        for action in [Action::RacePhysics { driver: 1 }, Action::Take { edge: 0 }, GAS, GAS, GAS] {
            session.advance(&Request { expected: session.cursor(), action: Input::Road(action) }).unwrap();
        }
        let saved = session.save().unwrap();
        let restored = game.resume(run, &saved).unwrap();
        let (Frame::Road(original), Frame::Road(replayed)) = (session.frame(), restored.frame()) else { panic!() };
        assert_eq!(serde_json::to_vec(original).unwrap(), serde_json::to_vec(replayed).unwrap());
        assert_eq!(original.race_physics, Some(1));
        assert_eq!(original.rival_positions(&r), replayed.rival_positions(&r));
        assert_eq!(original.standings(), replayed.standings());
        assert_eq!(saved, restored.save().unwrap());
    }

    #[test]
    fn dynamics_requires_versioned_opt_in_and_replays_start_race() {
        use crate::gameplay::{Action as Input, Frame, Game, Request, Rules as GameRules, View};
        let (mut r, _) = sample();
        r.driving = true;
        r.nodes[1].position = [20000, 0, 0];
        r.edges[0].bend = 500;
        let mut old = State::start(&r).unwrap();
        assert_eq!(old.apply(&r, &Action::StartRaceV2 { edge: 0, driver: 3 }), Err(CONTROL));
        old.apply(&r, &Action::StartRace { edge: 0, driver: 1 }).unwrap();
        // 尚在段首时可先通过路段校验，再因已经选择车型而拒绝。
        assert_eq!(old.apply(&r, &Action::StartRaceV2 { edge: 0, driver: 1 }), Err(CONTROL));
        old.apply(&r, &GAS).unwrap();
        assert!(old.race_telemetry().is_none());
        // 已驶入路段时先触发现有路段保护，不改变旧动作的错误优先级。
        assert_eq!(old.apply(&r, &Action::StartRaceV2 { edge: 0, driver: 1 }), Err(BLOCKED));

        let game = Game {
            project: uuid::Uuid::from_u128(11), snapshot: uuid::Uuid::from_u128(12),
            view: View::Spatial, rules: GameRules::Road(r.clone()),
        };
        let run = uuid::Uuid::from_u128(13);
        let mut session = game.clone().start(run).unwrap();
        let corner = Action::Tick { throttle: 1000, steer: 500, drift: false };
        for action in [Action::StartRaceV2 { edge: 0, driver: 1 }, corner.clone(), corner] {
            session.advance(&Request { expected: session.cursor(), action: Input::Road(action) }).unwrap();
        }
        let saved = session.save().unwrap();
        let restored = game.resume(run, &saved).unwrap();
        let (Frame::Road(a), Frame::Road(b)) = (session.frame(), restored.frame()) else { panic!() };
        let telemetry = a.race_telemetry().unwrap();
        assert!(telemetry.curve > 0 && telemetry.grip > 0);
        assert_eq!(a.race_telemetry(), b.race_telemetry());
        assert_eq!(a.rival_positions(&r), b.rival_positions(&r));
        assert_eq!(saved, restored.save().unwrap());
    }

    #[test]
    fn three_round_cup_is_recorded_replayed_and_only_finishes_at_last_lap() {
        use crate::gameplay::{Action as Input, Frame, Game, Request, Rules as GameRules, Session, View};
        fn send(session: &mut Session, action: Action) {
            session.advance(&Request { expected: session.cursor(), action: Input::Road(action) }).unwrap();
        }
        fn road(session: &Session) -> &State {
            let Frame::Road(s) = session.frame() else { panic!("预期赛车帧") };
            s
        }
        let (mut r, _) = sample();
        r.nodes.truncate(4);
        r.edges.truncate(4);
        for (node, position) in r.nodes.iter_mut().zip([
            [0, 0, 0], [20000, 0, 0], [20000, 0, 20000], [0, 0, 20000],
        ]) { node.position = position; }
        for edge in &mut r.edges { edge.width = 10000; }
        r.checkpoints = vec![0, 3];
        r.driving = true;
        r.max_speed = 10000;
        r.acceleration = 10000;
        r.brake = 10000;
        let game = Game {
            project: uuid::Uuid::from_u128(21), snapshot: uuid::Uuid::from_u128(22),
            view: View::Spatial, rules: GameRules::Road(r.clone()),
        };
        let run = uuid::Uuid::from_u128(23);
        let mut session = game.clone().start(run).unwrap();
        send(&mut session, Action::StartCup { edge: 0, driver: 0 });
        for round in 1..=3 {
            if round > 1 {
                let request = Request { expected: session.cursor(), action: Input::Road(Action::NextRound) };
                let first = session.advance(&request).unwrap();
                let duplicate = session.advance(&request).unwrap();
                assert!(!first.duplicate && duplicate.duplicate);
                assert_eq!(first.committed, duplicate.committed);
                assert_eq!(road(&session).cup_status().unwrap().round, round);
                let expected = session.cursor();
                assert_eq!(session.advance(&Request { expected, action: Input::Road(Action::NextRound) }), Err(CONTROL));
                assert_eq!(session.cursor(), expected);
            }
            assert_eq!(road(&session).cup_status().unwrap().round, round);
            for edge in 0..4 {
                if edge > 0 { send(&mut session, Action::Take { edge }); }
                for _ in 0..30 {
                    if road(&session).route.is_empty() { break; }
                    send(&mut session, GAS);
                }
                assert!(road(&session).route.is_empty());
            }
            let state = road(&session);
            let status = state.cup_status().unwrap();
            assert_eq!(status.points.iter().map(|&x| u32::from(x)).sum::<u32>(), u32::from(round) * 22);
            assert_eq!(status.can_next, round < 3);
            assert_eq!(status.finished, round == 3);
            assert_eq!(state.laps, if round == 3 { 3 } else { 0 });
            if round == 1 {
                send(&mut session, Action::Closure { edge: 0, closed: true });
                let expected = session.cursor();
                assert_eq!(session.advance(&Request { expected, action: Input::Road(Action::NextRound) }), Err(BLOCKED));
                assert_eq!(session.cursor(), expected);
                send(&mut session, Action::Closure { edge: 0, closed: false });
            }
        }
        let saved = session.save().unwrap();
        let restored = game.resume(run, &saved).unwrap();
        assert_eq!(road(&session).cup_status(), road(&restored).cup_status());
        assert_eq!(road(&session).race_telemetry(), road(&restored).race_telemetry());
        assert_eq!(saved, restored.save().unwrap());
    }

    #[test]
    fn cup_start_and_next_round_boundaries_preserve_damage_until_service() {
        let (mut r, _) = sample();
        r.driving = true;
        let mut state = State::start(&r).unwrap();
        assert_eq!(state.apply(&r, &Action::NextRound), Err(CONTROL));
        assert_eq!(state.apply(&r, &Action::StartCup { edge: 0, driver: 3 }), Err(CONTROL));
        state.apply(&r, &Action::Closure { edge: 0, closed: true }).unwrap();
        assert_eq!(state.apply(&r, &Action::StartCup { edge: 0, driver: 0 }), Err(BLOCKED));
        state.apply(&r, &Action::Closure { edge: 0, closed: false }).unwrap();
        state.apply(&r, &Action::StartCup { edge: 0, driver: 0 }).unwrap();
        assert_eq!(state.apply(&r, &Action::StartCup { edge: 0, driver: 0 }), Err(CONTROL));
        assert_eq!(state.apply(&r, &Action::NextRound), Err(CONTROL));

        // 合成已验证的碰撞结果，确认普通封路和重置不是维修入口。
        state.race_dynamics.as_mut().unwrap().impact(0, Some(1), 100);
        let damaged = state.race_telemetry().unwrap().damage;
        assert!(damaged[0] > 0 && damaged[1] > 0);
        state.apply(&r, &Action::Closure { edge: 1, closed: true }).unwrap();
        assert_eq!(state.race_telemetry().unwrap().damage, damaged);
        state.apply(&r, &Action::Reset).unwrap();
        assert_eq!(state.race_telemetry().unwrap().damage, damaged);
        assert_eq!(state.cup_status().unwrap().round, 1);

        // 只有已结算分站后才能维修、进入新站；失败和重复均不推进。
        state.cup.as_mut().unwrap().settle([0, 1, 2, 3]);
        state.apply(&r, &Action::NextRound).unwrap();
        assert_eq!(state.cup_status().unwrap().round, 2);
        assert_eq!(state.race_telemetry().unwrap().damage, [0; 4]);
        assert!(state.closed.contains(&1));
        assert_eq!(state.apply(&r, &Action::NextRound), Err(CONTROL));
        state.cup.as_mut().unwrap().settle([1, 0, 2, 3]);
        state.apply(&r, &Action::NextRound).unwrap();
        assert_eq!(state.cup_status().unwrap().round, 3);
        state.cup.as_mut().unwrap().settle([2, 1, 0, 3]);
        assert!(state.cup_status().unwrap().finished);
        assert_eq!(state.apply(&r, &Action::NextRound), Err(CONTROL));
    }

    #[test]
    fn malformed_edges_gate_order_and_overflow_are_rejected() {
        let (r, _) = sample();
        let mut bad = r.clone();
        bad.edges[4].ramp = false;
        assert!(matches!(State::start(&bad), Err(INVALID)));
        bad = r.clone();
        bad.edges[1].to = u16::MAX;
        assert!(matches!(State::start(&bad), Err(INVALID)));
        bad = r.clone();
        bad.checkpoints = vec![0, 0, 3];
        assert!(matches!(State::start(&bad), Err(INVALID)));
        bad = r.clone();
        bad.edges[1].drive = false;
        assert!(matches!(State::start(&bad), Err(INVALID)));
        bad = r.clone();
        bad.nodes[0].position = [i32::MIN; 3];
        bad.nodes[1].position = [i32::MAX; 3];
        assert!(matches!(State::start(&bad), Err(OVERFLOW)));
        let mut s = driver(&r);
        drive(&mut s, &r, 3);
        s.laps = u32::MAX;
        s.apply(&r, &Action::Route { to: 0 }).unwrap();
        s.apply(&r, &GAS).unwrap();
        assert_eq!(s.apply(&r, &GAS), Err(OVERFLOW));
    }
}
