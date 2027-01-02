//! 高级小队第三版。只在本步真实观察中选支援位，调查只接收已知点，不查询目标的当前位置。
use super::*;
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub(super) struct Assignments {
    // move_all 按稳定角色编号处理。意向仅用于分散落点，最终移动仍须通过原有扫掠。
    claims: RefCell<Vec<(u8, Task, Point, Point)>>,
    routes: Cell<u8>,
}

impl Vision<'_> {
    pub(super) fn advanced(&self) -> bool {
        self.style >= 2 && coordination::adaptive()
    }

    pub(super) fn escort(&self) -> bool {
        matches!(self.style, 3 | 4) && self.advanced()
    }

    // 按稳定序号分配两翼。窄路收成纵队，已有站位被占用就让后到队员排在更远处。
    // 仅选定目的地；占用、路径和实际位移继续由同一套导航校验。
    pub(super) fn formation(&self, a: &Actor, leader: u16, p: Point) -> Point {
        let lead = &self.state.bodies[&leader];
        let front = lead.heading;
        let before = self.rules.actors.iter().filter(|v| {
            v.id < a.id && matches!(v.role, Role::Partner { leader: l } if l == leader)
        }).count();
        let side = if before % 2 == 0 { 1. } else { -1. };
        let axis = [-front[1] * side, front[0] * side];
        let depth = (before / 2) as f64 * 640.;
        for (back, flank) in [(640. + depth, 700.), (640. + depth, -700.),
                              (720. + depth, 0.), (1320. + depth, 0.), (0., 720.)] {
            let goal = shift(shift(lead.position, front, -back), axis, flank);
            if self.state.space.fit(goal, R) && self.state.space.clear(lead.position, goal, R)
                && !self.claimed(a.team, goal) && !self.friend_in_way(a, goal) {
                return goal;
            }
        }
        if distance(p, lead.position) < 1100. { p } else { lead.position }
    }

    pub(super) fn reserve(&self, actor: &Actor, order: &Order) {
        if actor.speed > 0 {
            self.assignment.claims.borrow_mut().push((
                actor.team,
                order.task,
                order.goal,
                order.contact.unwrap_or(order.goal),
            ));
        }
    }

    pub(super) fn claimed(&self, team: u8, point: Point) -> bool {
        self.assignment
            .claims
            .borrow()
            .iter()
            .any(|&(other, _, goal, _)| other == team && distance(goal, point) < 500.)
    }

    // 战斗队员只按亲眼看见的同一敌人协同。不能把远处、倒地或被墙挡住的队友排为支援位。
    fn firing_line(&self, actor: &Actor, target: u16) -> Option<(Point, usize)> {
        let mut candidates = self
            .rules
            .actors
            .iter()
            .enumerate()
            .filter(|(idx, a)| {
                a.team == actor.team
                    && !matches!(a.role, Role::Player { .. })
                    && self.state.bodies[&a.id].hp > 0
                    && (a.id == actor.id || self.row(*idx).aim == Some(target))
            })
            .map(|(_, a)| a);
        // 优先让未受重创、能留在原位的人支援。稳定编号打破平局，避免每次开火都交换位置。
        let anchor = candidates.clone().min_by_key(|a| {
            let weak = u32::from(self.state.bodies[&a.id].hp) * 3 <= u32::from(a.hp);
            (weak, a.speed != 0, a.id)
        })?;
        let anchor_pos = self.state.bodies[&anchor.id].position;
        let mut rank = 0;
        let mut others = 0;
        for member in &mut candidates {
            if member.id != anchor.id {
                others += 1;
                if member.id <= actor.id {
                    rank += 1;
                }
            }
        }
        if others == 0 {
            None
        } else {
            Some((anchor_pos, if anchor.id == actor.id { 0 } else { rank }))
        }
    }

    pub(super) fn hold_lane(&self, a: &Actor, target: u16) -> bool {
        self.firing_line(a, target)
            .is_some_and(|(_, rank)| rank == 0)
            && u32::from(self.state.bodies[&a.id].hp) * 3 > u32::from(a.hp)
    }

    pub(super) fn combat_goal(
        &self,
        actor: &Actor,
        p: Point,
        target: u16,
        q: Point,
    ) -> (Task, Point) {
        let Some((anchor, rank)) = self.firing_line(actor, target) else {
            return self.state.course(self.rules, actor, p, q, false);
        };
        // 支援位保持无遮挡射线，不同侧翼共用同一条正面轴，避免各自绕着目标不断旋转。
        if rank == 0 || actor.speed == 0 {
            return (Task::Range, p);
        }
        let axis = toward(q, anchor);
        let side = [-axis[1], axis[0]];
        let preferred = if rank % 2 == 1 { -1. } else { 1. };
        let gap = (f64::from(actor.sight) * 0.56).clamp(650., 2890.);
        for sign in [preferred, -preferred] {
            for (depth, width) in [(0.8, 0.85), (0.6, 0.55), (1.0, 0.50), (0.5, 1.1)] {
                let goal = shift(shift(q, axis, gap * depth), side, sign * gap * width);
                if !self.state.space.fit(goal, R)
                    || self.claimed(actor.team, goal)
                    || !self.state.visible(goal, q, actor.sight)
                    || intersects(anchor, q, goal, 2. * f64::from(R))
                    || self.friend_in_way(actor, goal)
                {
                    continue;
                }
                // 掩体后的目标只能调查；换位后的射线仍须交给正式结算复核。
                if self.state.space.clear(p, goal, R) {
                    return (Task::Flank, goal);
                }
            }
        }
        self.state.course(self.rules, actor, p, q, false)
    }

    fn friend_in_way(&self, actor: &Actor, goal: Point) -> bool {
        self.rules.actors.iter().any(|a| {
            let b = &self.state.bodies[&a.id];
            a.team == actor.team
                && a.id != actor.id
                && b.hp > 0
                && distance(goal, b.position) < 420.
        })
    }

    pub(super) fn search_goal(&self, a: &Actor, p: Point, known: Point) -> Point {
        // 第一人调查最后位置，后续人员检查两翼。信息失效时所有搜索位随旧记忆一并失效。
        let peers = self
            .assignment
            .claims
            .borrow()
            .iter()
            .filter(|&&(team, task, _, intel)| {
                team == a.team && task == Task::Investigate && distance(known, intel) <= 350.
            })
            .count();
        if a.speed == 0 || (peers == 0 && !self.claimed(a.team, known)) {
            return known;
        }
        let axis = toward(known, p);
        let lateral = [-axis[1], axis[0]];
        let preferred = if peers % 2 == 1 { -1. } else { 1. };
        for sign in [preferred, -preferred] {
            for radius in [900., 1500., 600., 2100., 2700.] {
                let spot = shift(known, lateral, sign * radius);
                if self.state.space.fit(spot, R)
                    && self.state.space.clear(spot, known, 50)
                    && !self.claimed(a.team, spot)
                    && !self.friend_in_way(a, spot)
                {
                    return spot;
                }
            }
        }
        // 所有侧翼都不可走时留在当前可站立点，不能把多人重新叠到最后目击位置。
        if self.claimed(a.team, known) {
            p
        } else {
            known
        }
    }

    pub(super) fn avoid_allies(&self, a: &Actor, p: Point, goal: Point) -> Option<Point> {
        if a.speed == 0 || self.assignment.routes.get() >= 2 || distance(p, goal) <= 50. {
            return None;
        }
        // 最多为两名被队友挡路的单位额外求路。动态障碍只来自己方，不能绕着不可见的敌人导航。
        let friends: Vec<_> = self
            .rules
            .actors
            .iter()
            .filter(|v| v.team == a.team && v.id != a.id)
            // 跟随时目标点就是领队的脚点。只忽略领队对终点的占用，靠近后原距离检查停步。
            .filter(|v| !matches!(a.role, Role::Partner{leader} if leader==v.id && goal==self.state.bodies[&leader].position))
            .map(|v| &self.state.bodies[&v.id])
            .filter(|b| b.hp > 0)
            .map(|b| (b.position, R))
            .collect();
        if !friends.iter().any(|&(q, _)| overlaps(p, goal, q))
            || friends.iter().any(|&(q, _)| distance(q, goal) < 400.)
        {
            return None;
        }
        self.assignment.routes.set(self.assignment.routes.get() + 1);
        let route = self.state.space.plan_occupied(p, goal, R, &friends).ok()?;
        // 起点往往不是格心；选有限前瞻中可直达的最远节点，不要反复走回脚下格心。
        route
            .points
            .iter()
            .skip(1)
            .take(8)
            .rev()
            .copied()
            .find(|&v| {
                self.state.space.clear(p, v, R) && friends.iter().all(|&(q, _)| !overlaps(p, v, q))
            })
    }
}
