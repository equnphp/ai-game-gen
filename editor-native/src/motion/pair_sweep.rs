//! 同一固定步内两个圆脚直线扫掠的连续冲突判定。
//! 只消费毫米单位的起终点与半径，不读取快照、文档或任何运行状态。

use crate::motion::Point;

// 合法输入域：坐标为毫米闭区间 0..=128000 的有限值，半径为毫米闭区间 50..=2000。
const COORD_MAX: f64 = 128000.;
const RADIUS_MIN: u32 = 50;
const RADIUS_MAX: u32 = 2000;

/// 判定同一固定步内 A、B 两个圆脚的直线扫掠是否穿透。
/// 双方共用同一 [0,1] 时间参数同步移动，因此不能只比较终点或做路径几何求交：
/// 线段交错但错峰通过不算冲突，途中任一时刻圆心距小于半径和才算冲突。
/// 恰好相切（最近距离等于半径和）而未进入时返回 false，不用 epsilon 放宽或收紧。
/// 无效参数（坐标非有限、超出 0..=128000 或半径超出 50..=2000）一律返回 true 拒绝。
pub(crate) fn conflicts(a0: Point, a1: Point, ar: u32, b0: Point, b1: Point, br: u32) -> bool {
    let domain_ok = [a0, a1, b0, b1].into_iter().all(valid_point)
        && (RADIUS_MIN..=RADIUS_MAX).contains(&ar)
        && (RADIUS_MIN..=RADIUS_MAX).contains(&br);
    // 可疑输入 fail-closed：调用方不能把无法证明安全的一步当成可通行。
    if !domain_ok {
        return true;
    }
    // 换到 A 的相对参考系：A 静止，B 的相对位置 m 沿 d 匀速移动，t∈[0,1] 与固定步两端对齐。
    let m = [b0[0] - a0[0], b0[1] - a0[1]];
    let d = [
        (b1[0] - b0[0]) - (a1[0] - a0[0]),
        (b1[1] - b0[1]) - (a1[1] - a0[1]),
    ];
    let dd = d[0] * d[0] + d[1] * d[1];
    // 最近逼近时刻夹在步两端，起点与终点重叠因此一并覆盖；相对不动时取 t=0。
    let t = if dd > 0. {
        (-(m[0] * d[0] + m[1] * d[1]) / dd).clamp(0., 1.)
    } else {
        0.
    };
    let closest = [m[0] + t * d[0], m[1] + t * d[1]];
    let sum = f64::from(ar) + f64::from(br);
    // 严格小于才判穿透；等号是恰好相切，视为未进入放行。
    closest[0] * closest[0] + closest[1] * closest[1] < sum * sum
}

fn valid_point(p: Point) -> bool {
    p.iter()
        .all(|v| v.is_finite() && (0. ..=COORD_MAX).contains(v))
}

#[cfg(test)]
mod tests {
    use super::conflicts;

    // 高速对穿：起点与终点相距远超半径和，只有按时刻同步的连续判定才能发现途中穿透。
    #[test]
    fn high_speed_pass_through_conflicts_even_with_far_apart_endpoints() {
        assert!(conflicts(
            [0., 500.],
            [2000., 500.],
            100,
            [1000., 500.],
            [1000., 500.],
            100
        ));
        assert!(conflicts(
            [0., 500.],
            [2000., 500.],
            100,
            [2000., 500.],
            [0., 500.],
            100
        ));
    }

    // 擦边进入：最近距离比半径和小一毫米就是穿透，不能用相切豁免。
    #[test]
    fn one_millimeter_below_tangent_still_conflicts() {
        assert!(conflicts(
            [0., 0.],
            [2000., 0.],
            100,
            [1000., 199.],
            [1000., 199.],
            100
        ));
    }

    // 恰好相切且不进入：中途、起点与终点三种相切都放行。
    #[test]
    fn exact_tangent_at_midpoint_start_and_end_passes() {
        assert!(!conflicts(
            [0., 0.],
            [2000., 0.],
            100,
            [1000., 200.],
            [1000., 200.],
            100
        ));
        assert!(!conflicts(
            [200., 0.],
            [2000., 0.],
            100,
            [0., 0.],
            [0., 0.],
            100
        ));
        assert!(!conflicts(
            [0., 0.],
            [200., 0.],
            100,
            [400., 0.],
            [400., 0.],
            100
        ));
    }

    // 相对不动：同步平移保持恒定间距，间距不小于半径和就永不冲突，不足则全程冲突。
    #[test]
    fn relatively_stationary_depends_only_on_constant_gap() {
        assert!(!conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [500., 300.],
            [1500., 300.],
            100
        ));
        // 恒定间距恰好等于半径和，全程相切仍放行。
        assert!(!conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [0., 200.],
            [1000., 200.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [150., 0.],
            [1150., 0.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [0., 0.],
            [1000., 0.],
            100
        ));
    }

    // 路径交错但错峰通过：两线段在 (1000,500) 几何相交，最近相对距离约 354 毫米，不冲突；
    // 改成与 A 同时到达交点的横穿则立刻冲突。
    #[test]
    fn crossing_paths_only_conflict_when_times_overlap() {
        assert!(!conflicts(
            [0., 500.],
            [2000., 500.],
            100,
            [1000., 2000.],
            [1000., 0.],
            100
        ));
        assert!(conflicts(
            [0., 500.],
            [2000., 500.],
            100,
            [1000., 0.],
            [1000., 1000.],
            100
        ));
    }

    // 端点重叠：起点或终点重合立即冲突，双方原地重合也是全程冲突。
    #[test]
    fn overlapping_endpoints_conflict() {
        assert!(conflicts(
            [1000., 1000.],
            [2000., 1000.],
            100,
            [1000., 1000.],
            [500., 1000.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [2000., 0.],
            100,
            [4000., 0.],
            [2000., 0.],
            100
        ));
        assert!(conflicts(
            [500., 500.],
            [500., 500.],
            50,
            [500., 500.],
            [500., 500.],
            50
        ));
    }

    // 无效参数 fail-closed：非有限、越界坐标或越界半径一律按冲突拒绝。
    #[test]
    fn invalid_inputs_fail_closed() {
        assert!(conflicts(
            [f64::NAN, 0.],
            [1000., 0.],
            100,
            [5000., 0.],
            [5000., 0.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [f64::INFINITY, 0.],
            100,
            [5000., 0.],
            [5000., 0.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [-1., 0.],
            [5000., 0.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [5000., 0.],
            [128001., 0.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [1000., 0.],
            49,
            [5000., 0.],
            [5000., 0.],
            100
        ));
        assert!(conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [5000., 0.],
            [5000., 0.],
            2001
        ));
        // 同参数的合法基线不冲突，证明上面的 true 来自拒绝而非几何。
        assert!(!conflicts(
            [0., 0.],
            [1000., 0.],
            100,
            [5000., 0.],
            [5000., 0.],
            100
        ));
    }

    // 数值边界：坐标 0 与 128000、半径 50 与 2000 都合法；最大半径和 4000 恰好相切放行。
    #[test]
    fn numeric_boundaries_are_accepted() {
        assert!(conflicts(
            [0., 0.],
            [128000., 128000.],
            50,
            [64000., 64000.],
            [64000., 64000.],
            2000
        ));
        assert!(!conflicts(
            [0., 0.],
            [128000., 0.],
            50,
            [64000., 100.],
            [64000., 100.],
            50
        ));
        assert!(!conflicts(
            [0., 0.],
            [2000., 0.],
            2000,
            [1000., 4000.],
            [1000., 4000.],
            2000
        ));
        assert!(conflicts(
            [0., 0.],
            [2000., 0.],
            2000,
            [1000., 3999.],
            [1000., 3999.],
            2000
        ));
    }
}
