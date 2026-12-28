// 读取主通道实际消费的 RGBA16F 辅助缓冲。仅在显式真机测试时统计有效命中与遮挡。
#[derive(Default, Clone, Copy, Debug)]
struct RayProbe {
    hits: usize,
    blocked: usize,
    rgb: [u16; 3],
}

fn read_rays(device: &wgpu::Device, queue: &wgpu::Queue, gpu: &Gpu) -> RayProbe {
    let rays = &gpu.lighting.as_ref().unwrap().rays;
    assert!(
        rays.last[0] + rays.last[1] > 0,
        "本次期望运行光追，不允许按降级结果通过"
    );
    let texture = &rays.target;
    let [width, height] = [texture.width(), texture.height()];
    let stride = (width * 8).next_multiple_of(256);
    let data = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rays.readback"),
        size: (stride * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &data,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    queue.submit(Some(encoder.finish()));
    let slice = data.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = slice.get_mapped_range().unwrap();
    let mut probe = RayProbe::default();
    for y in 0..height {
        for x in 0..width {
            let k = (stride * y + x * 8) as usize;
            let lane = |i: usize| u16::from_le_bytes([bytes[k + 2 * i], bytes[k + 2 * i + 1]]);
            // 非负有限半精度的位模式与数值同序，负颜色指定未命中。
            if lane(3) == 0 {
                continue;
            }
            assert!((0..4).all(|i| lane(i) & 0x7c00 != 0x7c00));
            if lane(3) & 0x8000 != 0 {
                probe.blocked += 1;
            }
            if lane(0) & 0x8000 == 0 {
                probe.hits += 1;
                if x == width / 2 && y == height / 2 {
                    probe.rgb = [lane(0), lane(1), lane(2)];
                }
            }
        }
    }
    eprintln!(
        "GG_TRACE {width}x{height} nodes={:?} {probe:?}",
        &rays.last[..2]
    );
    probe
}
