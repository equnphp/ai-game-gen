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
    stream::{self, Grid, Page, Stream},
    terrain,
};
use std::{collections::BTreeMap, sync::Arc};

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
fn trs(position: V, angle: f32, scale: V) -> Mat4 {
    Mat4::from_trs(position, Quat::from_axis_angle([0., 1., 0.], angle), scale)
}
fn object(mesh: Mesh, color: V) -> DrawObject {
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

// 3D 和等距地表使用已加载的边界顶点、法线与碰撞轮廓，不逐三角重复求噪声。
pub(super) fn batches(w: &Spec, (cx, cz): Cell, grid: &Grid) -> Vec<DrawObject> {
    let mut parts: [Mesh; 11] = std::array::from_fn(|_| Mesh::default());
    let r = w.bound();
    let trunk = Mesh::box_mesh([1.; 3]);
    let crown = Mesh::cone(7);
    for x in cx * SIDE..(cx + 1) * SIDE {
        for z in cz * SIDE..(cz + 1) * SIDE {
            if !sim::valid(w, (x, z)) {
                continue;
            }
            let (a, b) = (x as f32, z as f32);
            let sample = grid.at((x, z));
            let h = sample.h;
            let [n, t, q] = terrain::scatter(w.seed, x, z, 1);
            if x < r && z < r {
                let band = if h < 2.3 {
                    0
                } else if h > 4.3 {
                    2
                } else if n < 0.12 {
                    1
                } else {
                    3
                };
                let ground = &mut parts[band];
                let base = ground.positions.len() as u32;
                for (i, j) in [(a, b), (a + 1., b), (a, b + 1.), (a + 1., b + 1.)] {
                    let vertex = grid.at((i as i32, j as i32));
                    ground.positions.push([i, vertex.h, j]);
                    ground.normals.push(vertex.normal);
                }
                ground
                    .indices
                    .extend([base, base + 2, base + 1, base + 1, base + 2, base + 3]);
                // 花草用低面数的簇。高度、角度和色带由坐标决定，重入地块不会抖动。
                if q < 0.17 {
                    for j in 0..3 {
                        let dx = (j as f32 - 1.) * 0.09;
                        let bush = if q < 0.038 && j == 1 { 8 } else { 10 };
                        parts[bush].append(
                            &crown,
                            &trs(
                                [a + dx, h - 0.04, b + dx * t],
                                n * 3.,
                                [
                                    0.055,
                                    0.12 + t * 0.14 + if j == 1 { 0.09 } else { 0. },
                                    0.055,
                                ],
                            ),
                        );
                    }
                }
            }
            if x.abs() == r || z.abs() == r {
                // 外墙只在本格对应的边生成，内表面与世界边界齐平；角点覆盖两边。
                if x.abs() == r {
                    parts[4].append(
                        &trunk,
                        &trs([a + a.signum() * 0.15, h, b], 0., [0.30, 0.32, 1.]),
                    );
                }
                if z.abs() == r {
                    parts[4].append(
                        &trunk,
                        &trs([a, h, b + b.signum() * 0.15], 0., [1., 0.32, 0.30]),
                    );
                }
            } else if let Some(shape) = sample.shape {
                // 把底部投影收进对应地块，沿实际三角地面采样，避免跨斜坡悬空。
                let shadow = &mut parts[9];
                let offset = shadow.positions.len() as u32;
                let span = if shape.rock { 0.65 } else { 0.87 };
                for i in 0..=12 {
                    let (u, v) = (i as f32 * std::f32::consts::TAU / 12.).sin_cos();
                    let radius = if i == 0 { 0. } else { span };
                    let x = a - 0.17 + radius * u;
                    let z = b - 0.20 + radius * v * 0.82;
                    shadow.positions.push([x, y(w, x, z) + 0.014, z]);
                    shadow.normals.push([0., 1., 0.]);
                    if i != 0 {
                        shadow
                            .indices
                            .extend([offset, offset + i, offset + i % 12 + 1]);
                    }
                }
                let size = [2. * shape.half[0], shape.height, 2. * shape.half[1]];
                parts[if shape.rock { 4 } else { 5 }]
                    .append(&trunk, &trs([a, h + shape.lift, b], shape.yaw, size));
                if !shape.rock {
                    let s = 0.86 + t * 0.44;
                    parts[6].append(&crown, &trs([a, h + 0.54, b], q, [0.87, s * 1.48, 0.87]));
                    parts[7].append(&crown, &trs([a, h + 1.04, b], n, [0.67, s * 1.34, 0.67]));
                    parts[10].append(
                        &crown,
                        &trs([a, h + 1.61, b], n + q, [0.43, s * 1.17, 0.43]),
                    );
                }
            }
        }
    }
    let palette = [
        [0.75, 0.71, 0.45],
        [0.46, 0.73, 0.42],
        [0.36, 0.64, 0.4],
        [0.55, 0.76, 0.4],
        [0.39, 0.48, 0.55],
        [0.38, 0.22, 0.15],
        [0.09, 0.40, 0.32],
        [0.15, 0.58, 0.39],
        [1.0, 0.82, 0.38],
        [0.30, 0.52, 0.32],
        [0.34, 0.70, 0.43],
    ];
    parts
        .into_iter()
        .zip(palette)
        .enumerate()
        .filter(|(_, (m, _))| !m.indices.is_empty())
        .map(|(i, (m, c))| {
            let mut o = object(m, c);
            o.kind = match i {
                4..=7 | 10 => "foliage",
                8 => "land",
                _ => "soil",
            }
            .into();
            o
        })
        .collect()
}
#[derive(Default)]
pub struct Landscape {
    tiles: BTreeMap<Cell, Page>,
    source: Option<Spec>,
    stream: Option<Stream>,
    suspended: bool,
    pub scene: Scene,
    pub key: u64,
    center: Option<Cell>,
    goals: Vec<(usize, usize)>,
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

    pub fn set_suspended(&mut self, value: bool) {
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
                ..Default::default()
            };
        }
        let center = sim::chunk(game.state.pos);
        if !self.suspended
            && let Some(loader) = &mut self.stream
        {
            loader.poll();
        }
        let mut retired = Vec::new();
        if self.center != Some(center) {
            let (a, b) = center;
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
                            self.loaded += 1;
                            self.stream
                                .as_mut()
                                .and_then(|s| s.take(k))
                                .unwrap_or_else(|| Page::generate(w, k))
                        }
                    };
                    window.insert(k, page);
                }
            }
            if self.stream.is_some() {
                // 只转交基础网格给后台，淘汰的实例及绘制网格不进入文件。
                retired.extend(self.tiles.iter().map(|(&k, p)| (k, Arc::clone(&p.grid))));
            }
            self.tiles = window;
            self.center = Some(center);
            if w.view != View::Flat {
                self.rebuild(game);
            }
        }
        if !self.suspended
            && let Some(loader) = &mut self.stream
        {
            loader.request(w, game.state.pos, &game.route, retired);
        }
    }
    fn rebuild(&mut self, game: &Sim) {
        self.scene = Scene::default();
        self.peer_start=None;
        self.scene.presentation.exploration = true;
        let mut gem = Mesh::cone(6);
        gem.append(&Mesh::cone(6), &Mat4::scaling([1., -1., 1.]));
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
            self.scene.objects.extend(items.objects.iter().cloned())
        }
        self.goals.clear();
        for (i, &c) in game.goals.iter().enumerate() {
            if !self.tiles.contains_key(&sim::chunk(sim::point(c))) {
                continue;
            }
            let slot = self.scene.objects.len();
            self.goals.push((i, slot));
            self.scene
                .objects
                .push(object(gem.clone(), [1., 0.74, 0.12]));
            self.scene.presentation.materials.insert(slot, 4.);
        }
        self.key = uuid::Uuid::new_v4().as_u128() as u64;
    }
    pub fn visible_goals<'a>(&'a self, g: &'a Sim) -> impl Iterator<Item = (Cell, V)> + 'a {
        self.goals.iter().filter_map(move |&(i, slot)| {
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
    fn pose_body(items:&mut [DrawObject],base:Mat4,steps:u64,moving:bool){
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
    pub(super) fn pose_peers(&mut self,g:&Sim,peers:&[super::team::Member]){
        if g.spec.view==View::Flat {return;}
        let objects=&mut self.scene.objects;
        let first=*self.peer_start.get_or_insert(objects.len());
        // 队友槽只在换区或人数变化时生成，共享绑定与静态装备。每人持有独立姿态。
        if objects.len()!=first+peers.len()*7 {
            objects.truncate(first);
            for _ in peers {objects.extend_from_within(..7);}
            self.key=uuid::Uuid::new_v4().as_u128() as u64;
        }
        for (body,p) in objects[first..].chunks_exact_mut(7).zip(peers){
            let [x,z]=p.pos;
            let visible=self.tiles.contains_key(&sim::chunk(p.pos)) && sim::distance(g.state.pos,p.pos)<=31.;
            let h=if visible{y(&g.spec,x,z)}else{-100.};
            let base=trs([x,h,z],p.heading,[1.;3]);
            let color=if p.online{[0.1,0.76,0.66]}else{[0.44,0.51,0.55]};
            body[0].color=color;
            body[4].color=color;
            Self::pose_body(body,base,g.state.tick,p.online&&p.moving);
        }
    }
    pub fn pose(&mut self, g: &Sim) {
        self.prepare(g);
        if g.spec.view == View::Flat {
            return;
        }
        let [x, z] = g.state.pos;
        let base = trs([x, y(&g.spec, x, z), z], g.state.heading, [1.; 3]);
        let items = &mut self.scene.objects;
        Self::pose_body(&mut items[..7],base,g.steps,g.moving);
        self.scene.presentation.lights.clear();
        for &(i, slot) in &self.goals {
            let [a, b] = sim::point(g.goals[i]);
            let t = (g.state.tick % 360) as f32 * std::f32::consts::TAU / 180. + i as f32;
            let active = !g.state.collected.contains(&i);
            let pos = [
                a,
                if active {
                    y(&g.spec, a, b) + 1.03 + 0.16 * (2. * t).sin()
                } else {
                    -100.
                },
                b,
            ];
            items[slot].world = trs(pos, t, [0.38, 0.64, 0.38]);
            if active && self.scene.presentation.lights.len() < 4 {
                self.scene
                    .presentation
                    .lights
                    .push((pos, [1., 0.66, 0.09], 2.5, slot))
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
mod tests {
    use super::*;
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
