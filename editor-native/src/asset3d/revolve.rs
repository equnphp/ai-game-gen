//! 旋转基本体使用自有几何，Y 轴向上；索引逆时针朝外。
use super::Mesh;
use std::f32::consts::{PI, TAU};

fn valid_segments(segments: usize) -> bool {
    matches!(segments, 16 | 24 | 32)
}

fn unit2(x: f32, y: f32) -> Option<[f32; 2]> {
    let length = x.hypot(y);
    (length.is_finite() && length > 0.).then(|| [x / length, y / length])
}

// 拒绝浮点精度不足导致的零面积面，避免把退化索引交给后续模型管线。
fn complete(mesh: Mesh) -> Mesh {
    if mesh.positions.len() != mesh.normals.len()
        || mesh.indices.len() % 3 != 0
        || !mesh
            .positions
            .iter()
            .chain(mesh.normals.iter())
            .flatten()
            .all(|v| v.is_finite())
    {
        return Mesh::default();
    }
    for tri in mesh.indices.chunks_exact(3) {
        let Some(a) = mesh.positions.get(tri[0] as usize) else {
            return Mesh::default();
        };
        let Some(b) = mesh.positions.get(tri[1] as usize) else {
            return Mesh::default();
        };
        let Some(c) = mesh.positions.get(tri[2] as usize) else {
            return Mesh::default();
        };
        let e = |p: &[f32; 3], q: &[f32; 3]| -> [f64; 3] {
            std::array::from_fn(|i| f64::from(p[i]) - f64::from(q[i]))
        };
        let u = e(b, a);
        let v = e(c, a);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let area2 = n.iter().map(|x| x * x).sum::<f64>();
        if !area2.is_finite() || area2 <= 1e-24 {
            return Mesh::default();
        }
    }
    mesh
}

/// 按轮廓的实际 y 和半径生成旋转体；上下封盖与侧面分开法线。
pub(super) fn lathe(profile: &[[f32; 2]], segments: usize) -> Mesh {
    if !valid_segments(segments)
        || !(2..=12).contains(&profile.len())
        || profile.iter().any(|p| {
            !p[0].is_finite()
                || !p[1].is_finite()
                || !(-0.5..=0.5).contains(&p[0])
                || !(0.01..=0.5).contains(&p[1])
        })
        || profile.windows(2).any(|pair| pair[0][0] >= pair[1][0])
    {
        return Mesh::default();
    }
    let mut slopes = Vec::with_capacity(profile.len() - 1);
    for pair in profile.windows(2) {
        let Some(n) = unit2(pair[1][0] - pair[0][0], pair[0][1] - pair[1][1]) else {
            return Mesh::default();
        };
        slopes.push(n);
    }
    // 超过 30° 的轮廓折角用两套顶点法线；较平滑处平均相邻截面法线。
    let smooth = |a: [f32; 2], b: [f32; 2]| -> [f32; 2] {
        if a[0] * b[0] + a[1] * b[1] >= 0.866_025_4 {
            unit2(a[0] + b[0], a[1] + b[1]).unwrap_or(b)
        } else {
            b
        }
    };
    let mut mesh = Mesh::default();
    for (i, pair) in profile.windows(2).enumerate() {
        let current = slopes[i];
        let lower = if i > 0 {
            smooth(slopes[i - 1], current)
        } else {
            current
        };
        let upper = if i + 1 < slopes.len() {
            smooth(slopes[i + 1], current)
        } else {
            current
        };
        let base = mesh.positions.len() as u32;
        for (point, n) in [(pair[0], lower), (pair[1], upper)] {
            for j in 0..segments {
                let angle = TAU * j as f32 / segments as f32;
                let (s, c) = angle.sin_cos();
                mesh.positions.push([point[1] * c, point[0], point[1] * s]);
                mesh.normals.push([n[0] * c, n[1], n[0] * s]);
            }
        }
        for j in 0..segments {
            let a = base + j as u32;
            let b = base + ((j + 1) % segments) as u32;
            let upper_a = a + segments as u32;
            let upper_b = b + segments as u32;
            mesh.indices.extend([a, upper_a, upper_b, a, upper_b, b]);
        }
    }
    for (point, top) in [(profile[0], false), (profile[profile.len() - 1], true)] {
        let base = mesh.positions.len() as u32;
        let normal = if top { [0., 1., 0.] } else { [0., -1., 0.] };
        mesh.positions.push([0., point[0], 0.]);
        mesh.normals.push(normal);
        for j in 0..segments {
            let (s, c) = (TAU * j as f32 / segments as f32).sin_cos();
            mesh.positions.push([point[1] * c, point[0], point[1] * s]);
            mesh.normals.push(normal);
        }
        for j in 0..segments {
            let a = base + 1 + j as u32;
            let b = base + 1 + ((j + 1) % segments) as u32;
            if top {
                mesh.indices.extend([base, b, a]);
            } else {
                mesh.indices.extend([base, a, b]);
            }
        }
    }
    complete(mesh)
}

/// 直径为 1 的球；单顶点极点避免经线处的零面积三角形。
pub(super) fn sphere(segments: usize) -> Mesh {
    if !valid_segments(segments) {
        return Mesh::default();
    }
    let rings = segments / 2 - 1;
    let mut mesh = Mesh::default();
    mesh.positions.push([0., -0.5, 0.]);
    mesh.normals.push([0., -1., 0.]);
    for ring in 1..=rings {
        let phi = PI * ring as f32 / (segments / 2) as f32;
        let radius = 0.5 * phi.sin();
        let y = -0.5 * phi.cos();
        for j in 0..segments {
            let (s, c) = (TAU * j as f32 / segments as f32).sin_cos();
            let position = [radius * c, y, radius * s];
            mesh.positions.push(position);
            mesh.normals.push(position.map(|v| v * 2.));
        }
    }
    let top = mesh.positions.len() as u32;
    mesh.positions.push([0., 0.5, 0.]);
    mesh.normals.push([0., 1., 0.]);
    for j in 0..segments {
        let a = 1 + j as u32;
        let b = 1 + ((j + 1) % segments) as u32;
        mesh.indices.extend([0, a, b]);
        let last = 1 + ((rings - 1) * segments) as u32;
        mesh.indices
            .extend([top, last + ((j + 1) % segments) as u32, last + j as u32]);
    }
    for ring in 0..rings - 1 {
        let base = 1 + (ring * segments) as u32;
        for j in 0..segments {
            let a = base + j as u32;
            let b = base + ((j + 1) % segments) as u32;
            let upper_a = a + segments as u32;
            let upper_b = b + segments as u32;
            mesh.indices.extend([a, upper_a, upper_b, a, upper_b, b]);
        }
    }
    complete(mesh)
}

/// Y 轴圆环：主半径随管半径收缩，确保外径始终为 1。
pub(super) fn torus(tube: f32, segments: usize) -> Mesh {
    if !valid_segments(segments) || !tube.is_finite() || !(0.03..=0.21).contains(&tube) {
        return Mesh::default();
    }
    let major = 0.5 - tube;
    let mut mesh = Mesh::default();
    for i in 0..segments {
        let (st, ct) = (TAU * i as f32 / segments as f32).sin_cos();
        for j in 0..segments {
            let (sp, cp) = (TAU * j as f32 / segments as f32).sin_cos();
            mesh.positions.push([
                (major + tube * cp) * ct,
                tube * sp,
                (major + tube * cp) * st,
            ]);
            mesh.normals.push([cp * ct, sp, cp * st]);
        }
    }
    for i in 0..segments {
        for j in 0..segments {
            let a = (i * segments + j) as u32;
            let b = (i * segments + (j + 1) % segments) as u32;
            let c = (((i + 1) % segments) * segments + (j + 1) % segments) as u32;
            let d = (((i + 1) % segments) * segments + j) as u32;
            mesh.indices.extend([a, b, c, a, c, d]);
        }
    }
    complete(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quality(mesh: &Mesh) {
        assert!(!mesh.positions.is_empty() && !mesh.indices.is_empty());
        assert_eq!(mesh.positions.len(), mesh.normals.len());
        for n in &mesh.normals {
            assert!((n.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-4);
        }
        for t in mesh.indices.chunks_exact(3) {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let e = |p: [f32; 3], q: [f32; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
            let u = e(mesh.positions[b], mesh.positions[a]);
            let v = e(mesh.positions[c], mesh.positions[a]);
            let face = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let avg = std::array::from_fn::<_, 3, _>(|i| {
                mesh.normals[a][i] + mesh.normals[b][i] + mesh.normals[c][i]
            });
            assert!(
                face.iter().zip(avg).map(|(x, y)| x * y).sum::<f32>() > 0.,
                "三角面必须朝外且非退化"
            );
        }
    }

    #[test]
    fn lathe_caps_and_sharp_profile_normals() {
        let profile = [[-0.5, 0.1], [0., 0.1], [0.5, 0.5]];
        for segments in [16, 24, 32] {
            let mesh = lathe(&profile, segments);
            quality(&mesh);
            assert_ne!(mesh.normals[segments], mesh.normals[segments * 2]);
            let cap_start = (profile.len() - 1) * segments * 2;
            assert_eq!(mesh.normals[cap_start], [0., -1., 0.]);
            assert_eq!(mesh.normals[cap_start + segments + 1], [0., 1., 0.]);
            assert_eq!(mesh.positions[0][1], -0.5);
        }
        let smooth = lathe(&[[-0.5, 0.2], [0., 0.25], [0.5, 0.3]], 16);
        assert_eq!(smooth.normals[16], smooth.normals[32]);
    }

    #[test]
    fn sphere_and_torus_keep_dimensions_and_outward_faces() {
        for segments in [16, 24, 32] {
            let ball = sphere(segments);
            quality(&ball);
            assert_eq!(ball.positions[0], [0., -0.5, 0.]);
            assert!(ball.positions.iter().any(|p| *p == [0., 0.5, 0.]));
            for tube in [0.03, 0.12, 0.21] {
                let ring = torus(tube, segments);
                quality(&ring);
                assert!((ring.positions[0][0] - 0.5).abs() < 1e-6);
                assert!(ring.positions.iter().all(|p| p[0].hypot(p[2]) <= 0.500_001));
            }
        }
    }

    #[test]
    fn invalid_inputs_return_empty_mesh() {
        assert!(sphere(12).positions.is_empty());
        for tube in [0.02, 0.22, f32::NAN] {
            assert!(torus(tube, 16).positions.is_empty());
        }
        assert!(torus(0.1, 15).positions.is_empty());
        for profile in [
            vec![],
            vec![[0., 0.1]],
            vec![[0., 0.1], [0., 0.2]],
            vec![[-0.5, 0.0], [0.5, 0.1]],
            vec![[-0.5, 0.1], [0.6, 0.1]],
            vec![[-0.5, f32::NAN], [0.5, 0.1]],
        ] {
            assert!(lathe(&profile, 16).positions.is_empty());
        }
        assert!(lathe(&[[-0.5, 0.1], [0.5, 0.1]], 48).positions.is_empty());
    }
}
