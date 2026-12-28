//! 进阶小队只认此步视线、已发出的声音与队友报告。每名队员保有独立的锁定和失联时间。
use super::*;

fn ground(a: V, b: V) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

fn heading(from: V, to: V) -> V {
    math::normalize([to[0] - from[0], 0., to[2] - from[2]]).unwrap_or([0., 0., 1.])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Vision,
    Radio,
    Noise,
}

#[derive(Clone, Copy)]
struct Contact {
    at: V,
    tick: u64,
    source: Source,
}

#[derive(Clone, Copy)]
struct Position {
    // hide 与 peek 是同一掩体的相邻可走格，分开管理，避免隔着掩体原地瞄准。
    hide: Option<Cell>,
    peek: Cell,
    mark: V,
    expires: u64,
}

#[derive(Default)]
struct Order {
    last: Option<Contact>,
    visible: bool,
    tracking: u16,
    first_heard: u64,
    lock: u16,
    ready: u64,
    conceal_until: u64,
    route: Option<Position>,
    moved_from: V,
    check_motion: u64,
    reverse: bool,
    last_step: Option<u64>,
}

pub(super) struct Squad {
    orders: Vec<Order>,
    support: Option<usize>,
    handoff: u64,
}

impl Squad {
    pub(super) fn new(count: usize) -> Self {
        Self {
            orders: (0..count)
                .map(|i| Order {
                    ready: 78 + i as u64 * 13,
                    ..Default::default()
                })
                .collect(),
            support: None,
            handoff: 0,
        }
    }
    #[cfg(test)]
    pub(super) fn support(&self) -> Option<usize> {
        self.support
    }

    pub(super) fn visible(&self, index: usize) -> bool {
        self.orders[index].visible
    }

    pub(super) fn observe(
        &mut self,
        arena: &Arena,
        bots: &[Bot],
        scene: &scene::Scene,
        bounds: &pick::BoundsCache,
        eye: V,
        tick: u64,
        noise: Option<(V, bool)>,
    ) {
        for (b, o) in bots.iter().zip(&mut self.orders) {
            let chest = math::add(b.at, [0., 1.20, 0.]);
            let distance = math::length(math::sub(eye, chest));
            let ahead = math::dot(heading(b.at, b.sense.gaze()), heading(b.at, eye));
            o.visible = b.hp > 0
                && distance <= 22.
                && (distance < 1.3 || ahead > 0.24)
                && Ray::between(eye, chest).is_some_and(|r| {
                    matches!(
                        bounds.segment(scene, &r, distance + 0.35, None).0,
                        pick::PickOutcome::Hit(h) if h.object_id == b.id
                    )
                });
            if !o.visible || o.last_step.and_then(|t| t.checked_add(1)) != Some(tick) {
                o.tracking = 0;
                o.lock = 0;
            }
            o.last_step = Some(tick);
            if b.hp == 0 {
                o.last = None;
                o.route = None;
                continue;
            }
            if o.visible {
                o.tracking = o.tracking.saturating_add(1);
                o.last = Some(Contact {
                    at: eye,
                    tick,
                    source: Source::Vision,
                });
            } else if let Some((sound, loud)) = noise {
                // 普通脚步不能覆盖刚失去的直接视野；墙后声源只给粗略方位。
                let occluded = blocked(arena, chest, sound);
                let radius = match (loud, occluded) {
                    (true, false) => 32.,
                    (true, true) => 23.,
                    (false, false) => 10.,
                    (false, true) => 5.,
                };
                let fresh = o
                    .last
                    .is_some_and(|m| m.source != Source::Noise && tick.saturating_sub(m.tick) < 54);
                if !fresh && ground(b.at, sound) < radius {
                    let quantum = if occluded { 3. } else { 1.5 };
                    let quantize = |x: f32| (x / quantum).round() * quantum;
                    // 连续枪声更新搜索位置，不能每发重置反应时间让队员永远停在原地。
                    if !o.last.is_some_and(|m| {
                        m.source == Source::Noise && tick.saturating_sub(m.tick) <= 66
                    }) {
                        o.first_heard = tick;
                    }
                    o.last = Some(Contact {
                        at: [quantize(sound[0]), 1.4, quantize(sound[2])],
                        tick,
                        source: Source::Noise,
                    });
                }
            }
            if o.last.is_some_and(|m| tick.saturating_sub(m.tick) > 360) {
                o.last = None;
                o.route = None;
            }
        }
        // 转发只来自当前亲眼确认的队友，失联时不能往复广播给彼此续期。
        for (i, bot) in bots.iter().enumerate() {
            if bot.hp == 0 || self.orders[i].visible {
                continue;
            }
            if self.orders[i]
                .last
                .is_some_and(|m| tick.saturating_sub(m.tick) < 16)
            {
                continue;
            }
            if let Some(report) = self.orders.iter().zip(bots).find_map(|(o, b)| {
                (o.visible && o.tracking >= 12 && ground(b.at, bot.at) <= 19.)
                    .then_some(o.last)
                    .flatten()
            }) {
                self.orders[i].last = Some(Contact {
                    source: Source::Radio,
                    ..report
                });
            }
        }
        // 掩护位要求有真实视野。轮换不依赖容器遍历副作用，伤亡/失联时立即补位。
        let eligible = |i: usize| {
            self.orders[i].visible && tick >= bots[i].hurt && tick >= bots[i].disarm_until
        };
        if tick >= self.handoff || !self.support.is_some_and(eligible) {
            let start = self.support.map_or(0, |i| i + 1);
            self.support = (0..bots.len())
                .map(|i| (start + i) % bots.len())
                .find(|&i| eligible(i));
            self.handoff = tick + 147;
        }
        // 每个掩体有独占的进出格。连续卡住就改选另一侧，不每帧重跑 A*。
        for (i, b) in bots.iter().enumerate() {
            let Some(memory) = self.orders[i].last else {
                continue;
            };
            let o = &mut self.orders[i];
            if tick >= o.check_motion {
                if o.route.is_some() && b.goal.is_some() && ground(o.moved_from, b.at) < 0.18 {
                    o.route = None;
                    o.reverse = !o.reverse;
                }
                o.moved_from = b.at;
                o.check_motion = tick + 66;
            }
            if o.route
                .is_some_and(|p| tick < p.expires && ground(memory.at, p.mark) < 3.5)
            {
                continue;
            }
            let side = if (i % 2 == 0) ^ o.reverse { 1. } else { -1. };
            let prefer = flank_point(b.at, memory.at, side);
            let mut pos = best_cover(arena, b.at, memory.at, prefer, &self.orders, i);
            if pos.is_none() {
                let cell = arena
                    .nearest(prefer)
                    .filter(|&p| reachable(arena, b.at, p))
                    .or_else(|| arena.nearest(memory.at));
                pos = cell.map(|peek| Position {
                    peek,
                    hide: None,
                    mark: memory.at,
                    expires: 0,
                });
            }
            if let Some(p) = &mut pos {
                p.expires = tick + 117 + 7 * (i % 4) as u64;
            }
            self.orders[i].route = pos;
        }
    }

    pub(super) fn decide(
        &mut self,
        i: usize,
        b: &mut Bot,
        arena: &Arena,
        gun: Gun,
        tick: u64,
    ) -> (Cell, Motion, bool, bool, bool) {
        let o = &mut self.orders[i];
        let here = arena.nearest(b.at).expect("队员出生与位移必须在可走格");
        let Some(m) = o.last else {
            let to = b.sense.patrol(tick, b.at);
            let goal = arena.nearest(to).unwrap_or(here);
            return (
                goal,
                if goal == here {
                    Motion::Hold
                } else {
                    Motion::Advance
                },
                false,
                false,
                false,
            );
        };
        let elapsed = tick.saturating_sub(m.tick);
        let dist = ground(b.at, m.at);
        let watching = self.support == Some(i);
        let listening = m.source == Source::Noise && tick.saturating_sub(o.first_heard) < 16;
        let hurt = tick < b.hurt || tick < b.disarm_until;
        if hurt {
            o.conceal_until = o.conceal_until.max(tick + 38);
        }
        let hide = o.route.and_then(|p| p.hide);
        let crouching = hide.is_some() && tick < o.conceal_until;
        let peek = o.route.map(|p| p.peek).unwrap_or(here);
        let close = dist < 4.3;
        // 掩护位负责压制，突进位优先抵达掩体边缘，近距离或长时间暴露时可就地还击。
        let (aim, recycle): (u16, u64) = match gun {
            Gun::Mp5 => (19, 81),
            Gun::Ak47 => (25, 110),
            Gun::Pulse => (26, 102),
            Gun::Rail => (41, 173),
        };
        let firing_lane = watching || close || o.tracking > 79 || here == peek;
        let aiming = o.visible
            && !hurt
            && !crouching
            && firing_lane
            && tick + u64::from(aim) >= o.ready
            && o.tracking > 10;
        o.lock = if aiming { o.lock.saturating_add(1) } else { 0 };
        let fire = aiming && o.lock >= aim && tick >= o.ready;
        if fire {
            o.lock = 0;
            o.ready = tick + recycle;
            o.conceal_until = tick + 46;
        }
        let searching = !o.visible && !listening && (elapsed > 66 || m.source == Source::Noise);
        let goal = if crouching {
            hide.unwrap_or(here)
        } else if searching {
            // 走到最后已知位置附近后向两侧搜索；不再用玩家当前位置规划。
            if dist < 1.8 {
                peek
            } else {
                arena.nearest(m.at).unwrap_or(here)
            }
        } else {
            peek
        };
        let motion = if aiming || fire || (listening && !crouching) {
            Motion::Hold
        } else if o.visible && dist < 2.6 && !crouching {
            Motion::Retreat
        } else if watching && o.visible && !crouching && dist < 14. {
            if (tick / 52 + i as u64) % 2 == 0 {
                Motion::Left
            } else {
                Motion::Right
            }
        } else if goal != here && ground(arena.center(goal), b.at) > 0.33 {
            Motion::Advance
        } else {
            Motion::Hold
        };
        let face = if searching && dist < 2.5 {
            // 失去视线后做有限弧度扫视，面向探查方向而不透视目标。
            let dir = heading(b.at, arena.center(peek));
            let angle = (elapsed as f32 * 0.039).sin() * 1.2;
            let (s, c) = angle.sin_cos();
            math::add(
                b.at,
                [dir[0] * c - dir[2] * s, 1.4, dir[0] * s + dir[2] * c],
            )
        } else {
            m.at
        };
        b.sense.direct(
            tick,
            face,
            o.visible,
            !watching && !searching && motion == Motion::Advance,
            listening,
        );
        (goal, motion, aiming, fire, false)
    }
}

fn flank_point(at: V, target: V, side: f32) -> V {
    let d = heading(at, target);
    math::add(
        target,
        [
            side * 5. * d[2] - 3. * d[0],
            0.,
            -side * 5. * d[0] - 3. * d[2],
        ],
    )
}

fn reachable(arena: &Arena, at: V, cell: Cell) -> bool {
    arena
        .nearest(at)
        .is_some_and(|start| route(arena.w, arena.h, &arena.cost, start, cell, true).is_some())
}

// 只用于估计掩体和声音遮挡，实弹必须通过真实三角形检测。
fn blocked(arena: &Arena, from: V, to: V) -> bool {
    arena.obstacles.iter().any(|[lo, hi]| {
        let (mut enter, mut exit) = (0_f32, 1_f32);
        for axis in 0..3 {
            let d = to[axis] - from[axis];
            if d.abs() < 1e-6 {
                if from[axis] < lo[axis] || from[axis] > hi[axis] {
                    return false;
                }
            } else {
                let a = (lo[axis] - from[axis]) / d;
                let b = (hi[axis] - from[axis]) / d;
                enter = enter.max(a.min(b));
                exit = exit.min(a.max(b));
                if enter > exit {
                    return false;
                }
            }
        }
        true
    })
}

fn best_cover(
    arena: &Arena,
    at: V,
    mark: V,
    prefer: V,
    orders: &[Order],
    me: usize,
) -> Option<Position> {
    let (x, z) = arena.nearest(at)?;
    let mut spots = vec![];
    for row in z.saturating_sub(11)..=(z + 11).min(arena.h - 1) {
        for col in x.saturating_sub(11)..=(x + 11).min(arena.w - 1) {
            if arena.cost[row * arena.w + col] == 0 {
                continue;
            }
            let hide = (col, row);
            let p = arena.center(hide);
            if ground(p, mark) < 3. || !blocked(arena, mark, math::add(p, [0., 1.2, 0.])) {
                continue;
            }
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (Some(u), Some(v)) = (col.checked_add_signed(dx), row.checked_add_signed(dz))
                else {
                    continue;
                };
                if u >= arena.w || v >= arena.h || arena.cost[v * arena.w + u] == 0 {
                    continue;
                }
                let peek = (u, v);
                let q = arena.center(peek);
                if blocked(arena, mark, math::add(q, [0., 1.2, 0.])) {
                    continue;
                }
                if orders.iter().enumerate().any(|(i, o)| {
                    i != me
                        && o.route
                            .is_some_and(|other| ground(q, arena.center(other.peek)) < 1.9)
                }) {
                    continue;
                }
                let score = ground(at, p) + 0.72 * ground(q, prefer);
                spots.push((score, hide, peek));
            }
        }
    }
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    spots.into_iter().take(3).find_map(|(_, hide, peek)| {
        reachable(arena, at, hide).then_some(Position {
            hide: Some(hide),
            peek,
            mark,
            expires: 0,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_has_a_reachable_hidden_and_exposed_cell() {
        let mut arena = Arena {
            origin: [-10., 0., -10.],
            w: 40,
            h: 40,
            cost: vec![1; 1600],
            obstacles: vec![[[-1., 0., -0.25], [1., 2.3, 0.25]]],
        };
        for z in 18..=21 {
            for x in 17..=22 {
                arena.cost[z * 40 + x] = 0;
            }
        }
        let at = [0., 0., 2.];
        let eye = [0., 1.6, -4.];
        let p = best_cover(&arena, at, eye, [3., 0., 0.], &[], 0).unwrap();
        let a = arena.center(p.hide.unwrap());
        let b = arena.center(p.peek);
        assert!(ground(a, b) <= 0.5);
        assert!(blocked(&arena, eye, math::add(a, [0., 1.2, 0.])));
        assert!(!blocked(&arena, eye, math::add(b, [0., 1.2, 0.])));
        arena.obstacles.clear();
        assert!(best_cover(&arena, at, eye, [3., 0., 0.], &[], 0).is_none());
    }
}
