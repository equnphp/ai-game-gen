//! 只编码真实三角面的无栈 BVH；构建失败由调用方选择非光追路径。
const MAX_TRIANGLES: usize = 32_768;
const LEAF_SIZE: usize = 4;

#[derive(Clone, Copy, Debug)]
pub(super) struct Triangle {
    pub(super) p: [[f32; 3]; 3],
    pub(super) color: [f32; 3],
    pub(super) material: f32,
}

pub(super) struct Tree {
    pub(super) nodes: Vec<u8>,
    pub(super) triangles: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Node {
    min: [f32; 3],
    max: [f32; 3],
    end: u32,
    leaf: u32,
}

fn edges(t: &Triangle) -> Option<[[f32; 3]; 2]> {
    if !t
        .p
        .iter()
        .flatten()
        .chain(t.color.iter())
        .all(|v| v.is_finite())
        || !t.material.is_finite()
        || !(0.0..=7.0).contains(&t.material)
    {
        return None;
    }
    let mut e = [[0.; 3]; 2];
    for i in 0..2 {
        for axis in 0..3 {
            let d = f64::from(t.p[i + 1][axis]) - f64::from(t.p[0][axis]);
            if d.abs() > f64::from(f32::MAX) {
                return None;
            }
            e[i][axis] = d as f32;
        }
    }
    // 用双精度判断面积，避免中间叉积在 f32 中溢出或下溢。
    let a = e[0].map(f64::from);
    let b = e[1].map(f64::from);
    let n = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    (n.iter().any(|v| *v != 0.)).then_some(e)
}

fn centroid(t: &Triangle, axis: usize) -> f64 {
    t.p.iter().map(|p| f64::from(p[axis])).sum::<f64>() / 3.
}

fn bounds(triangles: &[Triangle]) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [-f32::MAX; 3];
    for t in triangles {
        for p in t.p {
            for axis in 0..3 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
    }
    for axis in 0..3 {
        // 在极端坐标使用 f64 算裕量并夹到有限范围，避免产生无限边界。
        let scale = f64::from(lo[axis]).abs().max(f64::from(hi[axis]).abs());
        let pad = (scale * 1e-6).max(1e-5);
        let limit = f64::from(f32::MAX);
        lo[axis] = (f64::from(lo[axis]) - pad).max(-limit) as f32;
        hi[axis] = (f64::from(hi[axis]) + pad).min(limit) as f32;
    }
    (lo, hi)
}

fn fill(triangles: &mut [Triangle], start: usize, nodes: &mut Vec<Node>) {
    let (min, max) = bounds(triangles);
    let index = nodes.len();
    nodes.push(Node {
        min,
        max,
        end: 0,
        leaf: 0,
    });
    if triangles.len() <= LEAF_SIZE {
        nodes[index].leaf = ((start as u32) << 8) | triangles.len() as u32;
    } else {
        let mut axis = 0;
        for a in 1..3 {
            if f64::from(max[a]) - f64::from(min[a]) > f64::from(max[axis]) - f64::from(min[axis]) {
                axis = a;
            }
        }
        let mid = triangles.len() / 2;
        // 只做中位划分；相同中心再按真实数据排序键区分，避免任意输入顺序导致光照不稳定。
        triangles.select_nth_unstable_by(mid, |a, b| {
            centroid(a, axis)
                .total_cmp(&centroid(b, axis))
                .then_with(|| {
                    a.p.iter()
                        .flatten()
                        .chain(a.color.iter())
                        .chain(std::iter::once(&a.material))
                        .zip(
                            b.p.iter()
                                .flatten()
                                .chain(b.color.iter())
                                .chain(std::iter::once(&b.material)),
                        )
                        .map(|(x, y)| x.total_cmp(y))
                        .find(|o| !o.is_eq())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        let (left, right) = triangles.split_at_mut(mid);
        fill(left, start, nodes);
        fill(right, start + mid, nodes);
    }
    nodes[index].end = nodes.len() as u32;
}

fn put_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn build(triangles: &mut [Triangle]) -> Option<Tree> {
    if triangles.is_empty() || triangles.len() > MAX_TRIANGLES {
        return None;
    }
    // 原地压紧有效三角形，后续只对前缀建立索引。
    let mut count = 0;
    for i in 0..triangles.len() {
        if edges(&triangles[i]).is_some() {
            triangles.swap(count, i);
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let triangles = &mut triangles[..count];
    let mut nodes = Vec::with_capacity(count.saturating_mul(2));
    fill(triangles, 0, &mut nodes);
    let mut node_bytes = Vec::with_capacity(nodes.len() * 32);
    for n in nodes {
        for v in n.min {
            put_f32(&mut node_bytes, v);
        }
        put_u32(&mut node_bytes, n.end);
        for v in n.max {
            put_f32(&mut node_bytes, v);
        }
        put_u32(&mut node_bytes, n.leaf);
    }
    let mut triangle_bytes = Vec::with_capacity(count * 64);
    for t in triangles {
        let edge = edges(t)?;
        for v in t.p[0] {
            put_f32(&mut triangle_bytes, v);
        }
        put_f32(&mut triangle_bytes, t.material);
        for v in edge[0] {
            put_f32(&mut triangle_bytes, v);
        }
        put_f32(&mut triangle_bytes, 0.);
        for v in edge[1] {
            put_f32(&mut triangle_bytes, v);
        }
        put_f32(&mut triangle_bytes, 0.);
        for v in t.color {
            put_f32(&mut triangle_bytes, v);
        }
        put_f32(&mut triangle_bytes, 0.);
    }
    Some(Tree {
        nodes: node_bytes,
        triangles: triangle_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn triangle(x: f32) -> Triangle {
        Triangle {
            p: [[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]],
            color: [0.25, 0.5, 1.],
            material: 2.,
        }
    }
    fn u(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }
    fn f(bytes: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn leaf_layout_and_filtered_inputs() {
        let mut bad = triangle(0.);
        bad.p[2] = bad.p[0];
        let mut nonfinite = triangle(0.);
        nonfinite.p[0][0] = f32::NAN;
        let mut material = triangle(0.);
        material.material = -1.;
        assert!(build(&mut [bad, nonfinite, material]).is_none());
        let tree = build(&mut [bad, triangle(2.), nonfinite]).unwrap();
        assert_eq!((tree.nodes.len(), tree.triangles.len()), (32, 64));
        assert_eq!((u(&tree.nodes, 12), u(&tree.nodes, 28)), (1, 1));
        assert!(f(&tree.nodes, 0) < 2. && f(&tree.nodes, 16) > 3.);
        assert_eq!((f(&tree.triangles, 0), f(&tree.triangles, 12)), (2., 2.));
        assert_eq!((f(&tree.triangles, 16), f(&tree.triangles, 36)), (1., 1.));
        assert_eq!((f(&tree.triangles, 48), f(&tree.triangles, 60)), (0.25, 0.));
    }

    #[test]
    fn preorder_skip_indices_and_leaf_ranges_cover_every_triangle() {
        let mut input: Vec<_> = (0..33).map(|i| triangle(i as f32)).collect();
        let tree = build(&mut input).unwrap();
        let n = tree.nodes.len() / 32;
        assert_eq!(u(&tree.nodes, 12) as usize, n);
        let mut covered = vec![false; 33];
        for i in 0..n {
            let end = u(&tree.nodes, i * 32 + 12) as usize;
            let leaf = u(&tree.nodes, i * 32 + 28);
            assert!(end > i && end <= n);
            if leaf != 0 {
                assert_eq!(end, i + 1);
                let (start, count) = ((leaf >> 8) as usize, (leaf & 255) as usize);
                assert!((1..=4).contains(&count));
                for x in &mut covered[start..start + count] {
                    assert!(!*x);
                    *x = true;
                }
            } else {
                let right = u(&tree.nodes, (i + 1) * 32 + 12) as usize;
                assert!(right > i + 1 && right < end);
                assert_eq!(u(&tree.nodes, right * 32 + 12) as usize, end);
            }
        }
        assert!(covered.into_iter().all(|v| v));
    }

    #[test]
    fn coincident_centers_extremes_and_repeatable_encoding() {
        let mut input = vec![triangle(0.); 17];
        for (i, t) in input.iter_mut().enumerate() {
            t.color[0] = i as f32 / 17.;
        }
        let mut other = input.clone();
        let a = build(&mut input).unwrap();
        let b = build(&mut other).unwrap();
        assert_eq!(a.nodes, b.nodes);
        assert_eq!(a.triangles, b.triangles);
        let large = Triangle {
            p: [[f32::MAX, 0., 0.], [f32::MAX, 1., 0.], [f32::MAX, 0., 1.]],
            ..triangle(0.)
        };
        let tree = build(&mut [large]).unwrap();
        assert!(f(&tree.nodes, 0).is_finite() && f(&tree.nodes, 16).is_finite());
        assert!(build(&mut vec![triangle(0.); MAX_TRIANGLES + 1]).is_none());
    }
}
