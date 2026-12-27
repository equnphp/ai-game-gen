//! 单角色、单区的固定步巡逻决策；感知、寻路和物理运动由调用方执行。
use crate::motion::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum PatrolPhase {
    Patrol,
    Dwell,
    Chase,
    Investigate,
    Return,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Patrol {
    points: Vec<Point>,
    dwell_ticks: u32,
    sight_mm: u32,
    stop_mm: u32,
    memory_ticks: u32,
    index: usize,
    ping_pong: bool,
    reverse: bool,
    at_waypoint: bool,
    dwell_left: u32,
    last_seen: Option<Point>,
    memory_left: u32,
    phase: PatrolPhase,
}

fn finite(p: Point) -> bool {
    p.into_iter().all(f64::is_finite)
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

// 与当前 Controller 的实际路点到达容差一致，不能只凭发出目标就切换。
fn arrived(a: Point, b: Point) -> bool {
    distance(a, b) <= 1e-8
}

impl Patrol {
    pub fn new(
        points: Vec<Point>,
        dwell_ticks: u32,
        sight_mm: u32,
        stop_mm: u32,
        memory_ticks: u32,
    ) -> Result<Self, &'static str> {
        if !(1..=64).contains(&points.len())
            || !points.iter().copied().all(finite)
            || dwell_ticks > 3600
            || memory_ticks > 3600
            || stop_mm == 0
            || stop_mm >= sight_mm
        {
            return Err("MOVE_INPUT_INVALID");
        }
        Ok(Self {
            points,
            dwell_ticks,
            sight_mm,
            stop_mm,
            memory_ticks,
            index: 0,
            ping_pong: false,
            reverse: false,
            at_waypoint: false,
            dwell_left: 0,
            last_seen: None,
            memory_left: 0,
            phase: PatrolPhase::Patrol,
        })
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }
    pub fn sight_mm(&self) -> u32 {
        self.sight_mm
    }
    pub fn stop_mm(&self) -> u32 {
        self.stop_mm
    }
    pub fn phase(&self) -> PatrolPhase {
        self.phase
    }

    // 明确死亡与暂时失视不同。死亡时直接返岗，不再调查已失效的目标。
    pub(super) fn end_chase(&mut self) {
        if self.last_seen.take().is_some() {
            self.memory_left = 0;
            self.at_waypoint = false;
            self.dwell_left = 0;
            self.phase = PatrolPhase::Return;
        }
    }

    /// 按原路往返；单点保持原地，端点只消费一次。
    pub fn ping_pong(mut self) -> Self {
        self.ping_pong = true;
        self.reverse = false;
        self
    }

    /// 锁定动作或受击期间仍每步更新感知，巡逻目标和站点停留计时不随之推进。
    pub(super) fn perceive(&mut self, visible_target: Option<Point>) {
        if let Some(target) = visible_target {
            self.last_seen = Some(target);
            self.memory_left = self.memory_ticks;
            self.phase = PatrolPhase::Chase;
        } else if self.last_seen.is_some() {
            if self.memory_left > 0 {
                self.memory_left -= 1;
                self.phase = PatrolPhase::Investigate;
            } else {
                self.end_chase();
            }
        }
    }

    /// 每次调用推进一帧决策。仅保存调用方确认可见的坐标，不获取遮挡目标的新位置。
    pub(super) fn decide(&mut self, foot: Point, visible_target: Option<Point>) -> Option<Point> {
        if !finite(foot) || visible_target.is_some_and(|point| !finite(point)) {
            // 无效输入既不移动角色，也不悄悄消耗记忆或巡逻停留时间。
            return None;
        }
        self.perceive(visible_target);
        if let Some(point) = self.last_seen {
            // 调查只走到最后一次目击点，不再追踪遮挡后的坐标。
            return match self.phase {
                PatrolPhase::Chase => {
                    (distance(foot, point) > f64::from(self.stop_mm)).then_some(point)
                }
                _ => (!arrived(foot, point)).then_some(point),
            };
        }

        let waypoint = self.points[self.index];
        if !arrived(foot, waypoint) {
            self.at_waypoint = false;
            if self.phase != PatrolPhase::Return {
                self.phase = PatrolPhase::Patrol;
            }
            return Some(waypoint);
        }
        // 必须看到实际足点抵达，才能进入停留并推进到下一站。
        if !self.at_waypoint {
            self.at_waypoint = true;
            self.dwell_left = self.dwell_ticks;
        }
        if self.dwell_left > 0 {
            self.dwell_left -= 1;
            self.phase = PatrolPhase::Dwell;
            return None;
        }
        if self.ping_pong && self.points.len() > 1 {
            if self.reverse {
                if self.index == 0 {
                    self.reverse = false;
                    self.index = 1;
                } else {
                    self.index -= 1;
                }
            } else if self.index + 1 == self.points.len() {
                self.reverse = true;
                self.index -= 1;
            } else {
                self.index += 1;
            }
        } else {
            self.index = (self.index + 1) % self.points.len();
        }
        self.at_waypoint = false;
        self.phase = PatrolPhase::Patrol;
        let next = self.points[self.index];
        (!arrived(foot, next)).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_pong_changes_direction_without_repeating_endpoints() {
        let mut p = Patrol::new(vec![[0., 0.], [100., 0.], [200., 0.]], 0, 1000, 100, 0)
            .unwrap()
            .ping_pong();
        for (at, expected) in [
            ([0., 0.], [100., 0.]),
            ([100., 0.], [200., 0.]),
            ([200., 0.], [100., 0.]),
            ([100., 0.], [0., 0.]),
            ([0., 0.], [100., 0.]),
        ] {
            assert_eq!(p.decide(at, None), Some(expected));
        }
        let mut single = Patrol::new(vec![[0., 0.]], 0, 1000, 100, 0)
            .unwrap()
            .ping_pong();
        assert_eq!(single.decide([0., 0.], None), None);
        assert_eq!(single.decide([0., 0.], None), None);
    }

    #[test]
    fn validates_constructor_bounds_and_exposes_original_route() {
        assert!(Patrol::new(vec![], 0, 100, 50, 0).is_err());
        assert!(Patrol::new(vec![[0., 0.]; 65], 0, 100, 50, 0).is_err());
        assert!(Patrol::new(vec![[f64::NAN, 0.]], 0, 100, 50, 0).is_err());
        assert!(Patrol::new(vec![[0., 0.]], 3601, 100, 50, 0).is_err());
        assert!(Patrol::new(vec![[0., 0.]], 0, 100, 50, 3601).is_err());
        assert!(Patrol::new(vec![[0., 0.]], 0, 100, 0, 0).is_err());
        assert!(Patrol::new(vec![[0., 0.]], 0, 100, 100, 0).is_err());
        let p = Patrol::new(vec![[1., 2.]], 3600, 100, 50, 3600).unwrap();
        assert_eq!(p.points(), &[[1., 2.]]);
        assert_eq!(
            (p.sight_mm(), p.stop_mm(), p.phase()),
            (100, 50, PatrolPhase::Patrol)
        );
    }

    #[test]
    fn patrol_requires_real_arrival_and_counts_dwell_ticks() {
        let mut p = Patrol::new(vec![[0., 0.], [1000., 0.]], 2, 1000, 100, 0).unwrap();
        assert_eq!(p.decide([100., 0.], None), Some([0., 0.]));
        assert_eq!(p.decide([50., 0.], None), Some([0., 0.]));
        assert_eq!(p.decide([0., 0.], None), None);
        assert_eq!(p.phase(), PatrolPhase::Dwell);
        assert_eq!(p.decide([0., 0.], None), None);
        assert_eq!(p.decide([0., 0.], None), Some([1000., 0.]));
        assert_eq!(p.phase(), PatrolPhase::Patrol);
        assert_eq!(p.decide([100., 0.], None), Some([1000., 0.]));
        assert_eq!(p.decide([1000., 0.], None), None);
        assert_eq!(p.decide([1000., 0.], None), None);
        assert_eq!(p.decide([1000., 0.], None), Some([0., 0.]));
    }

    #[test]
    fn chase_stops_in_range_then_investigates_only_last_visible_point() {
        let mut p = Patrol::new(vec![[0., 0.], [1000., 0.]], 0, 2000, 100, 2).unwrap();
        assert_eq!(p.decide([0., 0.], None), Some([1000., 0.]));
        assert_eq!(p.decide([100., 0.], Some([800., 0.])), Some([800., 0.]));
        assert_eq!(p.phase(), PatrolPhase::Chase);
        assert_eq!(p.decide([700., 0.], Some([800., 0.])), None);
        assert_eq!(p.decide([700., 0.], None), Some([800., 0.]));
        assert_eq!(p.phase(), PatrolPhase::Investigate);
        assert_eq!(p.decide([800., 0.], None), None);
        assert_eq!(p.decide([800., 0.], None), Some([1000., 0.]));
        assert_eq!(p.phase(), PatrolPhase::Return);
        assert_eq!(p.decide([1000., 0.], None), Some([0., 0.]));
        assert_eq!(p.phase(), PatrolPhase::Patrol);
    }

    #[test]
    fn no_memory_returns_immediately_and_invalid_frame_does_not_advance() {
        let mut p = Patrol::new(vec![[0., 0.], [1000., 0.]], 0, 1000, 100, 0).unwrap();
        assert_eq!(p.decide([0., 0.], None), Some([1000., 0.]));
        assert_eq!(p.decide([100., 0.], Some([800., 0.])), Some([800., 0.]));
        assert_eq!(p.decide([100., f64::NAN], None), None);
        assert_eq!(p.phase(), PatrolPhase::Chase);
        assert_eq!(p.decide([100., 0.], None), Some([1000., 0.]));
        assert_eq!(p.phase(), PatrolPhase::Return);
        assert_eq!(p.decide([1000., 0.], None), Some([0., 0.]));
    }

    #[test]
    fn clone_keeps_independent_memory_and_new_sighting_refreshes_it() {
        let mut a = Patrol::new(vec![[0., 0.]], 0, 1000, 100, 1).unwrap();
        assert_eq!(a.decide([0., 0.], Some([500., 0.])), Some([500., 0.]));
        let mut b = a.clone();
        assert_eq!(a.decide([0., 0.], None), Some([500., 0.]));
        assert_eq!(a.decide([0., 0.], None), None);
        assert_eq!(b.decide([0., 0.], Some([600., 0.])), Some([600., 0.]));
        assert_eq!(b.decide([0., 0.], None), Some([600., 0.]));
        assert_eq!(b.phase(), PatrolPhase::Investigate);
    }
}
