//! 缩略视口是可离屏重放的三角形光栅器。只使用实际生成的网格，动画与粒子共享播放时钟。
//! 光照在场景线性空间求值，最后统一色调映射。粒子与发光遮罩遵循同一深度缓冲。
use super::{motion::Pose, *};

struct Camera {
    basis: [V; 3],
    center: V,
    scale: f32,
    side: usize,
}
impl Camera {
    fn project(&self, p: V) -> V {
        let v = sub(p, self.center);
        let h = self.side as f32 * 0.5;
        [
            h + dot(v, self.basis[0]) * self.scale,
            h - dot(v, self.basis[1]) * self.scale,
            dot(v, self.basis[2]),
        ]
    }
    fn point(&self, x: f32, y: f32, z: f32) -> V {
        let h = self.side as f32 * 0.5;
        let [a, b, c] = self.basis;
        add(
            self.center,
            add(
                add(mul(a, (x - h) / self.scale), mul(b, (h - y) / self.scale)),
                mul(c, z),
            ),
        )
    }
}
struct Frame {
    cam: Camera,
    depth: Vec<f32>,
    colors: Vec<V>,
    glow: Vec<V>,
    lights: Vec<(usize, V, V, f32)>,
}
fn product(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] * b[i])
}
fn mix(a: V, b: V, f: f32) -> V {
    add(mul(a, 1. - f), mul(b, f))
}
fn rgb(c: V) -> [u8; 3] {
    c.map(|v| {
        let x = v.max(0.);
        let v = (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0., 1.);
        (255. * v.powf(1. / 2.2) + 0.5) as u8
    })
}

impl Frame {
    fn shade(&self, p: V, n: V, m: &Material, index: usize) -> V {
        let eye = self.cam.basis[2];
        let nv = dot(n, eye).max(0.01);
        let reflection = sub(mul(n, 2. * nv), eye);
        let sky = (reflection[1] * 0.5 + 0.5).clamp(0., 1.);
        // 棚顶柔光与两侧条形灯形成金属高光，粗糙度越高反射越宽。
        let strip = |dir: V| dot(reflection, dir).max(0.).powf(8. / m.roughness);
        let studio = add(
            mix([0.032, 0.041, 0.069], [0.43, 0.54, 0.74], sky * sky),
            add(
                mul([1., 0.84, 0.67], 3.8 * strip([-0.82, 0.57, 0.04])),
                mul([0.48, 0.76, 1.], 3.4 * strip([0.74, 0.62, -0.26])),
            ),
        );
        let spec = mix([0.04; 3], m.color, m.metallic);
        let fresnel = mix(spec, [1.; 3], (1. - nv).powi(5));
        let diffuse = mul(m.color, 1. - m.metallic);
        let mut c = add(
            mul(diffuse, 0.15 + 0.11 * n[1]),
            mul(product(studio, fresnel), 1. - 0.45 * m.roughness),
        );
        let mut light = |l: V, radiance: V| {
            let nl = dot(n, l);
            if nl <= 0. {
                return;
            }
            let h = unit(add(eye, l));
            let nh = dot(n, h).clamp(0., 1.);
            let a2 = m.roughness.powi(4);
            let d = a2 / (std::f32::consts::PI * (nh * nh * (a2 - 1.) + 1.).powi(2));
            let k = (m.roughness + 1.).powi(2) / 8.;
            let vis = |x: f32| x / (x * (1. - k) + k);
            let f = mix(spec, [1.; 3], (1. - dot(eye, h).clamp(0., 1.)).powi(5));
            c = add(
                c,
                product(
                    radiance,
                    add(
                        mul(diffuse, nl / std::f32::consts::PI),
                        mul(f, d * vis(nv) * vis(nl) / (4. * nv)),
                    ),
                ),
            );
        };
        light([-0.48, 0.80, 0.36], [3.9, 3.55, 3.0]);
        light([0.64, 0.48, -0.6], [0.78, 1.42, 2.4]);
        for &(emitter, origin, color, energy) in &self.lights {
            if emitter == index {
                continue;
            }
            let v = sub(origin, p);
            light(unit(v), mul(color, energy / (dot(v, v) + energy * 0.035)));
        }
        // 发光不覆盖表面朝向与高光；自发光部件的点光只照亮周边。
        add(c, mul(m.emission, 0.52 + 0.46 * nv))
    }
    fn triangle(&mut self, [a, b, c]: [V; 3], normals: [V; 3], material: &Material, index: usize) {
        let ab = sub(b, a);
        let ac = sub(c, a);
        let area = ab[0] * ac[1] - ab[1] * ac[0];
        if area >= -1e-7 {
            return;
        }
        let span = |i: usize| {
            a[i].min(b[i]).min(c[i]).max(0.) as usize
                ..(a[i].max(b[i]).max(c[i]).ceil() as usize).min(self.cam.side)
        };
        let (rows, cols) = (span(1), span(0));
        for y in rows {
            for x in cols.clone() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let u = ((px - a[0]) * ac[1] - (py - a[1]) * ac[0]) / area;
                let v = ((py - a[1]) * ab[0] - (px - a[0]) * ab[1]) / area;
                if u < -1e-5 || v < -1e-5 || u + v > 1.00001 {
                    continue;
                }
                let z = a[2] + u * ab[2] + v * ac[2];
                let k = y * self.cam.side + x;
                if self.depth[k] >= z {
                    continue;
                }
                let n = unit(add(
                    mul(normals[0], 1. - u - v),
                    add(mul(normals[1], u), mul(normals[2], v)),
                ));
                let p = self.cam.point(px, py, z);
                self.depth[k] = z;
                self.colors[k] = self.shade(p, n, material, index);
                self.glow[k] = material.emission;
            }
        }
    }
    fn particle(&mut self, p: V, r: f32, c: V, amount: f32, mist: bool) {
        let [cx, cy, z] = self.cam.project(p);
        let half = (r * self.cam.scale).max(0.95);
        let span =
            |x: f32| (x - half).max(0.) as usize..((x + half).ceil() as usize).min(self.cam.side);
        for y in span(cy) {
            for x in span(cx) {
                let d =
                    ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)) / (half * half);
                let k = y * self.cam.side + x;
                if d >= 1. || self.depth[k] > z {
                    continue;
                }
                let weight = (1. - d).powi(2) * amount;
                if mist {
                    self.colors[k] = mix(self.colors[k], c, (weight * 0.35).min(1.))
                } else {
                    self.colors[k] = add(self.colors[k], mul(c, weight * 6.));
                    self.glow[k] = add(self.glow[k], mul(c, weight * 2.));
                }
            }
        }
    }
    // 两次分离盒式滤波近似柔和光晕，开销与半径无关。光源已在光栅阶段做遮挡。
    fn finish(mut self) -> Vec<u8> {
        let n = self.cam.side;
        let mut buf = vec![[0.; 3]; n * n];
        for r in [(n / 54).max(1), (n / 31).max(2)] {
            for transpose in [false, true] {
                for j in 0..n {
                    let idx = |i: usize| if transpose { i * n + j } else { j * n + i };
                    let mut sum = [0.; 3];
                    for i in 0..r {
                        sum = add(sum, self.glow[idx(i)])
                    }
                    for i in 0..n {
                        if i + r < n {
                            sum = add(sum, self.glow[idx(i + r)])
                        }
                        if i > r {
                            sum = sub(sum, self.glow[idx(i - r - 1)])
                        }
                        buf[idx(i)] = mul(sum, 1. / (2 * r + 1) as f32)
                    }
                }
                std::mem::swap(&mut self.glow, &mut buf);
            }
        }
        let mut pixels = Vec::with_capacity(n * n * 3);
        for (c, g) in self.colors.into_iter().zip(self.glow) {
            pixels.extend_from_slice(&rgb(add(c, mul(g, 0.72))))
        }
        pixels
    }
}

impl Model {
    /// 正交相机围绕固定包围球旋转。帧率改变只改变取样时刻，不改变运动速度。
    pub fn preview(&self, side: usize, seconds: f32, yaw: f32) -> Result<Vec<u8>, Error> {
        if !(48..=1024).contains(&side) || !seconds.is_finite() || !yaw.is_finite() {
            return Err("MODEL_VIEW");
        }
        let time = seconds.rem_euclid(2.);
        let poses: Vec<_> = (0..self.parts.len())
            .map(|i| Pose::new(self, i, time))
            .collect();
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in self.parts.iter().flat_map(|part| &part.mesh.positions) {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let center = mul(add(lo, hi), 0.5);
        let mut radius = 0_f32;
        for (i, part) in self.parts.iter().enumerate() {
            let track = self.tracks.iter().find(|t| t.part == i);
            let origin = track.map_or(center, |t| t.center);
            let extra = track.map_or(0., |t| {
                t.translations
                    .iter()
                    .chain([&origin])
                    .map(|&p| {
                        let v = sub(p, center);
                        dot(v, v).sqrt()
                    })
                    .fold(0., f32::max)
            });
            for &p in &part.mesh.positions {
                let v = sub(p, origin);
                radius = radius.max(extra + dot(v, v).sqrt())
            }
        }
        let (s, c) = yaw.sin_cos();
        let right = [c, 0., -s];
        let eye = unit([s, 0.36, c]);
        let up = cross(eye, right);
        let cam = Camera {
            basis: [right, up, eye],
            center,
            scale: side as f32 * 0.415 / radius,
            side,
        };
        let mut frame = Frame {
            cam,
            depth: vec![f32::NEG_INFINITY; side * side],
            colors: Vec::with_capacity(side * side),
            glow: vec![[0.; 3]; side * side],
            lights: vec![],
        };
        let anchor = |i: usize| {
            let part = &self.recipe.parts[i];
            let axis = rotate([0., part.size()[1] * 0.5, 0.], part.angles());
            poses[i].point(add(part.center(), axis))
        };
        for &Event(kind, i, k) in &self.recipe.fx {
            if kind == Kind::Light {
                let light = self.parts[i].material.color;
                let origin = anchor(i);
                let size = self.recipe.parts[i].size().into_iter().fold(0., f32::max);
                frame
                    .lights
                    .push((i, origin, light, (k as f32) * size * size * 0.84));
            }
        }
        let floor = frame.cam.project([center[0], lo[1], center[2]])[1] / side as f32;
        for y in 0..side {
            let ty = y as f32 / side as f32;
            for x in 0..side {
                let dx = x as f32 / side as f32 - 0.5;
                let glow = (1. - (dx * dx + (ty - 0.42).powi(2)) * 2.).max(0.);
                let contact = (-dx * dx * 22. - (ty - floor).powi(2) * 510.).exp();
                frame.colors.push(mul(
                    mix([0.004, 0.007, 0.016], [0.045, 0.079, 0.13], glow * glow),
                    1. - contact * 0.87,
                ));
            }
        }
        for (index, (part, pose)) in self.parts.iter().zip(&poses).enumerate() {
            let pts: Vec<V> = part
                .mesh
                .positions
                .iter()
                .map(|&v| frame.cam.project(pose.point(v)))
                .collect();
            let ns: Vec<V> = part.mesh.normals.iter().map(|&n| pose.vector(n)).collect();
            for tri in part.mesh.indices.chunks_exact(3) {
                let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                frame.triangle(
                    ids.map(|i| pts[i]),
                    ids.map(|i| ns[i]),
                    &part.material,
                    index,
                );
            }
        }
        for &Event(kind, i, k) in &self.recipe.fx {
            if !matches!(kind, Kind::Sparks | Kind::Mist) {
                continue;
            }
            let form = &self.recipe.parts[i];
            let size = form.size().into_iter().fold(0., f32::max);
            let mist = kind == Kind::Mist;
            for f in particles::sample(mist, k, time, i as u32, size) {
                let p = add(
                    anchor(i),
                    poses[i].vector(rotate(f.position, form.angles())),
                );
                frame.particle(p, f.radius, self.parts[i].material.color, f.energy, mist)
            }
        }
        Ok(frame.finish())
    }
}
