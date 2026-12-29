//! 点击地面只给玩家 0 设定临时目的地。落盘的是执行过的普通输入，读档不自动续走。
use super::{Body, Point, R, Role, Rules, State, distance, overlaps};
use crate::gameplay::{Cursor, Frame, Pad, Rules as GameRules, Session};
use std::collections::VecDeque;
const EPS: f64 = 0.75;
const RETRY: u32 = 15;
const WAIT: u32 = 180;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Following,
    Waiting,
    Blocked,
    Arrived,
}
pub struct Walk {
    expected: Cursor,
    actor: u16,
    pub goal: Point,
    points: VecDeque<Point>,
    status: Status,
    waited: u32,
    retry: u32,
}
fn scene(session: &Session) -> Option<(&Rules, &State)> {
    if session.verdict().is_some() {
        return None;
    }
    match session.active() {
        (GameRules::Arena(r), Frame::Arena(v)) => Some((r, v)),
        _ => None,
    }
}
impl Walk {
    pub fn begin(session: &Session, goal: Point) -> Option<Self> {
        let (r, s) = scene(session)?;
        let actor = r
            .actors
            .iter()
            .find(|a| matches!(a.role, Role::Player { slot: 0 }) && a.speed > 0)?
            .id;
        let body = s.bodies.get(&actor)?;
        if body.hp == 0 || !goal.iter().all(|x| x.is_finite()) || !s.space.fit(goal, R) {
            return None;
        }
        let mut walk = Self {
            expected: session.cursor(),
            actor,
            goal,
            points: VecDeque::new(),
            status: Status::Following,
            waited: 0,
            retry: 0,
        };
        walk.replan(s, body);
        Some(walk)
    }
    pub fn active(&self) -> bool {
        matches!(self.status, Status::Following | Status::Waiting)
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn remaining(&self) -> impl Iterator<Item = Point> + '_ {
        self.points.iter().copied()
    }
    pub fn from(&self, s: &State) -> Point {
        s.bodies[&self.actor].position
    }
    // 起点与终点采用真实毫米坐标。先查直达，绕行才走带圆形占位的八向 A*。
    fn clear(&self, s: &State, a: Point, b: Point) -> bool {
        s.space.clear(a, b, R)
            && s.bodies
                .iter()
                .all(|(&id, v)| id == self.actor || v.hp == 0 || !overlaps(a, b, v.position))
    }
    fn replan(&mut self, s: &State, b: &Body) {
        self.points.clear();
        let p = b.position;
        if distance(p, self.goal) <= EPS {
            self.status = Status::Arrived;
            return;
        }
        if self.clear(s, p, self.goal) {
            self.points.push_back(self.goal);
        } else {
            let occupied: Vec<_> = s
                .bodies
                .iter()
                .filter(|(id, b)| **id != self.actor && b.hp > 0)
                .map(|(_, b)| (b.position, R))
                .collect();
            if let Ok(path) = s.space.plan_occupied(p, self.goal, R, &occupied) {
                self.points.extend(path.points.into_iter().skip(1));
            } else if s.space.plan(p, self.goal, R, true, 4096).is_err() {
                // 仅记录本次求解失败，不宣称从几何上绝对不可达。
                self.status = Status::Blocked;
                return;
            }
        }
        self.retry = s.tick.saturating_add(RETRY);
        self.status = if self.points.is_empty() {
            Status::Waiting
        } else {
            Status::Following
        }
    }
    fn axis(&mut self, r: &Rules, s: &State) -> [i16; 2] {
        let b = &s.bodies[&self.actor];
        let p = b.position;
        if distance(p, self.goal) <= EPS {
            self.status = Status::Arrived;
            self.points.clear();
            return [0; 2];
        }
        if self.status == Status::Waiting && s.tick >= self.retry {
            self.replan(s, b);
        }
        while self.points.front().is_some_and(|&q| distance(p, q) <= EPS) {
            self.points.pop_front();
        }
        // 新的占位挡住正在走的一段时先刹停。最多每十五步重查一次，不对移动角色逐帧全图搜索。
        if self.status == Status::Following
            && !self.points.front().is_some_and(|&q| self.clear(s, p, q))
        {
            if s.tick >= self.retry {
                self.replan(s, b)
            } else {
                self.status = Status::Waiting;
                self.points.clear();
            }
        }
        if self.status == Status::Waiting {
            self.waited += 1;
            if self.waited >= WAIT {
                self.status = Status::Blocked;
            }
        }
        let Some(&to) = self.points.front() else {
            return [0; 2];
        };
        let speed = r.actors.iter().find(|a| a.id == self.actor).unwrap().speed as f64;
        let amount = 1000. / distance(p, to).max(speed);
        std::array::from_fn(|i| ((to[i] - p[i]) * amount).round().clamp(-1000., 1000.) as i16)
    }
    /// 摇杆接管只中止本角色寻路。射击、二号摇杆与占点仍由同一次固定步结算。
    pub fn control(
        order: &mut Option<Self>,
        s: &mut Session,
        mut pad: Pad,
    ) -> Result<bool, &'static str> {
        let Some(w) = order.as_mut() else {
            return s.control(pad);
        };
        let Some((r, f)) = scene(s) else {
            *order = None;
            return s.control(pad);
        };
        if pad.axis != [0; 2]
            || w.expected != s.cursor()
            || !f.bodies.get(&w.actor).is_some_and(|b| b.hp > 0)
        {
            *order = None;
            return s.control(pad);
        }
        let before = w.from(f);
        if w.active() {
            pad.axis = w.axis(r, f)
        }
        let changed = s.control(pad)?;
        w.expected = s.cursor();
        if let Some((_, after)) =
            scene(s).filter(|(_, st)| st.bodies.get(&w.actor).is_some_and(|v| v.hp > 0))
        {
            let new = w.from(after);
            if distance(new, w.goal) <= EPS {
                w.status = Status::Arrived;
                w.points.clear()
            } else if w.status == Status::Following {
                if distance(before, new) < 0.01 {
                    w.status = Status::Waiting;
                    w.points.clear()
                } else {
                    w.waited = 0
                }
            }
        } else {
            *order = None
        }
        Ok(changed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::{Game, View, arena::Actor};
    use uuid::Uuid;
    fn game(view: View, ally: bool, barrier: bool) -> Game {
        let mut open = vec![true; 9 * 6];
        for z in 0..6 {
            if z != 4 || barrier {
                open[z * 9 + 4] = false
            }
        }
        let mut actors = vec![Actor {
            id: 1,
            team: 1,
            role: Role::Player { slot: 0 },
            spawn: [1150, 950],
            hp: 5,
            sight: 2000,
            hearing: 0,
            speed: 105,
            power: 3,
            cooldown: 5,
        }];
        if ally {
            actors.push(Actor {
                id: 2,
                spawn: [2200, 950],
                role: Role::Player { slot: 1 },
                ..actors[0].clone()
            })
        }
        Game {
            project: Uuid::new_v4(),
            snapshot: Uuid::new_v4(),
            view,
            rules: GameRules::Arena(Rules {
                open,
                width: 9,
                actors,
                checkpoints: vec![],
                memory: 5,
                respawn: None,
                score_limit: None,
                squad: None,
                arena_xp: None,
            }),
        }
    }
    fn pos(s: &Session) -> Point {
        scene(s).unwrap().1.bodies[&1].position
    }
    #[test]
    fn detour_across_gap_uses_swept_steps_and_replays_without_an_order() {
        for view in [View::Top, View::Isometric, View::Spatial] {
            let g = game(view, false, false);
            let mut s = g.clone().start(Uuid::new_v4()).unwrap();
            let before = s.save().unwrap();
            let goal = [7385.5, 1147.25];
            let mut order = Walk::begin(&s, goal);
            assert_eq!(s.save().unwrap(), before);
            assert!(order.as_ref().unwrap().remaining().count() > 1);
            let mut through = false;
            for _ in 0..200 {
                let p = pos(&s);
                Walk::control(&mut order, &mut s, Pad::default()).unwrap();
                let q = pos(&s);
                assert!(distance(p, q) <= 105.00001);
                if (4000.0..=5000.0).contains(&q[0]) {
                    assert!((4200.0..=4800.).contains(&q[1]));
                    through = true;
                }
                if order.as_ref().unwrap().status() == Status::Arrived {
                    break;
                }
            }
            assert!(through && distance(pos(&s), goal) <= EPS);
            let bytes = s.save().unwrap();
            let restored = g.resume(s.cursor().run, &bytes).unwrap();
            assert_eq!(pos(&s), pos(&restored));
        }
    }
    #[test]
    fn occupied_goal_retries_only_while_alive_and_releases_after_teammate_moves() {
        let mut s = game(View::Top, true, false).start(Uuid::new_v4()).unwrap();
        let goal = [2200., 950.];
        let mut order = Walk::begin(&s, goal);
        assert_eq!(order.as_ref().unwrap().status(), Status::Waiting);
        for _ in 0..10 {
            Walk::control(
                &mut order,
                &mut s,
                Pad {
                    other: [0, 1000],
                    ..Default::default()
                },
            )
            .unwrap();
        }
        for _ in 0..50 {
            Walk::control(&mut order, &mut s, Pad::default()).unwrap();
        }
        assert!(distance(pos(&s), goal) <= EPS);
        let mut order = Walk::begin(&s, [2200., 2000.]);
        for _ in 0..WAIT {
            Walk::control(&mut order, &mut s, Pad::default()).unwrap();
        }
        assert_eq!(order.unwrap().status(), Status::Blocked);
    }
    #[test]
    fn bad_pick_blocked_split_manual_override_and_stale_cursor_do_not_teleport() {
        let mut s = game(View::Isometric, false, true)
            .start(Uuid::new_v4())
            .unwrap();
        for p in [[f64::NAN, 1.], [-1., 300.], [4250., 500.]] {
            assert!(Walk::begin(&s, p).is_none())
        }
        assert_eq!(
            Walk::begin(&s, [7123., 1133.]).unwrap().status(),
            Status::Blocked
        );
        let mut order = Walk::begin(&s, [3200., 950.]);
        Walk::control(
            &mut order,
            &mut s,
            Pad {
                axis: [-1000, 0],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(order.is_none());
        assert_eq!(pos(&s), [1045., 950.]);
        let mut order = Walk::begin(&s, [3200., 950.]);
        s.control(Pad::default()).unwrap();
        Walk::control(&mut order, &mut s, Pad::default()).unwrap();
        assert!(order.is_none());
        assert_eq!(pos(&s), [1045., 950.]);
    }
}
