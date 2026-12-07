//! 原生 3D 视口：场景绘制数据、相机、离屏渲染与同一帧的 CPU 拾取。
//!
//! 合同 authoring-3d-native-viewport.1 的 V1：复用 eframe 的 wgpu 设备，在带深度的
//! 离屏纹理里画自有基本体，egui 在同一帧采样显示；点击用同一帧的相机和绘制列表做
//! CPU 三角形命中，结果按对象 UUID 接到场景树。设备不符时保留原因并停用视口，
//! 场景树和属性编辑不受影响。

mod camera;
mod draw;
mod math;
mod mesh;
mod pick;
mod scene;

use crate::scene_panel::ViewportInput;
use eframe::egui_wgpu::RenderState;
use math::Mat4;
use scene::PickHit;

/// 桌面离屏纹理的像素预算（颜色加深度共 8 字节/像素，约 64 MiB）。
const DESKTOP_PIXEL_BUDGET: u64 = 8_388_608;
/// Android 的像素预算（约 16 MiB）。
const PHONE_PIXEL_BUDGET: u64 = 2_097_152;
/// 滚轮每 240 像素缩放一倍；正值拉近。
const WHEEL_ZOOM: f32 = 240.;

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
}

/// 一帧的产出：拾取结果与是否需要继续重绘。
#[derive(Clone, Debug, Default)]
pub(crate) struct PresentOutcome {
    pub picked: Option<PickHit>,
    /// 拾取超出三角形预算或对象超出绘制槽位。
    pub limit: bool,
    pub repaint: bool,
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
}

// 代次、帧号和诊断由 V2 手势协议层读取（锚点校验与资源提示）。
#[allow(dead_code)]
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

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn frame_seq(&self) -> u64 {
        self.frame_seq
    }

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

    /// 处理一帧：输入调整相机 → 渲染到离屏纹理 → 用同一帧的投影做拾取。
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

        // 相机：拖动旋转、平移、滚轮或双指缩放；有输入就要求下一帧继续重绘。
        let input = request.input;
        let mut moved = false;
        if input.orbit != egui::Vec2::ZERO {
            self.camera.orbit([input.orbit.x, input.orbit.y]);
            moved = true;
        }
        if input.pan != egui::Vec2::ZERO {
            let per_pixel = self.camera.view_height() / request.rect.height().max(1.);
            self.camera.pan([input.pan.x, input.pan.y], per_pixel);
            moved = true;
        }
        if input.zoom != 0. {
            self.camera.zoom(2f32.powf(input.zoom / WHEEL_ZOOM));
            moved = true;
        }
        outcome.repaint = moved;

        let scene = scene::build(document, selected);
        self.diagnostics = scene.diagnostics.clone();
        if self.framed.as_deref() != Some(request.framing_key) {
            self.camera = camera::Camera::frame(scene.bounds);
            self.framed = Some(request.framing_key.to_owned());
        }
        let Some(gpu) = self.gpu.as_mut() else { return outcome };
        let rendered = [physical[0].min(gpu.size[0]), physical[1].min(gpu.size[1])];
        let aspect = rendered[0] as f32 / rendered[1] as f32;
        let reason = "相机投影不可逆或含非有限值（VIEWPORT_INVALID_TRANSFORM）";
        let Some(view_projection) = self.camera.view_projection(aspect, perspective) else {
            self.reason = Some(reason.to_owned());
            return outcome;
        };
        let Some(inverse) = view_projection.inverse() else {
            self.reason = Some(reason.to_owned());
            return outcome;
        };
        let geometry_key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            request.geometry_key.hash(&mut hasher);
            hasher.finish()
        };
        let (_, skipped) = gpu.render(&render_state.device, &render_state.queue, &scene, &view_projection, self.camera.eye(), geometry_key);
        outcome.limit |= skipped;
        self.frame_seq += 1;
        self.frame = Some(InteractiveFrame { generation: self.generation, frame_seq: self.frame_seq, rendered, inverse });

        // 拾取只接受本帧、本视口内的点击；用刚提交的相机和绘制列表求交。
        if let Some(position) = input.click
            && request.rect.contains(position)
        {
            let ndc = [
                (position.x - request.rect.left()) / request.rect.width().max(1.) * 2. - 1.,
                1. - (position.y - request.rect.top()) / request.rect.height().max(1.) * 2.,
            ];
            if let Some(ray) = math::unproject(&inverse, ndc) {
                match pick::pick(&scene, &ray) {
                    pick::PickOutcome::Hit(hit) => outcome.picked = Some(hit),
                    pick::PickOutcome::Miss => {}
                    pick::PickOutcome::Limit => outcome.limit = true,
                }
            }
        }
        outcome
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
        }
    }

    #[test]
    fn missing_render_state_reports_device_reason_once() {
        let mut viewport = Viewport::new();
        assert!(viewport.image().is_none());
        let outcome = viewport.present(None, &request(ViewportInput::default()), None, None, true);
        assert!(!outcome.repaint && outcome.picked.is_none());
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
}
