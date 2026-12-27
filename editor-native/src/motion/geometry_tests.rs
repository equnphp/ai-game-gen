//! 几何索引与净空的补充回归：跨桶登记、正反向一致性、最大地图闭合。
use super::*;

/// 旋转细长盒与大圆的包围盒跨越多个空间桶，探测点必须落在远离形状中心的桶内仍被命中。
#[test]
fn rotated_bar_and_large_circle_are_reached_across_bins() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let space = Space::new(
        24,
        8,
        &[true; 192],
        &[
            // 大圆直径 6 m，包围盒横跨桶列 2..=3、桶行 0..=1，圆心在桶 (3,1)。
            Shape::Circle {
                center: [12000, 4000],
                radius: 3000,
            },
            // 45° 细长盒两端伸入桶 (1,0) 与 (0,1)，中心在桶 (1,1)。
            Shape::Box {
                center: [4000, 4000],
                size: [8000, 100],
                yaw_mdeg: 45000,
            },
        ],
    )
    .unwrap();
    // 圆左缘内 1 mm 处于圆心不同的桶列，若只按圆心登记桶会漏检。
    assert!(!space.fit([8951., 4000.], 50));
    assert!(space.fit([8949., 4000.], 50));
    // 圆下缘内 1 mm 处于圆心不同的桶行。
    assert!(!space.fit([12000., 1001.], 50));
    // 盒轴向上距中心 3900 mm 的两点分别在两个端部桶内贴边命中。
    let on_bar = |k: f64| [4000. + k * s, 4000. - k * s];
    assert!(!space.fit(on_bar(3900.), 50));
    assert!(!space.fit(on_bar(-3900.), 50));
    // 端帽外 60 mm 大于角色半径 50 mm，应可站立。
    assert!(space.fit(on_bar(4060.), 50));
    // 横穿大圆的扫掠在圆心左缘接触，法线朝向起点一侧。
    let run = space.sweep([7050., 4000.], [21000., 4000.], 50).unwrap();
    let hit = run.first.unwrap();
    assert_eq!(hit.blocker, Blocker::Shape(0));
    assert!((hit.time * 13950. - 1900.).abs() < 1e-6);
    assert!(hit.normal[0] < -0.99 && hit.normal[1].abs() < 1e-9);
}

/// 同一地图上净空判定必须与行进方向无关：阻挡与通行的线段正反向结论一致。
#[test]
fn straight_line_clearance_is_stable_in_both_directions() {
    // 两个圆关于走廊 y=1000 对称且彼此相切，中间缝隙只容切线通过。
    let space = Space::new(
        4,
        2,
        &[true; 8],
        &[
            Shape::Circle {
                center: [2000, 600],
                radius: 400,
            },
            Shape::Circle {
                center: [2000, 1400],
                radius: 400,
            },
        ],
    )
    .unwrap();
    let cases = [
        // 穿过两圆切点：半径 100 在接触距离 500 内，双向都阻挡。
        ([500., 1000.], [3500., 1000.], false),
        // 圆心上方 500 mm 恰好与圆和地图外缘相切，双向都净空。
        ([200., 1900.], [3800., 1900.], true),
        // 沿走廊下方距下圆心 300 mm 通过，双向都阻挡。
        ([500., 300.], [3500., 300.], false),
    ];
    for &(a, b, open) in &cases {
        assert_eq!(space.clear(a, b, 100), open, "正向 {a:?}->{b:?}");
        assert_eq!(space.clear(b, a, 100), open, "反向 {b:?}->{a:?}");
    }
}

/// 宽 128 高 1 的最大非方形地图必须完全闭合：边界恰好在 extent 半径处，越界一步即不可站立。
#[test]
fn maximum_non_square_map_closes_at_extent_minus_radius() {
    let space = Space::new(128, 1, &[true; 128], &[]).unwrap();
    // 空图四向闭合：两端与上下边都按真实边界核验。
    assert!(space.fit([500., 500.], 500));
    assert!(space.fit([127500., 500.], 500));
    assert!(!space.fit([127501., 500.], 500));
    assert!(!space.fit([64000., 501.], 500));
    assert!(!space.fit([64000., 499.], 500));
    // 全长直线净空恰好相切远端边界仍算通行。
    assert!(space.clear([500., 500.], [127500., 500.], 500));
    // 越过远端的扫掠被边界截停并报告 Boundary(0)，不会逃出地图。
    let run = space.sweep([500., 500.], [200000., 500.], 500).unwrap();
    let hit = run.first.unwrap();
    assert_eq!(hit.blocker, Blocker::Boundary(0));
    assert_eq!(hit.normal, [-1., 0.]);
    assert!(space.fit(run.end, 500) && run.end[0] < 128000.);
}
