//! 同帧正上方深度决定降水暴露度。镜面只重绘湿地上方物体，不递归读取主颜色纹理。
use super::{Geometry, Mat4, Scene, put_f32, put_mat4, put_vec3, wgpu};
use crate::viewport::{math, scene};
use wgpu::*;
type V = [f32; 3];
const ROOF: u32 = 512;
const WIDTH: u32 = 512;
const HEIGHT: u32 = 384;
const SPAN: f32 = 48.;
const REACH: f32 = 128.;

#[derive(PartialEq)]
struct RoofKey {
    geometry: u64,
    projection: Mat4,
    casters: Vec<(u64, Mat4)>,
}

pub(super) struct Shelter {
    last_roof: Option<RoofKey>,
    projection: Mat4,
    #[cfg(test)]
    pub(super) roof_passes: u32,
    pub roof: TextureView,
    pub reflection: TextureView,
    mirror_depth: TextureView,
    data: Buffer,
    pub uniform: BindGroup,
    depth: RenderPipeline,
    color: RenderPipeline,
}

fn view(
    device: &Device,
    name: &str,
    width: u32,
    height: u32,
    format: TextureFormat,
) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some(name),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn pipeline(
    device: &Device,
    layout: &PipelineLayout,
    shader: &ShaderModule,
    mirror: bool,
) -> RenderPipeline {
    let vs = if mirror {
        "mirror_vertex"
    } else {
        "roof_vertex"
    };
    let target = [Some(ColorTargetState {
        format: TextureFormat::Rgba8Unorm,
        blend: None,
        write_mask: ColorWrites::ALL,
    })];
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(vs),
        layout: Some(layout),
        vertex: VertexState {
            module: shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[Some(VertexBufferLayout {
                array_stride: 24,
                step_mode: VertexStepMode::Vertex,
                attributes: &vertex_attr_array![0=>Float32x3,1=>Float32x3],
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: mirror.then_some(FragmentState {
            module: shader,
            entry_point: Some("mirror_color"),
            compilation_options: Default::default(),
            targets: &target,
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Shelter {
    pub fn new(device: &Device, frame: &BindGroupLayout, object: &BindGroupLayout) -> Self {
        let data = device.create_buffer(&BufferDescriptor {
            label: Some("weather.views"),
            size: super::FRAME_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform = device.create_bind_group(&BindGroupDescriptor {
            label: Some("weather.projections"),
            layout: frame,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: data.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("weather.layout"),
            bind_group_layouts: &[Some(frame), Some(object)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("weather.shelter"),
            source: ShaderSource::Wgsl(
                concat!(
                    include_str!("arena_paint.wgsl"),
                    "\n", include_str!("district.wgsl"),
                    "\n",
                    include_str!("shelter.wgsl")
                )
                .into(),
            ),
        });
        Self {
            projection: Mat4::IDENTITY,
            last_roof: None,
            #[cfg(test)]
            roof_passes: 0,
            roof: view(
                device,
                "weather.roof",
                ROOF,
                ROOF,
                TextureFormat::Depth32Float,
            ),
            reflection: view(
                device,
                "weather.mirror",
                WIDTH,
                HEIGHT,
                TextureFormat::Rgba8Unorm,
            ),
            mirror_depth: view(
                device,
                "weather.mirror.depth",
                WIDTH,
                HEIGHT,
                TextureFormat::Depth32Float,
            ),
            depth: pipeline(device, &layout, &shader, false),
            color: pipeline(device, &layout, &shader, true),
            uniform,
            data,
        }
    }
    pub fn prepare(
        &mut self,
        queue: &Queue,
        scene: &Scene,
        center: V,
        camera: &Mat4,
        sun: V,
        sky: crate::sky_cycle::Sky,
        bytes: &mut Vec<u8>,
    ) {
        // 每 32 个纹素重定位一次，镜头转动和短距离移动可复用顶视深度。
        // 最大水平偏差 1.5 米，仍覆盖围绕角色的降水和近场反射。
        let step = SPAN * 32. / ROOF as f32;
        let origin = center.map(|v| (v / step).round() * step);
        let roof = Mat4::orthographic(SPAN, SPAN, 0.01, 2. * REACH).unwrap()
            * Mat4::look_at(math::add(origin, [0., REACH, 0.]), origin, [0., 0., -1.]).unwrap();
        // 野外在角色脚下取局部切平面。竞技场只取脚下最高可见地坪，绝不沿相机高度镜像。
        let level = if scene.presentation.exploration {
            center[1]
        } else {
            scene
                .objects
                .iter()
                .filter(|o| o.kind == "range-floor")
                .filter_map(|o| {
                    let [a, b] = scene::world_bounds(&o.world, scene::local_bounds(&o.shape));
                    (b[1] <= center[1]
                        && (a[0]..=b[0]).contains(&center[0])
                        && (a[2]..=b[2]).contains(&center[2]))
                    .then_some(b[1])
                })
                .max_by(f32::total_cmp)
                .unwrap_or(0.)
        };
        let reflect =
            *camera * Mat4::translation([0., level * 2., 0.]) * Mat4::scaling([1., -1., 1.]);
        self.projection = roof;
        let mut views = Vec::with_capacity(176);
        put_mat4(&mut views, &roof);
        put_mat4(&mut views, &reflect);
        put_vec3(&mut views, sun);
        put_f32(&mut views, level);
        bytes.extend_from_slice(&views);
        put_vec3(&mut views, sky.ambient);
        // 探索场景的材质编号与竞技场不同，不对树木应用墙面涂装。
        put_f32(
            &mut views,
            if scene.presentation.exploration {
                1.
            } else {
                0.
            },
        );
        put_vec3(&mut views, sky.sun);
        put_f32(&mut views, 0.);
        queue.write_buffer(&self.data, 0, &views);
    }
    pub fn render(
        &mut self,
        encoder: &mut CommandEncoder,
        scene: &Scene,
        geo: &Geometry,
        objects: &BindGroup,
        stride: u64,
        drawn: usize,
    ) {
        let w = scene.presentation.weather;
        if w.wet.max(w.frost).max(w.rain).max(w.snow) <= 0. {
            return;
        }
        // 只缓存投影深度，绝不复用镜面颜色。门、移动雨棚和跨块几何改变时立即重绘。
        let key = RoofKey {
            geometry: geo.key,
            projection: self.projection,
            casters: geo
                .meshes
                .iter()
                .filter(|d| d.slot < drawn as u64)
                .filter_map(|d| {
                    let o = &scene.objects[d.slot as usize];
                    super::super::canopy::covers(&o.kind).then_some((d.slot, o.world))
                })
                .collect(),
        };
        let reuse = self.last_roof.as_ref() == Some(&key);
        self.last_roof = Some(key);
        #[cfg(test)]
        if !reuse {
            self.roof_passes += 1;
        }
        for mirror in [false, true] {
            if (!mirror && reuse) || (mirror && w.wet <= 0.) {
                continue;
            }
            let attachments = [Some(RenderPassColorAttachment {
                view: &self.reflection,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::TRANSPARENT),
                    store: StoreOp::Store,
                },
            })];
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some(if mirror {
                    "weather.reflection"
                } else {
                    "weather.cover"
                }),
                color_attachments: if mirror { &attachments } else { &[] },
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: if mirror {
                        &self.mirror_depth
                    } else {
                        &self.roof
                    },
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.),
                        store: if mirror {
                            StoreOp::Discard
                        } else {
                            StoreOp::Store
                        },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if mirror { &self.color } else { &self.depth });
            pass.set_bind_group(0, &self.uniform, &[]);
            pass.set_vertex_buffer(0, geo.vertex.slice(..));
            pass.set_index_buffer(geo.index.slice(..), IndexFormat::Uint32);
            for d in &geo.meshes {
                if d.slot >= drawn as u64 {
                    continue;
                }
                let o = &scene.objects[d.slot as usize];
                if matches!(
                    o.kind.as_str(),
                    "view" | "view-light" | "soil" | "range-floor"
                ) {
                    continue;
                }
                if !mirror && !super::super::canopy::covers(&o.kind) {
                    continue;
                }
                pass.set_bind_group(1, objects, &[(d.slot * stride) as u32]);
                pass.draw_indexed(d.range.clone(), 0, 0..1);
            }
        }
    }
}
