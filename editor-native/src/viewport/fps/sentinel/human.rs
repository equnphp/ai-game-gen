//! 独立的成年人物网格。仍使用战斗的 24 个分区槽，绘制、拾取、遮挡、枪口和受击共用变换。
//! 关键截面以厘米定义，沿肢体轴扫掠；在绑定时一次性转成米。角色共享绑定网格，动作和拾取缓存独立。
#[path = "actor.rs"]
pub(in crate::viewport) mod actor;
#[path = "anatomy.rs"]
mod anatomy;
#[path = "movement_library.rs"]
mod movement_library;
#[path = "physique.rs"]
mod physique;
use super::{
    Mesh, Outfit, Pose, Zone, around,
    math::{self, Mat4, Quat, add, scale, sub},
    scene, zone,
};
use crate::viewport::hem::{COUNT as HEM_COUNT, Hem};
type V = [f32; 3];
type Object = scene::DrawObject;
const CHEST: V = [0., 1.20, 0.];
const SHOULDER: V = [0.07, 1.41, 0.07];

/// 截面 [局部高度，横向半径，厚度，横向偏心，前后偏心]。相邻环差分法线保留肌肉起伏。
fn loft(m: &mut Mesh, p: V, rot: Quat, n: usize, rings: &[[f32; 5]]) {
    let base = m.positions.len();
    let at = |j: usize, i: usize| base + j * n + (i % n);
    for &[y, w, d, x, z] in rings {
        for i in 0..n {
            let (a, b) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
            m.positions
                .push(scale(add(p, rot.rotate([x + w * a, y, z + d * b])), 0.01));
        }
    }
    let last = rings.len() - 1;
    for j in 0..=last {
        for i in 0..n {
            let a = at(j, i);
            let b = at(j, i + 1);
            let across = sub(m.positions[b], m.positions[at(j, i + n - 1)]);
            let rise = sub(
                m.positions[at((j + 1).min(last), i)],
                m.positions[at(j.saturating_sub(1), i)],
            );
            m.normals
                .push(math::normalize(math::cross(across, rise)).unwrap_or([0., 1., 0.]));
            if j < last {
                let (c, d) = (a + n, b + n);
                m.indices.extend([a, b, c, b, d, c].map(|v| v as u32));
            }
        }
    }
    for i in 1..n - 1 {
        m.indices.extend(
            [
                at(0, 0),
                at(0, i + 1),
                at(0, i),
                at(last, 0),
                at(last, i),
                at(last, i + 1),
            ]
            .map(|v| v as u32),
        );
    }
}
fn form(m: &mut Mesh, rings: &[[f32; 5]]) {
    loft(m, [0.; 3], Quat::IDENTITY, HEM_COUNT, rings)
}
fn egg(m: &mut Mesh, p: V, size: V) {
    let [w, h, d] = size;
    let rings = [-0.98_f32, -0.7, 0., 0.7, 0.98].map(|y| {
        let r = (1. - y * y).sqrt();
        [y * h, r * w, r * d, 0., 0.]
    });
    loft(m, p, Quat::IDENTITY, 10, &rings);
}
fn limb(m: &mut Mesh, p: V, q: V, profile: &[[f32; 2]]) {
    let axis = sub(q, p);
    let len = math::length(axis);
    let rot = Quat::between([0., 1., 0.], scale(axis, 1. / len));
    let rings: Vec<_> = profile
        .iter()
        .map(|&[y, r]| [y * len, r, r * 0.94, 0., 0.])
        .collect();
    loft(m, p, rot, 10, &rings);
}
fn rod(m: &mut Mesh, p: V, q: V, radius: f32) {
    limb(m, p, q, &[[0., radius], [1., radius]]);
}
fn panel(m: &mut Mesh, p: V, size: V, angle: f32) {
    let trs = Mat4::from_trs(scale(p, 0.01), Quat::from_axis_x(angle), [1.; 3]);
    m.append(&super::armor(scale(size, 0.01)), &trs);
}

fn face(skin: &mut Mesh, dark: &mut Mesh, eyes: &mut Mesh) {
    // 收下颌、颧骨外扩、太阳穴内收、后枕饱满。下半脸由围巾遮住，露出眼眶、眉骨、耳部。
    form(
        skin,
        &[
            [141., 7., 7., 0., 1.],
            [151., 6.1, 6., 0.6, 3.],
            [158., 5.8, 6.4, 1., 5.],
            [160., 6.6, 8.7, 1., 4.],
            [164., 7.4, 9.8, 1., 3.7],
            [167., 7.8, 10., 1., 3.4],
            [169., 7.8, 9.6, 1., 3.4],
            [171., 7.9, 10.1, 1., 3.4],
            [174., 7.6, 9.8, 1., 3.2],
            [177., 6.8, 8.4, 1., 3.],
            [179., 4.8, 6., 1., 3.],
            [180., 1.2, 1.3, 1., 3.],
        ],
    );
    form(
        skin,
        &[
            [163., 1.45, 1.55, 1., 13.5],
            [165., 1.4, 1.85, 1., 14.1],
            [167., 0.95, 1.25, 1., 13.8],
            [170., 0.81, 0.92, 1., 13.],
        ],
    );
    for side in [-1., 1.] {
        let x = 1. + side * 3.18;
        egg(skin, [1. + side * 7.9, 165.4, 3.4], [1.06, 2.94, 1.7]);
        egg(skin, [x, 169.1, 12.32], [2.7, 0.93, 1.04]);
        egg(eyes, [x, 167.57, 12.65], [1.48, 0.51, 0.88]);
        egg(dark, [x, 167.61, 13.41], [0.47, 0.52, 0.25]);
        rod(
            dark,
            [x - side * 1.98, 168.84, 13.78],
            [x + side * 1.65, 169.64, 12.52],
            0.44,
        );
        rod(
            dark,
            [1. + side * 7.45, 165.7, 6.],
            [1. + side * 7.14, 173., 5.5],
            1.08,
        );
    }
    // 布面包头巾、结和向后垂落的两根布带；前侧轮廓不使用发光遮罩。
    form(
        dark,
        &[
            [170., 7.8, 10.1, 1., 2.6],
            [171., 8.62, 11., 1., 3.],
            [172., 8.9, 11.1, 1., 3.],
            [173.2, 8.53, 10.88, 1., 3.],
            [174.2, 8.89, 11.2, 1., 3.],
            [176., 8.02, 10.4, 1., 3.],
            [179., 6.68, 8.9, 1., 3.],
            [181.2, 3.6, 4., 1., 3.],
            [181.8, 0.8, 1., 1., 3.],
        ],
    );
    form(
        dark,
        &[
            [146., 10., 10., 0., 3.],
            [149., 12.8, 11.2, 0., 4.],
            [151., 10.6, 10.7, 0., 3.],
            [152.3, 11.6, 11.1, 0., 3.],
            [155., 9.3, 10.7, 1., 3.],
            [160., 7.2, 10.97, 1., 4.],
            [161.2, 7.8, 11.45, 1., 4.],
            [162., 7.57, 11.1, 1., 4.1],
            [163.4, 7.7, 11.92, 1., 4.1],
            [164.2, 7.6, 11.6, 1., 4.1],
        ],
    );
    egg(dark, [-4., 172., -6.7], [3.6, 2.2, 2.2]);
    panel(dark, [-5., 163.5, -9.8], [3.5, 17., 1.3], 0.19);
    panel(dark, [-3., 165., -11.], [3., 14., 1.2], 0.39);
}

fn uniform(m: &mut [Mesh; 24]) {
    // 战术衫在腰带和背心之间起褶，胸背的厚度独立于肩宽。
    form(
        &mut m[0],
        &[
            [86., 15.5, 11.8, 0., -1.],
            [95., 17.5, 12.2, 0., -1.],
            [100., 17., 11., 0., 0.],
            [104., 18., 12.7, 0., 0.],
            [105., 16.3, 11.57, 0., 0.],
            [109., 17.6, 12.45, 0., 0.],
            [112., 16.8, 11.9, 0., 0.],
            [123., 19., 12., 0., 0.5],
            [135., 22., 13., 0., 1.],
            [141., 22., 11.5, 0., 1.2],
            [145., 17.5, 10., 0., 1.2],
            [149., 7., 8.5, 0., 2.],
        ],
    );
    // 第一槽保留 1.2 米的战斗定位中心，而非人体脚底。
    for v in &mut m[0].positions {
        *v = sub(*v, CHEST);
    }
    form(
        &mut m[1],
        &[
            [91., 18., 13., 0., -1.],
            [94., 18.7, 13.8, 0., -1.],
            [99., 18.4, 13.3, 0., -1.],
        ],
    );
    form(
        &mut m[2],
        &[
            [108., 17.5, 13.9, 0., 0.],
            [110., 19.1, 14.2, 0., 0.],
            [129., 21., 15., 0., 1.],
            [137., 20., 14.8, 0., 1.],
            [142., 14., 13.2, 0., 1.],
        ],
    );
    for s in [-1., 1.] {
        let x = s * 12.;
        limb(
            &mut m[2],
            [x, 134., -9.],
            [x, 143., 9.],
            &[[0., 4.8], [0.44, 5.7], [1., 4.5]],
        );
        panel(&mut m[1], [s * 17., 93., 4.], [6.8, 12., 10.], 0.);
        panel(&mut m[22], [x, 137., -11.], [5.5, 15., 3.], 0.19);
        panel(&mut m[22], [x, 138., 12.], [5., 13., 3.], -0.16);
        panel(&mut m[23], [x, 136., 13.], [5.8, 2.1, 2.7], -0.16);
        panel(&mut m[23], [s * 7., 95., 11.7], [2.3, 6.9, 2.1], 0.);
    }
    panel(&mut m[2], [0., 123., -14.4], [28., 30., 6.5], 0.);
    for x in [-8., 0., 8.] {
        panel(&mut m[22], [x, 117., 16.], [7.4, 15., 5.2], 0.06);
        panel(&mut m[23], [x, 122., 18.], [7.45, 3.4, 1.84], 0.);
        panel(&mut m[23], [x, 117., 18.5], [1.65, 7., 1.], 0.);
        panel(&mut m[22], [x, 124., -18.], [6., 20., 3.], 0.);
    }
    for y in [127., 130., 133.] {
        panel(&mut m[22], [0., y, 16.], [18., 1.45, 1.38], 0.);
    }
    panel(&mut m[23], [0., 95., 13.2], [8., 5.5, 1.8], 0.);
}

fn limbs(m: &mut [Mesh; 24], i: usize) {
    let s = if i == 0 { -1. } else { 1. };
    let x = s * 11.5;
    let shoulder = [s * 21., 139., 1.];
    let elbow = if i == 0 {
        [-20., 120., 23.]
    } else {
        [27., 117., 8.]
    };
    let hand = if i == 0 {
        [5., 139.1, 53.]
    } else {
        [8., 136.2, 31.]
    };
    let direction = sub(hand, elbow);
    let wrist = add(elbow, scale(direction, 0.86));
    limb(
        &mut m[6 + i],
        shoulder,
        elbow,
        &[
            [-0.28, 2.],
            [-0.18, 6.6],
            [0.02, 8.1],
            [0.29, 7.5],
            [0.35, 7.9],
            [0.42, 7.07],
            [0.54, 7.35],
            [0.58, 7.83],
            [0.68, 6.75],
            [0.73, 7.6],
            [0.86, 7.5],
            [0.89, 6.8],
        ],
    );
    limb(
        &mut m[8 + i],
        add(elbow, scale(sub(shoulder, elbow), 0.2)),
        elbow,
        &[[0., 5.2], [1.3, 4.8]],
    );
    limb(
        &mut m[8 + i],
        elbow,
        wrist,
        &[
            [-0.08, 3.4],
            [0.08, 5.03],
            [0.34, 5.48],
            [0.58, 4.24],
            [1., 3.3],
        ],
    );
    limb(
        &mut m[10 + i],
        wrist,
        hand,
        &[
            [-0.46, 4.54],
            [-0.11, 4.7],
            [0.02, 3.89],
            [0.86, 3.7],
            [1.25, 3.5],
        ],
    );
    egg(&mut m[10 + i], hand, [4., 3.9, 4.4]);
    for finger in 0..4 {
        let d = finger as f32 * 1.66 - 2.45;
        let p = if i == 0 {
            [8.86, 140.2, 53. + d]
        } else {
            [7.2, 136.3 + d, 33.83]
        };
        rod(
            &mut m[10 + i],
            p,
            add(
                p,
                if i == 0 {
                    [0.46, 3.34, 0.]
                } else {
                    [-3.8, 0., 0.]
                },
            ),
            0.87,
        );
    }
    egg(&mut m[8 + i], elbow, [4.8, 5., 4.8]);
    // 大腿外侧有口袋，膝上和靴筒上方收口。左右脚错步，保持脚底在地面。
    let z = -s * 3.2;
    form(
        &mut m[14 + i],
        &[
            [44., 6.7, 7.5, x, z + 2.],
            [53., 8.3, 9., x, z + 2.],
            [56., 7.9, 8.6, x, z + 1.],
            [58., 8.78, 9.4, x, z + 1.],
            [63., 8.38, 9.1, x, z + 0.4],
            [78., 10., 11., x * 0.87, z],
            [89., 10.35, 12.1, x * 0.76, 0.],
            [96., 8., 10., x * 0.72, -0.7],
        ],
    );
    panel(&mut m[14 + i], [s * 19.8, 72., z], [3.33, 16.1, 12.], 0.);
    panel(&mut m[14 + i], [s * 20.8, 78., z], [2.18, 4.2, 12.4], 0.);
    form(
        &mut m[16 + i],
        &[
            [13., 6.5, 7., x * 1.28, z - 1.],
            [18., 7.17, 8., x * 1.27, z - 1.],
            [20., 6.52, 7., x * 1.25, z - 1.],
            [22., 7.43, 8.24, x * 1.25, z - 1.],
            [24., 6.7, 7., x * 1.24, z - 1.],
            [32., 7.88, 8.77, x * 1.21, z],
            [40., 7.69, 8.24, x * 1.13, z + 1.],
            [47., 7., 7.8, x, z + 2.],
            [50., 6.6, 7., x, z + 2.],
        ],
    );
    let foot = x * 1.28;
    form(
        &mut m[18 + i],
        &[
            [0., 6.5, 14.5, foot, z + 5.2],
            [2.8, 6.72, 14.86, foot, z + 5.2],
            [3., 6.4, 14.25, foot, z + 5.2],
            [5.9, 6.33, 13.84, foot, z + 5.1],
            [8.15, 6.4, 10.96, foot, z + 3.5],
            [11., 6.4, 7.61, foot, z],
            [16., 6.88, 8.07, foot, z],
            [17., 7.05, 7.8, foot, z],
        ],
    );
    egg(&mut m[20 + i], [x, 47., z + 8.4], [6.67, 8.67, 3.37]);
    for y in [42., 51.] {
        form(
            &mut m[20 + i],
            &[
                [y - 1.35, 8.3, 9.2, x, z + 2.],
                [y + 1.35, 8.3, 9.2, x, z + 2.],
            ],
        );
    }
}

// 机匣与枪管共享一槽，枪托、握把与护木为另一槽；不同枪长只改变实体枪口端点。
fn barrel_end(kind: &str) -> f32 {
    match kind {
        "sentinel-ak47" => 98.,
        "sentinel-rail" => 117.,
        "sentinel-mp5" => 70.,
        _ => 82.,
    }
}
pub(super) fn tip(kind: &str) -> V {
    [0.07, 1.425, barrel_end(kind) * 0.01]
}

fn rifle(kind: &str) -> (Mesh, Mesh) {
    let (mut furniture, mut metal) = (Mesh::default(), Mesh::default());
    let ak = kind == "sentinel-ak47";
    let short = kind == "sentinel-mp5";
    let scoped = kind == "sentinel-rail";
    let end = barrel_end(kind);
    let front = if short {
        59.
    } else if ak {
        68.
    } else {
        73.
    };
    panel(&mut furniture, [7., 141., 19.], [4.8, 6.6, 23.], -0.12);
    panel(&mut metal, [7., 139.8, 10.], [5.1, 10.9, 2.], -0.12);
    panel(&mut furniture, [7., 135.8, 30.], [3.92, 12.5, 5.5], 0.29);
    panel(
        &mut furniture,
        [7., 142., (front + 46.) / 2.],
        [5.6, 6., front - 46.],
        0.,
    );
    panel(&mut metal, [7., 142.2, 37.], [4.92, 7.85, 22.], 0.);
    rod(&mut metal, [7., 145., 25.], [7., 145., 46.], 2.13);
    rod(
        &mut metal,
        [7., 142.5, 45.],
        [7., 142.5, end],
        if scoped { 1.64 } else { 1.05 },
    );
    rod(&mut metal, [7., 142.5, end - 4.], [7., 142.5, end], 1.73);
    panel(&mut metal, [7., 146., end - 7.], [1.2, 8.2, 2.1], 0.);
    panel(&mut metal, [7., 147.7, 32.], [3.8, 2.6, 4.2], 0.);
    for i in 0..4 {
        let k = i as f32;
        let z = if ak {
            41. + k * k * 0.73
        } else {
            41. + k * 0.44
        };
        let step = if scoped { 2.12 } else { 4.4 };
        panel(
            &mut metal,
            [7., 138. - k * step, z],
            [3.78, step + 1.35, if short { 4.13 } else { 7.38 }],
            if ak { -0.18 - k * 0.18 } else { -0.11 },
        );
    }
    if scoped {
        rod(&mut metal, [7., 151., 22.], [7., 151., 57.], 2.26);
        rod(&mut metal, [7., 151., 49.], [7., 151., 58.], 3.4);
        panel(&mut metal, [7., 148., 40.], [4., 4.8, 8.], 0.);
    } else if ak {
        rod(&mut metal, [7., 145.8, 46.], [7., 145.8, 74.], 1.24);
        panel(&mut metal, [7., 144., 72.], [2.7, 4., 3.6], 0.);
        // 护木散热开槽、枪托侧面的深色嵌线与机匣共用绘制槽。
        for side in [-1., 1.] {
            for (h, k) in [(0., 0.094), (1.3, 0.121), (-0.77, 0.064)] {
                let x = 7. + side * 2.39;
                rod(&mut metal, [x, 140.25 + h, 13.], [x, 140.7 + h, 19.], k);
                rod(&mut metal, [x, 140.7 + h, 19.], [x, 141.83 + h, 25.], k);
            }
        }
        for idx in 0..6 {
            panel(
                &mut metal,
                [7., 143.8, 54. + idx as f32 * 2.2],
                [5.75, 1.3, 0.68],
                -0.3,
            );
        }
    } else if short {
        for i in 0..9 {
            panel(
                &mut metal,
                [7., 142., 48. + i as f32 * 1.26],
                [5.79, 6.32, 0.52],
                0.,
            );
        }
    } else {
        panel(&mut metal, [7., 147., 48.], [6., 3.3, 26.], 0.);
        rod(&mut metal, [7., 142.5, 68.], [7., 142.5, end - 4.], 2.4);
    }
    (furniture, metal)
}

pub(super) fn equip(objects: &mut [Object], label: &str) {
    if objects[0].kind != "sentinel-human"
        || !matches!(
            objects[13].kind.as_str(),
            "sentinel-mp5" | "sentinel-rail" | "sentinel-ak47" | "sentinel-pulse"
        )
        || !objects.iter().all(|o| o.id == objects[0].id)
    {
        return;
    }
    let kind = match label {
        "ak47" | "ak-47" => "sentinel-ak47",
        "rail" => "sentinel-rail",
        "mp5" => "sentinel-mp5",
        _ => "sentinel-pulse",
    };
    if objects[13].kind == kind {
        return;
    }
    let (grip, steel) = rifle(kind);
    objects[12].shape = scene::Shape::Solid { mesh: grip };
    objects[13].shape = scene::Shape::Solid { mesh: steel };
    objects[13].kind = kind.into();
    objects[12].color = furniture(kind);
}

fn furniture(kind: &str) -> V {
    match kind {
        "sentinel-ak47" => [0.64, 0.325, 0.126],
        "sentinel-mp5" => [0.156, 0.172, 0.18],
        "sentinel-rail" => [0.42, 0.355, 0.256],
        _ => [0.32, 0.35, 0.36],
    }
}

fn paint(outfit: Outfit, index: usize, gun: &str, tone: u8) -> V {
    let cloth = outfit.cloth.color();
    let plate = outfit.plate.color();
    match index {
        0 | 6 | 7 => cloth,
        1 | 10 | 11 | 18 | 19 => [0.115, 0.091, 0.076],
        2 => add(scale(plate, 0.76), [0.112, 0.109, 0.096]),
        3 | 8 | 9 => match tone % 3 {
            0 => [0.734, 0.515, 0.369],
            1 => [0.622, 0.396, 0.27],
            _ => [0.803, 0.59, 0.446],
        },
        4 => [0.117, 0.098, 0.085],
        5 => [0.795, 0.727, 0.649],
        12 => furniture(gun),
        13 => [0.156, 0.167, 0.179],
        14..=17 => add(scale(cloth, 0.58), [0.062, 0.054, 0.041]),
        20 | 21 => scale(cloth, 0.42),
        22 => add(scale(plate, 0.51), [0.084, 0.073, 0.063]),
        _ => [0.438, 0.391, 0.287],
    }
}

// 相邻骨用同一角色绑定空间。只存部件真正触及的关节，刚性附件仍走原路径。
fn shape(slot: usize, mesh: Mesh) -> scene::Shape {
    use crate::viewport::skinning::{Influence, SkinInstance};
    if matches!(slot, 3..=11) {
        return anatomy::shape(slot, mesh);
    }
    if slot == 0 {
        // 战术衫前两圈依次为下摆和腰部锚点。上端跟胸，下端跟胯，衣摆骨只作用于自由边。
        let hem = Hem::bind(
            std::array::from_fn(|i| mesh.positions[i]),
            std::array::from_fn(|i| mesh.positions[HEM_COUNT + i]),
        )
        .expect("内置衣摆绑定");
        let influences = mesh
            .positions
            .iter()
            .enumerate()
            .map(|(i, p)| {
                if i < HEM_COUNT {
                    Influence {
                        joints: [(2 + i) as u8, 0, 0, 0],
                        weights: [1., 0., 0., 0.],
                    }
                } else {
                    let t = ease((p[1] + CHEST[1] - 0.95) / 0.17);
                    Influence {
                        joints: [0, 1, 0, 0],
                        weights: [t, 1. - t, 0., 0.],
                    }
                }
            })
            .collect();
        let mut skin = SkinInstance::bind(mesh, influences, (0..HEM_COUNT + 2).collect())
            .expect("战术衫骨骼绑定");
        skin.hem = Some(Box::new(hem));
        return scene::Shape::Skinned {
            skin: Box::new(skin),
        };
    }
    if matches!(slot, 12 | 13) {
        // 两个武器槽可在出生后按实例换装。
        return scene::Shape::Solid { mesh };
    }
    if !matches!(slot, 14..=19) {
        return scene::Shape::Shared {
            bounds: scene::mesh_bounds(&mesh),
            mesh: std::sync::Arc::new(mesh),
        };
    }
    let mut bones = vec![slot];
    let mut influences = Vec::with_capacity(mesh.positions.len());
    for &p in &mesh.positions {
        let (other, w) = super::blend_weights::influence(slot, p).unwrap_or((slot, 0.));
        let second = bones.iter().position(|&j| j == other).unwrap_or_else(|| {
            bones.push(other);
            bones.len() - 1
        });
        influences.push(Influence {
            joints: [0, second as u8, 0, 0],
            weights: [1. - w, w, 0., 0.],
        });
    }
    let skin = SkinInstance::bind(mesh, influences, bones).expect("内置人物绑定必须符合蒙皮限制");
    scene::Shape::Skinned {
        skin: Box::new(skin),
    }
}

#[path = "detail.rs"]
mod detail;
#[path = "residency.rs"]
pub(in crate::viewport::fps) mod residency;

pub(super) fn spawn(scene: &mut scene::Scene, id: &str, outfit: Outfit) -> usize {
    let first = scene.objects.len();
    let tone = id.bytes().last().unwrap_or(0);
    for (i, shape) in residency::initial().into_iter().enumerate() {
        let kind = match i {
            3 | 8 | 9 => "sentinel-skin",
            4 => "sentinel-hood",
            5 => "sentinel-eye",
            2 | 20 | 21 | 23 => "sentinel-gear",
            13 => "sentinel-mp5",
            _ => "sentinel-human",
        };
        scene.objects.push(Object {
            id: id.to_owned(),
            name: String::new(),
            kind: kind.into(),
            color: paint(outfit, i, "sentinel-mp5", tone),
            world: Mat4::translation(if i == 0 { CHEST } else { [0.; 3] }),
            pickable: true,
            shape,
        });
    }
    first
}

// 坐标为米，沿用出生时的网格绑定点。每次只解四条两段运动链，不改脚底物理位置。
const HIP: V = [0., 0.91, 0.];
const Y: V = [0., 1., 0.];
const Z: V = [0., 0., 1.];
fn ease(t: f32) -> f32 {
    let a = t.clamp(0., 1.);
    a * a * (3. - 2. * a)
}
fn mix(a: V, b: V, t: f32) -> V {
    add(a, scale(sub(b, a), t))
}
fn turn(p: V, axis: V, angle: f32) -> Mat4 {
    Mat4::translation(p)
        * Quat::from_axis_angle(axis, angle).to_mat4()
        * Mat4::translation(scale(p, -1.))
}

// 肩/髋和腕/踝两个端点已知，用余弦定理求肘或膝。极点指定弯曲侧，避免横移、回身时翻膝。
// 关节超出可达范围时只顺骨轴补齐差值，手仍在握把上，脚仍落在支撑点。
fn solve(bind: [V; 3], from: V, to: V, pole: V) -> [Mat4; 2] {
    fn bone(a: V, b: V, p: V, q: V) -> Mat4 {
        let src = sub(b, a);
        let dst = sub(q, p);
        let rot = Quat::between(src, dst);
        let k = math::length(dst) / math::length(src);
        let axis = Quat::between(Y, src);
        Mat4::translation(p)
            * rot.mul(axis).to_mat4()
            * Mat4::scaling([1., k.clamp(0.87, 1.16), 1.])
            * axis.conjugate().to_mat4()
            * Mat4::translation(scale(a, -1.))
    }
    let [a, b, c] = bind;
    let l1 = math::length(sub(b, a));
    let l2 = math::length(sub(c, b));
    let axis = math::normalize(sub(to, from)).unwrap_or(Z);
    let d = math::length(sub(to, from)).clamp((l1 - l2).abs() + 0.002, l1 + l2 - 0.0008);
    let along = (l1 * l1 + d * d - l2 * l2) / (2. * d);
    let height = (l1 * l1 - along * along).max(0.).sqrt();
    let bend = math::normalize(sub(pole, scale(axis, math::dot(axis, pole)))).unwrap_or(Z);
    let joint = add(from, add(scale(axis, along), scale(bend, height)));
    [bone(a, b, from, joint), bone(c, b, to, joint)]
}

#[derive(Clone, Copy)]
struct Step {
    offset: f32,
    lift: f32,
    pitch: f32,
}
impl Step {
    fn at(phase: f32, frequency: f32) -> Self {
        use std::f32::consts::{PI, TAU};
        let p = phase.rem_euclid(TAU);
        let swing = ((p - PI) / PI).max(0.);
        let (up, roll) = (PI * swing).sin_cos();
        // 以真实路程驱动相位。前半程鞋底相对躯干后移和角色前进等长，
        // 后半程先抬跟再摆腿，落地速度与支撑相衔接。
        Self {
            offset: (PI * 0.5 - p + TAU * ease(swing)) / frequency,
            lift: up * up,
            pitch: 0.57 * up * up * roll,
        }
    }
    fn blend(self, other: Self, t: f32) -> Self {
        Self {
            offset: self.offset + (other.offset - self.offset) * t,
            lift: self.lift + (other.lift - self.lift) * t,
            pitch: self.pitch + (other.pitch - self.pitch) * t,
        }
    }
}

fn leg_bind(i: usize) -> [V; 3] {
    let s = if i == 0 { -1. } else { 1. };
    [
        [s * 0.095, 0.91, 0.],
        [s * 0.115, 0.47, 0.02 - s * 0.032],
        [s * 0.1472, 0.13, -s * 0.032],
    ]
}
struct Stride {
    legs: [Mat4; 6],
    belt: Mat4,
    torso: Mat4,
    swing: f32,
}
fn stride(
    s: &Pose,
    face: Quat,
    motion: f32,
    injury: [f32; 2],
    buckle: f32,
    crouch: f32,
    captured: Option<[[f32; 3]; 2]>,
) -> Stride {
    let travel = face.conjugate().rotate(s.travel);
    let dir = math::normalize([travel[0], 0., travel[2]]).unwrap_or(Z);
    // 接近正侧移时迈小步，加倍踏频，双脚分开，避免一米大跨步时腿部交叉。
    let side_mix = ease((dir[0].abs() - 0.52) / 0.36);
    // 行进方向已由固定步限速；转身时把支撑脚的朝向和侧向锚点留在行进轴，
    // 避免视线转动直接让脚绕骨盆滑行。侧移/倒走保持原本分腿，且不改变世界位移。
    let facing_travel = if dir[2] >= 0. {
        dir[0].atan2(dir[2])
    } else {
        (-dir[0]).atan2(-dir[2])
    };
    let foot_turn = facing_travel * motion * (1. - side_mix);
    let cycle = std::f32::consts::PI;
    let mut steps = [0., cycle].map(|shift| {
        Step::at(s.phase + shift, 5.).blend(Step::at(2. * s.phase + shift, 10.), side_mix)
    });
    let shared = steps[0].lift.min(steps[1].lift);
    let mut legs = [Mat4::IDENTITY; 6];
    let mut drop = crouch + 0.02 * motion + 0.23 * buckle + 0.113 * injury[0].max(injury[1]);
    let mut swing = 0.;
    for i in 0..2 {
        let side = if i == 0 { -1. } else { 1. };
        let ankle = leg_bind(i)[2];
        let step = &mut steps[i];
        step.lift -= shared;
        // 动捕提供步幅与抬脚高度，原两段 IK 继续约束脚底和膝关节，侧移保留原交叉保护。
        if let Some(feet) = captured {
            // 支撑脚由真实路程反向补偿。仅摆动中段跟随动捕，起落点的校正量和斜率都为零。
            let w = (1. - side_mix) * 0.86 * step.lift;
            step.offset += (feet[i][0] - step.offset) * w;
            step.lift += ((feet[i][1] / 0.109).min(1.3) - step.lift) * w;
            step.pitch += (feet[i][2] - step.pitch) * w;
        }
        let dz = step.offset * motion;
        let pitch = step.pitch * motion * dir[2];
        // 前进脚掌先离地，退行先抬脚尖；只给摆动脚增加离地净空。
        let roll = if pitch > 0. {
            0.197 * pitch.sin()
        } else {
            -0.093 * pitch.sin()
        };
        let move_by = add(
            scale(dir, dz),
            [
                side * motion * (0.019 + 0.086 * side_mix),
                roll + motion * (0.109 - 0.04 * side_mix) * step.lift,
                -side * motion * side_mix * 0.046,
            ],
        );
        let sole = [ankle[0], 0., ankle[2]];
        let foot = Mat4::translation(move_by)
            * turn(HIP, Y, foot_turn)
            * turn(sole, Y, motion * (0.18 * dir[0] + side * 0.08))
            * around(sole, pitch);
        legs[4 + i] = foot;
        swing += side * dz * (1.45 + side_mix * 1.45);
    }
    let weight = (steps[0].lift - steps[1].lift) * motion;
    let sway = 0.034 * weight;
    let hips = turn(HIP, Y, -0.145 * swing * dir[2] + 0.23 * dir[0] * motion)
        * turn(HIP, Z, 0.037 * weight + 0.088 * (injury[1] - injury[0]));
    // 以转髋、侧倾、横向承重后的真实髋点计算两腿可达高度。两侧共用下沉量，
    // 保留支撑脚位置，避免横移或单侧受击时用拉长小腿补足距离。
    for i in 0..2 {
        let [hip, knee, ankle] = leg_bind(i);
        let origin = add(hips.transform_point(hip), [sway, 0., 0.]);
        let delta = sub(origin, legs[4 + i].transform_point(ankle));
        let reach = math::length(sub(knee, hip)) + math::length(sub(ankle, knee)) - 0.002 * motion;
        let vertical = (reach * reach - delta[0] * delta[0] - delta[2] * delta[2])
            .max(0.)
            .sqrt();
        drop = drop.max(delta[1] - vertical);
    }
    let load = Mat4::translation([sway, -drop, 0.]);
    let belt = load * hips;
    for i in 0..2 {
        let side = if i == 0 { -1. } else { 1. };
        let bind = leg_bind(i);
        let knee_forward = [
            0.23 * side + 0.34 * motion * dir[0] + 0.31 * side * injury[i],
            0.,
            1.,
        ];
        let [femur, shin] = solve(
            bind,
            belt.transform_point(bind[0]),
            legs[4 + i].transform_point(bind[2]),
            knee_forward,
        );
        legs[i] = femur;
        legs[2 + i] = shin;
    }
    // 负重侧髋部与肩线逆相，瞄准时上身稳定。相位只来自动画输入，绝不反推角色位移。
    let steady = 1. - 0.77 * s.aim_blend.clamp(0., 1.);
    let torso = load
        * turn(HIP, Y, 0.125 * swing * steady)
        * turn(HIP, Z, -0.041 * weight - 0.058 * motion * dir[0])
        * around(HIP, motion * (0.085 + 0.058 * dir[2]));
    Stride {
        legs,
        belt,
        torso,
        swing,
    }
}

// 抬臂、向后引手、越肩挥臂、向前随动、回握。0.5 对应逻辑投出帧，回程不重复创建道具。
pub(super) const PALM: V = [0.08, 1.362, 0.31];
pub(super) fn throw_target(t: f32, grip: V) -> V {
    let start = [0.395, 1.60, -0.185];
    let end = [0.093, 1.415, 0.511];
    if t < 0.28 {
        let q = ease(t / 0.28);
        let mut v = mix(grip, start, q);
        v[0] += 0.157 * (std::f32::consts::PI * q).sin();
        v
    } else if t < 0.72 {
        let q = ease((t - 0.28) / 0.44);
        let mut v = mix(start, end, q);
        v[1] += 0.315 * (std::f32::consts::PI * q).sin();
        v
    } else {
        mix(end, grip, ease((t - 0.72) / 0.28))
    }
}

fn arm_bind(i: usize) -> [V; 3] {
    if i == 0 {
        [[-0.21, 1.39, 0.01], [-0.2, 1.20, 0.23], [0.05, 1.391, 0.53]]
    } else {
        [[0.21, 1.39, 0.01], [0.27, 1.17, 0.08], PALM]
    }
}
fn reach(upper: Mat4, carry: Mat4, s: &Pose, hurt: [f32; 2], active: f32, flare: f32) -> [Mat4; 6] {
    let mut arms = [Mat4::IDENTITY; 6];
    let toss = s.throwing.clamp(0., 1.);
    let throwing = ease(toss / 0.28) * ease((1. - toss) / 0.28) * active;
    for i in 0..2 {
        let side = if i == 0 { -1. } else { 1. };
        let [shoulder, elbow, hand] = arm_bind(i);
        // 受击只改变肘部弯曲方向和整枪姿态。手掌始终取同一握把的变换，
        // 仅投掷手出手或人物倒地时允许脱离。
        let grip = carry;
        let mut palm = grip.transform_point(hand);
        let mut throw = 0.;
        if i == 1 && toss > 0. {
            throw = throwing;
            palm = mix(palm, throw_target(toss, palm), active);
        }
        // 失去支撑后松开握把，两手分别沿躯干两侧落下，避免整个人仰面仍举枪。
        let loose = ease((1. - active - 0.15) / 0.68);
        let relaxed = if i == 0 {
            [-0.56, 1.04, -0.065]
        } else {
            [0.34, 0.94, -0.07]
        };
        palm = mix(palm, relaxed, loose);
        let joint = upper.transform_point(shoulder);
        let pole = mix(
            [
                side * (0.66 + 0.78 * throw + flare * 4. + 0.46 * hurt[i]),
                -1. + 0.7 * throw + 0.32 * hurt[i],
                -0.47 - 0.19 * hurt[i],
            ],
            [side, -0.23, 0.15],
            loose,
        );
        let [sleeve, forearm] = solve([shoulder, elbow, hand], joint, palm, pole);
        arms[i] = sleeve;
        arms[2 + i] = forearm;
        arms[4 + i] = Mat4::translation(sub(palm, grip.transform_point(hand)))
            * around(grip.transform_point(hand), -0.95 * throw + 0.83 * loose)
            * grip;
    }
    arms
}

pub(super) fn pose(objects: &mut [Object], s: Pose) {
    posed(objects, s, None)
}
pub(super) fn posed(objects: &mut [Object], s: Pose, actor: Option<&actor::Actor>) {
    let to = sub(s.player, s.at);
    let yaw = to[0].atan2(to[2]);
    let face = Quat::from_axis_angle(Y, yaw);
    let age = s.down_at.map_or(0., |t| s.tick.saturating_sub(t) as f32);
    // 先屈膝失去支撑，再向后侧翻倒。着地之后取消所有呼吸、后坐和搜索偏移。
    let fall = ease(age / super::SETTLE_TICKS as f32);
    let buckle = ease(age / 11.) * (1. - ease((age - 11.) / 18.));
    let active = 1. - fall;
    let hit = |zone: Zone| {
        let Some(r) = s.reaction.filter(|r| r.zone == zone && r.tick <= s.tick) else {
            return 0.;
        };
        let life = if r.heavy { 18 } else { 13 };
        super::reaction_power(r, s.tick, life) * active
    };
    let motion = s.motion.clamp(0., 1.) * active;
    let style = actor
        .map(|a| movement_library::sample(a.style, s.phase, motion, s.aim_blend, s.tick))
        .unwrap_or_default();
    let gait = actor.and_then(|a| a.gait(&s));
    let body = stride(
        &s,
        face,
        motion,
        [hit(Zone::LeftLeg), hit(Zone::RightLeg)],
        buckle,
        style.crouch * active,
        gait.map(|frame| frame.feet),
    );
    let root = Mat4::from_trs(
        add(s.at, face.rotate([0., 0.155 * fall, -0.085 * buckle])),
        face,
        [1.; 3],
    ) * around([0.; 3], -1.56 * fall)
        * turn(HIP, Z, 0.16 * fall);
    let aim = ease(s.aim_blend) * active;
    let toss = s.throwing.clamp(0., 1.);
    let casting = ease(toss / 0.26) * ease((1. - toss) / 0.28) * active;
    let recoil = ease((s.flash_until.saturating_sub(s.tick) as f32 / 8.).min(1.)) * active;
    // 路程相位驱动真实胸肩和颈部的局部旋转，避开根位移。瞄准、击发和投掷
    // 按各自包络接管上身，步态仍继续。受击与持枪 IK 在这层之后统一求解。
    let influence = ease(motion) * (1. - aim) * (1. - casting) * (1. - recoil);
    let layer = |pivot, axis| turn(pivot, axis, math::length(axis) * influence);
    let (spine, neck) = match gait {
        Some(frame) if influence > 0. => (
            layer([0., 1.12, 0.], frame.spine),
            layer([0., 1.50, 0.], frame.neck),
        ),
        _ => (Mat4::IDENTITY, Mat4::IDENTITY),
    };
    // 模拟时钟先取模再转 f32，长时间试玩仍能连续呼吸而不受浮点精度损失。
    let breath = ((s.tick % 196) as f32 * std::f32::consts::TAU / 196.).sin()
        * 0.012 * (1. - motion) * active;
    let windup = casting * (0.37 - 0.72 * ease((toss - 0.32) / 0.30));
    let upper = body.torso
        * turn(HIP, Z, style.torso_roll * active)
        * around(HIP, style.torso_pitch * active)
        * spine
        * turn(HIP, Y, windup)
        * around(HIP, breath - 0.26 * hit(Zone::Torso) + 0.32 * buckle);
    let look = ((s.tick % 150) as f32 * std::f32::consts::TAU / 150.).sin()
        * 0.185 * (1. - aim) * active * (1. - casting);
    let head = upper
        * neck
        * turn(
            [0., 1.50, 0.],
            Y,
            look - 0.72 * windup + style.head_yaw * active,
        )
        * around(
            [0., 1.50, 0.],
            -0.46 * hit(Zone::Head) + 0.088 * aim - 0.041 * motion - 0.12 * casting + 0.17 * buckle,
        );
    let aim_pitch = (1.425 - to[1]).atan2(to[0].hypot(to[2])).clamp(-0.42, 0.41);
    let pitch = (0.314 + 0.064 * body.swing) * (1. - aim) + aim_pitch * aim;
    // 枪托带动两只手的目标。左右臂受击引起反向偏转，投掷回握也以同一把枪为准。
    let arm_hits = [hit(Zone::LeftArm), hit(Zone::RightArm)];
    let flinch = 0.081 * (arm_hits[0] - arm_hits[1]);
    let carry = upper
        * turn(SHOULDER, Y, -0.45 * casting + flinch)
        * around(
            SHOULDER,
            pitch - 0.125 * recoil - 0.19 * hit(Zone::Weapon) + 0.51 * casting + 0.49 * fall,
        )
        * Mat4::translation([0., 0., -0.031 * recoil]);
    let arms = reach(
        upper,
        carry,
        &s,
        arm_hits,
        active,
        style.elbow_flare * active,
    );
    // 枪由肩侧滑脱并翻平。它仍用原来的两个槽，既不增加碰撞体，也不产生可拾取物。
    let drop = ease((age - 6.) / 23.);
    let weapon = if drop > 0. {
        let slide = Mat4::translation(scale([0.43, -0.10, -0.184], drop));
        slide
            * turn(SHOULDER, Z, 0.31 * drop)
            * around(SHOULDER, (std::f32::consts::FRAC_PI_2 - 0.804) * drop)
            * carry
            * turn(SHOULDER, Z, std::f32::consts::FRAC_PI_2 * drop)
    } else {
        carry
    };
    let tone = objects[0].id.bytes().last().unwrap_or(0);
    let wood = furniture(&objects[13].kind);
    // 槽 0 网格的局部原点是胸口，蒙皮参考骨必须用去掉这段偏移的上身。
    let joints: [Mat4; 24] = std::array::from_fn(|i| match i {
        0 => upper,
        1 => body.belt,
        3..=5 => head,
        6..=11 => arms[i - 6],
        12 | 13 => weapon,
        14..=19 => body.legs[i - 14],
        20 | 21 => body.legs[2 + i % 2],
        _ => upper,
    });
    for (i, o) in objects.iter_mut().enumerate() {
        if let Some(model) = actor.and_then(|a| a.body.as_ref()) {
            model.deform(o, i, root, &joints)
        } else {
            deform(o, i, s, root, &joints)
        }
        o.pickable = s.down_at.is_none() && !matches!(o.shape, scene::Shape::Wire { .. });
        let base = if i == 12 {
            wood
        } else {
            paint(s.outfit, i, "", tone)
        };
        let flash = zone(i).map_or(0., hit) * 0.41;
        o.color = if !o.pickable {
            scale(base, 0.61)
        } else {
            add(scale(base, 1. - flash), scale([0.93, 0.49, 0.24], flash))
        };
    }
}

#[path = "motion_body.rs"]
pub(in crate::viewport) mod motion_body;
/// 战斗与动捕共用关节变形，避免两个入口出现不同的接缝、衣摆或局部原点。
fn deform(o: &mut Object, i: usize, s: Pose, root: Mat4, joints: &[Mat4; 24]) {
    let joint = joints[i];
    if let scene::Shape::Skinned { skin } = &mut o.shape {
        if matches!(i, 3..=11) {
            anatomy::pose(skin, i, s, root, joints);
        } else if i == 0 {
            // 衣摆骨以胸口为绑定原点，物理解算参考系随腰带移动；上衣不带动枪、护甲或骨架。
            let chest = Mat4::translation(CHEST);
            let waist = joints[1] * chest;
            if let Some(inverse) = (joints[0] * chest).inverse()
                && let Some(hem) = skin.hem.as_mut()
                && let Some(drape) = hem.step(s.tick, root * waist)
            {
                let rel = inverse * waist;
                let ok = skin.update(|j| match j {
                    0 => Mat4::IDENTITY,
                    1 => rel,
                    _ => rel * drape[j - 2],
                });
                debug_assert!(ok, "衣摆矩阵必须有效");
            }
        } else if let Some(inverse) = joint.inverse() {
            // 主骨保持单位阵，局部形变只来自邻骨，不能重复乘角色位移和朝向。
            let ok = skin.update(|j| {
                if j == i {
                    Mat4::IDENTITY
                } else {
                    inverse * joints[j]
                }
            });
            debug_assert!(ok, "人体关节不得退化");
        }
    }
    o.world = if i == 0 {
        root * joint * Mat4::translation(CHEST)
    } else {
        root * joint
    };
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state(outfit: Outfit) -> Pose {
        Pose {
            at: [0.; 3],
            player: [0., 1.55, 6.],
            travel: [0.; 3],
            throwing: 0.,
            aim_blend: 1.,
            phase: 0.,
            motion: 0.,
            tick: 0,
            flash_until: 0,
            hurt_until: 0,
            down_at: None,
            aiming: true,
            reaction: None,
            outfit,
        }
    }

    #[test]
    fn humanoid_keeps_layout_and_pickable_chest() {
        for uniform in ["human_urban", "human_desert", "human_woodland"] {
            let mut scene = scene::Scene::default();
            let outfit = Outfit::read(&json!({"outfit":uniform,"armor":"black"}));
            let first = super::super::spawn_dressed(&mut scene, "human", outfit);
            assert_eq!(first, 0);
            assert_eq!(scene.objects.len(), 24);
            assert_eq!(scene.objects[0].kind, "sentinel-human");
            super::super::pose(&mut scene, first, state(outfit));
            let mut count = 0;
            for (index, object) in scene.objects.iter().enumerate() {
                assert_eq!(object.id, "human");
                assert!(zone(index).is_some() && object.pickable && object.world.is_finite());
                assert_ne!(object.kind, "sentinel-light");
                let mesh = object.shape.mesh().expect("演员部件必须可拾取");
                assert!(mesh.is_valid() && !mesh.indices.is_empty());
                count += mesh.indices.len() / 3;
            }
            assert!(count < 16000);
            assert_eq!(scene.objects[0].world.transform_point([0.; 3]), CHEST);
        }
    }

    #[test]
    fn waist_motion_changes_shirt_without_deforming_armor() {
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
        let first = spawn(&mut scene, "one", outfit);
        let mut s = state(outfit);
        s.tick = 0;
        super::super::pose(&mut scene, first, s);
        let armor = scene.objects[2].shape.mesh().unwrap().clone();
        let shirt = scene.objects[0].shape.mesh().unwrap().clone();
        s.tick = 1;
        s.at[0] += 0.024;
        s.player[0] += 0.024;
        super::super::pose(&mut scene, first, s);
        let next = scene.objects[0].shape.mesh().unwrap().clone();
        assert!(
            next.positions[..HEM_COUNT]
                .iter()
                .zip(&shirt.positions)
                .any(|(&a, &b)| math::length(sub(a, b)) > 0.005)
        );
        assert_eq!(scene.objects[2].shape.mesh().unwrap(), &armor);
        super::super::pose(&mut scene, first, s);
        assert_eq!(scene.objects[0].shape.mesh().unwrap(), &next);
    }
    #[test]
    fn same_bindings_keep_separate_poses_and_pick_vertices() {
        use std::sync::Arc;
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
        let first = spawn(&mut scene, "one", outfit);
        let other = spawn(&mut scene, "two", outfit);
        let rest = scene.objects[other + 7].shape.mesh().unwrap().clone();
        let mut aim = state(outfit);
        aim.throwing = 0.5;
        super::super::pose(&mut scene, first, aim);
        let mut shared_slots = 0;
        for i in 0..24 {
            let (a, b) = (
                &scene.objects[first + i].shape,
                &scene.objects[other + i].shape,
            );
            match (a, b) {
                (scene::Shape::Skinned { skin: a }, scene::Shape::Skinned { skin: b }) => {
                    assert!(Arc::ptr_eq(&a.bind, &b.bind));
                    shared_slots += 1;
                }
                (scene::Shape::Shared { mesh: a, .. }, scene::Shape::Shared { mesh: b, .. }) => {
                    assert!(Arc::ptr_eq(a, b));
                    shared_slots += 1;
                }
                _ => assert!(matches!(i, 12 | 13)),
            }
        }
        assert_eq!(shared_slots, 22);
        assert_eq!(scene.objects[other + 7].shape.mesh().unwrap(), &rest);
        assert_ne!(scene.objects[first + 7].shape.mesh().unwrap(), &rest);
    }

    #[test]
    fn planted_boot_and_weapon_changes_are_instance_local() {
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
        let first = spawn(&mut scene, "one", outfit);
        let other = spawn(&mut scene, "two", outfit);
        super::super::equip(&mut scene, first + 1, super::super::super::Gun::Rail);
        assert_eq!(scene.objects[14].kind, "sentinel-human");
        super::super::equip(&mut scene, first, super::super::super::Gun::Rail);
        assert_eq!(scene.objects[13].kind, "sentinel-rail");
        assert_eq!(scene.objects[other + 13].kind, "sentinel-mp5");
        for k in 0..16 {
            let mut s = state(outfit);
            s.phase = std::f32::consts::TAU * k as f32 / 16.;
            s.motion = 1.;
            super::super::pose(&mut scene, first, s);
            let mut low = f32::INFINITY;
            for boot in &scene.objects[18..=19] {
                let mesh = boot.shape.mesh().expect("鞋底必须可检查");
                for &p in &mesh.positions {
                    low = low.min(boot.world.transform_point(p)[1]);
                }
            }
            assert!(low.abs() < 0.001);
        }
    }

    #[test]
    fn each_barrel_tracks_aim_and_preserves_hit_regions() {
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&json!({"outfit":"human_desert"}));
        let first = spawn(&mut scene, "test", outfit);
        let mut rest = state(outfit);
        rest.player[1] = 1.425;
        for (gun, extent) in [
            ("mp5", 0.70),
            ("ak47", 0.98),
            ("pulse", 0.82),
            ("rail", 1.17),
        ] {
            equip(&mut scene.objects, gun);
            super::super::pose(&mut scene, first, rest);
            let tip = super::super::muzzle(&scene, first).unwrap();
            assert!((tip[2] - extent).abs() < 1e-5);
            assert_eq!(zone(12), Some(Zone::Weapon));
            assert_eq!(zone(13), Some(Zone::Weapon));
            let mut fired = rest;
            fired.flash_until = rest.tick + 8;
            super::super::pose(&mut scene, first, fired);
            assert!(super::super::muzzle(&scene, first).unwrap()[1] > tip[1]);
        }
        rest.down_at = Some(6);
        super::super::pose(&mut scene, first, rest);
        assert!(scene.objects.iter().all(|o| !o.pickable));
    }

    #[test]
    fn planted_foot_holds_world_position_on_each_axis() {
        let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
        let mut scene = scene::Scene::default();
        spawn(&mut scene, "actor", outfit);
        for (axis, yaw) in [
            ([0., 0., 1.], 0.),
            ([0., 0., -1.], 0.),
            ([1., 0., 0.], 0.),
            ([-1., 0., 0.], 0.),
            ([1., 0., 0.], std::f32::consts::FRAC_PI_2),
        ] {
            let mut s = state(outfit);
            s.travel = axis;
            s.motion = 1.;
            let mut prev = None;
            for k in 1..13 {
                s.phase = k as f32 * 0.11;
                s.at = scale(axis, s.phase / 5.);
                s.player = add(s.at, [yaw.sin() * 5., 1.6, yaw.cos() * 5.]);
                pose(&mut scene.objects, s);
                let sole = scene.objects[18]
                    .world
                    .transform_point([-0.1472, 0., 0.032]);
                assert!(sole[1].abs() < 1e-5);
                if let Some(p) = prev {
                    assert!(math::length(sub(sole, p)) < 0.0001);
                }
                prev = Some(sole);
                let lifted = scene.objects[19]
                    .world
                    .transform_point([0.1472, 0., -0.032]);
                assert!(lifted[1] > 0.);
            }
        }
    }

    #[test]
    fn planted_foot_stays_near_world_anchor_during_aim_turn() {
        let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "actor", outfit);
        let mut s = state(outfit);
        s.travel = [0., 0., 1.];
        s.motion = 1.;
        let mut previous = None;
        // 支撑相位内沿实际路程前进，同时让上身向侧方转动并瞄准。
        for k in 1..=5 {
            let yaw = k as f32 * 0.10;
            s.tick = k;
            s.phase = k as f32 * 0.11;
            s.at = [0., 0., s.phase / 5.];
            s.player = add(s.at, [yaw.sin() * 5., 1.6, yaw.cos() * 5.]);
            s.aim_blend = k as f32 / 5.;
            pose(&mut scene.objects, s);
            let sole = scene.objects[first + 18].world.transform_point([-0.1472, 0., 0.032]);
            assert!(sole[1].abs() < 1e-5);
            if let Some(old) = previous {
                assert!(math::length(sub(sole, old)) < 0.004, "转身时支撑脚漂移: {sole:?} {old:?}");
            }
            previous = Some(sole);
        }
        // 同一姿态跨 LOD 只替换网格，脚底、枪口与命中槽不应改变。
        let planted = previous.unwrap();
        let muzzle = super::super::muzzle(&scene, first).unwrap();
        for distance in [3., 12., 30.] {
            residency::select(&mut scene, first, distance);
            pose(&mut scene.objects, s);
            let sole = scene.objects[first + 18].world.transform_point([-0.1472, 0., 0.032]);
            assert!(math::length(sub(sole, planted)) < 1e-5);
            assert!(math::length(sub(super::super::muzzle(&scene, first).unwrap(), muzzle)) < 1e-5);
            assert!(scene.objects[first..first + 24].iter().all(|o| o.pickable));
        }
    }

    #[test]
    fn moving_fire_hit_and_stop_keep_hands_attached_and_poses_finite() {
        let outfit = Outfit::read(&json!({"outfit":"human_desert"}));
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "actor", outfit);
        let mut s = state(outfit);
        s.travel = [0., 0., 1.];
        let mut previous_tip = None;
        // 起步、边走边开火、躯干受击与收步都走实际姿态、枪口和蒙皮入口。
        for tick in 0..24u64 {
            s.tick = tick;
            s.motion = if tick < 6 { tick as f32 / 6. }
                else if tick < 15 { 1. } else { (24 - tick) as f32 / 9. };
            s.phase = tick.min(15) as f32 * 0.11;
            s.at = [0., 0., s.phase / 5.];
            s.player = add(s.at, [0.4, 1.6, 5.]);
            s.aim_blend = (tick as f32 / 6.).min(1.);
            s.flash_until = if (8..16).contains(&tick) { 16 } else { 0 };
            s.reaction = (tick >= 11).then_some(super::super::Reaction {
                zone: Zone::Torso, tick: 11, heavy: true,
            });
            super::super::pose(&mut scene, first, s);
            let tip = super::super::muzzle(&scene, first).unwrap();
            if let Some(previous) = previous_tip {
                assert!(math::length(sub(tip, previous)) < 0.18);
            }
            previous_tip = Some(tip);
            for (hand_slot, bind) in [(10, arm_bind(0)[2]), (11, PALM)] {
                let hand = scene.objects[first + hand_slot].world.transform_point(bind);
                let grip = scene.objects[first + 12].world.transform_point(bind);
                assert!(math::length(sub(hand, grip)) < 0.001);
            }
            for object in &scene.objects[first..first + 24] {
                assert!(object.world.is_finite() && object.pickable);
            }
        }
    }

    #[test]
    fn turning_hips_preserve_leg_lengths_and_knee_contacts() {
        let mut s = state(Outfit::read(&json!({"outfit":"human_urban"})));
        for travel in [Z, [1., 0., 0.], [-0.68, 0., 0.73], [0.41, 0., -0.91]] {
            s.travel = travel;
            for frame in 0..64 {
                s.phase = frame as f32 * std::f32::consts::TAU / 64.;
                for hurt in [[0., 0.], [0.25, 0.], [0., 0.25]] {
                    let gait = stride(&s, Quat::IDENTITY, 1., hurt, 0., 0., None);
                    for i in 0..2 {
                        let [hip, knee, ankle] = leg_bind(i);
                        let thigh = gait.legs[i];
                        let shin = gait.legs[2 + i];
                        let upper_len = math::length(thigh.transform_dir(sub(knee, hip)));
                        let lower_len = math::length(shin.transform_dir(sub(ankle, knee)));
                        assert!((upper_len - math::length(sub(knee, hip))).abs() < 0.0001);
                        assert!((lower_len - math::length(sub(ankle, knee))).abs() < 0.0001);
                        let joint = sub(thigh.transform_point(knee), shin.transform_point(knee));
                        assert!(math::length(joint) < 0.0001);
                    }
                }
            }
        }
    }

    #[test]
    fn arm_impacts_move_elbows_without_losing_either_grip() {
        let outfit = Outfit::read(&json!({"outfit":"human_urban"}));
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "actor", outfit);
        let mut s = state(outfit);
        s.tick = 22;
        s.motion = 1.;
        s.travel = [0.62, 0., 0.78];
        s.phase = 1.8;
        s.flash_until = 26;
        super::super::pose(&mut scene, first, s);
        let baseline = [6, 7].map(|i| scene.objects[first + i].world);
        let muzzle = super::super::muzzle(&scene, first).unwrap();
        for (side, zone) in [Zone::LeftArm, Zone::RightArm].into_iter().enumerate() {
            s.reaction = Some(super::super::Reaction { zone, tick: 20, heavy: true });
            super::super::pose(&mut scene, first, s);
            let elbow = arm_bind(side)[1];
            let before = baseline[side].transform_point(elbow);
            let after = scene.objects[first + 6 + side].world.transform_point(elbow);
            assert!(math::length(sub(after, before)) > 0.01);
            let tip = super::super::muzzle(&scene, first).unwrap();
            assert!(math::length(sub(tip, muzzle)) > 0.02);
            for i in 0..2 {
                let hand = arm_bind(i)[2];
                let grip = scene.objects[first + 12].world.transform_point(hand);
                for slot in [8 + i, 10 + i] {
                    let palm = scene.objects[first + slot].world.transform_point(hand);
                    assert!(math::length(sub(palm, grip)) < 0.0001);
                }
            }
        }
    }

    #[test]
    fn aim_throw_and_regain_grip_keep_two_bone_chains_attached() {
        let outfit = Outfit::read(&json!({"outfit":"human_woodland"}));
        let mut scene = scene::Scene::default();
        spawn(&mut scene, "operator", outfit);
        let mut s = state(outfit);
        let palm = [0.08, 1.362, 0.31];
        for k in 0..=42 {
            s.throwing = k as f32 / 42.;
            s.aim_blend = 1. - s.throwing;
            pose(&mut scene.objects, s);
            let arm = scene.objects[7].world;
            let lower = scene.objects[9].world;
            let hand = scene.objects[11].world.transform_point(palm);
            let grip = scene.objects[12].world.transform_point(palm);
            let elbow = [0.27, 1.17, 0.08];
            assert!(
                math::length(sub(
                    arm.transform_point(elbow),
                    lower.transform_point(elbow)
                )) < 0.002
            );
            assert!(math::length(sub(lower.transform_point(palm), hand)) < 0.0001);
            if k == 0 || k == 42 {
                assert!(math::length(sub(hand, grip)) < 0.0001);
            }
            if k == 21 {
                assert!(hand[1] > 1.73 && hand[2] > 0.10);
                let release = super::super::throw_origin(s.at, s.player, s.outfit);
                assert!(math::length(sub(hand, release)) < 0.0001);
            }
        }
        s.down_at = Some(1);
        s.tick = 34;
        pose(&mut scene.objects, s);
        let tip = super::super::muzzle(&scene, 0).unwrap();
        let stock = scene.objects[12].world.transform_point(SHOULDER);
        assert!(
            (0.0..0.12).contains(&tip[1]) && (tip[1] - stock[1]).abs() < 0.04,
            "枪没有平放 {tip:?} {stock:?}"
        );
        let hand = scene.objects[11].world.transform_point(PALM);
        assert!(math::length(sub(hand, scene.objects[12].world.transform_point(PALM))) > 0.12);
        let rest: Vec<_> = scene.objects.iter().map(|o| o.world).collect();
        s.tick = 102;
        pose(&mut scene.objects, s);
        for (o, m) in scene.objects.iter().zip(rest) {
            assert!(!o.pickable);
            assert_eq!(o.world, m);
        }
    }
}
