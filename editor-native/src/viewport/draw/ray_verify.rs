//! CPU 参考仅检查软件光追数据和命中，不代表 GPU 或设备验证。

use super::ray_bvh::{Tree, Triangle, build};

type V = [f32; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V, s: f32) -> V {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn valid_ray(origin: V, direction: V) -> bool {
    origin.iter().chain(direction.iter()).all(|v| v.is_finite()) && dot(direction, direction) > 0.0
}

// 暴力参考使用射线与平面交点、再用重心坐标判断面内；不依赖 BVH 中的求交实现。
fn reference(origin: V, direction: V, triangles: &[Triangle]) -> Option<f32> {
    if !valid_ray(origin, direction) {
        return None;
    }
    let mut best = f32::INFINITY;
    for triangle in triangles {
        let a = triangle.p[0];
        let u = sub(triangle.p[1], a);
        let v = sub(triangle.p[2], a);
        let normal = cross(u, v);
        let denominator = dot(normal, direction);
        if denominator.abs() < 1.0e-8 {
            continue;
        }
        let t = dot(normal, sub(a, origin)) / denominator;
        if t <= 1.0e-5 || t >= best {
            continue;
        }
        let point = sub(add(origin, mul(direction, t)), a);
        let uu = dot(u, u);
        let uv = dot(u, v);
        let vv = dot(v, v);
        let det = uu * vv - uv * uv;
        if det.abs() < 1.0e-12 {
            continue;
        }
        let b = (dot(point, u) * vv - dot(point, v) * uv) / det;
        let c = (dot(point, v) * uu - dot(point, u) * uv) / det;
        if b >= 0.0 && c >= 0.0 && b + c <= 1.0 {
            best = t;
        }
    }
    best.is_finite().then_some(best)
}

fn word(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn float(data: &[u8], offset: usize) -> Option<f32> {
    let value = f32::from_bits(word(data, offset)?);
    value.is_finite().then_some(value)
}
fn vec3(data: &[u8], offset: usize) -> Option<V> {
    Some([
        float(data, offset)?,
        float(data, offset + 4)?,
        float(data, offset + 8)?,
    ])
}

fn intersects_box(origin: V, direction: V, lo: V, hi: V, best: f32) -> bool {
    let (mut near, mut far) = (0.0_f32, best);
    for axis in 0..3 {
        if direction[axis] == 0.0 {
            if origin[axis] < lo[axis] || origin[axis] > hi[axis] {
                return false;
            }
        } else {
            let a = (lo[axis] - origin[axis]) / direction[axis];
            let b = (hi[axis] - origin[axis]) / direction[axis];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if far < near {
                return false;
            }
        }
    }
    true
}

// 展开的三角面使用 Möller–Trumbore，与上述平面参考相互独立。
fn packed_hit(origin: V, direction: V, a: V, u: V, v: V) -> Option<f32> {
    let h = cross(direction, v);
    let det = dot(u, h);
    if det.abs() < 1.0e-8 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(origin, a);
    let b = inv * dot(s, h);
    if !(0.0..=1.0).contains(&b) {
        return None;
    }
    let q = cross(s, u);
    let c = inv * dot(direction, q);
    if c < 0.0 || b + c > 1.0 {
        return None;
    }
    let t = inv * dot(v, q);
    (t > 1.0e-5 && t.is_finite()).then_some(t)
}

// 先检查整个二进制的边界，再用预序跳转遍历；损坏输入必须有界拒绝。
fn trace(tree: &Tree, origin: V, direction: V) -> Result<Option<f32>, &'static str> {
    if !valid_ray(origin, direction) {
        return Ok(None);
    }
    if tree.nodes.is_empty() || tree.nodes.len() % 32 != 0 || tree.triangles.len() % 64 != 0 {
        return Err("layout");
    }
    let count = tree.nodes.len() / 32;
    let triangles = tree.triangles.len() / 64;
    for index in 0..count {
        let base = index * 32;
        let lo = vec3(&tree.nodes, base).ok_or("bounds")?;
        let hi = vec3(&tree.nodes, base + 16).ok_or("bounds")?;
        let end = word(&tree.nodes, base + 12).ok_or("end")? as usize;
        let leaf = word(&tree.nodes, base + 28).ok_or("leaf")?;
        if (0..3).any(|axis| lo[axis] > hi[axis])
            || end <= index
            || end > count
            || (index == 0 && end != count)
        {
            return Err("node");
        }
        if leaf == 0 {
            if end <= index + 1 {
                return Err("branch");
            }
        } else {
            let first = (leaf >> 8) as usize;
            let length = (leaf & 255) as usize;
            if !(1..=4).contains(&length)
                || first.checked_add(length).is_none_or(|end| end > triangles)
                || end != index + 1
            {
                return Err("leaf");
            }
        }
    }
    let mut index = 0;
    let mut best = f32::INFINITY;
    while index < count {
        let base = index * 32;
        let lo = vec3(&tree.nodes, base).ok_or("bounds")?;
        let hi = vec3(&tree.nodes, base + 16).ok_or("bounds")?;
        let end = word(&tree.nodes, base + 12).ok_or("end")? as usize;
        let leaf = word(&tree.nodes, base + 28).ok_or("leaf")?;
        if !intersects_box(origin, direction, lo, hi, best) {
            index = end;
            continue;
        }
        if leaf != 0 {
            for tri in (leaf >> 8) as usize..(leaf >> 8) as usize + (leaf & 255) as usize {
                let offset = tri * 64;
                let a = vec3(&tree.triangles, offset).ok_or("triangle")?;
                let u = vec3(&tree.triangles, offset + 16).ok_or("triangle")?;
                let v = vec3(&tree.triangles, offset + 32).ok_or("triangle")?;
                if let Some(t) = packed_hit(origin, direction, a, u, v) {
                    best = best.min(t);
                }
            }
        }
        index += 1;
    }
    Ok(best.is_finite().then_some(best))
}

fn triangle(p: [V; 3]) -> Triangle {
    Triangle {
        p,
        color: [0.3, 0.4, 0.5],
        material: 0.2,
    }
}

fn compare(triangles: &[Triangle], rays: &[(V, V)]) {
    let mut input = triangles.to_vec();
    let tree = build(&mut input).expect("非空有限几何应能建立 BVH");
    assert_eq!(tree.triangles.len(), triangles.len() * 64);
    for &(origin, direction) in rays {
        let actual = trace(&tree, origin, direction).expect("BVH 字节布局有效");
        let expected = reference(origin, direction, triangles);
        match (actual, expected) {
            (None, None) => (),
            (Some(a), Some(b)) => assert!((a - b).abs() <= 0.0001 * (1.0 + b.abs()), "{a} != {b}"),
            _ => panic!("BVH 与暴力命中不一致: {actual:?} / {expected:?}"),
        }
    }
}

#[test]
fn parallel_negative_nearest_inside_and_miss() {
    let triangles = [
        triangle([[-2.0, -2.0, 2.0], [2.0, -2.0, 2.0], [0.0, 2.0, 2.0]]),
        triangle([[-2.0, -2.0, 5.0], [2.0, -2.0, 5.0], [0.0, 2.0, 5.0]]),
    ];
    let rays = [
        ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 6.0], [0.0, 0.0, -1.0]),
        ([0.0, 0.0, 3.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 3.0], [1.0, 0.0, 0.0]),
        ([4.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ];
    assert_eq!(reference(rays[0].0, rays[0].1, &triangles), Some(2.0));
    assert_eq!(reference(rays[1].0, rays[1].1, &triangles), Some(1.0));
    compare(&triangles, &rays);
}

#[test]
fn deterministic_multilevel_matches_independent_reference() {
    let mut state = 0x1234_5678_u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 16_777_216.0
    };
    let mut triangles = Vec::new();
    let mut rays = Vec::new();
    for _ in 0..64 {
        let x = next() * 16.0 - 8.0;
        let y = next() * 16.0 - 8.0;
        let z = next() * 15.0 + 1.0;
        triangles.push(triangle([
            [x - 0.4, y - 0.3, z],
            [x + 0.5, y - 0.3, z],
            [x, y + 0.5, z],
        ]));
        rays.push(([x, y, 0.0], [0.0, 0.0, 1.0]));
        rays.push((
            [next() * 30.0 - 15.0, next() * 30.0 - 15.0, 20.0],
            [0.0, 0.0, -1.0],
        ));
    }
    let mut a = triangles.clone();
    let mut b = triangles.clone();
    let one = build(&mut a).expect("有限几何");
    let two = build(&mut b).expect("有限几何");
    assert!(one.nodes.len() > 32);
    assert_eq!(one.nodes, two.nodes);
    assert_eq!(one.triangles, two.triangles);
    compare(&triangles, &rays);
}

#[test]
fn degenerate_and_invalid_rays_do_not_hit() {
    let triangles = [triangle([
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [2.0, 0.0, 1.0],
    ])];
    let mut input = triangles;
    if let Some(tree) = build(&mut input) {
        for direction in [[0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [f32::NAN, 0.0, 1.0]] {
            assert_eq!(trace(&tree, [0.0; 3], direction), Ok(None));
        }
    }
}

#[test]
fn malformed_binary_is_rejected_without_unbounded_walk() {
    let mut input = [triangle([
        [-1.0, -1.0, 2.0],
        [1.0, -1.0, 2.0],
        [0.0, 1.0, 2.0],
    ])];
    let tree = build(&mut input).expect("有限几何");
    let mut broken = Tree {
        nodes: tree.nodes.clone(),
        triangles: tree.triangles.clone(),
    };
    broken.nodes[12..16].copy_from_slice(&0_u32.to_le_bytes());
    assert!(trace(&broken, [0.0; 3], [0.0, 0.0, 1.0]).is_err());
    broken.nodes = tree.nodes.clone();
    broken.triangles.pop();
    assert!(trace(&broken, [0.0; 3], [0.0, 0.0, 1.0]).is_err());
    broken.nodes = tree.nodes.clone();
    broken.triangles = tree.triangles.clone();
    broken.nodes[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(trace(&broken, [0.0; 3], [0.0, 0.0, 1.0]).is_err());
}
