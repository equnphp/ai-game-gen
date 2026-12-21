//! 战斗是固定快照的可选玩法。训练目标只在本次运行中投影成机械哨兵，不改作者文档。
use super::super::{Quat, mesh::Mesh};
use super::{INVALID, Mat4, Ray, math, pick, scene};
use crate::navigation::grid::{Cell, route};
use std::collections::BTreeSet;
type V = [f32; 3];

struct Arena {
    origin: V,
    w: usize,
    h: usize,
    cost: Vec<u8>,
}
impl Arena {
    fn new(scene: &scene::Scene) -> Result<Self, String> {
        let mut boxes = Vec::new();
        for o in &scene.objects {
            let scene::Shape::Solid { mesh } = &o.shape else {
                return Err(INVALID.into());
            };
            let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &mesh.positions {
                for a in 0..3 {
                    low[a] = low[a].min(p[a]);
                    high[a] = high[a].max(p[a]);
                }
            }
            boxes.push(scene::world_bounds(&o.world, [low, high]));
        }
        let [origin, top] = boxes
            .iter()
            .copied()
            .filter(|[lo, hi]| hi[1].abs() < 0.02 && lo[1] < 0.)
            .max_by(|[a, b], [c, d]| {
                ((b[0] - a[0]) * (b[2] - a[2])).total_cmp(&((d[0] - c[0]) * (d[2] - c[2])))
            })
            .ok_or("FPS_FLOOR_REQUIRED")?;
        let w = ((top[0] - origin[0]) * 2.).floor() as usize;
        let h = ((top[2] - origin[2]) * 2.).floor() as usize;
        if !(3..=256).contains(&w) || !(3..=256).contains(&h) {
            return Err("FPS_FLOOR_LIMIT".into());
        }
        let mut arena = Self {
            origin,
            w,
            h,
            cost: vec![1; w * h],
        };
        // 以半米作为寻路单位。障碍外扩角色半径，网格边界留出同样余量。
        for y in 0..h {
            for x in 0..w {
                let [px, _, pz] = arena.center((x, y));
                if x == 0
                    || y == 0
                    || x + 1 == w
                    || y + 1 == h
                    || boxes.iter().any(|[a, b]| {
                        b[1] > 0.02
                            && a[1] < 1.95
                            && px >= a[0] - 0.46
                            && px <= b[0] + 0.46
                            && pz >= a[2] - 0.46
                            && pz <= b[2] + 0.46
                    })
                {
                    arena.cost[y * w + x] = 0;
                }
            }
        }
        Ok(arena)
    }
    fn center(&self, p: Cell) -> V {
        [
            self.origin[0] + p.0 as f32 * 0.5 + 0.25,
            0.,
            self.origin[2] + p.1 as f32 * 0.5 + 0.25,
        ]
    }
    fn nearest(&self, at: V) -> Option<Cell> {
        let idx = (((at[0] - self.origin[0]) * 2.).floor() as usize).min(self.w - 1);
        let row = (((at[2] - self.origin[2]) * 2.).floor() as usize).min(self.h - 1);
        self.cost
            .iter()
            .enumerate()
            .filter(|(_, c)| **c > 0)
            .map(|(i, _)| (i % self.w, i / self.w))
            .min_by_key(|&(a, b)| idx.abs_diff(a).pow(2) + row.abs_diff(b).pow(2))
    }
}
struct Bot {
    id: String,
    at: V,
    hp: u8,
    slot: usize,
    phase: f32,
    fire_at: u64,
    flash: u64,
    hurt: u64,
    down: u64,
    waypoints: Vec<Cell>,
    goal: Option<Cell>,
    next_plan: u64,
}
pub(super) struct Battle {
    arena: Arena,
    bots: Vec<Bot>,
    pub hp: u8,
    pub damage_until: u64,
}
const BODY: [([f32; 3], [f32; 3], [f32; 3]); 13] = [
    ([0., 1.13, 0.], [0.68, 0.66, 0.43], [0.90, 0.23, 0.10]),
    ([0., 1.69, 0.], [0.51, 0.42, 0.46], [0.86, 0.89, 0.92]),
    ([0., 1.71, 0.237], [0.43, 0.18, 0.052], [0.08, 0.12, 0.18]),
    ([0., 1.71, 0.27], [0.29, 0.066, 0.018], [1., 0.39, 0.08]),
    ([0., 1.16, 0.23], [0.26, 0.24, 0.055], [0.16, 0.19, 0.26]),
    ([0., 1.16, 0.27], [0.14, 0.14, 0.035], [1., 0.73, 0.11]),
    ([-0.195, 0.5, 0.], [0.22, 0.71, 0.29], [0.19, 0.24, 0.30]),
    ([0.195, 0.5, 0.], [0.22, 0.71, 0.29], [0.19, 0.24, 0.30]),
    ([-0.195, 0.13, 0.06], [0.28, 0.23, 0.42], [0.83, 0.32, 0.13]),
    ([0.195, 0.13, 0.06], [0.28, 0.23, 0.42], [0.83, 0.32, 0.13]),
    ([-0.43, 1.29, 0.16], [0.19, 0.26, 0.54], [0.73, 0.80, 0.82]),
    ([0.43, 1.29, 0.16], [0.19, 0.26, 0.54], [0.73, 0.80, 0.82]),
    ([0.43, 1.29, 0.48], [0.14, 0.14, 0.22], [0.15, 0.17, 0.19]),
];
impl Battle {
    pub fn open(
        scene: &mut scene::Scene,
        ids: &BTreeSet<String>,
        player: V,
    ) -> Result<Self, String> {
        let anchors: Vec<_> = scene
            .objects
            .iter()
            .filter(|o| ids.contains(&o.id))
            .map(|o| (o.id.clone(), o.world.transform_point([0.; 3])))
            .collect();
        scene.objects.retain(|o| !ids.contains(&o.id));
        let arena = Arena::new(scene)?;
        let mut bots: Vec<Bot> = vec![];
        let goal = arena.nearest(player).ok_or(INVALID)?;
        for (i, (id, p)) in anchors.into_iter().enumerate() {
            let start = arena.nearest(p).ok_or(INVALID)?;
            let at = arena.center(start);
            if bots
                .iter()
                .any(|other| math::length(math::sub(at, other.at)) < 0.91)
                || math::length(math::sub(at, player)) < 1.
                || route(arena.w, arena.h, &arena.cost, start, goal, true).is_none()
            {
                return Err("FPS_UNREACHABLE_SPAWN".into());
            }
            let slot = scene.objects.len();
            for (_, size, color) in BODY {
                scene.objects.push(scene::DrawObject {
                    id: id.clone(),
                    name: String::new(),
                    kind: "sentinel".into(),
                    color,
                    world: Mat4::IDENTITY,
                    pickable: true,
                    shape: scene::Shape::Solid {
                        mesh: Mesh::box_mesh(size),
                    },
                });
            }
            bots.push(Bot {
                id,
                slot,
                at,
                hp: 100,
                phase: 0.,
                fire_at: 300 + 55 * i as u64,
                flash: 0,
                hurt: 0,
                down: 0,
                waypoints: vec![],
                goal: None,
                next_plan: 0,
            });
        }
        let result = Self {
            arena,
            bots,
            hp: 100,
            damage_until: 0,
        };
        result.animate(scene, player, 0);
        Ok(result)
    }
    pub fn damage(&mut self, id: &str, power: u8, tick: u64) -> bool {
        let Some(bot) = self.bots.iter_mut().find(|b| b.id == id && b.hp > 0) else {
            return false;
        };
        bot.hp = bot.hp.saturating_sub(power);
        bot.hurt = tick + 9;
        if bot.hp == 0 {
            bot.down = tick;
            true
        } else {
            false
        }
    }
    pub fn health(&self, id: &str) -> Option<u8> {
        self.bots.iter().find(|b| b.id == id).map(|b| b.hp)
    }
    pub fn step(&mut self, scene: &mut scene::Scene, eye: V, tick: u64) -> u8 {
        let mut shots = 0u8;
        let goal = self.arena.nearest(eye);
        for i in 0..self.bots.len() {
            if self.bots[i].hp == 0 {
                continue;
            }
            let at = self.bots[i].at;
            let chest = math::add(at, [0., 1.20, 0.]);
            let dist = math::length(math::sub(eye, chest));
            // 同一帧使用玩家视线的首个三角形。墙、掩体和前排机器人都能挡住攻击。
            let visible=Ray::between(eye,chest).is_some_and(|r|matches!(pick::pick(scene,&r),pick::PickOutcome::Hit(h) if h.object_id==self.bots[i].id));
            let b = &mut self.bots[i];
            if visible && dist < 15. && tick >= b.fire_at {
                self.hp = self.hp.saturating_sub(7);
                self.damage_until = tick + 18;
                b.fire_at = tick + 230;
                b.flash = tick + 8;
                shots += 1;
            } else if !visible || dist >= 15. {
                b.fire_at = b.fire_at.max(tick + 45);
            }
            if dist < 1.55 || (visible && dist < 8.0) {
                continue;
            }
            if let Some(goal) = goal
                && tick >= b.next_plan
                && (b.goal != Some(goal) || b.waypoints.is_empty())
            {
                b.next_plan = tick + 24;
                b.goal = Some(goal);
                if let Some(start) = self.arena.nearest(at) {
                    b.waypoints = route(
                        self.arena.w,
                        self.arena.h,
                        &self.arena.cost,
                        start,
                        goal,
                        true,
                    )
                    .unwrap_or_default();
                    b.waypoints.reverse();
                    b.waypoints.pop();
                }
            }
            let Some(cell) = b.waypoints.last().copied() else {
                continue;
            };
            let delta = math::sub(self.arena.center(cell), at);
            let len = math::length(delta);
            let stride = len.min(1.95 / 60.);
            let next = math::add(at, math::scale(delta, stride / len.max(1e-6)));
            if self
                .bots
                .iter()
                .enumerate()
                .any(|(j, o)| j != i && o.hp > 0 && math::length(math::sub(o.at, next)) < 0.94)
            {
                continue;
            }
            let b = &mut self.bots[i];
            if len <= stride {
                b.waypoints.pop();
            }
            b.at = next;
            b.phase += stride * 5.;
        }
        self.animate(scene, eye, tick);
        shots
    }
    pub fn animate(&self, scene: &mut scene::Scene, player: V, tick: u64) {
        let rot = |phi| Mat4::from_trs([0.; 3], Quat::from_axis_x(phi), [1.; 3]);
        let tr = Mat4::translation;
        for b in &self.bots {
            let to = math::sub(player, b.at);
            let fall = if b.hp == 0 {
                (tick.saturating_sub(b.down) as f32 / 22.).min(1.)
            } else {
                0.
            };
            let root = Mat4::from_trs(
                math::add(b.at, [0., 0.25 * fall, 0.]),
                Quat::from_axis_angle([0., 1., 0.], to[0].atan2(to[2])),
                [1.; 3],
            ) * rot(-1.55 * fall);
            let stride = b.phase.sin() * 0.48 * (1. - fall);
            for (idx, (p, _, color)) in BODY.iter().enumerate() {
                let obj = &mut scene.objects[b.slot + idx];
                obj.pickable = b.hp > 0;
                obj.color = if tick < b.hurt {
                    [1., 0.77, 0.57]
                } else if (idx == 12 || idx == 3)
                    && b.hp > 0
                    && (b.flash > tick || b.fire_at.saturating_sub(tick) < 32)
                {
                    [1., 1., 0.3]
                } else if b.hp == 0 {
                    [0.22, 0.29, 0.33]
                } else {
                    *color
                };
                let joint = match idx {
                    6..=9 => {
                        tr([0., 0.85, 0.])
                            * rot(if idx % 2 == 0 { stride } else { -stride })
                            * tr([0., -0.85, 0.])
                    }
                    10..=12 => {
                        tr([0., 1.29, 0.])
                            * rot(if tick < b.flash { -0.38 } else { 0.12 * stride })
                            * tr([0., -1.29, 0.])
                    }
                    _ => Mat4::IDENTITY,
                };
                obj.world = root * joint * tr(*p);
            }
        }
    }
}
