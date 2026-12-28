//! MP5 的第一人称游戏模型。按材质合并装饰网格，切枪时复用，整组不参与碰撞、拾取与阴影。
use super::{
    Mat4,
    math::Quat,
    scene::{DrawObject, Scene, Shape},
    weapon,
};
use crate::viewport::{effects::V, mesh::Mesh};

const TIP: V = [0., 0.003, -0.296];
const PALETTE: [V; 9] = [
    [0.135, 0.158, 0.183],
    [0.235, 0.265, 0.305],
    [0.355, 0.385, 0.407],
    [0.064, 0.075, 0.083],
    [0.53, 0.57, 0.59],
    [0.92, 0.39, 0.093],
    [0.27, 0.246, 0.19],
    [0.435, 0.392, 0.319],
    [0.85, 0.93, 0.82],
];

struct Parts([Mesh; 9]);
impl Parts {
    fn block(&mut self, material: usize, at: V, size: V) {
        self.0[material].append(&weapon::chamfered(size), &Mat4::translation(at));
    }

    // 空心圆环保留中心透景，前后端和内外壁分别生成硬边法线。
    fn tube(&mut self, material: usize, world: Mat4, outer: f32, inner: f32, depth: f32) {
        let mut mesh = Mesh::default();
        for i in 0..24 {
            let point = |k: u32, r: f32, z: f32| {
                let (s, c) = (k as f32 * std::f32::consts::TAU / 24.).sin_cos();
                [r * c, r * s, z]
            };
            let sides = [
                (outer, outer, -0.5, 0.5),
                (inner, outer, -0.5, -0.5),
                (outer, inner, 0.5, 0.5),
                (inner, inner, 0.5, -0.5),
            ];
            for (face, (r, t, a, b)) in sides.into_iter().enumerate() {
                if inner == 0. && face == 3 {
                    continue;
                }
                let j = mesh.positions.len() as u32;
                for (k, r, z) in [(i, r, a), (i + 1, r, a), (i + 1, t, b), (i, t, b)] {
                    mesh.positions.push(point(k, r, z * depth));
                    mesh.normals.push(match face {
                        0 => point(k, 1., 0.),
                        1 => [0., 0., -1.],
                        2 => [0., 0., 1.],
                        _ => point(k, -1., 0.),
                    });
                }
                if t > 0. {
                    mesh.indices.extend([j, j + 2, j + 3]);
                }
                if r > 0. {
                    mesh.indices.extend([j, j + 1, j + 2]);
                }
            }
        }
        self.0[material].append(&mesh, &world);
    }
    fn pipe(&mut self, m: usize, p: V, r: f32, d: f32) {
        self.tube(m, Mat4::translation(p), r, 0., d);
    }

    fn receiver(&mut self) {
        self.block(0, [0., -0.016, 0.028], [0.055, 0.055, 0.254]);
        self.pipe(1, [0., 0.008, 0.028], 0.024, 0.268);
        self.pipe(0, [0., 0.007, 0.156], 0.026, 0.022);
        self.tube(
            1,
            Mat4::translation([0., 0.007, 0.165]),
            0.027,
            0.023,
            0.009,
        );
        self.block(0, [0., -0.005, 0.188], [0.047, 0.053, 0.05]);
        self.block(3, [0., -0.011, 0.212], [0.042, 0.045, 0.067]);
        for j in 0..5 {
            self.block(
                2,
                [0., 0.021, 0.171 + j as f32 * 0.008],
                [0.037, 0.002, 0.002],
            );
        }
        self.block(1, [0., 0.032, 0.132], [0.018, 0.003, 0.013]);
        self.block(3, [0., -0.044, 0.092], [0.06, 0.05, 0.155]);
        for side in [-1., 1.] {
            self.block(2, [0.026 * side, 0.004, 0.027], [0.006, 0.009, 0.233]);
            self.block(3, [0.027 * side, -0.009, 0.036], [0.004, 0.011, 0.135]);
            self.block(1, [0.03 * side, -0.016, 0.097], [0.008, 0.012, 0.155]);
            for z in [-0.068, 0.03, 0.122] {
                let w = Mat4::translation([side * 0.029, -0.027, z])
                    * Quat::from_axis_angle([0., 1., 0.], 1.571).to_mat4();
                self.tube(2, w, 0.005, 0., 0.004);
                self.tube(3, w, 0.002, 0., 0.0044);
            }
        }
        self.block(0, [0., -0.049, -0.047], [0.052, 0.039, 0.067]);
        // 宽窄变化和分段倾角给弹匣连续的弯曲轮廓。
        for i in 0..7 {
            let q = i as f32;
            let w = Mat4::translation([0., -0.067 - q * 0.019, -0.05 - q * q * 0.0014])
                * Quat::from_axis_x(q * 0.125).to_mat4();
            self.0[1].append(&weapon::chamfered([0.036, 0.028, 0.048]), &w);
            self.0[3].append(&Mesh::box_mesh([0.037, 0.026, 0.009]), &w);
        }
        self.block(5, [-0.029, -0.029, 0.071], [0.002, 0.006, 0.014]);
    }

    fn sights(&mut self) {
        // 圆形护圈、准星柱和后方旋钮，均为立体轮廓。
        self.block(0, [0., 0.022, -0.221], [0.025, 0.047, 0.026]);
        self.tube(
            1,
            Mat4::translation([0., 0.054, -0.222]),
            0.0205,
            0.0165,
            0.012,
        );
        self.tube(
            2,
            Mat4::translation([0., 0.054, -0.215]),
            0.020,
            0.017,
            0.002,
        );
        self.block(0, [0., 0.046, -0.222], [0.004, 0.019, 0.006]);
        self.block(8, [0., 0.055, -0.222], [0.004, 0.003, 0.006]);
        self.block(0, [0., 0.032, 0.086], [0.054, 0.011, 0.061]);
        let w = Mat4::translation([0., 0.045, 0.087]) * Quat::from_axis_x(1.42).to_mat4();
        self.tube(0, w, 0.022, 0., 0.021);
        self.tube(
            2,
            w * Mat4::translation([0., 0., -0.011]),
            0.0225,
            0.015,
            0.003,
        );
        for i in 0..18 {
            let (s, c) = (i as f32 * std::f32::consts::TAU / 18.).sin_cos();
            self.block(
                1,
                [s * 0.022, 0.046, 0.087 + c * 0.022],
                [0.003, 0.013, 0.003],
            );
        }
        self.pipe(3, [0., 0.047, 0.108], 0.005, 0.006);
        for side in [-1., 1.] {
            self.block(8, [side * 0.016, 0.037, 0.116], [0.004, 0.002, 0.002]);
        }
    }

    fn guard(&mut self) {
        self.pipe(1, [0., 0.003, -0.244], 0.012, 0.094);
        for z in [-0.279, -0.270, -0.261, -0.24] {
            self.pipe(0, [0., 0.003, z], 0.015, 0.005);
        }
        self.pipe(1, [0., 0.019, -0.145], 0.011, 0.154);
        self.block(3, [-0.017, 0.021, -0.155], [0.043, 0.012, 0.012]);
        self.pipe(0, [-0.038, 0.021, -0.155], 0.009, 0.027);
        self.block(0, [0., -0.012, -0.149], [0.062, 0.049, 0.133]);
        for i in 0..11 {
            self.block(
                1,
                [0., -0.014, -0.201 + i as f32 * 0.011],
                [0.064, 0.049, 0.004],
            );
        }
        // 同一手部随护木后坐，浅色护指和深色接缝错开。
        let sleeve = Mat4::translation([-0.09, -0.108, -0.054])
            * Quat::from_axis_x(0.53).to_mat4()
            * Quat::from_axis_angle([0., 1., 0.], -0.56).to_mat4();
        self.tube(6, sleeve, 0.049, 0., 0.235);
        for (z, r, d, m) in [
            (-0.066, 0.05, 0.01, 0),
            (-0.047, 0.052, 0.027, 3),
            (-0.028, 0.052, 0.008, 0),
            (-0.007, 0.051, 0.015, 7),
            (0.018, 0.053, 0.021, 6),
            (0.044, 0.05, 0.012, 7),
            (0.078, 0.052, 0.019, 6),
        ] {
            self.tube(m, sleeve * Mat4::translation([0., 0., z]), r, 0., d);
        }
        self.0[1].append(
            &weapon::chamfered([0.031, 0.013, 0.041]),
            &(sleeve * Mat4::translation([0., 0.05, -0.047])),
        );
        self.0[0].append(
            &weapon::chamfered([0.026, 0.014, 0.033]),
            &(sleeve * Mat4::translation([0., 0.052, -0.047])),
        );
        self.block(3, [-0.039, -0.047, -0.139], [0.073, 0.065, 0.084]);
        for i in 0..4 {
            let z = -0.183 + i as f32 * 0.021;
            self.block(6, [-0.041, -0.028, z], [0.038, 0.048, 0.020]);
            self.block(7, [-0.05, -0.018, z], [0.021, 0.022, 0.016]);
        }
        self.block(6, [-0.036, 0.002, -0.126], [0.029, 0.026, 0.069]);
        self.block(4, [-0.047, 0.009, -0.14], [0.008, 0.009, 0.024]);
    }
}

pub(super) fn model() -> Vec<DrawObject> {
    let mut parts = Parts(Default::default());
    parts.receiver();
    parts.guard();
    parts.sights();
    parts
        .0
        .into_iter()
        .zip(PALETTE)
        .map(|(mesh, color)| DrawObject {
            id: String::new(),
            name: String::new(),
            kind: "view".into(),
            pickable: false,
            color,
            world: Mat4::IDENTITY,
            shape: Shape::Solid { mesh },
        })
        .collect()
}

fn mount(view: Mat4, tick: u64, kick: f32, motion: f32) -> Mat4 {
    let phase = (tick % 240) as f32 * std::f32::consts::TAU / 240.;
    let swing = 0.0015 + 0.003 * motion.clamp(0., 1.);
    view * Mat4::translation([
        0.147 + phase.sin() * swing,
        -0.119 + (phase * 2.).sin() * swing,
        -0.38 + 0.019 * kick,
    ]) * Quat::from_axis_angle([0., 1., 0.], 0.176).to_mat4()
        * Quat::from_axis_x(0.068 + 0.045 * kick).to_mat4()
}

pub(super) fn muzzle(view: Mat4, tick: u64, motion: f32) -> V {
    mount(view, tick, 1., motion).transform_point(TIP)
}

pub(super) fn pose(scene: &mut Scene, slot: usize, view: Mat4, tick: u64, kick: f32, motion: f32) {
    let w = mount(view, tick, kick, motion);
    let power = ((kick - 0.4) / 0.6).clamp(0., 1.);
    scene.presentation.muzzle = (power > 0.).then(|| (w.transform_point(TIP), power));
    for o in &mut scene.objects[slot..] {
        o.world = w;
    }
}

// 单独提交透明效果，不把火焰网格藏进机匣，也不让火焰常亮。
pub(super) fn flash(
    batch: &mut crate::viewport::effects::Batch,
    hand: Mat4,
    tip: V,
    power: f32,
    tick: u64,
) {
    use crate::viewport::effects::{Quad, Style};
    let angle = (tick % 17) as f32 * 1.73;
    let (s, c) = angle.sin_cos();
    let size = 0.058 + 0.027 * power;
    batch.push(Quad {
        origin: tip,
        u: hand.transform_dir([c * size, s * size, 0.]),
        v: hand.transform_dir([-s * size, c * size, 0.]),
        clip: [-1., -1., 1., 1.],
        color: [1., 0.43, 0.08],
        alpha: power,
        style: Style::Flame,
        seed: angle,
    });
}
