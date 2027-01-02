//! 切片坐标在整幅图上一次求出，共边使用相同浮点值，避免逐格取整造成缝隙。
use egui::{Rect, pos2, vec2};

fn axis(min: f32, max: f32, pixels: u32, start: u16, end: u16) -> Option<([f32; 4], [f32; 4])> {
    if u32::from(start) + u32::from(end) >= pixels {
        return None;
    }
    let (a, b) = (start as f32, end as f32);
    let length = max - min;
    let (left, right) = if length <= a + b {
        let middle = (min + length * (a / (a + b))).clamp(min, max);
        (middle, middle)
    } else {
        (min + a, max - b)
    };
    Some((
        [min, left, right, max],
        [0., a / pixels as f32, 1. - b / pixels as f32, 1.],
    ))
}
pub(super) fn slices(r: Rect, [w, h]: [u32; 2], [l, t, e, b]: [u16; 4]) -> Vec<(Rect, Rect)> {
    let mut out = Vec::with_capacity(9);
    if !r.is_positive() || !r.is_finite() || !r.size().is_finite() {
        return out;
    }
    let (Some((x, u)), Some((y, v))) = (
        axis(r.left(), r.right(), w, l, e),
        axis(r.top(), r.bottom(), h, t, b),
    ) else {
        return out;
    };
    for j in 0..3 {
        for i in 0..3 {
            let cell = |xx: [f32; 4], yy: [f32; 4]| {
                Rect::from_min_max(pos2(xx[i], yy[j]), pos2(xx[i + 1], yy[j + 1]))
            };
            let pair = (cell(x, y), cell(u, v));
            if pair.0.is_positive() && pair.1.is_positive() {
                out.push(pair)
            }
        }
    }
    out
}
pub(super) fn fitted(dest: Rect, [w, h]: [u32; 2], cover: bool) -> Option<(Rect, Rect)> {
    if w == 0 || h == 0 || !dest.is_positive() || !dest.is_finite() {
        return None;
    }
    let pixels = vec2(w as f32, h as f32);
    let ratio = dest.size() / pixels;
    let scale = if cover {
        ratio.x.max(ratio.y)
    } else {
        ratio.x.min(ratio.y)
    };
    let size = pixels * scale;
    if !size.is_finite() || size.x <= 0. || size.y <= 0. {
        return None;
    }
    let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
    Some(if cover {
        (
            dest,
            Rect::from_center_size(uv.center(), (dest.size() / size).min(uv.size())),
        )
    } else {
        (Rect::from_center_size(dest.center(), size), uv)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nine_pieces_cover_without_crossing_or_stretching_corners() {
        for (size, count) in [
            (vec2(210., 111.), 9),
            (vec2(8., 10.), 4),
            (vec2(4., 60.), 6),
        ] {
            let r = Rect::from_min_size(pos2(2.2, -1.), size);
            let pieces = slices(r, [64, 32], [4, 7, 13, 5]);
            assert_eq!(pieces.len(), count);
            assert!((pieces.iter().map(|(p, _)| p.area()).sum::<f32>() - r.area()).abs() < 0.01);
            if count == 9 {
                // 非整数左上角的终点相减有一次浮点舍入；相邻格共边仍须逐位相等。
                assert!((pieces[0].0.size() - vec2(4., 7.)).length() < 0.00001);
                assert_eq!(pieces[0].0.right(), pieces[1].0.left())
            }
            assert!(
                pieces
                    .iter()
                    .all(|(d, uv)| d.is_positive() && uv.left() >= 0. && uv.bottom() <= 1.)
            );
            assert_eq!(slices(r, [3, 2], [0; 4]).len(), 1);
            assert!(slices(r, [4, 2], [2, 0, 2, 0]).is_empty());
        }
    }
    #[test]
    fn photo_crop_and_contain_keep_aspect() {
        let r = Rect::from_min_size(pos2(4., 5.), vec2(100., 100.));
        assert_eq!(fitted(r, [100, 50], true).unwrap().1.left(), 0.25);
        assert_eq!(fitted(r, [100, 50], false).unwrap().0.height(), 50.);
        assert!(fitted(r, [0, 32], true).is_none());
        assert!(slices(Rect::EVERYTHING, [32, 32], [3; 4]).is_empty());
    }
}
