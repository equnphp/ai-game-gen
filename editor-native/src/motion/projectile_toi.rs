//! 同一固定步内两个匀速直线运动圆心的最早接触时刻（time of impact）纯几何求解。
//! 两圆心共用同一 [0,1] 时间参数同步移动，radius 为两半径之和；
//! 只依赖传入坐标，不读取快照、文档或任何运行状态。

/// 求闭区间 [0,1] 上两运动圆最早的圆心距 <= radius 的时刻 t。
/// 起点已重叠或相切返回 0.0；擦边（判别式为零）与恰好终点接触均计命中。
/// 坐标含非有限值或绝对值超过 300000、radius 不在 (0, 5000] 内、
/// 或区间内从未接触时返回 None，不用 epsilon 放宽或收紧任何边界。
pub(super) fn circle_entry(
    a0: [f64; 2],
    a1: [f64; 2],
    b0: [f64; 2],
    b1: [f64; 2],
    radius: f64,
) -> Option<f64> {
    // 合法输入域：坐标有限且幅度受控，半径落在 (0, 5000]，越界一律拒绝。
    for p in [a0, a1, b0, b1] {
        for v in p {
            if !v.is_finite() || v.abs() > 300000. {
                return None;
            }
        }
    }
    if !radius.is_finite() || !(0. < radius && radius <= 5000.) {
        return None;
    }
    // 换到相对参考系：把 b 视为静止，相对位置 p 沿相对速度 v 匀速移动。
    let p = [a0[0] - b0[0], a0[1] - b0[1]];
    let v = [
        (a1[0] - a0[0]) - (b1[0] - b0[0]),
        (a1[1] - a0[1]) - (b1[1] - b0[1]),
    ];
    // 圆心距条件 |p + t*v|^2 <= r^2 展开为 a*t^2 + 2*b*t + c = 0。
    let a = v[0] * v[0] + v[1] * v[1];
    let b = p[0] * v[0] + p[1] * v[1];
    let c = p[0] * p[0] + p[1] * p[1] - radius * radius;
    // 起点已重叠或恰好相切（c = 0 含相切），直接命中起点。
    if c <= 0. {
        return Some(0.);
    }
    // 相对不动（同速）：距离恒定，起点未接触则全程不会接触。
    if a == 0. {
        return None;
    }
    // 起点在外且径向分量不缩小（b >= 0）：距离单调不降，两根同号且非正，必然无解。
    if b >= 0. {
        return None;
    }
    // 判别式小于零：相对轨迹的最近点也碰不到。
    let d = b * b - a * c;
    if d < 0. {
        return None;
    }
    // 此时 c > 0 且 b < 0，两根均为正，最早接触取较小根。直接写
    // (-b - sqrt(d))/a 在擦边（d 趋近 0）时会发生灾难性抵消，
    // 改用等价形式 c/(-b + sqrt(d))，分母严格为正且不依赖经验 epsilon。
    let t = c / (-b + d.sqrt());
    // t 必落在 (0, 1] 才算本步内命中，越界视为区间内未接触。
    (t <= 1.).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::circle_entry;

    // 精确值比较统一放宽到 1e-9，覆盖求根的浮点舍入。
    fn close(t: Option<f64>, expect: f64) {
        assert!((t.unwrap() - expect).abs() <= 1e-9);
    }

    // 对穿：起点终点相距远超半径和，只有同步连续判定才能给出进入时刻。
    #[test]
    fn pass_through_returns_entry_time() {
        // a 沿 x 轴横穿，b 静止于 (0,5)，半径和 6，解析解 (10-√11)/20。
        let t = circle_entry([-10., 0.], [10., 0.], [0., 5.], [0., 5.], 6.);
        close(t, (10. - 11f64.sqrt()) / 20.);
        // 相向而行，间距 16-16t，缩到 2 的时刻是 0.875。
        let t = circle_entry([-8., 0.], [0., 0.], [8., 0.], [0., 0.], 2.);
        close(t, 0.875);
    }

    // 同速：相对不动时距离恒定，间距大于半径和永不接触，恰好相等算起点相切。
    #[test]
    fn same_velocity_depends_only_on_constant_gap() {
        let f = |r| circle_entry([0., 0.], [10., 10.], [20., 0.], [30., 10.], r);
        assert_eq!(f(5.), None);
        assert_eq!(f(20.), Some(0.));
    }

    // 起点重叠直接命中 0；中途擦边与终点接触也计命中。
    #[test]
    fn start_overlap_graze_and_endpoint_hit() {
        assert_eq!(
            circle_entry([1., 1.], [2., 2.], [1., 1.], [3., 3.], 1.),
            Some(0.)
        );
        // 最近距离恰为半径和：擦边 t = 0.5。
        close(
            circle_entry([-10., 0.], [10., 0.], [0., 5.], [0., 5.], 5.),
            0.5,
        );
        // 接触恰好发生在区间终点 t = 1。
        assert_eq!(
            circle_entry([-10., 0.], [-6., 0.], [0., 0.], [0., 0.], 6.),
            Some(1.)
        );
    }

    // 远离、错过与接触晚于终点都返回 None。
    #[test]
    fn separating_miss_and_late_hit_return_none() {
        // 背向而行，径向分量不缩小。
        assert_eq!(
            circle_entry([0., 0.], [-10., 0.], [10., 0.], [20., 0.], 5.),
            None
        );
        // 接近但最近距离远超半径和。
        assert_eq!(
            circle_entry([-10., 0.], [10., 0.], [0., 50.], [0., 50.], 5.),
            None
        );
        // 接触时刻 1.4 晚于区间终点。
        assert_eq!(
            circle_entry([-20., 0.], [-10., 0.], [0., 0.], [0., 0.], 6.),
            None
        );
    }

    // 非法输入一律拒绝：半径越界或非有限、坐标越界或非有限；上界 5000 本身合法。
    #[test]
    fn invalid_inputs_return_none() {
        let ok = |r| circle_entry([0., 0.], [1., 0.], [10., 0.], [9., 0.], r);
        assert_eq!(ok(0.), None);
        assert_eq!(ok(-1.), None);
        assert_eq!(ok(5001.), None);
        assert_eq!(ok(f64::NAN), None);
        assert_eq!(ok(f64::INFINITY), None);
        assert_eq!(
            circle_entry([0., 0.], [0., 0.], [100., 0.], [100., 0.], 5000.),
            Some(0.)
        );
        // 坐标绝对值超过 300000 或非有限。
        assert_eq!(
            circle_entry([300001., 0.], [0., 0.], [10., 0.], [9., 0.], 1.),
            None
        );
        assert_eq!(
            circle_entry([0., f64::INFINITY], [0., 0.], [10., 0.], [9., 0.], 1.),
            None
        );
        assert_eq!(
            circle_entry([0., 0.], [f64::NAN, 0.], [10., 0.], [9., 0.], 1.),
            None
        );
    }
}
