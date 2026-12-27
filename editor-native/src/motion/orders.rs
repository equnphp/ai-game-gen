//! 单区导航命令只保留在本局。命令和结果同步归属于当前角色实例，不能把外部路径输回运行时。
use super::{Frame, INVALID, Playback, State, Token, center, movement};
use crate::motion::{Destination, Error, Point, Progress, TravelCost};
use uuid::Uuid;
type Result<T> = std::result::Result<T, &'static str>;
const INPUT: &str = "MOVE_INPUT_INVALID";
const BAD_TARGET: &str = "MOVE_TARGET_INVALID";
const RETRY: u32 = 15;

#[derive(Clone, Copy, Debug)]
pub struct NavigationOptions {
    pub budget: usize,
    pub wait_ticks: u32,
}
impl Default for NavigationOptions {
    fn default() -> Self {
        Self {
            budget: 100_000,
            wait_ticks: 180,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavStatus {
    Idle,
    Braking,
    Following,
    Arrived,
    Waiting,
    Blocked,
    Limited,
    InvalidTarget,
    TargetLost,
    Cancelled,
    Timeout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationReport {
    pub intent_id: u64,
    pub status: NavStatus,
    pub cost_revision: u64,
    pub route_cost: Option<u32>,
    pub waited: u32,
}

#[derive(Clone, Copy)]
enum Target {
    Point(Point),
    Object {
        id: Uuid,
        center: Point,
        reach: u32,
        face: bool,
    },
    Track {
        center: Point,
        reach: u32,
    },
}
impl Target {
    fn point(self) -> Point {
        match self {
            Self::Point(p) => p,
            Self::Object { center, .. } | Self::Track { center, .. } => center,
        }
    }
    fn vicinity(self) -> Option<(Option<String>, u32)> {
        match self {
            Self::Point(_) => None,
            Self::Object { id, reach, .. } => Some((Some(id.to_string()), reach)),
            Self::Track { reach, .. } => Some((None, reach)),
        }
    }
}

#[derive(Clone, Copy)]
struct Order {
    target: Target,
    options: NavigationOptions,
    planned_at: u64,
    planned_center: Point,
}
#[derive(Clone)]
pub(super) struct Navigation {
    report: NavigationReport,
    order: Option<Order>,
    costs: TravelCost,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            report: NavigationReport {
                intent_id: 0,
                cost_revision: 0,
                status: NavStatus::Idle,
                route_cost: None,
                waited: 0,
            },
            order: None,
            costs: TravelCost::Shortest,
        }
    }
}

impl Navigation {
    fn begin(&mut self, target: Target, options: NavigationOptions, tick: u64) -> Result<u64> {
        let id = self.report.intent_id.checked_add(1).ok_or(INVALID)?;
        self.report = NavigationReport {
            intent_id: id,
            status: NavStatus::Braking,
            cost_revision: self.report.cost_revision,
            route_cost: None,
            waited: 0,
        };
        self.order = Some(Order {
            target,
            options,
            planned_at: tick,
            planned_center: target.point(),
        });
        Ok(id)
    }

    pub(super) fn cancel(&mut self) {
        if self.order.take().is_some() {
            self.report.status = NavStatus::Cancelled;
            self.report.route_cost = None;
        }
    }

    pub(super) fn invalidate(&mut self) {
        if self.order.is_some() {
            self.report.status = NavStatus::Braking;
            self.report.route_cost = None;
        }
    }

    pub(super) fn leave_zone(&mut self) -> Result<()> {
        self.cancel();
        if self.costs != TravelCost::Shortest {
            self.costs = TravelCost::Shortest;
            self.report.cost_revision = self.report.cost_revision.checked_add(1).ok_or(INVALID)?;
        }
        Ok(())
    }
}

impl State {
    pub(super) fn automatic(&self) -> bool {
        self.nav.order.is_some()
    }

    fn stop_navigation(&mut self, status: NavStatus) {
        self.nav.report.status = status;
        self.nav.order = None;
        self.body.block_route();
    }

    fn occupied_target(&mut self, options: NavigationOptions) {
        if options.wait_ticks == 0 {
            self.stop_navigation(NavStatus::Blocked);
        } else if self.nav.report.waited >= options.wait_ticks {
            self.stop_navigation(NavStatus::Timeout);
        } else {
            self.nav.report.status = NavStatus::Waiting;
            self.nav.report.waited += 1;
        }
    }
}

impl Playback {
    pub fn navigation(&self) -> &NavigationReport {
        &self.state.nav.report
    }

    fn issue(&mut self, token: Token, target: Target, options: NavigationOptions) -> Result<u64> {
        self.accept(token)?;
        if options.wait_ticks > 3600 || !(1..=100_000).contains(&options.budget) {
            return Err(INPUT);
        }
        if !self.state.body.within_map(target.point())
            || matches!(
                target,
                Target::Object { reach: 0, .. } | Target::Track { reach: 0, .. }
            )
        {
            return Err(BAD_TARGET);
        }
        let id = self.state.nav.begin(target, options, self.frame.tick)?;
        // 只撤掉转向控制，不能把旧速度清零。下一固定步开始制动。
        self.state.body.cancel();
        self.state.manual = false;
        self.controls = self.controls.wrapping_add(1);
        Ok(id)
    }

    pub fn move_to(
        &mut self,
        token: Token,
        point: Point,
        options: NavigationOptions,
    ) -> Result<u64> {
        self.issue(token, Target::Point(point), options)
    }

    pub fn approach(
        &mut self,
        token: Token,
        shape_id: &str,
        reach_mm: u32,
        face: bool,
        options: NavigationOptions,
    ) -> Result<u64> {
        self.accept(token)?;
        let item = self.map.body["shapes"].get(shape_id).ok_or(BAD_TARGET)?;
        if item["zoneId"] != self.frame.zone_id || item["enabled"] != true {
            return Err(BAD_TARGET);
        }
        let id = Uuid::parse_str(shape_id).map_err(|_| BAD_TARGET)?;
        let target = Target::Object {
            id,
            center: center(item)?.map(f64::from),
            reach: reach_mm,
            face,
        };
        self.issue(token, target, options)
    }

    /// 跟随点由当前区域的上层角色系统提供。命令只接收本代的世界位置，不获得其他角色控制权。
    pub fn follow(
        &mut self,
        token: Token,
        point: Point,
        reach_mm: u32,
        options: NavigationOptions,
    ) -> Result<u64> {
        self.issue(
            token,
            Target::Track {
                center: point,
                reach: reach_mm,
            },
            options,
        )
    }

    pub fn update_follow(
        &mut self,
        token: Token,
        intent_id: u64,
        point: Option<Point>,
    ) -> Result<()> {
        self.accept(token)?;
        let nav = &mut self.state.nav;
        if intent_id != nav.report.intent_id {
            return Err("MOVE_INPUT_STALE");
        }
        let Some(Order {
            target: Target::Track { center, .. },
            ..
        }) = nav.order.as_mut()
        else {
            return Err("MOVE_INPUT_STALE");
        };
        if let Some(p) = point {
            if !self.state.body.within_map(p) {
                return Err(BAD_TARGET);
            }
            *center = p;
        } else {
            nav.order = None;
            nav.report.status = NavStatus::TargetLost;
            nav.report.route_cost = None;
            self.state.body.cancel();
        }
        self.controls = self.controls.wrapping_add(1);
        Ok(())
    }

    pub fn cancel_route(&mut self, token: Token) -> Result<()> {
        self.accept(token)?;
        self.state.nav.cancel();
        self.state.body.cancel();
        self.controls = self.controls.wrapping_add(1);
        Ok(())
    }

    pub fn set_costs(&mut self, token: Token, costs: TravelCost) -> Result<()> {
        self.accept(token)?;
        if !self.state.body.cost_grid_valid(&costs) {
            return Err(INPUT);
        }
        let nav = &mut self.state.nav;
        if nav.costs == costs {
            return Ok(());
        }
        nav.report.cost_revision = nav.report.cost_revision.checked_add(1).ok_or(INVALID)?;
        nav.costs = costs;
        if self.state.automatic() {
            self.state.body.cancel();
            self.state.nav.invalidate();
        }
        self.controls = self.controls.wrapping_add(1);
        Ok(())
    }

    // 旧接口仍即时给出规划结果，无法接受时不消费控制令牌，也不影响已在执行的命令。
    pub(super) fn route_from_rest(
        &mut self,
        token: Token,
        point: Point,
        budget: usize,
    ) -> Result<()> {
        self.accept(token)?;
        let mut body = self.state.body.clone();
        let mut remaining = budget;
        let cost = body
            .start_route(
                Destination::Exact(point),
                &mut remaining,
                &self.state.nav.costs,
            )
            .map_err(movement)?;
        let nav = &mut self.state.nav;
        nav.begin(
            Target::Point(point),
            NavigationOptions {
                budget,
                wait_ticks: 0,
            },
            self.frame.tick,
        )?;
        nav.report.route_cost = Some(cost);
        nav.report.status = if body.progress() == Progress::Following {
            NavStatus::Following
        } else {
            nav.order = None;
            NavStatus::Arrived
        };
        self.state.body = body;
        self.state.manual = false;
        self.controls = self.controls.wrapping_add(1);
        Ok(())
    }

    fn plan_order(
        &self,
        controller: &mut crate::motion::Controller<'_>,
        zone: &str,
        opened: &std::collections::BTreeSet<String>,
        target: Target,
        remaining: &mut usize,
        costs: &TravelCost,
    ) -> Result<std::result::Result<u32, Error>> {
        let p = target.point();
        let sight;
        let dest = if let Some((object, reach)) = target.vicinity() {
            sight = self.map.sight(zone, opened, object.as_deref())?;
            Destination::Nearby {
                center: p,
                reach,
                sight: &sight,
            }
        } else {
            Destination::Exact(p)
        };
        Ok(controller.start_route(dest, remaining, costs))
    }

    // 当前图找不到路时，只有开门反事实能实际求出完整路线才按动态阻挡等待。
    // 复核与首次搜索共用预算，不移动本体、触发开门或暴露假设路线。
    fn gated(
        &self,
        frame: &Frame,
        target: Target,
        mut remaining: usize,
        costs: &TravelCost,
    ) -> Result<bool> {
        if remaining == 0 {
            return Ok(false);
        }
        let mut open = frame.opened.clone();
        for (id, row) in self.map.body["shapes"].as_object().ok_or(INVALID)? {
            if row["zoneId"] == frame.zone_id && row["role"] == "gate" && row["enabled"] == true {
                open.insert(id.clone());
            }
        }
        if open == frame.opened {
            return Ok(false);
        }
        let blank = self
            .map
            .at_foot(&frame.actor_id, &frame.zone_id, frame.position, &open)?;
        let mut probe = blank.controller().map_err(movement)?;
        Ok(self
            .plan_order(
                &mut probe,
                &frame.zone_id,
                &open,
                target,
                &mut remaining,
                costs,
            )?
            .is_ok())
    }

    // 同一候选内先应用版本变化，之后从当前实际足点求解。等待只按已提交的活动步累加。
    pub(super) fn drive_order(&self, state: &mut State, frame: &Frame) -> Result<()> {
        let Some(order) = state.nav.order else {
            return Ok(());
        };
        let target = order.target;
        if let Target::Track { center, reach } = target {
            // 每帧收到微小移动时继续走原路线；不可因目标更新频繁而永远处于制动。
            let moved =
                (center[0] - order.planned_center[0]).hypot(center[1] - order.planned_center[1]);
            let arrived = state.nav.report.status == NavStatus::Arrived;
            let recheck = arrived && moved > 0.;
            let due = state.nav.report.status == NavStatus::Following
                && frame.tick.saturating_sub(order.planned_at) >= u64::from(RETRY)
                && moved >= f64::from(reach) * 0.5;
            if recheck || due {
                state.nav.invalidate();
                state.body.cancel();
            }
        }

        match state.nav.report.status {
            NavStatus::Arrived | NavStatus::Following => return Ok(()),
            NavStatus::Waiting if state.nav.report.waited >= order.options.wait_ticks => {
                state.stop_navigation(NavStatus::Timeout);
                return Ok(());
            }
            NavStatus::Waiting if state.nav.report.waited % RETRY != 0 => {
                state.nav.report.waited += 1;
                return Ok(());
            }
            _ => {}
        }
        if state.body.velocity() != [0.; 2] {
            return Ok(());
        }
        let p = target.point();
        let mut remaining = order.options.budget;
        let route = self.plan_order(
            &mut state.body,
            &frame.zone_id,
            &frame.opened,
            target,
            &mut remaining,
            &state.nav.costs,
        )?;
        match route {
            Ok(cost) => {
                state.nav.order = Some(Order {
                    planned_at: frame.tick,
                    planned_center: p,
                    ..order
                });
                state.nav.report.status = NavStatus::Following;
                state.nav.report.route_cost = Some(cost);
            }
            Err(Error::InvalidTarget | Error::Limited)
                if self.gated(frame, target, remaining, &state.nav.costs)? =>
            {
                state.occupied_target(order.options)
            }
            Err(Error::InvalidTarget) => state.stop_navigation(NavStatus::InvalidTarget),
            Err(Error::Limited) => state.stop_navigation(NavStatus::Limited),
            Err(Error::InvalidInput) => return Err(INVALID),
        }
        Ok(())
    }

    // 先结算本步门、传送和终局，再判定到达。旧区域的目标不得在新场景中面向或结算。
    pub(super) fn finish_order(&self, state: &mut State, frame: &mut Frame) -> Result<()> {
        let Some(order) = state.nav.order else {
            return Ok(());
        };
        if state.body.progress() == Progress::Blocked {
            state.stop_navigation(NavStatus::Blocked);
            return Ok(());
        }
        if state.body.progress() != Progress::Arrived
            || state.nav.report.status != NavStatus::Following
        {
            return Ok(());
        }
        let at = order.target.point();
        if let Some((object, reach)) = order.target.vicinity() {
            let sight = self
                .map
                .sight(&frame.zone_id, &frame.opened, object.as_deref())?;
            if !sight.can_approach(frame.position, at, reach) {
                state.nav.invalidate();
                state.body.cancel();
                return Ok(());
            }
            if !matches!(order.target, Target::Object { face: false, .. }) && at != frame.position {
                frame.heading = (at[0] - frame.position[0]).atan2(at[1] - frame.position[1]);
            }
        }
        state.nav.report.status = NavStatus::Arrived;
        if matches!(order.target, Target::Track { .. }) {
            state.nav.order = Some(Order {
                planned_center: at,
                ..order
            });
        } else {
            state.nav.order = None;
        }
        Ok(())
    }
}
