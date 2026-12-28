//! 移动端点光投影。一个灯槽独占一层，每层横排六个面，共 3.375 MiB 深度。
//! 同一组矩阵同时供深度绘制和片元回读使用，避免六面朝向或近远面公式分叉。
use super::{Geometry, Mat4, Scene, put_mat4, uniform_entry, wgpu};
use crate::viewport::{math, scene};
use wgpu::*;

const SIDE: u32 = 192;
const COUNT: usize = 4;
const NEAR: f32 = 0.02;
const FAR: f32 = 64.;
const BYTES: u64 = 64 * 6 * COUNT as u64;
type V = [f32; 3];

pub(super) struct Shadows {
    pub layout: BindGroupLayout,
    pub receiver: BindGroup,
    layers: [TextureView; COUNT],
    caster: BindGroup,
    matrices: Buffer,
    pipeline: RenderPipeline,
}

fn projection(origin: V, face: usize) -> Mat4 {
    let mut dir = [0.; 3];
    dir[face / 2] = if face % 2 == 0 { 1. } else { -1. };
    let up = if face / 2 == 1 {
        [0., 0., -dir[1]]
    } else {
        [0., 1., 0.]
    };
    // 先绕原点朝向六面，再平移世界，避免远坐标加单位向量失去精度。
    Mat4::perspective(std::f32::consts::FRAC_PI_2, 1., NEAR, FAR).unwrap()
        * Mat4::look_at([0.; 3], dir, up).unwrap()
        * Mat4::translation(origin.map(|x| -x))
}

// 与六个 90 度视锥保守求交。跨棱角的物体必须同时进入相邻投影。
fn faces([lo, hi]: [V; 2], origin: V, radius: f32) -> u8 {
    let a = math::sub(lo, origin);
    let b = math::sub(hi, origin);
    let mut mask = 0;
    for k in 0..3 {
        let mut nearest = NEAR;
        for j in 0..3 {
            if j != k {
                nearest = nearest.max(a[j]).max(-b[j]);
            }
        }
        if nearest > radius {
            continue;
        }
        if b[k] >= nearest && a[k] <= radius {
            mask |= 1 << (k * 2);
        }
        if -a[k] >= nearest && -b[k] <= radius {
            mask |= 2 << (k * 2);
        }
    }
    mask
}

impl Shadows {
    pub fn new(device: &Device, object: &BindGroupLayout) -> Self {
        let depth = device.create_texture(&TextureDescriptor {
            label: Some("point.depth"),
            size: Extent3d {
                width: SIDE * 6,
                height: SIDE,
                depth_or_array_layers: COUNT as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layers = std::array::from_fn(|i| {
            depth.create_view(&TextureViewDescriptor {
                dimension: Some(TextureViewDimension::D2),
                base_array_layer: i as u32,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        let array = depth.create_view(&TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("point.pcf"),
            compare: Some(CompareFunction::LessEqual),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let matrices = device.create_buffer(&BufferDescriptor {
            label: Some("point.projections"),
            size: BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("point.layout"),
            entries: &[
                uniform_entry(0, false, BYTES),
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2Array,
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
            label: Some("point.receiver"),
            layout: &layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: matrices.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&array),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&sampler),
                },
            ],
        });
        let only_vp = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("point.caster"),
            entries: &[uniform_entry(0, false, BYTES)],
        });
        let caster = device.create_bind_group(&BindGroupDescriptor {
            label: Some("point.matrices"),
            layout: &only_vp,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: matrices.as_entire_binding(),
            }],
        });
        let pipe = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("point.layout.depth"),
            bind_group_layouts: &[Some(&only_vp), Some(object)],
            immediate_size: 0,
        });
        let shader=device.create_shader_module(ShaderModuleDescriptor{label:Some("point.depth"),source:ShaderSource::Wgsl(r#"
            @group(0) @binding(0) var<uniform> vp:array<mat4x4f,24>;
            @group(1) @binding(0) var<uniform> model:mat4x4f;
            @vertex fn cast_point(@location(0) p:vec3f, @builtin(instance_index) id:u32)->@builtin(position) vec4f {
                return vp[id]*(model*vec4f(p,1.));
            }"#.into())});
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("point.caster"),
            layout: Some(&pipe),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("cast_point"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 24,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0=>Float32x3],
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::Less),
                stencil: Default::default(),
                bias: DepthBiasState {
                    constant: 2,
                    slope_scale: 1.25,
                    clamp: 0.,
                },
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        Self {
            layout,
            receiver,
            layers,
            caster,
            matrices,
            pipeline,
        }
    }

    pub fn project(
        &self,
        encoder: &mut CommandEncoder,
        queue: &Queue,
        scene: &Scene,
        geo: &Geometry,
        objects: &BindGroup,
        stride: u64,
        drawn: usize,
        fps: Option<[[f32; 8]; COUNT]>,
    ) {
        // 灯的排序以实际上传片元的槽位为准。熄灭的槽位不会被读取，重新启用必须先清空。
        let lamps: [Option<(V, f32, usize)>; COUNT] = std::array::from_fn(|i| {
            if let Some(rows) = &fps {
                let l = rows[i];
                return (l[7] > 0.).then_some(([l[0], l[1], l[2]], l[3], usize::MAX));
            }
            let &(origin, _, power, owner) = scene.presentation.lights.get(i)?;
            (power > 0.).then_some((
                origin,
                if scene.presentation.exploration {
                    32f32.sqrt()
                } else {
                    FAR
                },
                owner,
            ))
        });
        if lamps.iter().all(Option::is_none) {
            return;
        }
        let mut bytes = Vec::with_capacity(BYTES as usize);
        let mut lists: [Vec<_>; COUNT * 6] = std::array::from_fn(|_| Vec::new());
        for (draw, &bounds) in geo.meshes.iter().zip(&geo.bounds) {
            let slot = draw.slot as usize;
            if slot >= drawn {
                continue;
            }
            let o = &scene.objects[slot];
            if matches!(o.kind.as_str(), "view" | "view-light") {
                continue;
            }
            // 蒙皮实例用当前姿态包围盒；保留旧探索首槽的动态几何支持。
            let bounds = if matches!(o.shape,scene::Shape::Skinned{..}) || (scene.presentation.exploration && slot == 0) {
                scene::local_bounds(&o.shape)
            } else {
                bounds
            };
            let world = scene::world_bounds(&o.world, bounds);
            for (i, lamp) in lamps.iter().enumerate() {
                let Some((origin, radius, owner)) = *lamp else {
                    continue;
                };
                if slot == owner {
                    continue;
                }
                let mut mask = faces(world, origin, radius);
                while mask != 0 {
                    lists[i * 6 + mask.trailing_zeros() as usize].push(draw);
                    mask &= mask - 1;
                }
            }
        }
        for (i, lamp) in lamps.iter().enumerate() {
            let Some((origin, _, _)) = *lamp else {
                bytes.resize(bytes.len() + 6 * 64, 0);
                continue;
            };
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("point.shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &self.layers[i],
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
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.caster, &[]);
            pass.set_vertex_buffer(0, geo.vertex.slice(..));
            pass.set_index_buffer(geo.index.slice(..), IndexFormat::Uint32);
            for face in 0..6 {
                put_mat4(&mut bytes, &projection(origin, face));
                let id = (i * 6 + face) as u32;
                let draws = &lists[id as usize];
                if draws.is_empty() {
                    continue;
                }
                let x = face as u32 * SIDE;
                pass.set_viewport(x as f32, 0., SIDE as f32, SIDE as f32, 0., 1.);
                pass.set_scissor_rect(x, 0, SIDE, SIDE);
                for draw in draws {
                    pass.set_bind_group(1, objects, &[(draw.slot * stride) as u32]);
                    pass.draw_indexed(draw.range.clone(), 0, id..id + 1);
                }
            }
        }
        queue.write_buffer(&self.matrices, 0, &bytes);
    }
}

#[test]
fn all_point_faces_cover_their_axes_and_shared_edges() {
    for i in 0..6 {
        let mut p = [0.; 3];
        p[i / 2] = if i % 2 == 0 { 2. } else { -2. };
        assert_eq!(faces([p, p], [0.; 3], 4.), 1 << i);
        assert_eq!(faces([p, p], [0.; 3], 1.), 0);
        let m = projection([0.; 3], i);
        let q = m.transform_point(p);
        assert!(q[0].abs() < 0.0001 && q[1].abs() < 0.0001);
    }
    assert_eq!(faces([[2.; 3]; 2], [0.; 3], 4.), 0b010101);
    assert_eq!(faces([[-1.; 3], [1.; 3]], [0.; 3], 4.), 63);
}
