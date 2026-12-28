//! 拆弹规则只消费已提交的目标、场地与战术。所有时间使用固定步，和渲染帧无关。
use super::*;
use crate::viewport::{math::Mat4, mesh::Mesh};
use serde_json::Value;

const PLANT: u64 = 150;
pub(in crate::viewport::fps) const DEFUSE: u64 = 210;
const REGULATION: u64 = 90 * 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::viewport::fps) enum ResultKind {
    Cleared,
    Held,
    Defused,
    Detonated,
    Fallen,
}

#[derive(Default, Clone, Copy)]
pub(in crate::viewport::fps) struct Score {
    pub us: u8,
    pub them: u8,
}
#[derive(Clone, Copy, PartialEq)]
enum Plan {
    Split,
    Rush,
    Flank,
}
pub(in crate::viewport::fps) struct Mission {
    pub sites: [V; 2],
    pub index: usize,
    pub score: Score,
    pub wins: u8,
    pub deadline: Option<u64>,
    pub progress: u64,
    pub outcome: Option<ResultKind>,
    pub in_reach: bool,
    pub holding: bool,
    carrier: usize,
    loose: Option<V>,
    planted_for: u64,
    fuse: u64,
    slot: usize,
    plan: Plan,
    orders: Vec<Order>,
}

struct Order {
    guard: Cell,
    flank: Option<Cell>,
    lock: u32,
    ready: u64,
    hide_until: u64,
    cover: Option<Cell>,
    facing: Option<V>,
}

fn distance(a: V, b: V) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

// 交互采用同一场地的实心障碍，禁止隔墙安放、回收或拆除。
fn clear(arena: &Arena, a: V, b: V) -> bool {
    !arena.obstacles.iter().any(|[lo, hi]| {
        let (mut near, mut far) = (0f32, 1f32);
        for k in 0..3 {
            let d = b[k] - a[k];
            if d.abs() < 1e-6 {
                if a[k] < lo[k] || a[k] > hi[k] {
                    return false;
                }
            } else {
                let (l, h) = ((lo[k] - a[k]) / d, (hi[k] - a[k]) / d);
                near = near.max(l.min(h));
                far = far.min(l.max(h));
                if near > far {
                    return false;
                }
            }
        }
        true
    })
}
fn ground_line(arena: &Arena, mut from: V, mut to: V) -> bool {
    from[1] = 0.22;
    to[1] = 0.22;
    clear(arena, from, to)
}
impl Mission {
    pub fn won(&self) -> bool {
        matches!(
            self.outcome,
            Some(ResultKind::Defused | ResultKind::Held | ResultKind::Cleared)
        )
    }
    pub fn finished(&self) -> bool {
        self.score.us.max(self.score.them) >= self.wins
    }
    pub fn remaining(&self, tick: u64) -> u64 {
        self.deadline
            .unwrap_or(REGULATION)
            .saturating_sub(tick)
            .div_ceil(60)
    }
    pub fn site(&self) -> V {
        self.sites[self.index]
    }
    pub fn planting(&self) -> bool {
        self.planted_for > 0 && self.deadline.is_none()
    }
    pub fn face(&self, i: usize) -> Option<V> {
        self.orders[i].facing
    }
    fn end(&mut self, result: ResultKind) {
        if self.outcome.is_some() {
            return;
        }
        self.outcome = Some(result);
        if self.won() {
            self.score.us += 1
        } else {
            self.score.them += 1
        }
    }
    // 携带者阵亡必须由队友走到掉落点拾取；不能让装置瞬移到幸存者身上。
    pub(super) fn recover(&mut self, bots: &[Bot], arena: &Arena) {
        if self.deadline.is_some() {
            return;
        }
        if bots[self.carrier].hp == 0 {
            self.planted_for = 0;
            let at = *self.loose.get_or_insert(bots[self.carrier].at);
            if let Some((i, _)) = bots
                .iter()
                .enumerate()
                .filter(|(_, b)| b.hp > 0)
                .min_by(|(_, a), (_, b)| distance(a.at, at).total_cmp(&distance(b.at, at)))
            {
                self.carrier = i;
            }
        }
        if let Some(at) = self.loose {
            let b = &bots[self.carrier];
            if b.hp > 0 && distance(at, b.at) < 0.88 && ground_line(arena, at, b.at) {
                self.loose = None;
                self.orders[self.carrier].flank = None;
            }
        }
    }
    pub(super) fn update(&mut self, bots: &[Bot], arena: &Arena, player: V, hp: u8, tick: u64) {
        if self.outcome.is_some() {
            return;
        }
        if hp == 0 {
            self.end(ResultKind::Fallen);
            return;
        }
        let site = self.site();
        if let Some(end) = self.deadline {
            // 爆炸步不再接受输入；安放后即使敌人已全灭，仍须亲手拆除。
            if tick >= end {
                self.end(ResultKind::Detonated);
                return;
            }
            self.in_reach = distance(player, site) <= 2.15 && ground_line(arena, player, site);
            if self.in_reach && self.holding {
                self.progress += 1;
                if self.progress >= DEFUSE {
                    self.end(ResultKind::Defused)
                }
            } else {
                self.progress = 0
            }
            return;
        }
        if bots.iter().all(|b| b.hp == 0) {
            self.end(ResultKind::Cleared);
            return;
        }
        if tick >= REGULATION {
            self.end(ResultKind::Held);
            return;
        }
        let b = &bots[self.carrier];
        if self.loose.is_none()
            && b.hp > 0
            && tick >= b.hurt
            && distance(b.at, site) < 1.35
            && ground_line(arena, b.at, site)
        {
            self.planted_for += 1;
            if self.planted_for >= PLANT {
                self.deadline = Some(tick + self.fuse)
            }
        } else {
            self.planted_for = 0
        }
    }
    pub(super) fn draw(&self, scene: &mut scene::Scene, bots: &[Bot], tick: u64) {
        let base = if self.deadline.is_some() {
            self.site()
        } else if let Some(at) = self.loose {
            at
        } else {
            math::add(bots[self.carrier].at, [0., 0.93, 0.])
        };
        for (n, o) in scene.objects[self.slot..self.slot + 3]
            .iter_mut()
            .enumerate()
        {
            o.world = Mat4::translation(math::add(
                base,
                [[0., 0.10, 0.], [0., 0.20, 0.], [0., 0.225, 0.]][n],
            ));
            if n == 2 {
                o.color = if self.won() {
                    [0.1, 0.96, 0.6]
                } else if self.deadline.is_some() && tick % 30 < 15 {
                    [1., 0.1, 0.03]
                } else {
                    [0.99, 0.67, 0.08]
                }
            }
        }
    }
}

impl Battle {
    pub(in crate::viewport::fps) fn configure(
        &mut self,
        scene: &mut scene::Scene,
        config: &Value,
        score: Score,
    ) -> Result<(), String> {
        let site = |i: usize| -> Result<V, String> {
            let s = &config["sites"][i];
            let p = [
                s[0].as_f64().ok_or(INVALID)? as f32,
                0.,
                s[1].as_f64().ok_or(INVALID)? as f32,
            ];
            let target = self.arena.nearest(p).ok_or(INVALID)?;
            let start = self.arena.nearest(self.previous_feet).ok_or(INVALID)?;
            if distance(p, self.arena.center(target)) > 0.5
                || !ground_line(&self.arena, p, self.arena.center(target))
                || route(
                    self.arena.w,
                    self.arena.h,
                    &self.arena.cost,
                    start,
                    target,
                    true,
                )
                .is_none()
            {
                return Err("FPS_SITE_BLOCKED".into());
            }
            Ok(p)
        };
        let sites = [site(0)?, site(1)?];
        let plan = match config["plan"].as_str() {
            Some("rush") => Plan::Rush,
            Some("flank") => Plan::Flank,
            Some("split") => Plan::Split,
            _ => return Err(INVALID.into()),
        };
        let round = usize::from(score.us + score.them);
        let index = (round + usize::from(plan == Plan::Flank)) % 2;
        let target = sites[index];
        let carrier = self
            .bots
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(a.at, target).total_cmp(&distance(b.at, target)))
            .ok_or(INVALID)?
            .0;
        let mut orders = Vec::new();
        for (i, b) in self.bots.iter().enumerate() {
            let angle = (i as f32 * 2.4) + round as f32;
            let side = if i % 2 == 0 { 1. } else { -1. };
            let guard = self
                .arena
                .nearest(math::add(target, [angle.cos() * 4., 0., angle.sin() * 4.]))
                .ok_or(INVALID)?;
            let flank = if i == carrier || plan == Plan::Rush {
                None
            } else if plan == Plan::Split && (i + 1) % self.bots.len() == carrier {
                self.arena.nearest(sites[1 - index])
            } else {
                self.arena
                    .nearest([target[0] + side * 6., 0., (b.at[2] + target[2]) * 0.5])
            };
            orders.push(Order {
                guard,
                flank,
                lock: 0,
                ready: 60 + i as u64 * 9,
                hide_until: 0,
                cover: None,
                facing: None,
            });
        }
        // 爆区和装置是无碰撞的可视物，追加在敌人和手持武器之间，不能挤占两者的槽位。
        let mut add = |mesh: Mesh, at: V, color: V| {
            scene.objects.push(scene::DrawObject {
                id: String::new(),
                name: String::new(),
                kind: "objective".into(),
                color,
                world: Mat4::translation(at),
                pickable: false,
                shape: scene::Shape::Solid { mesh },
            })
        };
        for (n, at) in sites.into_iter().enumerate() {
            let mut mesh = Mesh::default();
            for k in 0..32 {
                let angle = k as f32 * std::f32::consts::TAU / 32.;
                let p = [angle.cos() * 1.35, 0.016, angle.sin() * 1.35];
                mesh.append(&Mesh::box_mesh([0.17, 0.015, 0.17]), &Mat4::translation(p));
            }
            add(
                mesh,
                at,
                if n == 0 {
                    [1., 0.48, 0.08]
                } else {
                    [0.14, 0.8, 0.95]
                },
            );
        }
        add(
            Mesh::box_mesh([0.44, 0.20, 0.32]),
            target,
            [0.21, 0.18, 0.12],
        );
        add(
            Mesh::box_mesh([0.26, 0.05, 0.19]),
            target,
            [0.05, 0.06, 0.07],
        );
        add(Mesh::box_mesh([0.15, 0.025, 0.07]), target, [1., 0.4, 0.1]);
        let mission = Mission {
            sites,
            index,
            score,
            wins: config["roundsToWin"].as_u64().ok_or(INVALID)? as u8,
            deadline: None,
            progress: 0,
            outcome: None,
            in_reach: false,
            holding: false,
            carrier,
            loose: None,
            planted_for: 0,
            fuse: config["fuseSeconds"].as_u64().ok_or(INVALID)? * 60,
            slot: scene.objects.len() - 3,
            plan,
            orders,
        };
        mission.draw(scene, &self.bots, 0);
        self.mission = Some(mission);
        Ok(())
    }
}

// 在邻近网格中挑能切断玩家视线的点，不用穿墙看见的坐标瞄准。
fn find_cover(arena: &Arena, at: V, eye: V) -> Option<Cell> {
    let (x, y) = arena.nearest(at)?;
    let mut best = None;
    let mut cost = f32::INFINITY;
    for v in y.saturating_sub(9)..=(y + 9).min(arena.h - 1) {
        for u in x.saturating_sub(9)..=(x + 9).min(arena.w - 1) {
            if arena.cost[v * arena.w + u] == 0 {
                continue;
            }
            let cell = (u, v);
            let p = arena.center(cell);
            let from = distance(p, at);
            if from < 1. || from > cost || distance(p, eye) < 3. {
                continue;
            }
            let chest = math::add(p, [0., 1.15, 0.]);
            if !clear(arena, eye, chest) && ground_line(arena, p, at) {
                cost = from;
                best = Some(cell);
            }
        }
    }
    best
}

impl Mission {
    // 持包、分路、守包分开决策。射击只依赖本帧可见性，失去视线或受击会打断锁定。
    pub(super) fn decide(
        &mut self,
        i: usize,
        b: &Bot,
        arena: &Arena,
        eye: V,
        tick: u64,
        visible: bool,
    ) -> (Cell, Motion, bool, bool) {
        let site = self.site();
        let carrier = self.deadline.is_none() && self.carrier == i;
        let order = &mut self.orders[i];
        let mut dest = order.guard;
        let planting = carrier
            && self.loose.is_none()
            && distance(b.at, site) < 1.35
            && ground_line(arena, b.at, site);
        if carrier {
            dest = arena.nearest(self.loose.unwrap_or(site)).unwrap_or(dest);
        } else if let Some(side) = order.flank {
            if self.deadline.is_some() || tick > 680 || distance(b.at, arena.center(side)) < 1.1 {
                order.flank = None
            } else {
                dest = side
            }
        }
        let stunned = tick < b.hurt;
        let engage = visible && !stunned && !planting && (!carrier || distance(b.at, eye) < 6.);
        let mut movement = if distance(b.at, arena.center(dest)) < (if carrier {0.1} else {0.50}) {
            Motion::Hold
        } else {
            Motion::Advance
        };
        if planting {
            movement = Motion::Hold
        }
        if stunned || !engage {
            order.lock = 0
        }
        if !carrier
            && visible
            && (stunned || tick < order.ready)
            && tick >= order.hide_until
            && tick > 60
        {
            order.cover = find_cover(arena, b.at, eye);
            order.hide_until = tick + 52;
        }
        let mut aim = false;
        let mut fire = false;
        if !carrier
            && tick < order.hide_until
            && let Some(hide) = order.cover
        {
            dest = hide;
            movement = if distance(b.at, arena.center(hide)) < 0.48 {
                Motion::Hold
            } else {
                Motion::Advance
            };
            order.lock = 0;
        } else if engage && tick >= order.ready {
            order.lock += 1;
            aim = true;
            movement = Motion::Hold;
            if order.lock >= 22 + (i % 3) as u32 * 4 {
                fire = true;
                order.ready = tick + 77 + (i % 3) as u64 * 11;
                order.lock = 0;
            }
        } else if !carrier && visible && (movement == Motion::Hold || distance(b.at, eye) < 5.) {
            movement = if distance(b.at, eye) < 3. {
                Motion::Retreat
            } else if (tick / 68 + i as u64) % 2 == 0 {
                Motion::Left
            } else {
                Motion::Right
            };
        }
        if stunned && b.reaction.is_some_and(|r| r.zone == sentinel::Zone::Head) {
            movement = Motion::Hold
        }
        order.facing = if visible && !planting {
            None
        } else {
            Some(if planting { site } else { arena.center(dest) })
        };
        (dest, movement, aim, fire)
    }
}
