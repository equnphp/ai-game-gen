//! 所有落点和拖尾合并为一次实例绘制，沿用当前帧深度测试，绝不覆盖准星和操作区。
use super::wgpu::*;
use crate::viewport::effects::{Batch, LIMIT, STRIDE};

pub(super) struct Bursts {
    pipe: RenderPipeline,
    instances: Buffer,
}

impl Bursts {
    pub(super) fn new(device: &Device, frame: &BindGroupLayout) -> Self {
        let instances = device.create_buffer(&BufferDescriptor {
            label: Some("fps.impacts"),
            size: (STRIDE * LIMIT) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("fps.surfaces"),
            source: ShaderSource::Wgsl(include_str!("bursts.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("fps.effects.layout"),
            bind_group_layouts: &[Some(frame)],
            immediate_size: 0,
        });
        let pipe=device.create_render_pipeline(&RenderPipelineDescriptor{
            label:Some("fps.effects"),
            layout:Some(&layout),
            vertex:VertexState{
                module:&shader,entry_point:Some("quad"),compilation_options:Default::default(),
                buffers:&[Some(VertexBufferLayout{
                    array_stride:STRIDE as u64,
                    step_mode:VertexStepMode::Instance,
                    attributes:&vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4],
                })],
            },
            primitive:PrimitiveState::default(),
            depth_stencil:Some(DepthStencilState{
                format:TextureFormat::Depth32Float,
                depth_write_enabled:Some(false),depth_compare:Some(CompareFunction::LessEqual),
                stencil:Default::default(),bias:DepthBiasState{constant:-1,..Default::default()},
            }),
            multisample:Default::default(),
            fragment:Some(FragmentState{module:&shader,entry_point:Some("shade"),compilation_options:Default::default(),
                targets:&[Some(ColorTargetState{format:TextureFormat::Rgba8Unorm,blend:Some(BlendState::ALPHA_BLENDING),write_mask:ColorWrites::ALL})]}),
            multiview_mask:None,cache:None,
        });
        Self { pipe, instances }
    }

    pub(super) fn draw(
        &self,
        pass: &mut RenderPass<'_>,
        queue: &Queue,
        frame: &BindGroup,
        batch: &Batch,
    ) {
        let bytes = batch.bytes();
        if bytes.is_empty() {
            return;
        }
        queue.write_buffer(&self.instances, 0, bytes);
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, frame, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, 0..(bytes.len() / STRIDE) as u32);
    }
}
