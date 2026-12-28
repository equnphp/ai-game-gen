//! 对照实际几何缓冲，检查共用绑定的两名角色互不覆盖，静态相邻区不受影响。
use super::super::{Gpu, tests::headless_device};
use super::*;
use crate::viewport::{
    math::{Mat4, Quat, Ray},
    mesh::Mesh,
    pick::{BoundsCache, PickOutcome},
    scene::DrawObject,
    skinning::Influence,
};

fn actor(shape: Shape) -> DrawObject {
    DrawObject {
        id: "body".into(),
        name: String::new(),
        kind: String::new(),
        world: Mat4::IDENTITY,
        shape,
        color: [1.; 3],
        pickable: true,
    }
}
fn body() -> Shape {
    let mesh = Mesh::box_mesh([1.; 3]);
    let weights = vec![
        Influence {
            joints: [0, 1, 2, 3],
            weights: [0.1, 0.2, 0.3, 0.4]
        };
        mesh.positions.len()
    ];
    let skin = SkinInstance::bind(mesh, weights, vec![0, 1, 2, 3]).unwrap();
    Shape::Skinned {
        skin: Box::new(skin),
    }
}

#[test]
fn picker_uses_moved_skin_even_with_cached_broad_phase() {
    let mut scene = Scene::default();
    scene.objects.push(actor(body()));
    let cache = BoundsCache::new(&scene);
    let ray = |x| Ray::between([x, 0., 3.], [x, 0., -3.]).unwrap();
    assert!(matches!(cache.pick(&scene, &ray(0.)), PickOutcome::Hit(_)));
    let Shape::Skinned { skin } = &mut scene.objects[0].shape else {
        unreachable!()
    };
    assert!(skin.update(|j| Mat4::translation([j as f32 * 2., 0., 0.])));
    assert_eq!(cache.pick(&scene, &ray(0.)), PickOutcome::Miss);
    let PickOutcome::Hit(hit) = cache.pick(&scene, &ray(4.)) else {
        panic!()
    };
    assert!((hit.world_hit[2] - 0.5).abs() < 1e-5);
}

#[test]
#[ignore = "需要带计算着色器的真实图形设备"]
fn device_matches_cpu_on_cached_pose_and_fallback() {
    let (_instance, device, queue) = headless_device().expect("设备不可用");
    let mut gpu = Gpu::new(&device, [256, 128]).unwrap();
    let mut scene = Scene::default();
    let mesh = body();
    scene.objects = vec![
        actor(Shape::Solid {
            mesh: Mesh::box_mesh([2.; 3]),
        }),
        actor(mesh.clone()),
        actor(mesh),
        actor(Shape::Solid {
            mesh: Mesh::box_mesh([3.; 3]),
        }),
    ];
    for compute in [true, false] {
        if !compute {
            gpu.geometry = None;
            gpu.kernel = Kernel {
                unsupported: true,
                ..Default::default()
            };
        }
        for frame in 0..3 {
            for i in [1, 2] {
                let Shape::Skinned { skin } = &mut scene.objects[i].shape else {
                    unreachable!()
                };
                assert!(skin.update(|joint| {
                    let t = (i * 4 + frame + joint) as f32;
                    Mat4::from_trs(
                        [t, -t * 0.15, 3.],
                        Quat::from_axis_angle([0., 1., 0.], t * 0.31),
                        [0.8, 1.5, 0.5 + t * 0.03],
                    )
                }));
            }
            if frame > 0 {
                assert!(gpu.geometry.as_ref().unwrap().skin.matches(&scene));
            }
            gpu.rebuild_geometry(&device, &scene, 9);
            let geo = gpu.geometry.as_mut().unwrap();
            assert_eq!(
                geo.skin.gpu.is_some(),
                compute,
                "本次必须实际使用指定渲染通道"
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            geo.skin
                .encode(&gpu.kernel, &mut encoder, &queue, &scene, &geo.vertex);
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gamegen.skin.readback"),
                size: geo.vertex.size(),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(&geo.vertex, 0, &staging, 0, geo.vertex.size());
            queue.submit(Some(encoder.finish()));
            let slice = staging.slice(..);
            slice.map_async(wgpu::MapMode::Read, |x| x.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = slice.get_mapped_range().unwrap();
            let mut read = bytes.chunks_exact(4);
            let mut max_err = 0f32;
            for o in &scene.objects {
                let expected = o.shape.mesh().unwrap();
                for (p, n) in expected.positions.iter().zip(&expected.normals) {
                    for x in p.iter().chain(n) {
                        let value = f32::from_le_bytes(read.next().unwrap().try_into().unwrap());
                        let err = (value - x).abs();
                        assert!(err < 1e-4, "{value} vs {x}");
                        max_err = max_err.max(err);
                    }
                }
            }
            assert_eq!(read.len(), 0);
            eprintln!(
                "skin-readback compute={compute} frame={frame} bytes={} max_error={max_err}",
                bytes.len()
            );
        }
        // 即使缓存键没变，换了绑定网格也必须重建几何数据。
        scene.objects[1].shape = body();
        assert!(!gpu.geometry.as_ref().unwrap().skin.matches(&scene));
    }
}
