//! 地图规则只读全局整数格。显示视角、帧率、分块淘汰顺序均不参与任务生成。
use super::{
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
// 障碍仅能出现在偶数交点。所有奇数行和列都是连续通路，单格宽路线不截角。
pub fn obstacle(spec: &Spec, x: i32, z: i32) -> bool {
    x % 2 == 0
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
    let rings = (r + 1) / 2;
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
    pub collected: BTreeSet<usize>,
    pub completed: bool,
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
        let (x, z) = cell(p);
        p.iter()
            .any(|v| !v.is_finite() || v.abs() > self.spec.radius as f32)
            || obstacle(&self.spec, x, z)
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
    // 长距离自动寻路按 96 格分段，局部 A* 最多 113×113；下一段在抵达端点时计算。
    pub fn plan(&mut self, dest: Cell) -> bool {
        self.route.clear();
        if !valid(&self.spec, dest) || obstacle(&self.spec, dest.0, dest.1) {
            return false;
        }
        let from = cell(self.state.pos);
        let mut a = from;
        let mut planned = VecDeque::new();
        if distance(self.state.pos, point(a)) > 0.001 {
            planned.push_back(a);
        }
        for _ in 0..=12 {
            if a == dest {
                self.route = planned;
                return true;
            }
            let mut b = (
                a.0 + (dest.0 - a.0).clamp(-96, 96),
                a.1 + (dest.1 - a.1).clamp(-96, 96),
            );
            if obstacle(&self.spec, b.0, b.1) {
                if a.0 != b.0 {
                    b.0 += (a.0 - b.0).signum()
                } else {
                    b.1 += (a.1 - b.1).signum()
                }
            }
            let r = self.spec.bound();
            let x0 = (a.0.min(b.0) - 5).max(-r);
            let z0 = (a.1.min(b.1) - 5).max(-r);
            let x1 = (a.0.max(b.0) + 5).min(r);
            let z1 = (a.1.max(b.1) + 5).min(r);
            let index = |c: Cell| ((c.0 - x0) as usize, (c.1 - z0) as usize);
            let mut costs = Vec::with_capacity(((x1 - x0 + 1) * (z1 - z0 + 1)) as usize);
            for z in z0..=z1 {
                for x in x0..=x1 {
                    costs.push(u8::from(!obstacle(&self.spec, x, z)))
                }
            }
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
            planned.extend(
                path.into_iter()
                    .skip(1)
                    .map(|(x, z)| (x as i32 + x0, z as i32 + z0)),
            );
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
            if distance(at, p) <= speed {
                self.route.pop_front();
            }
        } else {
            delta = [0.; 2]
        }
        let norm = delta[0].hypot(delta[1]).max(1.);
        let mut pos = at;
        for i in 0..2 {
            let mut next = pos;
            next[i] += speed * (delta[i] / norm);
            if !self.blocked(next) {
                pos = next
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
