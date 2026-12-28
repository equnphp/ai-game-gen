//! 场景文档（scene3d@1）到视口绘制列表的投影：父子变换、按 kind 选择的自有基本体、
//! 选区高亮与世界包围盒。几何口径与 native/engine3d 的碰撞体和触发区一致；
//! 有已核对原件的模型按部件绘制、按实例拾取，缺件时保留不可拾取的占位线框。

use super::{
    math::{Mat4, Quat, add, scale},
    mesh::{self, Mesh},
};
use serde_json::Value;

/// 对象的绘制形状。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    /// 不透明三角网格。
    Solid { mesh: Mesh },
    /// 独立变形输出。共享绑定不意味着两个实例处于同一姿态。
    Skinned { skin: Box<super::skinning::SkinInstance> },
    /// 实例只拥有变换，网格和局部包围盒不随动作或摄像机变化。
    Shared { mesh: std::sync::Arc<Mesh>, bounds: [[f32; 3]; 2] },
    /// 线框：触发区、模型占位或选区轮廓。
    Wire { lines: Vec<[f32; 3]> },
}

impl Shape {
    pub(super) fn mesh(&self) -> Option<&Mesh> {
        match self {
            Self::Solid { mesh } => Some(mesh),
            Self::Skinned { skin } => Some(skin.mesh()),
            Self::Shared { mesh, .. } => Some(mesh.as_ref()),
            Self::Wire { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DrawObject {
    pub id: String,
    /// 对象名称；拾取命中后的提示与 V2 手势标题使用。
    #[allow(dead_code)]
    pub name: String,
    /// 对象 kind；提示与诊断按类型显示。
    #[allow(dead_code)]
    pub kind: String,
    /// 不含缩放的世界矩阵（平移 × 旋转）；缩放按引擎口径交给形状。
    pub world: Mat4,
    pub shape: Shape,
    /// sRGB 显示色，分量 0..1；着色器先转线性再做光照。
    pub color: [f32; 3],
    /// 未加载几何（模型占位）和纯辅助线框不参与拾取。
    pub pickable: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Scene {
    pub objects: Vec<DrawObject>,
    pub presentation: super::presentation::Presentation,
    /// 场景树当前选中的对象 id。
    pub selected: Option<String>,
    /// 全部对象的世界轴对齐包围盒（最小角、最大角）。
    pub bounds: Option<[[f32; 3]; 2]>,
    /// 选中对象的世界包围盒线框（12 条边），由视口用粗线画在场景上方并遵循遮挡。
    pub outline: Option<Vec<[f32; 3]>>,
    /// (对象 id, 原因码)。无法投影的对象不绘制，原因交给界面显示。
    pub diagnostics: Vec<(String, String)>,
}

/// 拾取命中：对象 id 与射线上的世界交点。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PickHit {
    pub object_id: String,
    pub world_hit: [f32; 3],
}

/// 对象的坐标系：与 engine3d 的 world_transforms 同一合成规则。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub translation: [f32; 3],
    pub rotation: Quat,
    pub scale: [f32; 3],
}

impl Frame {
    /// 父子合成：父缩放按轴作用于子平移，再经父旋转；旋转相乘，缩放相乘。
    pub fn compose(parent: Option<Frame>, local: Frame) -> Frame {
        let Some(parent) = parent else { return local };
        let scaled = [parent.scale[0] * local.translation[0], parent.scale[1] * local.translation[1], parent.scale[2] * local.translation[2]];
        let moved = add(parent.translation, parent.rotation.rotate(scaled));
        // 旋转相乘：先子旋转、后父旋转。
        let child = local.rotation;
        let father = parent.rotation;
        let rotation = Quat {
            x: father.w * child.x + father.x * child.w + father.y * child.z - father.z * child.y,
            y: father.w * child.y - father.x * child.z + father.y * child.w + father.z * child.x,
            z: father.w * child.z + father.x * child.y - father.y * child.x + father.z * child.w,
            w: father.w * child.w - father.x * child.x - father.y * child.y - father.z * child.z,
        };
        Frame {
            translation: moved,
            rotation: rotation.normalized().unwrap_or(child),
            scale: [parent.scale[0] * local.scale[0], parent.scale[1] * local.scale[1], parent.scale[2] * local.scale[2]],
        }
    }

    /// 几何用的世界矩阵：平移 × 旋转。
    pub fn matrix(&self) -> Mat4 {
        Mat4::translation(self.translation) * self.rotation.to_mat4()
    }

    /// 碰撞体与模型占位使用的统一缩放，与引擎只取 scale[0] 的口径一致。
    pub fn uniform(&self) -> f32 {
        self.scale[0]
    }
}

/// 所选对象在文档中的落位：数组下标、世界平移、世界朝向、父坐标系与文档里的局部变换。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    /// 文档 body.objects 里的数组下标，供 set_field 路径使用。
    pub index: usize,
    pub world_translation: [f32; 3],
    pub world_rotation: Quat,
    pub parent: Option<Frame>,
    /// 文档 transform 里的局部平移、旋转（xyzw）与缩放，手势的基线。
    pub local_translation: [f32; 3],
    pub local_rotation: Quat,
    pub local_scale: [f32; 3],
}

/// 手势预览：把某个对象的局部变换临时换成给定值，只影响绘制，不写文档；子对象跟随。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LocalOverride {
    pub translation: Option<[f32; 3]>,
    pub rotation: Option<Quat>,
    pub scale: Option<[f32; 3]>,
}

/// 把世界平移换回文档里的局部平移；父缩放退化时返回 None。
pub(crate) fn world_to_local_translation(parent: Option<Frame>, world: [f32; 3]) -> Option<[f32; 3]> {
    let Some(parent) = parent else { return Some(world) };
    if parent.scale.iter().any(|value| value.abs() <= 1e-6) {
        return None;
    }
    let delta = [world[0] - parent.translation[0], world[1] - parent.translation[1], world[2] - parent.translation[2]];
    let inverse = Quat { x: -parent.rotation.x, y: -parent.rotation.y, z: -parent.rotation.z, w: parent.rotation.w };
    let unscaled = inverse.rotate(delta);
    let local = [unscaled[0] / parent.scale[0], unscaled[1] / parent.scale[1], unscaled[2] / parent.scale[2]];
    local.iter().all(|value| value.is_finite()).then_some(local)
}

/// 选区轮廓、网格与坐标轴的 sRGB 显示色，以及视口清屏色。
/// 选区按设计裁定：对象保持基础色，轮廓 #8CE0FF 2 逻辑 px，外侧 #081827 衬边 1 逻辑 px。
pub(crate) const SELECTION_COLOR: [f32; 3] = [0x8c as f32 / 255., 0xe0 as f32 / 255., 0xff as f32 / 255.];
pub(crate) const SELECTION_EDGE_COLOR: [f32; 3] = [0x08 as f32 / 255., 0x18 as f32 / 255., 0x27 as f32 / 255.];
pub(crate) const GRID_COLOR: [f32; 3] = [0.17, 0.30, 0.42];
pub(crate) const AXIS_X_COLOR: [f32; 3] = [0.80, 0.36, 0.42];
pub(crate) const AXIS_Z_COLOR: [f32; 3] = [0.34, 0.50, 0.86];
pub(crate) const CLEAR_COLOR: [f32; 3] = [26. / 255., 48. / 255., 70. / 255.];

/// 平移手柄三个轴的颜色（设计裁定，适配深色视口）：X #FF7B88、Y #63DEA0、Z #7CAEFF。
pub(crate) const HANDLE_COLORS: [[f32; 3]; 3] = [
    [0xff as f32 / 255., 0x7b as f32 / 255., 0x88 as f32 / 255.],
    [0x63 as f32 / 255., 0xde as f32 / 255., 0xa0 as f32 / 255.],
    [0x7c as f32 / 255., 0xae as f32 / 255., 0xff as f32 / 255.],
];

fn vec3(value: &Value) -> Option<[f32; 3]> {
    let items = value.as_array()?;
    if items.len() != 3 {
        return None;
    }
    let out = [items[0].as_f64()? as f32, items[1].as_f64()? as f32, items[2].as_f64()? as f32];
    out.iter().all(|v| v.is_finite()).then_some(out)
}

fn vec4(value: &Value) -> Option<[f32; 4]> {
    let items = value.as_array()?;
    if items.len() != 4 {
        return None;
    }
    let out = [items[0].as_f64()? as f32, items[1].as_f64()? as f32, items[2].as_f64()? as f32, items[3].as_f64()? as f32];
    out.iter().all(|v| v.is_finite()).then_some(out)
}

fn positive_vec3(value: &Value) -> Option<[f32; 3]> {
    let v = vec3(value)?;
    v.iter().all(|x| *x > 0.).then_some(v)
}

fn local_frame(object: &Value) -> Option<Frame> {
    let transform = object.get("transform")?;
    let rotation = vec4(&transform["rotation"])?;
    Some(Frame {
        translation: vec3(&transform["translation"])?,
        rotation: Quat { x: rotation[0], y: rotation[1], z: rotation[2], w: rotation[3] }.normalized()?,
        scale: positive_vec3(&transform["scale"])?,
    })
}

pub(super) fn mesh_bounds(mesh: &Mesh) -> [[f32; 3]; 2] {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for position in &mesh.positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    [min, max]
}

fn lines_bounds(lines: &[[f32; 3]]) -> [[f32; 3]; 2] {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for position in lines {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    [min, max]
}

pub(super) fn local_bounds(shape: &Shape) -> [[f32; 3]; 2] {
    match shape {
        Shape::Solid { mesh } => mesh_bounds(mesh),
        Shape::Skinned { skin } => skin.bounds,
        Shape::Shared { bounds, .. } => *bounds,
        Shape::Wire { lines } => lines_bounds(lines),
    }
}

/// 形状局部包围盒的八个角经 world 变换后的轴对齐包围盒。
pub(crate) fn world_bounds(world: &Mat4, local: [[f32; 3]; 2]) -> [[f32; 3]; 2] {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for x in [local[0][0], local[1][0]] {
        for y in [local[0][1], local[1][1]] {
            for z in [local[0][2], local[1][2]] {
                let point = world.transform_point([x, y, z]);
                for axis in 0..3 {
                    min[axis] = min[axis].min(point[axis]);
                    max[axis] = max[axis].max(point[axis]);
                }
            }
        }
    }
    [min, max]
}

fn union(current: &mut Option<[[f32; 3]; 2]>, next: [[f32; 3]; 2]) {
    match current {
        Some(current) => {
            for axis in 0..3 {
                current[0][axis] = current[0][axis].min(next[0][axis]);
                current[1][axis] = current[1][axis].max(next[1][axis]);
            }
        }
        None => *current = Some(next),
    }
}

/// 坡道：作者位置是坡底中点，沿 +Z 方向在 size.z 的跨度内升高 rise，
/// 厚度向下；与 jolt_world.cpp 的 create_static 一致。
fn ramp(size: [f32; 3], rise: f32, uniform: f32) -> Option<(Mat4, Mesh)> {
    let (run, rise, thickness) = (size[2] * uniform, rise * uniform, size[1] * uniform);
    if !(run.is_finite() && rise.is_finite() && thickness.is_finite()) || run <= 0. || thickness <= 0. {
        return None;
    }
    let angle = rise.atan2(run);
    let slope = (run * run + rise * rise).sqrt();
    let rotation = Quat { x: -(angle * 0.5).sin(), y: 0., z: 0., w: (angle * 0.5).cos() };
    let normal = rotation.rotate([0., 1., 0.]);
    let center = add([0., rise * 0.5, 0.], scale(normal, -thickness * 0.5));
    Some((Mat4::translation(center) * rotation.to_mat4(), Mesh::box_mesh([size[0] * uniform, thickness, slope])))
}

/// 按 kind 取 sRGB 显示色。
fn kind_color(kind: &str) -> [f32; 3] {
    match kind {
        "character" => [0.42, 0.66, 1.0],
        "key" => [0.98, 0.76, 0.33],
        "door" => [0.83, 0.50, 0.58],
        "checkpoint" => [0.33, 0.78, 0.58],
        "model" => [0.55, 0.64, 0.76],
        _ => [0.49, 0.60, 0.72],
    }
}

/// 求出每个对象的坐标系。父引用缺失的对象按根对象绘制并记原因；
/// 父链成环或自身变换非法的对象不求坐标系（调用方跳过绘制）。
fn frames(objects: &[Value], preview: Option<(&str, LocalOverride)>, diagnostics: &mut Vec<(String, String)>) -> Vec<Option<Frame>> {
    fn resolve(
        index: usize,
        objects: &[Value],
        preview: Option<(&str, LocalOverride)>,
        frames: &mut [Option<Frame>],
        path: &mut Vec<usize>,
        diagnostics: &mut Vec<(String, String)>,
    ) {
        if frames[index].is_some() || path.contains(&index) {
            return;
        }
        let object = &objects[index];
        let id = object["id"].as_str().unwrap_or("").to_owned();
        let Some(mut local) = local_frame(object) else {
            diagnostics.push((id, "VIEWPORT_INVALID_TRANSFORM".to_owned()));
            return;
        };
        if let Some((target, override_)) = preview
            && target == id
        {
            if let Some(translation) = override_.translation { local.translation = translation; }
            if let Some(rotation) = override_.rotation { local.rotation = rotation; }
            if let Some(scale) = override_.scale { local.scale = scale; }
        }
        path.push(index);
        let mut parent = None;
        if let Some(parent_id) = object.get("parent").and_then(|value| value.as_str()).filter(|id| !id.is_empty()) {
            let found = objects.iter().position(|item| item["id"].as_str() == Some(parent_id));
            match found {
                Some(parent_index) if parent_index != index && !path.contains(&parent_index) => {
                    resolve(parent_index, objects, preview, frames, path, diagnostics);
                    // 父对象自身无法确定坐标系时，子对象也无法落位，一并跳过。
                    parent = match frames[parent_index] {
                        Some(frame) => Some(frame),
                        None => {
                            diagnostics.push((id, "VIEWPORT_PARENT_INVALID".to_owned()));
                            path.pop();
                            return;
                        }
                    };
                }
                // 父链成环时无法确定坐标系，子对象一并跳过。
                Some(_) => {
                    diagnostics.push((id, "VIEWPORT_PARENT_CYCLE".to_owned()));
                    path.pop();
                    return;
                }
                None => diagnostics.push((id, "VIEWPORT_PARENT_MISSING".to_owned())),
            }
        }
        path.pop();
        frames[index] = Some(Frame::compose(parent, local));
    }
    let mut frames: Vec<Option<Frame>> = vec![None; objects.len()];
    let mut path = Vec::new();
    for index in 0..objects.len() {
        resolve(index, objects, preview, &mut frames, &mut path, diagnostics);
    }
    frames
}

/// 追加一个绘制对象，同时把它的世界包围盒并入场景范围。
fn push(
    scene: &mut Scene,
    bounds: &mut Option<[[f32; 3]; 2]>,
    id: &str,
    name: &str,
    kind: &str,
    world: Mat4,
    shape: Shape,
    pickable: bool,
    color: [f32; 3],
) {
    union(bounds, world_bounds(&world, local_bounds(&shape)));
    scene.objects.push(DrawObject {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        world,
        shape,
        // 选中不改变对象本色，选区由轮廓标识。
        color,
        pickable,
    });
}

/// 把 scene3d 文档投影成绘制列表；selected 为场景树当前选中的对象 id。
pub(crate) fn build(document: Option<&Value>, selected: Option<&str>) -> Scene {
    build_with(document, selected, None)
}

/// 同 build，但可带一份手势预览：target 对象的局部平移、旋转或缩放临时换成给定值（子对象跟随）。
pub(crate) fn build_with(document: Option<&Value>, selected: Option<&str>, preview: Option<(&str, LocalOverride)>) -> Scene {
    project(document, selected, preview, Default::default())
}

pub(super) fn project(document: Option<&Value>, selected: Option<&str>, preview: Option<(&str, LocalOverride)>, models:super::presentation::Models<'_>) -> Scene {
    let mut scene = Scene::default();
    scene.selected = selected.map(str::to_owned);
    let Some(objects) = document.and_then(|document| document["body"]["objects"].as_array()) else {
        return scene;
    };
    let frames = frames(objects, preview, &mut scene.diagnostics);

    let mut bounds = None;
    for (position, object) in objects.iter().enumerate() {
        let Some(frame) = frames[position] else { continue };
        let id = object["id"].as_str().unwrap_or("");
        let name = object["name"].as_str().unwrap_or("");
        let kind = object["kind"].as_str().unwrap_or("");
        let uniform = frame.uniform();
        let color = kind_color(kind);
        let world = frame.matrix();
        let invalid = |scene: &mut Scene| scene.diagnostics.push((id.to_owned(), "VIEWPORT_INVALID_TRANSFORM".to_owned()));
        match kind {
            "static" | "door" => {
                let collider = &object["collider"];
                if collider.get("shape").and_then(|value| value.as_str()) == Some("ramp") {
                    let size = positive_vec3(&collider["size"]);
                    let rise = collider["rise"].as_f64();
                    match size.zip(rise).and_then(|(size, rise)| ramp(size, rise as f32, uniform)) {
                        Some((local, mesh)) => push(&mut scene, &mut bounds, id, name, kind, world * local, Shape::Solid { mesh }, true, color),
                        None => invalid(&mut scene),
                    }
                } else if let Some(size) = positive_vec3(&collider["size"]) {
                    push(&mut scene, &mut bounds, id, name, kind, world,
                        Shape::Solid { mesh: Mesh::box_mesh([size[0] * uniform, size[1] * uniform, size[2] * uniform]) }, true, color);
                } else {
                    invalid(&mut scene);
                }
            }
            "character" => {
                let (height, radius) = (object["character"]["height"].as_f64(), object["character"]["radius"].as_f64());
                match (height, radius) {
                    (Some(height), Some(radius)) if height > radius * 2. && radius > 0. && height <= 3. && radius <= 1. => {
                        push(&mut scene, &mut bounds, id, name, kind, world, Shape::Solid { mesh: Mesh::capsule(height as f32, radius as f32) }, true, color)
                    }
                    _ => invalid(&mut scene),
                }
            }
            "key" => {
                push(&mut scene, &mut bounds, id, name, kind, world, Shape::Solid { mesh: Mesh::key() }, true, color);
                if let Some(size) = positive_vec3(&object["trigger"]["size"]) {
                    push(&mut scene, &mut bounds, id, name, kind, world, Shape::Wire { lines: mesh::wire_box(size) }, false, color);
                }
            }
            "checkpoint" => {
                let size = positive_vec3(&object["trigger"]["size"]);
                let outer = size.map_or(0.8, |size| size[0].min(size[2]).max(0.4) * 0.5);
                push(&mut scene, &mut bounds, id, name, kind, world, Shape::Solid { mesh: Mesh::checkpoint(outer, (outer - 0.12).max(0.05)) }, true, color);
                if let Some(size) = size {
                    push(&mut scene, &mut bounds, id, name, kind, world, Shape::Wire { lines: mesh::wire_box(size) }, false, color);
                }
            }
            "model" => {
                let transform=world * Mat4::scaling(frame.scale);
                let resource=object["model"]["resourceId"].as_str().unwrap_or("");
                let from=scene.objects.len();
                match models.draw(&mut scene,resource,id,name,transform,frame.scale) {
                    Ok(())=>{
                        for part in &scene.objects[from..]{
                            union(&mut bounds,world_bounds(&part.world, local_bounds(&part.shape)));
                        }
                    }
                    Err(code)=>{
                        push(&mut scene, &mut bounds, id, name, kind, transform, Shape::Wire { lines: mesh::wire_box([1., 1., 1.]) }, false, color);
                        scene.diagnostics.push((id.to_owned(), code.to_owned()));
                    }
                }
            }
            other => scene.diagnostics.push((id.to_owned(), format!("VIEWPORT_KIND_UNSUPPORTED:{other}"))),
        }
    }
    // 选中对象叠一圈世界包围盒轮廓，拖动和属性编辑时能直接看到选区；轮廓单独交给视口叠加层。
    // 一个模型可能包含多个可拾取部件，选框必须覆盖整个实例。
    let mut selected_bounds=None;
    for object in scene.objects.iter().filter(|o| o.pickable && scene.selected.as_deref()==Some(o.id.as_str())){
        union(&mut selected_bounds,world_bounds(&object.world,local_bounds(&object.shape)));
    }
    scene.outline = selected_bounds.map(|[[min_x, min_y, min_z], [max_x, max_y, max_z]]| {
            let center = [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5, (min_z + max_z) * 0.5];
            mesh::wire_box([max_x - min_x, max_y - min_y, max_z - min_z]).iter()
                .map(|point| [point[0] + center[0], point[1] + center[1], point[2] + center[2]]).collect()
        });
    scene.bounds = bounds;
    scene
}

/// 所选对象在文档中的落位：数组下标、世界平移与朝向、父坐标系。对象不存在或变换非法时返回 None。
pub(crate) fn placement(document: Option<&Value>, id: &str) -> Option<Placement> {
    let objects = document.and_then(|document| document["body"]["objects"].as_array())?;
    let index = objects.iter().position(|object| object["id"].as_str() == Some(id))?;
    let mut diagnostics = Vec::new();
    let frames = frames(objects, None, &mut diagnostics);
    let frame = frames.get(index).copied().flatten()?;
    let parent = objects[index].get("parent").and_then(|value| value.as_str())
        .and_then(|parent| objects.iter().position(|object| object["id"].as_str() == Some(parent)))
        .and_then(|parent| frames.get(parent)).copied().flatten();
    let local = local_frame(&objects[index])?;
    Some(Placement { index, world_translation: frame.translation, world_rotation: frame.rotation, parent,
        local_translation: local.translation, local_rotation: local.rotation, local_scale: local.scale })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GROUND: &str = "11111111-1111-4111-8111-111111111111";
    const HERO: &str = "22222222-2222-4222-8222-222222222222";
    const MODEL: &str = "66666666-6666-4666-8666-666666666666";

    fn object(id: &str, kind: &str, translation: [f64; 3]) -> Value {
        json!({"id": id, "name": id, "kind": kind, "parent": null,
            "transform": {"translation": translation, "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}})
    }

    fn document(objects: Vec<Value>) -> Value {
        json!({"body": {"objects": objects}})
    }

    fn bounds_of(scene: &Scene) -> [[f32; 3]; 2] {
        scene.bounds.expect("bounds")
    }

    fn model_fixture() -> (Value,crate::asset3d::stage::Assets) {
        use crate::asset3d::{compile,stage::{Assets,Prepared}};
        let m=compile(&json!({"name":"Lamp", "parts":[
            ["box","804433",0,0,0,50,50,50,"metal",0,0,0],
            ["ball","44ffff",120,0,0,20,20,20,"glow",0,0,0]],
            "fx":[["bob",1,2],["light",1,2],["sparks",1,2]]}).to_string()).unwrap();
        let mut assets=Assets::default();
        assets.loaded.insert("a".into(), std::sync::Arc::new(Prepared::new(m)));
        let mut o=object(MODEL,"model",[2.,0.,0.]);
        o["model"]=json!({"resourceId":"a"});
        o["transform"]["scale"]=json!([2,1,1]);
        (document(vec![o]),assets)
    }

    #[test]
    fn scene_model_part_hit_and_selection_cover_the_whole_instance(){
        use super::super::{presentation::Models,pick::{pick,PickOutcome},math::Ray};
        let (doc,assets)=model_fixture();
        let s=project(Some(&doc),Some(MODEL),None,Models{assets:Some(&assets),time:0.5});
        assert!(s.diagnostics.is_empty());
        assert_eq!(s.objects.len(),2);
        assert!(s.objects.iter().all(|part|part.pickable && part.id==MODEL));
        let right=s.outline.unwrap_or_default();
        assert!(right.iter().any(|p|p[0]>4.55) && right.iter().any(|p|p[0]<1.51));
        let s=project(Some(&doc),None,None,Models{assets:Some(&assets),time:0.5});
        for x in [2.,4.4] {
            assert!(matches!(pick(&s,&Ray{origin:[x,0.,3.],dir:[0.,0.,-1.]}),PickOutcome::Hit(h) if h.object_id==MODEL));
        }
        assert!(matches!(pick(&s,&Ray{origin:[3.,0.,3.],dir:[0.,0.,-1.]}),PickOutcome::Miss));
    }

    #[test]
    fn instances_reuse_the_mesh_but_keep_distinct_transforms() {
        use super::super::presentation::Models;
        let (mut doc, assets) = model_fixture();
        let mut other = doc["body"]["objects"][0].clone();
        other["id"] = json!(GROUND);
        other["transform"]["translation"] = json!([-3., 0., 0.]);
        doc["body"]["objects"].as_array_mut().unwrap().push(other);
        let render = |time| project(Some(&doc), None, None, Models { assets: Some(&assets), time });
        let a = render(0.);
        let b = render(0.5);
        assert_eq!(a.objects.len(), 4);
        assert_ne!(a.objects[0].world, a.objects[2].world);
        for (i, j) in [(0, 2), (1, 3)] {
            let part = a.objects[i].shape.mesh().unwrap();
            assert!(std::ptr::eq(part, a.objects[j].shape.mesh().unwrap()));
            assert!(std::ptr::eq(part, b.objects[i].shape.mesh().unwrap()));
            assert_eq!(mesh_bounds(part), local_bounds(&a.objects[i].shape));
        }
    }

    #[test]
    fn model_motion_light_and_emitter_use_same_local_pose(){
        use super::super::presentation::Models;
        let (doc,assets)=model_fixture();
        let render=|time|project(Some(&doc),None,None,Models{assets:Some(&assets),time});
        let a=render(0.);
        let b=render(0.5);
        let c=render(2.5);
        assert_eq!(a.objects[1].shape,b.objects[1].shape);
        assert_eq!(b.objects[1].world,c.objects[1].world);
        assert!(b.presentation.lights[0].0[1]>a.presentation.lights[0].0[1]);
        assert_eq!(b.presentation.lights,c.presentation.lights);
        assert!(!b.presentation.sprites([0.,0.,3.]).bytes().is_empty());
        assert_eq!(b.presentation.particles,c.presentation.particles);
    }

    #[test]
    fn unresolved_resource_stays_non_pickable_and_keeps_its_diagnostic(){
        use super::super::presentation::Models;
        let (doc,mut assets)=model_fixture();
        assets.loaded.clear();
        assets.failures.insert("a".into(),"VIEWPORT_RESOURCE_MISMATCH".into());
        let s=project(Some(&doc),Some(MODEL),None,Models{assets:Some(&assets),time:0.});
        assert!(!s.objects[0].pickable&&s.outline.is_none());
        assert_eq!(s.diagnostics[0].1,"VIEWPORT_RESOURCE_MISMATCH");
    }

    #[test]
    fn empty_or_missing_document_has_no_objects() {
        assert!(build(None, None).objects.is_empty());
        assert!(build(Some(&json!({})), None).objects.is_empty());
        assert!(build(Some(&document(vec![])), None).bounds.is_none());
    }

    #[test]
    fn kinds_map_to_engine_shapes_and_world_matrices() {
        let mut door = object(GROUND, "static", [2., 0., 0.]);
        door["collider"] = json!({"shape": "box", "size": [4, 1, 6]});
        let mut hero = object(HERO, "character", [0., 0., 0.]);
        hero["character"] = json!({"height": 1.8, "radius": 0.3});
        hero["parent"] = json!(GROUND);
        let scene = build(Some(&document(vec![door, hero])), Some(HERO));
        assert_eq!(scene.objects.len(), 2);
        assert!(scene.outline.is_some(), "选中对象带轮廓");
        let ground = scene.objects.iter().find(|object| object.kind == "static").unwrap();
        assert!(matches!(ground.shape, Shape::Solid { .. }) && ground.pickable);
        let character = scene.objects.iter().find(|object| object.kind == "character").unwrap();
        // 子对象的世界坐标 = 父平移 × 自身平移。
        assert_eq!(character.world.transform_point([0., 0., 0.]), [2., 0., 0.]);
        assert_eq!(character.color, kind_color("character"), "选中不改变对象本色");
        let [[min_x, min_y, min_z], [max_x, max_y, max_z]] = bounds_of(&scene);
        assert!((min_x - 0.).abs() < 1e-5 && (max_x - 4.).abs() < 1e-5);
        assert!((min_y - (-0.5)).abs() < 1e-5 && (max_y - 1.8).abs() < 1e-5);
        assert!((min_z - (-3.)).abs() < 1e-5 && (max_z - 3.).abs() < 1e-5);
        assert!(scene.diagnostics.is_empty());
    }

    #[test]
    fn objects_can_precede_their_parents_in_the_document() {
        let mut parent = object("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "static", [0., 0., 10.]);
        parent["collider"] = json!({"shape": "box", "size": [1, 1, 1]});
        let mut child = object("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "character", [1., 0., 0.]);
        child["character"] = json!({"height": 1.6, "radius": 0.3});
        child["parent"] = json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        let scene = build(Some(&document(vec![child, parent])), None);
        let child = scene.objects.iter().find(|object| object.kind == "character").unwrap();
        assert_eq!(child.world.transform_point([0., 0., 0.]), [1., 0., 10.]);
    }

    #[test]
    fn ramp_rises_toward_plus_z_from_author_base_point() {
        let mut ramp = object("33333333-3333-4333-8333-333333333333", "static", [1., 0., 0.]);
        ramp["collider"] = json!({"shape": "ramp", "size": [2, 0.3, 4], "rise": 1.0});
        let scene = build(Some(&document(vec![ramp])), None);
        let Shape::Solid { mesh } = &scene.objects[0].shape else { panic!("ramp must be solid") };
        let points: Vec<_> = mesh.triangles().flatten().map(|p| scene.objects[0].world.transform_point(p)).collect();
        let max_z = points.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        let min_z = points.iter().map(|p| p[2]).fold(f32::MAX, f32::min);
        let max_y = points.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        // 坡面在 +Z 一端达到作者位置上方约 1 米；-Z 一端的坡面贴近作者位置（y ≈ 0）。
        assert!((max_y - 1.).abs() < 0.02);
        assert!(points.iter().filter(|p| (p[1] - max_y).abs() < 1e-4).all(|p| p[2] > 1.5));
        // 坡面低端的角点落在 (y ≈ 0, z ≈ -2)；盒体整体在 z ≈ -2 到 2.07 之间。
        let entry = points.iter().filter(|p| (p[2] + 2.).abs() < 0.02).map(|p| p[1]).fold(f32::MAX, f32::min);
        assert!(entry.abs() < 0.02, "坡底入口的坡面高度 {entry}");
        assert!((min_z + 2.).abs() < 0.02 && (max_z - 2.073).abs() < 0.02);
        assert!(scene.objects[0].world.transform_point([0., 0., 0.])[0] == 1.);
    }

    #[test]
    fn triggers_and_model_placeholders_are_wire_and_not_pickable() {
        let mut key = object("44444444-4444-4444-8444-444444444444", "key", [0., 1., 0.]);
        key["key"] = json!({"keyId": "55555555-5555-4555-8555-555555555555"});
        key["trigger"] = json!({"size": [2, 2, 2]});
        let mut model = object(MODEL, "model", [3., 0., 0.]);
        model["model"] = json!({"resourceId": "77777777-7777-4777-8777-777777777777"});
        let scene = build(Some(&document(vec![key, model])), None);
        assert_eq!(scene.objects.len(), 3);
        assert!(scene.objects.iter().find(|object| object.kind == "key" && matches!(object.shape, Shape::Solid { .. })).unwrap().pickable);
        assert!(scene.objects.iter().filter(|object| matches!(object.shape, Shape::Wire { .. })).all(|object| !object.pickable));
        assert!(scene.diagnostics.iter().any(|(id, code)| id == MODEL && code == "VIEWPORT_RESOURCE_MISSING"));
    }

    #[test]
    fn broken_transforms_and_parent_cycles_are_reported_not_drawn() {
        let mut a = object("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "key", [0., 0., 0.]);
        let mut b = object("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "key", [1., 0., 0.]);
        a["parent"] = json!("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
        b["parent"] = json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        let mut bad = object("dddddddd-dddd-4ddd-8ddd-dddddddddddd", "character", [0., 0., 0.]);
        bad["transform"]["scale"] = json!([0, 1, 1]);
        let mut orphan = object("eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee", "key", [0., 5., 0.]);
        orphan["parent"] = json!("00000000-0000-4000-8000-000000000000");
        let mut unknown = object("ffffffff-ffff-4fff-8fff-ffffffffffff", "camera", [0., 0., 0.]);
        unknown["transform"]["rotation"] = json!([0, 0, 0, 0]);
        let scene = build(Some(&document(vec![a, b, bad, orphan, unknown])), None);
        assert_eq!(scene.objects.len(), 1);
        assert_eq!(scene.objects[0].world.transform_point([0., 0., 0.]), [0., 5., 0.]);
        let codes: Vec<_> = scene.diagnostics.iter().map(|(_, code)| code.as_str()).collect();
        assert!(codes.contains(&"VIEWPORT_PARENT_CYCLE") && codes.contains(&"VIEWPORT_INVALID_TRANSFORM") && codes.contains(&"VIEWPORT_PARENT_MISSING"));
        let self_parent = build(Some(&document(vec![{
            let mut value = object("abababab-abab-4aba-8aba-abababababab", "key", [0., 0., 0.]);
            value["parent"] = json!("abababab-abab-4aba-8aba-abababababab");
            value
        }])), None);
        assert!(self_parent.objects.is_empty());
        assert!(self_parent.diagnostics.iter().any(|(_, code)| code == "VIEWPORT_PARENT_CYCLE"));
    }

    #[test]
    fn parent_scale_and_rotation_reach_children_like_the_engine() {
        // 与 engine3d 的 world_transforms 一致：父缩放按轴作用于子平移，再经父旋转。
        let mut parent = object("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "static", [1., 0., 0.]);
        parent["collider"] = json!({"shape": "box", "size": [1, 1, 1]});
        parent["transform"]["scale"] = json!([2, 1, 1]);
        let mut child = object("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "character", [1., 0., 0.]);
        child["character"] = json!({"height": 1.6, "radius": 0.3});
        child["parent"] = json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        let scene = build(Some(&document(vec![parent, child.clone()])), None);
        let character = scene.objects.iter().find(|object| object.kind == "character").unwrap();
        assert_eq!(character.world.transform_point([0., 0., 0.]), [3., 0., 0.]);
        // 父旋转绕 Y 轴 90°：子对象的 +X 局部平移落到世界的 -Z。
        let rotated = build(Some(&document(vec![{
            let mut value = object("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "static", [0., 0., 0.]);
            value["collider"] = json!({"shape": "box", "size": [1, 1, 1]});
            // 绕 Y 轴 90° 的四元数：(0, sin45°, 0, cos45°)
            value["transform"]["rotation"] = json!([0, 0.7071067811865476, 0, 0.7071067811865476]);
            value
        }, child.clone()])), None);
        let character = rotated.objects.iter().find(|object| object.kind == "character").unwrap();
        assert!(close(character.world.transform_point([0., 0., 0.]), [0., 0., -1.]));
        // 手势预览只改 target 对象的局部平移，子对象跟随。
        let preview = build_with(Some(&document(vec![{
            let mut value = object("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "static", [1., 0., 0.]);
            value["collider"] = json!({"shape": "box", "size": [1, 1, 1]});
            value["transform"]["scale"] = json!([2, 1, 1]);
            value
        }, child])), None, Some(("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", LocalOverride { translation: Some([0., 5., 0.]), ..Default::default() })));
        let moved = preview.objects.iter().find(|object| object.kind == "static").unwrap();
        let follower = preview.objects.iter().find(|object| object.kind == "character").unwrap();
        assert_eq!(moved.world.transform_point([0., 0., 0.]), [0., 5., 0.]);
        assert_eq!(follower.world.transform_point([0., 0., 0.]), [2., 5., 0.]);
    }

    #[test]
    fn placement_and_world_to_local_translation_round_trip() {
        let mut parent = object("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "static", [1., 2., 3.]);
        parent["collider"] = json!({"shape": "box", "size": [1, 1, 1]});
        parent["transform"]["scale"] = json!([2, 1, 1]);
        let mut child = object("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "key", [1., 0., 0.]);
        child["key"] = json!({"keyId": "55555555-5555-4555-8555-555555555555"});
        child["parent"] = json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        let doc = document(vec![parent, child]);
        let placed = placement(Some(&doc), "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb").unwrap();
        assert_eq!(placed.index, 1);
        // 父缩放 2 作用于子的 X 平移：世界位置 (1 + 2×1, 2, 3)。
        assert!(close(placed.world_translation, [3., 2., 3.]));
        let local = world_to_local_translation(placed.parent, [4., 2., 3.]).unwrap();
        assert!(close(local, [1.5, 0., 0.]), "{local:?}");
        assert!(close(world_to_local_translation(placed.parent, placed.world_translation).unwrap(), [1., 0., 0.]));
        assert_eq!(world_to_local_translation(None, [7., 8., 9.]), Some([7., 8., 9.]));
        let flat = Frame { translation: [0.; 3], rotation: Quat { x: 0., y: 0., z: 0., w: 1. }, scale: [0., 1., 1.] };
        assert_eq!(world_to_local_translation(Some(flat), [1., 1., 1.]), None);
        assert_eq!(placement(Some(&doc), "00000000-0000-4000-8000-000000000000"), None);
        assert_eq!(placement(None, "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"), None);
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    #[test]
    fn selection_outline_wraps_the_selected_object_in_world_space() {
        let mut door = object(GROUND, "door", [0., 1., 0.]);
        door["collider"] = json!({"shape": "box", "size": [2, 2, 2]});
        door["door"] = json!({"keyId": "55555555-5555-4555-8555-555555555555"});
        let plain = build(Some(&document(vec![door.clone()])), None);
        let picked = build(Some(&document(vec![door])), Some(GROUND));
        assert_eq!(plain.objects.len(), 1);
        assert!(plain.outline.is_none(), "未选中没有轮廓");
        assert_eq!(picked.objects.len(), 1);
        let lines = picked.outline.as_ref().expect("outline");
        assert_eq!(lines.len(), 24);
        let min_y = lines.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let max_y = lines.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        assert!((min_y - 0.).abs() < 1e-5 && (max_y - 2.).abs() < 1e-5);
        assert!(world_bounds(&Mat4::translation([1., 1., 1.]), [[-1., -1., -1.], [1., 1., 1.]])[1].iter().all(|v| (*v - 2.).abs() < 1e-6));
    }
}
