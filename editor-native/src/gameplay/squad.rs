//! 战场小队的有限决策树。先感知，再选掩体或交叉射击方向，最后使用原来的移动和射线结算。
//! 所有队员读取同一份前帧位置。没有“看见”的情报只能用于调查，不能作为射击依据。
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Cover,
    Flank,
    Range,
    Investigate,
    Follow,
}

#[derive(Clone, Debug)]
pub(super) struct Order {
    task: Task,
    goal: Point,
    via: Point,
    renew: u32,
    pub(super) aim: Option<Point>,
}
impl Order {
    pub(super) fn covered(&self, p: Point) -> bool {
        self.task == Task::Cover && distance(p, self.goal) <= 80.
    }
}

#[derive(Clone, Copy, Debug)]
struct Report {
    position: Point,
    seen: u32,
    expires: u32,
}

fn shift([x, z]: Point, dir: Point, length: f64) -> Point {
    [x + dir[0] * length, z + dir[1] * length]
}

impl State {
    fn sighting(&self, r: &Rules, a: &Actor) -> Option<(u16, Point)> {
        let p = self.bodies[&a.id].position;
        r.actors
            .iter()
            .filter(|e| e.team != a.team)
            .filter_map(|e| {
                let b = &self.bodies[&e.id];
                (b.hp > 0 && self.visible(p, b.position, a.sight)).then_some((e.id, b.position))
            })
            .min_by(|a, b| {
                distance(p, a.1)
                    .total_cmp(&distance(p, b.1))
                    .then(a.0.cmp(&b.0))
            })
    }

    fn report(&self, r: &Rules, a: &Actor, p: Point) -> Option<Report> {
        // 只接受本次真实视线。不得从同伴的 last_known 推导新观测或延长有效期。
        let seen = self.tick.saturating_sub(1);
        r.actors
            .iter()
            .filter(|v| v.team == a.team && v.id != a.id && self.bodies[&v.id].hp > 0)
            .filter_map(|v| self.sighting(r, v).map(|(_, q)| (v.id, q)))
            .min_by(|a, b| {
                distance(p, a.1)
                    .total_cmp(&distance(p, b.1))
                    .then(a.0.cmp(&b.0))
            })
            .map(|(_, position)| Report {
                position,
                seen,
                expires: seen + u32::from(r.memory),
            })
    }

    fn investigate(&self, r: &Rules, a: &Actor, b: &mut Body, share: bool) -> Option<Point> {
        let p = b.position;
        let heard = self
            .noise
            .iter()
            .filter(|(team, q)| {
                let damping = if self.space.clear(p, *q, 50) { 1. } else { 0.5 };
                *team != a.team && distance(p, *q) <= f64::from(a.hearing) * damping
            })
            .min_by(|x, y| distance(p, x.1).total_cmp(&distance(p, y.1)));
        if let Some(info) = share.then(|| self.report(r, a, p)).flatten()
            && info.seen < self.tick
            && info.expires > self.tick
        {
            b.last_known = Some((info.position, info.expires));
        } else if let Some((_, q)) = heard {
            b.last_known = Some((*q, self.tick.saturating_sub(1) + u32::from(r.memory)));
        }
        b.last_known = b
            .last_known
            .filter(|(q, deadline)| *deadline > self.tick && distance(p, *q) > 100.);
        b.last_known.map(|v| v.0)
    }

    // 退到短时间内可走到、并能切断对方射线的位置。候选点必须容纳角色半径，走不到就放弃。
    fn shelter(&self, a: &Actor, p: Point, q: Point, budget: f64) -> Option<Point> {
        let mut nearest: Option<Point> = None;
        for d in [0., 350., 700., 1100., 1600.] {
            if d > budget {
                break;
            }
            for axis in [
                [1., 0.],
                [-1., 0.],
                [0., 1.],
                [0., -1.],
                [0.707, 0.707],
                [-0.707, 0.707],
                [0.707, -0.707],
                [-0.707, -0.707],
            ] {
                let end = shift(p, axis, d);
                if distance(q, end) < 850.
                    || !self.space.fit(end, R)
                    || self.space.clear(end, q, 50)
                    || !self.space.clear(p, end, R)
                    || self.bodies.iter().any(|(&id, other)| {
                        id != a.id
                            && other.hp > 0
                            && (distance(end, other.position) < 420.
                                || other.order.as_ref().is_some_and(|o| {
                                    o.task == Task::Cover && distance(end, o.goal) < 410.
                                }))
                    })
                {
                    continue;
                }
                if nearest.is_none_or(|prev| distance(q, end) > distance(q, prev)) {
                    nearest = Some(end)
                }
            }
            if nearest.is_some() {
                break;
            }
        }
        nearest
    }

    // 有地形视线但前排挡住实际射线时，先找能开火的侧向位置。
    // 只允许当前可达的点，检查沿途实体半径和落点到目标的整条射线。
    fn clear_lane(&self, actor: &Actor, p: Point, target: u16, q: Point) -> Option<Point> {
        let forward = toward(p, q);
        let preferred = if actor.id % 2 == 0 { 1. } else { -1. };
        let side = [-forward[1] * preferred, forward[0] * preferred];
        for lateral in [450., 800., 1300., 1900.] {
            for sign in [1., -1.] {
                for approach in [0., lateral * 0.6] {
                    let end = shift(shift(p, side, sign * lateral), forward, approach);
                    if self.space.fit(end, R)
                        && self.space.clear(p, end, R)
                        && self.visible(end, q, actor.sight)
                        && self.bodies.iter().all(|(&id, b)| {
                            id == actor.id
                                || b.hp == 0
                                || (!overlaps(p, end, b.position)
                                    && (id == target
                                        || !intersects(end, q, b.position, f64::from(R))))
                        })
                    {
                        return Some(end);
                    }
                }
            }
        }
        None
    }
    fn course(&self, r: &Rules, a: &Actor, p: Point, q: Point, flank: bool) -> (Task, Point) {
        let dir = toward(q, p);
        let gap = (f64::from(a.sight) * 0.56).clamp(650., 2890.);
        let rank = r
            .actors
            .iter()
            .filter(|v| v.team == a.team && v.id < a.id && self.bodies[&v.id].hp > 0)
            .count();
        if flank && rank > 0 {
            // 由稳定队员编号分配左右通道，首名队员保持正面。折返时不要跨到另一路。
            let side = if rank % 2 == 0 { 1. } else { -1. };
            let lateral = [-dir[1] * side, dir[0] * side];
            let anchor = shift(q, dir, gap * 0.8);
            for k in [1., 0.6, 0.3] {
                let t = shift(anchor, lateral, gap * k);
                if self.space.fit(t, R) && self.space.clear(p, t, R) && self.visible(t, q, a.sight)
                {
                    return (Task::Flank, t);
                }
            }
        }
        let point = if (distance(p, q) - gap).abs() <= 140. {
            p
        } else {
            shift(q, dir, gap)
        };
        if self.space.fit(point, R) && self.space.clear(p, point, R) {
            return (Task::Range, point);
        }
        // 狭道中不能退穿墙；远处才尝试沿可行路线接近。
        (Task::Range, if distance(p, q) < gap { p } else { q })
    }

    pub(super) fn squad_bot(
        &self,
        r: &Rules,
        a: &Actor,
        b: &mut Body,
        style: u16,
    ) -> (Point, Option<u16>) {
        let p = b.position;
        let visible = self.sighting(r, a);
        let seen = visible.map(|(_, q)| q);
        let aim = self.target(r, a);
        let shot = aim.filter(|_| b.ready <= self.tick);
        if let Some(q) = seen {
            b.last_known = Some((q, self.tick.saturating_sub(1) + u32::from(r.memory)));
        }
        let memory = if seen.is_none() {
            self.investigate(r, a, b, style == 2)
        } else {
            None
        };
        let mode = if seen.is_some() {
            Mode::Chase
        } else if memory.is_some() {
            Mode::Investigate
        } else if matches!(a.role, Role::Partner { .. }) {
            Mode::Follow
        } else {
            Mode::Idle
        };
        let new_mode = b.mode != mode;
        b.mode = mode;
        let wait = b.ready.saturating_sub(self.tick);
        let prior = b.order.take();
        let cover_valid = prior.as_ref().is_some_and(|o| {
            o.task == Task::Cover
                && wait > 5
                && seen
                    .or(memory)
                    .is_some_and(|q| !self.space.clear(o.goal, q, 50))
        });
        let refresh = prior.as_ref().is_none_or(|o| {
            o.renew <= self.tick
                || (!cover_valid
                    && (new_mode
                        || o.task == Task::Cover
                        || wait == u32::from(a.cooldown).saturating_sub(1)))
        });
        let facing = aim.map(|id| self.bodies[&id].position).or(seen);
        let mut order = if refresh {
            let (task, goal) = if let Some(q) = seen {
                let cover = if wait > 8 {
                    self.shelter(a, p, q, f64::from(a.speed) * f64::from(wait - 5))
                } else {
                    None
                };
                if let Some(t) = cover {
                    (Task::Cover, t)
                } else if aim.is_none()
                    && let Some((id, _)) = visible
                    && let Some(lane) = self.clear_lane(a, p, id, q)
                {
                    (Task::Flank, lane)
                } else {
                    self.course(r, a, p, q, style == 2)
                }
            } else if let Some(q) = memory {
                if cover_valid {
                    (Task::Cover, prior.as_ref().unwrap().goal)
                } else {
                    (Task::Investigate, q)
                }
            } else if let Role::Partner { leader } = a.role {
                let lead = &self.bodies[&leader];
                if lead.hp == 0 || distance(p, lead.position) < 1100. {
                    return ([0.; 2], None);
                }
                (Task::Follow, lead.position)
            } else {
                return ([0.; 2], None);
            };
            let via = if self.space.clear(p, goal, R) {
                goal
            } else {
                self.space
                    .plan(p, goal, R, true, 4096)
                    .ok()
                    .and_then(|route| route.points.get(1).copied())
                    .unwrap_or(p)
            };
            Order {
                task,
                goal,
                via,
                aim: facing,
                renew: self.tick + 12,
            }
        } else {
            prior.unwrap()
        };
        order.aim = facing;
        let travel = distance(p, order.via).min(f64::from(a.speed));
        let step = toward(p, order.via).map(|x| x * travel);
        if travel >= distance(p, order.via) && order.via != order.goal {
            order.renew = self.tick + 1;
        }
        b.order = Some(order);
        (step, shot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field() -> Rules {
        let guard = |id, y| Actor {
            id,
            team: 2,
            role: Role::Guard,
            spawn: [4500, y],
            hp: 120,
            sight: 5500,
            hearing: 0,
            speed: 60,
            power: 5,
            cooldown: 20,
        };
        Rules {
            width: 8,
            open: vec![true; 64],
            actors: vec![
                Actor {
                    role: Role::Player { slot: 0 },
                    team: 1,
                    spawn: [1500, 3500],
                    hp: 500,
                    ..guard(1, 3500)
                },
                guard(10, 3500),
                guard(11, 2500),
                guard(12, 4500),
            ],
            memory: 5,
            respawn: None,
            score_limit: Some(3),
            checkpoints: vec![],
            squad: Some(2),
            arena_xp: None,
        }
    }
    fn idle(s: &mut State, r: &Rules) {
        s.apply(r, &Action { inputs: vec![] }).unwrap();
    }
    #[test]
    fn flank_lanes_are_stable_and_motion_uses_effective_displacement() {
        let r = field();
        let mut shuffled = r.clone();
        shuffled.actors.reverse();
        let mut s = State::start(&r).unwrap();
        let mut v = State::start(&shuffled).unwrap();
        for tick in 1..=28 {
            idle(&mut s, &r);
            idle(&mut v, &shuffled);
            assert_eq!(
                serde_json::to_value(&s).unwrap(),
                serde_json::to_value(&v).unwrap()
            );
            if tick == 1 {
                let order = |id| s.bodies[&id].order.as_ref().unwrap().task;
                assert_eq!(order(10), Task::Range);
                assert_eq!(order(11), Task::Flank);
                assert_eq!(order(12), Task::Flank);
                let l = &s.bodies[&11];
                let h = &s.bodies[&12];
                assert!(l.position[1] < 2500. && h.position[1] > 4500.);
                assert_eq!(l.motion.stride, 60);
                assert_eq!(l.motion.shot_age, 0);
                assert_eq!(s.bodies[&1].motion.hurt_age, 0);
                assert_eq!(s.bodies[&1].motion.stride, 0);
            }
        }
    }
    #[test]
    fn report_is_investigation_only_and_cannot_relay_or_follow_unseen_motion() {
        // 目击者在视野边缘，下一步玩家远离后，小队不得读取新位置或刷新旧情报。
        for style in [1, 2] {
            let mut r = field();
            r.squad = Some(style);
            r.actors[1].sight = 3000;
            for a in &mut r.actors[1..] {
                a.speed = 0;
            }
            for a in &mut r.actors[2..] {
                a.sight = 400;
            }
            let mut s = State::start(&r).unwrap();
            s.apply(
                &r,
                &Action {
                    inputs: vec![Input {
                        slot: 0,
                        actor: 1,
                        stick: [-1000, 0],
                        shoot: None,
                    }],
                },
            )
            .unwrap();
            for tick in 1..=6 {
                let b = &s.bodies[&11];
                if style == 2 && tick < 5 {
                    assert_eq!(b.mode, Mode::Investigate);
                    assert_eq!(b.last_known, Some(([1500., 3500.], 5)));
                } else {
                    assert_eq!(b.mode, Mode::Idle);
                    assert_eq!(b.last_known, None);
                    assert!(b.order.is_none());
                }
                assert_eq!(b.ready, 0);
                assert!(!s.hits.iter().any(|&(id, _, _)| id == 11));
                idle(&mut s, &r);
            }
        }
    }
    #[test]
    fn cover_must_be_reachable_and_block_sight_then_release_before_next_shot() {
        let mut r = field();
        r.actors.truncate(2);
        r.actors[1].spawn = [4500, 2100];
        r.open[3 * 8 + 3] = false;
        let mut s = State::start(&r).unwrap();
        let a = &r.actors[1];
        let p = s.bodies[&10].position;
        let q = s.bodies[&1].position;
        assert!(s.visible(p, q, a.sight));
        assert!(s.shelter(a, p, q, 0.).is_none());
        let t = s.shelter(a, p, q, 840.).unwrap();
        assert!(s.space.clear(p, t, R) && !s.space.clear(t, q, 50));
        idle(&mut s, &r);
        idle(&mut s, &r);
        assert_eq!(s.bodies[&10].order.as_ref().unwrap().task, Task::Cover);
        let mut crouched = false;
        for _ in 0..16 {
            idle(&mut s, &r);
            let b = &s.bodies[&10];
            if b.motion.crouched {
                assert!(!s.visible(b.position, q, a.sight));
                crouched = true;
            }
        }
        assert!(crouched);
        assert!(!s.bodies[&10].motion.crouched);
    }
}
