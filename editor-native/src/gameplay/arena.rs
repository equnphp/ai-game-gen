//! 同一固定步内先移动、再校验射线、最后统一结算。输入归属由宿主绑定，运行时不信任客户端上报的伤害或分数。
use crate::motion::{Point, Space};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "ARENA_INVALID";
const INPUT: &str = "ARENA_INPUT";
const R: u32 = 200;
const MAX_ACTORS: usize = 16;
#[path = "squad.rs"]
mod squad;
#[path = "arena_party.rs"]
mod party;
#[path = "autowalk.rs"]
pub mod walk;
use super::field_motion::Motion;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Role {
    Player { slot: u8 },
    Guard,
    Partner { leader: u16 },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub id: u16,
    pub team: u8,
    pub role: Role,
    pub spawn: [i32; 2],
    pub hp: u16,
    pub sight: u16,
    pub hearing: u16,
    pub speed: u16,
    pub power: u16,
    pub cooldown: u16,
}
/// 每个位置由不同玩家实际占据；队友和守卫不能代按。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub pads: Vec<[i32; 2]>,
    pub radius: u16,
    pub hold: u16,
    pub require_clear: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub squad: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arena_xp: Option<u16>,
    pub width: u8,
    pub open: Vec<bool>,
    pub actors: Vec<Actor>,
    pub checkpoints: Vec<Checkpoint>,
    pub memory: u16,
    pub respawn: Option<u16>,
    pub score_limit: Option<u16>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub slot: u8,
    pub actor: u16,
    /// 千分比摇杆，消除对角额外速度。目标只表达意图，不是命中证明。
    pub stick: [i16; 2],
    pub shoot: Option<u16>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub inputs: Vec<Input>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Follow,
    Investigate,
    Chase,
    Down,
}
#[derive(Clone, Debug, Serialize)]
pub struct Body {
    pub position: Point,
    pub heading: Point,
    pub hp: u16,
    pub mode: Mode,
    pub ready: u32,
    pub last_known: Option<(Point, u32)>,
    pub return_at: Option<u32>,
    // 两种缓存都能随固定指令重建，不进入旧帧的序列化或接受外部覆盖。
    #[serde(skip)]
    pub(crate) motion: Motion,
    #[serde(skip)]
    order: Option<squad::Order>,
}
#[derive(Clone, Serialize)]
pub struct State {
    #[serde(skip_serializing_if = "zero")]
    pub bonus: u16,
    pub tick: u32,
    pub bodies: BTreeMap<u16, Body>,
    pub scores: BTreeMap<u8, u16>,
    pub stage: usize,
    pub held: u16,
    pub complete: bool,
    pub objectives_met: bool,
    pub score_winner: Option<u8>,
    pub hits: Vec<(u16, u16, u32)>,
    // 只保留职业能力到期帧，不信任外部传来的生命、治疗或减伤事件。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) party: Option<party::Formation>,
    // 首次主动选择后才启用职业账本，旧版没有职业指令时不产生新状态。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) career: Option<super::career::Roster>,
    // 玩家还没点过技能树时也记首杀。重播能重建位图，旧版帧序列化不变。
    #[serde(skip)]
    pub(super) unclaimed: u16,
    pub noise: Vec<(u8, Point)>,
    // 地图只读，克隆候选帧不重复构建宽相位。读档从同一规则重建。
    #[serde(skip)]
    space: Arc<Space>,
}
fn zero(n: &u16) -> bool {
    *n == 0
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn toward(a: Point, b: Point) -> Point {
    let d = distance(a, b).max(1.);
    [(b[0] - a[0]) / d, (b[1] - a[1]) / d]
}
impl Body {
    fn spawn(a: &Actor) -> Self {
        Self {
            position: a.spawn.map(f64::from),
            heading: [1., 0.],
            hp: a.hp,
            mode: Mode::Idle,
            ready: 0,
            last_known: None,
            return_at: None,
            order: None,
            motion: Motion::default(),
        }
    }
}
impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        let w = r.width as usize;
        if w == 0
            || w > 64
            || r.open.len() % w != 0
            || r.open.len() / w > 64
            || !(1..=MAX_ACTORS).contains(&r.actors.len())
            || r.memory == 0
            || r.respawn == Some(0)
            || r.score_limit == Some(0)
            || r.checkpoints.len() > 64
        {
            return Err(BAD);
        }
        // 经验使用每幕六个稳定守卫槽位。旧的自由对战阵营限制不能被反向改变。
        if r.squad.is_some_and(|s| !(1..=4).contains(&s))
            || r.arena_xp.is_some_and(|xp| {
                !(1..=100).contains(&xp)
                    || !(1..=6).contains(
                        &r.actors
                            .iter()
                            .filter(|a| matches!(a.role, Role::Guard))
                            .count(),
                    )
                    || r.actors.iter().any(|a| match a.role {
                        Role::Guard => a.team != 2,
                        Role::Player { .. } | Role::Partner { .. } => a.team != 1,
                    })
            })
        {
            return Err(BAD);
        }
        let space = Arc::new(Space::new(w, r.open.len() / w, &r.open, &[]).map_err(|_| BAD)?);
        let mut bodies: BTreeMap<u16, Body> = BTreeMap::new();
        let mut slots = BTreeSet::new();
        for a in &r.actors {
            let b = Body::spawn(a);
            if a.id == 0
                || a.hp == 0
                || a.power == 0
                || a.cooldown == 0
                || a.speed > 500
                || a.sight == 0
                || !space.fit(b.position, R)
                || bodies
                    .values()
                    .any(|v| distance(v.position, b.position) < 400.)
                || bodies.insert(a.id, b).is_some()
            {
                return Err(BAD);
            }
            match a.role {
                Role::Player { slot } if !slots.insert(slot) => return Err(BAD),
                Role::Partner { leader }
                    if !r.actors.iter().any(|p| {
                        p.id == leader && p.team == a.team && matches!(p.role, Role::Player { .. })
                    }) =>
                {
                    return Err(BAD);
                }
                _ => {}
            }
        }
        if slots.is_empty() {
            return Err(BAD);
        }
        for c in &r.checkpoints {
            if c.pads.is_empty() || c.pads.len() > slots.len() || c.hold == 0 || c.radius == 0 {
                return Err(BAD);
            }
            for (i, &p) in c.pads.iter().enumerate() {
                if !space.fit(p.map(f64::from), R)
                    || c.pads[..i].iter().any(|q| {
                        distance(q.map(f64::from), p.map(f64::from)) <= 2. * f64::from(c.radius)
                    })
                {
                    return Err(BAD);
                }
            }
        }
        Ok(Self {
            tick: 0,
            bonus: 0,
            bodies,
            scores: BTreeMap::new(),
            stage: 0,
            held: 0,
            complete: false,
            objectives_met: false,
            score_winner: None,
            hits: vec![],
            party: party::Formation::build(r)?,
            career: None,
            unclaimed: 0,
            noise: vec![],
            space,
        })
    }
    fn inputs<'a>(&self, r: &Rules, a: &'a Action) -> Result<BTreeMap<u16, &'a Input>> {
        if a.inputs.len() > r.actors.len() {
            return Err(INPUT);
        }
        let mut map = BTreeMap::new();
        for i in &a.inputs {
            let player = r
                .actors
                .iter()
                .find(|p| p.id == i.actor && matches!(p.role,Role::Player{slot}if slot==i.slot))
                .ok_or(INPUT)?;
            if map.insert(i.actor, i).is_some()
                || i.stick.iter().any(|v| v.unsigned_abs() > 1000)
                || i.shoot
                    .is_some_and(|id| !r.actors.iter().any(|p| p.id == id && p.team != player.team))
            {
                return Err(INPUT);
            }
        }
        Ok(map)
    }
    fn visible(&self, p: Point, q: Point, range: u16) -> bool {
        distance(p, q) <= f64::from(range) && self.space.clear(p, q, 50)
    }
    // 屏幕辅助瞄准使用调用时的真实位置，不能复用上一步的目击结果。
    pub(super) fn target(&self, r: &Rules, actor: &Actor) -> Option<u16> {
        self.observe(r, actor, true).aim
    }
    fn bot(&self, r: &Rules, a: &Actor, b: &mut Body) -> (Point, Option<u16>) {
        let p = b.position;
        let seen = r
            .actors
            .iter()
            .filter(|v| v.team != a.team && self.bodies[&v.id].hp > 0)
            .map(|v| (v.id, self.bodies[&v.id].position))
            .filter(|&(_, q)| self.visible(p, q, a.sight))
            .min_by(|x, y| {
                distance(p, x.1)
                    .total_cmp(&distance(p, y.1))
                    .then(x.0.cmp(&y.0))
            });
        let dest = if let Some((_, q)) = seen {
            b.mode = Mode::Chase;
            b.last_known = Some((q, self.tick + u32::from(r.memory)));
            Some(q)
        } else {
            // 隔墙噪声只给出发声那一刻的位置，衰减一半；失去视线不能隔墙跟踪当前坐标。
            let heard = self
                .noise
                .iter()
                .filter(|(team, q)| {
                    *team != a.team
                        && distance(p, *q)
                            <= f64::from(a.hearing)
                                / (if self.space.clear(p, *q, 50) { 1. } else { 2. })
                })
                .min_by(|x, y| distance(p, x.1).total_cmp(&distance(p, y.1)));
            if let Some((_, q)) = heard {
                b.last_known = Some((*q, self.tick + u32::from(r.memory)))
            }
            b.last_known = b
                .last_known
                .filter(|(q, t)| *t > self.tick && distance(p, *q) > 100.);
            if let Some((q, _)) = b.last_known {
                b.mode = Mode::Investigate;
                Some(q)
            } else if let Role::Partner { leader } = a.role {
                b.mode = Mode::Follow;
                let target = &self.bodies[&leader];
                (target.hp > 0).then_some(target.position)
            } else {
                b.mode = Mode::Idle;
                None
            }
        };
        let Some(q) = dest else {
            return ([0.; 2], None);
        };
        let shoot = seen.map(|v| v.0);
        if (shoot.is_some() || b.mode == Mode::Follow) && distance(p, q) < 1000. {
            return ([0.; 2], shoot);
        }
        let next = if self.space.clear(p, q, R) {
            q
        } else {
            let Ok(route) = self.space.plan(p, q, R, true, 4096) else {
                return ([0.; 2], shoot);
            };
            route.points.get(1).copied().unwrap_or(p)
        };
        let speed = distance(p, next).min(f64::from(a.speed));
        (toward(p, next).map(|x| x * speed), shoot)
    }
    fn move_all(
        &mut self,
        r: &Rules,
        inputs: &BTreeMap<u16, &Input>,
    ) -> Result<BTreeMap<u16, u16>> {
        let mut next = self.bodies.clone();
        let mut fire = BTreeMap::new();
        // 感知统一读前帧，窄口冲突以稳定 ID 排队；禁止交换穿过另一人的扫掠圆。
        let vision = r.squad.map(|style| squad::Vision::new(self, r, style));
        // 感知表按规则中的原始槽位索引，移动仍按角色 ID 顺序处理。
        let mut slots = std::array::from_fn::<_, MAX_ACTORS, _>(|i| i);
        let actors = slots.get_mut(..r.actors.len()).ok_or(BAD)?;
        actors.sort_unstable_by_key(|&i| r.actors[i].id);
        for &index in actors.iter() {
            let a = &r.actors[index];
            let mut b = self.bodies[&a.id].clone();
            if b.hp == 0 {
                if b.return_at.is_some_and(|t| t <= self.tick)
                    && next
                        .values()
                        .all(|v| v.hp == 0 || distance(v.position, a.spawn.map(f64::from)) >= 400.)
                {
                    next.insert(a.id, Body::spawn(a));
                }
                continue;
            }
            let (d, shoot) = if matches!(a.role, Role::Player { .. }) {
                if let Some(i) = inputs.get(&a.id) {
                    let v = i.stick.map(f64::from);
                    let scale = f64::from(a.speed) / v[0].hypot(v[1]).max(1000.);
                    (v.map(|x| x * scale), i.shoot)
                } else {
                    ([0.; 2], None)
                }
            } else if let Some(vision) = &vision {
                self.squad_bot(vision, index, &mut b)
            } else {
                self.bot(r, a, &mut b)
            };
            let p = b.position;
            let q = [p[0] + d[0], p[1] + d[1]];
            if d != [0.; 2] {
                b.heading = toward(p, q);
                let end = self.space.sweep(p, q, R).map_err(|_| INPUT)?.end;
                if self.space.clear(p, end, R)
                    && next
                        .iter()
                        .all(|(&id, v)| id == a.id || v.hp == 0 || !overlaps(p, end, v.position))
                {
                    b.position = end;
                }
            }
            if r.squad.is_some()
                && let Some(q) = b.order.as_ref().and_then(|o| o.aim)
            {
                if distance(b.position, q) > 1. {
                    b.heading = toward(b.position, q);
                }
            }
            if let Some(target) = shoot {
                if b.ready <= self.tick {
                    fire.insert(a.id, target);
                }
            }
            next.insert(a.id, b);
        }
        self.bodies = next;
        Ok(fire)
    }
    fn resolve(&mut self, r: &Rules, fire: BTreeMap<u16, u16>) -> Result<()> {
        self.noise.clear();
        self.hits.clear();
        let mut damage = BTreeMap::new();
        // 先记录全部有效射线。评分只授予本步对同一目标贡献最大者，同分取较小 ID。
        for (id, target) in fire {
            let a = r.actors.iter().find(|a| a.id == id).ok_or(INPUT)?;
            let p = self.bodies[&id].position;
            let victim = &self.bodies[&target];
            let q = victim.position;
            if victim.hp == 0 {
                continue;
            }
            let dir = toward(p, q);
            let side = dir[0] * victim.heading[0] + dir[1] * victim.heading[1];
            let hit = self.visible(p, q, a.sight)
                && !self.bodies.iter().any(|(&k, b)| {
                    b.hp > 0 && id != k && target != k && intersects(p, q, b.position, f64::from(R))
                });
            let b = self.bodies.get_mut(&id).ok_or(INPUT)?;
            b.heading = dir;
            b.ready = self.tick + u32::from(a.cooldown);
            self.noise.push((a.team, p));
            if !hit {
                continue;
            }
            // 逐敌/委托的适用范围由 Story 结算。独立场地初始加成为零，新增奖励从下一步生效。
            let power = u32::from(a.power)
                + if a.team == 1 {
                    u32::from(self.bonus) + self.career.as_ref().map_or(0, |v| v.power(id))
                } else {
                    0
                };
            let value = power
                + if side > 0.7 {
                    power / 2
                } else if side.abs() < 0.3 {
                    power / 4
                } else {
                    0
                };
            let value = self.protect(target, value);
            let value = self.career.as_ref().map_or(value, |v| v.absorb(target, value));
            self.hits.push((id, target, value));
            let (sum, best) = damage.entry(target).or_insert((0u32, (0u32, 0u16, 0u8)));
            *sum += value;
            if value > best.0 {
                *best = (value, id, a.team)
            }
        }
        for (id, (total, (_, _, team))) in damage {
            let b = self.bodies.get_mut(&id).ok_or(INPUT)?;
            b.hp = u32::from(b.hp).saturating_sub(total) as u16;
            if b.hp == 0 {
                if team == 1 && self.party.is_some()
                    && let Some(slot) = r.actors.iter().position(|a| a.id == id
                        && a.team != 1 && matches!(a.role, Role::Guard))
                {
                    let flag = 1u16 << slot;
                    if let Some(roster) = &mut self.career {
                        roster.reward(flag);
                    } else {
                        self.unclaimed |= flag;
                    }
                }
                b.mode = Mode::Down;
                b.return_at = r.respawn.map(|n| self.tick + u32::from(n));
                let n = self.scores.entry(team).or_default();
                *n = n.checked_add(1).ok_or(BAD)?;
                if r.score_limit.is_some_and(|limit| *n >= limit) {
                    self.complete = true
                }
            }
        }
        Ok(())
    }
    fn checkpoint(&mut self, r: &Rules, inputs: &BTreeMap<u16, &Input>) {
        let Some(c) = r.checkpoints.get(self.stage) else {
            return;
        };
        let occupied = c.pads.iter().all(|p| {
            inputs.keys().any(|id| {
                let b = &self.bodies[id];
                b.hp > 0 && distance(b.position, p.map(f64::from)) <= f64::from(c.radius)
            })
        });
        if !occupied
            || c.require_clear
                && r.actors
                    .iter()
                    .any(|a| matches!(a.role, Role::Guard) && self.bodies[&a.id].hp > 0)
        {
            self.held = 0;
            return;
        }
        self.held += 1;
        if self.held == c.hold {
            self.held = 0;
            self.stage += 1;
            self.objectives_met = self.stage == r.checkpoints.len();
            self.complete |= self.objectives_met;
        }
    }
    pub(super) fn apply(&mut self, r: &Rules, action: &Action) -> Result<()> {
        if self.complete {
            return Err("ARENA_COMPLETE");
        }
        let inputs = self.inputs(r, action)?;
        self.tick = self
            .tick
            .checked_add(1)
            .filter(|&t| t < 1_000_000_000)
            .ok_or(BAD)?;
        // 先截取真实起点；被墙和其他角色挡住时没有步幅，重生也不会把传送算作跑动。
        let animate = r.squad.is_some() || r.arena_xp.is_some();
        let mut from = [([0.; 2], false); MAX_ACTORS];
        if animate {
            for (slot, a) in from.iter_mut().zip(&r.actors) {
                let b = &self.bodies[&a.id];
                *slot = (b.position, b.hp > 0);
            }
        }
        let fire = self.move_all(r, &inputs)?;
        self.resolve(r, fire)?;
        // 当步死亡和结局已经确定。治疗不得复活或改写击杀归属。
        self.treat(r);
        if let Some(roster) = &mut self.career {
            roster.advance();
        }
        if animate {
            for ((p, was_alive), a) in from.into_iter().zip(&r.actors) {
                let b = self.bodies.get_mut(&a.id).ok_or(INPUT)?;
                if !was_alive {
                    // 仅推进倒地姿态。复生由 spawn 清空年龄，严禁重复结算或计算传送步幅。
                    if b.hp == 0 {
                        b.motion.step([0.; 2], false, false, false, true);
                    }
                    continue;
                }
                let delta = [b.position[0] - p[0], b.position[1] - p[1]];
                let shot = b.ready == self.tick + u32::from(a.cooldown);
                let hurt = self.hits.iter().any(|(_, id, _)| *id == a.id);
                let covered = b.order.as_ref().is_some_and(|o| o.covered(b.position));
                b.motion.step(delta, shot, hurt, covered, b.hp == 0);
            }
        }
        if self.complete {
            // 所有同帧命中都结算后才分胜负，同分终局不能触发任何一队的胜利出口。
            if let Some(best) = self.scores.values().max() {
                let mut leaders = self
                    .scores
                    .iter()
                    .filter(|(_, points)| *points == best)
                    .map(|(&id, _)| id);
                let first = leaders.next();
                if leaders.next().is_none() {
                    self.score_winner = first
                }
            }
        } else {
            self.checkpoint(r, &inputs);
        }
        Ok(())
    }
}
fn intersects(p: Point, q: Point, b: Point, r: f64) -> bool {
    let d = [q[0] - p[0], q[1] - p[1]];
    let t = (((b[0] - p[0]) * d[0] + (b[1] - p[1]) * d[1])
        / (d[0] * d[0] + d[1] * d[1]).max(1e-12))
    .clamp(0., 1.);
    distance([p[0] + t * d[0], p[1] + t * d[1]], b) < r
}
fn overlaps(p: Point, q: Point, b: Point) -> bool {
    intersects(p, q, b, 2. * f64::from(R))
}

#[cfg(test)]
#[path = "squad_obstruction_tests.rs"]
mod squad_obstruction_tests;

#[cfg(test)]
#[path = "squad_perception_tests.rs"]
mod squad_perception_tests;
