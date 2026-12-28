//! 仅上传当帧骨骼表，按角色和部件将所有动态顶点合为一次派发。阴影和主视口读取同一缓冲。
use super::{Scene, Shape, put_mat4, put_vec3, settle, wait_device};
use crate::viewport::skinning::{Binding, SkinInstance};
use eframe::egui_wgpu::wgpu::{self, util::DeviceExt};
use std::sync::Arc;

const STRIDE: u64 = 24;
const SRC: u64 = 64;
const BONE: u64 = 128;

pub(super) struct Region {
    slot: usize,
    start: u32,
    binding: Arc<Binding>,
}
impl Region {
    pub fn new(slot: usize, start: u32, skin: &SkinInstance) -> Self {
        Self {
            slot,
            start,
            binding: skin.bind.clone(),
        }
    }
    fn actor<'a>(&self, scene: &'a Scene) -> Option<&'a SkinInstance> {
        let Shape::Skinned { skin } = &scene.objects.get(self.slot)?.shape else {
            return None;
        };
        Arc::ptr_eq(&skin.bind, &self.binding).then_some(skin)
    }
}
struct Dispatch {
    palette: wgpu::Buffer,
    group: wgpu::BindGroup,
    groups: u32,
}
#[derive(Default)]
pub(super) struct Kernel {
    pipeline: Option<wgpu::ComputePipeline>,
    unsupported: bool,
}
pub(super) struct Batch {
    regions: Vec<Region>,
    gpu: Option<Dispatch>,
    bytes: Vec<u8>,
}
impl Kernel {
    // 低能力设备仍按同一 CPU 姿态渲染。先查资源上限，不为普通静态场景申请存储绑定。
    pub fn supports(&mut self, device: &wgpu::Device, regions: &[Region], size: u64) -> bool {
        if self.unsupported || regions.is_empty() {
            return false;
        }
        let lim = device.limits();
        let count = regions
            .iter()
            .map(|r| r.binding.influences.len() as u64)
            .sum::<u64>();
        let bones = regions
            .iter()
            .map(|r| r.binding.bones.len() as u64)
            .sum::<u64>();
        let limit = u64::from(lim.max_storage_buffer_binding_size).min(lim.max_buffer_size);
        if lim.max_storage_buffers_per_shader_stage < 3
            || lim.max_compute_workgroup_size_x < 64
            || lim.max_compute_invocations_per_workgroup < 64
            || count.div_ceil(64) > lim.max_compute_workgroups_per_dimension as u64
            || size > limit
            || count * SRC > limit
            || bones * BONE > limit
            || count == 0
            || bones == 0
        {
            return false;
        }
        if self.pipeline.is_none() {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("gamegen.skin.shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("skin.wgsl").into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("gamegen.skin.pipeline"),
                layout: None,
                module: &module,
                entry_point: Some("skin"),
                compilation_options: Default::default(),
                cache: None,
            });
            let result = settle(wait_device(device), scope.pop());
            if !matches!(result, Some(None)) {
                #[cfg(test)]
                eprintln!("skin pipeline validation {result:?}");
                self.unsupported = true;
                return false;
            }
            self.pipeline = Some(pipeline);
        }
        true
    }
}
impl Batch {
    pub fn new(
        device: &wgpu::Device,
        kernel: &Kernel,
        regions: Vec<Region>,
        output: &wgpu::Buffer,
    ) -> Self {
        let gpu = kernel
            .pipeline
            .as_ref()
            .filter(|_| output.usage().contains(wgpu::BufferUsages::STORAGE))
            .map(|pipeline| {
                let mut bytes = Vec::new();
                let mut base = 0u32;
                for region in &regions {
                    let bind = &region.binding;
                    for (i, w) in bind.influences.iter().enumerate() {
                        put_vec3(&mut bytes, bind.mesh.positions[i]);
                        bytes.extend((region.start + i as u32).to_le_bytes());
                        put_vec3(&mut bytes, bind.mesh.normals[i]);
                        bytes.extend(0u32.to_le_bytes());
                        for j in w.joints {
                            bytes.extend((base + u32::from(j)).to_le_bytes());
                        }
                        for weight in w.weights {
                            bytes.extend(weight.to_le_bytes());
                        }
                    }
                    base += bind.bones.len() as u32;
                }
                let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("gamegen.skin.rest"),
                    contents: &bytes,
                    usage: wgpu::BufferUsages::STORAGE,
                });
                let palette = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gamegen.skin.bones"),
                    size: u64::from(base) * BONE,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gamegen.skin.group"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: input.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: palette.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: output.as_entire_binding(),
                        },
                    ],
                });
                Dispatch {
                    palette,
                    group,
                    groups: (bytes.len() as u64 / SRC).div_ceil(64) as u32,
                }
            });
        Self {
            regions,
            gpu,
            bytes: vec![],
        }
    }
    pub fn matches(&self, scene: &Scene) -> bool {
        self.regions.iter().all(|r| r.actor(scene).is_some())
            && scene
                .objects
                .iter()
                .filter(|o| matches!(o.shape, Shape::Skinned { .. }))
                .count()
                == self.regions.len()
    }
    pub fn encode(
        &mut self,
        kernel: &Kernel,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        scene: &Scene,
        output: &wgpu::Buffer,
    ) {
        if self.regions.is_empty() {
            return;
        }
        if let (Some(gpu), Some(pipe)) = (&self.gpu, &kernel.pipeline) {
            self.bytes.clear();
            for r in &self.regions {
                for b in &r.actor(scene).expect("已核对绑定版本").palette {
                    put_mat4(&mut self.bytes, &b.transform);
                    put_mat4(&mut self.bytes, &b.normal);
                }
            }
            queue.write_buffer(&gpu.palette, 0, &self.bytes);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gamegen.skin"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &gpu.group, &[]);
            pass.dispatch_workgroups(gpu.groups, 1, 1);
        } else {
            // 不支持计算通道时只更新变化的段，不覆盖相邻物体和世界地形。
            for r in &self.regions {
                let mesh = r.actor(scene).expect("已核对绑定版本").mesh();
                self.bytes.clear();
                for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
                    put_vec3(&mut self.bytes, *p);
                    put_vec3(&mut self.bytes, *n);
                }
                queue.write_buffer(output, u64::from(r.start) * STRIDE, &self.bytes);
            }
        }
    }
}

#[cfg(test)]
#[path = "skin_tests.rs"]
mod tests;
