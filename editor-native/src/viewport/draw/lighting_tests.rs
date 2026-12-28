// 真 GPU 回读相同场景同一块地面的像素；没有设备时明确失败，不计为已验证。
#[test]
#[ignore = "需可读回纹理的图形设备"]
fn device_lighting_changes_surface_and_releases_flash() {
    use crate::viewport::{camera::Camera, effects::Batch, scene};
    use serde_json::json;
    let (_instance, device, queue) = headless_device().expect("没有可用的离屏图形适配器");
    // 只在显式要求留图时放大读回缓冲。测试进程的私有临时目录必须是空白新槽。
    let frames = std::env::var("GG_WEATHER_FRAMES").as_deref() == Ok("1");
    let scale = if frames { 6usize } else { 1 };
    let width = 128 * scale;
    let height = 96 * scale;
    let export = std::cell::Cell::new(None::<u8>);
    let mut gpu = Gpu::new(&device, [width as u32, height as u32]).unwrap();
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
    let image_hash = std::cell::Cell::new(0u64);
    let disable_rays = std::cell::Cell::new(false);
    let roof_passes = std::cell::Cell::new(0);
    let over_limit = std::cell::Cell::new(false);
    let probe = std::cell::Cell::new(RayProbe::default());
    let mut capture = |s: &scene::Scene, fps: bool, eye: [f32; 3], camera_vp: &Mat4, key: u64| {
        if let Some(light) = gpu.lighting.as_mut() {
            light.rays.disabled = disable_rays.get();
        }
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
        if matches!(export.get(), Some(31..=34 | 3 | 13)) {
            probe.set(read_rays(&device, &queue, &gpu));
        }
        if let Some(light) = gpu.lighting.as_ref() {
            roof_passes.set(light.shelter.roof_passes);
        }
        if disable_rays.get() || over_limit.get() {
            assert_eq!(gpu.lighting.as_ref().unwrap().rays.last, [0; 4]);
        }
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lighting.readback"),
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
        // 全幅回读另核对粒子是否运动；亮度均值专用于遮挡和地表材质。
        image_hash.set(
            pixels
                .iter()
                .fold(0u64, |h, v| h.wrapping_mul(257).wrapping_add(*v as u64)),
        );
        if let Some(index) = export.take().filter(|_| frames) {
            use std::io::Write;
            let path = std::env::temp_dir().join(format!("weather-{index}.rgba"));
            std::fs::File::create_new(path)
                .unwrap()
                .write_all(&pixels)
                .unwrap();
        }
        let mut sum = 0u32;
        for y in 43 * scale..53 * scale {
            for x in 59 * scale..69 * scale {
                sum += pixels[(y * width + x) * 4] as u32;
            }
        }
        sum / (100 * scale * scale) as u32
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
    // 俯视同一块地，东西两盏灯分属不同层。移动挡板，只能改变被挡住的那一束光。
    let above = [0., 5., 0.];
    let top = Mat4::orthographic(4., 3., 0.05, 12.).unwrap()
        * Mat4::look_at(above, [0.; 3], [0., 0., -1.]).unwrap();
    let mut panel = scene.objects[0].clone();
    panel.kind = "land".into();
    panel.world = Mat4::translation([1., 0.78, 0.]) * Mat4::scaling([0.10, 1., 0.34]);
    scene.objects.push(panel);
    let east = ([2., 1.5, 0.], [1.; 3], 9., 8usize);
    let west = ([-2., 1.5, 0.], [1.; 3], 9., 9usize);
    let mut sample = |s: &scene::Scene| capture(s, false, above, &top, 34);
    scene.presentation.lights = vec![east];
    let covered = sample(&scene);
    scene.presentation.lights = vec![east, west];
    let both = sample(&scene);
    scene.presentation.lights = vec![west];
    let visible = sample(&scene);
    scene.objects[1].world = Mat4::translation([-2., 0., 0.]) * scene.objects[1].world;
    let moved = sample(&scene);
    scene.presentation.lights = vec![east, west];
    let reversed = sample(&scene);
    scene.presentation.lights.clear();
    let dark = sample(&scene);
    eprintln!(
        "GG_POINT covered={covered} visible={visible} both={both} reversed={reversed} moved={moved} dark={dark}"
    );
    assert!(visible > covered + 8 && visible.abs_diff(both) < 4 && reversed.abs_diff(both) < 4);
    assert!(moved.abs_diff(dark) < 4 && covered.abs_diff(dark) < 4);
    // 四层同时绑定：禁用前三盏也不能让末槽丢失投影。归属本灯的几何不能遮住自己。
    let off = ([0., 0., 0.], [0.; 3], 0., 8usize);
    scene.presentation.lights = vec![off, off, off, west];
    assert_eq!(sample(&scene), moved);
    scene.presentation.lights[3].3 = 1;
    assert_eq!(sample(&scene), visible);
    // 第一人称瞬态灯不用作者灯表。同一挡板保持可见，只更改投影资格。
    scene.presentation = Default::default();
    scene.objects[0].kind = "range-floor".into();
    scene.objects[1].world =
        Mat4::translation([0.46, 0.46, 0.]) * Mat4::scaling([0.05, 0.66, 0.22]);
    let burst = Some(([0.92, 0.92, 0.], 1.));
    // 每种投影资格都先取关闭枪焰的本底，排除太阳投影本身造成的亮度差。
    let shadow_base = capture(&scene, true, above, &top, 35);
    scene.presentation.muzzle = burst;
    let behind = capture(&scene, true, above, &top, 35);
    scene.objects[1].kind = "view".into();
    let front = capture(&scene, true, above, &top, 35);
    scene.presentation.muzzle = None;
    let bright_base = capture(&scene, true, above, &top, 35);
    eprintln!("GG_POINT_FPS covered={shadow_base}/{behind} visible={bright_base}/{front}");
    assert!(
        behind.abs_diff(shadow_base) <= 1 && front > bright_base + 2,
        "枪口闪光不应穿透遮挡物"
    );
    scene.objects.pop();
    scene.presentation = Default::default();
    scene.objects[0].kind = "range-floor".into();
    let mut read = |s: &scene::Scene, fps: bool| {
        capture(s, fps, camera.eye(), &vp, 40 + s.objects.len() as u64)
    };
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

    // 从屋内看地面，镜头上沿低于水平线。只改变降水，不改变天色和日照。
    let eye = [0., 1., 2.];
    let low = Mat4::perspective(0.72, 4. / 3., 0.05, 50.).unwrap()
        * Mat4::look_at(eye, [0.; 3], [0., 1., 0.]).unwrap();
    scene.objects[0].kind = "range-floor".into();
    scene.objects[0].world = Mat4::translation([0., -0.5, 0.]) * Mat4::scaling([4., 1., 4.]);
    let mut cover = scene.objects[0].clone();
    cover.kind = "roof".into();
    cover.world = Mat4::translation([0., 2., 0.]) * Mat4::scaling([6., 0.15, 6.]);
    let mut pillar = scene.objects[0].clone();
    pillar.kind = "range-cover".into();
    pillar.color = [1., 0.06, 0.02];
    pillar.world = Mat4::translation([0., 0.55, -1.]) * Mat4::scaling([0.28, 1.1, 0.16]);
    scene.objects.extend([cover, pillar]);
    scene.presentation.weather_tick = 160;
    let mut ground = |s: &scene::Scene| capture(s, true, eye, &low, 53);
    assert!(crate::viewport::canopy::sheltered(&scene, eye));
    ground(&scene);
    let sheltered = image_hash.get();
    let rain = crate::weather::Weather {
        wet: 1.,
        rain: 1.,
        ..Default::default()
    };
    let snow = crate::weather::Weather {
        frost: 1.,
        snow: 1.,
        ..Default::default()
    };
    let previous_passes = roof_passes.get();
    for w in [rain, snow] {
        scene.presentation.weather = w;
        ground(&scene);
        assert_eq!(sheltered, image_hash.get(), "遮挡区域不应有雨雪或积水");
    }
    assert_eq!(
        roof_passes.get(),
        previous_passes + 1,
        "雨雪切换不应重画同一屋顶深度"
    );
    // 移走雨棚后沿用同一套几何缓存，必须重新计算遮挡与镜像。
    scene.objects[1].world = Mat4::translation([24., 2., 0.]);
    assert!(!crate::viewport::canopy::sheltered(&scene, eye));
    scene.presentation.weather = Default::default();
    export.set(Some(21));
    let dry = ground(&scene);
    let clear = image_hash.get();
    scene.presentation.weather = rain;
    export.set(Some(22));
    ground(&scene);
    assert_ne!(clear, image_hash.get());
    assert_eq!(
        roof_passes.get(),
        previous_passes + 2,
        "移动遮挡物立即刷新深度"
    );
    scene.presentation.weather.rain = 0.;
    let painted = ground(&scene);
    scene.objects[2].color = [0.02, 0.06, 1.];
    // 掩体使用程序涂装，修改被涂装覆盖的原色不能单独改变倒影。
    assert_eq!(painted, ground(&scene));
    scene.objects[2].kind = "static".into();
    scene.objects[2].color = [1., 0.06, 0.02];
    let red_mirror = ground(&scene);
    scene.objects[2].color = [0.02, 0.06, 1.];
    let blue_mirror = ground(&scene);
    eprintln!("GG_RAIN dry={dry} red={red_mirror} blue={blue_mirror} indoor={sheltered:x}");
    assert!(
        red_mirror > blue_mirror,
        "只换前方立柱颜色，脚下积水应反映红色变化"
    );
    scene.objects[2].color = [1., 0.06, 0.02];
    scene.objects[2].kind = "range-cover".into();
    scene.presentation.weather = snow;
    export.set(Some(24));
    assert!(ground(&scene) > dry);
    scene.presentation.weather = Default::default();
    ground(&scene);
    assert_eq!(clear, image_hash.get());
    scene.objects[1].world = Mat4::translation([0., 2., 0.]) * Mat4::scaling([6., 0.15, 6.]);
    scene.presentation.weather = rain;
    export.set(Some(23));
    ground(&scene);
    assert_eq!(sheltered, image_hash.get());
    // 镜头只看到干燥金属平面，红、蓝两块靶件均在视锥上方。此时旧水面镜像不工作。
    scene.presentation.weather = Default::default();
    scene.objects[0].kind = "static".into();
    scene.objects[0].color = [0.21, 0.24, 0.26];
    scene.objects[1].kind = "range-target".into();
    scene.objects[2].kind = "range-target".into();
    scene.objects[1].world = Mat4::translation([0., 3.04, -6.]) * Mat4::scaling([0.80, 2.0, 0.09]);
    scene.objects[1].color = [0.02, 0.25, 1.];
    let near = Mat4::translation([0., 2.04, -4.]) * Mat4::scaling([0.55, 1.3, 0.08]);
    scene.objects[2].world = near;
    for obj in &scene.objects[1..] {
        let [lo, hi] = scene::world_bounds(&obj.world, scene::local_bounds(&obj.shape));
        assert!(lo[1] > eye[1] && hi[2] < 0.);
    }
    disable_rays.set(true);
    export.set(Some(30));
    let fallback = ground(&scene);
    disable_rays.set(false);
    export.set(Some(31));
    let first = ground(&scene);
    let red = probe.get();
    assert!(red.hits > 0 && red.rgb[0] > red.rgb[2]);
    scene.objects[2].world = Mat4::translation([5., 0., 0.]) * near;
    export.set(Some(32));
    let second = ground(&scene);
    let blue = probe.get();
    assert!(blue.hits > 0 && blue.rgb[2] > blue.rgb[0]);
    assert!(first > second && first > fallback);
    disable_rays.set(true);
    assert_eq!(
        ground(&scene),
        fallback,
        "移开画面外的目标不改变直接可见颜色"
    );
    disable_rays.set(false);
    // 将遮挡板置于朝太阳方向的射线上，随后移走两块靶件，确认旧树和旧纹理都不会泄漏。
    scene.objects[1].world =
        Mat4::translation([-0.69, 0.88, 0.43]) * Mat4::scaling([0.20, 0.14, 0.16]);
    export.set(Some(33));
    ground(&scene);
    assert!(probe.get().blocked > 0);
    scene.objects[1].world = Mat4::translation([32., 0., 0.]);
    scene.objects[2].world = Mat4::translation([-32., 0., 0.]);
    export.set(Some(34));
    ground(&scene);
    assert_eq!((probe.get().hits, probe.get().blocked), (0, 0));
    // 真实超限的可见几何仍走光栅路径。卸下超限对象下一帧应自行恢复。
    let mut heavy = scene.clone();
    heavy.objects[2].world = near;
    let mut heavy_mesh = mesh::Mesh::box_mesh([1.; 3]);
    heavy_mesh.indices = heavy_mesh.indices.repeat(350);
    heavy.objects[2].shape = Shape::Solid { mesh: heavy_mesh };
    over_limit.set(true);
    assert_eq!(capture(&heavy, true, eye, &low, 54), fallback);
    over_limit.set(false);
    scene.objects[1].world = Mat4::translation([0., 3.04, -6.]) * Mat4::scaling([0.80, 2., 0.09]);
    scene.objects[2].world = near;
    assert_eq!(capture(&scene, true, eye, &low, 53), first);
    eprintln!("GG_REFLECTION raster={fallback} near={first} far={second} overflow=restored");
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
        for mode in 1..=6 {
            let weather = crate::weather::Settings {
                mode,
                strength: 100,
                ..Default::default()
            }
            .sample(100, 5);
            terrain.presentation.weather = weather;
            terrain.presentation.sky = Some(weather.apply(crate::sky_cycle::sample(12., 0.)));
            terrain.presentation.weather_tick = 100;
            export.set(Some(mode + if iso { 10 } else { 0 }));
            let red = capture(&terrain, false, eye, &world_vp, key);
            let first = image_hash.get();
            capture(&terrain, false, eye, &world_vp, key);
            assert_eq!(image_hash.get(), first, "暂停时天气必须完全静止");
            if mode == 1 {
                assert_eq!(red, noon);
            }
            if mode == 3 || mode == 5 {
                // 只改粒子相位，固定天空、湿度和雾。关掉云移动，防止云色变化导致假阳性。
                terrain.presentation.weather.cloud = 0.;
                capture(&terrain, false, eye, &world_vp, key);
                let prev = image_hash.get();
                terrain.presentation.weather_tick += 12;
                capture(&terrain, false, eye, &world_vp, key);
                assert_ne!(image_hash.get(), prev, "真实降水粒子必须随时间移动");
            }
            eprintln!("GG_WEATHER iso={iso} mode={mode} red={red} image={first:x}");
        }
    }
}
