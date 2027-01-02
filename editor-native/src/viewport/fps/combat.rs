//! 战斗是固定快照的可选玩法。训练目标只在本次运行中投影成机械哨兵，不改作者文档。
use super::{
    Gun, INVALID, Ray, flight, impacts, math, pick, scene, sentinel,
    tactics::{Brain, Motion},
};
use crate::navigation::grid::{Cell, route};
use std::collections::BTreeSet;
type V = [f32; 3];
#[path = "mission.rs"]
pub(super) mod mission;
#[path = "perception.rs"]
mod perception;
#[path = "tactical_cover.rs"]
mod tactical_cover;
#[path = "evasion.rs"]
mod evasion;
use super::frags::Frags;

struct Equipment {
    gun: Gun,
    grenade: bool,
    spotted: u16,
    muzzle: Option<V>,
}

// 伤害随命中弹丸携带的枪种结算，不能从射击者的当前装备反查。
fn incoming_damage(gun: Gun) -> u8 {
    match gun {
        Gun::Pulse => 7,
        Gun::Mp5 => 6,
        Gun::Ak47 => 11,
        Gun::Rail => 18,
    }
}

const SENTINEL_RADIUS: f32 = 0.46;
const BLAST_RADIUS: f32 = 5.;
const SENTINEL_HEIGHT: f32 = 1.95;
pub(super) const EYE_RATIO: f32 = 0.89;

// 视觉和寻路共用世界坐标的地面判定，厚度与本地旋转均不能代替表面高度。
pub(super) fn bounds(o: &scene::DrawObject) -> Result<[V; 2], String> {
    let scene::Shape::Solid { mesh } = &o.shape else {
        return Err(INVALID.into());
    };
    Ok(scene::world_bounds(&o.world, pick::local_bounds(mesh)))
}
pub(super) fn is_floor([lo, hi]: &[V; 2]) -> bool {
    hi[1].abs() < 0.02 && lo[1] < 0.
}
fn overlaps_player(feet: f32, height: f32) -> bool {
    feet < SENTINEL_HEIGHT && feet + height > 0.
}

struct Arena {
    origin: V,
    w: usize,
    h: usize,
    cost: Vec<u8>,
    obstacles: Vec<[V; 2]>,
}
impl Arena {
    fn new(scene: &scene::Scene) -> Result<Self, String> {
        let mut boxes = Vec::new();
        for o in &scene.objects {
            boxes.push(bounds(o)?);
        }
        let [origin, top] = boxes
            .iter()
            .copied()
            .filter(is_floor)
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
            obstacles: boxes
                .into_iter()
                .filter(|[a, b]| b[1] > 0.02 && a[1] < SENTINEL_HEIGHT)
                .collect(),
        };
        // 以半米作为寻路单位。障碍外扩角色半径，网格边界留出同样余量。
        for y in 0..h {
            for x in 0..w {
                let [px, _, pz] = arena.center((x, y));
                if x == 0
                    || y == 0
                    || x + 1 == w
                    || y + 1 == h
                    || arena.obstacles.iter().any(|[a, b]| {
                        px >= a[0] - SENTINEL_RADIUS
                            && px <= b[0] + SENTINEL_RADIUS
                            && pz >= a[2] - SENTINEL_RADIUS
                            && pz <= b[2] + SENTINEL_RADIUS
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
        if self.cost[row * self.w + idx] != 0 {
            return Some((idx, row));
        }
        self.cost
            .iter()
            .enumerate()
            .filter(|(_, c)| **c > 0)
            .map(|(i, _)| (i % self.w, i / self.w))
            .min_by_key(|&(a, b)| idx.abs_diff(a).pow(2) + row.abs_diff(b).pow(2))
    }
}
// 逻辑感知有独立朝向。表演层只消费实际位移与动作，不反馈目标坐标给寻路。
#[derive(Default)]
struct Locomotion {
    travel: V,
    heading: Option<f32>,
    aim: f32,
    aim_velocity: f32,
    pose_speed: f32,
    toss: Option<(u64, V)>,
}
impl Locomotion {
    const RELEASE: u64 = 21;
    fn phase(&self, tick: u64) -> f32 {
        self.toss
            .map_or(0., |(start, _)| {
                tick.saturating_sub(start) as f32 / (Self::RELEASE * 2) as f32
            })
            .min(1.)
    }
    fn approach(value: f32, rate: &mut f32, target: f32) -> f32 {
        let gap = target - value;
        *rate = *rate * 0.44 + gap * 0.11;
        if gap.abs() < 0.0005 && rate.abs() < 0.0005 {
            *rate = 0.;
            return target;
        }
        let next = value + *rate;
        if !(0.0..=1.0).contains(&next) {
            *rate = 0.;
        }
        next.clamp(0., 1.)
    }
    #[cfg(test)]
    fn blend(&mut self, delta: V, aiming: bool, look: V) {
        self.update_pose(delta, aiming, look, true)
    }
    fn update_pose(&mut self, delta: V, aiming: bool, look: V, smooth: bool) {
        if let Some(direction) = math::normalize(delta) {
            // 急转弯时按短弧分步调整落脚轴，避免转向当帧左右腿交换位置。
            if self.travel == [0.; 3] {
                self.travel = direction;
            } else {
                let old = self.travel[0].atan2(self.travel[2]);
                let change = direction[0].atan2(direction[2]) - old;
                let (x, z) = (old + change.sin().atan2(change.cos()).clamp(-0.36, 0.36)).sin_cos();
                self.travel = [x, 0., z];
            }
        }
        // 固定步二阶响应让举枪、收枪、急停和转向连续。只影响表演，绝不反推逻辑位移和命中。
        self.aim = if smooth {
            Self::approach(self.aim, &mut self.aim_velocity, if aiming { 1. } else { 0. })
        } else {
            (self.aim + if aiming { 0.13 } else { -0.09 }).clamp(0., 1.)
        };
        if look[0].hypot(look[2]) > 0.0001 {
            let desired = look[0].atan2(look[2]);
            let now = self.heading.unwrap_or(desired);
            let change = desired - now;
            // 穿过正负半圈走最短弧，按固定步限速，避免巡逻折返时瞬间翻身。
            self.heading = Some(now + change.sin().atan2(change.cos()).clamp(-0.17, 0.17));
        }
    }
    fn target(&self, at: V, goal: V) -> V {
        let Some(yaw) = self.heading else { return goal };
        let d = (goal[0] - at[0]).hypot(goal[2] - at[2]).max(0.1);
        [at[0] + yaw.sin() * d, goal[1], at[2] + yaw.cos() * d]
    }
}
struct Bot {
    locomotion: Locomotion,
    id: String,
    at: V,
    hp: u8,
    slot: usize,
    phase: f32,
    brain: Brain,
    sense: perception::Sense,
    aiming: bool,
    motion: f32,
    flash: u64,
    hurt: u64,
    reaction: Option<sentinel::Reaction>,
    limp_until: u64,
    disarm_until: u64,
    down: u64,
    waypoints: Vec<Cell>,
    goal: Option<Cell>,
    next_plan: u64,
}
pub(super) struct Battle {
    actor: Option<std::sync::Arc<sentinel::Actor>>,
    pub(super) mission: Option<mission::Mission>,
    arena: Arena,
    bots: Vec<Bot>,
    outfit: sentinel::Outfit,
    player_size: [f32; 2],
    previous_feet: V,
    pub(super) incoming: flight::Volley,
    pub hp: u8,
    pub damage_until: u64,
    stride: f32,
    shot: Option<V>,
    decoy: Option<(u64, V)>,
    next_decoy: u64,
    squad: Option<tactical_cover::Squad>,
    policy: evasion::Policy,
    equipment: Vec<Equipment>,
    throw_pending: Option<(V, V)>,
    next_throw: u64,
}
impl Battle {
    /// 只在构造本局时启用。旧关卡继续使用原巡逻与交战逻辑。
    pub(super) fn enable_squad(&mut self, on: bool) {
        // 每次开启新的实时战斗时固定策略。训练、普通巡逻和拆弹任务不复用歼灭战决策。
        self.policy = if on && self.mission.is_none() {
            evasion::Policy::SquadV2
        } else {
            evasion::Policy::Patrol
        };
        self.squad = on.then(|| tactical_cover::Squad::new(self.bots.len(), self.player_size[1]));
    }

    pub(super) fn equip_squad(&mut self, scene: &mut scene::Scene, guns: &[Gun], grenades: bool) {
        for (i, (bot, gear)) in self.bots.iter().zip(&mut self.equipment).enumerate() {
            if !guns.is_empty() {
                gear.gun = guns[i % guns.len()];
                sentinel::equip(scene, bot.slot, gear.gun);
            }
            gear.grenade = grenades;
        }
        if self.mission.is_none() && let Some(team) = &mut self.squad {
            self.policy = if team.assign_loadout(&self.equipment) {
                evasion::Policy::MixedV3
            } else {
                evasion::Policy::SquadV2
            };
        }
    }

    // 开火声只取真正发射的固定步；枪口余晖持续的后续帧不能重复播放。
    pub(super) fn fired_this_tick(&self, tick: u64) -> impl Iterator<Item = (V, Gun)> + '_ {
        self.bots
            .iter()
            .zip(&self.equipment)
            .filter(move |(bot, _)| bot.hp > 0 && Some(bot.flash) == tick.checked_add(8))
            .map(|(bot, gear)| {
                (
                    gear.muzzle
                        .unwrap_or_else(|| math::add(bot.at, [0., 1.35, 0.])),
                    gear.gun,
                )
            })
    }

    pub(super) fn take_throw(&mut self) -> Option<(V, V)> {
        self.throw_pending.take()
    }

    /// 玩家与全部队员共用同一爆心、射线遮挡、距离衰减；无阵营免伤。
    pub(super) fn blast(
        &mut self,
        center: V,
        tick: u64,
        scene: &scene::Scene,
        bounds: &pick::BoundsCache,
        eye: V,
    ) {
        let damage = |target: V, skip: Option<&str>| -> u8 {
            let d = math::length(math::sub(target, center));
            if !d.is_finite() || d >= BLAST_RADIUS {
                return 0;
            }
            if d > 0.001 {
                let Some(ray) = Ray::between(center, target) else {
                    return 0;
                };
                if !matches!(
                    bounds.segment(scene, &ray, d, skip).0,
                    pick::PickOutcome::Miss
                ) {
                    return 0;
                }
            }
            ((BLAST_RADIUS - d) * 30.).ceil().min(100.) as u8
        };
        let body = math::sub(eye, [0., self.player_size[1] * (EYE_RATIO - 0.6), 0.]);
        let power = damage(body, None);
        if power > 0 && self.hp > 0 {
            self.hp = self.hp.saturating_sub(power);
            self.damage_until = tick + 18;
        }
        for b in self.bots.iter_mut().filter(|b| b.hp > 0) {
            let power = damage(math::add(b.at, [0., 1.15, 0.]), Some(&b.id));
            if power == 0 {
                continue;
            }
            b.hp = b.hp.saturating_sub(power);
            b.hurt = b.hurt.max(tick + 15);
            b.reaction = Some(sentinel::Reaction {
                zone: sentinel::Zone::Torso,
                tick,
                heavy: true,
            });
            if b.hp == 0 {
                b.down = tick;
            }
        }
    }

    pub fn open(
        scene: &mut scene::Scene,
        ids: &BTreeSet<String>,
        player: V,
        player_size: [f32; 2],
        outfit: sentinel::Outfit,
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
                || (overlaps_player(player[1], player_size[1])
                    && (at[0] - player[0]).hypot(at[2] - player[2])
                        < (player_size[0] + SENTINEL_RADIUS).max(1.))
                || route(arena.w, arena.h, &arena.cost, start, goal, true).is_none()
            {
                return Err("FPS_UNREACHABLE_SPAWN".into());
            }
            let slot = sentinel::spawn_dressed(scene, &id, outfit);
            bots.push(Bot {
                locomotion: Default::default(),
                id,
                slot,
                at,
                hp: 100,
                phase: 0.,
                brain: Brain::new(i),
                sense: perception::Sense::new(at, &arena, player, i),
                motion: 0.,
                aiming: false,
                flash: 0,
                hurt: 0,
                reaction: None,
                limp_until: 0,
                disarm_until: 0,
                down: 0,
                waypoints: vec![],
                goal: None,
                next_plan: 0,
            });
        }
        let result = Self {
            actor:None,
            mission: None,
            arena,
            outfit,
            player_size,
            previous_feet: player,
            incoming: Default::default(),
            squad: None,
            policy: evasion::Policy::Patrol,
            equipment: (0..bots.len())
                .map(|_| Equipment {
                    gun: Gun::Pulse,
                    grenade: false,
                    spotted: 0,
                    muzzle: None,
                })
                .collect(),
            throw_pending: None,
            next_throw: 210,
            bots,
            hp: 100,
            damage_until: 0,
            stride: 0.,
            shot: None,
            decoy: None,
            next_decoy: 0,
        };
        result.animate(scene, player, 0);
        Ok(result)
    }
    /// 必须由实际三角形的绘制槽位定位，不能按世界高度推断弯腿或抬臂的部位。
    pub(super) fn strike(
        &mut self,
        id: &str,
        slot: usize,
        gun: Gun,
        tick: u64,
    ) -> Option<(sentinel::Zone, u8, bool)> {
        use sentinel::Zone::*;
        let b = self.bots.iter_mut().find(|b| b.id == id && b.hp > 0)?;
        let zone = sentinel::zone(slot.checked_sub(b.slot)?)?;
        let (light, charged, stun) = match zone {
            Head => (75, 100, 21),
            Torso => (40, 100, 9),
            LeftArm | RightArm => (25, 60, 12),
            LeftLeg | RightLeg => (30, 70, 10),
            Weapon => (12, 35, 16),
        };
        let heavy = gun == Gun::Rail;
        let power = match gun {
            Gun::Mp5 => light * 3 / 4,
            Gun::Ak47 => light + light / 4,
            Gun::Rail => charged,
            Gun::Pulse => light,
        };
        let actual = power.min(b.hp);
        b.reaction = Some(sentinel::Reaction { zone, heavy, tick });
        b.hurt = b.hurt.max(tick + stun);
        match zone {
            LeftLeg | RightLeg => b.limp_until = tick + if heavy { 70 } else { 46 },
            LeftArm | RightArm | Weapon => b.disarm_until = tick + if heavy { 68 } else { 40 },
            _ => {}
        }
        b.hp -= actual;
        if b.hp == 0 {
            b.down = tick;
        }
        Some((zone, actual, b.hp == 0))
    }

    #[cfg(test)]
    fn damage(&mut self, id: &str, power: u8, tick: u64) -> bool {
        let Some(bot) = self.bots.iter().find(|b| b.id == id) else {
            return false;
        };
        self.strike(
            id,
            bot.slot,
            if power >= 100 { Gun::Rail } else { Gun::Pulse },
            tick,
        )
        .is_some_and(|x| x.2)
    }
    pub fn health(&self, id: &str) -> Option<u8> {
        self.bots.iter().find(|b| b.id == id).map(|b| b.hp)
    }
    // 哨兵是运行期投影，不在固定物理快照内。先将本步位移裁到首个接触点，
    // 再交给 Jolt 处理地形与掩体，不能事后仅改镜头坐标。已接触时允许向外走。
    pub(super) fn player_motion(&self, at: V, input: [f32; 2], step_m: f32) -> [f32; 2] {
        if !overlaps_player(at[1], self.player_size[1]) {
            return input;
        }
        let radius = self.player_size[0] + SENTINEL_RADIUS;
        let [dx, dz] = input.map(|v| v * step_m);
        let a = dx * dx + dz * dz;
        if !a.is_finite() || a <= 0. {
            return [0.; 2];
        }
        let mut limit = 1.0_f32;
        for bot in self.bots.iter().filter(|b| b.hp > 0) {
            let x = at[0] - bot.at[0];
            let z = at[2] - bot.at[2];
            let dot = x * dx + z * dz;
            if dot >= 0. {
                continue;
            }
            let c = x * x + z * z - radius * radius;
            if c <= 0. {
                return [0.; 2];
            }
            let disc = dot * dot - a * c;
            if disc > 0. {
                // 用较小根的等价形式，避免已贴近目标时相减损失精度。
                limit = limit.min(c / (-dot + disc.sqrt()));
            }
        }
        input.map(|v| v * limit)
    }
    fn free(&self, at: V, next: V, me: usize) -> bool {
        let cell = |v: V| {
            (
                ((v[0] - self.arena.origin[0]) * 2.).floor() as isize,
                ((v[2] - self.arena.origin[2]) * 2.).floor() as isize,
            )
        };
        let open = |x: isize, y: isize| {
            x >= 0
                && y >= 0
                && (x as usize) < self.arena.w
                && (y as usize) < self.arena.h
                && self.arena.cost[y as usize * self.arena.w + x as usize] != 0
        };
        let (x, y) = cell(next);
        let (u, v) = cell(at);
        // 单步小于半格，斜跨格边也须校验两个正交邻格，不能从掩体角穿过去。
        open(x, y)
            && open(u, y)
            && open(x, v)
            // 格心可走不保证整条位移安全，按连续线段与扩张后的掩体求交。
            && !self.arena.obstacles.iter().any(|[a,b]| {
                let (mut enter, mut exit) = (0_f32, 1_f32);
                for axis in [0, 2] {
                    let delta = next[axis] - at[axis];
                    let lo = a[axis] - SENTINEL_RADIUS - at[axis];
                    let hi = b[axis] + SENTINEL_RADIUS - at[axis];
                    if delta == 0. {
                        if lo > 0. || hi < 0. {return false;}
                    } else {
                        let (t, u) = (lo/delta, hi/delta);
                        enter = enter.max(t.min(u));
                        exit = exit.min(t.max(u));
                        if enter > exit {return false;}
                    }
                }
                true
            })
            && !self.bots.iter().enumerate().any(|(j, other)| {
                j != me && other.hp > 0 && math::length(math::sub(other.at, next)) < 0.94
            })
    }

    fn pursue(&mut self, i: usize, goal: Cell, tick: u64) -> Option<V> {
        let bot = &self.bots[i];
        if tick >= bot.next_plan && (bot.goal != Some(goal) || bot.waypoints.is_empty()) {
            let start = self.arena.nearest(bot.at)?;
            // 对队友占据的格子加代价而非彻底封死窄路，移动时仍做实体防穿透。
            let traffic = (self.mission.is_some() || self.squad.is_some()).then(|| {
                let mut costs = self.arena.cost.clone();
                for (j, other) in self.bots.iter().enumerate() {
                    if i == j || other.hp == 0 {
                        continue;
                    }
                    if let Some((x, y)) = self.arena.nearest(other.at) {
                        for z in y.saturating_sub(2)..=(y + 2).min(self.arena.h - 1) {
                            for a in x.saturating_sub(2)..=(x + 2).min(self.arena.w - 1) {
                                let c = &mut costs[z * self.arena.w + a];
                                if *c > 0 {
                                    *c = if a.abs_diff(x).max(z.abs_diff(y)) < 2 {
                                        12
                                    } else {
                                        3
                                    };
                                }
                            }
                        }
                    }
                }
                costs
            });
            let bot = &mut self.bots[i];
            bot.next_plan = tick + 24;
            bot.goal = Some(goal);
            bot.waypoints = route(
                self.arena.w,
                self.arena.h,
                traffic.as_deref().unwrap_or(&self.arena.cost),
                start,
                goal,
                true,
            )
            .unwrap_or_default();
            bot.waypoints.reverse();
            bot.waypoints.pop();
        }
        let bot = &self.bots[i];
        let next = self.arena.center(*bot.waypoints.last()?);
        let speed = if self.mission.is_some() {
            2.70
        } else if self.squad.is_some() {
            2.43
        } else {
            1.95
        };
        let delta = math::sub(next, bot.at);
        let len = math::length(delta);
        if len <= speed / 60. {
            return Some(next);
        }
        Some(math::add(bot.at, math::scale(delta, (speed / 60.) / len)))
    }

    fn move_agent(&mut self, i: usize, eye: V, goal: Cell, motion: Motion, tick: u64) {
        let at = self.bots[i].at;
        let offset = math::sub(eye, at);
        let dist = offset[0].hypot(offset[2]);
        // 遮挡后，绕路与横移也只按已知方向计算，玩家实时位置仅用于胶囊防穿透。
        let facing = if self.squad.is_some() && self.mission.is_none() {
            math::sub(self.bots[i].sense.gaze(), at)
        } else {
            offset
        };
        let dir = math::normalize([facing[0], 0., facing[2]]).unwrap_or([0., 0., 1.]);
        let side = [dir[2], 0., -dir[0]];
        let shift = |toward: V, step: f32| math::add(at, math::scale(toward, step / 60.));
        let candidate = match motion {
            Motion::Hold => return,
            Motion::Advance => self.pursue(i, goal, tick),
            Motion::Left => Some(shift(side, -1.48)),
            Motion::Right => Some(shift(side, 1.48)),
            Motion::Retreat => Some(shift(dir, -1.72)),
        };
        // 被同伴挡住时改走切向空位。每次横移都作废旧路，不能从侧面直接折返旧路径穿墙。
        let overlap = overlaps_player(
            eye[1] - self.player_size[1] * EYE_RATIO,
            self.player_size[1],
        );
        let contact = (self.player_size[0] + SENTINEL_RADIUS).max(1.1);
        let viable = |p: &V| {
            let separation = (eye[0] - p[0]).hypot(eye[2] - p[2]);
            self.free(at, *p, i)
                && (!overlap
                    || (motion == Motion::Retreat && separation >= dist)
                    || (dist >= 1.2 && separation >= contact))
        };
        let direct = candidate.filter(viable);
        let direction = match motion {
            Motion::Left => 1.,
            Motion::Right => -1.,
            _ if i % 2 == 0 => -1.,
            _ => 1.,
        };
        let next = direct
            .or_else(|| Some(shift(side, direction * 1.20)).filter(viable))
            .or_else(|| {
                (self.mission.is_some() || self.squad.is_some())
                    .then(|| shift(side, -direction * 1.20))
                    .filter(viable)
            });
        let bot = &mut self.bots[i];
        if direct.is_none() || motion != Motion::Advance {
            bot.goal = None;
            bot.waypoints.clear();
        } else if let Some(&cell) = bot.waypoints.last()
            && direct == Some(self.arena.center(cell))
        {
            bot.waypoints.pop();
        }
        if let Some(mut p) = next {
            if tick < bot.limp_until {
                // 先裁短下一步，再用真实位移计算步态，避免仅减动画速度造成滑步。
                p = math::add(bot.at, math::scale(math::sub(p, bot.at), 0.34));
            }
            let stride = math::length(math::sub(p, at));
            bot.at = p;
            bot.phase += stride * 5.;
        }
    }

    #[cfg(test)]
    fn step(&mut self, scene: &mut scene::Scene, eye: V, tick: u64) -> u8 {
        let bounds = pick::BoundsCache::new(scene);
        self.step_with_bounds(scene, eye, tick, &bounds, &mut Default::default(), &Frags::default())
            .unwrap()
    }

    pub fn step_with_bounds(
        &mut self,
        scene: &mut scene::Scene,
        eye: V,
        tick: u64,
        bounds: &pick::BoundsCache,
        impacts: &mut impacts::Impacts,
        frags: &Frags,
    ) -> Result<u8, String> {
        let Some(_) = self.arena.nearest(eye) else {
            return Err(INVALID.into());
        };
        let feet = math::sub(eye, [0., self.player_size[1] * EYE_RATIO, 0.]);
        if let Some(m) = &mut self.mission {
            m.recover(&self.bots, &self.arena)
        }
        let noise = self.stimuli(eye, feet, tick);
        let squad = self.squad.as_mut().filter(|_| self.mission.is_none());
        if let Some(squad) = squad {
            // 先拍下所有人的感知，再分配任务，避免同一步后面的队员看到先移动者的新位置。
            squad.observe(&self.arena, &self.bots, scene, bounds, eye, tick, noise);
        }
        // 先用整队前帧位置评估风险，最终位移仍然逐人做碰撞复核。
        let escapes = self.escapes(eye, tick, frags);
        for i in 0..self.bots.len() {
            let escape = escapes.get(i).copied().flatten();
            let b = &mut self.bots[i];
            if b.hp == 0 {
                continue;
            }
            let chest = math::add(b.at, [0., 1.20, 0.]);
            let dist = math::length(math::sub(eye, chest));
            // 视线决定是否瞄准。已经飞出的子弹仍按当前遮挡和玩家位移独立结算。
            let visible = if let Some(s) = self.squad.as_ref().filter(|_| self.mission.is_none()) {
                s.visible(i)
            } else {
                tick>=b.disarm_until && dist<(if self.mission.is_some(){24.}else{15.}) && Ray::between(eye,chest).is_some_and(|r|
                    matches!(bounds.pick(scene,&r),pick::PickOutcome::Hit(h) if h.object_id==b.id))
            };
            let (goal, decision, aiming, fire, call) = if escape.is_some() {
                if let Some(squad) = &mut self.squad {
                    squad.disengage(i, tick);
                }
                b.goal = None;
                b.next_plan = 0;
                b.waypoints.clear();
                (self.arena.nearest(b.at).ok_or(INVALID)?, Motion::Hold, false, false, false)
            } else if let Some(m) = &mut self.mission {
                let (cell, movement, aiming, fire) =
                    m.decide(i, b, &self.arena, eye, tick, visible);
                (cell, movement, aiming, fire, false)
            } else if let Some(squad) = &mut self.squad {
                squad.decide(i, b, &self.arena, self.equipment[i].gun, tick)
            } else {
                b.perceive(&self.arena, eye, tick, visible, noise)
            };
            b.aiming = aiming || fire;

            // 只在确实看见目标、已观察足够长且有反应时间时投掷。全队共享冷却，
            // 每人只携带一枚；已进入物理世界的投掷物不再读取对手坐标。
            let gear = &mut self.equipment[i];
            if gear.grenade
                && escape.is_none()
                && visible
                && (self.mission.is_some() || self.squad.as_ref().is_none_or(|s| s.safe_throw(i)))
                && (6.0..=12.5).contains(&dist)
                && tick >= b.hurt
                && tick >= b.disarm_until
                && math::dot(
                    math::normalize(math::sub(b.sense.gaze(), b.at)).unwrap_or([0.; 3]),
                    math::normalize(math::sub(eye, b.at)).unwrap_or([0.; 3]),
                ) > 0.35
            {
                gear.spotted = gear.spotted.saturating_add(1);
            } else {
                gear.spotted = 0;
            }
            let throwing = !fire
                && gear.spotted >= 55
                && tick >= self.next_throw
                && self.throw_pending.is_none();
            if throwing {
                // 预备动作记录当时所见位置。离手之前受击可打断，离手后不能追踪目标。
                b.locomotion.toss = Some((tick, eye));
                self.next_throw = tick + 480;
                gear.grenade = false;
                b.disarm_until = tick + 43;
                b.aiming = false;
            }
            if fire {
                let muzzle = sentinel::muzzle(scene, b.slot).ok_or(INVALID)?;
                let mut center = math::add(feet, [0., self.player_size[1] * 0.62, 0.]);
                if self.mission.is_some() || self.squad.is_some() {
                    // 根据可见的上一步位移有限预判，按实际飞行时间补偿抛物线，保留侧移闪避窗口。
                    let dt = (math::length(math::sub(center, muzzle)) / 27.).min(0.90);
                    center = math::add(
                        center,
                        math::scale(math::sub(feet, self.previous_feet), dt * 30.),
                    );
                    center[1] += 4.905 * dt * dt;
                }
                self.incoming
                    .launch(chest, muzzle, center, gear.gun, Some(b.slot))?;
                gear.muzzle = Some(muzzle);
                b.flash = tick + 8;
            }
            if let Some((start, _)) = b.locomotion.toss {
                let age = tick.saturating_sub(start);
                if age <= Locomotion::RELEASE && tick < b.hurt || age >= 2 * Locomotion::RELEASE {
                    b.locomotion.toss = None;
                }
            }
            let origin = b.at;
            let motion = if b.locomotion.toss.is_some()
                || tick < b.hurt && b.reaction.is_some_and(|r| r.zone == sentinel::Zone::Head)
            {
                Motion::Hold
            } else {
                decision
            };
            if call {
                self.alert_nearby(i, eye, tick);
            }
            if let Some(step) = escape {
                if self.free(origin, step, i) {
                    self.bots[i].at = step;
                    self.bots[i].phase += math::length(math::sub(step, origin)) * 5.;
                }
            } else {
                self.move_agent(i, eye, goal, motion, tick);
            }
            let bot = &mut self.bots[i];
            let delta = math::sub(bot.at, origin);
            // 常规横移是最慢的完整步幅，单步速度不得再次缩短支撑脚的后移距离。
            let fraction = (math::length(delta) * 60. / 1.48).min(1.);
            bot.motion = if self.policy == evasion::Policy::MixedV3 {
                Locomotion::approach(bot.motion, &mut bot.locomotion.pose_speed, fraction)
            } else {
                bot.motion + (fraction - bot.motion).clamp(-0.10, 0.18)
            };
            let gaze = bot
                .locomotion
                .toss
                .map_or_else(|| bot.sense.gaze(), |(_, target)| target);
            bot.locomotion.update_pose(
                delta,
                bot.aiming && bot.locomotion.toss.is_none(),
                math::sub(gaze, bot.at),
                self.policy == evasion::Policy::MixedV3,
            );
            // 和姿势解算共用本步已限速的朝向，投出后禁止继续跟踪目标。
            if let Some((start, aim)) = bot.locomotion.toss {
                if tick.saturating_sub(start) == Locomotion::RELEASE {
                    let facing = if self.squad.is_some() {
                        bot.locomotion.target(bot.at, aim)
                    } else {
                        aim
                    };
                    self.throw_pending =
                        Some((sentinel::throw_origin(bot.at, facing, self.outfit), aim));
                }
            }
        }
        let player = flight::Player {
            feet,
            previous: self.previous_feet,
            size: self.player_size,
        };
        self.previous_feet = feet;
        let mut landed = 0;
        for stop in self.incoming.advance(scene, bounds, tick, Some(player))? {
            match stop {
                flight::Stop::Player(gun) if self.hp > 0 => {
                    self.hp = self.hp.saturating_sub(incoming_damage(gun));
                    self.damage_until = tick + 18;
                    landed += 1;
                }
                flight::Stop::World {
                    contact,
                    point,
                    gun,
                } => {
                    if let Some(hit) =
                        impacts::Impact::record(scene, contact, point, tick, gun == Gun::Rail)
                    {
                        impacts.push(hit);
                    }
                }
                _ => {}
            }
        }
        if let Some(m) = &mut self.mission {
            m.update(&self.bots, &self.arena, feet, self.hp, tick);
            m.draw(scene, &self.bots, tick);
        }
        self.animate(scene, eye, tick);
        Ok(landed)
    }

    // 仅为准备阶段绘制手中道具，离手当帧由物理投掷物接管。
    pub(super) fn held_grenade(&self, scene: &scene::Scene, tick: u64) -> Option<V> {
        let bot = self.bots.iter().find(|b| {
            b.hp > 0
                && b.locomotion.toss.is_some_and(|(start, _)| {
                    (3..Locomotion::RELEASE).contains(&tick.saturating_sub(start))
                })
        })?;
        sentinel::throw_palm(scene, bot.slot, self.outfit)
    }

    // 只替换可视几何，敌人的物理体、装备顺序、识别和命中槽不随来源改变。
    pub(super) fn cast(&mut self,scene:&mut scene::Scene,actor:std::sync::Arc<sentinel::Actor>){
        if let Some(body)=&actor.body{
            for bot in &self.bots{body.install(scene,bot.slot)}
        }
        self.actor=Some(actor);
    }
    pub fn animate(&self, scene: &mut scene::Scene, player: V, tick: u64) {
        for (i, b) in self.bots.iter().enumerate() {
            let distance=math::length(math::sub(player,b.at));
            sentinel::pose_actor(
                scene,
                b.slot,
                sentinel::Pose {
                    at: b.at,
                    player: if self.mission.is_some() {
                        self.mission
                            .as_ref()
                            .and_then(|m| m.face(i))
                            .unwrap_or(player)
                    } else if self.squad.is_some() {
                        let target = b.locomotion.toss.map_or_else(|| b.sense.gaze(), |(_, v)| v);
                        b.locomotion.target(b.at, target)
                    } else {
                        b.sense.gaze()
                    },
                    travel: b.locomotion.travel,
                    throwing: if b.hp == 0 {
                        0.
                    } else {
                        b.locomotion.phase(tick)
                    },
                    aim_blend: b.locomotion.aim,
                    phase: b.phase,
                    motion: b.motion,
                    tick,
                    flash_until: b.flash,
                    hurt_until: b.hurt,
                    reaction: b.reaction,
                    down_at: (b.hp == 0).then_some(b.down),
                    aiming: b.aiming && b.hp > 0,
                    outfit: self.outfit,
                },distance,self.actor.as_deref()
            );
        }
    }
}

#[cfg(test)]
#[path = "combat_tests.rs"]
mod tests;
