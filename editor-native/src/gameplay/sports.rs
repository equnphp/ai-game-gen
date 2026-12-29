//! 两队共用的球权、抛物线与死球。坐标为毫米，球场长轴为 X，球队 0 攻向正 X。
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "MATCH_INVALID";
const PLAY: &str = "MATCH_POSSESSION";
/// 与空中接球采用同一毫米尺度。抢断成功后保护新球权 24 个完整比赛步。
const REACH: i32 = 550;
pub(super) const STEAL_LOCK: u32 = 24;

// 三种投影共用的世界毫米尺寸。门框轴线位于底线、±half_goal 和 height 上。
// 篮板从篮圈中心向底线偏移到正面，厚度继续向场外延伸。
pub(crate) const POST_RADIUS: f64 = 60.0;
pub(crate) const BOARD_OFFSET: f64 = 450.0;
pub(crate) const BOARD_THICKNESS: f64 = 40.0;
pub(crate) const BOARD_HALF_WIDTH: f64 = 900.0;
pub(crate) const BOARD_BELOW: f64 = 150.0;
pub(crate) const BOARD_ABOVE: f64 = 900.0;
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
    /// 一步内先执行双方位移，再按真实持球人和距离判定，不上传抢断结果。
    Steal {
        moves: Vec<(u16, [i16; 2])>,
        defender: u16,
        holder: u16,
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
    // 旧指令序列始终为 None，序列化旧帧时保持原有字段和顺序。
    #[serde(skip_serializing_if = "Option::is_none")]
    steal_at: Option<u32>,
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
type Point = [f64; 3];

#[derive(Clone, Copy)]
struct Hit {
    time: f64,
    normal: Point,
    separate_x: f64,
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn along(p: Point, delta: Point, t: f64) -> Point {
    std::array::from_fn(|i| p[i] + delta[i] * t)
}

// 球心到盒子的最近点在每个面、边、角区间内都是线性的，逐段解距离平方的首个入射根。
// 退化为一条线段的盒子加上杆半径即为有限胶囊，篮板边缘也不会出现扩张方盒的假碰撞。
fn sweep(p: Point, delta: Point, lo: Point, hi: Point, radius: f64) -> Option<Hit> {
    let mut cuts = [0.; 8];
    cuts[1] = 1.;
    let mut count = 2;
    for i in 0..3 {
        let end = p[i] + delta[i];
        if p[i].min(end) > hi[i] + radius || p[i].max(end) < lo[i] - radius {
            return None;
        }
        if delta[i] != 0. {
            for edge in [lo[i], hi[i]] {
                let t = (edge - p[i]) / delta[i];
                if t > 0. && t < 1. {
                    cuts[count] = t;
                    count += 1;
                }
            }
        }
    }
    cuts[..count].sort_unstable_by(f64::total_cmp);
    for pair in cuts[..count].windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start == end {
            continue;
        }
        let middle = along(p, delta, (start + end) * 0.5);
        let mut offset = [0.; 3];
        let mut speed = [0.; 3];
        for i in 0..3 {
            let nearest = middle[i].clamp(lo[i], hi[i]);
            if middle[i] != nearest {
                offset[i] = p[i] + start * delta[i] - nearest;
                speed[i] = delta[i];
            }
        }
        let inward = -dot(offset, speed);
        if inward <= 0. {
            continue;
        }
        let c = dot(offset, offset) - radius * radius;
        let disc = inward * inward - dot(speed, speed) * c;
        if disc <= 0. {
            continue;
        }
        let time = start + c.max(0.) / (inward + disc.sqrt());
        if time > end {
            continue;
        }
        let at = along(p, delta, time);
        let diff = std::array::from_fn(|i| at[i] - at[i].clamp(lo[i], hi[i]));
        let length = dot(diff, diff).sqrt();
        if length > 0. && dot(diff, delta) < 0. {
            return Some(Hit {
                time,
                normal: diff.map(|x| x / length),
                separate_x: 0.,
            });
        }
    }
    None
}

fn frame_hit(r: &Rules, p: Point, delta: Point) -> Option<Hit> {
    let mut first: Option<Hit> = None;
    let mut test = |lo: Point, hi: Point, extra: f64| {
        let radius = f64::from(r.radius) + extra;
        // 持球人可以走到门柱或矮篮板内。出手时沿长轴退到所在侧的表面，保持高度和横向
        // 瞄准不变。恰在中轴时选场内一侧，浮点接触误差不触发重新定位。
        let d: Point = std::array::from_fn(|i| p[i] - p[i].clamp(lo[i], hi[i]));
        if dot(d, d) + 1e-7 < radius * radius {
            let mid = (lo[0] + hi[0]) * 0.5;
            let positive = p[0] > mid || (p[0] == mid && mid < f64::from(r.length) * 0.5);
            let dx = (radius * radius - d[1] * d[1] - d[2] * d[2]).sqrt();
            let (edge, offset) = if positive { (hi[0], dx) } else { (lo[0], -dx) };
            let separation = edge + offset - p[0];
            if first.is_none_or(|prev| separation.abs() > prev.separate_x.abs()) {
                first = Some(Hit {
                    time: 0.,
                    normal: [offset, d[1], d[2]].map(|x| x / radius),
                    separate_x: separation,
                });
            }
            return;
        }
        if let Some(hit) = sweep(p, delta, lo, hi, radius)
            && first.is_none_or(|prev| hit.time < prev.time)
        {
            first = Some(hit);
        }
    };
    let center = f64::from(r.width) * 0.5;
    for (line, dir) in [(0., 1.), (f64::from(r.length), -1.)] {
        match r.field {
            Field::Soccer { height, half_goal } => {
                let h = f64::from(height);
                let a = center - f64::from(half_goal);
                let b = center + f64::from(half_goal);
                for z in [a, b] {
                    test([line, 0., z], [line, h, z], POST_RADIUS);
                }
                test([line, h, a], [line, h, b], POST_RADIUS);
            }
            Field::Basket { inset, height, .. } => {
                let front = line + dir * (f64::from(inset) - BOARD_OFFSET);
                let back = front - dir * BOARD_THICKNESS;
                let h = f64::from(height);
                test(
                    [front.min(back), h - BOARD_BELOW, center - BOARD_HALF_WIDTH],
                    [front.max(back), h + BOARD_ABOVE, center + BOARD_HALF_WIDTH],
                    0.,
                );
            }
        }
    }
    first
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
            steal_at: None,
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
    // 一次反弹把固定步拆成多段。每段只检查实际到达的区间，首次结算立即停止。
    fn settled(&mut self, r: &Rules, p: Point, q: Point, t: u8, points: u8) -> bool {
        let radius = f64::from(r.radius);
        let w = f64::from(r.width);
        let l = f64::from(r.length);
        let at = |i: usize, u: f64| p[i] + (q[i] - p[i]) * u;
        let crossing = |i: usize, end: f64| {
            // 球刚好压线仍在场内，必须整个球越过该平面。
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
                let goal = if t == 0 {
                    l - f64::from(inset)
                } else {
                    f64::from(inset)
                };
                // 自定义大篮圈可能延伸到板后，只有板前能容纳整球的开口可计分。
                let dx = at(0, u) - goal;
                let toward_board = if t == 0 { dx } else { -dx };
                if u <= a.min(b)
                    && toward_board + radius <= BOARD_OFFSET
                    && dx.hypot(at(2, u) - w / 2.) <= f64::from(hoop) - radius
                {
                    self.goal(t, points);
                    return true;
                }
            }
        }
        if b.is_finite() && b <= a {
            self.whistle(1 - t, "sideline");
            return true;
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
            return true;
        }
        false
    }

    fn fly(&mut self, r: &Rules, contest: &[u16]) -> Result<()> {
        let Ball::Flight {
            position: mut q,
            mut velocity,
            team: t,
            points,
            offside,
        } = self.ball.clone()
        else {
            return Ok(());
        };
        let radius = f64::from(r.radius);
        let mut remaining = 1.;
        let mut landing = None;
        // 场地极窄或同时擦过门框接缝时限制重复接触。达到上限就停在最后一个安全点。
        for _ in 0..8 {
            if remaining <= 0. {
                break;
            }
            let p = q;
            let ground = velocity[1] < 0. && p[1] + velocity[1] * remaining < radius;
            let dt = if ground {
                ((radius - p[1]) / velocity[1]).max(0.)
            } else {
                remaining
            };
            let delta = velocity.map(|v| v * dt);
            let hit = frame_hit(r, p, delta);
            let time = hit.map_or(1., |h| h.time);
            q = along(p, delta, time);
            if self.settled(r, p, q, t, points) {
                return Ok(());
            }
            remaining -= dt * time;
            if let Some(hit) = hit {
                // 只改变法向速度，保留切向速度。接触后同一步仍可打板下穿或从门柱弹入场内。
                let restitution = match r.field {
                    Field::Soccer { .. } => 0.75,
                    Field::Basket { .. } => 0.70,
                };
                // 初始解叠不经过计分面，已朝外离开的球也不再反向。
                q[0] += hit.separate_x;
                if q[0] < -radius || q[0] > f64::from(r.length) + radius {
                    self.whistle(1 - t, "out");
                    return Ok(());
                }
                // 压哨球若垂直落在篮板平顶且无水平速度，后续永远无法再下穿篮圈。
                if self.left == 0
                    && matches!(r.field, Field::Basket { .. })
                    && hit.normal == [0., 1., 0.]
                    && velocity[0] == 0.
                    && velocity[2] == 0.
                {
                    self.ball = Ball::End;
                    return Ok(());
                }
                let inward = dot(velocity, hit.normal).min(0.);
                velocity = along(velocity, hit.normal, -(1. + restitution) * inward);
            } else if ground {
                // 贴地余程只扫水平方向，原有落地回弹和阻尼仍在步末处理一次。
                landing = Some(velocity[1]);
                velocity[1] = 0.;
                q[1] = radius;
            } else {
                break;
            }
        }
        velocity[1] = landing.unwrap_or(velocity[1]) - f64::from(r.gravity);
        if let Field::Basket { height, .. } = r.field
            && self.left == 0
            && q[1] <= f64::from(height)
            && velocity[1] <= 0.
        {
            self.ball = Ball::End;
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
                    (d <= f64::from(REACH)).then_some((d, id))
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
    // 以剩余比赛步为时间基准，暂停、死球等待和读档不会耗掉保护时间。
    pub(super) fn since_steal(&self) -> Option<u32> {
        self.steal_at.map(|at| at.saturating_sub(self.left))
    }

    pub(super) fn steal_ready(&self) -> bool {
        self.since_steal().is_none_or(|age| age >= STEAL_LOCK)
    }

    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        let (moves, contest, release, steal) = match a {
            // 旧 Tick 的 contest 只在飞行球上起作用，不能让旧录像在持球时突然换手。
            Action::Tick {
                moves,
                contest,
                release,
            } => (moves, contest.as_slice(), *release, None),
            Action::Steal {
                moves,
                defender,
                holder,
            } => {
                if self.left == 0
                    || !self.steal_ready()
                    || !matches!(self.ball, Ball::Held(id) if id == *holder)
                    || team(r, *defender)? == team(r, *holder)?
                {
                    return Err(PLAY);
                }
                (moves, &[][..], None, Some((*defender, *holder)))
            }
            Action::Restart { player } => {
                if let Ball::Dead { team: t, .. } = self.ball
                    && self.left > 0
                    && team(r, *player)? == t
                {
                    self.ball = Ball::Held(*player);
                    self.clock = timer(r);
                    return Ok(());
                }
                return Err(PLAY);
            }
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
        // 空抢也正常走完一步，不冻结持球方或进攻时钟。成功时重置新一方的完整进攻时间。
        let recovered = steal.filter(|(defender, holder)| {
            let [x, z] = self.positions[defender];
            let [tx, tz] = self.positions[holder];
            norm(x - tx, z - tz) <= norm(REACH, 0)
        });
        if let Some((id, v)) = release {
            self.launch(r, id, v)?
        } else if let Some((defender, _)) = recovered {
            self.ball = Ball::Held(defender);
            self.clock = timer(r);
            self.steal_at = Some(self.left - 1);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pitch() -> Rules {
        Rules {
            length: 12000,
            width: 6000,
            radius: 110,
            gravity: 10,
            ticks: 600,
            starter: 1,
            field: Field::Soccer {
                half_goal: 1600,
                height: 2200,
            },
            players: vec![
                Player {
                    id: 1,
                    team: 0,
                    at: [3000, 3000],
                },
                Player {
                    id: 2,
                    team: 0,
                    at: [2000, 3000],
                },
                Player {
                    id: 3,
                    team: 1,
                    at: [3651, 3000],
                },
                Player {
                    id: 4,
                    team: 1,
                    at: [5000, 3000],
                },
            ],
        }
    }

    fn flight(r: &Rules, position: Point, velocity: Point, left: u32) -> State {
        let mut s = State::start(r).unwrap();
        s.left = left;
        s.ball = Ball::Flight {
            position,
            velocity,
            team: 0,
            points: 3,
            offside: vec![],
        };
        s.apply(
            r,
            &Action::Tick {
                moves: vec![],
                contest: vec![],
                release: None,
            },
        )
        .unwrap();
        s
    }

    fn court() -> Rules {
        let mut r = pitch();
        r.field = Field::Basket {
            inset: 1000,
            height: 3000,
            hoop: 235,
            arc: 6000,
            shot_clock: 90,
        };
        r
    }

    #[test]
    fn fast_ball_hits_both_posts_and_bar_and_uses_the_remaining_step() {
        let r = pitch();
        for (y, z) in [(800., 1400.), (800., 4600.), (2200., 3000.)] {
            for (x, dir) in [(11000., 1.), (1000., -1.)] {
                let s = flight(&r, [x, y, z], [dir * 2000., 0., 0.], 60);
                let Ball::Flight {
                    position, velocity, ..
                } = s.ball
                else {
                    panic!()
                };
                // 先飞 830 毫米触杆，余下的 1170 毫米按反弹系数折回。
                assert!((position[0] - (x - dir * 47.5)).abs() < 1e-6);
                assert!((velocity[0] + dir * 1500.).abs() < 1e-6);
                assert_eq!(velocity[1], -10.);
                assert_eq!((s.left, s.score), (59, [0, 0]));
            }
        }
    }

    #[test]
    fn touching_the_line_is_live_and_clearing_the_outside_is_a_goal_kick() {
        let r = pitch();
        let straight = |z, vx| flight(&r, [11000., 700., z], [vx, 0., 0.], 60);
        let on_line = straight(3000., 1110.);
        assert!(matches!(on_line.ball, Ball::Flight { .. }));
        assert_eq!(on_line.score, [0, 0]);
        assert_eq!(straight(3000., 1111.).score, [1, 0]);
        assert_eq!(straight(4430., 2000.).score, [1, 0]);
        assert!(matches!(
            straight(4771., 2000.).ball,
            Ball::Dead {
                reason: "goal_kick",
                ..
            }
        ));
    }

    #[test]
    fn finite_backboards_reflect_before_out_and_rounded_corners_do_not_snag() {
        let r = court();
        for (x, dir) in [(10600., 1.), (1400., -1.)] {
            let s = flight(&r, [x, 3300., 3000.], [dir * 1800., 0., 0.], 60);
            let Ball::Flight {
                position, velocity, ..
            } = s.ball
            else {
                panic!()
            };
            assert!((position[0] - (x - 2. * dir)).abs() < 1e-6);
            assert!((velocity[0] + dir * 1260.).abs() < 1e-6);
            assert_eq!(s.score, [0, 0]);
            // 离上沿和侧沿各 80 毫米，角点距离大于实际半径 110。
            let miss = flight(&r, [x, 3980., 3980.], [dir * 1800., 0., 0.], 60);
            assert!(matches!(miss.ball, Ball::Dead { reason: "out", .. }));
        }
    }

    #[test]
    fn bank_shot_crosses_down_on_return_only_and_settles_once_even_at_buzzer() {
        let r = court();
        for left in [0, 1, 60] {
            let mut s = flight(&r, [10800., 3500., 3000.], [1200., -600., 0.], left);
            assert_eq!((s.score, s.left), ([3, 0], left.saturating_sub(1)));
            assert_eq!(matches!(s.ball, Ball::End), left <= 1);
            assert_eq!(
                s.apply(
                    &r,
                    &Action::Tick {
                        moves: vec![],
                        contest: vec![],
                        release: None,
                    }
                ),
                Err(PLAY)
            );
            assert_eq!(s.score, [3, 0]);
        }
        let upward = flight(&r, [11000., 2700., 3000.], [0., 600., 0.], 10);
        assert_eq!(upward.score, [0, 0]);
    }

    fn tick(release: Option<(u16, [i16; 3])>) -> Action {
        Action::Tick {
            moves: vec![],
            contest: vec![],
            release,
        }
    }

    #[test]
    fn back_faces_reflect_outward_and_exact_edge_tangents_keep_their_speed() {
        let r = court();
        for (x, dir) in [(11700., -1.), (300., 1.)] {
            let s = flight(&r, [x, 3300., 3000.], [dir * 200., 0., 0.], 60);
            let Ball::Flight {
                position, velocity, ..
            } = s.ball
            else {
                panic!()
            };
            assert!((position[0] - (x + dir * 30.)).abs() < 1e-6);
            assert!((velocity[0] + dir * 140.).abs() < 1e-6);
            assert_eq!(s.score, [0, 0]);
            // 刚好擦过侧沿，及在侧沿外再留 1 毫米，均不应触发反弹。
            for z in [4010., 4011.] {
                let miss = flight(&r, [x, 3300., z], [dir * 700., 0., 0.], 60);
                let Ball::Flight {
                    position, velocity, ..
                } = miss.ball
                else {
                    panic!()
                };
                assert_eq!(position, [x + dir * 700., 3300., z]);
                assert_eq!(velocity, [dir * 700., -10., 0.]);
            }
        }
    }

    #[test]
    fn wide_hoop_accepts_front_clearance_but_not_a_drop_behind_the_board() {
        let mut r = court();
        if let Field::Basket { hoop, .. } = &mut r.field {
            *hoop = 1000;
        }
        for (team, center, dir) in [(0, 11000., 1.), (1, 1000., -1.)] {
            for (dx, scored) in [(340., true), (620., false)] {
                let mut s = State::start(&r).unwrap();
                s.ball = Ball::Flight {
                    position: [center + dx * dir, 3300., 3000.],
                    velocity: [0., -600., 0.],
                    team,
                    points: 2,
                    offside: vec![],
                };
                s.apply(&r, &tick(None)).unwrap();
                assert_eq!(s.score[team as usize], if scored { 2 } else { 0 });
                assert_eq!(s.score[1 - team as usize], 0);
            }
        }
    }

    #[test]
    fn release_from_inside_a_low_board_separates_without_a_false_crossing() {
        let mut r = court();
        if let Field::Basket { height, .. } = &mut r.field {
            *height = 1500;
        }
        // 在正面内侧、板中线、背面内侧出手。已朝外的球保留速度，朝内的球只反弹一次。
        for (x, vx, expected_x, expected_vx) in [
            (11460, -200, 11140., -200.),
            (11470, 200, 11200., -140.),
            (11480, -200, 11740., 140.),
            (11480, 200, 11800., 200.),
        ] {
            r.players[0].at = [x, 3000];
            let mut s = State::start(&r).unwrap();
            s.apply(&r, &tick(Some((1, [vx, 0, 0])))).unwrap();
            let Ball::Flight {
                position, velocity, ..
            } = s.ball
            else {
                panic!()
            };
            assert!((position[0] - expected_x).abs() < 1e-6);
            assert!((velocity[0] - expected_vx).abs() < 1e-6);
            assert_eq!((s.score, s.left), ([0, 0], 599));
        }
    }

    #[test]
    fn opposite_boards_reflect_on_distinct_ticks_and_a_trapped_buzzer_ball_ends() {
        let r = court();
        let mut s = flight(&r, [11000., 3300., 3000.], [2000., 0., 0.], 60);
        for _ in 1..8 {
            s.apply(&r, &tick(None)).unwrap();
        }
        let Ball::Flight {
            position, velocity, ..
        } = s.ball
        else {
            panic!()
        };
        assert!((position[0] - 857.4).abs() < 1e-6);
        assert!((velocity[0] - 980.).abs() < 1e-6);
        assert!((position[1] - 3020.).abs() < 1e-6);
        assert_eq!(velocity[1], -80.);
        assert_eq!((s.score, s.left, s.clock), ([0, 0], 52, 90));

        let trapped = flight(&r, [11470., 4100., 3000.], [0., -200., 0.], 0);
        assert!(matches!(trapped.ball, Ball::End));
        assert_eq!(trapped.score, [0, 0]);
        let moving = flight(&r, [11470., 4100., 3000.], [-20., -200., 0.], 0);
        assert!(matches!(moving.ball, Ball::Flight { .. }));
    }

    #[test]
    fn replay_rebuilds_the_rebound_and_rejects_stale_shot_or_changed_geometry() {
        use super::super::{Action as Input, Frame, Game, Request, Rules as Mode, View};
        use uuid::Uuid;

        let mut r = pitch();
        r.players[0].at = [11000, 4600];
        let mut game = Game {
            project: Uuid::from_u128(1),
            snapshot: Uuid::from_u128(2),
            view: View::Top,
            rules: Mode::Sports(r),
        };
        let run = Uuid::from_u128(3);
        let mut s = game.clone().start(run).unwrap();
        let mut shot = Request {
            expected: s.cursor(),
            action: Input::Sports(tick(Some((1, [2000, 0, 0])))),
        };
        s.advance(&shot).unwrap();
        s.advance(&Request {
            expected: s.cursor(),
            action: Input::Sports(tick(None)),
        })
        .unwrap();
        let save = s.save().unwrap();
        let mut replay = game.clone().resume(run, &save).unwrap();
        assert!(replay.advance(&shot).unwrap().duplicate);
        shot.action = Input::Sports(tick(Some((1, [1800, 0, 0]))));
        assert_eq!(replay.advance(&shot), Err("GAMEPLAY_REPLAY_CONFLICT"));
        assert_eq!(replay.cursor(), s.cursor());
        assert_eq!(replay.save().unwrap(), save);
        assert_eq!(
            serde_json::to_vec(replay.frame()).unwrap(),
            serde_json::to_vec(s.frame()).unwrap()
        );
        let Frame::Sports(state) = replay.frame() else {
            panic!()
        };
        assert!(matches!(&state.ball, Ball::Flight { velocity, .. } if velocity[0] < 0.));
        if let Mode::Sports(r) = &mut game.rules {
            r.radius += 1;
        }
        assert!(matches!(game.resume(run, &save), Err("GAMEPLAY_BINDING")));
    }

    fn challenge(defender: u16, holder: u16, dx: i16) -> Action {
        Action::Steal {
            moves: vec![(defender, [dx, 0])],
            defender,
            holder,
        }
    }

    #[test]
    fn legacy_tick_at_contact_still_only_contests_a_flying_ball() {
        let r = pitch();
        let mut s = State::start(&r).unwrap();
        let raw = r#"{"Tick":{"moves":[[3,[-150,0]]],"contest":[3],"release":null}}"#;
        let old: Action = serde_json::from_str(raw).unwrap();
        assert_eq!(serde_json::to_string(&old).unwrap(), raw);
        s.apply(&r, &old).unwrap();
        assert_eq!(s.positions[&3], [3501, 3000]);
        assert!(matches!(s.ball, Ball::Held(1)));
        assert_eq!(s.left, 599);
        assert!(
            !serde_json::to_value(&s)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("steal_at")
        );
    }

    #[test]
    fn both_moves_count_and_contact_is_inclusive_without_freezing_the_clock() {
        let mut r = pitch();
        r.field = Field::Basket {
            inset: 1000,
            height: 3000,
            hoop: 450,
            arc: 6000,
            shot_clock: 90,
        };
        let mut s = State::start(&r).unwrap();
        // 651 - 100 = 551，差一毫米。持球队员和防守者下步一起移动至相距 550。
        s.apply(&r, &challenge(3, 1, -100)).unwrap();
        assert!(matches!(s.ball, Ball::Held(1)));
        assert_eq!((s.left, s.clock, s.since_steal()), (599, 89, None));
        s.apply(
            &r,
            &Action::Steal {
                moves: vec![(3, [-101, 0]), (1, [-100, 0])],
                defender: 3,
                holder: 1,
            },
        )
        .unwrap();
        assert!(matches!(s.ball, Ball::Held(3)));
        assert_eq!((s.left, s.clock, s.since_steal()), (598, 90, Some(0)));
        let back = challenge(1, 3, 0);
        for age in 0..STEAL_LOCK {
            assert_eq!(s.since_steal(), Some(age));
            assert_eq!(s.apply(&r, &back), Err(PLAY));
            s.apply(
                &r,
                &Action::Tick {
                    moves: vec![],
                    contest: vec![1],
                    release: None,
                },
            )
            .unwrap();
        }
        assert!(s.steal_ready());
        s.apply(&r, &back).unwrap();
        assert!(matches!(s.ball, Ball::Held(1)));
        assert_eq!((s.left, s.clock), (597 - STEAL_LOCK, 90));
    }

    #[test]
    fn wrong_owner_invalid_defender_and_non_held_ball_reject_the_attempt() {
        let r = pitch();
        let mut s = State::start(&r).unwrap();
        for attempt in [
            challenge(1, 1, 0),
            challenge(2, 1, 0),
            challenge(3, 2, 0),
            challenge(9, 1, 0),
            challenge(3, 1, -251),
            Action::Steal {
                moves: vec![(3, [1, 0]), (3, [1, 0])],
                defender: 3,
                holder: 1,
            },
        ] {
            assert_eq!(s.apply(&r, &attempt), Err(PLAY));
        }
        assert_eq!((s.left, s.positions[&3]), (600, [3651, 3000]));
        for ball in [
            Ball::Flight {
                position: [3000., 110., 3000.],
                velocity: [100., 20., 0.],
                team: 0,
                points: 1,
                offside: vec![],
            },
            Ball::Dead {
                team: 0,
                reason: "sideline",
            },
            Ball::End,
        ] {
            s.ball = ball;
            assert_eq!(s.apply(&r, &challenge(3, 1, -150)), Err(PLAY));
        }
    }
}
