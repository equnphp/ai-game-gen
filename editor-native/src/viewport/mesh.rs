//! 视口基本体网格：三角列表、逐顶点法线，全部为自有几何，不读取外部模型。
//! 尺寸口径与 native/engine3d 的碰撞体一致：盒体按完整尺寸居中，角色胶囊脚底在原点，
//! 坡道的作者位置是坡底中点。

use super::math::{Mat4, normalize};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Mesh {
    fn vertex(&mut self, position: [f32; 3], normal: [f32; 3]) -> u32 {
        let index = self.positions.len() as u32;
        self.positions.push(position);
        self.normals.push(normal);
        index
    }

    /// 追加一段四边形（两个三角形）。
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.indices.extend_from_slice(&[a, b, c, a, c, d]);
    }

    /// 把另一份网格按矩阵变换后接在后面；法线按方向变换后重新归一化。
    pub fn append(&mut self, other: &Mesh, transform: &Mat4) {
        let base = self.positions.len() as u32;
        for (position, normal) in other.positions.iter().zip(&other.normals) {
            let normal = normalize(transform.transform_dir(*normal)).unwrap_or([0., 1., 0.]);
            self.vertex(transform.transform_point(*position), normal);
        }
        self.indices.extend(other.indices.iter().map(|index| index + base));
    }

    /// CPU 逐三角形遍历，供同一帧的拾取使用。
    pub fn triangles(&self) -> impl Iterator<Item = [[f32; 3]; 3]> + '_ {
        self.indices.chunks_exact(3).map(move |triangle| {
            [
                self.positions[triangle[0] as usize],
                self.positions[triangle[1] as usize],
                self.positions[triangle[2] as usize],
            ]
        })
    }

    pub fn is_valid(&self) -> bool {
        self.positions.len() == self.normals.len()
            && !self.positions.is_empty()
            && self.indices.len() % 3 == 0
            && self.indices.iter().all(|index| (*index as usize) < self.positions.len())
            && self.positions.iter().flatten().all(|value| value.is_finite())
            && self.normals.iter().flatten().all(|value| value.is_finite())
    }

    /// 完整尺寸 size 的盒子，中心在原点；每个面独立法线。
    pub fn box_mesh(size: [f32; 3]) -> Mesh {
        let h = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        let mut mesh = Mesh::default();
        // 六个面：轴向与朝向；面上的四个角在该面的另外两个轴上展开。
        for (axis, sign) in [(0usize, 1f32), (0, -1.), (1, 1.), (1, -1.), (2, 1.), (2, -1.)] {
            let (u, v) = match axis { 0 => (1, 2), 1 => (0, 2), _ => (0, 1) };
            let mut normal = [0.; 3];
            normal[axis] = sign;
            let ids: Vec<u32> = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].iter().map(|(su, sv)| {
                let mut point = [0.; 3];
                point[axis] = sign * h[axis];
                point[u] = su * h[u];
                point[v] = sv * h[v];
                mesh.vertex(point, normal)
            }).collect();
            mesh.quad(ids[0], ids[1], ids[2], ids[3]);
        }
        mesh
    }

    /// 角色胶囊：总高 height、半径 radius，脚底在 y = 0，与 Jolt CapsuleShape(h/2 - r, r) 加 (0, h/2, 0) 偏移一致。
    pub fn capsule(height: f32, radius: f32) -> Mesh {
        const RADIAL: usize = 16;
        const HALF: usize = 4;
        let mut mesh = Mesh::default();
        let direction = |theta: f32, phi: f32| [phi.cos() * theta.cos(), phi.sin(), phi.cos() * theta.sin()];
        let mut rings: Vec<Vec<u32>> = Vec::new();
        for (half, count) in [(0, HALF), (1, HALF)] {
            for k in 0..count {
                let phi = if half == 0 {
                    -std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_2 * (k + 1) as f32 / HALF as f32
                } else {
                    std::f32::consts::FRAC_PI_2 * k as f32 / HALF as f32
                };
                let center_y = if half == 0 { radius } else { height - radius };
                let ring: Vec<u32> = (0..RADIAL).map(|n| {
                    let theta = 2. * std::f32::consts::PI * n as f32 / RADIAL as f32;
                    let d = direction(theta, phi);
                    mesh.vertex([d[0] * radius, center_y + d[1] * radius, d[2] * radius], d)
                }).collect();
                rings.push(ring);
            }
        }
        for pair in rings.windows(2) {
            for n in 0..RADIAL {
                let next = (n + 1) % RADIAL;
                mesh.quad(pair[0][n], pair[1][n], pair[1][next], pair[0][next]);
            }
        }
        let bottom = mesh.vertex([0., 0., 0.], [0., -1., 0.]);
        let top = mesh.vertex([0., height, 0.], [0., 1., 0.]);
        for n in 0..RADIAL {
            let next = (n + 1) % RADIAL;
            mesh.indices.extend_from_slice(&[bottom, rings[0][next], rings[0][n]]);
            let last = rings.len() - 1;
            mesh.indices.extend_from_slice(&[top, rings[last][n], rings[last][next]]);
        }
        mesh
    }

    /// 钥匙：立在 XY 平面的环、沿 +X 的柄和两个齿，整体约 0.7 m 高。
    pub fn key() -> Mesh {
        let mut mesh = Mesh::default();
        const MAJOR: usize = 12;
        const MINOR: usize = 8;
        let (ring_radius, tube) = (0.22f32, 0.045f32);
        let mut grid: Vec<Vec<u32>> = Vec::new();
        for u in 0..=MAJOR {
            let theta = 2. * std::f32::consts::PI * u as f32 / MAJOR as f32;
            let row: Vec<u32> = (0..=MINOR).map(|v| {
                let phi = 2. * std::f32::consts::PI * v as f32 / MINOR as f32;
                let normal = [phi.cos() * theta.cos(), phi.cos() * theta.sin(), phi.sin()];
                let center = [ring_radius * theta.cos(), ring_radius * theta.sin(), 0.];
                let position = [
                    center[0] + tube * normal[0],
                    center[1] + tube * normal[1],
                    center[2] + tube * normal[2],
                ];
                mesh.vertex(position, normal)
            }).collect();
            grid.push(row);
        }
        for pair in grid.windows(2) {
            for v in 0..MINOR {
                mesh.quad(pair[0][v], pair[1][v], pair[1][v + 1], pair[0][v + 1]);
            }
        }
        let shaft = Mat4::translation([0.44, 0., 0.]);
        mesh.append(&Mesh::box_mesh([0.44, 0.07, 0.07]), &shaft);
        for x in [0.48f32, 0.6] {
            mesh.append(&Mesh::box_mesh([0.06, 0.16, 0.07]), &Mat4::translation([x, -0.1, 0.]));
        }
        mesh
    }

    /// 沿 +Y 的圆锥：底面在 y = 0、半径 1，顶点在 y = 1；平移手柄的箭头经矩阵缩放后使用。
    pub fn cone(segments: usize) -> Mesh {
        let sides = segments.max(3);
        let mut mesh = Mesh::default();
        let mut base = Vec::with_capacity(sides);
        for side in 0..sides {
            let angle = 2. * std::f32::consts::PI * side as f32 / sides as f32;
            let radial = [angle.cos(), 0., angle.sin()];
            base.push(mesh.vertex([radial[0], 0., radial[2]], radial));
        }
        let tip = mesh.vertex([0., 1., 0.], [0., 1., 0.]);
        let bottom = mesh.vertex([0., 0., 0.], [0., -1., 0.]);
        for side in 0..sides {
            let a = base[side];
            let b = base[(side + 1) % sides];
            mesh.indices.extend_from_slice(&[a, b, tip]);
            mesh.indices.extend_from_slice(&[b, a, bottom]);
        }
        mesh
    }

    /// 检查点：地面上的环带、立杆和小旗，整体落在触发区底面。
    pub fn checkpoint(outer: f32, inner: f32) -> Mesh {
        const SEGMENTS: usize = 32;
        let mut mesh = Mesh::default();
        let y = 0.02;
        for n in 0..SEGMENTS {
            let a = 2. * std::f32::consts::PI * n as f32 / SEGMENTS as f32;
            let b = 2. * std::f32::consts::PI * (n + 1) as f32 / SEGMENTS as f32;
            let mut point = |radius: f32, angle: f32| mesh.vertex([radius * angle.cos(), y, radius * angle.sin()], [0., 1., 0.]);
            let (o0, i0, o1, i1) = (point(outer, a), point(inner, a), point(outer, b), point(inner, b));
            mesh.indices.extend_from_slice(&[o0, o1, i0, i1, i0, o1]);
        }
        let pole_x = -outer + 0.12;
        mesh.append(&Mesh::box_mesh([0.06, 1.3, 0.06]), &Mat4::translation([pole_x, 0.65, 0.]));
        mesh.append(&Mesh::box_mesh([0.5, 0.3, 0.04]), &Mat4::translation([pole_x + 0.28, 1.14, 0.]));
        mesh
    }
}

/// 盒子的 12 条边（线列表顶点），中心在原点。
pub(crate) fn wire_box(size: [f32; 3]) -> Vec<[f32; 3]> {
    let h = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
    let corner = |x: f32, y: f32, z: f32| [x * h[0], y * h[1], z * h[2]];
    let mut out = Vec::with_capacity(24);
    for y in [-1., 1.] {
        for z in [-1., 1.] {
            out.extend_from_slice(&[corner(-1., y, z), corner(1., y, z)]);
        }
        for x in [-1., 1.] {
            out.extend_from_slice(&[corner(x, y, -1.), corner(x, y, 1.)]);
        }
    }
    for x in [-1., 1.] {
        for z in [-1., 1.] {
            out.extend_from_slice(&[corner(x, -1., z), corner(x, 1., z)]);
        }
    }
    out
}

/// y = 0 平面上的网格线（线列表顶点），不含 x = 0 与 z = 0 两条轴线。
pub(crate) fn grid(half_extent: i32, step: f32) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    if step <= 0. || half_extent <= 0 {
        return out;
    }
    let edge = half_extent as f32 * step;
    for n in -half_extent..=half_extent {
        if n == 0 {
            continue;
        }
        let at = n as f32 * step;
        out.extend_from_slice(&[[at, 0., -edge], [at, 0., edge]]);
        out.extend_from_slice(&[[-edge, 0., at], [edge, 0., at]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_has_six_faces_with_outward_normals() {
        let mesh = Mesh::box_mesh([2., 4., 6.]);
        assert!(mesh.is_valid());
        assert_eq!(mesh.positions.len(), 24);
        assert_eq!(mesh.triangles().count(), 12);
        for triangle in mesh.triangles() {
            let center = [(triangle[0][0] + triangle[1][0] + triangle[2][0]) / 3., (triangle[0][1] + triangle[1][1] + triangle[2][1]) / 3., (triangle[0][2] + triangle[1][2] + triangle[2][2]) / 3.];
            assert!(center[0].abs() <= 1. + 1e-5 && center[1].abs() <= 2. + 1e-5 && center[2].abs() <= 3. + 1e-5);
        }
        // 每个顶点的法线指向外侧：法线与位置的点积等于该方向的半边长。
        for (normal, position) in mesh.normals.iter().zip(&mesh.positions) {
            let expected = [1f32, 2., 3.].iter().zip(normal).filter(|(_, n)| **n != 0.).map(|(h, _)| *h).sum::<f32>();
            assert!((normal[0] * position[0] + normal[1] * position[1] + normal[2] * position[2] - expected).abs() < 1e-5);
        }
        assert_eq!(Mesh::box_mesh([1., 1., 1.]).normals.iter().filter(|n| n[1] == 1.).count(), 4);
    }

    #[test]
    fn capsule_stands_on_origin_with_expected_height() {
        let mesh = Mesh::capsule(1.8, 0.3);
        assert!(mesh.is_valid());
        let min_y = mesh.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let max_y = mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        let width = mesh.positions.iter().map(|p| p[0]).fold(0f32, |a, b| a.max(b.abs()));
        assert!((min_y - 0.).abs() < 1e-5 && (max_y - 1.8).abs() < 1e-5);
        assert!((width - 0.3).abs() < 1e-5);
        assert!(mesh.triangles().count() > 200);
    }

    #[test]
    fn key_checkpoint_and_wire_helpers_are_finite() {
        assert!(Mesh::key().is_valid());
        let cone = Mesh::cone(8);
        assert!(cone.is_valid());
        assert_eq!(cone.triangles().count(), 16);
        let top = cone.positions.iter().find(|p| p[1] == 1.).unwrap();
        assert_eq!(top, &[0., 1., 0.]);
        assert!(Mesh::checkpoint(1.2, 1.0).is_valid());
        assert_eq!(wire_box([1., 1., 1.]).len(), 24);
        assert_eq!(grid(2, 1.).len(), 16);
        assert!(grid(0, 1.).is_empty() && grid(3, 0.).is_empty());
        assert_eq!(Mesh::default().is_valid(), false);
    }

    #[test]
    fn append_transforms_positions_and_rebases_indices() {
        let mut mesh = Mesh::default();
        let unit = Mesh::box_mesh([1., 1., 1.]);
        mesh.append(&unit, &Mat4::translation([10., 0., 0.]));
        mesh.append(&unit, &Mat4::translation([0., 10., 0.]));
        assert!(mesh.is_valid());
        assert_eq!(mesh.indices.len(), 72);
        assert_eq!(mesh.indices.last(), Some(&47));
        assert!(mesh.positions[..24].iter().all(|p| p[0] >= 9.5));
        assert!(mesh.positions[24..].iter().all(|p| p[1] >= 9.5));
    }
}
