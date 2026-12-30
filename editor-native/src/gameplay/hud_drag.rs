//! HUD 拖拽布局：以千分数 pos=[横位置, 纵位置, 宽占比] 在区域 area 内定位组件。
//! 矩形统一为 [x, y, w, h]；任何非有限参数/结果、无效 pos、高度<=0 均返回 None。

/// 组件最小宽度（逻辑点）。
const MIN_WIDTH: f32 = 72.0;

/// 校验参数并返回 (组件宽, 横向可移动范围, 纵向可移动范围)。
fn layout(area: [f32; 4], pos: [u16; 3], height: f32) -> Option<(f32, f32, f32)> {
    if !area.iter().all(|v| v.is_finite()) || !height.is_finite() || height <= 0.0 {
        return None;
    }
    let [px, py, ratio] = pos;
    let [_, _, aw, ah] = area;
    if px > 1000 || py > 1000 || !(200..=1000).contains(&ratio) || aw < MIN_WIDTH || ah < height {
        return None;
    }
    // 宽=区域宽*占比，下限 72 点且不超过区域宽
    if !(area[0] + aw).is_finite() || !(area[1] + ah).is_finite() {
        return None;
    }
    let w = (aw * (ratio as f32 / 1000.0)).max(MIN_WIDTH).min(aw);
    Some((w, aw - w, ah - height))
}

/// 在 area 内按千分数 pos 定位组件，返回 [x, y, w, h]；0 为左上，1000 为右下。
pub(crate) fn place(area: [f32; 4], pos: [u16; 3], height: f32) -> Option<[f32; 4]> {
    let (w, free_x, free_y) = layout(area, pos, height)?;
    let [ax, ay, _, _] = area;
    let [px, py, _] = pos;
    // 先算比例再乘范围，避免大区域下范围*1000 溢出
    let rect = [
        ax + free_x * (px as f32 / 1000.0),
        ay + free_y * (py as f32 / 1000.0),
        w,
        height,
    ];
    if rect.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(rect)
}

/// 按逻辑点偏移 delta 移动并换算回千分数：四舍五入后限幅到 0..=1000，
/// 该轴可移动范围为 0 时保留原值；宽度占比不变。
pub(crate) fn move_by(
    area: [f32; 4],
    pos: [u16; 3],
    height: f32,
    delta: [f32; 2],
) -> Option<[u16; 3]> {
    if !delta.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (_, free_x, free_y) = layout(area, pos, height)?;
    let [px, py, ratio] = pos;
    // 点偏移按可移动范围换算为千分数并叠加到原位置
    let shift = |p: u16, free: f32, d: f32| -> u16 {
        if free <= 0.0 {
            return p;
        }
        (p as f32 + d / free * 1000.0).round().clamp(0.0, 1000.0) as u16
    };
    Some([
        shift(px, free_x, delta[0]),
        shift(py, free_y, delta[1]),
        ratio,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    // 无效参数：区域宽不足 72、高度放不下、pos 越界、非有限、高度<=0 均为 None
    #[test]
    fn place_rejects_invalid_inputs() {
        let ok = [0.0, 0.0, 100.0, 100.0];
        assert!(place([0.0, 0.0, 71.9, 100.0], [0, 0, 500], 10.0).is_none());
        assert!(place(ok, [0, 0, 500], 100.1).is_none());
        assert!(place(ok, [1001, 0, 500], 10.0).is_none());
        assert!(place(ok, [0, 0, 199], 10.0).is_none());
        assert!(place([f32::NAN, 0.0, 100.0, 100.0], [0, 0, 500], 10.0).is_none());
        assert!(place(ok, [0, 0, 500], 0.0).is_none());
    }

    // 边界定位：0 对应左上且宽度取下限 72，1000 对应右下并贴齐区域边缘
    #[test]
    fn place_pins_to_corners() {
        let area = [10.0, 20.0, 200.0, 100.0];
        assert_eq!(
            place(area, [0, 0, 200], 30.0),
            Some([10.0, 20.0, 72.0, 30.0])
        );
        assert_eq!(
            place(area, [1000, 1000, 1000], 30.0),
            Some([10.0, 90.0, 200.0, 30.0])
        );
    }

    // 偏移换算：零空间保留原值、超范围限幅、宽度占比不变、非有限偏移为 None
    #[test]
    fn move_by_clamps_and_keeps_zero_space() {
        let area = [0.0, 0.0, 200.0, 100.0];
        assert_eq!(
            move_by(area, [400, 500, 1000], 30.0, [50.0, -20.0]),
            Some([400, 214, 1000])
        );
        assert_eq!(
            move_by(area, [900, 500, 200], 30.0, [1.0e6, -1.0e6]),
            Some([1000, 0, 200])
        );
        assert!(move_by(area, [400, 500, 1000], 30.0, [f32::NAN, 0.0]).is_none());
    }
}
