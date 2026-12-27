//! 同一步统一感知、规划和裁决。只有每一对角色在整段轨迹上都有净空，才发布位置与路点水位。
use super::*;
use crate::motion::{Destination, Drive, Error, Progress, TravelCost};
use std::cmp::Reverse;

#[derive(Clone, Copy)]
pub(super) enum Aim {
    Rest,
    Manual(Point),
    Walk(Goal),
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
impl Goal {
    fn destination(self, sight: &Space) -> Destination<'_> {
        if self.reach == 0 {
            Destination::Exact(self.point)
        } else {
            Destination::Nearby {
                center: self.point,
                reach: self.reach,
                sight,
            }
        }
    }
}
impl Actor {
    fn observe(&mut self, positions: &BTreeMap<Uuid, Point>, sight: &Space, held: bool) -> Aim {
        if self.terminal() || (held && !matches!(self.behavior, CrowdBehavior::Guard { .. })) {
            return Aim::Rest;
        }
        let foot = self.body.position();
        match &mut self.behavior {
            CrowdBehavior::Idle => Aim::Rest,
            CrowdBehavior::Manual(v) => Aim::Manual(*v),
            CrowdBehavior::MoveTo(p) => Aim::Walk(Goal {
                point: *p,
                reach: 0,
            }),
            CrowdBehavior::Follow {
                target,
                distance_mm,
            } => {
                let Some(&point) = positions.get(target) else {
                    self.abandon(CrowdStatus::TargetLost);
                    return Aim::Rest;
                };
                Aim::Walk(Goal {
                    point,
                    reach: *distance_mm,
                })
            }
            CrowdBehavior::Guard { patrol, target } => {
                // 先从上一提交帧做视线筛选。调查和回归决策不能获得隐藏目标的当前位置。
                let seen = target
                    .and_then(|id| positions.get(&id).copied())
                    .filter(|p| sight.can_approach(foot, *p, patrol.sight_mm()));
                if seen.is_some() {
                    self.failed_investigation = None;
                }
                if held {
                    patrol.perceive(seen);
                    return Aim::Rest;
                }
                let Some(point) = patrol.decide(foot, seen) else {
                    return Aim::Rest;
                };
                if patrol.phase() == PatrolPhase::Investigate
                    && (self.failed_investigation == Some(point) || !self.body.fits(point))
                {
                    return Aim::Rest;
                }
                let reach = if patrol.phase() == PatrolPhase::Chase {
                    patrol.stop_mm()
                } else {
                    0
                };
                Aim::Walk(Goal { point, reach })
            }
        }
    }

    fn steer(&mut self, aim: Aim, sight: &Space, tick: u64) -> Result<Drive> {
        let goal = match aim {
            Aim::Rest | Aim::Manual(_) => {
                self.body.cancel();
                self.plan = None;
                return Ok(if let Aim::Manual(v) = aim {
                    Drive::Manual(v)
                } else {
                    Drive::Continue
                });
            }
            Aim::Walk(goal) => goal,
        };
        // 动态目标不能每个固定步都让角色重新刹停。已走完的老路线则立即复核新位置。
        if let Some(old) = self.plan {
            let moved = distance(old.point, goal.point);
            let update = old.reach != goal.reach
                || (moved > 0.
                    && (goal.reach == 0
                        || self.body.progress() == Progress::Arrived
                        || (tick - self.last_plan >= 15 && moved >= f64::from(goal.reach) * 0.5)));
            if !update {
                return Ok(Drive::Continue);
            }
            self.body.cancel();
            self.plan = None;
        }
        if self.body.velocity() != [0.; 2] {
            return Ok(Drive::Continue);
        }
        let dest = goal.destination(sight);
        let mut budget = 100_000;
        match self
            .body
            .start_route(dest, &mut budget, &TravelCost::Shortest)
        {
            Ok(_) => {
                self.plan = Some(goal);
                self.last_plan = tick;
            }
            Err(Error::InvalidInput) => return Err(INPUT),
            // 最后所见点可能只适合目标的体型。守卫仍要推进记忆，到期后自行回岗。
            Err(Error::InvalidTarget | Error::Limited)
                if self.entrance.is_none()
                    && matches!(&self.behavior, CrowdBehavior::Guard {patrol,..} if patrol.phase()==PatrolPhase::Investigate) =>
            {
                self.body.cancel();
                self.plan = None;
                self.failed_investigation = Some(goal.point);
            }
            Err(Error::InvalidTarget) => self.abandon(CrowdStatus::Blocked),
            Err(Error::Limited) => self.abandon(CrowdStatus::Limited),
        }
        Ok(Drive::Continue)
    }

    fn wait(&mut self) {
        if self.max_wait == 0 {
            self.abandon(CrowdStatus::Blocked);
        } else if self.waited >= self.max_wait {
            self.abandon(CrowdStatus::Timeout);
        } else {
            self.waited += 1;
            self.status = CrowdStatus::Waiting;
        }
    }

    fn landed(
        &mut self,
        aim: Aim,
        was: Point,
        yielding: bool,
        stopped: bool,
        final_positions: &BTreeMap<Uuid, Point>,
        sight: &Space,
    ) {
        let at = self.body.position();
        if at != was {
            self.heading = (at[0] - was[0]).atan2(at[1] - was[1]);
        }
        if self.terminal() {
            return;
        }
        if self.encounter.is_some_and(|e| {
            final_positions
                .get(&e.other)
                .is_none_or(|&p| distance(p, at) >= e.clear_mm)
        }) {
            self.encounter = None;
        }
        if stopped || yielding {
            self.wait();
            return;
        }
        if self.encounter.is_none() {
            // 上一次堵塞已解除，新相遇拥有独立的等待额度。
            self.waited = 0;
        }
        if self.body.progress() == Progress::Blocked {
            self.abandon(CrowdStatus::Blocked);
            return;
        }
        let still = self.body.velocity() == [0.; 2];
        self.status = match aim {
            Aim::Rest | Aim::Manual(_) if still => CrowdStatus::Idle,
            Aim::Walk(goal) if still => {
                let met = match self.behavior {
                    CrowdBehavior::Follow {
                        target,
                        distance_mm,
                    } => final_positions
                        .get(&target)
                        .is_some_and(|&p| sight.can_approach(at, p, distance_mm)),
                    CrowdBehavior::MoveTo(_) => distance(at, goal.point) <= 1e-8,
                    CrowdBehavior::Guard { .. } => false,
                    _ => false,
                };
                if met {
                    CrowdStatus::Arrived
                } else {
                    CrowdStatus::Moving
                }
            }
            _ => CrowdStatus::Moving,
        };
    }
}

pub(super) struct Trace {
    pub(super) knots: Vec<(f64, Point)>,
    pub(super) radius: u32,
    stopped: bool,
    blocker: Option<Uuid>,
}

impl Trace {
    fn attempt(a: &mut Actor, drive: Drive, forced: Option<Point>) -> Result<Self> {
        let mut knots = vec![(0., a.body.position())];
        let mut time = 0.;
        let record = |hit: crate::motion::Hit, end, _, _| {
            // hit.time 相对本次尚未走完的部分，不能把滑动折线当成一条起终点弦。
            time = (time + (1. - time) * hit.time).min(1.);
            if time > knots.last().unwrap().0 {
                knots.push((time, end));
            }
        };
        let motion = match forced {
            Some(delta) => a.body.displace_traced(delta, record),
            None => a.body.step_traced(drive, record),
        }
        .map_err(|_| INPUT)?;
        if time < 1. {
            knots.push((1., motion.end));
        }
        Ok(Self {
            knots,
            radius: a.radius,
            stopped: false,
            blocker: None,
        })
    }
    fn start(&self) -> Point {
        self.knots[0].1
    }
    fn halt(&mut self) {
        let p = self.start();
        self.knots = vec![(0., p), (1., p)];
        self.stopped = true;
    }
    fn still(&self) -> bool {
        self.knots.iter().all(|k| k.1 == self.start())
    }

    pub(super) fn at(segment: &[(f64, Point)], time: f64) -> Point {
        let (t0, p0) = segment[0];
        let (t1, p1) = segment[1];
        if time <= t0 {
            return p0;
        }
        if time >= t1 {
            return p1;
        }
        let ratio = (time - t0) / (t1 - t0);
        std::array::from_fn(|i| p0[i] + ratio * (p1[i] - p0[i]))
    }

    fn overlaps(&self, b: &Trace) -> bool {
        for a_seg in self.knots.windows(2) {
            for b_seg in b.knots.windows(2) {
                let lo = a_seg[0].0.max(b_seg[0].0);
                let hi = a_seg[1].0.min(b_seg[1].0);
                if lo < hi
                    && conflicts(
                        Self::at(a_seg, lo),
                        Self::at(a_seg, hi),
                        self.radius,
                        Self::at(b_seg, lo),
                        Self::at(b_seg, hi),
                        b.radius,
                    )
                {
                    return true;
                }
            }
        }
        false
    }
}

// 先让低优先级候选停在原位，再重新检查它是否阻挡了其余候选。每次至少撤去一条运动，最多 16 次。
fn resolve(traces: &mut BTreeMap<Uuid, Trace>, rank: &[Uuid]) -> Result<()> {
    for _ in 0..=rank.len() {
        let mut reject = None;
        'pairs: for (i, a) in rank.iter().enumerate() {
            for b in &rank[i + 1..] {
                if !traces[a].overlaps(&traces[b]) {
                    continue;
                }
                let loser = if !traces[b].still() {
                    *b
                } else if !traces[a].still() {
                    *a
                } else {
                    return Err(BLOCKED);
                };
                reject = Some((loser, if loser == *a { *b } else { *a }));
                break 'pairs;
            }
        }
        let Some((id, other)) = reject else {
            return Ok(());
        };
        let stopped = traces.get_mut(&id).unwrap();
        stopped.halt();
        stopped.blocker = Some(other);
    }
    Err(BLOCKED)
}
// 本步强制位移不占正常队列名额。先按实际折线进入时间，再按 UUID 选唯一许可。
fn check_passage(
    lane: &NarrowPassage,
    occupant: Option<Uuid>,
    owner: Option<Uuid>,
    traces: &mut BTreeMap<Uuid, Trace>,
    forced: &BTreeMap<Uuid, Point>,
    blocked: &mut BTreeMap<Uuid, KnockbackBlock>,
) {
    let entries = traces
        .iter()
        .filter_map(|(&id, t)| {
            let time = t.knots.windows(2).find_map(|w| {
                let u = lane.entry_time(w[0].1, w[1].1, t.radius)?;
                Some(w[0].0 + u * (w[1].0 - w[0].0))
            })?;
            Some((id, time))
        })
        .collect::<Vec<_>>();
    let allowed = occupant.or(owner).or_else(|| {
        entries
            .iter()
            .filter(|(id, _)| forced.contains_key(id))
            .min_by(|(a, t), (b, u)| t.total_cmp(u).then_with(|| a.cmp(b)))
            .map(|(id, _)| *id)
    });
    for (id, _) in entries {
        if Some(id) != allowed {
            traces.get_mut(&id).unwrap().halt();
            if forced.contains_key(&id) {
                blocked.insert(
                    id,
                    if occupant.is_some() {
                        KnockbackBlock::Occupied
                    } else {
                        KnockbackBlock::Permit
                    },
                );
            }
        }
    }
}

impl World {
    // 每固定步最多四次局部求路，每次最多展开 4096 个状态。使用本步开始时的脚印，
    // 只给原路线受阻的自动角色改路。实际运动仍要逐段通过地形、门道和相对扫掠。
    fn detours(
        &mut self,
        session: &CrowdSession,
        tick: u64,
        rank: &[Uuid],
        traces: &BTreeMap<Uuid, Trace>,
        aims: &BTreeMap<Uuid, Aim>,
    ) {
        let mut searches = 4;
        let mut passing = BTreeSet::new();
        for &id in rank.iter().rev() {
            let Some(other) = traces[&id].blocker else {
                continue;
            };
            let a = &self.actors[&id];
            if a.terminal() || a.entrance.is_some() || a.max_wait == 0 {
                continue;
            }
            let Aim::Walk(goal) = aims[&id] else { continue };
            let old = a.encounter;
            let radius = a.radius;
            let min_clear = f64::from(radius + traces[&other].radius) + 300.;
            let blocked = old.is_some_and(|e| e.retry_at > tick);
            let held = passing.contains(&other)
                || (self.actors[&other].plan.is_some()
                    && self.actors[&other].encounter.is_some_and(|e| e.other == id));
            let a = self.actors.get_mut(&id).unwrap();
            if !blocked {
                let retry_at = tick.saturating_add(if held {
                    30
                } else if searches == 0 {
                    1
                } else {
                    15
                });
                a.encounter = Some(Encounter {
                    other,
                    clear_mm: min_clear,
                    retry_at,
                });
            }
            if held || searches == 0 || blocked {
                continue;
            }
            let occupied = traces
                .iter()
                .filter(|(key, _)| **key != id)
                .map(|(_, b)| (b.start(), b.radius))
                .collect::<Vec<_>>();
            searches -= 1;
            let mut budget = 4096;
            if a.body
                .start_avoiding(
                    goal.destination(&session.sight),
                    &mut budget,
                    &TravelCost::Shortest,
                    &occupied,
                )
                .is_err()
            {
                continue;
            }
            // 局部绕行不能绕过通行请求。涉及显式窄道的路线交回原队列处理。
            if session
                .passage
                .as_ref()
                .is_some_and(|lane| a.body.route_intersects(|p, q| lane.touches(p, q, radius)))
            {
                a.body.cancel();
                continue;
            }
            a.plan = Some(goal);
            a.last_plan = tick;
            passing.insert(id);
        }
    }

    pub(super) fn advance(
        &mut self,
        session: &CrowdSession,
        tick: u64,
        forced: &BTreeMap<Uuid, Point>,
    ) -> Result<(BTreeMap<Uuid, KnockbackBlock>, BTreeMap<Uuid, Trace>)> {
        let lane = session.passage.as_ref();
        let occupant = match lane {
            Some(l) => l.occupant(&self.actors)?,
            None => None,
        };
        let positions = self.positions();
        let mut aims = self
            .actors
            .iter_mut()
            .map(|(&id, a)| {
                (
                    id,
                    a.observe(&positions, &session.sight, forced.contains_key(&id)),
                )
            })
            .collect();
        let mut yielding = self.admit(session, tick, &mut aims)?;
        for (&id, a) in &self.actors {
            if a.entrance.is_none()
                && a.plan.is_none()
                && matches!(aims[&id], Aim::Walk(_))
                && a.encounter.is_some_and(|e| {
                    tick < e.retry_at
                        && positions
                            .get(&e.other)
                            .is_some_and(|&q| distance(q, positions[&id]) < e.clear_mm)
                })
            {
                aims.insert(id, Aim::Rest);
                yielding.insert(id);
            }
        }
        let owner = self.permit.as_ref().map(|p| p.owner);
        let mut rank = self.actors.keys().copied().collect::<Vec<_>>();
        rank.sort_by_key(|id| {
            let a = &self.actors[id];
            (
                Some(*id) != occupant && Some(*id) != owner,
                !matches!(a.behavior, CrowdBehavior::Manual(_)),
                !(a.encounter.is_some() && a.plan.is_some()),
                Reverse(a.waited),
                Reverse(a.priority),
                *id,
            )
        });
        let mut traces = BTreeMap::new();
        for (&id, a) in &mut self.actors {
            let drive = a.steer(aims[&id], &session.sight, tick)?;
            let trace = Trace::attempt(a, drive, forced.get(&id).copied())?;
            traces.insert(id, trace);
        }
        let mut blocked = BTreeMap::new();
        if let Some(lane) = lane {
            check_passage(lane, occupant, owner, &mut traces, forced, &mut blocked);
        }
        resolve(&mut traces, &rank)?;
        for (&id, a) in &mut self.actors {
            if traces[&id].stopped {
                if forced.contains_key(&id) && traces[&id].blocker.is_some() {
                    blocked.insert(id, KnockbackBlock::Actor);
                }
                // 回退的是整个未发布候选，不能留下被撤销的速度、已消费的路点或到达状态。
                a.body = session.world.actors[&id].body.clone();
                a.body.stop();
                a.body.step(Drive::Continue).map_err(|_| INPUT)?;
                a.plan = None;
            }
        }
        let final_positions = self.positions();
        for (&id, a) in &mut self.actors {
            a.landed(
                aims[&id],
                positions[&id],
                yielding.contains(&id),
                traces[&id].stopped && !forced.contains_key(&id),
                &final_positions,
                &session.sight,
            );
        }
        self.detours(session, tick, &rank, &traces, &aims);
        self.clear_departed(lane, occupant)?;
        Ok((blocked, traces))
    }
    fn positions(&self) -> BTreeMap<Uuid, Point> {
        self.actors
            .iter()
            .map(|(&id, a)| (id, a.body.position()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collision_on_slide_is_checked_at_its_actual_time() {
        let bent = Trace {
            knots: vec![(0., [0., 0.]), (0.25, [500., 0.]), (1., [500., 1500.])],
            radius: 50,
            stopped: false,
            blocker: None,
        };
        let other = |x: f64| Trace {
            knots: vec![(0., [x, 500.]), (1., [x + 1000., 500.])],
            radius: 50,
            stopped: false,
            blocker: None,
        };
        assert!(bent.overlaps(&other(0.)));
        assert!(!bent.overlaps(&other(400.)));
    }
}
