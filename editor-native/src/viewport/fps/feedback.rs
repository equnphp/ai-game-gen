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
        let color = match self.surface {
            Surface::Concrete => [0.88, 0.81, 0.69],
            Surface::Steel => [1., 0.61, 0.12],
            Surface::Armor => [1., 0.39, 0.08],
        };
        if age < 5 {
            let radius = (if self.heavy { 0.24 } else { 0.16 }) * (1. + age as f32 * 0.16);
            let axis = normalize(cross(pole, to_eye)).unwrap_or(u);
            batch.push(Quad {
                origin,
                u: scale(axis, radius),
                v: scale(cross(to_eye, axis), radius),
                clip: FULL,
                color,
                alpha: 1. - age as f32 / 5.,
                style: Style::Flash,
                seed: 0.,
            });
        }
        let seed = self.tick ^ (self.slot as u64).rotate_left(17);
        let world = |offset: V, steps: f32| {
            let d = add(
                add(scale(u, offset[0]), scale(v, offset[1])),
                scale(n, offset[2]),
            );
            let t = steps / 60.;
            add(origin, add(d, [0., -4.905 * t * t, 0.]))
        };
        for index in 0..12 {
            let Some((head, tail, alpha)) = sparks::trail(seed, index, age, self.heavy) else {
                break;
            };
            let a = world(head, age as f32 + 1.);
            let b = world(tail, age as f32 + 0.2);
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
                alpha,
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
