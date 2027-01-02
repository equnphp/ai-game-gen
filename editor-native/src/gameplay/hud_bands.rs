//! 顶栏和底栏独立排布，返回的读数矩形始终与输入同序。移动时只改变投影，不推进玩法。
use super::hud_layout;
type Box2 = [f32; 4];
pub(crate) struct Bands {
    pub slots: Vec<Box2>,
    pub remaining: Box2,
}

pub(crate) fn arrange(
    area: Box2,
    items: &[(bool, bool)],
    columns: usize,
    height: f32,
    gap: f32,
) -> Option<Bands> {
    let [x, y, w, h] = area;
    if !(1..=6).contains(&items.len())
        || !(1..=3).contains(&columns)
        || !(24.0..=48.0).contains(&height)
        || !(0.0..=12.0).contains(&gap)
        || !area.iter().all(|v| v.is_finite())
    {
        return None;
    }
    let mut slots = vec![[0.; 4]; items.len()];
    let mut edges = [y, y + h];
    for bottom in [false, true] {
        let mut ids = items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.0 == bottom)
            .map(|(idx, _)| idx)
            .collect::<Vec<_>>();
        if bottom {
            ids.reverse();
        }
        // 从外向场地分段。独占一行的读数截断前后两段，不挤占另一侧的列数。
        while let Some(&id) = ids.first() {
            let count = if items[id].1 {
                1
            } else {
                ids.iter().take_while(|&&i| !items[i].1).count()
            };
            let space = [x, edges[0], w, edges[1] - edges[0]];
            let mut boxes = hud_layout::arrange(space, count, columns, height, gap, bottom)?;
            if bottom {
                edges[1] = boxes.first()?[1] - gap;
                boxes.reverse();
            } else {
                edges[0] = boxes.last()?[1] + height + gap;
            }
            for (idx, slot) in ids.drain(..count).zip(boxes) {
                slots[idx] = slot;
            }
        }
    }
    let rest = edges[1] - edges[0];
    if !rest.is_finite() || rest < 96. || rest < h * 0.5 || edges[0] + rest > y + h {
        return None;
    }
    let remaining = [x, edges[0], w, rest];
    // 小数DPI下再次核对矩形彼此和操作场地不相交，避免覆盖输入区。
    for (i, &[a, b, c, d]) in slots.iter().enumerate() {
        if b < y
            || b + d > y + h
            || slots[..i]
                .iter()
                .chain([&remaining])
                .any(|&[e, f, g, h]| a < e + g && e < a + c && b < f + h && f < b + d)
        {
            return None;
        }
    }
    Some(Bands { slots, remaining })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portrait_landscape_and_large_font_keep_touch_space_clear() {
        // 竖屏、横屏、分屏和非整数缩放。所有字段均必须留在可用区内。
        for (w, h) in [(312., 410.), (690., 208.), (222.5, 280.5), (1080., 460.)] {
            for height in [27., 30., 40.] {
                for gap in [0., 5., 12.] {
                    let [x, y] = [8.25, 21.5];
                    let items = [(true, true), (false, false), (false, false)];
                    let b = arrange([x, y, w, h], &items, 3, height, gap).unwrap();
                    assert_eq!(b.slots[0], [x, y + h - height, w, height]);
                    assert_eq!(
                        b.remaining,
                        [x, y + height + gap, w, h - 2. * (height + gap)]
                    );
                    assert!(b.slots[1][0] + b.slots[1][2] <= b.slots[2][0]);
                }
            }
        }
    }
    #[test]
    fn no_partial_results_for_impossible_bands() {
        let t = (false, false);
        let a = [0., 0., 312., 450.];
        assert!(arrange(a, &[], 1, 24., 5.).is_none());
        assert!(arrange(a, &[t; 7], 3, 24., 5.).is_none());
        assert!(arrange(a, &[t], 4, 24., 5.).is_none());
        assert!(arrange(a, &[t], 1, 24., f32::NAN).is_none());
        assert!(arrange(a, &[t], 1, f32::INFINITY, 5.).is_none());
    }
    #[test]
    fn wide_breaks_and_order_are_independent_on_both_sides() {
        let area = [3., 5., 300., 400.];
        let t = (false, false);
        let b = (true, false);
        let result = arrange(area, &[b, t, b, (true, true), t, b], 2, 32., 4.).unwrap();
        assert_eq!(
            result.slots,
            vec![
                [3., 301., 148., 32.],
                [3., 5., 148., 32.],
                [155., 301., 148., 32.],
                [3., 337., 300., 32.],
                [155., 5., 148., 32.],
                [3., 373., 300., 32.]
            ]
        );
        assert_eq!(result.remaining, [3., 41., 300., 256.]);
    }
    #[test]
    fn six_alternating_readouts_keep_their_source_order_with_mixed_widths() {
        let items = [(true,false),(false,true),(true,false),(false,false),(true,true),(false,false)];
        for width in [320., 360., 390., 780., 843.5] {
            let view = [6., 8., width, 512.];
            let bands = arrange(view, &items, 2, 38., 6.).unwrap();
            assert_eq!(bands.slots[1], [6., 8., width, 38.]);
            assert_eq!(bands.slots[4], [6., 482., width, 38.]);
            assert_eq!(bands.slots[0][1], bands.slots[2][1]);
            assert!(bands.slots[0][0] < bands.slots[2][0]);
            assert!(bands.slots[3][0] < bands.slots[5][0]);
            assert!(bands.slots.iter().all(|s| s[0] >= 6. && s[0] + s[2] <= 6. + width));
            assert_eq!(bands.remaining, [6.,96.,width,336.]);
            assert!(arrange([6.,8.,width,200.], &items, 2, 38.,6.).is_none());
        }
    }
    #[test]
    fn reject_bad_dimensions_and_reflow_narrow_areas() {
        let t = (false, false);
        let mut area = [1., 0., 143., 240.];
        let result = arrange(area, &[t, t], 3, 40., 0.).unwrap();
        assert_eq!(result.slots[1], [1., 40., 143., 40.]);
        assert!(arrange(area, &[t; 4], 3, 40., 0.).is_none());
        for w in [f32::NAN, f32::INFINITY, 71., 0.] {
            area[2] = w;
            assert!(arrange(area, &[t], 1, 24., 0.).is_none());
        }
    }
}
