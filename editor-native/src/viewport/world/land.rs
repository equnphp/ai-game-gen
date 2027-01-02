//! 以 16 米地块为几何缓存单元，跨区时只生成进入可见圈的地块。
use super::super::{
    math::{Mat4, Quat, Ray},
    mesh::Mesh,
    scene::{DrawObject, Scene, Shape},
    skinning::{Influence, SkinInstance},
};
use super::{
    data::{Spec, View},
    sim::{self, Cell, Point, SIDE, Sim},
    stream::{self, Page, Stream},
    terrain,
};
use std::{collections::BTreeMap, sync::Arc};

#[path = "horizon.rs"]
mod horizon;
type V = [f32; 3];
/// 探索世界的线性 RGB 环境光；渲染侧应在色调映射前读取，避免重复叠加旧环境项。
pub const AMBIENT_LINEAR: V = [0.18, 0.20, 0.24];

pub fn y(spec: &Spec, x: f32, z: f32) -> f32 {
    // 与地表相同的两组三角面，角色脚点不在不同的曲面上插值。
    let (a, b) = (x.floor(), z.floor());
    let (u, v) = (x - a, z - b);
    let h = |i: f32, j: f32| terrain::height(spec.seed, a + i, b + j);
    if u + v <= 1. {
        h(0., 0.) * (1. - u - v) + h(1., 0.) * u + h(0., 1.) * v
    } else {
        h(1., 1.) * (u + v - 1.) + h(1., 0.) * (1. - v) + h(0., 1.) * (1. - u)
    }
}
pub(super) fn trs(position: V, angle: f32, scale: V) -> Mat4 {
    Mat4::from_trs(position, Quat::from_axis_angle([0., 1., 0.], angle), scale)
}
pub(super) fn object(mesh: Mesh, color: V) -> DrawObject {
    let bounds = super::super::scene::mesh_bounds(&mesh);
    DrawObject {
        id: String::new(),
        name: String::new(),
        kind: "land".into(),
        world: Mat4::IDENTITY,
        shape: Shape::Shared {
            mesh: Arc::new(mesh),
            bounds,
        },
        color,
        pickable: false,
    }
}
fn walker_body() -> DrawObject {
    // 跨区会重新生成绘制列表，常量绑定只创建一次，传入的是独立的姿态副本。
    static BODY: std::sync::OnceLock<SkinInstance> = std::sync::OnceLock::new();
    let skin = BODY
        .get_or_init(|| {
            let rig = crate::asset3d::skin::walker_rig();
            let mesh = Mesh {
                positions: rig.vertices.iter().map(|v| v.position).collect(),
                normals: rig.vertices.iter().map(|v| v.normal).collect(),
                indices: rig.indices.clone(),
            };
            let influences = rig
                .vertices
                .iter()
                .map(|v| Influence {
                    joints: v.joints.map(|j| u8::try_from(j).expect("骨架索引已校验")),
                    weights: v.weights,
                })
                .collect();
            SkinInstance::bind(mesh, influences, (0..rig.joints.len()).collect())
                .expect("内置步行体绑定有效")
        })
        .clone();
    DrawObject {
        id: String::new(),
        name: String::new(),
        kind: "land".into(),
        world: Mat4::IDENTITY,
        shape: Shape::Skinned {
            skin: Box::new(skin),
        },
        color: [0.96, 0.31, 0.12],
        pickable: false,
    }
}
#[cfg(test)]
fn tile(w: &Spec, k: Cell) -> Vec<DrawObject> {
    Page::generate(w, k).objects
}

#[derive(Default)]
pub struct Landscape {
    tiles: BTreeMap<Cell, Page>,
    horizon: horizon::Horizon,
    source: Option<Spec>,
    stream: Option<Stream>,
    suspended: bool,
    budget: super::budget::Budget,
    // 未进入实时帧循环的离屏静帧保持一次构建完整结果。
    remaining: Option<u8>,
    waiting: bool,
    changed: bool,
    pub scene: Scene,
    pub key: u64,
    center: Option<Cell>,
    goals: Vec<(usize, usize, f32)>,
    peer_start: Option<usize>,
    pub loaded: usize,
}
impl Landscape {
    pub fn streaming(w: &Spec, root: &std::path::Path) -> Self {
        Self {
            source: Some(w.clone()),
            stream: Stream::new(w, root),
            ..Self::default()
        }
    }

    pub fn ground(&self, spec: &Spec, c: Cell) -> stream::Ground {
        // 特别宽的平板窗口可能超出 5×5 驻留圈；边缘也不能把未加载网格视作空地。
        let k = (c.0.div_euclid(SIDE), c.1.div_euclid(SIDE));
        self.tiles
            .get(&k)
            .map_or_else(|| stream::Ground::sample(spec, c), |p| p.grid.at(c))
    }

    // 只对屏幕上实际驻留的地面做首交点测试。射线穿出加载圈后不凭噪声猜测落点。
    // 用地块包围区间剔除无关网格，命中时直接读取与绘制一致的四角高度和对角线。
    pub fn hit_ground(&self, ray: &Ray) -> Option<Point> {
        let w = self.source.as_ref()?;
        if w.view == View::Flat {
            return None;
        }
        let r = w.bound();
        let [ox, oy, oz] = ray.origin.map(f64::from);
        let [dx, dy, dz] = ray.dir.map(f64::from);
        let mut best = f64::INFINITY;
        let mut hit = None;
        self.center?;
        for (&(cx, cz), page) in &self.tiles {
            let x0 = (cx * SIDE).max(-r);
            let x1 = ((cx + 1) * SIDE).min(r);
            let z0 = (cz * SIDE).max(-r);
            let z1 = ((cz + 1) * SIDE).min(r);
            let mut start = 0.0_f64;
            let mut end = best;
            for (o, d, lo, hi) in [(ox, dx, x0, x1), (oz, dz, z0, z1)] {
                let (a, b) = (lo as f64, hi as f64);
                if d == 0. {
                    if !(a..=b).contains(&o) {
                        end = -1.;
                    }
                } else {
                    let (t0, t1) = ((a - o) / d, (b - o) / d);
                    start = start.max(t0.min(t1));
                    end = end.min(t0.max(t1));
                }
            }
            if start > end {
                continue;
            }
            let h = |x, z| f64::from(page.grid.at((x, z)).h);
            for x in x0..x1 {
                for z in z0..z1 {
                    let (a, b, c, d) = (h(x, z), h(x + 1, z), h(x, z + 1), h(x + 1, z + 1));
                    let (u, v) = (ox - x as f64, oz - z as f64);
                    // 每个面都满足 y = base + sx*u + sz*v。只命中朝向相机的一侧。
                    for (base, sx, sz, upper) in
                        [(a, b - a, c - a, false), (b + c - d, d - c, d - b, true)]
                    {
                        let denom = dy - sx * dx - sz * dz;
                        if denom >= 0. {
                            continue;
                        }
                        let t = (base + sx * u + sz * v - oy) / denom;
                        if !(start..=end).contains(&t) || t >= best {
                            continue;
                        }
                        let (p, q) = (u + t * dx, v + t * dz);
                        if !(0.0..=1.0).contains(&p)
                            || !(0.0..=1.0).contains(&q)
                            || (upper && p + q < 1.)
                            || (!upper && p + q > 1.)
                        {
                            continue;
                        }
                        best = t;
                        hit = Some([(ox + t * dx) as f32, (oz + t * dz) as f32]);
                    }
                }
            }
        }
        hit
    }

    // 利用宿主已有的横屏等待帧分批建基础块。即便等待期缩短或首帧直接进入，
    // 正式 prepare 仍会提交完整窗口。未激活的缓存不产生可拾取的地面。
    pub fn prime(&mut self, g: &Sim) {
        if self.suspended || self.center.is_some() || self.source.as_ref() != Some(&g.spec) {
            return;
        }
        let (x, z) = sim::chunk(g.state.pos);
        self.tiles
            .retain(|&(a, b), _| (x - a).abs() <= 2 && (z - b).abs() <= 2);
        if self.tiles.len() == 25 {
            return;
        }
        let mut quota = 3;
        for radius in 0_i32..=2 {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    let cell = (x + dx, z + dz);
                    if dx.abs().max(dz.abs()) == radius
                        && stream::inside(&g.spec, cell)
                        && let std::collections::btree_map::Entry::Vacant(slot) =
                            self.tiles.entry(cell)
                    {
                        slot.insert(Page::generate(&g.spec, cell));
                        quota -= 1;
                        if quota == 0 {
                            return;
                        }
                    }
                }
            }
        }
    }
    pub fn tier(&self) -> super::budget::Tier {
        self.budget.tier
    }
    // 每次提交真实表现帧只发放一次额度。固定步跨区和 pose 可能重复调用 prepare。
    pub fn begin_frame(&mut self, dt: f64, active: bool, at: Point, yaw: f32) {
        let before = self.tier();
        let ready = active && !self.suspended && self.center.is_some();
        if !self.suspended
            && let Some(stream) = &mut self.stream
        {
            stream.poll_frame(ready);
        }
        let backlog = self.stream.as_ref().is_some_and(Stream::congested);
        self.budget.update(dt, ready, at, yaw, backlog);
        let tier = self.tier();
        self.remaining = Some(if self.suspended { 0 } else { tier.builds() });
        if before != tier {
            self.changed = true;
            if let Some(loader) = &mut self.stream {
                loader.detail_policy(tier == super::budget::Tier::Full);
            }
        }
    }
    pub fn set_suspended(&mut self, value: bool) {
        if value {
            self.budget.pause();
            if self.remaining.is_some() {
                self.remaining = Some(0);
            }
        }
        if value
            && !self.suspended
            && let Some(loader) = &mut self.stream
        {
            loader.suspend();
        }
        self.suspended = value;
    }

    pub fn prepare(&mut self, game: &Sim) {
        let w = &game.spec;
        if self.source.as_ref() != Some(w) {
            // 更换配方时断开旧通道，不能从上一次试玩接收迟到的地块。
            *self = Self {
                source: Some(w.clone()),
                suspended: self.suspended,
                remaining: self.remaining,
                ..Default::default()
            };
        }
        let center = sim::chunk(game.state.pos);
        if !self.suspended
            && self.remaining.is_none()
            && let Some(loader) = &mut self.stream
        {
            loader.poll();
        }
        let mut retired = Vec::new();
        let moved = self.center != Some(center);
        let adjacent = moved
            && !self.suspended
            && self.stream.is_some()
            && self
                .center
                .is_some_and(|(x, z)| (center.0 - x).abs().max((center.1 - z).abs()) == 1);
        let mut revisit = stream::Revisit::default();
        if moved {
            if self.center.is_none() {
                self.loaded = self.tiles.len();
            }
            let (a, b) = center;
            // 先解除旧场景对淘汰网格的引用；保留重叠区 Page，不在相机转动时重复建模。
            self.scene = Scene::default();
            // 只保留一步可折返的外沿。跳转或服务器重定位时不能让旧区继续占用网格缓存。
            for (k, mut page) in self
                .tiles
                .extract_if(.., |&(x, z), _| (x - a).abs() > 2 || (z - b).abs() > 2)
            {
                if !self.suspended && self.stream.is_some() {
                    retired.push((k, Arc::clone(&page.grid)));
                }
                if adjacent {
                    page.near = None;
                    revisit.bases.insert(k, page);
                }
            }
            // 先构成整个待激活窗口。预取没赶上或后台资源耗尽时同步补齐缺块，
            // 不提交空白区域，不在异步回调里写入玩家、碰撞或收集状态。
            let mut window = BTreeMap::new();
            for x in a - 2..=a + 2 {
                for z in b - 2..=b + 2 {
                    let k = (x, z);
                    if !stream::inside(w, k) {
                        continue;
                    }
                    let page = match self.tiles.remove(&k) {
                        Some(active) => active,
                        None => {
                            // 累计装载数只供诊断和首帧判定，长期巡游不能溢出回到未载入状态。
                            self.loaded = self.loaded.saturating_add(1);
                            if let Some(ready) = self.stream.as_mut().and_then(|s| s.take(k)) {
                                ready
                            } else {
                                // 地面与障碍永远先补齐；同帧发生同步缺页时优先让出装饰构造额度。
                                if let Some(left) = &mut self.remaining {
                                    *left = left.saturating_sub(1);
                                }
                                Page::generate(w, k)
                            }
                        }
                    };
                    window.insert(k, page);
                }
            }
            self.tiles = window;
            self.center = Some(center);
        }
        if w.view != View::Flat && (moved || self.changed || self.waiting) {
            let tier = self.tier();
            let mut rebuild = moved || self.changed;
            self.changed = false;
            self.waiting = false;
            if rebuild {
                for (&(x, z), page) in &mut self.tiles {
                    if !tier.decorated((x - center.0, z - center.1))
                        && let Some(layer) = page.near.take()
                        && adjacent
                        && tier == super::budget::Tier::Full
                    {
                        revisit.details.insert((x, z), layer);
                    }
                }
            }
            // 优先脚下，然后边邻，最后对角。预取已经完成的层只转移所有权，不占同步构造数。
            for d in [
                (0, 0),
                (1, 0),
                (0, 1),
                (-1, 0),
                (0, -1),
                (1, 1),
                (-1, 1),
                (-1, -1),
                (1, -1),
            ] {
                if !tier.decorated(d) {
                    continue;
                }
                let k = (center.0 + d.0, center.1 + d.1);
                let Some(page) = self.tiles.get_mut(&k) else {
                    continue;
                };
                if page.near.is_some() {
                    continue;
                }
                if let Some(ready) = self.stream.as_mut().and_then(|s| s.take_near(k)) {
                    page.near = Some(ready);
                    continue;
                }
                if let Some(left) = &mut self.remaining {
                    if *left == 0 {
                        self.waiting = true;
                        continue;
                    }
                    *left -= 1;
                }
                page.near = Some(super::detail::near(w, k, &page.grid));
            }
            // 分帧准备细节期间，基础地块一直完整显示。收齐后仅切一次 GPU 几何键。
            rebuild |= !self.waiting;
            if rebuild {
                self.rebuild(game);
            }
        } else if w.view == View::Flat {
            self.changed = false;
        }
        if !self.suspended
            && let Some(loader) = &mut self.stream
        {
            if moved {
                loader.revisit = revisit;
            }
            loader.request(w, game.state.pos, &game.route, &self.tiles, retired);
        }
    }
    fn rebuild(&mut self, game: &Sim) {
        self.scene = Scene::default();
        self.peer_start = None;
        self.scene.presentation.exploration = true;
        let mut jewel = Mesh::cone(6);
        jewel.append(&Mesh::cone(6), &Mat4::scaling([1., -1., 1.]));
        // 所有收集物共享一个网格，发光槽与位置仍按各自的目标序号提交。
        let gem = object(jewel, [1., 0.74, 0.12]);
        // 首槽固定为角色；装备与收集物独立设色，收集后几何缓存不失效。
        self.scene.objects.push(walker_body());
        self.scene
            .objects
            .push(object(Mesh::box_mesh([0.45, 0.40, 0.44]), [1., 0.86, 0.54]));
        self.scene.objects.push(object(
            Mesh::box_mesh([0.4, 0.17, 0.14]),
            [0.07, 0.14, 0.22],
        ));
        self.scene.objects.push(object(
            Mesh::box_mesh([0.36, 0.50, 0.24]),
            [0.09, 0.26, 0.39],
        ));
        // 头盔、护目镜和背包跟随角色根节点，避免旋转时与头部脱开。
        self.scene.objects.push(object(
            Mesh::box_mesh([0.50, 0.13, 0.49]),
            [0.95, 0.33, 0.12],
        ));
        self.scene
            .objects
            .push(object(Mesh::box_mesh([0.39, 0.07, 0.25]), [1., 0.72, 0.23]));
        self.scene.objects.push(object(
            Mesh::box_mesh([0.33, 0.26, 0.08]),
            [0.21, 0.50, 0.56],
        ));
        for items in self.tiles.values() {
            self.scene.objects.extend(items.objects.iter().cloned());
            if let Some(near) = &items.near {
                self.scene.objects.extend(near.iter().cloned());
            }
        }
        // 地表细节升级时只共享远景网格，近景命中仍仅查活动窗口。
        let tier = self.tier();
        let center = sim::chunk(game.state.pos);
        self.scene
            .objects
            .extend(self.horizon.parts(&game.spec, center, tier).iter().cloned());
        self.goals.clear();
        for (i, &c) in game.goals.iter().enumerate() {
            if !self.tiles.contains_key(&sim::chunk(sim::point(c))) {
                continue;
            }
            let slot = self.scene.objects.len();
            let height = self.ground(&game.spec, c).h;
            self.goals.push((i, slot, height));
            self.scene.objects.push(gem.clone());
            self.scene.presentation.materials.insert(slot, 4.);
        }
        self.key = uuid::Uuid::new_v4().as_u128() as u64;
    }
    pub fn visible_goals<'a>(&'a self, g: &'a Sim) -> impl Iterator<Item = (Cell, V)> + 'a {
        self.goals.iter().filter_map(move |&(i, slot, _)| {
            let c = *g.goals.get(i)?;
            let p = self.scene.objects.get(slot)?.world.transform_point([0.; 3]);
            if g.state.collected.contains(&i)
                || (g.spec.view == View::Third && sim::distance(g.state.pos, sim::point(c)) > 30.)
            {
                return None;
            }
            Some((c, p))
        })
    }
    fn pose_body(items: &mut [DrawObject], base: Mat4, steps: u64, moving: bool) {
        if let Shape::Skinned { skin } = &mut items[0].shape
            && let Ok(matrices) = crate::asset3d::skin::walker_palette(
                steps as f32 * 0.04,
                if moving { 1. } else { 0. },
            )
        {
            skin.update(|j| Mat4(matrices[j]));
        }
        items[0].world = base;
        for (i, off) in [[0., 1.55, 0.], [0., 1.54, 0.18], [0., 1.09, -0.19]]
            .into_iter()
            .enumerate()
        {
            items[1 + i].world = base * Mat4::translation(off);
        }
        for (i, off) in [[0., 1.74, 0.], [0., 1.17, -0.20], [0., 0.99, -0.31]]
            .into_iter()
            .enumerate()
        {
            items[4 + i].world = base * Mat4::translation(off);
        }
    }
    pub(super) fn pose_peers(&mut self, g: &Sim, peers: &[super::team::Member]) {
        if g.spec.view == View::Flat {
            return;
        }
        let tiles = &self.tiles;
        let visible = peers.iter().filter(|p| {
            tiles.contains_key(&sim::chunk(p.pos)) && sim::distance(g.state.pos, p.pos) <= 31.
        });
        let count = visible.clone().count();
        let objects = &mut self.scene.objects;
        let first = *self.peer_start.get_or_insert(objects.len());
        // 跨区队友保留完整同步状态和方位标识，离开活动圈即释放蒙皮段，不靠移到地下隐藏。
        if objects.len() != first + count * 7 {
            objects.truncate(first);
            for _ in 0..count {
                objects.extend_from_within(..7);
            }
            self.key = uuid::Uuid::new_v4().as_u128() as u64;
        }
        for (body, p) in objects[first..].chunks_exact_mut(7).zip(visible) {
            let [x, z] = p.pos;
            let h = y(&g.spec, x, z);
            let base = trs([x, h, z], p.heading, [1.; 3]);
            let color = if p.online {
                [0.1, 0.76, 0.66]
            } else {
                [0.44, 0.51, 0.55]
            };
            body[0].color = color;
            body[4].color = color;
            Self::pose_body(body, base, g.state.tick, p.online && p.moving);
        }
    }
    pub fn pose(&mut self, g: &Sim) {
        self.prepare(g);
        self.pose_prepared(g);
    }
    // 联机帧已按本地权威位置准备好窗口，提交表现姿态时不能再用插值位置调度一次地块。
    pub(super) fn pose_prepared(&mut self, g: &Sim) {
        if g.spec.view == View::Flat {
            return;
        }
        let [x, z] = g.state.pos;
        let base = trs([x, y(&g.spec, x, z), z], g.state.heading, [1.; 3]);
        let items = &mut self.scene.objects;
        Self::pose_body(&mut items[..7], base, g.steps, g.moving);
        self.scene.presentation.lights.clear();
        for &(i, slot, height) in &self.goals {
            let [a, b] = sim::point(g.goals[i]);
            let t = (g.state.tick % 360) as f32 * std::f32::consts::TAU / 180. + i as f32;
            let active = !g.state.collected.contains(&i);
            let pos = [
                a,
                if active {
                    height + 1.03 + 0.16 * (2. * t).sin()
                } else {
                    -100.
                },
                b,
            ];
            items[slot].world = trs(pos, t, [0.38, 0.64, 0.38]);
            if active {
                // 只把最近的四盏目标灯交给点光通道，同距离保持目标序号稳定。
                let lights = &mut self.scene.presentation.lights;
                let d2 = (a - x) * (a - x) + (b - z) * (b - z);
                let place = lights
                    .iter()
                    .position(|(p, _, _, _)| (p[0] - x) * (p[0] - x) + (p[2] - z) * (p[2] - z) > d2)
                    .unwrap_or(lights.len());
                if place < 4 {
                    if lights.len() == 4 {
                        lights.pop();
                    }
                    lights.insert(place, (pos, [1., 0.66, 0.09], 2.5, slot));
                }
            }
        }
        if matches!(g.spec.view, View::Iso | View::Third)
            && self.scene.presentation.lights.len() < 4
        {
            // 跟随已提交角色足点，排在原有目标灯之后；无真实发光网格，不借用角色或目标槽位。
            // 渲染器只绘制 MAX_SLOTS 内的对象，因此此值不会误标自发光归属。
            let no_emitter = super::super::draw::MAX_SLOTS as usize;
            self.scene.presentation.lights.push((
                [x, y(&g.spec, x, z) + 1.8, z],
                [1., 0.91, 0.78],
                2.,
                no_emitter,
            ));
        }
    }
}
// 同一 Y 轴约定下，屏幕右和屏幕下分别是两条正交的地面轴。
pub fn orient(yaw: f32, [x, z]: Point) -> Point {
    let (s, c) = yaw.sin_cos();
    [c * x + s * z, -s * x + c * z]
}
pub fn camera(sim: &Sim, yaw: f32, aspect: f32) -> Option<(V, Mat4)> {
    let [x, z] = sim.state.pos;
    let h = y(&sim.spec, x, z);
    let iso = sim.spec.view == View::Iso;
    let [dx, dz] = orient(yaw, [0., if iso { 24. } else { 5.3 }]);
    let eye = [x + dx, h + if iso { 18. } else { 3.45 }, z + dz];
    let view = Mat4::look_at(eye, [x, h + 0.84, z], [0., 1., 0.])?;
    let p = if iso {
        Mat4::orthographic(14. * aspect, 14., 0.1, 90.)?
    } else {
        Mat4::perspective(0.92, aspect, 0.09, 70.)?
    };
    Some((eye, p * view))
}
#[cfg(test)]
#[path = "budget_tests.rs"]
mod budget_tests;
#[cfg(test)]
#[path = "residency_tests.rs"]
mod residency_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolated_pose_does_not_reschedule_tiles_or_reset_a_long_running_counter() {
        let mut game = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        let mut land = Landscape::streaming(&game.spec, std::path::Path::new(""));
        game.state.pos = [15.95, 7.];
        land.prepare(&game);
        let before = Arc::clone(&land.tiles[&(-2, 0)].grid);
        let key = land.key;
        // 联机插值跨过边界，真实近场仍属于上一次 prepare 的权威位置。
        game.state.pos = [16.05, 7.];
        land.pose_prepared(&game);
        assert_eq!(land.key, key);
        assert_eq!(land.center, Some((0, 0)));
        assert!(Arc::ptr_eq(&before, &land.tiles[&(-2, 0)].grid));
        assert_eq!(land.loaded, 25);
        assert_eq!(land.scene.objects[0].world.transform_point([0.; 3])[0], 16.05);

        land.loaded = usize::MAX - 1;
        land.pose(&game);
        assert_eq!(land.loaded, usize::MAX);
        assert_eq!(land.center, Some((1, 0)));
        assert_eq!(land.tiles.len(), 25);
        assert!(!land.tiles.contains_key(&(-2, 0)));
        land.stream.as_ref().unwrap().assert_resident_limits();
    }

    #[test]
    fn cross_and_return_does_not_rebuild_the_world() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        let mut s = Landscape::default();
        s.pose(&g);
        assert_eq!(s.tiles.len(), 25);
        assert!(
            s.scene
                .objects
                .iter()
                .all(|o| o.shape.mesh().unwrap().is_valid())
        );
        let key = s.key;
        s.pose(&g);
        assert_eq!(s.key, key);
        g.state.pos = [17., 1.];
        s.pose(&g);
        assert_eq!(s.loaded, 30);
        assert_eq!(s.tiles.len(), 25);
        g.state.pos = [0., 0.];
        s.pose(&g);
        assert_eq!(s.loaded, 35);
        assert!(s.tiles.contains_key(&(0, 0)));
    }

    #[test]
    fn all_views_drop_far_chunks_and_restore_exact_footprints_and_pickups() {
        for view in [View::Flat, View::Iso, View::Third] {
            let mut spec = super::super::data::fixture();
            spec.view = view;
            spec.radius = 512;
            let mut game = Sim::new(spec, Default::default()).unwrap();
            let mut land = Landscape::default();
            land.prepare(&game);
            assert_eq!(land.tiles.len(), 25);
            let first = land.tiles.get(&(0, 0)).unwrap();
            let old = Arc::downgrade(&first.grid);
            let mesh = first.objects.first().map(|item| {
                let Shape::Shared { mesh, .. } = &item.shape else {
                    panic!()
                };
                Arc::downgrade(mesh)
            });
            let before = land.ground(&game.spec, (-2, 3));
            game.state.collected.insert(0);
            game.state.pos = [-495., 495.];
            land.prepare(&game);
            assert!(old.upgrade().is_none());
            assert!(mesh.is_none_or(|m| m.upgrade().is_none()));
            assert!(!land.tiles.contains_key(&(0, 0)));
            assert!(land.tiles.len() <= 25);
            game.state.pos = [0., 0.];
            land.pose(&game);
            assert_eq!(land.ground(&game.spec, (-2, 3)), before);
            assert!(game.state.collected.contains(&0));
            assert!(!land.visible_goals(&game).any(|(c, _)| c == game.goals[0]));
            for x in -17..=17 {
                for z in -17..=17 {
                    let cell = (x, z);
                    let g = land.ground(&game.spec, cell);
                    assert_eq!(g.shape, super::super::footprint::at(&game.spec, cell));
                    assert_eq!(g.shape.is_some(), game.blocked(sim::point(cell)));
                    assert_eq!(g.h, terrain::height(game.spec.seed, x as f32, z as f32));
                }
            }
            let prior = land.ground(&game.spec, (5, 5));
            game.spec.seed += 1;
            land.prepare(&game);
            assert_ne!(land.ground(&game.spec, (5, 5)), prior);
        }
    }
    #[test]
    fn ground_pick_uses_only_current_mesh_on_either_side_of_a_seam() {
        for view in [View::Third, View::Iso] {
            let mut spec = super::super::data::fixture();
            spec.radius = 512;
            spec.view = view;
            let mut g = Sim::new(spec, Default::default()).unwrap();
            let mut land = Landscape::default();
            let down = |x, z| Ray::between([x, 12., z], [x, -1., z]).unwrap();
            assert_eq!(land.hit_ground(&down(0., 0.)), None);
            land.prepare(&g);
            for [x, z] in [[-16., 0.], [-15.875, 0.125], [-15.125, 0.75], [48., 1.]] {
                assert_eq!(land.hit_ground(&down(x, z)), Some([x, z]));
            }
            assert_eq!(land.hit_ground(&down(48.125, 1.)), None);
            assert_eq!(
                land.hit_ground(&Ray::between([0., 10., 0.], [1., 11., 0.]).unwrap()),
                None
            );
            g.state.pos = [64., 1.];
            land.prepare(&g);
            assert_eq!(land.hit_ground(&down(48.125, 1.)), Some([48.125, 1.]));
            assert_eq!(land.hit_ground(&down(0., 0.)), None);
        }
    }

    #[test]
    fn maximum_route_keeps_active_contacts_and_reopens_on_all_views() {
        let mut expected = None;
        for view in [View::Flat, View::Iso, View::Third] {
            let mut spec = super::super::data::fixture();
            spec.view = view;
            spec.radius = 512;
            let mut game = Sim::new(
                spec,
                sim::State {
                    pos: [-511., -511.],
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(game.plan((511, 511)));
            let mut land = Landscape::streaming(&game.spec, &std::env::temp_dir());
            land.prepare(&game);
            let mut crossed = 0;
            for _ in 0..24000 {
                game.step([0.; 2]);
                let center = sim::chunk(game.state.pos);
                if land.center != Some(center) {
                    // 下一个固定步的脚印区域已在旧活动圈内。
                    assert!(land.tiles.contains_key(&center));
                    land.prepare(&game);
                    crossed += 1;
                    assert!(land.tiles.len() <= 25);
                    land.stream.as_ref().unwrap().assert_resident_limits();
                    // 真实跨区场景包含地形、近景草木、远景、角色和目标，不能依靠渲染器截断。
                    assert!(
                        land.scene.objects.len() <= super::super::super::draw::MAX_SLOTS as usize
                    );
                    assert!(!game.blocked(game.state.pos));
                    let c = sim::cell(game.state.pos);
                    assert_eq!(
                        land.ground(&game.spec, c).shape,
                        super::super::footprint::at(&game.spec, c)
                    );
                    if crossed == 20 {
                        land.set_suspended(true);
                        land.prepare(&game);
                        land.set_suspended(false);
                        land.prepare(&game);
                    }
                }
                if game.route.is_empty() {
                    break;
                }
            }
            assert!(crossed >= 63);
            assert_eq!(game.state.pos, [511., 511.]);
            assert_eq!(expected.get_or_insert(game.state.clone()), &game.state);
            // 用真实双槽存档入口重开，缓存文件和路点都不应成为读取旧状态的前提。
            use super::super::progress::Slot;
            let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir(&root).unwrap();
            let (mut slot, _) = Slot::open(&root, "crossing", game.spec.clone()).unwrap();
            slot.save(&game).unwrap();
            let (_, reopened) = Slot::open(&root, "crossing", game.spec.clone()).unwrap();
            assert_eq!(reopened.state, game.state);
            assert!(reopened.route.is_empty());
            for entry in std::fs::read_dir(&root).unwrap() {
                std::fs::remove_file(entry.unwrap().path()).unwrap();
            }
            std::fs::remove_dir(root).unwrap();
            let mut clean = Landscape::default();
            clean.prepare(&reopened);
            assert_eq!(
                clean.ground(&game.spec, (512, 512)),
                land.ground(&game.spec, (512, 512))
            );
            assert!(clean.tiles.contains_key(&(32, 32)));
            assert!(!clean.tiles.contains_key(&(33, 32)));
        }
    }

    #[test]
    fn only_near_ring_has_grass_and_base_mesh_survives_tier_changes() {
        for view in [View::Flat, View::Iso, View::Third] {
            let mut spec = super::super::data::fixture();
            spec.view = view;
            let mut g = Sim::new(spec, Default::default()).unwrap();
            let mut map = Landscape::default();
            map.prepare(&g);
            let k = (2, 0);
            let page = &map.tiles[&k];
            assert!(page.near.is_none());
            let old = Arc::clone(&page.grid);
            let base = page.objects.first().map(|o| match &o.shape {
                Shape::Shared { mesh, .. } => Arc::clone(mesh),
                _ => panic!(),
            });
            g.state.pos = [17., 1.];
            map.prepare(&g);
            assert!(Arc::ptr_eq(&old, &map.tiles[&k].grid));
            let count = map.tiles.values().filter(|p| p.near.is_some()).count();
            if view == View::Flat {
                assert_eq!(count, 0);
                assert!(base.is_none());
                continue;
            }
            assert_eq!(count, 9);
            let Shape::Shared { mesh, .. } = &map.tiles[&k].objects[0].shape else {
                panic!()
            };
            assert!(Arc::ptr_eq(&base.unwrap(), mesh));
            assert!(
                map.tiles[&k].near.as_ref().unwrap().iter().all(|o| o
                    .shape
                    .mesh()
                    .unwrap()
                    .is_valid())
            );
            g.state.pos = [0., 0.];
            map.prepare(&g);
            assert!(map.tiles[&k].near.is_none());
            assert!(Arc::ptr_eq(&old, &map.tiles[&k].grid));
        }
    }

    #[test]
    fn terrain_keeps_every_triangle_and_reuses_vertices() {
        let w = super::super::data::fixture();
        let page = Page::generate(&w, (-1, 0));
        let ground = page
            .objects
            .iter()
            .filter(|o| o.kind == "soil")
            .map(|o| o.shape.mesh().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            ground.iter().map(|m| m.indices.len()).sum::<usize>(),
            16 * 16 * 6
        );
        assert!(ground.iter().map(|m| m.positions.len()).sum::<usize>() < 16 * 16 * 4);
        for p in [[-15.7, 1.1], [-12.2, 2.7], [-0.02, 8.55], [0.2, 5.4]] {
            assert_eq!(page.grid.height(&w, p[0], p[1]), y(&w, p[0], p[1]));
        }
    }

    #[test]
    fn walk_uses_one_binding_and_matches_full_cpu_deformation() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        let mut s = Landscape::default();
        s.pose(&g);
        let Shape::Skinned { skin } = &s.scene.objects[0].shape else {
            panic!()
        };
        let bind = skin.bind.clone();
        for step in 0..=50 {
            g.steps = step;
            g.moving = step != 0;
            s.pose(&g);
            let Shape::Skinned { skin } = &s.scene.objects[0].shape else {
                panic!()
            };
            assert!(Arc::ptr_eq(&bind, &skin.bind));
            let mesh = skin.mesh();
            let (p, n, i) =
                crate::asset3d::skin::walker(step as f32 * 0.04, if g.moving { 1. } else { 0. });
            assert_eq!(mesh.indices, i);
            for (a, b) in mesh
                .positions
                .iter()
                .chain(&mesh.normals)
                .zip(p.iter().chain(&n))
            {
                assert!((0..3).all(|d| (a[d] - b[d]).abs() < 0.00001));
            }
        }
    }
    #[test]
    fn adjacent_meshes_share_terrain_edges() {
        let spec = super::super::data::fixture();
        let a = tile(&spec, (-1, 0));
        let b = tile(&spec, (0, 0));
        for z in 0..=16 {
            let p = [0., terrain::height(spec.seed, 0., z as f32), z as f32];
            for t in [&a, &b] {
                assert!(
                    t.iter()
                        .any(|o| o.shape.mesh().unwrap().positions.contains(&p))
                )
            }
        }
    }

    #[test]
    fn dense_pickups_share_one_mesh_and_light_nearest_instead_of_oldest() {
        let mut g = Sim::new(super::super::data::fixture(), Default::default()).unwrap();
        g.goals = vec![(9, 1), (7, 1), (5, 1), (3, 1), (1, 1)];
        let mut land = Landscape::default();
        land.pose(&g);
        let lights = &land.scene.presentation.lights;
        assert_eq!(
            lights.iter().map(|p| p.0[0]).collect::<Vec<_>>(),
            [1., 3., 5., 7.]
        );
        let mesh = |slot: usize| match &land.scene.objects[slot].shape {
            Shape::Shared { mesh, .. } => Arc::as_ptr(mesh),
            _ => panic!(),
        };
        assert!(
            land.goals
                .iter()
                .all(|&(_, slot, _)| mesh(slot) == mesh(land.goals[0].1))
        );
    }

    #[test]
    fn following_light_uses_free_slot_and_tracks_committed_foot() {
        for view in [View::Iso, View::Third] {
            let mut spec = super::super::data::fixture();
            spec.view = view;
            let mut game = Sim::new(spec, Default::default()).unwrap();
            game.goals = vec![(1, 1), (3, 1), (5, 1), (7, 1), (9, 1)];
            let mut land = Landscape::default();
            land.pose(&game);
            assert_eq!(land.scene.presentation.lights.len(), 4);
            assert!(
                land.scene
                    .presentation
                    .lights
                    .iter()
                    .all(|light| light.3 < super::super::super::draw::MAX_SLOTS as usize)
            );
            game.state.collected.extend([0, 1]);
            land.pose(&game);
            let lights = &land.scene.presentation.lights;
            assert_eq!(lights.len(), 4);
            let follow = *lights.last().unwrap();
            assert_eq!(follow.3, super::super::super::draw::MAX_SLOTS as usize);
            assert_eq!(
                follow.0,
                [
                    game.state.pos[0],
                    y(&game.spec, game.state.pos[0], game.state.pos[1]) + 1.8,
                    game.state.pos[1]
                ]
            );
            assert!(
                lights[..3]
                    .iter()
                    .all(|light| light.3 < super::super::super::draw::MAX_SLOTS as usize)
            );
            let original_goals = lights[..3].to_vec();
            game.state.pos = [1., 0.];
            land.pose(&game);
            assert_eq!(
                &land.scene.presentation.lights[..3],
                original_goals.as_slice()
            );
            assert_eq!(land.scene.presentation.lights[3].0[0], 1.);
            assert_eq!(land.scene.presentation.lights.len(), 4);
        }
    }
}
