//! 战场小队的有限决策树。先感知，再选掩体或交叉射击方向，最后使用原来的移动和射线结算。
//! 所有队员读取同一份前帧位置。没有“看见”的情报只能用于调查，不能作为射击依据。
use super::*;
#[path = "squad_coordination.rs"]
mod coordination;
#[path = "squad_tactics.rs"]
mod tactics;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Cover,
    Flank,
    Range,
    Investigate,
    Follow,
    Regroup,
}

#[derive(Clone, Debug)]
pub(super) struct Order {
    task: Task,
    goal: Point,
    via: Point,
    renew: u32,
    pub(super) aim: Option<Point>,
    observed: Option<u16>,
    // 旧命令的调查落点和最后目击点相同。新策略必须分开记录，避免侧翼调查每步重算。
    contact: Option<Point>,
    start: Point,
    stalled: u8,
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

#[derive(Clone, Copy, Default)]
pub(super) struct Observation {
    seen: Option<(u16, Point)>,
    pub(super) aim: Option<u16>,
}

// 表只活在一次 move_all 内，借用同一份移动前状态。未参与汇报的玩家不用扫描。
// 明确缓存“未看见”，否则全员失去视野时每个调查者都会重查所有同伴。
pub(super) struct Vision<'a> {
    state: &'a State,
    rules: &'a Rules,
    style: u16,
    modern: bool,
    fire: coordination::TeamFire,
    assignment: tactics::Assignments,
    rows: [std::cell::OnceCell<Observation>; MAX_ACTORS],
}
impl<'a> Vision<'a> {
    pub(super) fn new(state: &'a State, rules: &'a Rules, style: u16) -> Self {
        Self {
            state,
            rules,
            style,
            modern: coordination::modern(),
            fire: coordination::TeamFire::default(),
            assignment: tactics::Assignments::default(),
            rows: [const { std::cell::OnceCell::new() }; MAX_ACTORS],
        }
    }

    fn row(&self, i: usize) -> Observation {
        *self.rows[i].get_or_init(|| {
            let a = &self.rules.actors[i];
            self.state
                .observe(self.rules, a, !matches!(a.role, Role::Player { .. }))
        })
    }

    fn report(&self, a: &Actor, p: Point) -> Option<Report> {
        // 队友只能上报当步亲眼看见的位置，不传射击目标，不续期历史记忆。
        let seen = self.state.tick.saturating_sub(1);
        self.rules
            .actors
            .iter()
            .enumerate()
            .filter(|(_, v)| v.team == a.team && v.id != a.id && self.state.bodies[&v.id].hp > 0)
            .filter_map(|(i, v)| self.row(i).seen.map(|(_, q)| (v.id, q)))
            .min_by(|a, b| {
                distance(p, a.1)
                    .total_cmp(&distance(p, b.1))
                    .then(a.0.cmp(&b.0))
            })
            .map(|(_, position)| Report {
                position,
                seen,
                expires: seen + u32::from(self.rules.memory),
            })
    }
}

impl State {
    // 最近的地形可见者和最近能打到的目标可能不同。共用一次地形查询，
    // 仅当候选有机会成为首选射击目标时，再检查沿线实体。移动后仍由 resolve 复核。
    pub(super) fn observe(&self, r: &Rules, actor: &Actor, need_aim: bool) -> Observation {
        let Some(observer) = self.bodies.get(&actor.id) else {
            return Observation::default();
        };
        let p = observer.position;
        let mut result = Observation::default();
        let mut nearest = (f64::INFINITY, 0u16);
        let mut clear = nearest;
        for other in r.actors.iter().filter(|e| e.team != actor.team) {
            let Some(body) = self.bodies.get(&other.id).filter(|b| b.hp > 0) else {
                continue;
            };
            let q = body.position;
            let key = (distance(p, q), other.id);
            if key.0 > f64::from(actor.sight)
                || (key >= nearest && (!need_aim || key >= clear))
                || !self.space.clear(p, q, 50)
            {
                continue;
            }
            if key < nearest {
                nearest = key;
                result.seen = Some((other.id, q));
            }
            if need_aim
                && key < clear
                && !self.bodies.iter().any(|(&id, b)| {
                    b.hp > 0
                        && id != actor.id
                        && id != other.id
                        && intersects(p, q, b.position, f64::from(R))
                })
            {
                clear = key;
                result.aim = Some(other.id);
            }
        }
        result
    }

    fn investigate(&self, vision: &Vision<'_>, a: &Actor, b: &mut Body) -> Option<Point> {
        let r = vision.rules;
        let p = b.position;
        if vision.style >= 2
            && let Some(info) = vision.report(a, p)
            && info.seen < self.tick
            && info.expires > self.tick
        {
            b.last_known = Some((info.position, info.expires));
        } else if let Some((_, q)) = self
            .noise
            .iter()
            .filter(|(team, q)| {
                if *team == a.team {
                    return false;
                }
                let d = distance(p, *q);
                let range = f64::from(a.hearing);
                // 半径一半以内隔墙也能听到，外圈才需要地形衰减检查。
                d <= range * 0.5 || (d <= range && self.space.clear(p, *q, 50))
            })
            .min_by(|x, y| distance(p, x.1).total_cmp(&distance(p, y.1)))
        {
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
        vision: &Vision<'_>,
        index: usize,
        b: &mut Body,
    ) -> (Point, Option<u16>) {
        let r = vision.rules;
        let a = &r.actors[index];
        let p = b.position;
        let Observation {
            seen: mut visible,
            mut aim,
        } = vision.row(index);
        if vision.modern && vision.style >= 2 && aim.is_some() {
            let prior = b.order.as_ref().and_then(|o| o.observed);
            if b.ready <= self.tick {
                aim = vision.fire.assign(vision, a, p, prior);
            } else if let Some(id) = prior
                && aim != Some(id)
                && let Some(target) = self.bodies.get(&id)
                && target.hp > 0
                && self.visible(p, target.position, a.sight)
                && !self.bodies.iter().any(|(&other, v)| {
                    other != id
                        && other != a.id
                        && v.hp > 0
                        && intersects(p, target.position, v.position, f64::from(R))
                })
            {
                aim = Some(id);
            }
            if let Some(id) = aim {
                visible = Some((id, self.bodies[&id].position));
            }
        }
        let seen = visible.map(|(_, q)| q);
        let shot = aim.filter(|_| b.ready <= self.tick);
        if let Some(q) = seen {
            b.last_known = Some((q, self.tick.saturating_sub(1) + u32::from(r.memory)));
        }
        let memory = if seen.is_none() {
            self.investigate(vision, a, b)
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
        let advanced = vision.advanced();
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
        let stalled = if vision.modern && a.speed > 0 && !new_mode {
            prior
                .as_ref()
                .filter(|o| distance(p, o.start) < 0.001 && distance(p, o.via) > 50.)
                .map_or(0, |o| o.stalled.saturating_add(1))
        } else {
            0
        };
        let refresh = prior.as_ref().is_none_or(|o| {
            o.renew <= self.tick
                || (vision.modern && b.mode==Mode::Follow && matches!(a.role, Role::Partner{leader}
                    if self.bodies[&leader].hp==0 || (vision.escort() && o.renew <= self.tick + 8)
                        || (!vision.escort() && distance(p,self.bodies[&leader].position)<1100.)))
                || (vision.modern && b.mode==Mode::Investigate && o.task==Task::Investigate
                    && memory.is_some_and(|q|distance(q, o.contact.unwrap_or(o.goal))>350.))
                || (advanced && !cover_valid && b.mode==Mode::Chase
                    && (aim!=o.observed || seen.zip(o.contact).is_some_and(|(q,old)| distance(q,old)>500.)))
                || (!cover_valid
                    && (new_mode
                        || o.task == Task::Cover
                        || wait == u32::from(a.cooldown).saturating_sub(1)))
        });
        let facing = aim.map(|id| self.bodies[&id].position).or(seen);
        let mut order = if refresh {
            let (task, goal) = if let Some(q) = seen {
                let support = advanced && wait > 8 && aim.is_some_and(|id| vision.hold_lane(a, id));
                let cover = if wait > 8 && !support {
                    self.shelter(a, p, q, f64::from(a.speed) * f64::from(wait - 5))
                } else {
                    None
                };
                if let Some(t) = cover.filter(|&t| !advanced || !vision.claimed(a.team, t)) {
                    (Task::Cover, t)
                } else if aim.is_none()
                    && let Some((id, _)) = visible
                    && let Some(lane) = self.clear_lane(a, p, id, q)
                {
                    (Task::Flank, lane)
                } else if advanced && let Some(target) = aim {
                    vision.combat_goal(a, p, target, q)
                } else {
                    self.course(r, a, p, q, vision.style >= 2)
                }
            } else if let Some(q) = memory {
                if cover_valid {
                    (Task::Cover, prior.as_ref().unwrap().goal)
                } else if advanced {
                    (Task::Investigate, vision.search_goal(a, p, q))
                } else {
                    (Task::Investigate, q)
                }
            } else if let Role::Partner { leader } = a.role {
                let lead = &self.bodies[&leader];
                if lead.hp == 0 || (!vision.escort() && distance(p, lead.position) < 1100.) {
                    return ([0.; 2], None);
                }
                let goal = if vision.escort() {
                    vision.formation(a, leader, p)
                } else {
                    lead.position
                };
                (Task::Follow, goal)
            } else if vision.modern && a.speed > 0 && distance(p, a.spawn.map(f64::from)) > 100. {
                // 调查超时后只按出生岗哨归位，不能继续读取墙后玩家的位置。
                (Task::Regroup, a.spawn.map(f64::from))
            } else {
                return ([0.; 2], None);
            };
            let via = if advanced && let Some(next) = vision.avoid_allies(a, p, goal) {
                next
            } else if self.space.clear(p, goal, R) {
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
                observed: None,
                contact: if advanced { seen.or(memory) } else { None },
                start: p,
                stalled: 0,
                renew: self.tick + 12,
            }
        } else {
            prior.unwrap()
        };
        order.aim = facing;
        order.start = p;
        order.stalled = stalled;
        // 目标编号不跨脱战或调查阶段持有；未实际开枪时只维持仍然可见的锁定。
        order.observed = aim;
        if stalled >= 3
            && stalled % 3 == 0
            && order.task != Task::Cover
            && let Some(t) = self.sidestep(a, p, order.via)
        {
            order.via = t;
            order.stalled = 0;
            order.renew = self.tick + u32::from(760_u16.div_ceil(a.speed)).min(30);
        }
        let travel = distance(p, order.via).min(f64::from(a.speed));
        let step = toward(p, order.via).map(|x| x * travel);
        if travel >= distance(p, order.via) && order.via != order.goal {
            order.renew = self.tick + 1;
        }
        if advanced {
            vision.reserve(a, &order);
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
    fn claimed_search_fallback_holds_instead_of_stacking() {
        let actor = |id, at| Actor {
            id, team: 2, role: Role::Guard, spawn: at, hp: 10, sight: 3000,
            hearing: 0, speed: 70, power: 10, cooldown: 10,
        };
        let mut open = vec![false; 64];
        // 只打开脚点和旧目击点，所有侧翼候选均落在关闭格，验证有界回退。
        for (x, z) in [(1, 1), (3, 1), (1, 6), (1, 3)] {
            open[z * 8 + x] = true;
        }
        let mut r = Rules {
            width: 8, open,
            actors: vec![actor(1, [1500, 6500]), actor(10, [1500, 1500]), actor(11, [3500, 1500])],
            memory: 6, respawn: None, score_limit: None, squad: Some(2),
            arena_xp: None, checkpoints: vec![],
        };
        r.actors[0].team = 1;
        r.actors[0].role = Role::Player { slot: 0 };
        let s = State::start(&r).unwrap();
        let v = Vision::new(&s, &r, 2);
        let known = [1500., 3500.];
        let first = &r.actors[1];
        v.reserve(first, &Order {
            task: Task::Investigate, goal: known, via: known, renew: 0,
            aim: None, observed: None, contact: Some(known), start: known, stalled: 0,
        });
        let second = &r.actors[2];
        let p = s.bodies[&second.id].position;
        assert_eq!(v.search_goal(second, p, known), p);
        assert!(!v.claimed(2, p));
    }
    #[test]
    fn observations_match_independent_scans_and_expire_with_the_step() {
        let mut r = field();
        // 三个阵营，同时覆盖等距目标、射线遮挡、视野边界、倒地与换序。
        r.actors[3].team = 3;
        for mask in 0..32u8 {
            r.actors.rotate_left(1);
            r.open[3 * 8 + 3] = mask & 1 == 0;
            let mut state = State::start(&r).unwrap();
            for a in &r.actors {
                if mask & (2 << (a.id % 4)) != 0 {
                    state.bodies.get_mut(&a.id).unwrap().hp = 0;
                }
            }
            for range in [1, 1000, 3000, 6000] {
                for a in &mut r.actors {
                    a.sight = range;
                }
                let vision = Vision::new(&state, &r, 2);
                assert!(vision.rows.iter().all(|v| v.get().is_none()));
                for (i, a) in r.actors.iter().enumerate() {
                    let p = state.bodies[&a.id].position;
                    let mut all: Vec<_> = r
                        .actors
                        .iter()
                        .filter_map(|e| {
                            let b = &state.bodies[&e.id];
                            (e.team != a.team && b.hp > 0 && state.visible(p, b.position, range))
                                .then_some((e.id, b.position))
                        })
                        .collect();
                    all.sort_by(|x, y| {
                        distance(p, x.1)
                            .total_cmp(&distance(p, y.1))
                            .then(x.0.cmp(&y.0))
                    });
                    let aim = all
                        .iter()
                        .find(|(id, q)| {
                            !state.bodies.iter().any(|(&k, b)| {
                                k != a.id
                                    && k != *id
                                    && b.hp > 0
                                    && intersects(p, *q, b.position, f64::from(R))
                            })
                        })
                        .map(|v| v.0);
                    assert_eq!(vision.row(i).seen, all.first().copied());
                    assert_eq!(state.target(&r, a), aim);
                    if !matches!(a.role, Role::Player { .. }) {
                        assert_eq!(vision.row(i).aim, aim);
                    }
                }
                assert_eq!(
                    vision.rows.iter().filter(|v| v.get().is_some()).count(),
                    r.actors.len()
                );
            }
        }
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

#[cfg(test)]
#[path = "squad_coordination_tests.rs"]
mod squad_coordination_tests;
