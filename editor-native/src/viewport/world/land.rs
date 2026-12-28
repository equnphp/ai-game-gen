//! 以 16 米地块为几何缓存单元，跨区时只生成进入可见圈的地块。
use super::super::{
    math::{Mat4, Quat},
    mesh::Mesh,
    scene::{DrawObject, Scene, Shape},
    skinning::{Influence, SkinInstance},
};
use super::{
    data::{Spec, View},
    sim::{self, Cell, Point, SIDE, Sim},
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
fn tile(w: &Spec, (cx, cz): Cell) -> Vec<DrawObject> {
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
            let h = terrain::height(w.seed, a, b);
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
                    ground.positions.push([i, terrain::height(w.seed, i, j), j]);
                    ground.normals.push(terrain::normal(w.seed, i, j));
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
            } else if let Some(shape) = super::footprint::at(w, (x, z)) {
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
    tiles: BTreeMap<Cell, Vec<DrawObject>>,
    pub scene: Scene,
    pub key: u64,
    center: Option<Cell>,
    goals: Vec<(usize, usize)>,
    pub loaded: usize,
}
impl Landscape {
    fn load(&mut self, game: &Sim, center: Cell) {
        let (a, b) = center;
        let w = &game.spec;
        self.tiles
            .retain(|&(x, z), _| (x - a).abs() <= 2 && (z - b).abs() <= 2);
        for x in a - 2..=a + 2 {
            for z in b - 2..=b + 2 {
                if x * SIDE > w.bound()
                    || z * SIDE > w.bound()
                    || (x + 1) * SIDE <= -w.bound()
                    || (z + 1) * SIDE <= -w.bound()
                {
                    continue;
                }
                self.tiles.entry((x, z)).or_insert_with(|| {
                    self.loaded += 1;
                    tile(w, (x, z))
                });
            }
        }
        self.scene = Scene::default();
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
            self.scene.objects.extend(items.iter().cloned())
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
        self.center = Some(center);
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
    pub fn pose(&mut self, g: &Sim) {
        let center = sim::chunk(g.state.pos);
        if self.center != Some(center) {
            self.load(g, center)
        }
        let [x, z] = g.state.pos;
        let base = trs([x, y(&g.spec, x, z), z], g.state.heading, [1.; 3]);
        let items = &mut self.scene.objects;
        if let Shape::Skinned { skin } = &mut items[0].shape
            && let Ok(matrices) = crate::asset3d::skin::walker_palette(
                g.steps as f32 * 0.04,
                if g.moving { 1. } else { 0. },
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
