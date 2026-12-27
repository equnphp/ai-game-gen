//! 对话模型只提交有界的造型和表演数据，编译器独占三角化、材质和动画生成。
//! 同一份校验后的源同时喂给预览和 GLB，不解释代码、不解析外部文件。
#[cfg(target_os = "android")]
pub(crate) mod adopt;
mod decode;
mod freeform;
#[cfg(target_os = "android")]
pub(crate) mod gallery;
mod glb;
#[cfg(any(target_os = "android", test))]
pub(crate) mod library;
mod motion;
mod particles;
#[cfg(target_os = "android")]
pub(crate) mod placement;
#[cfg(target_os = "android")]
mod placement_copy;
#[cfg(target_os = "android")]
mod placement_panel;
mod preview;
#[cfg(any(target_os = "android", test))]
pub(crate) mod reference;
#[cfg(target_os = "android")]
pub(crate) mod review;
#[cfg(target_os = "android")]
mod review_copy;
mod revolve;
#[cfg(any(target_os = "android", test))]
pub(crate) mod scene_mesh;
#[cfg(any(gg_android_fps, test))]
pub(crate) mod skin;
mod solids;
#[cfg(any(target_os = "android", test))]
pub(crate) mod stage;
mod storage;
mod surface;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::f32::consts::TAU;

pub const TASK: &str = include_str!("task.txt");
pub const SCHEMA: &str = include_str!("schema.json");
pub fn schema_hash() -> String {
    format!("sha256:{:x}", Sha256::digest(SCHEMA.as_bytes()))
}
pub fn grant_hash(actual: &str) -> String {
    let hash = |data: &[u8]| format!("sha256:{:x}", Sha256::digest(data));
    let bound = format!(
        "gg-model-assembly/1\n{}\n{}\n{}",
        schema_hash(),
        hash(TASK.as_bytes()),
        hash(actual.as_bytes())
    );
    hash(bound.as_bytes())
}
pub fn requested(prompt: &str) -> bool {
    ["3D:", "3D：", "模型:", "模型："]
        .iter()
        .any(|p| prompt.starts_with(p) && !prompt[p.len()..].trim().is_empty())
}

type V = [f32; 3];
type Error = &'static str;
#[derive(Clone, Debug, Default)]
struct Mesh {
    positions: Vec<V>,
    normals: Vec<V>,
    indices: Vec<u32>,
}
#[derive(Clone, Debug, Default)]
struct Material {
    color: V,
    metallic: f32,
    roughness: f32,
    emission: V,
}
#[derive(Clone, Debug, Default)]
struct Part {
    mesh: Mesh,
    material: Material,
}
#[derive(Debug, Clone, Default)]
struct Track {
    part: usize,
    center: V,
    rotations: Vec<[f32; 4]>,
    translations: Vec<V>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    name: String,
    parts: Vec<Form>,
    fx: Vec<Event>,
}
#[derive(Debug, Deserialize, Serialize)]
struct Form(
    Shape,
    String,
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    Finish,
    f32,
    f32,
    f32,
);
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Shape {
    Box,
    Ball,
    Ring,
    Drum,
    Cone,
    Diamond,
    // 字符串基本体保持旧编码；曲面使用闭合的 {"loft":[...]} 节点。
    Loft(Vec<[f32; 6]>),
}
#[derive(Debug, Copy, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Finish {
    Metal,
    Matte,
    Glow,
}
#[derive(Debug, Copy, Clone, Deserialize, Serialize)]
struct Event(Kind, usize, u8);
#[derive(Debug, Copy, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Spin,
    Roll,
    Bob,
    Swing,
    Light,
    Sparks,
    Mist,
}

/// 等比网格是作者空间，中心和尺寸从厘米换成米。变形后的法线须乘逆转置。
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn mul(a: V, k: f32) -> V {
    a.map(|x| x * k)
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> V {
    mul(a, 1. / dot(a, a).sqrt().max(1e-18))
}
fn rotate(mut v: V, g: V) -> V {
    for (axis, degrees) in g.into_iter().enumerate() {
        let (s, c) = degrees.to_radians().sin_cos();
        let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
        (v[i], v[j]) = (v[i] * c - v[j] * s, v[i] * s + v[j] * c);
    }
    v
}
impl Form {
    fn center(&self) -> V {
        mul([self.2, self.3, self.4], 0.01)
    }
    fn size(&self) -> V {
        mul([self.5, self.6, self.7], 0.01)
    }
    fn angles(&self) -> V {
        [self.9, self.10, self.11]
    }
    fn material(&self) -> Result<Material, Error> {
        if self.1.len() != 6 || !self.1.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("MODEL_COLOR");
        }
        let rgb = u32::from_str_radix(&self.1, 16).map_err(|_| "MODEL_COLOR")?;
        let color = [16, 8, 0].map(|bits| {
            let s = ((rgb >> bits) & 255u32) as f32 / 255.;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        });
        let (metallic, roughness, emission) = match self.8 {
            Finish::Metal => (0.82, 0.26, [0.; 3]),
            Finish::Matte => (0.06, 0.55, [0.; 3]),
            Finish::Glow => (0.05, 0.2, color),
        };
        Ok(Material {
            color,
            metallic,
            roughness,
            emission,
        })
    }
    fn build(&self) -> Result<Part, Error> {
        let (size, p, g) = (self.size(), self.center(), self.angles());
        if ![self.5, self.6, self.7]
            .iter()
            .all(|v| (2.0..=500.0).contains(v))
            || ![self.2, self.3, self.4].iter().all(|v| v.abs() <= 1000.)
            || !g.iter().all(|v| v.abs() <= 360.)
        {
            return Err("MODEL_TRANSFORM");
        }
        let material = self.material()?;
        let mut mesh = match &self.0 {
            Shape::Loft(rows) => {
                let mut result = freeform::loft(rows)?;
                // 截面定义相对比例；按实际边界居中后再复用部件的尺寸和动作枢轴。
                let mut min = [f32::INFINITY; 3];
                let mut max = [f32::NEG_INFINITY; 3];
                for point in &result.positions {
                    for i in 0..3 {
                        min[i] = min[i].min(point[i]);
                        max[i] = max[i].max(point[i]);
                    }
                }
                let extent = sub(max, min);
                if extent.iter().any(|v| !v.is_finite() || *v < 1e-6) {
                    return Err("MODEL_LOFT");
                }
                let center = mul(add(min, max), 0.5);
                for point in &mut result.positions {
                    *point = std::array::from_fn(|i| (point[i] - center[i]) / extent[i]);
                }
                for n in &mut result.normals {
                    *n = unit(std::array::from_fn(|i| n[i] * extent[i]));
                }
                result
            }
            Shape::Box => solids::bevel(0.085, 4),
            Shape::Ball => revolve::sphere(32),
            Shape::Ring => revolve::torus(0.075, 32),
            Shape::Drum => revolve::lathe(
                &[
                    [-0.5, 0.452],
                    [-0.485, 0.485],
                    [-0.45, 0.5],
                    [0.45, 0.5],
                    [0.485, 0.485],
                    [0.5, 0.452],
                ],
                32,
            ),
            Shape::Cone => revolve::lathe(&[[-0.5, 0.475], [-0.47, 0.5], [0.5, 0.035]], 32),
            Shape::Diamond => revolve::lathe(
                &[[-0.5, 0.02], [-0.08, 0.5], [0.22, 0.43], [0.5, 0.045]],
                16,
            ),
        };
        for v in &mut mesh.positions {
            *v = add(p, rotate(std::array::from_fn(|i| v[i] * size[i]), g))
        }
        for n in &mut mesh.normals {
            *n = unit(rotate(std::array::from_fn(|i| n[i] / size[i]), g))
        }
        check_mesh(&mesh)?;
        Ok(Part { material, mesh })
    }
}

fn check_mesh(m: &Mesh) -> Result<(), Error> {
    if m.positions.len() != m.normals.len()
        || m.indices.is_empty()
        || m.indices.len() % 3 != 0
        || !m.positions.iter().flatten().all(|x| x.is_finite())
        || !m.normals.iter().all(|&n| (dot(n, n) - 1.).abs() < 0.002)
        || m.indices.iter().any(|&i| i as usize >= m.positions.len())
    {
        return Err("MODEL_VERTEX");
    }
    for tri in m.indices.chunks_exact(3) {
        let [ia, ib, ic] = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        let a = m.positions[ia];
        let n = cross(sub(m.positions[ib], a), sub(m.positions[ic], a));
        if dot(n, n) < 1e-24 || dot(n, add(add(m.normals[ia], m.normals[ib]), m.normals[ic])) <= 0.
        {
            return Err("MODEL_TRIANGLE");
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct Model {
    recipe: Recipe,
    parts: Vec<Part>,
    tracks: Vec<Track>,
    pub triangles: usize,
    pub glb: Vec<u8>,
}
impl Model {
    pub fn name(&self) -> &str {
        &self.recipe.name
    }
    pub fn parts(&self) -> usize {
        self.parts.len()
    }
    pub fn tracks(&self) -> usize {
        self.tracks.len()
    }
    pub fn lights(&self) -> usize {
        self.recipe.fx.iter().filter(|e| e.0 == Kind::Light).count()
    }
    pub fn emitters(&self) -> usize {
        self.recipe
            .fx
            .iter()
            .filter(|e| matches!(e.0, Kind::Sparks | Kind::Mist))
            .count()
    }
    pub fn hash(&self) -> String {
        format!("sha256:{:x}", Sha256::digest(&self.glb))
    }
}

/// 配对模型偶尔把简单形状也写成了 {"ring"}。只允许在模型候选中移除已知基本体
/// 外层这对多余花括号，严格编译和原始对话摘要不变。修正后的内容必须由作者看过再采用。
#[cfg(any(target_os = "android", test))]
fn preview_candidate(source: &str) -> Result<(Model, bool), Error> {
    match compile(source) {
        Ok(m) => return Ok((m, false)),
        Err("MODEL_FORMAT") => {}
        Err(e) => return Err(e),
    }
    if source.len() > 8192 || source.contains("__gg_shape") {
        return Err("MODEL_FORMAT");
    }
    let mut repaired = source.to_owned();
    let mut count = 0;
    for shape in ["ring", "cone", "box", "ball", "drum", "diamond"] {
        let wrong = format!("[{{\"{shape}\"}},");
        count += repaired.matches(&wrong).count();
        repaired = repaired.replace(&wrong, &format!("[\"__gg_shape{shape}\","));
    }
    if count == 0 || count > 24 {
        return Err("MODEL_FORMAT");
    }
    let data =
        crate::core_host::wire::parse(repaired.as_bytes(), 8704).map_err(|_| "MODEL_FORMAT")?;
    let forms = data["parts"].as_array().ok_or("MODEL_FORMAT")?;
    // 必须是部件的第一个字段，其他字段、非法 JSON 或未知类型均不修正。
    if forms
        .iter()
        .filter(|form| {
            form[0]
                .as_str()
                .is_some_and(|v| v.starts_with("__gg_shape"))
        })
        .count()
        != count
    {
        return Err("MODEL_FORMAT");
    }
    compile(&repaired.replace("__gg_shape", "")).map(|m| (m, true))
}

pub fn compile(source: &str) -> Result<Model, Error> {
    if source.len() > 8192 {
        return Err("MODEL_LENGTH");
    }
    // 在缩窄为 GPU 所需 f32 前校验 JSON 数值；不允许超界值靠舍入进入配方。
    let data =
        crate::core_host::wire::parse(source.as_bytes(), 8192).map_err(|_| "MODEL_FORMAT")?;
    let parts = data["parts"].as_array().ok_or("MODEL_FORMAT")?;
    if !(1..=24).contains(&parts.len()) {
        return Err("MODEL_BUDGET");
    }
    for p in parts {
        if let Some(profile) = p[0].get("loft") {
            let rows = profile
                .as_array()
                .filter(|r| (3..=12).contains(&r.len()))
                .ok_or("MODEL_LOFT")?;
            let mut previous: Option<(f64, f64)> = None;
            for row in rows {
                let mut v = [0.; 6];
                for (i, value) in v.iter_mut().enumerate() {
                    let range = match i {
                        0..=2 => -500.0..=500.0,
                        3..=4 => 0.5..=300.0,
                        _ => -360.0..=360.0,
                    };
                    *value = row[i]
                        .as_f64()
                        .filter(|v| range.contains(v))
                        .ok_or("MODEL_LOFT")?;
                }
                if previous.is_some_and(|(y, t)| v[1] <= y || (t - v[5]).abs() > 90.) {
                    return Err("MODEL_LOFT");
                }
                previous = Some((v[1], v[5]));
            }
        } else if !p[0].is_string() {
            return Err("MODEL_FORMAT");
        }
        for (fields, min, max) in [
            (2..5, -1000., 1000.),
            (5..8, 2., 500.),
            (9..12, -360., 360.),
        ] {
            for j in fields {
                if !p[j].as_f64().is_some_and(|v| (min..=max).contains(&v)) {
                    return Err("MODEL_TRANSFORM");
                }
            }
        }
    }
    let recipe: Recipe = serde_json::from_value(data).map_err(|_| "MODEL_FORMAT")?;
    use unicode_general_category::{GeneralCategory::*, get_general_category};
    if recipe.name.trim() != recipe.name
        || !(1..=40).contains(&recipe.name.chars().count())
        || !recipe.name.chars().all(|c| {
            matches!(
                get_general_category(c),
                LowercaseLetter
                    | UppercaseLetter
                    | ModifierLetter
                    | TitlecaseLetter
                    | OtherLetter
                    | DecimalNumber
                    | LetterNumber
                    | OtherNumber
            ) || " _-".contains(c)
        })
    {
        return Err("MODEL_NAME");
    }
    if !(1..=24).contains(&recipe.parts.len()) || recipe.fx.len() > 16 {
        return Err("MODEL_BUDGET");
    }
    let parts = recipe
        .parts
        .iter()
        .map(Form::build)
        .collect::<Result<Vec<_>, _>>()?;
    let triangles = parts
        .iter()
        .map(|p| p.mesh.indices.len() / 3)
        .sum::<usize>();
    if triangles > 48000 {
        return Err("MODEL_TRIANGLE_BUDGET");
    }
    let tracks = motion::tracks(&recipe)?;
    let data = serde_json::to_value(&recipe).map_err(|_| "MODEL_FORMAT")?;
    let glb = glb::animated(&recipe.name, &parts, &tracks, &data)?;
    if glb.len() > 4 * 1024 * 1024 {
        return Err("MODEL_GLB_BUDGET");
    }
    // 单体静态曲面可同时用通用 GLB 接收器核对封口后的实际顶点与三角数。
    // 多部件或带动作、发光的模型仍由完整配方回读器检查层级与关键帧。
    if parts.len() == 1
        && matches!(&recipe.parts[0].0, Shape::Loft(_))
        && tracks.is_empty()
        && parts[0].material.emission == [0.; 3]
    {
        let decoded = surface::decode(&glb).map_err(|_| "MODEL_SURFACE_INVALID")?;
        if decoded.quality.triangles != triangles
            || decoded.primitives.len() != 1
            || decoded.primitives[0].indices != parts[0].mesh.indices
            || decoded.primitives[0].positions != parts[0].mesh.positions
        {
            return Err("MODEL_SURFACE_MISMATCH");
        }
    }
    Ok(Model {
        recipe,
        parts,
        tracks,
        triangles,
        glb,
    })
}
