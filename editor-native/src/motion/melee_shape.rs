//! 近战攻击扇形与目标实心圆的平面接触判定。
//! 扇形闭区域（含边界）顶点在攻击者中心、半径为 reach_mm 毫米、朝向 heading
//! （0 指向 +Z，方向 [sin(heading), cos(heading)]），张角为 2×half_angle_deg。
//! 只消费纯几何参数，不读取快照、文档或任何运行状态。

use crate::motion::Point;

// 合法输入域与相邻几何单元一致：坐标毫米闭区间 0..=128000，
// 攻击半径毫米闭区间 1..=130000（集成几何半径按技能距离 128000 加自身半径 2000 计算）。
const COORD_MAX: f64 = 128000.;
const REACH_MAX: u32 = 130000;

/// 扇形闭区域是否与目标实心圆接触，相切即算接触。
/// 判据是“目标圆心到扇形的最近距离 ≤ 目标半径”，最近点在扇形边界三段上取候选：
/// 端帽圆弧的径向投影与两条侧边线段的钳位垂足（含顶点与端帽端点），
/// 因此张角大于半平面、正后方顶点、侧向擦边都能正确处理，不能只用中心方向或只比较半径。
/// 半角 180 度退化为整圆，按圆心距直接比较。
/// 无效参数（坐标或朝向非有限、坐标越界、半角/攻击半径/目标半径越界）一律返回 false。
pub(super) fn touches_sector(
    origin: Point,
    heading: f64,
    reach_mm: u32,
    half_angle_deg: u16,
    target: Point,
    target_radius_mm: u32,
) -> bool {
    let domain_ok = valid_point(origin)
        && valid_point(target)
        && heading.is_finite()
        && (1..=180).contains(&half_angle_deg)
        && (1..=REACH_MAX).contains(&reach_mm)
        && (50..=2000).contains(&target_radius_mm);
    if !domain_ok {
        return false;
    }
    let dx = target[0] - origin[0];
    let dz = target[1] - origin[1];
    let rho = dx.hypot(dz);
    let reach = f64::from(reach_mm);
    let target_radius = f64::from(target_radius_mm);
    // 半角 180 度退化为整圆：接触即圆心距不超过 reach + 目标半径，不走扇形边界候选。
    if half_angle_deg == 180 {
        return (rho - reach).max(0.) <= target_radius;
    }
    // 朝向约定与 crowd/playback 一致：heading = atan2(dx, dz)，0 指向 +Z。
    let (sx, cz) = heading.sin_cos();
    // 方位角用点积余弦表达：cos(ang) >= cos(half) 等价于 ang <= half，免去 acos 的额外舍入；
    // 同心（rho == 0）按正前方处理。
    let cos_ang = if rho > 0. {
        (dx * sx + dz * cz) / rho
    } else {
        1.
    };
    let in_angle = cos_ang >= f64::from(half_angle_deg).to_radians().cos();
    // 圆心已落在扇形闭区域内（含两条侧边与端帽边界）：最近距离为 0，目标圆非空必接触。
    if in_angle && rho <= reach {
        return true;
    }
    // 圆心到扇形边界的最近距离，在端帽圆弧与两条侧边线段上取候选最小值。
    // 端帽圆弧：方位角在扇形范围内时最近点是径向投影；走到这里必有 rho > reach。
    let mut best = if in_angle { rho - reach } else { f64::INFINITY };
    // 两条侧边线段（含顶点与端帽端点）：端点 = reach·[sin(h±half), cos(h±half)]，
    // 用和角公式从 sin_cos 展开（注意其返回顺序为 (sin, cos)，此前解构颠倒会算错侧边端点）；
    // 垂足参数钳位到 [0,1]，钳位后退化为顶点或端点距离。
    let (sh, ch) = f64::from(half_angle_deg).to_radians().sin_cos();
    for side in [sh, -sh] {
        let ex = reach * (sx * ch + cz * side);
        let ez = reach * (cz * ch - sx * side);
        let t = ((dx * ex + dz * ez) / (reach * reach)).clamp(0., 1.);
        best = best.min((dx - t * ex).hypot(dz - t * ez));
    }
    // 两闭集相切也算接触：最近距离不超过目标半径即接触。
    best <= target_radius
}

fn valid_point(p: Point) -> bool {
    p.iter()
        .all(|v| v.is_finite() && (0. ..=COORD_MAX).contains(v))
}

#[cfg(test)]
mod tests {
    use super::touches_sector;
    use std::f64::consts::{FRAC_PI_2, PI};

    // 基线：攻击者在 (4000, 4000)、目标半径 50，目标点以相对位移给出。
    // 合法域要求坐标非负，负向擦边用例随原点平移后同样落入合法坐标。
    const ORIGIN: [f64; 2] = [4000., 4000.];
    fn hit(target: [f64; 2], heading: f64, half: u16, reach: u32) -> bool {
        touches_sector(
            ORIGIN,
            heading,
            reach,
            half,
            [ORIGIN[0] + target[0], ORIGIN[1] + target[1]],
            50,
        )
    }

    // 端帽擦边：沿朝向轴恰在 reach+radius 处相切算接触，外移一毫米即错过；
    // 圆心恰落在端帽上属于闭区域边界，同样接触。
    #[test]
    fn cap_grazing_touches_and_one_millimeter_more_misses() {
        assert!(hit([1050., 0.], FRAC_PI_2, 45, 1000));
        assert!(!hit([1051., 0.], FRAC_PI_2, 45, 1000));
        assert!(hit([1000., 0.], FRAC_PI_2, 45, 1000));
    }

    // 侧边擦边：半角 90 度、朝向 +X 时一条侧边恰为 +Z 轴线段，
    // 圆心在扇形角域之外横向相距 50 毫米相切，外移一毫米即错过。
    #[test]
    fn side_edge_grazing_touches_and_one_millimeter_more_misses() {
        assert!(hit([-50., 500.], FRAC_PI_2, 90, 1000));
        assert!(!hit([-51., 500.], FRAC_PI_2, 90, 1000));
    }

    // 端帽端点与顶点擦边：目标圆恰与侧边远端点 (0, 1000) 相切、正后方恰与
    // 顶点相距 50 毫米都算接触，各外移一毫米即错过。
    #[test]
    fn endpoint_and_vertex_grazing_touch_and_one_millimeter_more_miss() {
        assert!(hit([-50., 1000.], FRAC_PI_2, 90, 1000));
        assert!(!hit([-51., 1000.], FRAC_PI_2, 90, 1000));
        assert!(hit([-50., 0.], FRAC_PI_2, 90, 1000));
        assert!(!hit([-51., 0.], FRAC_PI_2, 90, 1000));
    }

    // 转向：同一目标随朝向旋转在命中与脱靶之间翻转，锁定 [sin, cos] 与 +Z 基准的约定；
    // 朝 +X 的 45 度锥内取约 84 度方向的圆心，必接触；攻击者与目标同心（rho == 0）也接触。
    #[test]
    fn heading_turns_the_cone_and_inside_always_touches() {
        assert!(!hit([1000., 0.], 0., 45, 5000));
        assert!(hit([1000., 0.], FRAC_PI_2, 45, 5000));
        assert!(!hit([0., 1000.], PI, 45, 5000));
        assert!(hit([0., -1000.], PI, 45, 5000));
        assert!(hit([500., 50.], FRAC_PI_2, 45, 1000));
        assert!(hit([0., 0.], FRAC_PI_2, 45, 1000));
    }

    // 反例：只比较中心距会误判——正后方目标仍在攻击半径内但不在锥内；
    // 侧向目标中心距可达但偏离窄锥。沿锥轴的对照点则命中。
    #[test]
    fn radius_or_center_only_reasoning_gives_wrong_answers() {
        assert!(!hit([0., -600.], 0., 45, 1000));
        assert!(!hit([1500., 0.], 0., 10, 2000));
        assert!(hit([0., 1000.], 0., 10, 2000));
    }

    // 张角大于半平面：135 度半角覆盖侧后方但不含正后方；
    // 180 度半角退化为整圆，正后方恰在 reach+radius 处相切。
    #[test]
    fn obtuse_cone_and_full_disk_extremes() {
        assert!(hit([519., -300.], 0., 135, 1000));
        assert!(!hit([0., -500.], 0., 135, 1000));
        assert!(hit([0., -1050.], 0., 180, 1000));
        assert!(!hit([0., -1051.], 0., 180, 1000));
    }

    // 无效参数一律 false，同参数合法基线为 true，证明 false 来自拒绝而非几何。
    #[test]
    fn invalid_inputs_return_false() {
        for bad in [0u16, 181] {
            assert!(!hit([500., 0.], FRAC_PI_2, bad, 1000));
        }
        for bad in [0u32, 130001] {
            assert!(!hit([500., 0.], FRAC_PI_2, 45, bad));
        }
        for bad in [49u32, 2001] {
            assert!(!touches_sector([0., 0.], 0., 1000, 45, [500., 0.], bad));
        }
        for bad in [f64::NAN, f64::INFINITY] {
            assert!(!hit([500., 0.], bad, 45, 1000));
        }
        for bad in [[-1., 0.], [128001., 0.], [f64::NAN, 0.]] {
            assert!(!touches_sector([0., 0.], 0., 1000, 45, bad, 50));
        }
        for bad in [[-1., 0.], [0., f64::INFINITY]] {
            assert!(!touches_sector(bad, 0., 1000, 45, [500., 0.], 50));
        }
        assert!(hit([500., 0.], FRAC_PI_2, 45, 1000));
    }

    // 合同边界值全部合法：坐标 0 与 128000、攻击半径 1 与 130000、
    // 半角 1 与 180、目标半径 50 与 2000。
    #[test]
    fn contract_boundaries_are_valid_inputs() {
        assert!(hit([0., 1.], 0., 1, 1));
        assert!(touches_sector([0., 0.], 0., 130000, 1, [0., 128000.], 50));
        assert!(touches_sector(
            [0., 0.],
            0.,
            130000,
            180,
            [0., 128000.],
            2000
        ));
        assert!(touches_sector(
            [128000., 128000.],
            0.,
            130000,
            180,
            [128000., 128000.],
            2000
        ));
    }
}
