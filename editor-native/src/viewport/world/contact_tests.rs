//! `sweep` 单元测试：扫掠圆与固定 AABB 的首次进入判定（物体局部坐标）。
//!
//! 几何约定：
//! - 矩形中心固定在原点，半宽高 half=[hx,hy]，占据 [-hx,hx]×[-hy,hy]；
//! - 半径 radius>0 的圆，圆心从 origin 沿 delta 移动，p(t)=origin+t*delta，t∈0..=1；
//! - 首次进入条件：圆心到矩形的距离首次小于 radius。Minkowski 和为圆角矩形：
//!   面法向接触按轴向间隙判定，角部按到角圆心 (±hx,±hy) 的距离判定；
//! - 命中返回 t 与法线 normal（从矩形指向圆心的单位向量）；
//! - 起始相切且向内推 → t=0；纯擦边（仅触及不进入）、平行、向外、完全静止、
//!   接触点越出 t≤1 截止 → 无碰撞（None）。
//!
//! 用例取解析可精确计算的数值（2.5/0.5/0.375 等均为 f32 精确值），
//! 比较使用容差；不覆盖非法参数与起始已穿透（超出约定范围）。

use super::*;

/// t 的比较容差：理论值为 0、0.375、0.5 等精确数值。
const T_EPS: f32 = 1e-4;
/// 法线分量与模长的比较容差：圆角法线含开方运算。
const N_EPS: f32 = 1e-3;

/// 断言单个 f32 近似相等。
fn assert_close(value: f32, expected: f32, eps: f32, what: &str) {
    assert!(
        (value - expected).abs() <= eps,
        "{what} 期望 {expected} 实际 {value}"
    );
}

/// 断言命中：t、法线分量，以及法线为单位向量。
fn assert_hit(hit: Hit, t: f32, normal: [f32; 2]) {
    assert_close(hit.t, t, T_EPS, "t");
    assert_close(hit.normal[0], normal[0], N_EPS, "normal[0]");
    assert_close(hit.normal[1], normal[1], N_EPS, "normal[1]");
    let len = (hit.normal[0] * hit.normal[0] + hit.normal[1] * hit.normal[1]).sqrt();
    assert_close(len, 1.0, N_EPS, "normal 模长");
}

/// 断言无碰撞。
fn assert_none(hit: Option<Hit>) {
    assert!(hit.is_none(), "期望 None，实际命中");
}

// 高速正向：单帧位移 20 远大于矩形尺寸（宽 4），检验连续判定不漏检。
// 左侧面首次接触条件：圆心 x = -(hx+radius) = -2.5，
// t = (-2.5 - (-10)) / 20 = 0.375，法线自矩形朝左侧圆心 [-1,0]。
#[test]
fn fast_forward_hits_left_face() {
    let hit = sweep([-10.0, 0.0], [20.0, 0.0], [2.0, 1.0], 0.5);
    assert_hit(hit.expect("高速正向应命中"), 0.375, [-1.0, 0.0]);
}

// 高速反向：上例的镜像，检验方向反转后 t 与法线同步翻转。
// 右侧面接触：圆心 x = hx+radius = 2.5，t = (2.5 - 10) / (-20) = 0.375。
#[test]
fn fast_reverse_hits_right_face() {
    let hit = sweep([10.0, 0.0], [-20.0, 0.0], [2.0, 1.0], 0.5);
    assert_hit(hit.expect("高速反向应命中"), 0.375, [1.0, 0.0]);
}

// 非等长半轴：h=[3,1]、x 偏移 0.5，正对顶面下落，
// 检验接触间隙用 hy 而非误用 hx（混淆半轴会得 y=4 或按左右面命中）。
// 顶面接触：圆心 y = hy+radius = 1.25，t = (5 - 1.25) / 10 = 0.375。
#[test]
fn vertical_hit_on_top_face_with_unequal_halves() {
    let hit = sweep([0.5, 5.0], [0.0, -10.0], [3.0, 1.0], 0.25);
    assert_hit(hit.expect("非等长半轴顶面应命中"), 0.375, [0.0, 1.0]);
}

// 圆角精确命中：路径沿右上角圆心 (2,1) 的径向直线进入，接触点在四分之一
// 圆弧上（而非轴对齐面）。圆心到角圆心距离从 5 匀速减到 r=0.5，
// 位移总长 9：t = (5 - 0.5) / 9 = 0.5，法线 = 径向单位向量 [0.6,0.8]
// （3-4-5 直角三角形）。若误按膨胀 AABB 判定会在 t≈0.486 提前命中
// 且法线为 [0,1]，本用例可甄别该实现错误。
#[test]
fn diagonal_hit_on_rounded_corner() {
    let hit = sweep([5.0, 5.0], [-5.4, -7.2], [2.0, 1.0], 0.5);
    assert_hit(hit.expect("圆角径向应命中"), 0.5, [0.6, 0.8]);
}

// 圆角精确性反例：路径与角圆心 (2,1) 的最近距离为 0.6（> r=0.5），
// 最近点 [2.36,1.48] 落在膨胀 AABB 的角内（x<2.5、y<1.5），
// 即"膨胀 AABB 会误报（t≈0.489 侵入上边）而圆角几何应无碰撞"。
// 全程对矩形距离的最小值 0.6 > r，其余区段≥0.75，故必须返回 None。
#[test]
fn passes_through_inflated_aabb_corner_gap() {
    let hit = sweep([1.16, 2.38], [2.4, -1.8], [2.0, 1.0], 0.5);
    assert_none(hit);
}

// 起始相切向内推（面）：起点 (-2.5,0) 距左侧面恰为 r=0.5，
// 向 +x 推进立即进入 → t=0，法线 [-1,0]。
#[test]
fn tangent_start_pushed_in_hits_at_zero() {
    let hit = sweep([-2.5, 0.0], [2.0, 0.0], [2.0, 1.0], 0.5);
    assert_hit(hit.expect("相切向内推应命中 t=0"), 0.0, [-1.0, 0.0]);
}

// 起始相切向内推（圆角）：起点 = 角圆心 (2,1) + r*[0.6,0.8] = [2.3,1.4]，
// 沿径向内推 → t=0，法线 [0.6,0.8]。
#[test]
fn corner_tangent_start_pushed_in_hits_at_zero() {
    let hit = sweep([2.3, 1.4], [-0.6, -0.8], [2.0, 1.0], 0.5);
    assert_hit(hit.expect("圆角相切向内推应命中 t=0"), 0.0, [0.6, 0.8]);
}

// 相切退离：起点相切但沿远离方向移动，距离单调增大，无碰撞。
#[test]
fn tangent_start_moving_away_misses() {
    let hit = sweep([-2.5, 0.0], [-2.0, 0.0], [2.0, 1.0], 0.5);
    assert_none(hit);
}

// 纯擦边滑过：沿 y = hy+radius = 1.5 的直线横移，全程与顶面距离恰为 r，
// 只触及不进入 → None（若误用 dist≤r 判进入会在 t≈0.25 误报）。
#[test]
fn grazing_slide_along_face_misses() {
    let hit = sweep([-4.0, 1.5], [8.0, 0.0], [2.0, 1.0], 0.5);
    assert_none(hit);
}

// 平行运动：沿 y = 2.0（距顶面 1.0 > r）平行横移，无任何接近 → None。
#[test]
fn parallel_motion_beyond_face_misses() {
    let hit = sweep([-4.0, 2.0], [8.0, 0.0], [2.0, 1.0], 0.5);
    assert_none(hit);
}

// 完全静止：delta 为零，圆心不移动，永不进入 → None。
#[test]
fn static_delta_never_hits() {
    let hit = sweep([5.0, 5.0], [0.0, 0.0], [2.0, 1.0], 0.5);
    assert_none(hit);
}

// 截止前不足：位移在距接触面 0.1 处停止（延长线接触需 t = 1.5/1.4 ≈ 1.071 > 1），
// 运动段未达矩形 → None。
#[test]
fn segment_ending_just_short_misses() {
    let hit = sweep([-4.0, 0.0], [1.4, 0.0], [2.0, 1.0], 0.5);
    assert_none(hit);
}

// 局部接触的误差预算按米计算。位移幅度变化不应把深度穿透当成合法相切。
#[test]
fn starting_tolerance_tracks_local_distance_not_travel_time() {
    for speed in [0.02, 1., 400.] {
        for (delta, expected) in [(0.0000005, true), (0.000002, false)] {
            let p = [2.5 - delta, 0.];
            let corner = [2.3 - 0.6 * delta, 1.4 - 0.8 * delta];
            for (start, movement) in [(p, [-speed, 0.]), (corner, [-0.6 * speed, -0.8 * speed])] {
                let hit = sweep(start, movement, [2., 1.], 0.5);
                assert_eq!(hit.map(|h| h.t), expected.then_some(0.));
                assert_none(sweep(start, movement.map(|v| -v), [2., 1.], 0.5));
            }
        }
    }
}
