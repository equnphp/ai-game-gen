//! 射击反馈只消费已命中的接触面。贴痕留在静态盒体，移动装甲仅在命中瞬间迸出火花。
use super::{
    decal,
    impacts::{Impact, Impacts, Surface},
    math::{add, cross, dot, normalize, scale, sub},
    pick, scene, sparks,
};
use crate::viewport::effects::{Batch, Quad, Style, V};

const FULL: [f32; 4] = [-1., -1., 1., 1.];

impl Impact {
    pub(super) fn record(
        scene: &scene::Scene,
        contact: pick::Contact,
        point: V,
        tick: u64,
        heavy: bool,
    ) -> Option<Self> {
        let o = scene.objects.get(contact.slot)?;
        let surface = match o.kind.as_str() {
            "range-floor" => Surface::Concrete,
            "range-wall" | "range-cover" => Surface::Steel,
            "range-target" | "sentinel" | "sentinel-light" => Surface::Armor,
            _ => return None,
        };
        Some(Self {
            slot: contact.slot,
            point,
            normal: contact.normal,
            surface,
            tick,
            heavy,
        })
    }

    fn mark(&self, scene: &scene::Scene, age: u32, batch: &mut Batch) {
        if self.surface == Surface::Armor {
            return;
        }
        let Some(o) = scene.objects.get(self.slot) else {
            return;
        };
        let scene::Shape::Solid { mesh } = &o.shape else {
            return;
        };
        let radius = if self.heavy { 0.132 } else { 0.084 };
        let Some((u, v, clip)) = decal::clipped_axes(
            &o.world,
            pick::local_bounds(mesh),
            self.point,
            self.normal,
            radius,
        ) else {
            return;
        };
        let steel = self.surface == Surface::Steel;
        batch.push(Quad {
            origin: add(self.point, scale(self.normal, 0.0006)),
            u,
            v,
            clip,
            color: if steel {
                [0.82, 0.86, 0.89]
            } else {
                [0.58, 0.52, 0.42]
            },
            alpha: ((240 - age) as f32 / 42.).min(1.),
            style: if steel { Style::Metal } else { Style::Concrete },
            seed: (self.tick % 47) as f32,
        });
    }

    fn spray(&self, eye: V, age: u32, batch: &mut Batch) {
        if age >= 16 {
            return;
        }
        let n = self.normal;
        let origin = add(self.point, scale(n, 0.003));
        let Some(to_eye) = normalize(sub(eye, origin)) else {
            return;
        };
        if dot(to_eye, n) <= 0. {
            return;
        }
        // 以法线构造接触面坐标系，镜头转向只改变拖尾宽度的朝向，不改变粒子轨迹。
        let pole = if n[1].abs() > 0.9 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        let Some(u) = normalize(cross(pole, n)) else {
            return;
        };
        let v = cross(n, u);
        let concrete = self.surface == Surface::Concrete;
        let lifetime = match self.surface {
            Surface::Concrete => 15,
            Surface::Steel => 9,
            Surface::Armor => 11,
        };
        if age >= lifetime {
            return;
        }
        let color = match self.surface {
            Surface::Concrete => [0.76, 0.69, 0.57],
            Surface::Steel => [1., 0.67, 0.18],
            Surface::Armor => [0.56, 0.94, 1.],
        };
        let flash_life = if concrete { 6 } else { 4 };
        if age < flash_life {
            let radius = (if self.heavy { 0.24 } else { 0.16 }) * (1. + age as f32 * 0.16);
            let axis = normalize(cross(pole, to_eye)).unwrap_or(u);
            batch.push(Quad {
                origin,
                u: scale(axis, radius),
                v: scale(cross(to_eye, axis), radius),
                clip: FULL,
                color,
                alpha: (1. - age as f32 / flash_life as f32) * if concrete { 0.45 } else { 1. },
                style: if concrete { Style::Mist } else { Style::Flash },
                seed: 0.,
            });
        }
        // 六段接触面环分别表现尘环、钢火花环和装甲的青白冲击环。
        let ring_life = match self.surface { Surface::Concrete => 10, Surface::Steel => 4, Surface::Armor => 7 };
        if age < ring_life {
            let base = if self.heavy { 0.16 } else { 0.11 };
            let radius = base * (1.0 + age as f32 * if concrete { 0.11 } else { 0.17 });
            for segment in 0..6 {
                let angle = (segment as f32 + 0.5) * std::f32::consts::TAU / 6.0;
                let radial = add(scale(u, angle.cos()), scale(v, angle.sin()));
                let tangent = add(scale(u, -angle.sin()), scale(v, angle.cos()));
                batch.push(Quad {
                    origin: add(origin, scale(radial, radius)),
                    u: scale(tangent, radius * 0.48),
                    v: scale(radial, if concrete { 0.032 } else { 0.014 }),
                    clip: FULL,
                    color,
                    alpha: (1.0 - age as f32 / ring_life as f32) * if concrete { 0.5 } else { 0.85 },
                    style: if concrete { Style::Mist } else { Style::Spark },
                    seed: segment as f32,
                });
            }
        }
        // 同一物体同一帧的不同命中也应具有稳定、不同的喷射方向。
        let seed = self.tick ^ (self.slot as u64).rotate_left(17)
            ^ u64::from(self.point[0].to_bits()).rotate_left(7)
            ^ u64::from(self.point[1].to_bits()).rotate_left(27)
            ^ u64::from(self.point[2].to_bits()).rotate_left(43);
        let world = |offset: V, steps: f32| {
            let d = add(
                add(scale(u, offset[0]), scale(v, offset[1])),
                scale(n, offset[2]),
            );
            let t = steps / 60.;
            add(origin, add(d, [0., -4.905 * t * t, 0.]))
        };
        // 六个环段加六颗粒子与贴痕、闪光之和不超过单个命中的批次预算。
        for index in 0..6 {
            let Some((head, tail, alpha)) = sparks::trail(seed, index, age, self.heavy) else {
                break;
            };
            let speed = match self.surface { Surface::Concrete => 0.65, Surface::Steel => 1.0, Surface::Armor => 0.8 };
            let a = world(scale(head, speed), age as f32 + 1.);
            let b = world(scale(tail, speed), age as f32 + 0.2);
            // 重力拉回碰撞平面后消失，不再投射到平面背后。
            if dot(sub(a, self.point), n) < 0. || dot(sub(b, self.point), n) < 0. {
                continue;
            }
            let dir = sub(a, b);
            let Some(side) = normalize(cross(dir, to_eye)) else {
                continue;
            };
            let width = if concrete {
                0.012
            } else if self.heavy {
                0.014
            } else {
                0.009
            };
            batch.push(Quad {
                origin: scale(add(a, b), 0.5),
                u: scale(dir, 0.5),
                v: scale(side, width),
                clip: FULL,
                color,
                alpha: alpha * if concrete { 0.8 } else { 1. },
                style: if concrete { Style::Chip } else { Style::Spark },
                seed: 0.,
            });
        }
    }
}

impl Impacts {
    pub(super) fn draw(&self, scene: &scene::Scene, eye: V, tick: u64, batch: &mut Batch) {
        batch.clear();
        for (hit, age) in self.active(tick) {
            if dot(sub(eye, hit.point), hit.normal) > 0. {
                hit.mark(scene, age, batch);
            }
        }
        for (hit, age) in self.active(tick) {
            hit.spray(eye, age, batch);
        }
    }
}

#[cfg(test)]
#[path = "feedback_tests.rs"]
mod tests;
