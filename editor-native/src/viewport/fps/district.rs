//! 对话选择的环境材质。沿用原盒体、接触面和材质号，只向渲染投影写入表面参数。

use super::scene;

// 原本 1/2/3 号材质不读 tint.rgb，树和主通道均按 f32 原样传递。把每个轴的
// 起点和长度按 1/64 米、各 12 位存入一个可精确表示的归一值，无需扩大每帧上传量。
// 高度和主题写入 R：高位 30/32、31/32 表示两种主题，低位存 0..8 米高度。
// 旧靶场的固定 R 为 0.27/0.32/0.20/0.88，与这两个区间隔离。
fn axis(lo: f32, hi: f32) -> f32 {
    let start = ((lo + 32.) * 64.).round();
    let size = ((hi - lo) * 64.).round().max(1.);
    (start * 4096. + size) / 16_777_216.
}

pub(super) fn style(scene: &mut scene::Scene, theme: &str) {
    let tag = match theme {
        "sandstone" => 0.9375,
        "harbor" => 0.96875,
        _ => return,
    };
    for object in &mut scene.objects {
        if !matches!(
            object.kind.as_str(),
            "range-floor" | "range-wall" | "range-cover"
        ) {
            continue;
        }
        let [lo, hi] = scene::world_bounds(&object.world, scene::local_bounds(&object.shape));
        let height = hi[1] - lo[1];
        // 只处理当前生成器的轴对齐米制场景。异常范围保留既有涂装，不截断几何。
        if !(0.0..=8.).contains(&height)
            || ![0, 2]
                .iter()
                .all(|&i| (-31.0..=31.).contains(&lo[i]) && hi[i] > lo[i] && hi[i] <= 31.)
        {
            continue;
        }
        object.color = [tag + height / 512., axis(lo[0], hi[0]), axis(lo[2], hi[2])];
    }
}
