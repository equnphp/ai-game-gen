//! 视口的 wgpu 资源与离屏绘制：复用 eframe 的 device、queue 与 egui renderer，
//! 在同一队列上先写入带深度的 Rgba8Unorm 离屏纹理，再由 egui 在同一帧采样显示。
//! 颜色按 egui 纹理输入约定输出 sRGB；光照在线性空间完成，着色器里只做一次转换。

use super::{
    math::Mat4,
    mesh,
    scene::{CLEAR_COLOR, Scene, Shape, AXIS_X_COLOR, AXIS_Z_COLOR, GRID_COLOR},
};
use eframe::egui_wgpu::wgpu::{self, FilterMode};
use std::sync::Arc;
// egui renderer 用 epaint 的 parking_lot 封装锁，写锁不返回 Result。
use eframe::egui::mutex::RwLock;
use wgpu::util::DeviceExt;

mod arena;
#[cfg(test)]
mod actor_material_tests;
mod skin;
mod ray_bvh;
mod ray_extent;
mod ray_scene;
mod rays;
#[cfg(test)]
mod ray_verify;
mod local_shadow;
mod shelter;
mod bursts;

/// 每个绘制对象一段：模型矩阵、法线矩阵、颜色。
const OBJECT_BYTES: u64 = 144;
/// 每帧一段：view-proj、相机位置、光方向、粗线参数（线宽像素、视口像素宽高）。
// 原相机段后追加四个点光源。未使用的光源功率写零，旧着色器仍只读取原前缀。
const FRAME_BYTES: u64 = 112 + 4 * 32;
/// 对象槽位初始数量；每个场景对象一个槽位，网格与两条轴线再占三个。
const INITIAL_SLOTS: u64 = 256;
/// 对象槽位的硬上限；超过的对象不绘制。
pub(crate) const MAX_SLOTS: u64 = 16384;
/// 地面网格的半边格数与步长（米）。
const GRID_HALF: i32 = 32;
const GRID_STEP: f32 = 1.;
/// 指向光源的世界方向：左上前方的固定主光。
const LIGHT: [f32; 3] = [0.42, 0.78, 0.46];

const SHADER: &str = r#"
struct Lamp { origin: vec4<f32>, tint: vec4<f32> };
struct Frame { view_proj: mat4x4<f32>, eye: vec4<f32>, light: vec4<f32>, line: vec4<f32>, lamps:array<Lamp,4> };
struct Object { model: mat4x4<f32>, normal: mat4x4<f32>, color: vec4<f32> };
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> object: Object;

struct MeshIn { @location(0) position: vec3<f32>, @location(1) normal: vec3<f32> };
struct MeshOut { @builtin(position) clip: vec4<f32>, @location(0) normal: vec3<f32>, @location(1) world: vec3<f32> };

@vertex
fn vs_mesh(in: MeshIn) -> MeshOut {
    let world = object.model * vec4<f32>(in.position, 1.0);
    var out: MeshOut;
    out.clip = frame.view_proj * world;
    out.normal = (object.normal * vec4<f32>(in.normal, 0.0)).xyz;
    out.world = world.xyz;
    return out;
}

fn to_srgb(linear: vec3<f32>) -> vec3<f32> {
    let higher = 1.055 * pow(max(linear, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(higher, linear * 12.92, linear <= vec3<f32>(0.0031308));
}

// 与资源转台相同的金属度/粗糙度、棚灯、菲涅耳与色调映射。当前预览仅加载三类无贴图材质。
fn lit(n:vec3f,v:vec3f,l:vec3f,albedo:vec3f,spec:vec3f,rough:f32)->vec3f{
    let nl=max(dot(n,l),0.0);
    if nl<=0.0 {return vec3f(0.);}
    let nv=max(dot(n,v),0.01);
    let h=normalize(l+v);
    let nh=clamp(dot(n,h),0.0,1.0);
    let a2=rough*rough*rough*rough;
    let q=nh*nh*(a2-1.)+1.;
    let d=a2/(3.14159265*q*q);
    let k=(rough+1.)*(rough+1.)*0.125;
    let g=(nv/(nv*(1.-k)+k))*(nl/(nl*(1.-k)+k));
    let f=mix(spec,vec3f(1.),pow(1.-clamp(dot(v,h),0.,1.),5.));
    return albedo*(nl/3.14159265)+f*(d*g/(4.*nv));
}

fn model_surface(n:vec3f,v:vec3f,pos:vec3f,base:vec3f,slot:f32,kind:f32)->vec3f{
    let metal=kind==3.;
    let glow=kind==4.;
    let rough=select(select(0.55,0.26,metal),0.2,glow);
    let metallic=select(select(0.06,0.82,metal),0.05,glow);
    let nv=max(dot(n,v),0.01);
    let r=reflect(-v,n);
    let sky=clamp(r.y*0.5+0.5,0.,1.);
    let studio=mix(vec3f(0.032,0.041,0.069),vec3f(0.43,0.54,0.74),sky*sky)
        +vec3f(1.,0.84,0.67)*3.8*pow(max(0.,dot(r,vec3f(-0.82,0.57,0.04))),8./rough)
        +vec3f(0.48,0.76,1.)*3.4*pow(max(0.,dot(r,vec3f(0.74,0.62,-0.26))),8./rough);
    let spec=mix(vec3f(0.04),base,metallic);
    let albedo=base*(1.-metallic);
    let fresnel=mix(spec,vec3f(1.),pow(clamp(1.-nv,0.,1.),5.));
    var c=albedo*(0.15+0.11*n.y)+studio*fresnel*(1.-0.45*rough);
    c+=lit(n,v,vec3f(-0.48,0.80,0.36),albedo,spec,rough)*vec3f(3.9,3.55,3.);
    c+=lit(n,v,vec3f(0.64,0.48,-0.6),albedo,spec,rough)*vec3f(0.78,1.42,2.4);
    for (var i=0u;i<4u;i++){
        let lamp=frame.lamps[i];
        if lamp.origin.w>0. && lamp.tint.w!=slot {
            let delta=lamp.origin.xyz-pos;
            let d2=max(0.00001,dot(delta,delta));
            c+=point_visibility(i,pos,n,delta)*lit(n,v,delta*inverseSqrt(d2),albedo,spec,rough)*lamp.tint.xyz*lamp.origin.w/(d2+lamp.origin.w*0.035);
        }
    }
    if glow { c+=base*(0.52+0.46*nv); }
    let mapped=c*(2.51*c+vec3f(0.03))/(c*(2.43*c+vec3f(0.59))+vec3f(0.14));
    return pow(clamp(mapped,vec3f(0.),vec3f(1.)),vec3f(1./2.2));
}

@fragment
fn fs_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    var n = normalize(in.normal);
    let to_eye = frame.eye.xyz - in.world;
    // 不做背面剔除：法线始终朝向相机，盒体与胶囊从任何角度都有明暗。
    if dot(n, to_eye) < 0.0 { n = -n; }
    let l = normalize(frame.light.xyz);
    let diffuse = max(dot(n, l), 0.0);
    let fill = max(dot(n, -l), 0.0) * 0.22;
    let specular = pow(max(dot(normalize(l + to_eye), n), 0.0), 48.0) * 0.16;
    let base = pow(max(object.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    var linear = base * (0.40 + 0.60 * diffuse + fill) + vec3<f32>(specular);
    // 探索模式中地表有角色接触阴影，植被和岩石使用哑光。地块沿世界坐标连续着色。
    if frame.eye.w <= 0. {
        let actor=vec2f(frame.light.w,frame.line.w);
        if object.color.w==3. {
            let local=in.world.xz-actor;
            let shade=smoothstep(0.12,0.53,length((local+vec2f(0.07,0.09))*vec2f(1.,1.3)));
            let stripe=sin(in.world.x*0.52+in.world.z*0.87)*cos(in.world.z*1.09);
            linear=base*(0.45+0.62*diffuse+0.1*stripe)*mix(0.38,1.,shade);
        } else if object.color.w==2. {
            // 镜头经过树后时为角色保留视线。只裁角色与相机之间的窄走廊。
            let axis=frame.eye.xz-actor;
            let t=dot(in.world.xz-actor,axis)/max(0.001,dot(axis,axis));
            if t>0.06 && t<1.05 && length(in.world.xz-actor-axis*t)<0.63 { discard; }
            linear=base*(vec3f(0.27,0.37,0.48)+vec3f(0.98,0.79,0.56)*diffuse+fill);
        }
    }
    // 第四分量编码模型的自发光归属与材质。手柄、基本体沿用原有分支。
    if object.color.w>=8. {
        let slot=floor(object.color.w/8.);
        let lit_color=model_surface(n,normalize(to_eye),in.world,base,slot,object.color.w-8.*slot);
        if frame.eye.w < 0. {
            return vec4f(mix(lit_color,vec3f(0.59,0.81,0.91),smoothstep(12.,30.,length(to_eye))),1.);
        }
        return vec4f(lit_color,1.);
    }
    for (var i=0u;i<4u;i++) {
        let lamp=frame.lamps[i];
        if lamp.origin.w > 0.0 {
            let delta=lamp.origin.xyz-in.world;
            let d2=max(dot(delta,delta),0.00001);
            let ndl=max(dot(n,delta*inverseSqrt(d2)),0.0);
            linear += point_visibility(i,in.world,n,delta)*(base+vec3<f32>(0.055))*lamp.tint.xyz*ndl*lamp.origin.w/(d2+lamp.origin.w*0.08);
        }
    }
    // 独立世界使用距离雾淡出预取圈；等距和作者视口不受影响。
    if frame.eye.w < 0. {
        let d=length(to_eye);
        let blend=smoothstep(12.,30.,d);
        let fog=vec3f(0.59,0.81,0.91);
        return vec4f(mix(to_srgb(linear),fog,blend),1.);
    }
    return vec4<f32>(to_srgb(linear), 1.0);
}

@vertex
fn vs_line(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return frame.view_proj * object.model * vec4<f32>(position, 1.0);
}


@fragment
fn fs_line() -> @location(0) vec4<f32> {
    return object.color;
}

// 粗线：每个端点带另一端点与所在侧（±1），在屏幕空间按像素宽度展开成四边形；端点在相机后方时丢弃。
struct ThickIn { @location(0) position: vec3<f32>, @location(1) other: vec3<f32>, @location(2) side: f32 };
@vertex
fn vs_thick(in: ThickIn) -> @builtin(position) vec4<f32> {
    let a = frame.view_proj * object.model * vec4<f32>(in.position, 1.0);
    let b = frame.view_proj * object.model * vec4<f32>(in.other, 1.0);
    if (a.w <= 0.0 || b.w <= 0.0) { return vec4<f32>(0.0, 0.0, 4.0, 1.0); }
    let screen_a = vec2<f32>(a.x / a.w * frame.line.y, a.y / a.w * frame.line.z);
    let screen_b = vec2<f32>(b.x / b.w * frame.line.y, b.y / b.w * frame.line.z);
    var direction = screen_b - screen_a;
    let span = length(direction);
    direction = select(vec2<f32>(1.0, 0.0), direction / span, span > 1e-6);
    let normal = vec2<f32>(-direction.y, direction.x);
    let offset_px = normal * in.side * frame.line.x * 0.5;
    let offset_ndc = vec2<f32>(offset_px.x / frame.line.y * 2.0, offset_px.y / frame.line.z * 2.0);
    return vec4<f32>(a.xy + offset_ndc * a.w, a.z, a.w);
}
"#;

struct Draw {
    /// 对象在绘制列表里的序号，对应 uniform 槽位。
    slot: u64,
    range: std::ops::Range<u32>,
}

struct Geometry {
    skin: skin::Batch,
    key: u64,
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    lines: wgpu::Buffer,
    meshes: Vec<Draw>,
    bounds: Vec<[[f32; 3]; 2]>,
    wires: Vec<Draw>,
}

fn put_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_vec3(out: &mut Vec<u8>, value: [f32; 3]) {
    for item in value {
        put_f32(out, item);
    }
}

fn put_mat4(out: &mut Vec<u8>, matrix: &Mat4) {
    for item in matrix.0 {
        put_f32(out, item);
    }
}

/// 一段对象 uniform：模型矩阵、法线矩阵、sRGB 颜色加透明度。
pub(crate) fn object_bytes(world: &Mat4, color: [f32; 3], alpha: f32) -> [u8; 144] {
    let mut out = Vec::with_capacity(144);
    put_mat4(&mut out, world);
    put_mat4(&mut out, &world.normal_matrix().unwrap_or(Mat4::IDENTITY));
    put_vec3(&mut out, color);
    put_f32(&mut out, alpha);
    out.try_into().expect("144 bytes")
}

fn bytes_f32(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn bytes_u32(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn flatten(points: &[[f32; 3]]) -> Vec<f32> {
    points.iter().flat_map(|point| point.iter().copied()).collect()
}

/// 对象 uniform 的槽位步长：144 字节向上对齐到设备的 uniform 偏移对齐要求。
pub(crate) fn slot_stride(alignment: u32) -> u64 {
    let alignment = alignment.max(1) as u64;
    (OBJECT_BYTES + alignment - 1) / alignment * alignment
}

/// 离屏纹理的预算：不超过适配器最大边长，也不超过给定的像素总量（颜色加深度共 8 字节/像素）。
pub(crate) fn budget_size(requested: [u32; 2], max_dimension: u32, max_pixels: u64) -> [u32; 2] {
    let max_dimension = max_dimension.max(1);
    let requested = [requested[0].max(1), requested[1].max(1)];
    let mut factor = 1f64;
    for side in requested {
        factor = factor.min(max_dimension as f64 / side as f64);
    }
    let pixels = requested[0] as u64 * requested[1] as u64;
    if pixels > max_pixels {
        factor = factor.min((max_pixels as f64 / pixels as f64).sqrt());
    }
    let scale = factor.clamp(0., 1.);
    [
        ((requested[0] as f64 * scale).floor() as u32).clamp(1, max_dimension),
        ((requested[1] as f64 * scale).floor() as u32).clamp(1, max_dimension),
    ]
}

/// 创建颜色与深度纹理。
fn create_targets(device: &wgpu::Device, size: [u32; 2]) -> (wgpu::Texture, wgpu::TextureView, wgpu::Texture, wgpu::TextureView) {
    let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
    fn descriptor<'a>(label: &'a str, extent: wgpu::Extent3d, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::TextureDescriptor<'a> {
        wgpu::TextureDescriptor {
            label: Some(label),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        }
    }
    let color = device.create_texture(&descriptor("gamegen.viewport.color", extent, wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC));
    let depth = device.create_texture(&descriptor("gamegen.viewport.depth", extent, wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT));
    let view = color.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
    (color, view, depth, depth_view)
}

/// wgpu 的错误作用域和部分资源读取以 Future 返回；视口没有异步运行时，
/// 用空调车器配合设备轮询同步等待，超过轮次上限按失败处理，避免界面卡死。
fn settle<F: std::future::Future>(mut poll: impl FnMut() -> bool, future: F) -> Option<F::Output> {
    use std::task::Poll;
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    for _ in 0..200 {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return Some(value);
        }
        if !poll() {
            return None;
        }
    }
    None
}

fn wait_device(device: &wgpu::Device) -> impl FnMut() -> bool + '_ {
    move || device.poll(wgpu::PollType::wait_indefinitely()).is_ok()
}

fn object_slots(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, slots: u64, stride: u64) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("gamegen.viewport.objects"),
        size: slots * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gamegen.viewport.objects"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: std::num::NonZeroU64::new(OBJECT_BYTES),
            }),
        }],
    });
    (buffer, bind_group)
}

fn uniform_entry(binding: u32, dynamic: bool, bytes: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: std::num::NonZeroU64::new(bytes),
        },
        count: None,
    }
}

pub(crate) struct Gpu {
    /// 登记到 egui renderer 之后的纹理 id；未登记时为 None。
    texture_id: Option<eframe::egui::TextureId>,
    pub size: [u32; 2],
    color: wgpu::Texture,
    view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    lighting: Option<arena::Lighting>,
    points: local_shadow::Shadows,
    model_sprites:Option<bursts::Bursts>,
    frame_layout: wgpu::BindGroupLayout,
    mesh_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    thick_pipeline: wgpu::RenderPipeline,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    object_layout: wgpu::BindGroupLayout,
    object_buffer: wgpu::Buffer,
    object_bind_group: wgpu::BindGroup,
    slots: u64,
    stride: u64,
    grid: wgpu::Buffer,
    grid_vertices: u32,
    axis_x: wgpu::Buffer,
    axis_z: wgpu::Buffer,
    kernel: skin::Kernel,
    geometry: Option<Geometry>,
}

impl Gpu {
    /// 创建全部 GPU 资源并把离屏视图登记到 egui renderer；任一步失败都带原因返回。
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Result<Gpu, String> {
        let alignment = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let stride = slot_stride(alignment);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (color, view, depth, depth_view) = create_targets(device, size);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gamegen.viewport.shader"),
            source: wgpu::ShaderSource::Wgsl(format!("{SHADER}\n{}",include_str!("draw/point.wgsl")).into()),
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gamegen.viewport.frame"),
            entries: &[uniform_entry(0, false, FRAME_BYTES)],
        });
        let object_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gamegen.viewport.object"),
            entries: &[uniform_entry(0, true, OBJECT_BYTES)],
        });
        let points = local_shadow::Shadows::new(device, &object_layout);
        let surface_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gamegen.viewport.surface"),
            bind_group_layouts: &[Some(&frame_layout), Some(&object_layout), Some(&points.layout)],
            immediate_size: 0,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gamegen.viewport.layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&object_layout)],
            immediate_size: 0,
        });
        let depth_stencil = || wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let color_target = |blend: Option<wgpu::BlendState>| Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let vertex_buffer = |stride: u64, attributes: &'static [wgpu::VertexAttribute]| Some(wgpu::VertexBufferLayout {
            array_stride: stride,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes,
        });
        const MESH_ATTRIBUTES: &[wgpu::VertexAttribute] = &[
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
        ];
        const LINE_ATTRIBUTES: &[wgpu::VertexAttribute] = &[
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
        ];
        const THICK_ATTRIBUTES: &[wgpu::VertexAttribute] = &[
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 24, shader_location: 2 },
        ];
        let mesh_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gamegen.viewport.mesh"),
            layout: Some(&surface_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_mesh"),
                compilation_options: Default::default(),
                buffers: &[vertex_buffer(24, MESH_ATTRIBUTES)],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(depth_stencil()),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_mesh"),
                compilation_options: Default::default(),
                targets: &[color_target(None)],
            }),
            multiview_mask: None,
            cache: None,
        });
        let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gamegen.viewport.lines"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_line"),
                compilation_options: Default::default(),
                buffers: &[vertex_buffer(12, LINE_ATTRIBUTES)],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::LineList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(depth_stencil()),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_line"),
                compilation_options: Default::default(),
                targets: &[color_target(Some(wgpu::BlendState::ALPHA_BLENDING))],
            }),
            multiview_mask: None,
            cache: None,
        });
        // 粗线：三角形列表，深度测试与普通线一致；线宽在顶点阶段按视口像素展开。
        let thick_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gamegen.viewport.thick"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_thick"),
                compilation_options: Default::default(),
                buffers: &[vertex_buffer(28, THICK_ATTRIBUTES)],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(depth_stencil()),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_line"),
                compilation_options: Default::default(),
                targets: &[color_target(Some(wgpu::BlendState::ALPHA_BLENDING))],
            }),
            multiview_mask: None,
            cache: None,
        });
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gamegen.viewport.frame"),
            size: FRAME_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gamegen.viewport.frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: frame_buffer.as_entire_binding() }],
        });
        let (object_buffer, object_bind_group) = object_slots(device, &object_layout, INITIAL_SLOTS, stride);
        let vertex = |label: &str, points: &[[f32; 3]]| device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: &bytes_f32(&flatten(points)),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let grid_points = mesh::grid(GRID_HALF, GRID_STEP);
        let grid_vertices = grid_points.len() as u32;
        let grid = vertex("gamegen.viewport.grid", &grid_points);
        let edge = GRID_HALF as f32 * GRID_STEP;
        let axis_x = vertex("gamegen.viewport.axis_x", &[[-edge, 0., 0.], [edge, 0., 0.]]);
        let axis_z = vertex("gamegen.viewport.axis_z", &[[0., 0., -edge], [0., 0., edge]]);
        // 资源创建里的校验错误不会以返回值出现，用错误作用域收回，再交给「查看设备原因」显示。
        if let Some(error) = settle(wait_device(device), scope.pop()).flatten() {
            return Err(error.to_string());
        }
        Ok(Gpu {
            texture_id: None,
            size,
            color,
            view,
            depth,
            depth_view,
            lighting: None,
            points,
            model_sprites:None,
            frame_layout,
            mesh_pipeline,
            line_pipeline,
            thick_pipeline,
            frame_buffer,
            frame_bind_group,
            object_layout,
            object_buffer,
            object_bind_group,
            slots: INITIAL_SLOTS,
            stride,
            grid,
            grid_vertices,
            axis_x,
            axis_z,
            kernel: skin::Kernel::default(),
            geometry: None,
        })
    }

    /// 把离屏视图登记到 egui renderer；之后 resize 复用同一个纹理 id。
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        renderer: &Arc<RwLock<eframe::egui_wgpu::Renderer>>,
    ) -> Result<eframe::egui::TextureId, String> {
        let id = renderer.write().register_native_texture(device, &self.view, FilterMode::Linear);
        self.texture_id = Some(id);
        Ok(id)
    }

    /// 已登记的 egui 纹理 id。
    pub fn texture_id(&self) -> Option<eframe::egui::TextureId> {
        self.texture_id
    }

    /// 按新预算重建颜色与深度纹理；已登记时把同一个 egui 纹理 id 重新指向新视图。
    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        renderer: &Arc<RwLock<eframe::egui_wgpu::Renderer>>,
        size: [u32; 2],
    ) -> Result<(), String> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (color, view, depth, depth_view) = create_targets(device, size);
        if let Some(id) = self.texture_id {
            renderer.write().update_egui_texture_from_wgpu_texture(device, &view, FilterMode::Linear, id);
        }
        if let Some(error) = settle(wait_device(device), scope.pop()).flatten() {
            return Err(error.to_string());
        }
        self.color = color;
        self.view = view;
        self.depth = depth;
        self.depth_view = depth_view;
        // 旋转手机后必须按新宽高比重建低分辨率射线目标。
        if ray_extent::extent(size) != ray_extent::extent(self.size) {
            self.lighting = None;
        }
        self.size = size;
        Ok(())
    }

    /// 场景几何只随文档版本、内容摘要和选中对象变化；相机变化不重建顶点缓冲。
    fn rebuild_geometry(&mut self, device: &wgpu::Device, scene: &Scene, key: u64) {
        if self.geometry.as_ref().is_some_and(|geometry| geometry.key == key && geometry.skin.matches(scene)) {
            return;
        }
        let mut positions: Vec<f32> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut lines: Vec<f32> = Vec::new();
        let mut meshes = Vec::new();
        let mut wires = Vec::new();
        let mut regions = Vec::new();
        // 仅在本次几何重建内按实际网格引用去重，绝不把地址当跨帧资产身份。
        let mut shared = std::collections::HashMap::<*const super::mesh::Mesh, std::ops::Range<u32>>::new();
        for (slot, object) in scene.objects.iter().enumerate() {
            let slot = slot as u64;
            // 每个蒙皮实例持有独立输出段，不能按绑定网格指针去重。
            let source=match &object.shape {
                Shape::Skinned{skin}=>Some(&skin.bind.mesh),
                other=>other.mesh(),
            };
            if let Some(mesh) = source {
                let key = std::ptr::from_ref(mesh);
                if let Some(range) = shared.get(&key) {
                    meshes.push(Draw { slot, range: range.clone() });
                    continue;
                }
                if mesh.is_valid() {
                    let base = (positions.len() / 6) as u32;
                    if let Shape::Skinned{skin}=&object.shape{
                        regions.push(skin::Region::new(slot as usize,base,skin));
                    }
                    for (position, normal) in mesh.positions.iter().zip(&mesh.normals) {
                        positions.extend_from_slice(position);
                        positions.extend_from_slice(normal);
                    }
                    let start = indices.len() as u32;
                    indices.extend(mesh.indices.iter().map(|index| index + base));
                    let range = start..indices.len() as u32;
                    if matches!(&object.shape, Shape::Shared { .. }) {
                        shared.insert(key, range.clone());
                    }
                    meshes.push(Draw { slot, range });
                }
            } else if let Shape::Wire { lines: object_lines } = &object.shape {
                // 纯挂点保留场景槽位，不能生成零长度绘制或绑定空线缓冲区。
                if object_lines.is_empty() { continue; }
                let start = (lines.len() / 3) as u32;
                lines.extend(flatten(object_lines));
                wires.push(Draw { slot, range: start..(lines.len() / 3) as u32 });
            }
        }
        let mut usage=wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        if self.kernel.supports(device,&regions,positions.len() as u64 *4){usage|=wgpu::BufferUsages::STORAGE;}
        #[cfg(test)]
        {usage|=wgpu::BufferUsages::COPY_SRC;}
        let vertex = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gamegen.viewport.mesh_vertices"),
            contents: &bytes_f32(&positions),
            usage,
        });
        let skin=skin::Batch::new(device,&self.kernel,regions,&vertex);
        let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gamegen.viewport.mesh_indices"),
            contents: &bytes_u32(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let line_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gamegen.viewport.wire_vertices"),
            contents: &bytes_f32(&lines),
            usage: wgpu::BufferUsages::VERTEX,
        });
        // 几何不变时仅变换包围盒，避免为每个灯面重新遍历全部顶点。
        let bounds = meshes.iter().map(|d| super::scene::local_bounds(&scene.objects[d.slot as usize].shape)).collect();
        self.geometry = Some(Geometry { skin, key, vertex, index, lines: line_buffer, meshes, bounds, wires });
    }

    /// 把一帧场景画进离屏纹理并在同一队列提交；返回实际提交的对象数与是否有对象因槽位上限被跳过。
    /// 三个通道：场景（清屏）；选区轮廓（沿用场景深度，遵循遮挡）；手柄（清空深度，始终可见）。
    /// 轮廓与手柄轴线用粗线，线宽按 line_width_px（设备像素）展开。
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        edges: &[crate::viewport::scene::DrawObject],
        outlines: &[crate::viewport::scene::DrawObject],
        handles: &[crate::viewport::scene::DrawObject],
        line_width_px: f32,
        view_proj: &Mat4,
        eye: [f32; 3],
        key: u64,
        effects: Option<&super::effects::Batch>,
    ) -> (usize, bool) {
        // 由调用方明示运行场景，开发视口即便出现同名标签也保留原导线和材质。
        let explore = scene.presentation.exploration;
        let guides = effects.is_none() && !explore;
        let helpers=3+(edges.len()+outlines.len()+handles.len()) as u64;
        let needed=scene.objects.len() as u64+helpers;
        if needed > self.slots {
            let grown = needed.min(MAX_SLOTS).next_power_of_two();
            if grown > self.slots {
                let (buffer, bind_group) = object_slots(device, &self.object_layout, grown, self.stride);
                self.object_buffer = buffer;
                self.object_bind_group = bind_group;
                self.slots = grown;
            }
        }
        let drawn = scene.objects.len().min(self.slots.saturating_sub(helpers) as usize);
        // 写入顺序为场景、网格和两条轴线、选框衬边、亮边、手柄。漏掉中间三槽会把箭头画成原点处的单位锥。
        let [edge_base,outline_base,handle_base]=super::presentation::overlay_slots(drawn,edges.len(),outlines.len());
        self.rebuild_geometry(device, scene, key);
        // 角色置首，固定拓扑只在跨块时上传索引。其余帧仅写入本次骨骼姿态的顶点段。
        if explore && let Some(geo)=&self.geometry
            && !matches!(scene.objects.first().map(|o|&o.shape),Some(Shape::Skinned{..}))
            && let Some(body)=scene.objects.first().and_then(|o|o.shape.mesh()) {
            let mut vertices=Vec::with_capacity(body.positions.len()*6);
            for (p,n) in body.positions.iter().zip(&body.normals) {
                vertices.extend_from_slice(p);
                vertices.extend_from_slice(n);
            }
            if !vertices.is_empty() && vertices.len() as u64 * 4 <= geo.vertex.size() {
                queue.write_buffer(&geo.vertex,0,&bytes_f32(&vertices));
            }
        }
        // 枪口与命中灯仅由第一人称效果批次供给，普通作者视口继续沿用原有材质。
        let fps = effects.is_some();
        // 探索与竞技共用一张深度图，使用各自的接收材质。普通作者视口不分配此通道。
        if (fps || explore) && self.lighting.is_none() {
            self.lighting = Some(arena::Lighting::new(device, &self.frame_layout, &self.object_layout, &self.points.layout, self.size));
        } else if !fps && !explore {
            self.lighting = None;
        }

        let sprites=if !fps && !scene.presentation.particles.is_empty(){
            self.model_sprites.get_or_insert_with(||bursts::Bursts::new(device,&self.frame_layout));
            Some(scene.presentation.sprites(eye))
        }else{None};

        // 每帧 uniforms：view-proj、相机位置、光方向、粗线参数（线宽设备像素、视口像素宽、高）。
        // 衬边通道用两倍线宽单独写一次，亮线与手柄通道再写一次。
        let frame_bytes = |width: f32| {
            let mut frame = Vec::with_capacity(FRAME_BYTES as usize);
            put_mat4(&mut frame, view_proj);
            put_vec3(&mut frame, eye);
            // 复用两个未用的分量传递角色地面坐标，不扩大原有 uniform 布局。
            let actor=scene.objects.first().filter(|_|explore).map(|o|o.world.transform_point([0.;3])).unwrap_or([0.;3]);
            put_f32(&mut frame, if !explore {1.} else if view_proj.0[15] != 1. {-1.} else {0.});
            put_vec3(&mut frame, LIGHT);
            put_f32(&mut frame, actor[0]);
            put_vec3(&mut frame, [width.max(1.), self.size[0] as f32, self.size[1] as f32]);
            put_f32(&mut frame, actor[2]);
            for &(point,tint,power,emitter) in scene.presentation.lights.iter().take(4){
                put_vec3(&mut frame,point);put_f32(&mut frame,power);
                put_vec3(&mut frame,tint);put_f32(&mut frame,(emitter+1) as f32);
            }
            frame.resize(FRAME_BYTES as usize,0);
            frame
        };

        let mut objects = Vec::with_capacity((self.slots * self.stride) as usize);
        let mut push_slot = |world: &Mat4, color: [f32; 3], alpha: f32| {
            objects.extend_from_slice(&object_bytes(world, color, alpha));
            objects.resize(objects.len() + (self.stride - OBJECT_BYTES) as usize, 0);
        };
        for (slot,object) in scene.objects.iter().take(drawn).enumerate() {
            let tag = if fps { arena::material(&object.kind) }
                else if explore && object.kind=="soil" {3.}
                else if explore && object.kind=="foliage" {2.}
                else {scene.presentation.materials.get(&slot).map_or(1.,|kind|*kind+8.*(slot+1) as f32)};
            push_slot(&object.world, object.color, tag);
        }
        for color in [GRID_COLOR, AXIS_X_COLOR, AXIS_Z_COLOR] {
            push_slot(&Mat4::IDENTITY, color, 1.);
        }
        for object in edges.iter().chain(outlines).chain(handles) {
            push_slot(&object.world, object.color, 1.);
        }
        queue.write_buffer(&self.object_buffer, 0, &objects);

        // 叠加层几何每帧重建：只有轮廓和几个手柄，代价可以忽略。
        let mut edge_thick = ThickLines::default();
        for (index, object) in edges.iter().enumerate() {
            if let Shape::Wire { lines } = &object.shape {
                edge_thick.push(lines, edge_base + index as u64);
            }
        }
        let mut outline_thick = ThickLines::default();
        for (index, object) in outlines.iter().enumerate() {
            if let Shape::Wire { lines } = &object.shape {
                outline_thick.push(lines, outline_base + index as u64);
            }
        }
        let mut handle_meshes: VertexMeshes = Default::default();
        let mut handle_thick = ThickLines::default();
        for (index, object) in handles.iter().enumerate() {
            match &object.shape {
                Shape::Solid { mesh } if mesh.is_valid() => handle_meshes.push(mesh, handle_base + index as u64),
                Shape::Wire { lines } => handle_thick.push(lines, handle_base + index as u64),
                Shape::Solid { .. } | Shape::Shared { .. } | Shape::Skinned { .. } => {}
            }
        }
        let edge_buffer = edge_thick.upload(device, "gamegen.viewport.outline_edge");
        let outline_buffer = outline_thick.upload(device, "gamegen.viewport.outline");
        let handle_vertex = handle_meshes.upload_vertices(device, "gamegen.viewport.handle_vertices");
        let handle_index = handle_meshes.upload_indices(device, "gamegen.viewport.handle_indices");
        let handle_lines = handle_thick.upload(device, "gamegen.viewport.handle_lines");

        let clear = if explore {
            let [r,g,b]=scene.presentation.sky.map_or([0.59,0.81,0.91],|s|s.fog);
            wgpu::Color {r:r as f64,g:g as f64,b:b as f64,a:1.}
        }
            else {wgpu::Color { r: CLEAR_COLOR[0] as f64, g: CLEAR_COLOR[1] as f64, b: CLEAR_COLOR[2] as f64, a: 1. }};
        let color = |load: wgpu::LoadOp<wgpu::Color>| wgpu::RenderPassColorAttachment {
            view: &self.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        };
        let depth = |load: wgpu::LoadOp<f32>| wgpu::RenderPassDepthStencilAttachment {
            view: &self.depth_view,
            depth_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        };
        queue.write_buffer(&self.frame_buffer, 0, &frame_bytes(line_width_px * 2.));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gamegen.viewport.frame") });
        if let Some(geo) = self.geometry.as_mut().filter(|g| !g.meshes.is_empty()) {
            // 同一提交中先蒙皮，再投影日光与点光阴影，最后执行颜色通道。
            geo.skin.encode(&self.kernel,&mut encoder,queue,scene,&geo.vertex);
            let flashes = self.lighting.as_mut().map(|light| light.project(
                &mut encoder, queue, scene, view_proj, eye, geo, &self.frame_bind_group, &self.object_bind_group, drawn,
                self.stride, effects, scene.presentation.muzzle));
            self.points.project(&mut encoder, queue, scene, geo, &self.object_bind_group,
                self.stride, drawn, flashes.filter(|_| fps));
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gamegen.viewport.pass"),
                color_attachments: &[Some(color(wgpu::LoadOp::Clear(clear)))],
                depth_stencil_attachment: Some(depth(wgpu::LoadOp::Clear(1.0))),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(0., 0., self.size[0] as f32, self.size[1] as f32, 0., 1.);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            // 没有对应几何时不绑定空缓冲：wgpu 不允许空缓冲切片。
            if let Some(geometry) = self.geometry.as_ref().filter(|geometry| !geometry.meshes.is_empty()) {
                // 不透明网格先画，深度测试遮挡后面的对象。
                if let Some(light) = &self.lighting {
                    light.bind(&mut pass,explore);
                } else {
                    pass.set_pipeline(&self.mesh_pipeline);
                }
                pass.set_bind_group(2, &self.points.receiver, &[]);
                pass.set_vertex_buffer(0, geometry.vertex.slice(..));
                pass.set_index_buffer(geometry.index.slice(..), wgpu::IndexFormat::Uint32);
                for draw in geometry.meshes.iter().filter(|d|d.slot < drawn as u64) {
                    pass.set_bind_group(1, &self.object_bind_group, &[(draw.slot * self.stride) as u32]);
                    pass.draw_indexed(draw.range.clone(), 0, 0..1);
                }
                if let Some(light) = &self.lighting {
                    light.sky(&mut pass, scene.presentation.weather);
                    if let Some(batch) = effects {
                        light.bursts.draw(&mut pass, queue, &self.frame_bind_group, batch);
                    }
                }
            }
            if let (Some(pipeline),Some(batch))=(&self.model_sprites,&sprites){
                pipeline.draw(&mut pass,queue,&self.frame_bind_group,batch);
            }
            pass.set_pipeline(&self.line_pipeline);
            if guides {
            for (slot, buffer, count) in [
                (drawn as u64, &self.grid, self.grid_vertices),
                (drawn as u64 + 1, &self.axis_x, 2),
                (drawn as u64 + 2, &self.axis_z, 2),
            ] {
                pass.set_bind_group(1, &self.object_bind_group, &[(slot * self.stride) as u32]);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..count, 0..1);
            }
            }
            if let Some(geometry) = self.geometry.as_ref().filter(|geometry| !geometry.wires.is_empty()) {
                pass.set_vertex_buffer(0, geometry.lines.slice(..));
                for draw in geometry.wires.iter().filter(|d|d.slot < drawn as u64) {
                    pass.set_bind_group(1, &self.object_bind_group, &[(draw.slot * self.stride) as u32]);
                    pass.draw(draw.range.clone(), 0..1);
                }
            }
        }
        queue.submit(Some(encoder.finish()));
        // 选区衬边：两倍线宽、深色，先于亮线画；同样沿用场景深度。
        if let Some(edge) = edge_buffer {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gamegen.viewport.outline_edge") });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("gamegen.viewport.outline_edge"),
                    color_attachments: &[Some(color(wgpu::LoadOp::Load))],
                    depth_stencil_attachment: Some(depth(wgpu::LoadOp::Load)),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_viewport(0., 0., self.size[0] as f32, self.size[1] as f32, 0., 1.);
                pass.set_bind_group(0, &self.frame_bind_group, &[]);
                pass.set_pipeline(&self.thick_pipeline);
                pass.set_vertex_buffer(0, edge.slice(..));
                for draw in &edge_thick.draws {
                    pass.set_bind_group(1, &self.object_bind_group, &[(draw.slot * self.stride) as u32]);
                    pass.draw(draw.range.clone(), 0..1);
                }
            }
            queue.submit(Some(encoder.finish()));
        }
        // 亮线与手柄通道：线宽回到给定值。
        queue.write_buffer(&self.frame_buffer, 0, &frame_bytes(line_width_px));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gamegen.viewport.overlay") });
        // 选区轮廓：颜色与深度都沿用场景结果，被前景对象遮挡时不显示。
        if outline_buffer.is_some() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gamegen.viewport.outline"),
                color_attachments: &[Some(color(wgpu::LoadOp::Load))],
                depth_stencil_attachment: Some(depth(wgpu::LoadOp::Load)),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(0., 0., self.size[0] as f32, self.size[1] as f32, 0., 1.);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_pipeline(&self.thick_pipeline);
            pass.set_vertex_buffer(0, outline_buffer.as_ref().expect("outline buffer").slice(..));
            for draw in &outline_thick.draws {
                pass.set_bind_group(1, &self.object_bind_group, &[(draw.slot * self.stride) as u32]);
                pass.draw(draw.range.clone(), 0..1);
            }
        }
        // 手柄：清空深度后画在场景上方。
        if !handles.is_empty() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gamegen.viewport.handles"),
                color_attachments: &[Some(color(wgpu::LoadOp::Load))],
                depth_stencil_attachment: Some(depth(wgpu::LoadOp::Clear(1.0))),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(0., 0., self.size[0] as f32, self.size[1] as f32, 0., 1.);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            if let (Some(vertex), Some(index)) = (handle_vertex, handle_index) {
                pass.set_pipeline(&self.mesh_pipeline);
                pass.set_bind_group(2, &self.points.receiver, &[]);
                pass.set_vertex_buffer(0, vertex.slice(..));
                pass.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
                for draw in &handle_meshes.draws {
                    pass.set_bind_group(1, &self.object_bind_group, &[(draw.slot * self.stride) as u32]);
                    pass.draw_indexed(draw.range.clone(), 0, 0..1);
                }
            }
            if let Some(lines) = handle_lines {
                pass.set_pipeline(&self.thick_pipeline);
                pass.set_vertex_buffer(0, lines.slice(..));
                for draw in &handle_thick.draws {
                    pass.set_bind_group(1, &self.object_bind_group, &[(draw.slot * self.stride) as u32]);
                    pass.draw(draw.range.clone(), 0..1);
                }
            }
        }
        queue.submit(Some(encoder.finish()));
        (drawn, drawn < scene.objects.len())
    }
}

/// 粗线顶点：每段线四个顶点（本端点、另一端点、所在侧），两个三角形。
#[derive(Default)]
struct ThickLines {
    positions: Vec<f32>,
    draws: Vec<Draw>,
}

impl ThickLines {
    fn push(&mut self, lines: &[[f32; 3]], slot: u64) {
        let start = (self.positions.len() / 7) as u32;
        for pair in lines.chunks_exact(2) {
            let (a, b) = (pair[0], pair[1]);
            // 每段线六个顶点：两个三角形 (a-, a+, b+) 与 (a-, b+, b-)。
            for (point, other, side) in [(a, b, -1.), (a, b, 1.), (b, a, 1.), (a, b, -1.), (b, a, 1.), (b, a, -1.)] {
                self.positions.extend_from_slice(&point);
                self.positions.extend_from_slice(&other);
                self.positions.push(side);
            }
        }
        let end = (self.positions.len() / 7) as u32;
        if end > start {
            self.draws.push(Draw { slot, range: start..end });
        }
    }

    fn upload(&self, device: &wgpu::Device, label: &str) -> Option<wgpu::Buffer> {
        if self.draws.is_empty() {
            return None;
        }
        Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: &bytes_f32(&self.positions),
            usage: wgpu::BufferUsages::VERTEX,
        }))
    }
}

/// 叠加层三角网格：顶点按槽位登记，索引用同一段范围逐槽位绘制。
#[derive(Default)]
struct VertexMeshes {
    positions: Vec<f32>,
    indices: Vec<u32>,
    draws: Vec<Draw>,
}

impl VertexMeshes {
    fn push(&mut self, mesh: &crate::viewport::mesh::Mesh, slot: u64) {
        let base = (self.positions.len() / 6) as u32;
        for (position, normal) in mesh.positions.iter().zip(&mesh.normals) {
            self.positions.extend_from_slice(position);
            self.positions.extend_from_slice(normal);
        }
        let start = self.indices.len() as u32;
        self.indices.extend(mesh.indices.iter().map(|index| index + base));
        self.draws.push(Draw { slot, range: start..self.indices.len() as u32 });
    }

    fn upload_vertices(&self, device: &wgpu::Device, label: &str) -> Option<wgpu::Buffer> {
        self.upload(device, label, &self.positions)
    }

    fn upload_indices(&self, device: &wgpu::Device, label: &str) -> Option<wgpu::Buffer> {
        if self.draws.is_empty() {
            return None;
        }
        Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: &bytes_u32(&self.indices),
            usage: wgpu::BufferUsages::INDEX,
        }))
    }

    fn upload(&self, device: &wgpu::Device, label: &str, contents: &[f32]) -> Option<wgpu::Buffer> {
        if self.draws.is_empty() {
            return None;
        }
        Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: &bytes_f32(contents),
            usage: wgpu::BufferUsages::VERTEX,
        }))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    include!("draw/ray_probe.rs");
    include!("draw/lighting_tests.rs");

    pub(in crate::viewport) fn read_pixels(device:&wgpu::Device,queue:&wgpu::Queue,gpu:&Gpu)->Vec<u8>{
        let [width,height]=gpu.size.map(|n|n as usize);
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewport.readback"),
            size: (width * 4 * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu.color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &output,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some((width * 4) as u32),
                    rows_per_image: Some(height as u32),
                },
            },
            wgpu::Extent3d {
                width: width as u32,
                height: height as u32,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let slice = output.slice(..);
        slice.map_async(wgpu::MapMode::Read, |x| x.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let pixels = slice.get_mapped_range().unwrap();
        pixels.to_vec()
    }

    #[test]
    fn object_stride_rounds_up_to_alignment() {
        assert_eq!(slot_stride(256), 256);
        assert_eq!(slot_stride(1), 144);
        assert_eq!(slot_stride(64), 192);
        assert_eq!(slot_stride(0), 144);
    }

    #[test]
    fn budget_size_clamps_to_dimension_and_pixel_total() {
        assert_eq!(budget_size([800, 600], 4096, 8_000_000), [800, 600]);
        assert_eq!(budget_size([8000, 6000], 4096, 100_000_000), [4096, 3072]);
        assert_eq!(budget_size([4000, 4000], 8192, 8_000_000), [2828, 2828]);
        assert_eq!(budget_size([0, 0], 4096, 8_000_000), [1, 1]);
        assert_eq!(budget_size([10, 10], 0, 0), [1, 1]);
        assert_eq!(budget_size([100, 50], 4096, 1), [1, 1]);
    }

    /// 设备冒烟：在真实 wgpu 设备上创建视口资源、画一帧并读回像素。
    /// 需要本机有图形适配器，默认不跑：cargo test --lib viewport -- --ignored
    #[test]
    #[ignore = "需要真实图形适配器"]
    fn device_smoke_draws_scene_into_offscreen_texture() {
        use crate::viewport::{camera::Camera, scene};
        use serde_json::json;
        let Some((_instance, device, queue)) = headless_device() else {
            eprintln!("没有可用的图形适配器，跳过设备冒烟");
            return;
        };
        let (width, height) = (160u32, 120u32);
        let mut gpu = Gpu::new(&device, [width, height]).expect("视口资源创建");
        let scene = scene::build(Some(&json!({"body": {"objects": [{
            "id": "11111111-1111-4111-8111-111111111111", "name": "地面", "kind": "static",
            "collider": {"shape": "box", "size": [4, 1, 4]},
            "transform": {"translation": [0, -0.5, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}]}})), None);
        let camera = Camera::frame(scene.bounds);
        let view_projection = camera.view_projection(width as f32 / height as f32, true).unwrap();
        let (drawn, skipped) = gpu.render(&device, &queue, &scene, &[], &[], &[], 2., &view_projection, camera.eye(), 7,None);
        assert_eq!((drawn, skipped), (1, false));
        let row = ((width * 4 + 255) / 256) * 256;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gamegen.viewport.readback"),
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gamegen.viewport.readback") });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &gpu.color, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) } },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        queue.submit(Some(encoder.finish()));
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| ());
        assert!(device.poll(wgpu::PollType::wait_indefinitely()).is_ok());
        let pixels = slice.get_mapped_range().expect("读回像素");
        let at = |x: usize, y: usize| &pixels[y * row as usize + x * 4..y * row as usize + x * 4 + 4];
        let clear = [26u8, 48, 70, 255];
        // 取景让地面盒子占满画面：中心像素是带光照的盒子颜色，不透明；清屏色是视口底色。
        let center = at(80, 60);
        assert_ne!(center, &clear[..], "中心应画出盒子");
        assert_eq!(center[3], 255, "不透明输出");
        // 盒子颜色偏蓝灰：蓝色分量高于红色，且与清屏色的蓝色明显不同。
        assert!(center[2] > center[0] && (center[2] as i32 - clear[2] as i32).abs() > 20, "中心像素 {center:?}");
    }

    /// 无窗口请求一个适配器和设备；没有图形适配器时返回 None。
    pub(in crate::viewport) fn headless_device() -> Option<(wgpu::Instance, wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = settle(|| instance.poll_all(true), instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: true,
        }))?.ok()?;
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("gamegen.viewport.smoke"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: Default::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: Default::default(),
        };
        let (device, queue) = settle(|| instance.poll_all(true), adapter.request_device(&descriptor))?.ok()?;
        Some((instance, device, queue))
    }

    #[test]
    fn object_bytes_lay_out_model_normal_and_color() {
        let world = Mat4::translation([2., 3., 4.]);
        let bytes = object_bytes(&world, [0.5, 0.25, 1.], 1.);
        assert_eq!(bytes.len(), 144);
        let f32_at = |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(f32_at(48), 2.);
        assert_eq!(f32_at(52), 3.);
        assert_eq!(f32_at(56), 4.);
        assert_eq!(f32_at(64), 1.);
        assert_eq!(f32_at(128), 0.5);
        assert_eq!(f32_at(136), 1.);
        assert_eq!(f32_at(140), 1.);
    }

    #[test]
    fn byte_packing_is_little_endian_and_packed() {
        let mut out = Vec::new();
        put_f32(&mut out, 1.);
        assert_eq!(out, vec![0, 0, 128, 63]);
        out.clear();
        put_mat4(&mut out, &Mat4::translation([2., 3., 4.]));
        assert_eq!(out.len(), 64);
        assert_eq!(&out[48..52], &2f32.to_le_bytes());
        assert_eq!(bytes_u32(&[1, 256]), vec![1, 0, 0, 0, 0, 1, 0, 0]);
        assert_eq!(flatten(&[[1., 2., 3.]]), vec![1., 2., 3.]);
    }
}
