//! 宿主明确划定一条轴向窄道。预约决定谁可进入，圆脚真实占用决定何时允许下一人。
use super::movement::Aim;
use super::*;

#[derive(Clone, Debug, serde::Serialize)]
pub struct NarrowPassage {
    pub id: Uuid,
    /// 两端中心按坐标递增，通道沿 X 或 Z。两侧各有一个不占用通道的退让点。
    pub ends: [Point; 2],
    pub half_width_mm: u32,
    pub bays: [Point; 2],
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassagePermit {
    pub run_id: Uuid,
    pub zone_id: Uuid,
    pub passage_id: Uuid,
    pub owner: Uuid,
    pub intent_id: u64,
    pub toward: usize,
    pub acquired_tick: u64,
    pub generation: u64,
}

impl NarrowPassage {
    fn axis(&self) -> usize {
        usize::from(self.ends[0][0] == self.ends[1][0])
    }
    fn exit(&self, side: usize, radius: u32) -> Point {
        let mut p = self.ends[side];
        p[self.axis()] += f64::from(radius) * if side == 0 { -1. } else { 1. };
        p
    }

    pub(super) fn validate(&self, a: &Actor) -> Result<()> {
        let i = self.axis();
        let [lo, hi] = self.ends;
        if !valid_id(self.id)
            || self.half_width_mm < a.radius
            || self.half_width_mm > 128000
            || lo[i] >= hi[i]
            || lo[1 - i] != hi[1 - i]
            || !a
                .body
                .line_clear(self.exit(0, a.radius), self.exit(1, a.radius))
        {
            return Err(INPUT);
        }
        for (side, point) in self.bays.iter().enumerate() {
            if !a.body.fits(*point)
                || self.side(*point) != side
                || self.touches(*point, *point, a.radius)
            {
                return Err(INPUT);
            }
        }
        Ok(())
    }

    // 在通道矩形上沿两轴保守扩张角色半径。整段扫过也要检查，防止单步越过短通道。
    pub(super) fn touches(&self, from: Point, to: Point, radius: u32) -> bool {
        self.entry_time(from, to, radius).is_some()
    }
    // 返回扩张矩形首次进入时刻，用于同一步强制位移的许可仲裁。
    pub(super) fn entry_time(&self, from: Point, to: Point, radius: u32) -> Option<f64> {
        let i = self.axis();
        let (mut enter, mut leave) = (0f64, 1f64);
        for k in 0..2 {
            let pad = f64::from(radius)
                + if k == i {
                    0.
                } else {
                    f64::from(self.half_width_mm)
                };
            let lo = self.ends[0][k] - pad;
            let hi = self.ends[1][k] + pad;
            let dx = to[k] - from[k];
            if dx == 0. {
                if from[k] <= lo || from[k] >= hi {
                    return None;
                }
            } else {
                let a = (lo - from[k]) / dx;
                let b = (hi - from[k]) / dx;
                enter = enter.max(a.min(b));
                leave = leave.min(a.max(b));
            }
        }
        (enter < leave).then_some(enter)
    }
    fn side(&self, p: Point) -> usize {
        let k = self.axis();
        usize::from(2. * p[k] >= self.ends[0][k] + self.ends[1][k])
    }
    pub(super) fn occupant(&self, actors: &BTreeMap<Uuid, Actor>) -> Result<Option<Uuid>> {
        let mut inside = None;
        for (&id, a) in actors {
            let p = a.body.position();
            if self.touches(p, p, a.radius) && inside.replace(id).is_some() {
                return Err("MOVE_PASSAGE_OCCUPIED");
            }
        }
        Ok(inside)
    }

    fn request(&self, a: &Actor, aim: Aim) -> Option<usize> {
        let from = a.body.position();
        let to = match aim {
            Aim::Walk(goal) => goal.point,
            Aim::Manual(v) if v != [0.; 2] => {
                let length = v[0].hypot(v[1]).max(1.);
                [
                    from[0] + v[0] / length * 1000.,
                    from[1] + v[1] / length * 1000.,
                ]
            }
            _ => return None,
        };
        if self.touches(from, from, a.radius) {
            return Some(1 - self.side(to));
        }
        if let Some(side) = a.entrance {
            // 退让时当前路线通往等待点，不能因此丢掉请求。跟随目标回到同侧时释放。
            if self.side(to) != side || self.touches(from, to, a.radius) {
                return Some(side);
            }
        }
        let crosses = |p, q| self.touches(p, q, a.radius);
        (crosses(from, to) || a.body.route_intersects(crosses)).then_some(self.side(from))
    }

    fn exit_free(&self, actors: &BTreeMap<Uuid, Actor>, id: Uuid, side: usize) -> bool {
        let r = actors[&id].radius;
        let exit = self.exit(side, r);
        actors.iter().all(|(&other, a)| {
            let p = a.body.position();
            other == id || !conflicts(p, p, a.radius, exit, exit, r)
        })
    }
}

impl World {
    pub(super) fn release(&mut self, id: Uuid) {
        self.queue.remove(id);
        if let Some(a) = self.actors.get_mut(&id) {
            a.entrance = None;
        }
        if self.permit.as_ref().is_some_and(|p| p.owner == id) {
            self.permit = None;
        }
    }

    pub(super) fn admit(
        &mut self,
        session: &CrowdSession,
        tick: u64,
        aims: &mut BTreeMap<Uuid, Aim>,
    ) -> Result<BTreeSet<Uuid>> {
        let mut yielding = BTreeSet::new();
        let Some(lane) = &session.passage else {
            return Ok(yielding);
        };
        let occupied = lane.occupant(&self.actors)?;
        let mut requests = Vec::new();
        for (&id, a) in &mut self.actors {
            a.entrance = lane.request(a, aims[&id]);
            if a.entrance.is_some() {
                requests.push((id, a.priority));
            }
        }
        self.queue.elect(tick, &requests, occupied)?;
        // 即使获得排队优先权，出口被实体占据也不能发入场许可；队首在原位等出口清空。
        let winner = self.queue.owner();
        let mut allowed = None;
        if let Some(id) = winner {
            let actor = &self.actors[&id];
            let toward = 1 - actor.entrance.ok_or(INPUT)?;
            if occupied == Some(id) || lane.exit_free(&self.actors, id, toward) {
                allowed = Some(id);
                if !self.permit.as_ref().is_some_and(|p| {
                    p.owner == id && p.intent_id == actor.intent && p.toward == toward
                }) {
                    self.generation = self.generation.checked_add(1).ok_or(INPUT)?;
                    self.permit = Some(PassagePermit {
                        run_id: session.run,
                        zone_id: session.zone,
                        passage_id: lane.id,
                        owner: id,
                        intent_id: actor.intent,
                        toward,
                        acquired_tick: tick,
                        generation: self.generation,
                    });
                }
            }
        }
        if allowed.is_none() {
            self.permit = None;
        }
        for (id, _) in requests {
            if Some(id) == allowed {
                continue;
            }
            let a = &self.actors[&id];
            let bay = lane.bays[a.entrance.ok_or(INPUT)?];
            // 不将手动输入改成自动行走。实体未离开时拒绝其他角色进入。
            let wait = if winner == Some(id) || matches!(aims[&id], Aim::Manual(_)) {
                Aim::Rest
            } else {
                Aim::Walk(Goal {
                    point: bay,
                    reach: 0,
                })
            };
            aims.insert(id, wait);
            yielding.insert(id);
        }
        Ok(yielding)
    }

    pub(super) fn clear_departed(
        &mut self,
        lane: Option<&NarrowPassage>,
        previous: Option<Uuid>,
    ) -> Result<()> {
        let Some(lane) = lane else { return Ok(()) };
        let occupied = lane.occupant(&self.actors)?;
        if let Some(id) = previous
            && occupied != Some(id)
        {
            self.release(id)
        }
        let finished: Vec<_> = self
            .actors
            .iter()
            .filter_map(|(&id, a)| (a.terminal() || a.status == CrowdStatus::Arrived).then_some(id))
            .collect();
        for id in finished {
            self.release(id)
        }
        Ok(())
    }
}
