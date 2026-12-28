//! AK47 的第一人称游戏模型。按材质合并装饰网格，切枪时复用，整组不参与碰撞、拾取与阴影。
//! 枪口闪光不在此实现，由外层在 pose 之后复用 mp5::flash 呈现。
use super::{
    Mat4,
    math::Quat,
    scene::{DrawObject, Scene, Shape},
    weapon,
};
use crate::viewport::{effects::V, mesh::Mesh};

// 枪口火花锚点：斜切消焰器前上沿，pose 经 presentation.muzzle 提交给外层。
const TIP: V = [0., 0.01, -0.33];
const PALETTE: [V; 10] = [
    [0.125, 0.135, 0.15],  // 机匣深色金属
    [0.28, 0.3, 0.33],     // 枪管与导气管钢
    [0.5, 0.53, 0.56],     // 准星柱、拉机柄等亮钢件
    [0.055, 0.058, 0.062], // 近黑缝隙与护垫
    [0.44, 0.245, 0.105],  // 橙棕木质
    [0.27, 0.14, 0.055],   // 深色木纹
    [0.19, 0.155, 0.12],   // 手套皮革
    [0.36, 0.3, 0.235],    // 手套缝线与护指
    [0.175, 0.19, 0.215],  // 弹匣蓝钢
    [0.78, 0.56, 0.18],    // 黄铜件与准星顶点
];

struct Parts([Mesh; 10]);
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

    // 在框架坐标系两侧贴一条深色木纹细条。
    fn stripes(&mut self, world: Mat4, x: f32, y: f32, size: V) {
        for side in [-1., 1.] {
            if x == 0. && side < 0. {
                continue;
            }
            let w = world * Mat4::translation([side * x, y, 0.]);
            self.0[5].append(&Mesh::box_mesh(size), &w);
        }
    }

    // 机匣、握把、弯弹匣与木质枪托：AK 的后半段轮廓。
    fn receiver(&mut self) {
        // 方正深色机匣与略窄的圆角防尘盖。
        self.block(0, [0., -0.012, 0.02], [0.054, 0.06, 0.24]);
        self.block(0, [0., 0.021, 0.016], [0.046, 0.013, 0.216]);
        // 抛壳口缝线与膛内黄铜弹的侧影。
        self.block(3, [0.0235, 0.019, 0.045], [0.002, 0.009, 0.055]);
        self.block(9, [0.0245, 0.014, 0.048], [0.004, 0.006, 0.012]);
        // 右侧拉机柄、快慢机杆与两侧击发销。
        self.block(2, [0.036, 0.004, -0.02], [0.016, 0.01, 0.034]);
        self.block(2, [0.0285, 0.001, 0.055], [0.003, 0.006, 0.095]);
        for side in [-1., 1.] {
            let w = Mat4::translation([side * 0.0285, 0.004, 0.006])
                * Quat::from_axis_angle([0., 1., 0.], 1.571).to_mat4();
            self.tube(2, w, 0.0035, 0., 0.005);
            let w = Mat4::translation([side * 0.0285, -0.01, 0.096])
                * Quat::from_axis_angle([0., 1., 0.], 1.571).to_mat4();
            self.tube(2, w, 0.0035, 0., 0.005);
        }
        // 扳机护圈三边与后倾的扳机片。
        self.block(2, [0., -0.064, 0.058], [0.01, 0.004, 0.058]);
        self.block(2, [0., -0.054, 0.03], [0.01, 0.02, 0.004]);
        self.block(2, [0., -0.052, 0.086], [0.01, 0.024, 0.004]);
        let w = Mat4::translation([0., -0.052, 0.062]) * Quat::from_axis_x(0.3).to_mat4();
        self.0[3].append(&weapon::chamfered([0.007, 0.018, 0.004]), &w);
        // 向后倾的木质握把，底部加深色护板与木纹。
        let grip = Mat4::translation([0., -0.066, 0.116]) * Quat::from_axis_x(-0.42).to_mat4();
        self.0[4].append(&weapon::chamfered([0.034, 0.08, 0.044]), &grip);
        self.0[3].append(
            &weapon::chamfered([0.036, 0.014, 0.046]),
            &(grip * Mat4::translation([0., -0.034, 0.])),
        );
        self.stripes(grip, 0.0175, -0.002, [0.002, 0.058, 0.028]);
        // 弯弹匣：分段渐进转角形成香蕉形轮廓，侧壁带加强筋。
        for i in 0..8 {
            let q = i as f32;
            let w =
                Mat4::translation([0., -0.05 - q * 0.0155, -0.058 - q * 0.0075 - q * q * 0.0021])
                    * Quat::from_axis_x(q * 0.115).to_mat4();
            self.0[8].append(&weapon::chamfered([0.036, 0.03, 0.052]), &w);
            self.0[0].append(&Mesh::box_mesh([0.037, 0.028, 0.008]), &w);
        }
        let w = Mat4::translation([0., -0.1585, -0.2134]) * Quat::from_axis_x(0.805).to_mat4();
        self.0[0].append(
            &weapon::chamfered([0.038, 0.009, 0.056]),
            &(w * Mat4::translation([0., -0.02, 0.])),
        );
        // 尾杆与木质枪托，托底带深色橡胶垫。
        self.block(0, [0., -0.03, 0.16], [0.04, 0.056, 0.048]);
        let stock = Mat4::translation([0., -0.04, 0.246]) * Quat::from_axis_x(-0.07).to_mat4();
        self.0[4].append(&weapon::chamfered([0.038, 0.07, 0.132]), &stock);
        self.0[3].append(
            &weapon::chamfered([0.039, 0.076, 0.012]),
            &(stock * Mat4::translation([0., -0.004, -0.069])),
        );
        self.stripes(stock, 0.0195, 0.008, [0.001, 0.004, 0.11]);
        self.stripes(stock, 0.0195, -0.012, [0.001, 0.005, 0.09]);
    }

    // 枪管、导气管、木质护木与前后瞄具：AK 的前半段轮廓。
    fn barrel(&mut self) {
        // 导气管贯通上护木，枪管在护木前后各露一段。
        self.pipe(1, [0., 0.0245, -0.165], 0.0095, 0.135);
        self.pipe(1, [0., 0.008, -0.098], 0.0105, 0.012);
        self.pipe(1, [0., 0.008, -0.263], 0.0105, 0.086);
        // 上下木质护木与前后金属箍口，侧面木纹条。
        self.block(4, [0., -0.004, -0.158], [0.056, 0.042, 0.124]);
        self.block(4, [0., 0.037, -0.152], [0.038, 0.022, 0.114]);
        self.pipe(0, [0., -0.004, -0.216], 0.023, 0.009);
        self.pipe(0, [0., -0.004, -0.0985], 0.023, 0.009);
        for side in [-1., 1.] {
            for (y, z, len) in [
                (-0.012, -0.158, 0.116),
                (-0.004, -0.162, 0.096),
                (0.004, -0.156, 0.07),
            ] {
                self.stripes(
                    Mat4::translation([side * 0.0285, y, z]),
                    0.,
                    0.,
                    [0.0015, 0.0035, len],
                );
            }
        }
        self.stripes(
            Mat4::translation([0., 0.037, -0.152]),
            0.0195,
            0.,
            [0.0015, 0.003, 0.098],
        );
        // 导气箍与准星座。
        self.block(1, [0., 0.02, -0.222], [0.03, 0.042, 0.028]);
        self.block(1, [0., 0.024, -0.288], [0.03, 0.046, 0.022]);
        // 斜切消焰器：直筒身加一圈倾斜端环，膛口留深色孔。
        self.pipe(1, [0., 0.008, -0.316], 0.013, 0.018);
        let rim = Mat4::translation([0., 0.008, -0.324]) * Quat::from_axis_x(-0.55).to_mat4();
        self.tube(1, rim, 0.0135, 0.0085, 0.008);
        self.pipe(3, [0., 0.008, -0.3235], 0.007, 0.006);
        // 带护耳的准星：立柱与黄铜顶点。
        for side in [-1., 1.] {
            self.block(1, [side * 0.0135, 0.048, -0.288], [0.005, 0.03, 0.012]);
        }
        self.block(2, [0., 0.044, -0.288], [0.004, 0.026, 0.004]);
        self.block(9, [0., 0.0565, -0.288], [0.005, 0.004, 0.005]);
        // 照门：表尺座、倾斜表尺板与游标。
        self.block(0, [0., 0.033, -0.062], [0.036, 0.022, 0.056]);
        let leaf = Mat4::translation([0., 0.047, -0.052]) * Quat::from_axis_x(0.18).to_mat4();
        self.0[2].append(&weapon::chamfered([0.03, 0.005, 0.044]), &leaf);
        self.block(2, [0., 0.0525, -0.07], [0.032, 0.009, 0.01]);
    }

    // 双手手套：左手托护木，右手包握把，腕筒延伸出画面下缘。
    fn hands(&mut self) {
        // 左手袖筒随护木位置固定，罗纹套环与指节颜色错开。
        let sleeve = Mat4::translation([-0.092, -0.116, -0.075])
            * Quat::from_axis_x(0.5).to_mat4()
            * Quat::from_axis_angle([0., 1., 0.], -0.5).to_mat4();
        self.tube(6, sleeve, 0.047, 0., 0.24);
        for (z, r, d, m) in [
            (-0.088, 0.048, 0.01, 0),
            (-0.068, 0.05, 0.024, 7),
            (-0.05, 0.05, 0.008, 0),
            (-0.03, 0.049, 0.014, 7),
            (-0.006, 0.051, 0.02, 6),
            (0.02, 0.049, 0.012, 7),
            (0.052, 0.05, 0.018, 6),
        ] {
            self.tube(m, sleeve * Mat4::translation([0., 0., z]), r, 0., d);
        }
        // 四指扣住护木下沿，指节用浅色错开。
        for i in 0..4 {
            let z = -0.19 + i as f32 * 0.02;
            self.block(6, [-0.04, -0.034, z], [0.042, 0.052, 0.02]);
            self.block(7, [-0.052, -0.024, z], [0.022, 0.026, 0.017]);
        }
        // 拇指搭在护木上沿，浅色指甲收尾。
        self.block(6, [-0.026, 0.014, -0.15], [0.028, 0.024, 0.068]);
        self.block(7, [-0.026, 0.017, -0.181], [0.022, 0.014, 0.014]);
        // 右手：掌心包住握把右后侧，三指扣前缘并露出浅色指节。
        self.block(6, [0.012, -0.086, 0.128], [0.042, 0.058, 0.056]);
        for i in 0..3 {
            let y = -0.066 - i as f32 * 0.016;
            self.block(6, [0.016, y, 0.104], [0.03, 0.014, 0.036]);
            self.block(7, [0.033, y, 0.1], [0.008, 0.012, 0.032]);
        }
        self.block(6, [0.008, -0.056, 0.15], [0.026, 0.022, 0.032]);
        // 腕筒沿右后下方伸出画面，套环收边。
        let wrist = Mat4::translation([0.056, -0.152, 0.208])
            * Quat::from_axis_x(0.9).to_mat4()
            * Quat::from_axis_angle([0., 1., 0.], 0.5).to_mat4();
        self.tube(6, wrist, 0.036, 0., 0.17);
        self.tube(
            7,
            wrist * Mat4::translation([0., 0., 0.062]),
            0.038,
            0.,
            0.02,
        );
    }
}

pub(super) fn model() -> Vec<DrawObject> {
    let mut parts = Parts(Default::default());
    parts.receiver();
    parts.barrel();
    parts.hands();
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

// 与 mp5 同一套呼吸摆动和开火前冲，枪身更长故整体略靠后。
fn mount(view: Mat4, tick: u64, kick: f32, motion: f32) -> Mat4 {
    let phase = (tick % 240) as f32 * std::f32::consts::TAU / 240.;
    let swing = 0.0015 + 0.003 * motion.clamp(0., 1.);
    view * Mat4::translation([
        0.148 + phase.sin() * swing,
        -0.122 + (phase * 2.).sin() * swing,
        -0.42 + 0.02 * kick,
    ]) * Quat::from_axis_angle([0., 1., 0.], 0.176).to_mat4()
        * Quat::from_axis_x(0.068 + 0.045 * kick).to_mat4()
}

pub(super) fn muzzle(view: Mat4, tick: u64, motion: f32) -> V {
    mount(view, tick, 1., motion).transform_point(TIP)
}

pub(super) fn pose(scene: &mut Scene, slot: usize, view: Mat4, tick: u64, kick: f32, motion: f32) {
    let w = mount(view, tick, kick, motion);
    let power = ((kick - 0.4) / 0.6).clamp(0., 1.);
    // 枪口火花只登记锚点与强度，闪光网格由外层复用 mp5::flash 提交。
    scene.presentation.muzzle = (power > 0.).then(|| (w.transform_point(TIP), power));
    for o in &mut scene.objects[slot..] {
        o.world = w;
    }
}
