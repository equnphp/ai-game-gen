//! 手机端光追纹理尺寸计算：等比收敛到上限内，纯整数运算，无溢出。

/// 计算光追纹理尺寸：
/// - 任一边为 0 视为非法输入，返回 [1, 1]；
/// - 最长边不超过 192，保持长宽比，短边四舍五入且至少 1，不放大。
pub(super) fn extent([width, height]: [u32; 2]) -> [u32; 2] {
    const MAX: u32 = 192;
    if width == 0 || height == 0 {
        return [1, 1];
    }
    let long = u64::from(width.max(height));
    let short = u64::from(width.min(height));
    // 长边已在上限内：原样返回，保证不放大。
    if long <= u64::from(MAX) {
        return [width, height];
    }
    // 短边按 round(short * MAX / long) 收敛；乘法用 u64 承载避免 u32 溢出，
    // max(1) 兜底极端长宽比（如 1 x u32::MAX）下取整为 0。
    let scaled = ((short * u64::from(MAX) + long / 2) / long).max(1);
    debug_assert!(scaled <= u64::from(MAX));
    if width >= height {
        [MAX, scaled as u32]
    } else {
        [scaled as u32, MAX]
    }
}

#[cfg(test)]
mod tests {
    use super::extent;

    #[test]
    fn zero_input_returns_one() {
        assert_eq!(extent([0, 0]), [1, 1]);
        assert_eq!(extent([0, 1080]), [1, 1]);
        assert_eq!(extent([1920, 0]), [1, 1]);
    }

    #[test]
    fn rotation_symmetry() {
        // 交换宽高后结果互为转置；含方形与极端长宽比。
        for (w, h) in [
            (1920, 1080),
            (300, 300),
            (1, u32::MAX),
            (385, 217),
            (192, 191),
            (5000, 3),
        ] {
            let [a, b] = extent([w, h]);
            assert_eq!([b, a], extent([h, w]));
        }
    }

    #[test]
    fn no_upscale_and_exact_bound() {
        assert_eq!(extent([100, 50]), [100, 50]);
        assert_eq!(extent([64, 64]), [64, 64]);
        assert_eq!(extent([192, 96]), [192, 96]);
        assert_eq!(extent([191, 1]), [191, 1]);
    }

    #[test]
    fn scales_to_bound_with_rounding() {
        assert_eq!(extent([1920, 1080]), [192, 108]);
        assert_eq!(extent([1080, 1920]), [108, 192]);
        assert_eq!(extent([384, 133]), [192, 67]); // 精确值 66.5，四舍五入到 67
    }

    #[test]
    fn extreme_values_no_overflow() {
        assert_eq!(extent([u32::MAX, u32::MAX]), [192, 192]);
        assert_eq!(extent([u32::MAX, u32::MAX - 1]), [192, 192]);
        assert_eq!(extent([1, u32::MAX]), [1, 192]);
        assert_eq!(extent([u32::MAX, 1]), [192, 1]);
    }
}
