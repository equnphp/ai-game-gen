//! 听者用同一批遮雨物体的实际三角面判断头顶覆盖，不改变碰撞与导航。
use super::scene::{Scene, local_bounds, world_bounds};
type V = [f32; 3];

pub(super) fn covers(kind: &str) -> bool {
    matches!(
        kind,
        "range-wall" | "range-cover" | "static" | "roof" | "foliage"
    )
}

fn overhead([a, b, c]: [V; 3], p: V) -> bool {
    // 投影到水平面求重心坐标，直立墙面、窗洞和斜檐外侧不能充当屋顶。
    let area = |b: V, c: V| (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
    let d = area(b, c);
    if d.abs() < 1e-7 {
        return false;
    }
    let u = area(p, c) / d;
    let v = area(b, p) / d;
    u >= 0. && v >= 0. && u + v <= 1. && a[1] + u * (b[1] - a[1]) + v * (c[1] - a[1]) > p[1] + 0.07
}

pub(super) fn sheltered(scene: &Scene, p: V) -> bool {
    scene.objects.iter().filter(|o| covers(&o.kind)).any(|o| {
        let Some(mesh) = o.shape.mesh() else {
            return false;
        };
        let [lo, hi] = world_bounds(&o.world, local_bounds(&o.shape));
        if hi[1] <= p[1] + 0.07 || [0, 2].iter().any(|&i| p[i] < lo[i] || p[i] > hi[i]) {
            return false;
        }
        mesh.triangles()
            .any(|tri| overhead(tri.map(|q| o.world.transform_point(q)), p))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pitched_roof_excludes_hole_edge_and_vertical_panels() {
        let t = [[0., 1., 0.], [2., 3., 0.], [0., 1., 2.]];
        assert!(overhead(t, [1., 1.8, 1.]));
        assert!(!overhead(t, [1., 1.98, 1.]));
        assert!(!overhead(t, [1.1, 0., 1.]));
        assert!(!overhead([[0.; 3], [0., 3., 1.], [0., 3., 3.]], [0.; 3]));
        assert!(covers("foliage") && !covers("view") && !covers("range-floor"));
    }
}
