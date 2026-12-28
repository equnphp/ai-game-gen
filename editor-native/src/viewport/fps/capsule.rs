//! 敌方虚拟弹丸线段与玩家竖直胶囊体的最早接触检测。
//!
//! 意图：为扫描弹道命中判定求解线段 start→end 上最早进入胶囊体的参数 t∈[0,1]
//! （0=起点，1=终点）。胶囊体以 feet 为脚底、总高 height（含上下两半球）、
//! 半径 radius，沿 +Y 竖直放置。内部几何全部用 f64，保证高速线段与切线情形的数值稳定。

/// 判定区间边界的浮点容差（t 为无量纲比例，仅吸收边界舍入）
const T_EPS: f64 = 1e-12;

/// 竖直分带：下球区、圆柱侧区、上球区
#[derive(Clone, Copy)]
enum Zone {
    Lower,
    Shaft,
    Upper,
}

/// 求线段与竖直胶囊体的最早接触比例 t。
///
/// 起点已在胶囊内部或表面时返回 `Some(0.0)`；零长线段在外部、输入非有限、
/// 或参数非法（radius≤0、height<2·radius）时返回 `None`。
pub(super) fn first_contact(
    start: [f32; 3],
    end: [f32; 3],
    feet: [f32; 3],
    radius: f32,
    height: f32,
) -> Option<f32> {
    // 非有限输入直接拒绝，避免 NaN/Inf 污染几何推导
    let finite = |p: [f32; 3]| p.iter().all(|v| v.is_finite());
    if !finite(start) || !finite(end) || !finite(feet) || !radius.is_finite() || !height.is_finite()
    {
        return None;
    }
    let r = radius as f64;
    let h = height as f64;
    // 参数合法性：半径为正且总高不小于两倍半径，否则不构成合法胶囊
    if r <= 0.0 || h < 2.0 * r {
        return None;
    }

    let sx = start[0] as f64;
    let sy = start[1] as f64;
    let sz = start[2] as f64;
    let dx = end[0] as f64 - sx;
    let dy = end[1] as f64 - sy;
    let dz = end[2] as f64 - sz;

    // 胶囊轴段即下、上两球心的连线；中间高度带为圆柱侧区
    let ax = feet[0] as f64;
    let ay = feet[1] as f64 + r;
    let az = feet[2] as f64;
    let by = feet[1] as f64 + h - r;
    let ex = sx - ax;
    let ez = sz - az;

    // 接触函数 f(t)=dist²−r²（≤0 即接触），统一写成二次式 f(t)=(a·t+2b)·t+c
    // 球区：到球心的完整三维距离
    let sphere = |cy: f64| -> (f64, f64, f64) {
        let vy = sy - cy;
        (
            dx * dx + dz * dz + dy * dy,
            ex * dx + ez * dz + vy * dy,
            ex * ex + ez * ez + vy * vy - r * r,
        )
    };
    // 圆柱侧区：轴段竖直，仅水平距离参与
    let shaft = || -> (f64, f64, f64) {
        (
            dx * dx + dz * dz,
            ex * dx + ez * dz,
            ex * ex + ez * ez - r * r,
        )
    };
    let eval = |q: (f64, f64, f64), t: f64| -> f64 {
        let (a, b, c) = q;
        (a * t + 2.0 * b) * t + c
    };

    // 按前进方向排列三个竖直带的 t 区间；边界由 y(t) 越过球心高度的时刻确定，
    // 裁剪到 [0,1] 后恰好就是该高度带的实际占据范围
    let order: [(Zone, f64, f64); 3] = if dy > 0.0 {
        let tb = (ay - sy) / dy;
        let tt = (by - sy) / dy;
        [(Zone::Lower, 0.0, tb), (Zone::Shaft, tb, tt), (Zone::Upper, tt, 1.0)]
    } else if dy < 0.0 {
        let tb = (ay - sy) / dy;
        let tt = (by - sy) / dy;
        [(Zone::Upper, 0.0, tt), (Zone::Shaft, tt, tb), (Zone::Lower, tb, 1.0)]
    } else {
        // 无竖直位移：只可能接触起始高度所在的一个带
        let only = if sy < ay {
            Zone::Lower
        } else if sy > by {
            Zone::Upper
        } else {
            Zone::Shaft
        };
        [(only, 0.0, 1.0), (only, 1.0, 0.0), (only, 1.0, 0.0)]
    };

    for (zone, lo0, hi0) in order {
        let lo = lo0.max(0.0);
        let hi = hi0.min(1.0);
        // 空区间：线段未进入该高度带
        if lo > hi {
            continue;
        }
        let q = match zone {
            Zone::Lower => sphere(ay),
            Zone::Shaft => shaft(),
            Zone::Upper => sphere(by),
        };
        // 带入口（含 t=0）已接触：起点在内部/表面，或恰好跨带进入
        if eval(q, lo) <= 0.0 {
            return Some(lo as f32);
        }
        // 入口在外部：解二次方程取带内最早进入根
        if let Some(t) = earliest_root(q.0, q.1, q.2, lo, hi) {
            return Some(t as f32);
        }
    }
    None
}

/// 在 [lo,hi] 内求 a·t²+2b·t+c≤0 的最早 t；调用前提是 f(lo)>0。
/// 恰好切线对应判别式为 0，同样返回接触点。
fn earliest_root(a: f64, b: f64, c: f64, lo: f64, hi: f64) -> Option<f64> {
    if a == 0.0 {
        // 零位移线段：起点未接触则位置不变，永无新接触
        return None;
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        // 判别式为负：本带内不相交（disc==0 的切线走下方）
        return None;
    }
    // a>0 时较小根即最早进入点；容差吸收边界舍入，避免贴边命中漏检
    let t = (-b - disc.sqrt()) / a;
    if t >= lo - T_EPS && t <= hi + T_EPS {
        Some(t.clamp(lo, hi))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::first_contact;

    // 常用测试胶囊：脚底在原点，半径 0.5，总高 1.8（球心高度 0.5 与 1.3）
    const R: f32 = 0.5;
    const H: f32 = 1.8;

    fn close(t: Option<f32>, want: f32) -> bool {
        matches!(t, Some(v) if (v - want).abs() < 1e-5)
    }

    #[test]
    fn start_inside_returns_zero() {
        assert_eq!(first_contact([0.0, 0.9, 0.0], [3.0, 0.9, 0.0], [0.0; 3], R, H), Some(0.0));
        assert_eq!(first_contact([0.0, 1.4, 0.0], [0.0, 3.0, 0.0], [0.0; 3], R, H), Some(0.0));
    }

    #[test]
    fn start_on_surface_returns_zero() {
        assert_eq!(first_contact([R, 0.9, 0.0], [2.0, 0.9, 0.0], [0.0; 3], R, H), Some(0.0));
    }

    #[test]
    fn perpendicular_side_hit() {
        // 垂直入射侧面：x 从 1.5 到 -0.5，接触于 x=0.5 → t=0.5
        let t = first_contact([1.5, 0.9, 0.0], [-0.5, 0.9, 0.0], [0.0; 3], R, H);
        assert!(close(t, 0.5), "got {t:?}");
    }

    #[test]
    fn endpoint_contact_returns_one() {
        // 终点恰在表面 → t=1
        let t = first_contact([1.5, 0.9, 0.0], [0.5, 0.9, 0.0], [0.0; 3], R, H);
        assert!(close(t, 1.0), "got {t:?}");
    }

    #[test]
    fn tangent_to_shaft_hits() {
        // 沿 z 负向、x 偏移恰为 r 的切线路径，在 z=0 处相切 → t=0.5
        let t = first_contact([R, 0.9, 2.0], [R, 0.9, -2.0], [0.0; 3], R, H);
        assert!(close(t, 0.5), "got {t:?}");
    }

    #[test]
    fn vertical_drop_hits_top_cap() {
        // 竖直下落命中顶部半球：接触于 y=1.8 → t=(3-1.8)/2.5=0.48
        let t = first_contact([0.0, 3.0, 0.0], [0.0, 0.5, 0.0], [0.0; 3], R, H);
        assert!(close(t, 0.48), "got {t:?}");
    }

    #[test]
    fn fast_segment_tunnels_from_above() {
        // 高速穿透：整段跨越胶囊，最早接触仍在顶部 y=1.8 → t=0.32
        let t = first_contact([0.0, 5.0, 0.0], [0.0, -5.0, 0.0], [0.0; 3], R, H);
        assert!(close(t, 0.32), "got {t:?}");
    }

    #[test]
    fn sphere_only_capsule() {
        // height=2r 退化为纯球体：接触于 x=0.5 → t=0.75
        let t = first_contact([2.0, 0.5, 0.0], [0.0, 0.5, 0.0], [0.0; 3], R, 1.0);
        assert!(close(t, 0.75), "got {t:?}");
    }

    #[test]
    fn offset_feet_respected() {
        // 脚底在 (1,0,2)：接触于 x=1.5 → t=1.5/2.5=0.6
        let t = first_contact([3.0, 0.9, 2.0], [0.5, 0.9, 2.0], [1.0, 0.0, 2.0], R, H);
        assert!(close(t, 0.6), "got {t:?}");
    }

    #[test]
    fn miss_returns_none() {
        // 水平掠过（距轴 1.0 > r）→ 未命中
        assert_eq!(first_contact([1.0, 0.9, 2.0], [1.0, 0.9, -2.0], [0.0; 3], R, H), None);
        // 背向远离 → 未命中
        assert_eq!(first_contact([2.0, 0.9, 0.0], [4.0, 0.9, 0.0], [0.0; 3], R, H), None);
    }

    #[test]
    fn zero_length_outside_returns_none() {
        assert_eq!(first_contact([3.0, 0.9, 0.0], [3.0, 0.9, 0.0], [0.0; 3], R, H), None);
    }

    #[test]
    fn invalid_inputs_return_none() {
        // 总高不足两倍半径
        assert_eq!(first_contact([0.0, 0.9, 0.0], [1.0, 0.9, 0.0], [0.0; 3], R, 0.9), None);
        // 半径非正
        assert_eq!(first_contact([0.0, 0.9, 0.0], [1.0, 0.9, 0.0], [0.0; 3], 0.0, H), None);
        // 非有限输入
        assert_eq!(first_contact([f32::NAN, 0.9, 0.0], [1.0, 0.9, 0.0], [0.0; 3], R, H), None);
        assert_eq!(first_contact([1.5, 0.9, 0.0], [f32::INFINITY, 0.9, 0.0], [0.0; 3], R, H), None);
        assert_eq!(first_contact([1.5, 0.9, 0.0], [-0.5, 0.9, 0.0], [0.0; 3], f32::NAN, H), None);
    }
}
