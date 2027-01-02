//! 组队局没有单人存档槽。摇杆和 A* 都只生成方向，位移、拾取、胜利只接收服务端结果。
use super::{
    BAD, Result, Spec, View, land,
    sim::{self, Point, Sim},
    tr,
};
use crate::window::Online;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Vec2};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(super) struct Member {
    pub id: String,
    pub pos: Point,
    // pos 始终是最新权威位置，from 只用于两个已确认帧之间的显示插值。
    pub from: Point,
    pub heading: f32,
    pub from_heading: f32,
    pub moving: bool,
    pub online: bool,
}

pub(super) struct Party {
    channel: Online,
    pub entered: bool,
    pub quitting: bool,
    axis: Point,
    authoritative: Point,
    heading: f32,
    pose_from: Option<Point>,
    heading_from: f32,
    pub peers: Vec<Member>,
    pub ready: bool,
    present: usize,
    last_tick: Option<u64>,
    replanned_at: Option<u64>,
    changed: Instant,
}

// 10 Hz 心跳之间只补到已确认的终点，不能根据上次方向外推或在卡顿后补播旧路程。
const BLEND: Duration = Duration::from_millis(100);
const SNAP_DISTANCE: f32 = 4.;

fn progress(now: Instant, changed: Instant, ready: bool) -> f32 {
    if !ready {
        return 1.;
    }
    (now.saturating_duration_since(changed).as_secs_f32() / BLEND.as_secs_f32()).min(1.)
}

#[derive(Clone, Copy)]
struct Pose(Point, f32);
impl Pose {
    fn sample(self, target: Self, alpha: f32) -> Self {
        if alpha >= 1. || sim::distance(self.0, target.0) > SNAP_DISTANCE {
            return target;
        }
        Self(
            std::array::from_fn(|i| self.0[i] + (target.0[i] - self.0[i]) * alpha),
            blend_heading(self.1, target.1, alpha),
        )
    }

    // 提前到包时从旧轨迹此刻的显示姿态接续。跨区重定位或转角直线会穿障碍时直接落点。
    fn restart(self, spec: &Spec, old: Self, next: Self, alpha: f32) -> Self {
        let visible = self.sample(old, alpha);
        if sim::distance(old.0, next.0) > SNAP_DISTANCE
            || sim::distance(visible.0, next.0) > SNAP_DISTANCE
            || !super::contact::clear(spec, visible.0, next.0)
        {
            next
        } else {
            visible
        }
    }
}

// 长路线和已收集集合都留在原处，只借用三个表现字段。作用域结束或渲染提前出错时
// 立即还原，下一帧点击寻路、导航和活动区切换都不会读到插值脚点。
pub(super) struct Presentation<'a> {
    sim: &'a mut Sim,
    saved: (Point, f32, bool),
    pub(super) peers: Vec<Member>,
}
impl<'a> Presentation<'a> {
    pub(super) fn at(sim: &'a mut Sim, party: Option<&Party>, now: Instant) -> Self {
        let mut view = Self {
            saved: (sim.state.pos, sim.state.heading, sim.moving),
            sim,
            peers: Vec::new(),
        };
        if let Some(party) = party {
            view.peers = party.pose(view.sim, now);
        }
        view
    }

    pub(super) fn sim(&self) -> &Sim {
        self.sim
    }
}
impl Drop for Presentation<'_> {
    fn drop(&mut self) {
        (self.sim.state.pos, self.sim.state.heading, self.sim.moving) = self.saved;
    }
}

fn heading(a: Point, b: Point, prior: f32) -> f32 {
    if sim::distance(a, b) > 0.00001 {
        (b[0] - a[0]).atan2(b[1] - a[1])
    } else {
        prior
    }
}

fn blend_heading(from: f32, to: f32, alpha: f32) -> f32 {
    let delta =
        (to - from + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    from + delta * alpha
}
impl Party {
    pub fn new(w: &Spec) -> Self {
        Self {
            channel: Online::for_world(&w.hash(), w.seed, w.radius, w.goal),
            entered: false,
            quitting: false,
            axis: [0.; 2],
            authoritative: [0.; 2],
            heading: std::f32::consts::PI,
            pose_from: None,
            heading_from: std::f32::consts::PI,
            peers: Vec::new(),
            ready: false,
            present: 0,
            last_tick: None,
            replanned_at: None,
            changed: Instant::now(),
        }
    }
    pub fn exit(&mut self) {
        self.quitting = true;
        self.axis = [0.; 2];
    }
    /// Some 表示登录、恢复或退出页占据本帧，不再把同一触点投给游戏摇杆。
    pub fn sync(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        sim: &mut Sim,
        paused: bool,
        back: bool,
        now: Instant,
    ) -> Result<Option<bool>> {
        if back && !self.entered {
            self.exit();
        }
        if self.quitting {
            if self.channel.leave_world() {
                return Ok(Some(true));
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
            return Ok(Some(self.channel.draw(ui, i)));
        }
        if self.entered && paused {
            self.axis = [0.; 2];
            self.ready = false;
            self.settle(sim);
            if !self.channel.stop_world() {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            return Ok(None);
        }
        let input = if self.ready && !back {
            std::mem::take(&mut self.axis)
        } else {
            [0.; 2]
        };
        let Some(f) = self.channel.world_frame(input) else {
            self.entered = false;
            self.ready = false;
            self.axis = [0.; 2];
            self.last_tick = None;
            self.replanned_at = None;
            self.peers.clear();
            sim.route.clear();
            return Ok(Some(self.channel.draw(ui, i)));
        };
        let fresh = !self.entered;
        self.entered = true;
        let own = f.players.iter().find(|p| p.id == f.me).ok_or(BAD)?;
        if self.last_tick != Some(f.tick) {
            // 网络入口已拒绝同 tick 的坐标与收集变化，不在每个绘制帧重复遍历整队碰撞。
            if f.tick > 1 << 54 || f.players.iter().any(|p| sim.blocked(p.pos())) {
                return Err(BAD);
            }
            let alpha = progress(now, self.changed, self.ready);
            self.changed = now;
            let at = own.pos();
            let moved = !fresh && sim::distance(self.authoritative, at) > 0.00001;
            sim.moving = moved;
            let next_heading = if fresh {
                std::f32::consts::PI
            } else {
                heading(self.authoritative, at, self.heading)
            };
            let next = Pose(at, next_heading);
            let start = if fresh {
                next
            } else {
                Pose(self.pose_from.unwrap_or(self.authoritative), self.heading_from)
                    .restart(&sim.spec, Pose(self.authoritative, self.heading), next, alpha)
            };
            self.pose_from = Some(start.0);
            self.heading_from = start.1;
            if moved {
                sim.steps = sim
                    .steps
                    .saturating_add(f.tick.saturating_sub(sim.state.tick));
            }
            self.authoritative = at;
            self.heading = next_heading;
            sim.state.pos = at;
            sim.state.heading = next_heading;
            sim.state.tick = f.tick;
            sim.state.collected = f.collected.iter().copied().collect();
            sim.state.completed = f.won;
            self.last_tick = Some(f.tick);
            let prior = std::mem::take(&mut self.peers);
            self.peers = f
                .players
                .iter()
                .filter(|p| p.id != f.me)
                .map(|p| {
                    let at = p.pos();
                    let old = prior.iter().find(|q| q.id == p.id);
                    let next = Pose(
                        at,
                        old.map_or(std::f32::consts::PI, |q| heading(q.pos, at, q.heading)),
                    );
                    let start = old.map_or(next, |q| {
                        Pose(q.from, q.from_heading)
                            .restart(&sim.spec, Pose(q.pos, q.heading), next, alpha)
                    });
                    Member {
                        id: p.id.clone(),
                        pos: at,
                        from: start.0,
                        online: p.online,
                        heading: next.1,
                        from_heading: start.1,
                        moving: sim::distance(start.0, at) > 0.00001,
                    }
                })
                .collect();
        }
        // 暂停期间时钟冻结但在线人数仍可变化，状态不能只按 tick 去重。
        for (peer, p) in self
            .peers
            .iter_mut()
            .zip(f.players.iter().filter(|p| p.id != f.me))
        {
            peer.online = p.online;
        }
        self.present = f.players.iter().filter(|p| p.online).count();
        self.ready = f.players.iter().all(|p| p.online)
            && now.saturating_duration_since(self.changed) < Duration::from_millis(2500);
        if !self.ready || f.won {
            self.axis = [0.; 2];
            self.settle(sim);
        }
        Ok(None)
    }

    // 同一 tick 内也可能掉线再上线，暂停时结束旧轨迹，恢复后不得回跳。
    fn settle(&mut self, sim: &mut Sim) {
        self.pose_from = Some(self.authoritative);
        self.heading_from = self.heading;
        sim.moving = false;
        for peer in &mut self.peers {
            peer.from = peer.pos;
            peer.from_heading = peer.heading;
            peer.moving = false;
        }
    }

    fn pose(&self, sim: &mut Sim, now: Instant) -> Vec<Member> {
        let alpha = progress(now, self.changed, self.ready && !sim.state.completed);
        let from = Pose(self.pose_from.unwrap_or(self.authoritative), self.heading_from);
        let visible = from.sample(Pose(self.authoritative, self.heading), alpha);
        sim.state.pos = visible.0;
        sim.state.heading = visible.1;
        sim.moving = sim::distance(visible.0, self.authoritative) > 0.00001;
        self.peers
            .iter()
            .map(|peer| {
                let mut out = peer.clone();
                let visible = Pose(peer.from, peer.from_heading)
                    .sample(Pose(peer.pos, peer.heading), alpha);
                out.pos = visible.0;
                out.heading = visible.1;
                out.moving = peer.moving && sim::distance(visible.0, peer.pos) > 0.00001;
                out
            })
            .collect()
    }
    pub fn steer(&mut self, sim: &mut Sim, manual: Point, nav: &mut bool) {
        self.axis = [0.; 2];
        if !self.ready || sim.state.completed {
            return;
        }
        if manual[0].hypot(manual[1]) > 0.08 {
            sim.route.clear();
            *nav = false;
            self.axis = manual;
            return;
        }
        // 由服务端位置确认路点；10 Hz 下接近目标减速，避免在目标两侧往返。
        while let Some(&next) = sim.route.front() {
            let p = sim::point(next);
            let d = sim::distance(self.authoritative, p);
            let final_point = sim.route.len() == 1;
            if d < (if final_point { 0.10 } else { 0.19 })
                && sim.route.get(1).is_none_or(|&after| {
                    super::contact::clear(&sim.spec, self.authoritative, sim::point(after))
                })
            {
                sim.route.pop_front();
                continue;
            }
            // 服务器回执可能跨过转角，不能让“接近路点”变成穿过障碍的捷径。
            // 只从已确认脚点重新规划，每个权威 tick 至多一次，不改写坐标或收集记录。
            if !super::contact::clear(&sim.spec, self.authoritative, p) {
                if self.replanned_at == Some(sim.state.tick) {
                    return;
                }
                self.replanned_at = Some(sim.state.tick);
                let dest = *sim.route.back().expect("已有前路点");
                if !sim.plan(dest) {
                    *nav = false;
                    return;
                }
                continue;
            }
            // 紧贴转角且下一段尚未净空时，短距离修正仍需超过服务端摇杆死区。
            let span = d.max(0.70).min(d * 10.).max(0.00001);
            self.axis = [
                (p[0] - self.authoritative[0]) / span,
                (p[1] - self.authoritative[1]) / span,
            ];
            return;
        }
        *nav = false;
    }

    pub fn markers(
        &self,
        sim: &Sim,
        peers: &[Member],
        r: Rect,
        painter: &egui::Painter,
        yaw: f32,
        scale: f32,
        i: usize,
    ) {
        let panel = Color32::from_black_alpha(170);
        let mint = Color32::from_rgb(91, 240, 213);
        let gray = Color32::from_rgb(190, 202, 211);
        let camera = if sim.spec.view != View::Flat {
            land::camera(sim, yaw, r.aspect_ratio())
        } else {
            None
        };
        let area = r.shrink2(Vec2::new(65., 70.));
        if area.width() < 1. || area.height() < 1. {
            return;
        }
        let clamp = |p: Pos2| {
            Pos2::new(
                p.x.clamp(area.left(), area.right()),
                p.y.clamp(area.top(), area.bottom()),
            )
        };
        let count = self.present;
        let status = if self.ready {
            tr(i, "party")
        } else {
            tr(i, "waiting")
        };
        let title = format!("{status} · {count}/{}", self.peers.len() + 1);
        let tag = |at: Pos2, text: &str, color: Color32| {
            let galley = painter.layout_no_wrap(text.into(), FontId::proportional(12.), color);
            let rect = Rect::from_center_size(at, galley.size() + Vec2::new(12., 6.));
            painter.rect_filled(rect, 6, panel);
            painter.galley(rect.min + Vec2::new(6., 3.), galley, color);
        };
        tag(
            Pos2::new(r.center().x, r.top() + 74.),
            &title,
            if self.ready { mint } else { Color32::WHITE },
        );
        // 与三维骨架、俯视图队友点共用同一插值采样，名牌不能抢先到达下一帧。
        for (n, q) in peers.iter().enumerate() {
            let tint = if q.online { mint } else { gray };
            let [x, z] = q.pos;
            let delta = [x - sim.state.pos[0], z - sim.state.pos[1]];
            let d = delta[0].hypot(delta[1]);
            let world = if let Some((_, vp)) = &camera {
                super::super::math::project(vp, [x, land::y(&sim.spec, x, z) + 2.2, z])
                    .map(|[u, v]| r.center() + Vec2::new(u * r.width(), -v * r.height()) * 0.5)
            } else {
                let at = r.center() + Vec2::from(delta) * scale;
                if r.contains(at) {
                    painter.circle_filled(at, scale * 0.51, tint);
                    painter.circle_filled(
                        at + Vec2::new(q.heading.sin(), q.heading.cos()) * scale * 0.23,
                        scale * 0.25,
                        panel,
                    );
                }
                Some(at - Vec2::Y * (scale * 0.55 + 13.))
            };
            let short = if q.id.len() > 11 {
                format!("{}…", &q.id[..10])
            } else {
                q.id.clone()
            };
            let shift = if d < 0.75 {
                Vec2::Y * (-22. * n as f32)
            } else {
                Vec2::ZERO
            };
            if let Some(at) = world.filter(|at| area.contains(*at) && d < 31.) {
                tag(clamp(at + shift), &short, tint);
            } else {
                let v = Vec2::from(land::orient(-yaw, delta)).normalized();
                let at = clamp(area.center() + v * r.width().max(r.height()));
                tag(clamp(at + shift), &format!("{short} · {d:.0} m"), tint);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_only_emits_intent_and_joystick_release_stops_it() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        let before = g.state.clone();
        let mut party = Party::new(&g.spec);
        party.ready = true;
        let mut nav = true;
        g.route.push_back((1, 0));
        party.steer(&mut g, [0.; 2], &mut nav);
        assert_eq!(party.axis, [1., 0.]);
        party.steer(&mut g, [0., -1.], &mut nav);
        assert!(!nav && g.route.is_empty());
        party.steer(&mut g, [0.; 2], &mut nav);
        assert_eq!(party.axis, [0.; 2]);
        assert_eq!(g.state, before);
    }

    #[test]
    fn stale_segment_replans_from_server_foot_without_local_movement() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        let mut party = Party::new(&g.spec);
        party.ready = true;
        // 固定种子在跨区边界 (-16,-8) 有岩石，模拟回执使旧路径穿过岩石。
        g.state.pos = [-17., -8.];
        party.authoritative = g.state.pos;
        g.route.push_back((-15, -8));
        let state = g.state.clone();
        let mut nav = true;
        party.steer(&mut g, [0.; 2], &mut nav);
        assert_eq!(state, g.state);
        assert_eq!(party.replanned_at, Some(g.state.tick));
        assert_eq!(g.route.back(), Some(&(-15, -8)));
        assert!(super::super::contact::clear(
            &g.spec,
            g.state.pos,
            sim::point(*g.route.front().unwrap())
        ));
    }
    #[test]
    fn render_interpolation_never_moves_the_authoritative_position() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        let mut party = Party::new(&g.spec);
        party.ready = true;
        party.authoritative = [2., 0.];
        party.pose_from = Some([0., 0.]);
        party.heading = 0.;
        party.heading_from = std::f32::consts::FRAC_PI_2;
        let start = Instant::now();
        party.changed = start;
        party.peers.push(Member {
            id: "peer".into(),
            pos: [4., 0.],
            from: [2., 0.],
            heading: 0.,
            from_heading: 0.,
            moving: true,
            online: true,
        });
        g.state.pos = party.authoritative;
        g.state.heading = party.heading;
        g.route.push_back((3, 0));
        let before = g.state.clone();
        {
            let view = Presentation::at(&mut g, Some(&party), start + BLEND / 2);
            assert_eq!(view.sim().state.pos, [1., 0.]);
            assert!(view.sim().moving);
            assert_eq!(view.peers[0].pos, [3., 0.]);
            assert_eq!(party.peers[0].pos, [4., 0.]);
            assert_eq!(party.authoritative, [2., 0.]);
        }
        assert_eq!(g.state, before);
        assert!(!g.moving);
        assert_eq!(g.route.front(), Some(&(3, 0)));
        {
            let view = Presentation::at(&mut g, Some(&party), start + Duration::from_secs(1));
            assert_eq!(view.sim().state.pos, [2., 0.]);
            assert!(!view.sim().moving);
        }
        // 本人重定位不影响仍在平滑移动的队友。暂停在同一 tick 恢复也不能重新补播。
        party.authoritative = [20., 0.];
        g.state.pos = party.authoritative;
        {
            let view = Presentation::at(&mut g, Some(&party), start + BLEND / 2);
            assert_eq!(view.sim().state.pos, [20., 0.]);
            assert!(!view.sim().moving);
            assert_eq!(view.peers[0].pos, [3., 0.]);
        }
        party.settle(&mut g);
        let view = Presentation::at(&mut g, Some(&party), start + BLEND / 2);
        assert_eq!(view.peers[0].pos, [4., 0.]);
        assert!(!view.peers[0].moving);
    }

    #[test]
    fn jitter_restarts_from_visible_pose_and_cannot_cut_a_blocked_corner() {
        let spec = super::super::data::fixture();
        let start = Instant::now();
        let early = start + Duration::from_millis(40);
        let alpha = progress(early, start, true);
        let from = Pose([0., 0.], 3.10);
        let old = Pose([1., 0.], -3.10);
        let next = Pose([2., 0.], -3.00);
        let seen = from.sample(old, alpha);
        let anchor = from.restart(&spec, old, next, alpha);
        let resumed = anchor.sample(next, progress(early, early, true));
        assert!((resumed.0[0] - 0.4).abs() < 0.00001);
        assert_eq!(resumed.0, seen.0);
        assert_eq!(resumed.1, seen.1);
        assert!(seen.1 > 3.10);
        assert_eq!(anchor.sample(next, progress(early + BLEND, early, true)).0, next.0);
        assert_eq!(anchor.sample(next, progress(early, early, false)).0, next.0);
        // 与导航回归同一固定岩石，合法端点之间的直线仍可能穿过岩体。
        let west = Pose([-17., -8.], 0.);
        let east = Pose([-15., -8.], 0.);
        assert!(!super::super::contact::clear(&spec, west.0, east.0));
        assert_eq!(west.restart(&spec, west, east, 1.).0, east.0);
    }

    #[test]
    fn peer_slots_survive_pose_refresh_and_do_not_mutate_progress() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        g.spec.view = View::Third;
        let before = g.state.clone();
        let mut map = land::Landscape::default();
        map.pose(&g);
        let n = map.scene.objects.len();
        let peers = [Member {
            id: "team".into(),
            pos: [1., 1.],
            from: [1., 1.],
            heading: 0.,
            from_heading: 0.,
            moving: true,
            online: true,
        }];
        map.pose_peers(&g, &peers);
        let k = map.key;
        map.pose(&g);
        map.pose_peers(&g, &peers);
        assert_eq!(k, map.key);
        assert_eq!(map.scene.objects.len(), n + 7);
        let at = map.scene.objects[n].world.transform_point([0.; 3]);
        assert_eq!([at[0], at[2]], [1., 1.]);
        assert_eq!(before, g.state);
        let mut peers = peers;
        peers[0].pos = [80., 1.];
        map.pose_peers(&g, &peers);
        assert_eq!(map.scene.objects.len(), n);
        peers[0].pos = [1., 1.];
        map.pose_peers(&g, &peers);
        assert_eq!(map.scene.objects.len(), n + 7);
        assert_eq!(before, g.state);
    }
}
