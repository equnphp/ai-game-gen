//! 在降采样的真实几何表面发出二次射线。设备没有硬件光追扩展时也能通过普通片元着色器执行。
use super::{
    Geometry, Scene,
    arena::SUN_BYTES,
    ray_scene::{BYTES, Buffers, Cache},
    uniform_entry, wgpu,
};
use wgpu::*;

const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

pub(super) struct Rays {
    pub view: TextureView,
    state: Option<Resources>,
    #[cfg(test)]
    pub target: Texture,
    #[cfg(test)]
    pub disabled: bool,
    #[cfg(test)]
    pub last: [u32; 4],
}

struct Resources {
    depth: TextureView,
    buffers: Buffers,
    cache: Cache,
    binding: BindGroup,
    pipeline: RenderPipeline,
}

fn capable(l: &Limits) -> bool {
    l.max_storage_buffers_per_shader_stage >= 2
        && u64::from(l.max_storage_buffer_binding_size) >= BYTES
        && l.max_buffer_size >= BYTES
        && l.max_color_attachment_bytes_per_sample >= 8
}

fn storage(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

impl Resources {
    fn new(
        device: &Device,
        frame: &BindGroupLayout,
        object: &BindGroupLayout,
        sun: &Buffer,
        cover: &TextureView,
        depth: TextureView,
    ) -> Self {
        let buffers = Buffers::new(device);
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("rays.scene"),
            entries: &[
                uniform_entry(0, false, SUN_BYTES),
                storage(1),
                storage(2),
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let binding = device.create_bind_group(&BindGroupDescriptor {
            label: Some("rays.data"),
            layout: &layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: sun.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.nodes.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: buffers.faces.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(cover),
                },
            ],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("rays.layout"),
            bind_group_layouts: &[Some(frame), Some(object), Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("rays.traverse"),
            source: ShaderSource::Wgsl(
                concat!(
                    include_str!("ray_layout.wgsl"),
                    "\n",
                    include_str!("arena_paint.wgsl"),
                    "\n", include_str!("district.wgsl"),
                    "\n",
                    include_str!("roof.wgsl"),
                    "\n",
                    include_str!("rays.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("rays.secondary"),
            layout: Some(&layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("project_receiver"),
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
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("trace_receiver"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            depth,
            buffers,
            cache: Cache::default(),
            binding,
            pipeline,
        }
    }
}

impl Rays {
    pub fn new(
        device: &Device,
        frame: &BindGroupLayout,
        object: &BindGroupLayout,
        sun: &Buffer,
        cover: &TextureView,
        size: [u32; 2],
    ) -> Self {
        let enabled = capable(&device.limits());
        let [width, height] = if enabled {
            super::ray_extent::extent(size)
        } else {
            [1, 1]
        };
        let create = |format, usage| {
            device.create_texture(&TextureDescriptor {
                label: Some("rays.surface"),
                size: Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
        #[cfg(test)]
        let usage = usage | TextureUsages::COPY_SRC;
        let target = create(FORMAT, usage);
        let view = target.create_view(&Default::default());
        let state = enabled.then(|| {
            let depth = create(
                TextureFormat::Depth32Float,
                TextureUsages::RENDER_ATTACHMENT,
            );
            Resources::new(
                device,
                frame,
                object,
                sun,
                cover,
                depth.create_view(&Default::default()),
            )
        });
        Self {
            view,
            state,
            #[cfg(test)]
            target,
            #[cfg(test)]
            disabled: false,
            #[cfg(test)]
            last: [0; 4],
        }
    }

    pub fn render(
        &mut self,
        encoder: &mut CommandEncoder,
        queue: &Queue,
        scene: &Scene,
        geo: &Geometry,
        frame: &BindGroup,
        objects: &BindGroup,
        drawn: usize,
        stride: u64,
        center: [f32; 3],
    ) -> [u32; 4] {
        #[cfg(test)]
        {
            self.last = [0; 4];
            if self.disabled {
                return [0; 4];
            }
        }
        let Some(state) = self.state.as_mut() else {
            return [0; 4];
        };
        let Some(counts) = state
            .cache
            .upload(geo, scene, drawn, center, &state.buffers, queue)
        else {
            return [0; 4];
        };
        #[cfg(test)]
        {
            self.last = counts;
        }
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("rays.visibility"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &self.view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::TRANSPARENT),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &state.depth,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.),
                    store: StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&state.pipeline);
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(2, &state.binding, &[]);
        pass.set_vertex_buffer(0, geo.vertex.slice(..));
        pass.set_index_buffer(geo.index.slice(..), IndexFormat::Uint32);
        for draw in &geo.meshes {
            if draw.slot >= drawn as u64 {
                continue;
            }
            if matches!(
                scene.objects[draw.slot as usize].kind.as_str(),
                "view" | "view-light"
            ) {
                continue;
            }
            pass.set_bind_group(1, objects, &[(draw.slot * stride) as u32]);
            pass.draw_indexed(draw.range.clone(), 0, 0..1);
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_storage_or_too_small_buffers_disable_tracing() {
        let mut l = Limits::default();
        assert!(capable(&l));
        l.max_storage_buffers_per_shader_stage = 1;
        assert!(!capable(&l));
        l.max_storage_buffers_per_shader_stage = 2;
        l.max_buffer_size = BYTES - 1;
        assert!(!capable(&l));
    }
}
