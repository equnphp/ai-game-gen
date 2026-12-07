//! 原生 3D 视口：场景绘制数据、相机、离屏渲染、同一帧的 CPU 拾取与拖动平移。
//!
//! 合同 authoring-3d-native-viewport.1 的 V1/V2：复用 eframe 的 wgpu 设备，在带深度的
//! 离屏纹理里画自有基本体，egui 在同一帧采样显示；点击用同一帧的相机和绘制列表做
//! CPU 三角形命中，结果按对象 UUID 接到场景树。拖动平移手柄只写临时预览，抬手时把
//! 最终的局部位移交给页面走一次普通属性写入事务。设备不符时保留原因并停用视口，
//! 场景树和属性编辑不受影响。

mod camera;
mod draw;
mod gesture;
mod math;
mod mesh;
mod pick;
mod scene;

use crate::scene_panel::ViewportInput;
use eframe::egui_wgpu::RenderState;
use gesture::{Axis, Handles};
use math::{Mat4, Ray};
use scene::{DrawObject, Placement, Shape};

/// 桌面离屏纹理的像素预算（颜色加深度共 8 字节/像素，约 64 MiB）。
const DESKTOP_PIXEL_BUDGET: u64 = 8_388_608;
/// Android 的像素预算（约 16 MiB）。
const PHONE_PIXEL_BUDGET: u64 = 2_097_152;
/// 滚轮每 240 像素缩放一倍；正值拉近。
const WHEEL_ZOOM: f32 = 240.;
/// 抬手时位移小于这个值（米）视为没有改动，不产生写入。
const MIN_DRAG: f32 = 1e-4;

/// 场景页在一帧里交给视口的信息。
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewportRequest<'a> {
    /// 视口在屏幕上的矩形（逻辑像素）。
    pub rect: egui::Rect,
    pub pixels_per_point: f32,
    pub input: ViewportInput,
    /// 场景文档 id 与对象数量，决定何时重新取景。
    pub framing_key: &'a str,
    /// 几何缓存键：文档版本、内容摘要与选中对象。
    pub geometry_key: &'a str,
    /// 手柄用世界轴（true）还是对象自身的局部轴。
    pub world_axes: bool,
    /// 工程可写且不忙碌时才显示手柄、才接受拖动。
    pub editable: bool,
    /// 当前工具为「移动」时才显示平移手柄。
    pub tool_move: bool,
}

/// 抬手后要写入文档的一次平移：对象 id、数组下标与新的局部平移。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GestureWrite {
    pub object_id: String,
    pub index: usize,
    pub local: [f32; 3],
}

/// 一帧的产出：拾取结果、拖动结束后的写入与是否需要继续重绘。
#[derive(Clone, Debug, Default)]
pub(crate) struct PresentOutcome {
    pub picked: Option<scene::PickHit>,
    pub write: Option<GestureWrite>,
    /// 拾取超出三角形预算或对象超出绘制槽位。
    pub limit: bool,
    pub repaint: bool,
    /// 手柄末端在屏幕上的位置与轴名，供页面画 X / Y / Z 标注。
    pub labels: Vec<(egui::Pos2, &'static str)>,
    /// 按下落在某条轴上但射线与它近乎平行、拖动无法稳定解算：提示切换视角或输入属性数值。
    pub unstable: Option<Axis>,
}

/// 右上角三轴示意：世界 X、Y、Z 在当前相机下的屏幕方向（单位向量，y 向下为正）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AxisGizmo {
    pub directions: [[f32; 2]; 3],
    /// 各轴指向相机前方的分量，用来决定绘制先后。
    pub depth: [f32; 3],
}

/// 已登记到 egui 的离屏纹理；场景页按实际绘制区域换算显示的 uv 范围。
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewportImage {
    pub id: egui::TextureId,
    /// 本帧实际写入纹理的像素尺寸。
    pub rendered: [u32; 2],
    /// 纹理预算尺寸。
    pub budget: [u32; 2],
}

/// 当前交互帧：拾取只对这一帧的相机和绘制列表有效。V1 的拾取在同一帧内同步完成，
/// 这里登记的代次、帧号与逆投影留给 V2 手势锚点按合同校验。
#[allow(dead_code)]
struct InteractiveFrame {
    generation: u64,
    frame_seq: u64,
    rendered: [u32; 2],
    inverse: Mat4,
}

/// 进行中的拖动平移：按住时冻结对象落位、手柄几何与轴；每帧只更新当前位置。
#[derive(Clone, Debug, PartialEq)]
struct Dragging {
    object_id: String,
    placement: Placement,
    handles: Handles,
    axis: Axis,
    /// 按住时抓取点沿轴的参数；拖动时保持它与指针的相对关系。
    grab: f32,
    current: [f32; 3],
}

#[derive(Default)]
pub(crate) struct Viewport {
    gpu: Option<draw::Gpu>,
    /// 设备不可用的原因（给「查看设备原因」）；有值后本会话不再重试。
    reason: Option<String>,
    generation: u64,
    frame_seq: u64,
    camera: camera::Camera,
    framed: Option<String>,
    frame: Option<InteractiveFrame>,
    diagnostics: Vec<(String, String)>,
    dragging: Option<Dragging>,
}

impl Viewport {
    pub(crate) fn new() -> Viewport {
        Viewport::default()
    }

    /// 可显示的离屏纹理；设备不可用时为 None。
    pub(crate) fn image(&self) -> Option<ViewportImage> {
        let gpu = self.gpu.as_ref()?;
        gpu.texture_id().map(|id| ViewportImage {
            id,
            rendered: self.frame.as_ref().map_or(gpu.size, |frame| frame.rendered),
            budget: gpu.size,
        })
    }

    pub(crate) fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    // 代次、帧号和诊断由手势协议层读取（锚点校验与资源提示）。
    #[allow(dead_code)]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    #[allow(dead_code)]
    pub(crate) fn frame_seq(&self) -> u64 {
        self.frame_seq
    }

    #[allow(dead_code)]
    pub(crate) fn diagnostics(&self) -> &[(String, String)] {
        &self.diagnostics
    }

    /// 设备或预算变化时重建离屏目标；新代次从下一个交互帧开始。
    fn ensure_target(&mut self, render_state: &RenderState, physical: [u32; 2]) -> Option<[u32; 2]> {
        let budget_pixels = if cfg!(target_os = "android") { PHONE_PIXEL_BUDGET } else { DESKTOP_PIXEL_BUDGET };
        let max_dimension = render_state.device.limits().max_texture_dimension_2d;
        let budget = draw::budget_size(physical, max_dimension, budget_pixels);
        let (device, renderer) = (&render_state.device, &render_state.renderer);
        let failed = |error: String| Some(format!("{}；{error}", describe(render_state)));
        match self.gpu.as_mut() {
            None => {
                self.reason = None;
                match draw::Gpu::new(device, budget)
                    .and_then(|mut gpu| gpu.attach(device, renderer).map(|_| gpu))
                {
                    Ok(gpu) => {
                        self.gpu = Some(gpu);
                        self.generation += 1;
                        self.frame = None;
                    }
                    Err(error) => {
                        self.reason = failed(error);
                        self.gpu = None;
                        return None;
                    }
                }
            }
            Some(gpu) if physical[0] > gpu.size[0] || physical[1] > gpu.size[1] => {
                if let Err(error) = gpu.resize(device, renderer, budget) {
                    self.reason = failed(error);
                    self.gpu = None;
                    return None;
                }
                self.generation += 1;
                self.frame = None;
            }
            // 窗口明显变小时释放多余像素；留出两倍余量，避免拖动窗口时反复重建。
            Some(gpu) if physical[0] * 2 < gpu.size[0] && physical[1] * 2 < gpu.size[1] => {
                if let Err(error) = gpu.resize(device, renderer, budget) {
                    self.reason = failed(error);
                    self.gpu = None;
                    return None;
                }
                self.generation += 1;
                self.frame = None;
            }
            Some(_) => {}
        }
        Some(budget)
    }

    /// 处理一帧：输入调整相机 → 手势 → 渲染到离屏纹理 → 用同一帧的投影做拾取。
    pub(crate) fn present(
        &mut self,
        render_state: Option<&RenderState>,
        request: &ViewportRequest<'_>,
        document: Option<&serde_json::Value>,
        selected: Option<&str>,
        perspective: bool,
    ) -> PresentOutcome {
        let mut outcome = PresentOutcome::default();
        let Some(render_state) = render_state else {
            if self.reason.is_none() {
                self.reason = Some("设备未能启用原生 3D 视口（VIEWPORT_DEVICE_UNAVAILABLE）：当前窗口没有提供 wgpu 渲染状态".to_owned());
            }
            return outcome;
        };
        if self.reason.is_some() {
            return outcome;
        }
        let scale = if request.pixels_per_point.is_finite() && request.pixels_per_point > 0. { request.pixels_per_point } else { 1. };
        let physical = [
            ((request.rect.width() * scale).round() as u32).max(1),
            ((request.rect.height() * scale).round() as u32).max(1),
        ];
        let Some(_budget) = self.ensure_target(render_state, physical) else {
            return outcome;
        };
        let input = request.input;
        let height = request.rect.height().max(1.);

        // 首次进入或文档、对象数量变化时重新取景；取景变化时结束进行中的手势。
        if self.framed.as_deref() != Some(request.framing_key) {
            let bounds = scene::build(document, selected).bounds;
            self.camera = camera::Camera::frame(bounds);
            self.framed = Some(request.framing_key.to_owned());
            self.dragging = None;
        }
        let aspect = physical[0] as f32 / physical[1] as f32;
        let reason = "相机投影不可逆或含非有限值（VIEWPORT_INVALID_TRANSFORM）";
        let Some(view_projection) = self.camera.view_projection(aspect, perspective) else {
            self.reason = Some(reason.to_owned());
            return outcome;
        };
        let Some(inverse) = view_projection.inverse() else {
            self.reason = Some(reason.to_owned());
            return outcome;
        };

        // 所选对象的落位与平移手柄；只在可写且工具为「移动」时提供。
        let placement = (request.editable && request.tool_move)
            .then(|| selected.and_then(|id| scene::placement(document, id)))
            .flatten();
        let per_pixel = placement.and_then(|placement| {
            let depth = -self.camera.view()?.transform_point(placement.world_translation)[2];
            gesture::world_per_pixel(perspective, depth, camera::Camera::FOV_Y, self.camera.view_height(), height)
        });
        let handles = per_pixel.zip(placement).and_then(|(per_pixel, placement)| gesture::handles(&placement, request.world_axes, per_pixel));
        // 选择变化时结束手势；按下落在手柄上时开始拖动；Esc 取消；抬手时把最终位移交给页面写入。
        let touch = cfg!(target_os = "android") || input.touch;
        let gesture_frame = GestureFrame {
            inverse: &inverse,
            rect: request.rect,
            height,
            perspective,
            camera: &self.camera,
            handles,
            placement,
            per_pixel,
            selected,
            tolerance: gesture::hit_tolerance(touch),
        };
        // 按下落在近乎平行的轴上：不开始拖动，报告给页面提示。
        outcome.unstable = unstable_axis(&input, &gesture_frame);
        let (write, repaint) = step_gesture(&mut self.dragging, &input, &gesture_frame);
        outcome.write = write;
        outcome.repaint |= repaint;

        // 相机：拖动平移期间固定；右键拖动旋转，未命中手柄的主键拖动也旋转，中键平移，滚轮或双指缩放。
        let dragging = self.dragging.is_some();
        let mut orbit = input.orbit;
        if !dragging {
            orbit += input.drag;
        }
        let mut moved = false;
        if orbit != egui::Vec2::ZERO {
            self.camera.orbit([orbit.x, orbit.y]);
            moved = true;
        }
        if input.pan != egui::Vec2::ZERO {
            let per_pixel = self.camera.view_height() / height;
            self.camera.pan([input.pan.x, input.pan.y], per_pixel);
            moved = true;
        }
        if input.zoom != 0. {
            self.camera.zoom(2f32.powf(input.zoom / WHEEL_ZOOM));
            moved = true;
        }
        outcome.repaint |= moved;

        // 场景：拖动中用临时局部平移预览，子对象跟随；手柄作为叠加层画在场景上方。
        let preview = self.dragging.as_ref().and_then(|drag| scene::world_to_local_translation(drag.placement.parent, drag.current).map(|local| (drag.object_id.as_str(), local)));
        let scene = scene::build_with(document, selected, preview);
        self.diagnostics = scene.diagnostics.clone();
        let hovered = hovered_axis(&input, &inverse, request.rect, handles, per_pixel, gesture::hit_tolerance(touch), self.dragging.is_some());
        let active = self.dragging.as_ref().map(|drag| drag.axis).or(hovered);
        let selection = scene.outline.clone();
        let (edges, outlines, overlays) = handle_overlays(handles, active);
        let (mut edges, mut outlines) = (edges, outlines);
        if let Some(lines) = selection {
            // 选区：深色衬边用两倍线宽画在下方，亮线 2 px 画在上面；两者都沿用场景深度、遵循遮挡。
            edges.push(wire("__selection_edge", lines.clone(), scene::SELECTION_EDGE_COLOR));
            outlines.push(wire("__selection", lines, scene::SELECTION_COLOR));
        }
        outcome.labels = handle_labels(handles, &view_projection, request.rect);
        let geometry_key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            request.geometry_key.hash(&mut hasher);
            hasher.finish()
        };
        let Some(gpu) = self.gpu.as_mut() else { return outcome };
        let rendered = [physical[0].min(gpu.size[0]), physical[1].min(gpu.size[1])];
        // 线宽按逻辑像素给到：亮线 2 px、衬边 4 px（两侧各 1 px）、手柄轴线 2 px。
        let (_, skipped) = gpu.render(&render_state.device, &render_state.queue, &scene, &edges, &outlines, &overlays, scale, &view_projection, self.camera.eye(), geometry_key);
        outcome.limit |= skipped;
        self.frame_seq += 1;
        self.frame = Some(InteractiveFrame { generation: self.generation, frame_seq: self.frame_seq, rendered, inverse });

        // 拾取只接受本帧、本视口内的点击，且只在没有手势时进行；用刚提交的相机和绘制列表求交。
        if self.dragging.is_none()
            && let Some(position) = input.click
            && request.rect.contains(position)
            && let Some(ray) = math::unproject(&inverse, [
                (position.x - request.rect.left()) / request.rect.width().max(1.) * 2. - 1.,
                1. - (position.y - request.rect.top()) / height * 2.,
            ])
        {
            match pick::pick(&scene, &ray) {
                pick::PickOutcome::Hit(hit) => outcome.picked = Some(hit),
                pick::PickOutcome::Miss => {}
                pick::PickOutcome::Limit => outcome.limit = true,
            }
        }
        outcome
    }
}

/// 一帧手势判定所需的相机与投影。
struct GestureFrame<'a> {
    inverse: &'a Mat4,
    rect: egui::Rect,
    height: f32,
    perspective: bool,
    camera: &'a camera::Camera,
    handles: Option<Handles>,
    placement: Option<Placement>,
    per_pixel: Option<f32>,
    selected: Option<&'a str>,
    tolerance: f32,
}

fn screen_ray(frame: &GestureFrame<'_>, position: egui::Pos2) -> Option<Ray> {
    let ndc = [
        (position.x - frame.rect.left()) / frame.rect.width().max(1.) * 2. - 1.,
        1. - (position.y - frame.rect.top()) / frame.height * 2.,
    ];
    math::unproject(frame.inverse, ndc)
}

/// 手势状态机的单步：返回抬手后的写入与是否需要继续重绘。
/// 没有手柄（不可写、非移动工具或没有选中对象）时任何输入都不开始手势。
fn step_gesture(dragging: &mut Option<Dragging>, input: &ViewportInput, frame: &GestureFrame<'_>) -> (Option<GestureWrite>, bool) {
    if dragging.as_ref().is_some_and(|drag| Some(drag.object_id.as_str()) != frame.selected) {
        *dragging = None;
    }
    if dragging.is_none()
        && let (Some(press), Some(handles), Some(placement), Some(per_pixel)) = (input.press, frame.handles, frame.placement, frame.per_pixel)
        && frame.rect.contains(press)
        && let Some(ray) = screen_ray(frame, press)
        && let Some((axis, _, grab)) = gesture::hit_handle(&ray, &handles, per_pixel, frame.tolerance)
        && gesture::axis_stable(&ray, handles.directions[axis.index()])
    {
        *dragging = Some(Dragging {
            object_id: frame.selected.unwrap_or("").to_owned(),
            placement,
            handles,
            axis,
            grab,
            current: placement.world_translation,
        });
    }
    if input.cancel {
        *dragging = None;
        return (None, true);
    }
    let Some(drag) = dragging.as_mut() else { return (None, false) };
    if let Some(moved) = input.pointer.and_then(|position| screen_ray(frame, position))
        .and_then(|ray| gesture::drag_along(&ray, &drag.handles, drag.axis, drag.grab))
    {
        drag.current = moved;
    }
    if !input.released {
        return (None, true);
    }
    let moved = math::sub(drag.current, drag.placement.world_translation).iter().map(|value| value * value).sum::<f32>().sqrt() > MIN_DRAG;
    let write = if moved {
        scene::world_to_local_translation(drag.placement.parent, drag.current)
            .map(|local| GestureWrite { object_id: drag.object_id.clone(), index: drag.placement.index, local })
    } else {
        None
    };
    *dragging = None;
    (write, true)
}

/// 一条世界空间的线框叠加对象。
fn wire(id: &str, lines: Vec<[f32; 3]>, color: [f32; 3]) -> DrawObject {
    DrawObject { id: id.to_owned(), name: String::new(), kind: String::new(), world: Mat4::IDENTITY, shape: Shape::Wire { lines }, color, pickable: false }
}

/// 指针悬停在哪个手柄轴上（没有手势时），用来强调当前轴。
fn hovered_axis(input: &ViewportInput, inverse: &Mat4, rect: egui::Rect, handles: Option<Handles>, per_pixel: Option<f32>, tolerance: f32, dragging: bool) -> Option<Axis> {
    if dragging {
        return None;
    }
    let (Some(pointer), Some(handles), Some(per_pixel)) = (input.pointer, handles, per_pixel) else { return None };
    if !rect.contains(pointer) {
        return None;
    }
    let ndc = [
        (pointer.x - rect.left()) / rect.width().max(1.) * 2. - 1.,
        1. - (pointer.y - rect.top()) / rect.height().max(1.) * 2.,
    ];
    let ray = math::unproject(inverse, ndc)?;
    gesture::hit_handle(&ray, &handles, per_pixel, tolerance).map(|(axis, _, _)| axis)
}

/// 按下落在某条轴上、但射线与它近乎平行：不开始拖动，返回该轴供页面提示。
fn unstable_axis(input: &ViewportInput, frame: &GestureFrame<'_>) -> Option<Axis> {
    let (Some(press), Some(handles), Some(per_pixel)) = (input.press, frame.handles, frame.per_pixel) else { return None };
    if !frame.rect.contains(press) {
        return None;
    }
    let ray = screen_ray(frame, press)?;
    let (axis, _, _) = gesture::hit_handle(&ray, &handles, per_pixel, frame.tolerance)?;
    (!gesture::axis_stable(&ray, handles.directions[axis.index()])).then_some(axis)
}

/// 手柄末端的屏幕位置与轴名，供页面画标注。
fn handle_labels(handles: Option<Handles>, view_projection: &Mat4, rect: egui::Rect) -> Vec<(egui::Pos2, &'static str)> {
    let Some(handles) = handles else { return Vec::new() };
    let mut labels = Vec::with_capacity(3);
    for (index, direction) in handles.directions.iter().enumerate() {
        let tip = [
            handles.origin[0] + direction[0] * (handles.length + handles.tip_length),
            handles.origin[1] + direction[1] * (handles.length + handles.tip_length),
            handles.origin[2] + direction[2] * (handles.length + handles.tip_length),
        ];
        if let Some(ndc) = math::project(view_projection, tip) {
            labels.push((egui::pos2(rect.left() + (ndc[0] + 1.) / 2. * rect.width(), rect.top() + (1. - ndc[1]) / 2. * rect.height()), ["X", "Y", "Z"][index]));
        }
    }
    labels
}

/// 手柄叠加层（轴线用粗线、箭头用圆锥）；悬停或拖动中的轴提亮。选区轮廓由调用方另行加入。
fn handle_overlays(handles: Option<Handles>, active: Option<Axis>) -> (Vec<DrawObject>, Vec<DrawObject>, Vec<DrawObject>) {
    let mut out = Vec::with_capacity(6);
    let Some(handles) = handles else { return (Vec::new(), Vec::new(), out) };
    for (index, axis) in [Axis::X, Axis::Y, Axis::Z].iter().enumerate() {
        let direction = handles.directions[index];
        let end = [
            handles.origin[0] + direction[0] * handles.length,
            handles.origin[1] + direction[1] * handles.length,
            handles.origin[2] + direction[2] * handles.length,
        ];
        let mut color = scene::HANDLE_COLORS[index];
        if active == Some(*axis) {
            color = [color[0] + (1. - color[0]) * 0.35, color[1] + (1. - color[1]) * 0.35, color[2] + (1. - color[2]) * 0.35];
        }
        out.push(wire(&format!("__handle_{index}"), vec![handles.origin, end], color));
        // 箭头：单位圆锥（沿 +Y）转到该轴方向，再按屏幕尺寸换算的半径与长度缩放。
        let rotation = math::Quat::between([0., 1., 0.], direction);
        let world = Mat4::translation(end) * rotation.to_mat4() * Mat4::scaling([handles.tip_radius, handles.tip_length, handles.tip_radius]);
        out.push(DrawObject {
            id: format!("__tip_{index}"),
            name: String::new(),
            kind: String::new(),
            world,
            shape: Shape::Solid { mesh: mesh::Mesh::cone(8) },
            color,
            pickable: false,
        });
    }
    (Vec::new(), Vec::new(), out)
}

impl Viewport {
    /// 世界轴在当前相机下的屏幕方向：三轴示意随轨道相机旋转，缩放与平移不改变它。
    pub(crate) fn axis_gizmo(&self) -> Option<AxisGizmo> {
        let (right, up) = self.camera.basis()?;
        let forward = math::normalize(math::sub(self.camera.target, self.camera.eye()))?;
        let mut directions = [[0.; 2]; 3];
        let mut depth = [0.; 3];
        for (index, axis) in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].iter().enumerate() {
            directions[index] = [math::dot(*axis, right), -math::dot(*axis, up)];
            depth[index] = math::dot(*axis, forward);
        }
        Some(AxisGizmo { directions, depth })
    }
}

/// 设备原因的抬头：错误码、适配器名称与后端。
fn describe(render_state: &RenderState) -> String {
    let info = render_state.adapter.get_info();
    format!("设备未能启用原生 3D 视口（VIEWPORT_DEVICE_UNAVAILABLE）：{} · {:?} / {:?}", info.name, info.backend, info.device_type)
}

/// 触控双指缩放量换算成与滚轮一致的输入：放大一倍等于滚轮 240。
pub(crate) fn touch_zoom(zoom_delta: f32) -> f32 {
    if !zoom_delta.is_finite() || zoom_delta <= 0. {
        return 0.;
    }
    zoom_delta.ln() * (WHEEL_ZOOM / 2f32.ln())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(input: ViewportInput) -> ViewportRequest<'static> {
        ViewportRequest {
            rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300., 200.)),
            pixels_per_point: 1.,
            input,
            framing_key: "",
            geometry_key: "",
            world_axes: true,
            editable: true,
            tool_move: true,
        }
    }

    #[test]
    fn missing_render_state_reports_device_reason_once() {
        let mut viewport = Viewport::new();
        assert!(viewport.image().is_none());
        let outcome = viewport.present(None, &request(ViewportInput::default()), None, None, true);
        assert!(!outcome.repaint && outcome.picked.is_none() && outcome.write.is_none());
        assert!(viewport.reason().is_some_and(|reason| reason.contains("VIEWPORT_DEVICE_UNAVAILABLE")));
        viewport.present(None, &request(ViewportInput::default()), None, None, true);
        assert_eq!(viewport.generation(), 0);
        assert_eq!(viewport.frame_seq(), 0);
        assert!(viewport.diagnostics().is_empty());
    }

    #[test]
    fn touch_zoom_uses_logarithmic_scale_and_rejects_bad_input() {
        assert!((touch_zoom(2.) - 240.).abs() < 1e-3);
        assert!((touch_zoom(0.5) + 240.).abs() < 1e-3);
        assert!((touch_zoom(1.)).abs() < 1e-6);
        assert_eq!(touch_zoom(0.), 0.);
        assert_eq!(touch_zoom(f32::NAN), 0.);
        assert_eq!(touch_zoom(f32::INFINITY), 0.);
    }

    /// 相机在 +Z 方向正对原点、400×400 视口：手柄在屏幕上的位置由 project 换算。
    fn gesture_frame<'a>(camera: &'a camera::Camera, inverse: &'a Mat4, placement: Option<Placement>, selected: Option<&'a str>) -> GestureFrame<'a> {
        let per_pixel = placement.and_then(|placement| {
            let depth = -camera.view()?.transform_point(placement.world_translation)[2];
            gesture::world_per_pixel(true, depth, camera::Camera::FOV_Y, camera.view_height(), 400.)
        });
        GestureFrame {
            inverse,
            rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., 400.)),
            height: 400.,
            perspective: true,
            camera,
            handles: placement.zip(per_pixel).and_then(|(placement, per_pixel)| gesture::handles(&placement, true, per_pixel)),
            placement,
            per_pixel,
            selected,
            tolerance: gesture::hit_tolerance(false),
        }
    }

    fn screen(rect: egui::Rect, ndc: [f32; 2]) -> egui::Pos2 {
        egui::pos2(rect.left() + (ndc[0] + 1.) / 2. * rect.width(), rect.top() + (1. - ndc[1]) / 2. * rect.height())
    }

    #[test]
    fn dragging_a_handle_previews_then_writes_local_translation_on_release() {
        let camera = camera::Camera { target: [0.; 3], yaw: 0., pitch: 0., distance: 10. };
        let inverse = camera.view_projection(1., true).unwrap().inverse().unwrap();
        let placement = Placement { index: 3, world_translation: [0.; 3], world_rotation: math::Quat { x: 0., y: 0., z: 0., w: 1. }, parent: None };
        let frame = gesture_frame(&camera, &inverse, Some(placement), Some("hero"));
        let handles = frame.handles.unwrap();
        let mut dragging = None;
        // 按在 X 手柄中点上。
        let handle_mid = [handles.length * 0.5, 0., 0.];
        let press = screen(frame.rect, math::project(&camera.view_projection(1., true).unwrap(), handle_mid).unwrap());
        let mut input = ViewportInput { press: Some(press), pointer: Some(press), ..Default::default() };
        assert_eq!(step_gesture(&mut dragging, &input, &frame), (None, true));
        assert_eq!(dragging.as_ref().map(|drag| drag.axis), Some(Axis::X));
        // 按下的瞬间对象不跳动：抓取点在手柄中点（72 px × 每像素 0.0207 ≈ 0.75 米的一半），当前位置仍是原点。
        assert_eq!(dragging.as_ref().unwrap().current, [0.; 3]);
        // 拖到更右边：指针射线与 X 轴交于约 2.07 米处，对象沿轴移动 2.07 − 0.75 ≈ 1.33 米。
        let pointer = egui::pos2(300., 200.);
        input = ViewportInput { pointer: Some(pointer), ..Default::default() };
        assert_eq!(step_gesture(&mut dragging, &input, &frame), (None, true));
        assert!((dragging.as_ref().unwrap().current[0] - 1.325).abs() < 1e-2, "{:?}", dragging.as_ref().unwrap().current);
        // 抬手：写入对象在文档里的数组下标与局部平移，手势结束。
        input.released = true;
        let (write, _) = step_gesture(&mut dragging, &input, &frame);
        let write = write.expect("release writes");
        assert_eq!(write.object_id, "hero");
        assert_eq!(write.index, 3);
        assert!((write.local[0] - 1.325).abs() < 1e-2 && write.local[1] == 0. && write.local[2] == 0., "{:?}", write.local);
        assert!(dragging.is_none());
        // 原地按下再抬手：位移小于阈值，不产生写入。
        input = ViewportInput { press: Some(press), pointer: Some(press), ..Default::default() };
        step_gesture(&mut dragging, &input, &frame);
        input = ViewportInput { released: true, ..Default::default() };
        assert_eq!(step_gesture(&mut dragging, &input, &frame), (None, true));
    }

    #[test]
    fn gesture_ignores_presses_off_the_handles_and_cancels_on_escape_or_reselect() {
        let camera = camera::Camera { target: [0.; 3], yaw: 0., pitch: 0., distance: 10. };
        let inverse = camera.view_projection(1., true).unwrap().inverse().unwrap();
        let placement = Placement { index: 0, world_translation: [0.; 3], world_rotation: math::Quat { x: 0., y: 0., z: 0., w: 1. }, parent: None };
        let frame = gesture_frame(&camera, &inverse, Some(placement), Some("hero"));
        let mut dragging = None;
        // 按在空白处不开始手势。
        let off = egui::pos2(40., 40.);
        step_gesture(&mut dragging, &ViewportInput { press: Some(off), pointer: Some(off), ..Default::default() }, &frame);
        assert!(dragging.is_none());
        // 按在手柄上、拖动后按 Esc：取消，不写入。
        let handles = frame.handles.unwrap();
        let press = screen(frame.rect, math::project(&camera.view_projection(1., true).unwrap(), [handles.length * 0.5, 0., 0.]).unwrap());
        step_gesture(&mut dragging, &ViewportInput { press: Some(press), pointer: Some(press), ..Default::default() }, &frame);
        assert!(dragging.is_some());
        step_gesture(&mut dragging, &ViewportInput { pointer: Some(egui::pos2(320., 200.)), ..Default::default() }, &frame);
        assert_eq!(step_gesture(&mut dragging, &ViewportInput { cancel: true, released: true, ..Default::default() }, &frame), (None, true));
        assert!(dragging.is_none());
        // 没有手柄（不可写或非移动工具）时按在手柄位置也不开始。
        let bare = gesture_frame(&camera, &inverse, None, Some("hero"));
        step_gesture(&mut dragging, &ViewportInput { press: Some(press), ..Default::default() }, &bare);
        assert!(dragging.is_none());
        // 拖动中换成别的对象：手势结束。
        step_gesture(&mut dragging, &ViewportInput { press: Some(press), pointer: Some(press), ..Default::default() }, &frame);
        assert!(dragging.is_some());
        let other = gesture_frame(&camera, &inverse, Some(placement), Some("other"));
        assert_eq!(step_gesture(&mut dragging, &ViewportInput { released: true, ..Default::default() }, &other), (None, false));
        assert!(dragging.is_none());
    }

    #[test]
    fn handle_overlays_draw_three_axes_and_tips_with_active_axis_lit() {
            let identity = math::Quat { x: 0., y: 0., z: 0., w: 1. };
        let placement = Placement { index: 0, world_translation: [1., 2., 3.], world_rotation: identity, parent: None };
        let handles = gesture::handles(&placement, true, 0.01).unwrap();
        let (_, _, overlays) = handle_overlays(Some(handles), None);
        assert_eq!(overlays.len(), 6);
        assert_eq!(overlays.iter().filter(|object| matches!(object.shape, Shape::Wire { .. })).count(), 3);
        assert!(overlays.iter().all(|object| !object.pickable));
        let Shape::Wire { lines } = &overlays[0].shape else { panic!("axis line") };
        assert_eq!(lines, &[[1., 2., 3.], [1.72, 2., 3.]]);
        let Shape::Solid { mesh } = &overlays[1].shape else { panic!("tip cone") };
        assert!(mesh.is_valid());
        // 箭头的顶点落在轴线末端再沿轴伸出 tip_length。
        let tip = overlays[1].world.transform_point([0., 1., 0.]);
        assert!((tip[0] - 1.72 - 0.09).abs() < 1e-5 && (tip[1] - 2.).abs() < 1e-5 && (tip[2] - 3.).abs() < 1e-5);
        let (_, _, active) = handle_overlays(Some(handles), Some(Axis::Y));
        assert!(active[2].color[1] > overlays[2].color[1], "拖动中的 Y 轴提亮");
        assert!(handle_overlays(None, None).2.is_empty());
    }
}
