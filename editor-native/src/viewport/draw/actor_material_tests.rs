//! 用同一块等色平面检查实际 FPS 光照输出。只切材质、纤维方向与闪光，排除换色冒充材质。
use super::{
    Gpu, arena,
    tests::{headless_device, read_pixels},
};
use crate::viewport::{
    effects::Batch,
    math::{Mat4, Quat},
    mesh::Mesh,
    scene::{DrawObject, Scene, Shape},
};

const SIDE: usize = 128;
const COLORS: [&str; 4] = [
    "sentinel-human",
    "sentinel-skin",
    "sentinel-eye",
    "sentinel-hair",
];

#[test]
fn actor_tags_are_distinct_and_below_emissive() {
    assert_eq!(COLORS.map(arena::material), [4.25, 4.5, 4.625, 4.75]);
    assert_eq!(arena::material("static"), 4.);
    assert_eq!(arena::material("sentinel-light"), 5.);
}

fn center_rgb(pixels: &[u8]) -> [f32; 3] {
    // 取 16×16 像素均值，避免依赖设备色彩量化的最后一位。
    let mut sum = [0u32; 3];
    for y in 56..72 {
        for x in 56..72 {
            let i = (y * SIDE + x) * 4;
            assert_eq!(pixels[i + 3], 255);
            for c in 0..3 {
                sum[c] += u32::from(pixels[i + c]);
            }
        }
    }
    sum.map(|v| v as f32 / 256.)
}

#[test]
#[ignore = "需可读回纹理的图形设备"]
fn device_actor_surfaces_use_light_direction_and_footprint() {
    let (_instance, device, queue) = headless_device().expect("缺少真实离屏图形设备");
    let mut gpu = Gpu::new(&device, [SIDE as u32; 2]).unwrap();
    let mut scene = Scene::default();
    let mut panel = Mesh::box_mesh([2., 2., 0.08]);
    // 前表面固定在 z=0，旋转只改变纤维方向，不影响光源位置和面朝向。
    scene.objects.push(DrawObject {
        id: "actor-swatch".into(),
        name: String::new(),
        kind: String::new(),
        world: Mat4::IDENTITY,
        color: [0.38, 0.38, 0.38],
        shape: Shape::Solid {
            mesh: panel.clone(),
        },
        pickable: false,
    });
    let batch = Batch::default();
    let eye = [0., 0., 2.];
    let view = Mat4::look_at(eye, [0.; 3], [0., 1., 0.]).unwrap();
    let mut take =
        |scene: &mut Scene, kind: &str, span: f32, angle: f32, lamp: Option<[f32; 3]>, key: u64| {
            if let Some(light) = gpu.lighting.as_mut() {
                // 只比较栅格材质，避免近场追踪分辨率产生反射差异。
                light.rays.disabled = true;
            }
            scene.objects[0].kind = kind.into();
            scene.objects[0].world = Mat4::from_trs(
                [0., 0., -0.04],
                Quat::from_axis_angle([0., 0., 1.], angle),
                [1.; 3],
            );
            scene.presentation.muzzle = lamp.map(|p| (p, 1.));
            let vp = Mat4::orthographic(span, span, 0.05, 6.).unwrap() * view;
            assert_eq!(
                gpu.render(
                    &device,
                    &queue,
                    scene,
                    &[],
                    &[],
                    &[],
                    2.,
                    &vp,
                    eye,
                    key,
                    Some(&batch)
                ),
                (1, false)
            );
            read_pixels(&device, &queue, &gpu)
        };
    let head_on = Some([0., 0., 0.74]);
    let off_axis = Some([0.73, 0., 0.79]);
    let quarter = std::f32::consts::FRAC_PI_2;
    // 首帧创建光照资源，后续样本都禁用追踪。
    let _ = take(&mut scene, "static", 1., 0., None, 11);
    let control = take(&mut scene, "static", 1., 0., None, 11);
    let mut gains = [0.; 4];
    for (i, kind) in COLORS.into_iter().enumerate() {
        let dry = take(&mut scene, kind, 1., 0., None, 11);
        let flash = take(&mut scene, kind, 1., 0., head_on, 11);
        let after = take(&mut scene, kind, 1., 0., None, 11);
        assert_eq!(center_rgb(&dry), center_rgb(&after), "关闭闪光后材质应恢复");
        let (a, b) = (center_rgb(&dry), center_rgb(&flash));
        eprintln!("GG_ACTOR {kind} base={a:?} flash={b:?}");
        assert!(a.iter().all(|&c| c > 5. && c < 245.), "本底无效 {kind}");
        gains[i] = b[0] - a[0];
        assert!(gains[i] > 4., "角色表面没有响应点光 {kind}");
        assert!(b[0] - a[0] > b[2] - a[2], "暖色闪光的红通道响应应更强");
    }
    // 角膜锐利镜面、皮肤散射和粗糙织物不能退回同一分支。
    assert!(gains[2] > gains[0] + 24., "角膜高光过弱 {gains:?}");
    assert!(
        (gains[1] - gains[0]).abs() > 1.,
        "皮肤与织物响应相同 {gains:?}"
    );
    let mut shine = [0.; 2];
    for (i, angle) in [0., quarter].into_iter().enumerate() {
        let kind = COLORS[3];
        let a = center_rgb(&take(&mut scene, kind, 1., angle, None, 11));
        let b = center_rgb(&take(&mut scene, kind, 1., angle, off_axis, 11));
        shine[i] = b[0] - a[0];
    }
    assert!(shine[0] > shine[1] + 3., "发丝亮带没有随切线转动 {shine:?}");
    // 在相同观察角度旋转织物。近处经纬纹随部件转动，远处因足迹过滤收敛。
    let mut difference = |span| {
        let a = take(&mut scene, COLORS[0], span, 0., None, 11);
        let b = take(&mut scene, COLORS[0], span, quarter, None, 11);
        a.iter()
            .zip(&b)
            .map(|(x, y)| u32::from(x.abs_diff(*y)))
            .sum::<u32>()
    };
    let near = difference(0.18);
    let far = difference(1.2);
    eprintln!("GG_ACTOR anisotropy={shine:?} weave={near}/{far}");
    assert!(near > far + 4096, "织纹未随观察距离过滤");
    let restored = take(&mut scene, "static", 1., 0., None, 11);
    assert_eq!(center_rgb(&control), center_rgb(&restored));
    // 手工网格允许零法线。退化时要走稳定回退，不能把 NaN 写成黑色。
    panel.normals.fill([0.; 3]);
    scene.objects[0].shape = Shape::Solid { mesh: panel };
    let zero = center_rgb(&take(&mut scene, COLORS[3], 0.18, 0., None, 12));
    assert!(
        zero.iter().all(|&c| c > 5. && c < 245.),
        "零法线回退无效 {zero:?}"
    );
}
