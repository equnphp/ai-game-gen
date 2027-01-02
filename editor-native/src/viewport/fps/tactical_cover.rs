//! 进阶小队只认此步视线、已发出的声音与队友报告。每名队员保有独立的锁定和失联时间。
use super::*;

fn ground(a: V, b: V) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

fn heading(from: V, to: V) -> V {
    math::normalize([to[0] - from[0], 0., to[2] - from[2]]).unwrap_or([0., 0., 1.])
}

// 头部观察点由固定步角色高度决定，不受模型细节等级和渲染插帧影响。
// 同一个哨兵的枪、手、头共用 ID，整个人都要跳过，不能把伸出墙外的枪当成眼睛。
const EYES: V = [0., 1.68, 0.];
fn clear_segment(
    scene: &scene::Scene,
    bounds: &pick::BoundsCache,
    owner: &str,
    from: V,
    to: V,
) -> bool {
    Ray::between(from, to).is_some_and(|r| {
        let distance = math::length(math::sub(to, from));
        distance.is_finite()
            && matches!(
                bounds.segment(scene, &r, distance, Some(owner)).0,
                pick::PickOutcome::Miss
            )
    })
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

#[derive(Clone, Copy)]
struct Sector {
    lead: usize,
    rank: usize,
    stage: u8,
    mark: V,
    axis: V,
    cell: Option<Cell>,
}

#[derive(Default)]
struct Order {
    sector: Option<Sector>,
    last: Option<Contact>,
    visible: bool,
    clear_shot: bool,
    safe_throw: bool,
    tracking: u16,
    first_heard: u64,
    lock: u16,
    ready: u64,
    conceal_until: u64,
    route: Option<Position>,
    investigate: Option<Cell>,
    scout_changed: bool,
    checked_report: Option<(V, Option<Cell>)>,
    moved_from: V,
    check_motion: u64,
    reverse: bool,
    last_step: Option<u64>,
}

impl Order {
    fn listening(&self, tick: u64) -> bool {
        self.last.is_some_and(|m| {
            m.source == Source::Noise && tick.saturating_sub(self.first_heard) < 16
        })
    }

    fn searching(&self, tick: u64) -> bool {
        !self.visible
            && !self.listening(tick)
            && self
                .last
                .is_some_and(|m| m.source == Source::Noise || tick.saturating_sub(m.tick) > 66)
    }
}

pub(super) struct Squad {
    orders: Vec<Order>,
    eye_to_torso: f32,
    support: Option<usize>,
    handoff: u64,
    // 只有明确配出不同枪械的小队才分配火力角色。旧的统一武器关沿用原轮换。
    mixed: Vec<Gun>,
    next_volley: u64,
}

impl Squad {
    pub(super) fn new(count: usize, player_height: f32) -> Self {
        Self {
            eye_to_torso: player_height * (EYE_RATIO - 0.62),
            orders: (0..count)
                .map(|i| Order {
                    ready: 78 + i as u64 * 13,
                    ..Default::default()
                })
                .collect(),
            support: None,
            handoff: 0,
            mixed: Vec::new(),
            next_volley: 0,
        }
    }
    pub(super) fn assign_loadout(&mut self, equipment: &[Equipment]) -> bool {
        self.mixed.clear();
        for o in &mut self.orders {
            o.sector = None;
            o.investigate = None;
        }
        self.next_volley = 0;
        if equipment.len() != self.orders.len()
            || !equipment.windows(2).any(|pair| pair[0].gun != pair[1].gun)
        {
            return false;
        }
        self.mixed.extend(equipment.iter().map(|gear| gear.gun));
        true
    }
    #[cfg(test)]
    pub(super) fn sector(&self, i: usize) -> Option<(usize, usize, Option<Cell>)> {
        self.orders[i].sector.map(|o| (o.lead, o.rank, o.cell))
    }
    #[cfg(test)]
    pub(super) fn support(&self) -> Option<usize> {
        self.support
    }

    // 脱离危险后必须重新锁定。保留真实枪械冷却和最后目击点，避免取消动作刷射速。
    pub(super) fn disengage(&mut self, i: usize, tick: u64) {
        let o = &mut self.orders[i];
        o.lock = 0;
        o.tracking = 0;
        o.ready = o.ready.max(tick + 12);
        o.route = None;
        o.safe_throw = false;
        if self.support == Some(i) {
            self.support = None;
        }
    }
    pub(super) fn visible(&self, index: usize) -> bool {
        self.orders[index].visible
    }

    pub(super) fn safe_throw(&self, index: usize) -> bool {
        self.orders[index].safe_throw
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
        let torso = math::sub(eye, [0., self.eye_to_torso, 0.]);
        for (i, (b, o)) in bots.iter().zip(&mut self.orders).enumerate() {
            let chest = math::add(b.at, [0., 1.20, 0.]);
            let eyes = math::add(b.at, EYES);
            let distance = math::length(math::sub(eye, eyes));
            // 朝向取上一步已经转到的方向。收到身后的通报不能立刻获得背后的视野。
            let facing = b.locomotion.target(b.at, b.sense.gaze());
            let ahead = math::dot(heading(b.at, facing), heading(b.at, eye));
            o.visible = b.hp > 0
                && distance <= 22.
                && (distance < 1.3 || ahead > 0.24)
                && clear_segment(scene, bounds, &b.id, eyes, eye);
            // 眼睛越过矮墙不等于枪口能越过。队友横穿也要打断瞄准，实际命中仍由弹丸判定。
            o.clear_shot = o.visible
                && sentinel::muzzle(scene, b.slot).is_some_and(|muzzle| {
                    clear_segment(scene, bounds, &b.id, chest, muzzle)
                        && clear_segment(scene, bounds, &b.id, muzzle, torso)
                });
            // 准备投掷前只评估本步已知的目标区。反弹及离手后队友的走位仍按原规则结算。
            o.safe_throw = o.visible
                && !bots.iter().enumerate().any(|(j, ally)| {
                    j != i && ally.hp > 0 && ground(ally.at, eye) < BLAST_RADIUS + SENTINEL_RADIUS
                });
            if !o.clear_shot {
                o.lock = 0;
            }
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
                .is_some_and(|m| m.source != Source::Noise && tick.saturating_sub(m.tick) < 16)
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
        // 开火后正在回掩体、受伤、投掷或被挡枪时交棒，不能把压制任务留给暂时无法开火的人。
        let able = |i: usize| {
            self.orders[i].clear_shot
                && tick >= bots[i].hurt
                && tick >= bots[i].disarm_until
                && bots[i].locomotion.toss.is_none()
        };
        let eligible = |i: usize| able(i) && tick >= self.orders[i].conceal_until;
        if tick >= self.handoff || !self.support.is_some_and(eligible) {
            let start = self.support.map_or(0, |i| i + 1);
            self.support = (0..bots.len())
                .map(|i| (start + i) % bots.len())
                .filter(|&i| eligible(i))
                // 仅用本步能清晰看到的距离。轮换时优先交给有射角的其他人，避免长枪一直占位。
                .min_by_key(|&i| {
                    let Some(&gun) = self.mixed.get(i) else { return (false, 0, 0) };
                    let d = ground(bots[i].at, eye);
                    let reach = match gun {
                        Gun::Mp5 => 4., Gun::Ak47 => 10., Gun::Pulse => 8., Gun::Rail => 17.,
                    };
                    (self.support == Some(i), self.orders[i].ready.saturating_sub(tick) / 60,
                        ((d - reach).abs() * 10.) as u32)
                })
                // 没有接替者也没有隐蔽位时，原掩护手保持射角，不在两枪间盲目冲锋。
                .or_else(|| {
                    self.support
                        .filter(|&i| able(i) && self.orders[i].route.and_then(|p| p.hide).is_none())
                });
            self.handoff = tick + 147;
        }
        if !self.mixed.is_empty() {
            if self.orders.iter().any(|o| o.sector.is_some() || o.searching(tick)) {
                self.cordon(bots, arena, tick);
            } else {
                for o in &mut self.orders { o.scout_changed = false; }
            }
        } else {
        // 原武器策略维持单人查探与既有行动顺序。
        // 只使用全队移动前的坐标，距离相同按固定槽位排序，避免遍历次序影响行动。
        for (i, bot) in bots.iter().enumerate() {
            let order = &self.orders[i];
            let lead = order
                .last
                .filter(|_| order.searching(tick))
                .and_then(|report| {
                    self.orders
                        .iter()
                        .zip(bots)
                        .enumerate()
                        .filter_map(|(index, (other, ally))| {
                            let point = other.last?.at;
                            (ally.hp > 0
                                && tick >= ally.hurt
                                && tick >= ally.disarm_until
                                && tick >= other.conceal_until
                                && other.searching(tick)
                                && ground(point, report.at) < 3.5)
                                .then(|| (index, ground(ally.at, point)))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(k, _)| k)
                });
            let order = &mut self.orders[i];
            let was_scout = order.investigate.is_some();
            order.investigate = None;
            if lead == Some(i)
                && let Some(report) = order.last
            {
                // 只在报告点变化时验证连通。场地固定，窄处不可达的结果也必须缓存。
                if order.checked_report.is_none_or(|(at, _)| at != report.at) {
                    let cell = arena
                        .nearest(report.at)
                        .filter(|&p| reachable(arena, bot.at, p));
                    order.checked_report = Some((report.at, cell));
                }
                order.investigate = order.checked_report.and_then(|(_, cell)| cell);
            }
            order.scout_changed = was_scout != order.investigate.is_some();
        }
        }
        // 每个掩体有独占的进出格。连续卡住就改选另一侧，不每帧重跑 A*。
        for (i, b) in bots.iter().enumerate() {
            if self.orders[i].investigate.is_some() {
                // 搜索期间释放原掩体，交给仍需躲避火力的成员；退出搜索后重新竞选。
                self.orders[i].route = None;
                continue;
            }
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
                // 空旷地也错开落脚位。只尝试有限组侧向偏移，不能把所有人送到同一格。
                let cell = [1., 1.5, 0.55, -1., -1.5]
                    .into_iter()
                    .filter_map(|factor| arena.nearest(flank_point(b.at, memory.at, side * factor)))
                    .filter(|&cell| !reserved(arena, &self.orders, i, cell))
                    .take(3)
                    .find(|&cell| reachable(arena, b.at, cell))
                    .or_else(|| arena.nearest(b.at));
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

    // 混编小队共享同一份报告的分区搜索。缓存中只存已听见或已上报的位置，
    // 不读取玩家实时坐标。报告更新、减员或阶段切换时才重算路线。
    fn cordon(&mut self, bots: &[Bot], arena: &Arena, tick: u64) {
        let mut candidates: Vec<usize> = bots.iter().enumerate().filter_map(|(i, b)| {
            let o = &self.orders[i];
            (b.hp > 0 && b.hurt <= tick && b.disarm_until <= tick && o.conceal_until <= tick
                && b.locomotion.toss.is_none() && o.searching(tick)).then_some(i)
        }).collect();
        // 各队员原有的掩体只有在其仍占用时才有效。清除过时的意图，避免空位被永久锁住。
        let previous: Vec<_> = self.orders.iter().map(|o| o.investigate).collect();
        for (i, o) in self.orders.iter_mut().enumerate() {
            o.investigate = None;
            if !candidates.contains(&i) { o.sector = None; }
            if bots[i].hp == 0 || o.last.is_none() || o.sector.is_some() { o.route = None; }
        }
        while let Some(&first) = candidates.first() {
            let anchor = self.orders[first].last.unwrap().at;
            let mut group = Vec::new();
            candidates.retain(|&i| {
                if ground(self.orders[i].last.unwrap().at, anchor) >= 3.5 { return true; }
                group.push(i);
                false
            });
            // 一个近战先导、左右封锁和远程后卫。分工只按武器及稳定槽号，不随距离微抖。
            group.sort_by_key(|&i| (match self.mixed[i] {
                Gun::Mp5 => 0, Gun::Pulse => 1, Gun::Ak47 => 2, Gun::Rail => 3,
            }, i));
            let lead = group[0];
            let mark = self.orders[lead].last.unwrap();
            let stage = (tick.saturating_sub(mark.tick) / 120).min(2) as u8;
            let axis = self.orders[lead].sector
                .filter(|s| s.lead == lead && ground(s.mark, mark.at) < 1.5)
                .map_or_else(|| heading(bots[lead].at, mark.at), |s| s.axis);
            for (rank, &i) in group.iter().enumerate() {
                let key = (lead, rank, stage);
                let cached = self.orders[i].sector.filter(|s| {
                    (s.lead, s.rank, s.stage) == key && ground(s.mark, mark.at) < 1.5
                        && s.cell.is_none_or(|p| !reserved(arena, &self.orders, i, p))
                });
                let sector = cached.unwrap_or_else(|| {
                    let mut goal = None;
                    let spread = 3. + f32::from(stage) * 1.3;
                    // 先导核实原点后向外清扫；侧翼不扎堆，无路时留在上一个合法掩体。
                    let (side, depth) = match rank {
                        0 => (0., f32::from(stage) * 2.),
                        1 => (spread, 1.),
                        2 => (-spread, 1.),
                        n => (if n % 2 == 0 { -2. } else { 2. }, -5. - (n - 3) as f32),
                    };
                    for delta in [0., 2., -2., 4.] {
                        let target = [mark.at[0] + axis[0] * (depth + delta) - axis[2] * side,
                            mark.at[1], mark.at[2] + axis[2] * (depth + delta) + axis[0] * side];
                        if let Some(cell) = arena.nearest(target)
                            && !reserved(arena, &self.orders, i, cell)
                            && reachable(arena, bots[i].at, cell) {
                            goal = Some(cell);
                            break;
                        }
                    }
                    Sector { lead, rank, stage, mark: mark.at, axis, cell: goal }
                });
                self.orders[i].sector = Some(sector);
                self.orders[i].investigate = sector.cell;
            }
        }
        for (o, old) in self.orders.iter_mut().zip(previous) {
            o.scout_changed |= old != o.investigate;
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
        // 查探任务交接时先撤掉上一条路径，避免新旧查探者在寻路冷却期继续向同一格拥挤。
        if o.scout_changed {
            b.goal = None;
            b.next_plan = 0;
            b.waypoints.clear();
        }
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
        let listening = o.listening(tick);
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
        let aiming = o.clear_shot
            && !hurt
            && !crouching
            && firing_lane
            && tick + u64::from(aim) >= o.ready
            && o.tracking > 10;
        o.lock = if aiming { o.lock.saturating_add(1) } else { 0 };
        // 中远距离交替开火。轮到下一名时仍需连续目视与枪口畅通，近距离自卫不等待。
        let fire = aiming && o.lock >= aim && tick >= o.ready
            && (self.mixed.is_empty() || close || tick >= self.next_volley);
        if fire {
            if !self.mixed.is_empty() && !close {
                self.next_volley = tick.saturating_add(12);
            }
            o.lock = 0;
            o.ready = tick + recycle;
            o.conceal_until = tick + 46;
        }
        let searching = o.searching(tick);
        let goal = if crouching {
            hide.unwrap_or(here)
        } else if searching {
            o.investigate.unwrap_or(peek)
        } else {
            peek
        };
        let motion = if aiming || fire || (listening && !crouching) {
            Motion::Hold
        } else if o.visible && dist < 2.6 && !crouching {
            Motion::Retreat
        } else if o.visible
            && !crouching
            && ((watching && dist < 14.) || (!o.clear_shot && here == peek))
        {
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
        let face = if searching && ground(b.at, arena.center(goal)) < 1.1 {
            // 查探者扫视外圈，侧翼队员以报告点为中心扫视，不能跟踪墙后的玩家。
            let dir = heading(
                b.at,
                if o.investigate.is_some() {
                    arena.center(peek)
                } else {
                    m.at
                },
            );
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

fn reserved(arena: &Arena, orders: &[Order], me: usize, cell: Cell) -> bool {
    let point = arena.center(cell);
    orders.iter().enumerate().any(|(i, o)| {
        i != me
            && (o
                .investigate
                .is_some_and(|p| ground(point, arena.center(p)) < 1.9)
                || o.route.is_some_and(|route| {
                    ground(point, arena.center(route.peek)) < 1.9
                        || route
                            .hide
                            .is_some_and(|p| ground(point, arena.center(p)) < 1.9)
                }))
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
                if reserved(arena, orders, me, peek) || reserved(arena, orders, me, hide) {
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
