//! 试玩专用光照通道。阴影、天空和场景都使用同一帧的姿态；编辑器无需创建这些资源。
use super::{Geometry, Mat4, Scene, put_f32, put_mat4, put_vec3, uniform_entry, wgpu};
use crate::viewport::math;
use wgpu::*;
#[path = "fps_lights.rs"]
mod fps_lights;
const MAP_SIZE: u32 = 1024;
// 两个矩阵、光方向、四个临时点光，最后三行存探索场景的环境、日光和雾色。
const SUN_BYTES: u64 = 144 + fps_lights::LIGHT_BYTES as u64 + 48;

pub(super) struct Lighting {
    depth_view: TextureView,
    sun: Buffer,
    caster: BindGroup,
    receiver: BindGroup,
    shadow: RenderPipeline,
    world: RenderPipeline,
    terrain: RenderPipeline,
    sky: RenderPipeline,
    pub(super) bursts: super::bursts::Bursts,
}

pub(super) fn material(kind: &str) -> f32 {
    match kind {
        "range-floor" => 1.,
        "range-wall" => 2.,
        "range-cover" => 3.,
        "sentinel-light" | "range-target" => 5.,
        "view" => 6.,
        "view-light" => 7.,
        _ => 4.,
    }
}

impl Lighting {
    pub(super) fn new(device: &Device, frame: &BindGroupLayout, object: &BindGroupLayout) -> Self {
        let shadow_map = device.create_texture(&TextureDescriptor {
            label: Some("fps.sun.depth"),
            size: Extent3d {
                width: MAP_SIZE,
                height: MAP_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_view = shadow_map.create_view(&Default::default());
        let filter = device.create_sampler(&SamplerDescriptor {
            label: Some("fps.sun.pcf"),
            compare: Some(CompareFunction::LessEqual),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let sun = device.create_buffer(&BufferDescriptor {
            label: Some("fps.sun"),
            size: SUN_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // 投影阶段只绑定矩阵，绝不把写入的深度图同时作为纹理读取。
        let caster = device.create_bind_group(&BindGroupDescriptor {
            label: Some("fps.casters"),
            layout: frame,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: sun.as_entire_binding(),
            }],
        });
        let extra = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("fps.sun.layout"),
            entries: &[
                uniform_entry(0, false, SUN_BYTES),
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let receiver = device.create_bind_group(&BindGroupDescriptor {
            label: Some("fps.receivers"),
            layout: &extra,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: sun.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&depth_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&filter),
                },
            ],
        });
        let depth_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("fps.depth.layout"),
            bind_group_layouts: &[Some(frame), Some(object)],
            immediate_size: 0,
        });
        let main_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("fps.color.layout"),
            bind_group_layouts: &[Some(frame), Some(object), Some(&extra)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("fps.battle"),
            source: ShaderSource::Wgsl(
                concat!(include_str!("arena.wgsl"), "\n", include_str!("land.wgsl")).into(),
            ),
        });
        let formats = [Some(ColorTargetState {
            format: TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: ColorWrites::ALL,
        })];
        let vertices = [Some(VertexBufferLayout {
            array_stride: 24,
            step_mode: VertexStepMode::Vertex,
            attributes: &vertex_attr_array![0=>Float32x3,1=>Float32x3],
        })];
        let make = |vs: &str, fs: Option<&str>, background: bool| {
            let depth = fs.is_none();
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(if depth { &depth_layout } else { &main_layout }),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: if background { &[] } else { &vertices },
                },
                primitive: PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(DepthStencilState {
                    format: TextureFormat::Depth32Float,
                    depth_write_enabled: Some(!background),
                    depth_compare: Some(if background {
                        CompareFunction::LessEqual
                    } else {
                        CompareFunction::Less
                    }),
                    stencil: Default::default(),
                    bias: if depth {
                        DepthBiasState {
                            constant: 2,
                            slope_scale: 1.4,
                            clamp: 0.,
                        }
                    } else {
                        Default::default()
                    },
                }),
                multisample: Default::default(),
                fragment: fs.map(|name| FragmentState {
                    module: &shader,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    targets: &formats,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            depth_view,
            sun,
            caster,
            receiver,
            shadow: make("shadow", None, false),
            world: make("surface", Some("lit"), false),
            terrain: make("surface", Some("terrain_lit"), false),
            sky: make("sky_vertex", Some("sky_color"), true),
            bursts: super::bursts::Bursts::new(device, frame),
        }
    }

    pub(super) fn project(
        &self,
        encoder: &mut CommandEncoder,
        queue: &Queue,
        scene: &Scene,
        camera: &Mat4,
        geo: &Geometry,
        objects: &BindGroup,
        stride: u64,
        effects: Option<&crate::viewport::effects::Batch>,
        muzzle: Option<([f32; 3], f32)>,
    ) {
        let [lo, hi] = scene.bounds.unwrap_or([[-12., 0., -16.], [12., 3., 16.]]);
        let explore = scene.presentation.exploration;
        let sky = scene
            .presentation
            .sky
            .unwrap_or_else(|| crate::sky_cycle::sample(15.5, 0.));
        let (center, span, sun) = if explore {
            // 地形按块滚动。以角色附近的网格锚点为中心，不让远处未加载区挤占阴影精度。
            let actor = scene.objects[0].world.transform_point([0.; 3]);
            let anchor = actor.map(|x| (x * 16.).round() / 16.);
            (anchor, 64., sky.direction)
        } else {
            (
                math::scale(math::add(lo, hi), 0.5),
                (math::length(math::sub(hi, lo)) + 2.).clamp(8., 256.),
                math::normalize([-0.69, 0.84, 0.43]).unwrap(),
            )
        };
        let view = Mat4::look_at(
            math::add(center, math::scale(sun, span)),
            center,
            [0., 1., 0.],
        )
        .unwrap();
        let projection = Mat4::orthographic(span, span, 0.05, span * 2.).unwrap();
        let mut bytes = Vec::with_capacity(SUN_BYTES as usize);
        put_mat4(&mut bytes, &(projection * view));
        put_mat4(&mut bytes, &camera.inverse().unwrap_or(Mat4::IDENTITY));
        put_vec3(&mut bytes, sun);
        put_f32(&mut bytes, span * 0.55 / MAP_SIZE as f32);
        fps_lights::append(&mut bytes, effects, muzzle);
        for rgb in [sky.ambient, sky.sun, sky.fog] {
            put_vec3(&mut bytes, rgb);
            put_f32(&mut bytes, if explore { 1. } else { 0. });
        }
        debug_assert_eq!(bytes.len(), SUN_BYTES as usize);
        queue.write_buffer(&self.sun, 0, &bytes);
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("fps.shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &self.depth_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.shadow);
        pass.set_bind_group(0, &self.caster, &[]);
        pass.set_vertex_buffer(0, geo.vertex.slice(..));
        pass.set_index_buffer(geo.index.slice(..), IndexFormat::Uint32);
        // 夜晚完全没有直射光时保留已清空的深度图，省去第二遍几何。
        if explore && sky.direction[1] <= 0. {
            return;
        }
        for draw in &geo.meshes {
            if draw.slot >= super::MAX_SLOTS.saturating_sub(3) {
                continue;
            }
            if explore && scene.objects[draw.slot as usize].kind == "soil" {
                continue;
            }
            // 地面只接收阴影；第一人称武器位于相机空间，不能在整个关卡上投出悬浮阴影。
            if matches!(
                scene.objects[draw.slot as usize].kind.as_str(),
                "view" | "view-light" | "range-floor"
            ) {
                continue;
            }
            pass.set_bind_group(1, objects, &[(draw.slot * stride) as u32]);
            pass.draw_indexed(draw.range.clone(), 0, 0..1);
        }
    }

    pub(super) fn bind(&self, pass: &mut RenderPass<'_>, explore: bool) {
        pass.set_pipeline(if explore { &self.terrain } else { &self.world });
        pass.set_bind_group(2, &self.receiver, &[]);
    }
    pub(super) fn sky(&self, pass: &mut RenderPass<'_>) {
        // 深度恒为 1，只为还未写入几何的像素着色。
        pass.set_pipeline(&self.sky);
        pass.draw(0..3, 0..1);
    }
}
