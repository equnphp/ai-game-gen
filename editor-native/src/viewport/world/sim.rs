//! 地图规则只读全局整数格。显示视角、帧率、分块淘汰顺序均不参与任务生成。
use super::{
    contact,
    data::{BAD, Result, Spec},
    terrain,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

pub type Cell = (i32, i32);
pub type Point = [f32; 2];
pub const SIDE: i32 = 16;
pub const STEP: f32 = 1. / 60.;
pub fn chunk(p: Point) -> Cell {
    ((p[0] / 16.).floor() as i32, (p[1] / 16.).floor() as i32)
}
pub fn point(c: Cell) -> Point {
    [c.0 as f32, c.1 as f32]
}
pub fn cell(p: Point) -> Cell {
    (p[0].round() as i32, p[1].round() as i32)
}
pub fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
pub fn valid(spec: &Spec, c: Cell) -> bool {
    c.0.unsigned_abs() <= spec.radius as u32 && c.1.unsigned_abs() <= spec.radius as u32
}
/// 先验实际触点，再取整。墙外不到半格的点不能被吸附到墙内，非有限值也不能变成原点。
pub(super) fn ground_target(spec: &Spec, p: Point) -> Option<Cell> {
    if !p
        .iter()
        .all(|v| v.is_finite() && v.abs() <= spec.radius as f32)
    {
        return None;
    }
    let edge = spec.bound() - 1;
    let (x, z) = cell(p);
    Some((x.clamp(-edge, edge), z.clamp(-edge, edge)))
}
// 障碍仅能出现在偶数交点。所有奇数行和列都是连续通路，单格宽路线不截角。
pub fn obstacle(spec: &Spec, x: i32, z: i32) -> bool {
    x.unsigned_abs() < u32::from(spec.radius)
        && z.unsigned_abs() < u32::from(spec.radius)
        && x % 2 == 0
        && z % 2 == 0
        && (x.abs() > 2 || z.abs() > 2)
        && terrain::scatter(spec.seed, x, z, 7)[0] < 0.26
}
fn mix(mut a: u32) -> u32 {
    a ^= a >> 16;
    a = a.wrapping_mul(0x7feb352d);
    a ^= a >> 15;
    a = a.wrapping_mul(0x846ca68b);
    a ^ (a >> 16)
}
fn targets(spec: &Spec) -> Vec<Cell> {
    // 同心方环的四边各自只包含一个角。各环随机起点，首个目标易见，其后跨区探索。
    let mut out = Vec::with_capacity(spec.goal as usize);
    let r = spec.bound();
    // 最外圈矮墙内侧是地图边界。奇数半径不能把目标放在墙上。
    let rings = r / 2;
    let mut used = BTreeSet::new();
    let mut ring = |layer: i32, out: &mut Vec<Cell>, one: bool| {
        let d = layer * 2 - 1;
        let start = (mix(spec.seed ^ (layer as u32).wrapping_mul(61)) % (4 * d) as u32) as i32;
        for n in 0..4 * d {
            let t = (start + n) % (4 * d);
            let u = -d + 2 * (t % d);
            let c = match t / d {
                0 => (u, -d),
                1 => (d, u),
                2 => (-u, d),
                _ => (-d, -u),
            };
            if used.insert(c) {
                out.push(c);
                if one || out.len() == spec.goal as usize {
                    break;
                }
            }
        }
    };
    for i in 0..spec.goal as i32 {
        ring((4 + i * 6).min(rings), &mut out, true);
        if out.len() == spec.goal as usize {
            return out;
        }
    }
    for i in 1..=rings {
        ring(i, &mut out, false);
        if out.len() == spec.goal as usize {
            break;
        }
    }
    out
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub tick: u64,
    pub pos: Point,
    pub heading: f32,
    #[serde(deserialize_with = "read_collected")]
    pub collected: BTreeSet<usize>,
    pub completed: bool,
}
// 先检查存档原序列，直接反序列化成集合会悄悄接受重复、乱序的目标。
fn read_collected<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeSet<usize>, D::Error> {
    let ids = Vec::<usize>::deserialize(d)?;
    if ids.len() > 128 || ids.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(serde::de::Error::custom("WORLD_SAVE_INVALID"));
    }
    Ok(ids.into_iter().collect())
}
impl Default for State {
    fn default() -> Self {
        Self {
            tick: 0,
            pos: [0.; 2],
            heading: std::f32::consts::PI,
            collected: BTreeSet::new(),
            completed: false,
        }
    }
}
// 一次规划复用同一份局部代价格。当前障碍只可能位于偶数交点，奇数走廊整批
// 填为可通行。负坐标按欧几里得余数找起点，分段裁剪不能改变全局格的奇偶性。
const LEG: i32 = 96;
const MARGIN: i32 = 5;
const SEARCH_SIDE: usize = (LEG + 2 * MARGIN + 1) as usize;
fn route_costs(spec: &Spec, (x0, z0): Cell, (x1, z1): Cell, costs: &mut Vec<u8>) {
    let width = (x1 - x0 + 1) as usize;
    let height = (z1 - z0 + 1) as usize;
    debug_assert!(width <= SEARCH_SIDE && height <= SEARCH_SIDE);
    costs.clear();
    costs.resize(width * height, 1);
    for z in ((z0 + z0.rem_euclid(2))..=z1).step_by(2) {
        let row = (z - z0) as usize * width;
        for x in ((x0 + x0.rem_euclid(2))..=x1).step_by(2) {
            if obstacle(spec, x, z) {
                costs[row + (x - x0) as usize] = 0;
            }
        }
    }
}

pub struct Sim {
    pub spec: Spec,
    pub state: State,
    pub goals: Vec<Cell>,
    pub route: VecDeque<Cell>,
    pub moving: bool,
    pub steps: u64,
}
impl Sim {
    pub fn new(spec: Spec, state: State) -> Result<Self> {
        spec.check()?;
        let goals = targets(&spec);
        if goals.len() != spec.goal as usize
            || state.tick > 1 << 54
            || !state.heading.is_finite()
            || !state
                .pos
                .into_iter()
                .all(|v| v.is_finite() && v.abs() <= spec.radius as f32)
            || state.collected.iter().any(|&i| i >= goals.len())
            || state.completed != (state.collected.len() == goals.len())
        {
            return Err(BAD);
        }
        let mut sim = Self {
            spec,
            state,
            goals,
            route: VecDeque::new(),
            moving: false,
            steps: 0,
        };
        if sim.blocked(sim.state.pos) {
            return Err(BAD);
        }
        sim.steps = sim.state.tick;
        Ok(sim)
    }
    pub fn blocked(&self, p: Point) -> bool {
        contact::blocked(&self.spec, p)
    }
    pub fn nearest(&self) -> Option<Cell> {
        self.goals
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.state.collected.contains(i))
            .min_by(|(_, a), (_, b)| {
                distance(point(**a), self.state.pos)
                    .total_cmp(&distance(point(**b), self.state.pos))
            })
            .map(|(_, c)| *c)
    }
    // 从手动位置接入导航。人物可能已贴墙，或已走进树干所在格的可走部分，
    // 不能直接按四舍五入的格心开走，也不能穿过树干接到另一边。
    fn start_cell(&self) -> Option<Cell> {
        let at = self.state.pos;
        let (cx, cz) = cell(at);
        let mut best = None;
        for x in cx - 2..=cx + 2 {
            for z in cz - 2..=cz + 2 {
                let c = (x, z);
                let d = distance(at, point(c));
                if best.is_some_and(|(prior, _)| d >= prior) {
                    continue;
                }
                if contact::clear(&self.spec, at, point(c)) {
                    best = Some((d, c));
                }
            }
        }
        best.map(|(_, c)| c)
    }
    // 长距离按 96 格分段，两侧各留 5 格绕障，局部 A* 最多 107×107。全部验证后一起发布。
    pub fn plan(&mut self, dest: Cell) -> bool {
        self.route.clear();
        if !valid(&self.spec, dest) || self.blocked(point(dest)) {
            return false;
        }
        let Some(from) = self.start_cell() else {
            return false;
        };
        let mut a = from;
        let distance = (dest.0 - from.0).abs().max((dest.1 - from.1).abs());
        let mut planned = VecDeque::with_capacity(distance as usize + 1);
        let side = (distance.min(LEG) + 2 * MARGIN + 1) as usize;
        let mut costs = Vec::with_capacity(side * side);
        if self.state.pos != point(a) {
            planned.push_back(a);
        }
        // 临时路标落在障碍上时只沿本段退一格，每轮最大轴至少推进 LEG-1。
        // 最后保留一次到达检查，段数取决于行程，不和世界半径绑在一起。
        let legs = (distance + LEG - 2) / (LEG - 1);
        for _ in 0..=legs {
            if a == dest {
                self.route = planned;
                return true;
            }
            let mut b = (
                a.0 + (dest.0 - a.0).clamp(-LEG, LEG),
                a.1 + (dest.1 - a.1).clamp(-LEG, LEG),
            );
            if obstacle(&self.spec, b.0, b.1) {
                if a.0 != b.0 {
                    b.0 += (a.0 - b.0).signum()
                } else {
                    b.1 += (a.1 - b.1).signum()
                }
            }
            let r = self.spec.bound() - 1;
            let x0 = (a.0.min(b.0) - MARGIN).max(-r);
            let z0 = (a.1.min(b.1) - MARGIN).max(-r);
            let x1 = (a.0.max(b.0) + MARGIN).min(r);
            let z1 = (a.1.max(b.1) + MARGIN).min(r);
            let index = |c: Cell| ((c.0 - x0) as usize, (c.1 - z0) as usize);
            route_costs(&self.spec, (x0, z0), (x1, z1), &mut costs);
            let Some(path) = crate::navigation::grid::route(
                (x1 - x0 + 1) as usize,
                (z1 - z0 + 1) as usize,
                &costs,
                index(a),
                index(b),
                true,
            ) else {
                return false;
            };
            // 基础网格禁止斜穿，最终路径逐段用角色圆形脚印确认，不能只验证落点。
            let mut prior = a;
            for (x, z) in path.into_iter().skip(1) {
                let next = (x as i32 + x0, z as i32 + z0);
                if !contact::clear(&self.spec, point(prior), point(next)) {
                    return false;
                }
                planned.push_back(next);
                prior = next;
            }
            a = b;
        }
        false
    }
    pub fn step(&mut self, manual: Point) -> bool {
        if self.state.completed || manual.iter().any(|v| !v.is_finite()) {
            return false;
        }
        let at = self.state.pos;
        let mut delta = manual;
        let speed = 5.2 * STEP;
        if manual[0].hypot(manual[1]) > 0.08 {
            self.route.clear();
        } else if let Some(&next) = self.route.front() {
            let p = point(next);
            delta = [(p[0] - at[0]) / speed, (p[1] - at[1]) / speed];
        } else {
            delta = [0.; 2]
        }
        let norm = delta[0].hypot(delta[1]).max(1.);
        let mut pos = contact::slide(&self.spec, at, delta.map(|d| speed * (d / norm)));
        // 到达后才消费路点，避免擦碰提前吞掉当前格。
        if let Some(&next) = self.route.front() {
            if distance(point(next), pos) <= 0.00004 {
                pos = point(next);
                self.route.pop_front();
            } else if pos == at {
                self.route.clear();
            }
        }
        self.moving = distance(pos, at) > 0.00001;
        if self.moving {
            self.steps += 1;
            self.state.heading = (pos[0] - at[0]).atan2(pos[1] - at[1]);
        }
        self.state.pos = pos;
        self.state.tick += 1;
        let prior = self.state.collected.len();
        for (i, &p) in self.goals.iter().enumerate() {
            if distance(point(p), pos) <= 0.84 {
                self.state.collected.insert(i);
            }
        }
        self.state.completed = self.state.collected.len() == self.goals.len();
        self.state.collected.len() != prior
    }
}

#[cfg(test)]
mod tests {
    use super::super::data::{View, fixture};
    use super::*;
    #[test]
    fn segmented_cost_grid_reuses_one_window_and_matches_every_global_cell() {
        let mut w = fixture();
        w.radius = 512;
        let mut costs = Vec::with_capacity(SEARCH_SIDE * SEARCH_SIDE);
        let original = costs.as_ptr();
        for (lo, hi) in [
            ((-511, -510), (-405, -404)),
            ((-16, -19), (14, 16)),
            ((1, 1), (1, 1)),
            ((405, 404), (511, 510)),
        ] {
            route_costs(&w, lo, hi, &mut costs);
            assert_eq!(original, costs.as_ptr());
            assert!(costs.len() <= 107 * 107);
            let mut rows = costs.iter().copied();
            for z in lo.1..=hi.1 {
                for x in lo.0..=hi.0 {
                    assert_eq!(rows.next(), Some(u8::from(!obstacle(&w, x, z))));
                }
            }
            assert_eq!(rows.next(), None);
        }
    }

    #[test]
    fn ground_tap_checks_real_bounds_before_snapping_to_the_interior() {
        let mut w = fixture();
        w.radius = 17;
        assert_eq!(ground_target(&w, [-17., 16.8]), Some((-16, 16)));
        assert_eq!(ground_target(&w, [0.5, -0.5]), Some((1, -1)));
        for v in [-17.01, 17.01, f32::NAN, f32::INFINITY] {
            assert_eq!(ground_target(&w, [v, 2.]), None);
            assert_eq!(ground_target(&w, [2., v]), None);
        }
    }
    #[test]
    fn negative_chunk_edges() {
        assert_eq!(chunk([-0.01, 0.]), (-1, 0));
        assert_eq!(chunk([-16., 16.]), (-1, 1));
        assert_eq!(chunk([-16.1, -0.1]), (-2, -1))
    }
    #[test]
    fn views_share_goals_and_commits() {
        let mut expected = None;
        for view in [View::Flat, View::Iso, View::Third] {
            let mut w = fixture();
            w.view = view;
            let mut g = Sim::new(w, State::default()).unwrap();
            let mut pickups = 0;
            for _ in 0..5 {
                let to = g.nearest().unwrap();
                assert!(g.plan(to));
                for _ in 0..2500 {
                    pickups += usize::from(g.step([0.; 2]));
                    if g.route.is_empty() || g.state.completed {
                        break;
                    }
                }
            }
            assert!(g.state.completed);
            assert_eq!(pickups, 5);
            assert!(!g.step([0.; 2]));
            assert_eq!(expected.get_or_insert(g.state.clone()), &g.state);
        }
    }
    #[test]
    fn dense_map_and_maximum_crossing() {
        let mut w = fixture();
        w.radius = 16;
        w.goal = 128;
        let mut g = Sim::new(w, State::default()).unwrap();
        assert_eq!(g.goals.iter().collect::<BTreeSet<_>>().len(), 128);
        for p in g.goals.clone() {
            assert!(g.plan(p))
        }
        let mut w = fixture();
        w.radius = 512;
        let mut g = Sim::new(
            w,
            State {
                pos: [-511., -511.],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(g.plan((511, 511)));
        assert!(g.route.len() >= 1022);
        for _ in 0..24000 {
            g.step([0.; 2]);
            if g.route.is_empty() {
                break;
            }
        }
        assert!(distance(g.state.pos, [511., 511.]) < 0.001);
    }
    #[test]
    fn invalid_deltas_never_commit() {
        let mut g = Sim::new(fixture(), State::default()).unwrap();
        assert!(!g.step([f32::NAN, 1.]));
        assert_eq!(g.state, State::default());
        assert!(!g.plan((900, 1)));
    }
}
