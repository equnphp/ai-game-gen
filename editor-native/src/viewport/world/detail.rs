//! 分块远近景。所有档共享精确地表、外墙、树干和岩石，只有装饰层随近景窗口升降。
use super::super::{math::normalize, mesh::Mesh, scene::DrawObject};
use super::{
    data::Spec,
    land::{object, trs},
    sim::{self, Cell, SIDE},
    stream::Grid,
    terrain,
};

const STRIDE: usize = SIDE as usize + 1;

fn batches<const N: usize>(parts: [Mesh; N], palette: [([f32; 3], &str); N]) -> Vec<DrawObject> {
    parts
        .into_iter()
        .zip(palette)
        .filter(|(mesh, _)| !mesh.indices.is_empty())
        .map(|(mesh, (color, kind))| {
            let mut item = object(mesh, color);
            item.kind = kind.into();
            item
        })
        .collect()
}

// 在同一材质内共用规则格顶点。相邻材质和地块各自保留边界，位置、法线与对角线不变。
struct Surface {
    origin: Cell,
    vertices: [[u16; STRIDE * STRIDE]; 4],
}
impl Surface {
    fn patch(&mut self, grid: &Grid, part: &mut Mesh, band: usize, (x, z): Cell) {
        let mut index = |i: i32, j: i32| {
            let offset = (j - self.origin.1) as usize * STRIDE + (i - self.origin.0) as usize;
            let cached = &mut self.vertices[band][offset];
            if *cached == u16::MAX {
                let sample = grid.at((i, j));
                *cached = part.positions.len() as u16;
                part.positions.push([i as f32, sample.h, j as f32]);
                part.normals.push(sample.normal);
            }
            u32::from(*cached)
        };
        let (a, b, c, d) = (
            index(x, z),
            index(x + 1, z),
            index(x, z + 1),
            index(x + 1, z + 1),
        );
        part.indices.extend([a, c, b, b, c, d]);
    }
}

// 树冠的底缘随格点种子错落。远处保留完整轮廓，近处增加中层叶簇，避免换档时整棵树跳高。
fn crown(mesh: &mut Mesh, center: [f32; 3], radius: f32, height: f32, phase: f32, sides: u32) {
    let [x, y, z] = center;
    let offset = mesh.positions.len() as u32;
    let (lean_x, lean_z) = phase.sin_cos();
    mesh.positions.push([
        x + radius * 0.09 * lean_x,
        y + height,
        z + radius * 0.09 * lean_z,
    ]);
    mesh.normals.push([0., 1., 0.]);
    for i in 0..sides {
        let angle = phase + std::f32::consts::TAU * i as f32 / sides as f32;
        let (a, b) = angle.sin_cos();
        let lobe = (angle * 3. + phase).sin();
        let r = radius * (1. + 0.095 * lobe);
        mesh.positions
            .push([x + r * a, y + 0.055 * height * lobe, z + r * b]);
        mesh.normals
            .push(normalize([a * height, r, b * height]).unwrap_or([0., 1., 0.]));
        mesh.indices
            .extend([offset, offset + i + 1, offset + (i + 1) % sides + 1]);
    }
}

pub(super) fn base(w: &Spec, (cx, cz): Cell, grid: &Grid) -> Vec<DrawObject> {
    let mut parts: [Mesh; 8] = std::array::from_fn(|_| Mesh::default());
    let mut ground = Surface {
        origin: (cx * SIDE, cz * SIDE),
        vertices: [[u16::MAX; STRIDE * STRIDE]; 4],
    };
    let r = w.bound();
    let trunk = Mesh::box_mesh([1.; 3]);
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
                ground.patch(grid, &mut parts[band], band, (x, z));
            }
            // 正半边最后一行即使没有三角面也保留墙体，边界与角色扫掠共用同一半径。
            if x.abs() == r || z.abs() == r {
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
                let size = [2. * shape.half[0], shape.height, 2. * shape.half[1]];
                parts[if shape.rock { 4 } else { 5 }]
                    .append(&trunk, &trs([a, h + shape.lift, b], shape.yaw, size));
                if !shape.rock {
                    let s = 0.86 + t * 0.44;
                    crown(&mut parts[6], [a, h + 0.54, b], 0.87, s * 1.48, q * 6., 8);
                    crown(
                        &mut parts[7],
                        [a, h + 1.43, b],
                        0.54,
                        0.18 + s * 1.17,
                        n + q,
                        7,
                    );
                }
            }
        }
    }
    batches(
        parts,
        [
            ([0.75, 0.71, 0.45], "soil"),
            ([0.46, 0.73, 0.42], "soil"),
            ([0.36, 0.64, 0.40], "soil"),
            ([0.55, 0.76, 0.40], "soil"),
            ([0.39, 0.48, 0.55], "foliage"),
            ([0.38, 0.22, 0.15], "foliage"),
            ([0.09, 0.40, 0.32], "foliage"),
            ([0.27, 0.65, 0.42], "foliage"),
        ],
    )
}

// 近景使用双面草叶，不再给每根小草构建封底圆锥。根部高度由所在三角形插值。
fn tuft(mesh: &mut Mesh, [x, h, z]: [f32; 3], size: f32, phase: f32) {
    for j in 0..4 {
        let (a, b) = (phase + j as f32 * 2.40).sin_cos();
        let base = mesh.positions.len() as u32;
        let blade = size * (1. - 0.13 * j as f32);
        let center = [x + 0.052 * a, h - 0.032, z + 0.052 * b];
        for dir in [-1., 1.] {
            mesh.positions.push([
                center[0] + dir * 0.034 * b,
                center[1],
                center[2] - dir * 0.034 * a,
            ]);
        }
        mesh.positions
            .push([x + 0.132 * a, h + blade, z + 0.132 * b]);
        mesh.normals
            .extend([normalize([-a, 0.46, -b]).unwrap_or([0., 1., 0.]); 3]);
        mesh.indices.extend([base, base + 1, base + 2]);
    }
}

pub(super) fn near(w: &Spec, (cx, cz): Cell, grid: &Grid) -> Vec<DrawObject> {
    let mut parts: [Mesh; 4] = std::array::from_fn(|_| Mesh::default());
    let r = w.bound();
    for x in cx * SIDE..(cx + 1) * SIDE {
        for z in cz * SIDE..(cz + 1) * SIDE {
            if x.abs() >= r || z.abs() >= r {
                continue;
            }
            let sample = grid.at((x, z));
            let (a, b) = (x as f32, z as f32);
            let [n, t, q] = terrain::scatter(w.seed, x, z, 1);
            if let Some(shape) = sample.shape {
                if !shape.rock {
                    crown(
                        &mut parts[0],
                        [a, sample.h + 1.04, b],
                        0.69,
                        (0.86 + t * 0.44) * 1.34,
                        n * 6.,
                        11,
                    );
                }
                // 接触暗部贴合实际坡面。高低起伏处也不会用一个水平圆片穿入地面。
                let shadow = &mut parts[1];
                let offset = shadow.positions.len() as u32;
                let span = if shape.rock { 0.63 } else { 0.77 };
                for i in 0..=10 {
                    let (u, v) = (i as f32 * std::f32::consts::TAU / 10.).sin_cos();
                    let radius = if i == 0 { 0. } else { span };
                    let px = a - 0.12 + radius * u;
                    let pz = b - 0.15 + radius * v * 0.82;
                    shadow
                        .positions
                        .push([px, grid.height(w, px, pz) + 0.014, pz]);
                    shadow.normals.push(sample.normal);
                    if i > 0 {
                        shadow
                            .indices
                            .extend([offset, offset + i, offset + i % 10 + 1]);
                    }
                }
            } else if q < 0.20 {
                let x = a + 0.13 + n * 0.68;
                let z = b + 0.13 + t * 0.68;
                let h = grid.height(w, x, z);
                tuft(&mut parts[2], [x, h, z], 0.14 + t * 0.15, n * 6.);
                if q < 0.038 {
                    crown(&mut parts[3], [x, h + 0.10, z], 0.072, 0.085, n * 3., 5);
                }
            }
        }
    }
    batches(
        parts,
        [
            ([0.15, 0.58, 0.39], "foliage"),
            ([0.30, 0.52, 0.32], "soil"),
            ([0.34, 0.70, 0.43], "foliage"),
            ([1.0, 0.82, 0.38], "foliage"),
        ],
    )
}
