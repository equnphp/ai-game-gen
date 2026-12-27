// 真 GPU 回读相同场景同一块地面的像素；没有设备时明确失败，不计为已验证。
#[test]
#[ignore = "需可读回纹理的图形设备"]
fn device_lighting_changes_surface_and_releases_flash() {
    use crate::viewport::{camera::Camera, effects::Batch, scene};
    use serde_json::json;
    let (_instance, device, queue) = headless_device().expect("没有可用的离屏图形适配器");
    let mut gpu = Gpu::new(&device, [128, 96]).unwrap();
    let mut scene = scene::build(
        Some(&json!({"body":{"objects":[{
            "id":"11111111-1111-4111-8111-111111111111","name":"地面","kind":"static",
            "collider":{"shape":"box","size":[4,1,4]},
            "transform":{"translation":[0,-0.5,0],"rotation":[0,0,0,1],"scale":[1,1,1]}
        }]}})),
        None,
    );
    scene.objects[0].color = [0.47, 0.44, 0.39];
    let camera = Camera::frame(scene.bounds);
    let vp = camera.view_projection(128. / 96., true).unwrap();
    let batch = Batch::default();
    let mut capture = |s: &scene::Scene, fps: bool, eye: [f32; 3], camera_vp: &Mat4, key: u64| {
        assert_eq!(
            gpu.render(
                &device,
                &queue,
                s,
                &[],
                &[],
                &[],
                2.,
                camera_vp,
                eye,
                key,
                fps.then_some(&batch)
            ),
            (s.objects.len(), false)
        );
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lighting.readback"),
            size: 512 * 96,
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
                    bytes_per_row: Some(512),
                    rows_per_image: Some(96),
                },
            },
            wgpu::Extent3d {
                width: 128,
                height: 96,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let slice = output.slice(..);
        slice.map_async(wgpu::MapMode::Read, |x| x.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let pixels = slice.get_mapped_range().unwrap();
        let mut sum = 0u32;
        for y in 43..53 {
            for x in 59..69 {
                sum += pixels[y * 512 + x * 4] as u32;
            }
        }
        sum / 100
    };
    let mut read = |s: &scene::Scene, fps: bool| {
        capture(s, fps, camera.eye(), &vp, 10 + s.objects.len() as u64)
    };
    let studio = read(&scene, false);
    scene.presentation.exploration = true;
    scene.objects[0].kind = "soil".into();
    scene.presentation.sky = Some(crate::sky_cycle::sample(12., 0.));
    let day = read(&scene, false);
    // 离地挡板沿太阳方向投向中心。保持几何、颜色与相机不变，只切换是否参与投影。
    let mut blocker = scene.objects[0].clone();
    blocker.world = Mat4::translation([0., 1.4, 0.59]) * Mat4::scaling([0.44, 0.15, 0.44]);
    scene.objects.push(blocker);
    let bypass = read(&scene, false);
    scene.objects[1].kind = "land".into();
    let shadow = read(&scene, false);
    scene.objects.pop();
    eprintln!("GG_SHADOW bypass={bypass} shadow={shadow}");
    assert!(shadow + 4 < bypass, "遮挡物必须在地表留下投影");
    scene.presentation.sky = Some(crate::sky_cycle::sample(0., 0.));
    let night = read(&scene, false);
    scene
        .presentation
        .lights
        .push(([0., 1., 0.], [1., 0.63, 0.22], 3., 1));
    let lamp = read(&scene, false);
    scene.presentation = Default::default();
    scene.objects[0].kind = "range-floor".into();
    let quiet = read(&scene, true);
    scene.presentation.muzzle = Some(([0., 1., 0.], 1.));
    let flash = read(&scene, true);
    scene.presentation.muzzle = None;
    let after = read(&scene, true);
    scene.objects[0].kind = "static".into();
    let studio_after = read(&scene, false);
    eprintln!(
        "GG_LIGHTING day={day} night={night} lamp={lamp} quiet={quiet} flash={flash} after={after} studio={studio}/{studio_after}"
    );
    assert!(day > night + 10 && lamp > night + 8);
    assert!(flash > quiet + 3);
    assert_eq!(quiet, after);
    assert_eq!(studio, studio_after);
    #[cfg(gg_android_fps)]
    for iso in [true, false] {
        let (mut terrain, eye, world_vp) = crate::viewport::world::lighting_view(iso);
        let key = if iso { 80 } else { 81 };
        terrain.presentation.sky = Some(crate::sky_cycle::sample(12., 0.));
        let noon = capture(&terrain, false, eye, &world_vp, key);
        terrain.presentation.sky = Some(crate::sky_cycle::sample(0., 0.));
        let midnight = capture(&terrain, false, eye, &world_vp, key);
        eprintln!(
            "GG_LAND iso={iso} objects={} noon={noon} midnight={midnight}",
            terrain.objects.len()
        );
        assert!(noon > midnight + 4, "地表与角色在正午和午夜须有照度差异");
    }
}
