//! 两队共用的球权、抛物线与死球。坐标为毫米，球场长轴为 X，球队 0 攻向正 X。
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "MATCH_INVALID";
const PLAY: &str = "MATCH_POSSESSION";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Field {
    Basket {
        inset: i32,
        height: i32,
        hoop: i32,
        arc: i32,
        shot_clock: u16,
    },
    Soccer {
        half_goal: i32,
        height: i32,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub id: u16,
    pub team: u8,
    pub at: [i32; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub length: i32,
    pub width: i32,
    pub radius: i32,
    pub gravity: i32,
    pub ticks: u32,
    pub field: Field,
    pub players: Vec<Player>,
    pub starter: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Tick {
        moves: Vec<(u16, [i16; 2])>,
        contest: Vec<u16>,
        release: Option<(u16, [i16; 3])>,
    },
    Restart {
        player: u16,
    },
}
#[derive(Clone, Debug, Serialize)]
pub enum Ball {
    Held(u16),
    Flight {
        position: [f64; 3],
        velocity: [f64; 3],
        team: u8,
        points: u8,
        offside: Vec<u16>,
    },
    Dead {
        team: u8,
        reason: &'static str,
    },
    End,
}
#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub positions: BTreeMap<u16, [i32; 2]>,
    pub ball: Ball,
    pub score: [u32; 2],
    pub left: u32,
    pub clock: u16,
}
fn unique<T: Ord + Copy>(ids: impl Iterator<Item = T>) -> bool {
    let mut set = BTreeSet::new();
    ids.into_iter().all(|i| set.insert(i))
}
fn team(r: &Rules, id: u16) -> Result<u8> {
    r.players
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.team)
        .ok_or(PLAY)
}
fn timer(r: &Rules) -> u16 {
    if let Field::Basket { shot_clock, .. } = r.field {
        shot_clock
    } else {
        0
    }
}
fn norm(x: i32, z: i32) -> i64 {
    i64::from(x).pow(2) + i64::from(z).pow(2)
}
impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        if !(3000..=200000).contains(&r.length)
            || !(3000..=200000).contains(&r.width)
            || !(10..=250).contains(&r.radius)
            || !(1..=100).contains(&r.gravity)
            || r.ticks == 0
            || !(2..=32).contains(&r.players.len())
            || !unique(r.players.iter().map(|p| p.id))
            || ![0, 1]
                .iter()
                .all(|&t| r.players.iter().any(|p| p.team == t))
            || r.players.iter().any(|p| {
                p.team > 1
                    || !(0..=r.length).contains(&p.at[0])
                    || !(0..=r.width).contains(&p.at[1])
            })
        {
            return Err(BAD);
        }
        match r.field {
            Field::Basket {
                inset,
                height,
                hoop,
                arc,
                shot_clock,
            } if (1..r.length / 2).contains(&inset)
                && (500..=6000).contains(&height)
                && (r.radius + 1..=1000).contains(&hoop)
                && (1..r.length).contains(&arc)
                && shot_clock > 0 => {}
            Field::Soccer { half_goal, height }
                if (r.radius + 1..r.width / 2).contains(&half_goal)
                    && (2 * r.radius + 1..=6000).contains(&height) => {}
            _ => return Err(BAD),
        }
        team(r, r.starter)?;
        Ok(Self {
            positions: r.players.iter().map(|p| (p.id, p.at)).collect(),
            ball: Ball::Held(r.starter),
            score: [0; 2],
            left: r.ticks,
            clock: timer(r),
        })
    }
    fn launch(&mut self, r: &Rules, id: u16, v: [i16; 3]) -> Result<()> {
        if !matches!(self.ball,Ball::Held(p) if p==id)
            || v == [0; 3]
            || v.iter().any(|n| n.unsigned_abs() > 2000)
        {
            return Err(PLAY);
        }
        let t = team(r, id)?;
        let [x, z] = self.positions[&id];
        let mut offside = vec![];
        let (y, points) = match r.field {
            Field::Basket { inset, arc, .. } => {
                let goal = if t == 0 { r.length - inset } else { inset };
                (
                    1500,
                    if norm(x - goal, z - r.width / 2) >= norm(arc, 0) {
                        3
                    } else {
                        2
                    },
                )
            }
            Field::Soccer { .. } => {
                // 越位位置固定在传球瞬间，等队友实际参与这次争抢才吹停。
                let progress = |v: i32| if t == 0 { v } else { r.length - v };
                let mut opponents: Vec<_> = r
                    .players
                    .iter()
                    .filter(|p| p.team != t)
                    .map(|p| progress(self.positions[&p.id][0]))
                    .collect();
                opponents.sort_unstable_by(|a, b| b.cmp(a));
                let limit = opponents
                    .get(1)
                    .copied()
                    .unwrap_or(0)
                    .max(progress(x))
                    .max(r.length / 2);
                offside = r
                    .players
                    .iter()
                    .filter(|p| p.team == t && progress(self.positions[&p.id][0]) > limit)
                    .map(|p| p.id)
                    .collect();
                (r.radius, 1)
            }
        };
        self.ball = Ball::Flight {
            position: [x, y, z].map(f64::from),
            velocity: v.map(f64::from),
            team: t,
            points,
            offside,
        };
        Ok(())
    }
    fn whistle(&mut self, t: u8, reason: &'static str) {
        self.ball = Ball::Dead { team: t, reason }
    }
    fn goal(&mut self, t: u8, value: u8) {
        self.score[t as usize] += u32::from(value);
        self.whistle(1 - t, "score")
    }
    fn fly(&mut self, r: &Rules, contest: &[u16]) -> Result<()> {
        let Ball::Flight {
            position: p,
            mut velocity,
            team: t,
            points,
            offside,
        } = self.ball.clone()
        else {
            return Ok(());
        };
        let radius = f64::from(r.radius);
        let w = f64::from(r.width);
        let l = f64::from(r.length);
        let mut q: [f64; 3] = std::array::from_fn(|i| p[i] + velocity[i]);
        velocity[1] -= f64::from(r.gravity);
        let at = |i: usize, u: f64| p[i] + (q[i] - p[i]) * u;
        // 即使一步飞越整个触发区，也按穿越平面时的位置裁定。篮球必须向下穿圈。
        if let Field::Basket {
            height,
            inset,
            hoop,
            ..
        } = r.field
        {
            let h = f64::from(height);
            if p[1] > h && q[1] <= h {
                let u = (p[1] - h) / (p[1] - q[1]);
                let target = if t == 0 {
                    l - inset as f64
                } else {
                    inset as f64
                };
                if (at(0, u) - target).hypot(at(2, u) - w / 2.) <= f64::from(hoop) - radius {
                    self.goal(t, points);
                    return Ok(());
                }
            }
            if self.left == 0 && q[1] <= h && velocity[1] <= 0. {
                self.ball = Ball::End;
                return Ok(());
            }
        }
        let crossing = |i: usize, end: f64| {
            let bound = if q[i] < -radius {
                -radius
            } else if q[i] > end + radius {
                end + radius
            } else {
                return f64::INFINITY;
            };
            (bound - p[i]) / (q[i] - p[i])
        };
        let (a, b) = (crossing(0, l), crossing(2, w));
        if b.is_finite() && b <= a {
            self.whistle(1 - t, "sideline");
            return Ok(());
        }
        if a.is_finite() {
            if let Field::Soccer { height, half_goal } = r.field {
                let scorer = if q[0] > l { 0 } else { 1 };
                if (at(2, a) - w / 2.).abs() + radius <= f64::from(half_goal)
                    && at(1, a).max(radius) + radius <= f64::from(height)
                {
                    self.goal(scorer, 1);
                } else {
                    self.whistle(1 - t, if scorer == t { "goal_kick" } else { "corner" })
                }
            } else {
                self.whistle(1 - t, "out")
            }
            return Ok(());
        }
        if q[1] <= radius {
            q[1] = radius;
            velocity[1] = (-velocity[1] * 0.45).max(0.);
            if velocity[1] < f64::from(r.gravity) {
                velocity[1] = 0.
            }
            velocity[0] *= 0.93;
            velocity[2] *= 0.93;
        }
        if q[1] <= 2100. && self.left > 0 {
            let best = contest
                .iter()
                .filter_map(|&id| {
                    let pos = self.positions[&id];
                    let d = (q[0] - f64::from(pos[0])).hypot(q[2] - f64::from(pos[1]));
                    (d <= 550.).then_some((d, id))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            if let Some((_, id)) = best {
                if offside.contains(&id) {
                    self.whistle(1 - t, "offside")
                } else {
                    if team(r, id)? != t {
                        self.clock = timer(r)
                    }
                    self.ball = Ball::Held(id)
                }
                return Ok(());
            }
        }
        self.ball = Ball::Flight {
            position: q,
            velocity,
            team: t,
            points,
            offside,
        };
        Ok(())
    }
    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        let Action::Tick {
            moves,
            contest,
            release,
        } = a
        else {
            if let (Action::Restart { player }, Ball::Dead { team: t, .. }) = (a, &self.ball) {
                if team(r, *player)? == *t && self.left > 0 {
                    self.ball = Ball::Held(*player);
                    self.clock = timer(r);
                    return Ok(());
                }
            }
            return Err(PLAY);
        };
        if matches!(self.ball, Ball::Dead { .. } | Ball::End)
            || !unique(moves.iter().map(|m| m.0))
            || !unique(contest.iter().copied())
            || contest.iter().any(|id| !self.positions.contains_key(id))
            || self.left == 0 && (!moves.is_empty() || !contest.is_empty() || release.is_some())
        {
            return Err(PLAY);
        }
        for (id, d) in moves {
            let p = self.positions.get_mut(id).ok_or(PLAY)?;
            if norm(d[0] as i32, d[1] as i32) > norm(250, 0) {
                return Err(PLAY);
            }
            p[0] = (p[0] + i32::from(d[0])).clamp(0, r.length);
            p[1] = (p[1] + i32::from(d[1])).clamp(0, r.width);
        }
        if let Some((id, v)) = *release {
            self.launch(r, id, v)?
        } else if let Ball::Held(id) = self.ball {
            if timer(r) != 0 {
                self.clock = self.clock.saturating_sub(1);
                if self.clock == 0 {
                    self.whistle(1 - team(r, id)?, "shot_clock")
                }
            }
        }
        self.fly(r, contest)?;
        self.left = self.left.saturating_sub(1);
        if self.left == 0
            && !(matches!(r.field, Field::Basket { .. })
                && matches!(self.ball, Ball::Flight { .. }))
        {
            self.ball = Ball::End
        }
        Ok(())
    }
}
