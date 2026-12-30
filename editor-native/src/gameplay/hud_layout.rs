//! 游戏内 HUD 状态条（生命、比分、倒计时等）的自适应排布。
//! 只做逻辑点几何：不依赖编辑器、egui 或任何外部库，也不读取安全区、屏幕或设备状态；
//! 调用方先把安全区从 `area` 里扣除再调用。矩形统一为 `[x, y, width, height]` 逻辑点。

/// 单格最小宽度（逻辑点）。可用宽度连一格都放不下时视为无空间。
const MIN_CELL: f32 = 72.0;

/// 把 `count` 个等高状态条排进 `area`，返回按从左到右、从上到下排序的矩形。
///
/// - `columns` 是期望的最大列数：实际取不超过它、且每格不小于 72 点的最大列数。
/// - 超过一行正常换行；末行不足时由剩余项均分整行宽度。
/// - `gap` 同时用作列间距和行间距；`bottom` 只决定整体贴 `area` 顶部还是底部，不改变顺序。
/// - 参数越界、非有限值、无空间或 f32 无法精确表示的排布一律返回 `None`，绝不裁剪、溢出或重叠。
pub(crate) fn arrange(
    area: [f32; 4],
    count: usize,
    columns: usize,
    item_height: f32,
    gap: f32,
    bottom: bool,
) -> Option<Vec<[f32; 4]>> {
    let [left, top, width, height] = area;
    if !valid(area, count, columns, item_height, gap) {
        return None;
    }
    // 列数不超过项数：项数更少时多出的列只会留空。
    let cols = columns_for(width, columns.min(count), gap)?;
    let rows = count.div_ceil(cols);
    let total = rows as f32 * item_height + (rows - 1) as f32 * gap;
    // 写成 `!(a <= b)` 是为了把 NaN 一并当作无空间拒绝。
    if !(total <= height) {
        return None;
    }
    let right = left + width;
    let bottom_edge = top + height;
    // area 的远端边角本身无法用 f32 表示时不排布。
    if left > f32::MAX - width
        || top > f32::MAX - height
        || !(right.is_finite() && bottom_edge.is_finite())
    {
        return None;
    }
    let pitch = item_height + gap;
    // 贴齐的那一侧不经过累加舍入：顶部对齐从顶边向下排，底部对齐让末行底边正好落在底边再向上累加。
    // count 最小 1、列数最小 1，行数最多 12。
    let mut ys = [0.0; 12];
    if bottom {
        let mut y = bottom_edge - item_height;
        for r in (0..rows).rev() {
            ys[r] = y;
            y -= pitch;
        }
    } else {
        let mut y = top;
        for r in 0..rows {
            ys[r] = y;
            y += pitch;
        }
    }
    let mut rects = Vec::with_capacity(count);
    let mut placed = 0;
    for r in 0..rows {
        let items = (count - placed).min(cols);
        let cell = (width - (items - 1) as f32 * gap) / items as f32;
        let stride = cell + gap;
        let mut x = left;
        for i in 0..items {
            // 末格按 area 右边界回算宽度，吸收逐格累加的舍入误差，保证右缘不越界。
            let w = if i + 1 == items {
                (right - x).min(cell)
            } else {
                cell
            };
            rects.push([x, ys[r], w, item_height]);
            x += stride;
        }
        placed += items;
    }
    fits(&rects, area, item_height).then_some(rects)
}

/// 参数合法性：全部有限，数量与尺寸都在约定区间内。NaN 在区间判断里天然不成立。
fn valid(area: [f32; 4], count: usize, columns: usize, item_height: f32, gap: f32) -> bool {
    let [x, y, w, h] = area;
    [x, y, w, h].iter().all(|v| v.is_finite())
        && w > 0.0
        && h > 0.0
        && (1..=12).contains(&count)
        && (1..=4).contains(&columns)
        && (24.0..=96.0).contains(&item_height)
        && (0.0..=24.0).contains(&gap)
}

/// 在可用宽度内选出最多的列数，每格不小于 `MIN_CELL`；一格都放不下返回 `None`。
fn columns_for(width: f32, max: usize, gap: f32) -> Option<usize> {
    (1..=max).rev().find(|&c| {
        let cell = (width - (c - 1) as f32 * gap) / c as f32;
        cell.is_finite() && cell >= MIN_CELL
    })
}

/// 终检：所有矩形必须有限、在 f32 下仍可见、高度等于 `item_height`、不小于最小格宽、
/// 完整落在 `area` 内，并且同行从左到右、跨行从上到下互不重叠。任何一条不满足都视为不可表示。
fn fits(rects: &[[f32; 4]], area: [f32; 4], item_height: f32) -> bool {
    let [left, top, width, height] = area;
    let right = left + width;
    let bottom = top + height;
    let mut previous: Option<[f32; 4]> = None;
    rects.iter().all(|&[x, y, w, h]| {
        let finite = [x, y, w, h].iter().all(|v| v.is_finite());
        // `x + w > x`、`y + h > y`：宽高没有被坐标精度吞掉，矩形仍然可见。
        let inside =
            x >= left && x + w > x && x + w <= right && y >= top && y + h > y && y + h <= bottom;
        let sized = h == item_height && w >= MIN_CELL;
        let ordered = match previous {
            None => true,
            // 同一行：前一个矩形的右缘不越过它的左缘。
            Some([px, py, pw, _]) if y == py => x >= px + pw,
            // 新的一行：从 area 左缘起排，并且位于上一行之下。
            Some([_, py, _, ph]) => x == left && y >= py + ph,
        };
        previous = Some([x, y, w, h]);
        finite && inside && sized && ordered
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 独立于实现复查：数量、有限、等高、最小格宽、整体落在 area 内、两两不重叠且顺序正确。
    fn check(rects: &[[f32; 4]], area: [f32; 4], count: usize, item_height: f32) {
        let [l, t, w, h] = area;
        assert_eq!(rects.len(), count);
        for (i, &[x, y, rw, rh]) in rects.iter().enumerate() {
            assert!([x, y, rw, rh].iter().all(|v| v.is_finite()), "{rects:?}");
            assert_eq!(rh, item_height, "{rects:?}");
            assert!(rw >= MIN_CELL, "{rects:?}");
            assert!(
                x >= l && x + rw <= l + w && y >= t && y + rh <= t + h,
                "{rects:?}"
            );
            for &[bx, by, bw, bh] in rects.iter().skip(i + 1) {
                let apart = x + rw <= bx || bx + bw <= x || y + rh <= by || by + bh <= y;
                assert!(apart, "{rects:?}");
                if y == by {
                    assert!(bx >= x + rw, "{rects:?}");
                } else {
                    assert!(by >= y + rh, "{rects:?}");
                }
            }
        }
    }

    /// 每行从左缘起、到右缘止，行内等宽且相邻间隔为 gap。
    fn check_rows(rects: &[[f32; 4]], area: [f32; 4], gap: f32) {
        let [l, _, w, _] = area;
        let mut rows: Vec<Vec<[f32; 4]>> = Vec::new();
        for &r in rects {
            if rows.last().is_none_or(|row| row[0][1] != r[1]) {
                rows.push(Vec::new());
            }
            rows.last_mut().unwrap().push(r);
        }
        for row in rows {
            let first = row[0];
            let last = row[row.len() - 1];
            assert_eq!(first[0], l);
            assert!((last[0] + last[2] - (l + w)).abs() <= 1e-3, "{row:?}");
            for pair in row.windows(2) {
                assert!((pair[0][2] - pair[1][2]).abs() <= 1e-3, "{row:?}");
                assert!(
                    (pair[1][0] - pair[0][0] - pair[0][2] - gap).abs() <= 1e-3,
                    "{row:?}"
                );
            }
        }
    }

    #[test]
    fn narrow_screen_drops_columns_then_wraps() {
        // 200 点放不下 3 列（每格 61.3），退到 2 列后换行，末行单项均分整行。
        let rects = arrange([0., 0., 200., 400.], 3, 3, 44., 8., false).unwrap();
        assert_eq!(
            rects,
            vec![
                [0., 0., 96., 44.],
                [104., 0., 96., 44.],
                [0., 52., 200., 44.]
            ]
        );
        // 刚好放下一列 72 点：三行单项，无间隔。
        let rects = arrange([0., 0., 72., 400.], 3, 3, 44., 0., false).unwrap();
        assert_eq!(rects.len(), 3);
        assert!(rects.iter().all(|&r| r == [0., r[1], 72., 44.]));
        assert_eq!((rects[0][1], rects[1][1], rects[2][1]), (0., 44., 88.));
        // 再窄一点、或宽度为零，就无空间。
        assert!(arrange([0., 0., 71.99, 400.], 3, 3, 44., 0., false).is_none());
        assert!(arrange([0., 0., 0., 400.], 3, 3, 44., 0., false).is_none());
    }

    #[test]
    fn portrait_and_landscape_each_fill_their_own_area() {
        // 竖屏 393 点：4 列每格 92.25，5 项换成 4 + 1。
        let portrait = arrange([0., 0., 393., 852.], 5, 4, 44., 8., false).unwrap();
        assert_eq!(
            portrait,
            vec![
                [0., 0., 92.25, 44.],
                [100.25, 0., 92.25, 44.],
                [200.5, 0., 92.25, 44.],
                [300.75, 0., 92.25, 44.],
                [0., 52., 393., 44.],
            ]
        );
        // 横屏 852 点宽、393 点高：仍是 4 列但格子更宽，底部对齐时末行贴住底边。
        let landscape = arrange([0., 0., 852., 393.], 5, 4, 44., 8., true).unwrap();
        assert_eq!(
            landscape,
            vec![
                [0., 297., 207., 44.],
                [215., 297., 207., 44.],
                [430., 297., 207., 44.],
                [645., 297., 207., 44.],
                [0., 349., 852., 44.],
            ]
        );
        // 横屏高度不够两行时无空间。
        assert!(arrange([0., 0., 852., 95.99], 5, 4, 44., 8., true).is_none());
        assert!(arrange([0., 0., 852., 100.], 5, 4, 44., 8., true).is_some());
    }

    #[test]
    fn bottom_only_moves_the_origin() {
        let area = [10., 20., 360., 300.];
        let top = arrange(area, 7, 3, 40., 6., false).unwrap();
        let bottom = arrange(area, 7, 3, 40., 6., true).unwrap();
        assert_eq!(top.len(), 7);
        // 行结构 3 + 3 + 1，总高 3 * 40 + 2 * 6 = 132，两种对齐只差整体起点。
        let shift = 300. - 132.;
        for (a, b) in top.iter().zip(&bottom) {
            assert_eq!((a[0], a[2], a[3]), (b[0], b[2], b[3]));
            assert_eq!(b[1] - a[1], shift);
        }
        // 顶部对齐第一行贴顶；底部对齐末行底边正好贴底；输出顺序仍是从上到下。
        assert_eq!(top[0][1], 20.);
        assert_eq!(bottom[6][1] + 40., 320.);
        assert!(bottom.windows(2).all(|p| p[0][1] <= p[1][1]));
        check(&top, area, 7, 40.);
        check(&bottom, area, 7, 40.);
        check_rows(&bottom, area, 6.);
    }

    #[test]
    fn rejects_malformed_parameters() {
        let area = [0., 0., 390., 844.];
        for count in [0, 13, usize::MAX] {
            assert!(arrange(area, count, 2, 44., 8., false).is_none());
        }
        for columns in [0, 5, usize::MAX] {
            assert!(arrange(area, 3, columns, 44., 8., false).is_none());
        }
        for bad in [23.99, 96.01, f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
            assert!(arrange(area, 3, 2, bad, 8., false).is_none(), "{bad}");
        }
        for bad in [-0.01, 24.01, f32::NAN, f32::INFINITY] {
            assert!(arrange(area, 3, 2, 44., bad, false).is_none(), "{bad}");
        }
        for i in 0..4 {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut broken = area;
                broken[i] = bad;
                assert!(arrange(broken, 3, 2, 44., 8., false).is_none());
            }
        }
        // 宽高为零或为负的 area 属于畸形输入。
        for broken in [
            [0., 0., 0., 844.],
            [0., 0., -390., 844.],
            [0., 0., 390., 0.],
            [0., 0., 390., -844.],
        ] {
            assert!(arrange(broken, 3, 2, 44., 8., false).is_none());
        }
        // 合法边界值必须被接受：最小/最大高度与间距、最少/最多项数与列数。
        assert!(arrange(area, 1, 1, 24., 0., false).is_some());
        assert!(arrange(area, 12, 4, 96., 24., true).is_some());
    }

    #[test]
    fn returns_none_without_space() {
        // 列数刚好卡在每格 72 点：312 = 4 * 72 + 3 * 8；差 0.1 就退成 3 列。
        let four = arrange([0., 0., 312., 200.], 4, 4, 44., 8., false).unwrap();
        assert!(four.iter().all(|&r| r[2] == 72.));
        let three = arrange([0., 0., 311.9, 200.], 4, 4, 44., 8., false).unwrap();
        assert_eq!(three.len(), 4);
        assert!(three.iter().all(|&r| r[2] > 72.));
        assert_eq!(three[3][1], 52., "第四项换到第二行");
        // 高度：一行 44，两行 44 + 8 + 44 = 96。
        assert!(arrange([0., 0., 312., 43.99], 4, 4, 44., 8., false).is_none());
        assert!(arrange([0., 0., 312., 44.], 4, 4, 44., 8., false).is_some());
        assert!(arrange([0., 0., 312., 95.99], 5, 4, 44., 8., false).is_none());
        assert!(arrange([0., 0., 312., 96.], 5, 4, 44., 8., false).is_some());
    }

    #[test]
    fn extreme_values_stay_representable_or_fail_closed() {
        // 超大宽度：左缘为 0 时右缘仍可表示，照常排布；左缘非 0 时右缘溢出为无穷，拒绝。
        let huge = arrange([0., 0., f32::MAX, 100.], 1, 1, 44., 0., false).unwrap();
        assert_eq!(huge, vec![[0., 0., f32::MAX, 44.]]);
        assert!(arrange([1., 0., f32::MAX, 100.], 1, 1, 44., 0., false).is_none());
        // 超大高度下底部对齐：44 点高度被 f32 精度吞掉，矩形不再可见，拒绝；顶部对齐则正常。
        assert!(arrange([0., 0., 320., f32::MAX], 1, 1, 44., 0., true).is_none());
        assert!(arrange([0., 0., 320., f32::MAX], 1, 1, 44., 0., false).is_some());
        // 极小面积：连一格都放不下。
        assert!(
            arrange(
                [0., 0., f32::MIN_POSITIVE, f32::MIN_POSITIVE],
                1,
                1,
                24.,
                0.,
                false
            )
            .is_none()
        );
        // 负坐标原点（多屏；安全区已扣除）照常工作。
        let area = [-200., -50., 300., 120.];
        let rects = arrange(area, 2, 2, 40., 8., true).unwrap();
        assert_eq!(rects, vec![[-200., 30., 146., 40.], [-46., 30., 146., 40.]]);
        check(&rects, area, 2, 40.);
        // 最小间隔（次正规数）不会产生 NaN 或重叠。
        let rects = arrange([0., 0., 300., 100.], 3, 3, 44., f32::from_bits(1), false).unwrap();
        check(&rects, [0., 0., 300., 100.], 3, 44.);
        // 除不尽的宽度：末格按右边界回算，右缘不越界且不小于最小格宽。
        let area = [0., 0., 333.3, 100.];
        let rects = arrange(area, 3, 3, 44., 0., false).unwrap();
        check(&rects, area, 3, 44.);
        assert!(rects[2][0] + rects[2][2] <= 333.3);
        assert!(rects[2][2] >= MIN_CELL);
        // 同样的输入必须得到同样的结果。
        assert_eq!(arrange(area, 3, 3, 44., 0., false), Some(rects));
        // 最大规格：12 项、4 列、96 高、24 间隔 → 3 行共 336 点，刚好放下，差一点就无空间。
        assert!(arrange([0., 0., 400., 336.], 12, 4, 96., 24., true).is_some());
        assert!(arrange([0., 0., 400., 335.99], 12, 4, 96., 24., true).is_none());
        // 最小规格：12 项单列、24 高、无间隔 → 12 行共 288 点。
        let rects = arrange([0., 0., 72., 288.], 12, 1, 24., 0., false).unwrap();
        check(&rects, [0., 0., 72., 288.], 12, 24.);
    }

    #[test]
    fn sweep_keeps_every_promise() {
        let widths = [
            0., 71.9, 72., 143.9, 144., 200.5, 311.9, 312., 320., 393., 412.75, 515., 768., 852.,
            1024.3,
        ];
        let heights = [0., 23.9, 24., 48., 100., 336., 393., 852.5, 2000.];
        for count in 1..=12 {
            for columns in 1..=4 {
                for &w in &widths {
                    for &h in &heights {
                        for item_height in [24., 31.5, 44., 96.] {
                            for gap in [0., 3.3, 8., 24.] {
                                for bottom in [false, true] {
                                    let area = [3., 47., w, h];
                                    let Some(rects) =
                                        arrange(area, count, columns, item_height, gap, bottom)
                                    else {
                                        // 期望列数是硬上限。例如单列四格高 96 时，336 点放不下。
                                        // 用独立容量公式确认确实无解，不能仅按屏幕是否宽敞判断。
                                        let cols = (((w + gap) / (72. + gap)).floor() as usize).min(columns);
                                        assert!(
                                            cols == 0 || (count.div_ceil(cols) as f32 * (item_height+gap)-gap) > h,
                                            "{area:?} {count} {columns} {item_height} {gap}"
                                        );
                                        continue;
                                    };
                                    check(&rects, area, count, item_height);
                                    check_rows(&rects, area, gap);
                                    assert_eq!(
                                        arrange(area, count, columns, item_height, gap, bottom)
                                            .as_deref(),
                                        Some(&rects[..])
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
