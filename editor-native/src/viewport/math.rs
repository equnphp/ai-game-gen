//! 视口用的最小三维数学：列主序 4×4 矩阵、四元数和射线。
//! 只覆盖场景视口需要的运算，不引入图形数学库；wgpu 与 WGSL 的 mat4x4 都按列主序读取。
//! 任何出现非有限值或退化矩阵的运算返回 None，由调用方把原因报给视口，不让 NaN 进入 GPU。

/// 列主序 4×4：`0[c * 4 + r]` 是第 c 列第 r 行。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mat4(pub [f32; 16]);

/// 单位四元数 (x, y, z, w)。
/// `a * b` 等价于 `Mat4::mul(&a, &b)`。
impl std::ops::Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, rhs: Mat4) -> Mat4 {
        Mat4::mul(&self, &rhs)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

/// 世界射线：起点加单位方向。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ray {
    pub origin: [f32; 3],
    pub dir: [f32; 3],
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn length(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

/// 归一化；零向量或非有限值返回 None。
pub(crate) fn normalize(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = length(v);
    if !len.is_finite() || len <= f32::EPSILON {
        return None;
    }
    let out = [v[0] / len, v[1] / len, v[2] / len];
    out.iter().all(|value| value.is_finite()).then_some(out)
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn scale(v: [f32; 3], factor: f32) -> [f32; 3] {
    [v[0] * factor, v[1] * factor, v[2] * factor]
}

impl Quat {
    pub const IDENTITY: Quat = Quat { x: 0., y: 0., z: 0., w: 1. };

    /// 归一化；长度不足或含非有限值时按单位旋转处理并返回 None。
    pub fn normalized(self) -> Option<Quat> {
        let len = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if !len.is_finite() || len <= f32::EPSILON {
            return None;
        }
        let out = Quat { x: self.x / len, y: self.y / len, z: self.z / len, w: self.w / len };
        [out.x, out.y, out.z, out.w].iter().all(|value| value.is_finite()).then_some(out)
    }

    /// 绕 X 轴旋转 angle（弧度）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_axis_x(angle: f32) -> Quat {
        Quat { x: (angle * 0.5).sin(), y: 0., z: 0., w: (angle * 0.5).cos() }
    }

    pub fn rotate(self, v: [f32; 3]) -> [f32; 3] {
        let q = [self.x, self.y, self.z];
        let t = scale(cross(q, v), 2.);
        add(add(v, scale(t, self.w)), cross(q, t))
    }

    /// 把 from 方向转到 to 方向的最短旋转；两个单位向量相反时选垂直轴转 180°。
    pub fn between(from: [f32; 3], to: [f32; 3]) -> Quat {
        let (Some(from), Some(to)) = (normalize(from), normalize(to)) else { return Self::IDENTITY };
        let cosine = dot(from, to);
        if cosine < -1. + 1e-6 {
            // 展臂参考姿势可能沿 X 轴完全反向，旋转轴必须与来源垂直。
            let hint = if from[0].abs() < 0.8 { [1., 0., 0.] } else { [0., 1., 0.] };
            let Some([x,y,z]) = normalize(sub(hint,scale(from,dot(hint,from)))) else {return Self::IDENTITY};
            return Quat { x, y, z, w: 0. };
        }
        let cross = cross(from, to);
        Quat { x: cross[0], y: cross[1], z: cross[2], w: 1. + cosine }.normalized().unwrap_or(Self::IDENTITY)
    }

    /// 四元数相乘：先应用 rhs，再应用 self。
    pub fn mul(self, rhs: Quat) -> Quat {
        Quat {
            x: self.w * rhs.x + self.x * rhs.w + self.y * rhs.z - self.z * rhs.y,
            y: self.w * rhs.y - self.x * rhs.z + self.y * rhs.w + self.z * rhs.x,
            z: self.w * rhs.z + self.x * rhs.y - self.y * rhs.x + self.z * rhs.w,
            w: self.w * rhs.w - self.x * rhs.x - self.y * rhs.y - self.z * rhs.z,
        }
    }

    /// 共轭；单位四元数的共轭就是逆。
    pub fn conjugate(self) -> Quat {
        Quat { x: -self.x, y: -self.y, z: -self.z, w: self.w }
    }

    /// 绕单位轴旋转 angle（弧度）。
    pub fn from_axis_angle(axis: [f32; 3], angle: f32) -> Quat {
        let Some(unit) = normalize(axis) else { return Self::IDENTITY };
        let half = (angle * 0.5).sin_cos();
        Quat { x: unit[0] * half.0, y: unit[1] * half.0, z: unit[2] * half.0, w: half.1 }
    }

    /// 只含旋转的 4×4（列主序）。
    pub fn to_mat4(self) -> Mat4 {
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        let xx = x * x;
        let yy = y * y;
        let zz = z * z;
        let xy = x * y;
        let xz = x * z;
        let yz = y * z;
        let wx = w * x;
        let wy = w * y;
        let wz = w * z;
        Mat4([
            1. - 2. * (yy + zz), 2. * (xy + wz), 2. * (xz - wy), 0.,
            2. * (xy - wz), 1. - 2. * (xx + zz), 2. * (yz + wx), 0.,
            2. * (xz + wy), 2. * (yz - wx), 1. - 2. * (xx + yy), 0.,
            0., 0., 0., 1.,
        ])
    }
}

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([
        1., 0., 0., 0.,
        0., 1., 0., 0.,
        0., 0., 1., 0.,
        0., 0., 0., 1.,
    ]);

    pub fn is_finite(&self) -> bool {
        self.0.iter().all(|value| value.is_finite())
    }

    /// self × rhs。
    pub fn mul(&self, rhs: &Mat4) -> Mat4 {
        let mut out = [0.; 16];
        for c in 0..4 {
            for r in 0..4 {
                let mut sum = 0.;
                for k in 0..4 {
                    sum += self.0[k * 4 + r] * rhs.0[c * 4 + k];
                }
                out[c * 4 + r] = sum;
            }
        }
        Mat4(out)
    }

    /// 以 w = 1 变换点。
    pub fn transform_point(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [
            m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
            m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
            m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
        ]
    }

    /// 以 w = 0 变换方向（忽略平移）。
    pub fn transform_dir(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [
            m[0] * v[0] + m[4] * v[1] + m[8] * v[2],
            m[1] * v[0] + m[5] * v[1] + m[9] * v[2],
            m[2] * v[0] + m[6] * v[1] + m[10] * v[2],
        ]
    }

    pub fn translation(t: [f32; 3]) -> Mat4 {
        Mat4([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., t[0], t[1], t[2], 1.])
    }

    pub fn scaling(s: [f32; 3]) -> Mat4 {
        Mat4([s[0], 0., 0., 0., 0., s[1], 0., 0., 0., 0., s[2], 0., 0., 0., 0., 1.])
    }

    /// 平移 × 旋转 × 缩放。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_trs(t: [f32; 3], rotation: Quat, s: [f32; 3]) -> Mat4 {
        let r = rotation.to_mat4();
        Mat4([
            r.0[0] * s[0], r.0[1] * s[0], r.0[2] * s[0], 0.,
            r.0[4] * s[1], r.0[5] * s[1], r.0[6] * s[1], 0.,
            r.0[8] * s[2], r.0[9] * s[2], r.0[10] * s[2], 0.,
            t[0], t[1], t[2], 1.,
        ])
    }

    /// 右手系透视投影，看向 -Z，裁剪深度 [0, 1]。
    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Option<Mat4> {
        if !(fov_y.is_finite() && aspect.is_finite() && near.is_finite() && far.is_finite())
            || fov_y <= 0. || aspect <= 0. || near <= 0. || far <= near
        {
            return None;
        }
        let f = 1. / (fov_y * 0.5).tan();
        Some(Mat4([
            f / aspect, 0., 0., 0.,
            0., f, 0., 0.,
            0., 0., far / (near - far), -1.,
            0., 0., far * near / (near - far), 0.,
        ]))
    }

    /// 右手系正交投影，看向 -Z，裁剪深度 [0, 1]。
    pub fn orthographic(width: f32, height: f32, near: f32, far: f32) -> Option<Mat4> {
        if !(width.is_finite() && height.is_finite() && near.is_finite() && far.is_finite())
            || width <= 0. || height <= 0. || near <= 0. || far <= near
        {
            return None;
        }
        Some(Mat4([
            2. / width, 0., 0., 0.,
            0., 2. / height, 0., 0.,
            0., 0., 1. / (near - far), 0.,
            0., 0., near / (near - far), 1.,
        ]))
    }

    /// 右手系观察矩阵：视线与 up 平行、或任一输入非有限时返回 None。
    pub fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> Option<Mat4> {
        let forward = normalize(sub(target, eye))?;
        let right = normalize(cross(forward, up))?;
        let true_up = cross(right, forward);
        Some(Mat4([
            right[0], true_up[0], -forward[0], 0.,
            right[1], true_up[1], -forward[1], 0.,
            right[2], true_up[2], -forward[2], 0.,
            -dot(right, eye), -dot(true_up, eye), dot(forward, eye), 1.,
        ]))
    }

    /// 通用 4×4 逆矩阵（伴随矩阵法）；行列式为 0 或非有限时返回 None。
    pub fn inverse(&self) -> Option<Mat4> {
        let m = &self.0;
        let a = |r: usize, c: usize| m[c * 4 + r];
        let det = a(0, 3) * a(1, 2) * a(2, 1) * a(3, 0) - a(0, 2) * a(1, 3) * a(2, 1) * a(3, 0)
            - a(0, 3) * a(1, 1) * a(2, 2) * a(3, 0)
            + a(0, 1) * a(1, 3) * a(2, 2) * a(3, 0)
            + a(0, 2) * a(1, 1) * a(2, 3) * a(3, 0)
            - a(0, 1) * a(1, 2) * a(2, 3) * a(3, 0)
            - a(0, 3) * a(1, 2) * a(2, 0) * a(3, 1)
            + a(0, 2) * a(1, 3) * a(2, 0) * a(3, 1)
            + a(0, 3) * a(1, 0) * a(2, 2) * a(3, 1)
            - a(0, 0) * a(1, 3) * a(2, 2) * a(3, 1)
            - a(0, 2) * a(1, 0) * a(2, 3) * a(3, 1)
            + a(0, 0) * a(1, 2) * a(2, 3) * a(3, 1)
            + a(0, 3) * a(1, 1) * a(2, 0) * a(3, 2)
            - a(0, 1) * a(1, 3) * a(2, 0) * a(3, 2)
            - a(0, 3) * a(1, 0) * a(2, 1) * a(3, 2)
            + a(0, 0) * a(1, 3) * a(2, 1) * a(3, 2)
            + a(0, 1) * a(1, 0) * a(2, 3) * a(3, 2)
            - a(0, 0) * a(1, 1) * a(2, 3) * a(3, 2)
            - a(0, 2) * a(1, 1) * a(2, 0) * a(3, 3)
            + a(0, 1) * a(1, 2) * a(2, 0) * a(3, 3)
            + a(0, 2) * a(1, 0) * a(2, 1) * a(3, 3)
            - a(0, 0) * a(1, 2) * a(2, 1) * a(3, 3)
            - a(0, 1) * a(1, 0) * a(2, 2) * a(3, 3)
            + a(0, 0) * a(1, 1) * a(2, 2) * a(3, 3);
        if !det.is_finite() || det.abs() <= f32::EPSILON {
            return None;
        }
        // 上面的行列式和下面的伴随矩阵按行主序书写，这里逐项转成列主序。
        let rows = [
            a(1, 2) * a(2, 3) * a(3, 1) - a(1, 3) * a(2, 2) * a(3, 1) + a(1, 3) * a(2, 1) * a(3, 2) - a(1, 1) * a(2, 3) * a(3, 2) - a(1, 2) * a(2, 1) * a(3, 3) + a(1, 1) * a(2, 2) * a(3, 3),
            a(0, 3) * a(2, 2) * a(3, 1) - a(0, 2) * a(2, 3) * a(3, 1) - a(0, 3) * a(2, 1) * a(3, 2) + a(0, 1) * a(2, 3) * a(3, 2) + a(0, 2) * a(2, 1) * a(3, 3) - a(0, 1) * a(2, 2) * a(3, 3),
            a(0, 2) * a(1, 3) * a(3, 1) - a(0, 3) * a(1, 2) * a(3, 1) + a(0, 3) * a(1, 1) * a(3, 2) - a(0, 1) * a(1, 3) * a(3, 2) - a(0, 2) * a(1, 1) * a(3, 3) + a(0, 1) * a(1, 2) * a(3, 3),
            a(0, 3) * a(1, 2) * a(2, 1) - a(0, 2) * a(1, 3) * a(2, 1) - a(0, 3) * a(1, 1) * a(2, 2) + a(0, 1) * a(1, 3) * a(2, 2) + a(0, 2) * a(1, 1) * a(2, 3) - a(0, 1) * a(1, 2) * a(2, 3),
            a(1, 3) * a(2, 2) * a(3, 0) - a(1, 2) * a(2, 3) * a(3, 0) - a(1, 3) * a(2, 0) * a(3, 2) + a(1, 0) * a(2, 3) * a(3, 2) + a(1, 2) * a(2, 0) * a(3, 3) - a(1, 0) * a(2, 2) * a(3, 3),
            a(0, 2) * a(2, 3) * a(3, 0) - a(0, 3) * a(2, 2) * a(3, 0) + a(0, 3) * a(2, 0) * a(3, 2) - a(0, 0) * a(2, 3) * a(3, 2) - a(0, 2) * a(2, 0) * a(3, 3) + a(0, 0) * a(2, 2) * a(3, 3),
            a(0, 3) * a(1, 2) * a(3, 0) - a(0, 2) * a(1, 3) * a(3, 0) - a(0, 3) * a(1, 0) * a(3, 2) + a(0, 0) * a(1, 3) * a(3, 2) + a(0, 2) * a(1, 0) * a(3, 3) - a(0, 0) * a(1, 2) * a(3, 3),
            a(0, 2) * a(1, 3) * a(2, 0) - a(0, 3) * a(1, 2) * a(2, 0) + a(0, 3) * a(1, 0) * a(2, 2) - a(0, 0) * a(1, 3) * a(2, 2) - a(0, 2) * a(1, 0) * a(2, 3) + a(0, 0) * a(1, 2) * a(2, 3),
            a(1, 1) * a(2, 3) * a(3, 0) - a(1, 3) * a(2, 1) * a(3, 0) + a(1, 3) * a(2, 0) * a(3, 1) - a(1, 0) * a(2, 3) * a(3, 1) - a(1, 1) * a(2, 0) * a(3, 3) + a(1, 0) * a(2, 1) * a(3, 3),
            a(0, 3) * a(2, 1) * a(3, 0) - a(0, 1) * a(2, 3) * a(3, 0) - a(0, 3) * a(2, 0) * a(3, 1) + a(0, 0) * a(2, 3) * a(3, 1) + a(0, 1) * a(2, 0) * a(3, 3) - a(0, 0) * a(2, 1) * a(3, 3),
            a(0, 1) * a(1, 3) * a(3, 0) - a(0, 3) * a(1, 1) * a(3, 0) + a(0, 3) * a(1, 0) * a(3, 1) - a(0, 0) * a(1, 3) * a(3, 1) - a(0, 1) * a(1, 0) * a(3, 3) + a(0, 0) * a(1, 1) * a(3, 3),
            a(0, 3) * a(1, 1) * a(2, 0) - a(0, 1) * a(1, 3) * a(2, 0) - a(0, 3) * a(1, 0) * a(2, 1) + a(0, 0) * a(1, 3) * a(2, 1) + a(0, 1) * a(1, 0) * a(2, 3) - a(0, 0) * a(1, 1) * a(2, 3),
            a(1, 2) * a(2, 1) * a(3, 0) - a(1, 1) * a(2, 2) * a(3, 0) - a(1, 2) * a(2, 0) * a(3, 1) + a(1, 0) * a(2, 2) * a(3, 1) + a(1, 1) * a(2, 0) * a(3, 2) - a(1, 0) * a(2, 1) * a(3, 2),
            a(0, 1) * a(2, 2) * a(3, 0) - a(0, 2) * a(2, 1) * a(3, 0) + a(0, 2) * a(2, 0) * a(3, 1) - a(0, 0) * a(2, 2) * a(3, 1) - a(0, 1) * a(2, 0) * a(3, 2) + a(0, 0) * a(2, 1) * a(3, 2),
            a(0, 2) * a(1, 1) * a(3, 0) - a(0, 1) * a(1, 2) * a(3, 0) - a(0, 2) * a(1, 0) * a(3, 1) + a(0, 0) * a(1, 2) * a(3, 1) + a(0, 1) * a(1, 0) * a(3, 2) - a(0, 0) * a(1, 1) * a(3, 2),
            a(0, 1) * a(1, 2) * a(2, 0) - a(0, 2) * a(1, 1) * a(2, 0) + a(0, 2) * a(1, 0) * a(2, 1) - a(0, 0) * a(1, 2) * a(2, 1) - a(0, 1) * a(1, 0) * a(2, 2) + a(0, 0) * a(1, 1) * a(2, 2),
        ];
        let mut out = [0.; 16];
        for r in 0..4 {
            for c in 0..4 {
                out[c * 4 + r] = rows[r * 4 + c] / det;
            }
        }
        let inverse = Mat4(out);
        inverse.is_finite().then_some(inverse)
    }

    /// 法线矩阵：左上 3×3 的逆转置，平移清零。
    pub fn normal_matrix(&self) -> Option<Mat4> {
        let mut basis = *self;
        basis.0[12] = 0.;
        basis.0[13] = 0.;
        basis.0[14] = 0.;
        let inverse = basis.inverse()?;
        let mut out = [0.; 16];
        for c in 0..4 {
            for r in 0..4 {
                out[c * 4 + r] = inverse.0[r * 4 + c];
            }
        }
        out[3] = 0.;
        out[7] = 0.;
        out[11] = 0.;
        out[12] = 0.;
        out[13] = 0.;
        out[14] = 0.;
        out[15] = 1.;
        Some(Mat4(out))
    }
}

impl Ray {
    /// 从裁剪空间的逆变换取近、远两点连成射线；两点重合或非有限时返回 None。
    pub fn between(near: [f32; 3], far: [f32; 3]) -> Option<Ray> {
        let dir = normalize(sub(far, near))?;
        Some(Ray { origin: near, dir })
    }

    /// 射线上参数 t 处的点。
    pub fn point(&self, t: f32) -> [f32; 3] {
        add(self.origin, scale(self.dir, t))
    }
}

/// 以 view-proj 把世界点投到归一化屏幕坐标（x、y ∈ [-1, 1]，y 向上）；点在相机后方时返回 None。
pub(crate) fn project(matrix: &Mat4, point: [f32; 3]) -> Option<[f32; 2]> {
    let m = &matrix.0;
    let cx = m[0] * point[0] + m[4] * point[1] + m[8] * point[2] + m[12];
    let cy = m[1] * point[0] + m[5] * point[1] + m[9] * point[2] + m[13];
    let cw = m[3] * point[0] + m[7] * point[1] + m[11] * point[2] + m[15];
    // w ≤ 0 表示点在相机后方或与相机共面，不产生可用的屏幕坐标。
    if !cw.is_finite() || cw <= f32::EPSILON {
        return None;
    }
    let out = [cx / cw, cy / cw];
    out.iter().all(|value| value.is_finite()).then_some(out)
}

/// 以逆 view-proj 把屏幕归一化坐标（x、y ∈ [-1, 1]，y 向上）还原成世界射线。
pub(crate) fn unproject(inverse_view_proj: &Mat4, ndc: [f32; 2]) -> Option<Ray> {
    let project = |z: f32| -> Option<[f32; 3]> {
        let m = &inverse_view_proj.0;
        let x = ndc[0];
        let y = ndc[1];
        let cx = m[0] * x + m[4] * y + m[8] * z + m[12];
        let cy = m[1] * x + m[5] * y + m[9] * z + m[13];
        let cz = m[2] * x + m[6] * y + m[10] * z + m[14];
        let cw = m[3] * x + m[7] * y + m[11] * z + m[15];
        if !cw.is_finite() || cw.abs() <= f32::EPSILON {
            return None;
        }
        let p = [cx / cw, cy / cw, cz / cw];
        p.iter().all(|value| value.is_finite()).then_some(p)
    };
    Ray::between(project(0.)?, project(1.)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    #[test]
    fn quaternion_rotates_axes_and_roundtrips_matrix() {
        let half = Quat::from_axis_x(std::f32::consts::FRAC_PI_2);
        assert!(close(half.rotate([0., 0., 1.]), [0., -1., 0.]));
        assert!(close(half.to_mat4().transform_point([0., 0., 1.]), [0., -1., 0.]));
        assert_eq!(Quat { x: 3., y: 0., z: 0., w: 4. }.normalized().map(|q| q.x), Some(0.6));
        assert_eq!(Quat { x: 0., y: 0., z: 0., w: 0. }.normalized(), None);
        assert_eq!(Quat { x: f32::NAN, y: 0., z: 0., w: 1. }.normalized(), None);
    }

    #[test]
    fn between_rotates_one_axis_onto_another() {
        let to_x = Quat::between([0., 1., 0.], [1., 0., 0.]);
        assert!(close(to_x.rotate([0., 1., 0.]), [1., 0., 0.]));
        let to_z = Quat::between([0., 1., 0.], [0., 0., 1.]);
        assert!(close(to_z.rotate([0., 1., 0.]), [0., 0., 1.]));
        let same = Quat::between([0., 1., 0.], [0., 2., 0.]);
        assert!(close(same.rotate([1., 0., 0.]), [1., 0., 0.]));
        let across = Quat::between([1., 0., 0.], [-1., 0., 0.]);
        assert!(close(across.rotate([1., 0., 0.]), [-1., 0., 0.]));
        let opposite = Quat::between([0., 1., 0.], [0., -1., 0.]);
        assert!(close(opposite.rotate([0., 1., 0.]), [0., -1., 0.]));
        assert_eq!(Quat::between([0.; 3], [1., 0., 0.]), Quat::IDENTITY);
    }

    #[test]
    fn quaternion_multiply_axis_angle_and_inverse() {
        let x = Quat::from_axis_angle([1., 0., 0.], std::f32::consts::FRAC_PI_2);
        let z = Quat::from_axis_angle([0., 0., 1.], std::f32::consts::FRAC_PI_2);
        // 先绕 Z 再绕 X：+X 先到 +Y，再到 +Z。
        let combined = x.mul(z);
        assert!(close(combined.rotate([1., 0., 0.]), [0., 0., 1.]));
        assert!(close(x.mul(x.conjugate()).rotate([0., 1., 0.]), [0., 1., 0.]), "q × q⁻¹ = 单位旋转");
        assert!(close(z.conjugate().rotate(z.rotate([1., 0., 0.])), [1., 0., 0.]));
        assert_eq!(Quat::from_axis_angle([0.; 3], 1.), Quat::IDENTITY);
    }

    #[test]
    fn trs_composes_in_translate_rotate_scale_order() {
        let m = Mat4::from_trs([1., 2., 3.], Quat::from_axis_x(std::f32::consts::FRAC_PI_2), [2., 2., 2.]);
        assert!(close(m.transform_point([0., 0., 1.]), [1., 0., 3.]));
        assert!(close(m.transform_dir([0., 1., 0.]), [0., 0., 2.]));
        assert_eq!(Mat4::IDENTITY.mul(&m), m);
    }

    #[test]
    fn perspective_maps_near_and_far_to_clip_depth_zero_and_one() {
        let projection = Mat4::perspective(std::f32::consts::FRAC_PI_2, 2., 0.5, 50.).unwrap();
        // 透视投影要带 w 的裁剪坐标：列主序矩阵乘以 (x, y, z, 1)。
        let clip = |point: [f32; 4]| -> [f32; 4] { std::array::from_fn(|row| {
            (0..4).map(|column| projection.0[column * 4 + row] * point[column]).sum::<f32>()
        }) };
        let near = clip([0., 0., -0.5, 1.]);
        let far = clip([0., 0., -50., 1.]);
        assert!((near[2] / near[3] - 0.).abs() < 1e-5);
        assert!((far[2] / far[3] - 1.).abs() < 1e-5);
        assert!(near[3] > 0. && far[3] > 0.);
        assert_eq!(Mat4::perspective(0., 2., 0.5, 50.), None);
        assert_eq!(Mat4::perspective(1., 2., 50., 0.5), None);
    }

    #[test]
    fn orthographic_keeps_size_independent_of_depth() {
        let projection = Mat4::orthographic(10., 5., 0.5, 50.).unwrap();
        // 正交投影没有透视除法：x、y 与深度都直接由矩阵得出。
        let (x, y) = (projection.0[0] * 2., projection.0[5] * 1.);
        assert!((x - 0.4).abs() < 1e-5 && (y - 0.4).abs() < 1e-5);
        let depth = |z: f32| (projection.0[10] * z + projection.0[14]) / (projection.0[11] * z + projection.0[15]);
        assert!(depth(-0.5).abs() < 1e-5);
        assert!((depth(-50.) - 1.).abs() < 1e-5);
        assert_eq!(projection.0[11], 0.);
        assert_eq!(Mat4::orthographic(10., 0., 0.5, 50.), None);
    }

    #[test]
    fn look_at_places_target_on_minus_z_axis() {
        let view = Mat4::look_at([0., 0., 5.], [0., 0., 0.], [0., 1., 0.]).unwrap();
        assert!(close(view.transform_point([0., 0., 0.]), [0., 0., -5.]));
        assert!(close(view.transform_point([1., 0., 0.]), [1., 0., -5.]));
        assert_eq!(Mat4::look_at([0., 1., 0.], [0., 0., 0.], [0., 1., 0.]), None);
        assert_eq!(Mat4::look_at([0., 0., 0.], [0., 0., 0.], [0., 1., 0.]), None);
    }

    #[test]
    fn inverse_roundtrips_general_and_degenerate_matrices() {
        let model = Mat4::from_trs([1.5, -2., 4.], Quat::from_axis_x(0.7), [2., 0.5, 3.]);
        let product = model.mul(&model.inverse().unwrap());
        for (a, b) in product.0.iter().zip(Mat4::IDENTITY.0) {
            assert!((a - b).abs() < 1e-4, "{product:?}");
        }
        let mut singular = Mat4::scaling([1., 0., 1.]);
        singular.0[12] = 3.;
        assert_eq!(singular.inverse(), None);
    }

    #[test]
    fn normal_matrix_is_inverse_transpose_of_rotation_scale() {
        let model = Mat4::from_trs([9., 9., 9.], Quat::from_axis_x(0.4), [1., 1., 4.]);
        let normal = model.normal_matrix().unwrap();
        // 非均匀缩放下，直接用模型矩阵变换法线会偏离垂直；法线矩阵保持与切面垂直。
        let tangent = model.transform_dir([1., 0., 0.]);
        let n = normal.transform_dir([0., 0., 1.]);
        assert!(dot(normalize(tangent).unwrap(), normalize(n).unwrap()).abs() < 1e-4);
        assert_eq!(normal.0[12], 0.);
        assert_eq!(Mat4::scaling([0., 1., 1.]).normal_matrix(), None);
    }

    #[test]
    fn project_and_unproject_are_inverse_through_screen_center() {
        let view = Mat4::look_at([0., 0., 5.], [0., 0., 0.], [0., 1., 0.]).unwrap();
        let projection = Mat4::perspective(std::f32::consts::FRAC_PI_2, 1., 0.1, 100.).unwrap();
        let view_projection = projection.mul(&view);
        assert_eq!(project(&view_projection, [0., 0., 0.]), Some([0., 0.]));
        let ndc = project(&view_projection, [2., 1., -2.]).unwrap();
        let ray = unproject(&view_projection.inverse().unwrap(), ndc).unwrap();
        // 反投影得到的射线经过原世界点。
        let t = dot(sub([2., 1., -2.], ray.origin), ray.dir);
        assert!(close(add(ray.origin, scale(ray.dir, t)), [2., 1., -2.]));
        assert_eq!(project(&view_projection, [0., 0., 10.]), None, "相机后方的点不投影");
    }

    #[test]
    fn unproject_returns_ray_through_screen_point() {
        let view = Mat4::look_at([0., 0., 5.], [0., 0., 0.], [0., 1., 0.]).unwrap();
        let projection = Mat4::perspective(std::f32::consts::FRAC_PI_2, 1., 0.1, 100.).unwrap();
        let inverse = projection.mul(&view).inverse().unwrap();
        let center = unproject(&inverse, [0., 0.]).unwrap();
        assert!(close(center.dir, [0., 0., -1.]));
        let corner = unproject(&inverse, [1., 1.]).unwrap();
        assert!(corner.dir[0] > 0.5 && corner.dir[1] > 0.5 && corner.dir[2] < -0.5);
        assert_eq!(unproject(&Mat4::scaling([0., 0., 0.]), [0., 0.]), None);
    }
}
