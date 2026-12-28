//! 移动端的闭合衣摆。腰部环固定，下缘用定步长 Verlet 和位置约束求解。
//! 只负责次级运动，不能反向修改骨架、碰撞体或角色速度。
use super::math::{Mat4, Quat, add, dot, length, normalize, scale, sub};
#[path = "cloth_solver.rs"]
pub(crate) mod cloth_solver;
use cloth_solver::{Capsule, Cloth};
use std::sync::Arc;
type V = [f32; 3];
pub(super) const COUNT: usize = 16;
type Ring = [V; COUNT];
const MAX_DRIFT: f32 = 0.036;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hem {
    // 所有坐标相对腰带。只将惯性从上一帧参考系搬入本帧，避免大地图坐标吞掉速度。
    anchor: Ring,
    rest: Ring,
    outward: Ring,
    sheet: Arc<Cloth>,
    pelvis: Capsule,
    points: Ring,
    previous: Ring,
    last: Option<(u64, Mat4)>,
}

fn capped(d: V, limit: f32) -> V {
    let n = length(d);
    if n > limit { scale(d, limit / n) } else { d }
}

impl Hem {
    pub(super) fn bind(rest: Ring, anchor: Ring) -> Option<Self> {
        let center = scale(rest.iter().copied().fold([0.; 3], add), 1. / COUNT as f32);
        let mut outward = [[0.; 3]; COUNT];

        for i in 0..COUNT {
            let mut d = sub(rest[i], center);
            d[1] = 0.;
            outward[i] = normalize(d)?;
            if !(0.001..=1.).contains(&length(sub(rest[i], anchor[i])))
                || !(0.001..=1.).contains(&length(sub(rest[i], rest[(i + 1) % COUNT])))
            {
                return None;
            }
        }
        // 复用渲染器的下摆环及其相邻固定环，缝合最后一个扇区。
        let faces: [[usize; 3]; 2 * COUNT] = std::array::from_fn(|k| {
            let i = k / 2;
            let j = (i + 1) % COUNT;
            if k % 2 == 0 {
                [i, i + COUNT, j + COUNT]
            } else {
                [i, j + COUNT, j]
            }
        });
        let mut vertices = [[0.; 3]; 2 * COUNT];
        vertices[..COUNT].copy_from_slice(&rest);
        vertices[COUNT..].copy_from_slice(&anchor);
        let pins: [bool; COUNT * 2] = std::array::from_fn(|i| i >= COUNT);
        const GAP: f32 = 0.003;
        let sheet = Arc::new(Cloth::bind(&vertices, &faces, &pins, GAP)?);
        // 以胯部近似胶囊体阻挡向内折叠，局部切平面再限制服装紧贴范围。
        let radius = rest
            .iter()
            .map(|&p| length(sub(p, center)))
            .fold(f32::INFINITY, f32::min)
            - GAP
            - 0.004;
        if !(0.0001..=16.).contains(&radius) {
            return None;
        }
        let pelvis = Capsule {
            a: add(center, [0., -0.04, 0.]),
            b: add(center, [0., 0.09, 0.]),
            radius,
        };
        Some(Self {
            rest,
            anchor,
            outward,
            sheet,
            pelvis,
            points: rest,
            previous: rest,
            last: None,
        })
    }
    pub(super) fn step(&mut self, tick: u64, frame: Mat4) -> Option<[Mat4; COUNT]> {
        if !frame.is_finite()
            || frame.0[3] != 0.
            || frame.0[7] != 0.
            || frame.0[11] != 0.
            || (frame.0[15] - 1.).abs() > 1e-5
        {
            return None;
        }
        let inv = frame.inverse()?;
        let change = self.last.and_then(|(old_tick, old)| {
            if tick == old_tick && frame == old {
                return Some(None);
            }
            let delta = inv * old;
            (tick.checked_sub(old_tick) == Some(1)
                && delta.is_finite()
                && length(delta.transform_point([0.; 3])) < 0.5)
                .then_some(Some(delta))
        });
        match change {
            None => {
                // 出生、传送、跳帧及回放回退均清空惯性，不能从旧位置拖出一条长尾。
                self.points = self.rest;
                self.previous = self.rest;
            }
            Some(Some(delta)) => {
                const N: usize = 2 * COUNT;
                let mut positions = [[0.; 3]; N];
                let mut previous = [[0.; 3]; N];
                positions[..COUNT].copy_from_slice(&self.points);
                positions[COUNT..].copy_from_slice(&self.anchor);
                previous[..COUNT].copy_from_slice(&self.previous);
                previous[COUNT..].copy_from_slice(&self.anchor);
                self.sheet.step(
                    &mut positions,
                    &mut previous,
                    delta,
                    inv.transform_dir([0., -9.81, 0.]),
                    &[self.pelvis],
                    &mut [[0.; 3]; N],
                    &mut [[0.; 3]; N],
                    &mut [0; N],
                )?;
                for i in 0..COUNT {
                    let mut d = scale(sub(positions[i], self.rest[i]), 0.973);
                    let normal = self.outward[i];
                    d = add(d, scale(normal, (-0.004 - dot(normal, d)).max(0.)));
                    self.points[i] = add(self.rest[i], capped(d, MAX_DRIFT));
                }
                self.previous.copy_from_slice(&previous[..COUNT]);
            }
            Some(None) => {} // 同一逻辑帧的投影、拾取或重绘不能多积分一次。
        }
        self.last = Some((tick, frame));
        Some(std::array::from_fn(|i| {
            let q = Quat::between(
                sub(self.rest[i], self.anchor[i]),
                sub(self.points[i], self.anchor[i]),
            );
            Mat4::from_trs(self.points[i], q, [1.; 3]) * Mat4::translation(scale(self.rest[i], -1.))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ring(y: f32) -> Ring {
        std::array::from_fn(|i| {
            let (s, c) = (std::f32::consts::TAU * i as f32 / COUNT as f32).sin_cos();
            [s * 0.15, y, c * 0.13]
        })
    }
    #[test]
    fn inertia_contact_repaint_and_teleport() {
        let mut hem = Hem::bind(ring(0.), ring(0.09)).unwrap();
        let rest = hem.step(0, Mat4::IDENTITY).unwrap();
        let frame = Mat4::translation([0.025, 0., 0.]);
        let tick = hem.step(1, frame).unwrap();
        assert!(
            hem.points
                .iter()
                .zip(hem.rest)
                .any(|(&p, q)| p[0] < q[0] - 0.005)
        );
        assert_eq!(tick, hem.step(1, frame).unwrap());
        for step in 2..=240 {
            let k = step as f32;
            let body = Mat4::from_trs(
                [0.12 * (k * 0.32).sin(), 0., k * 0.025],
                Quat::from_axis_angle([0., 1., 0.], k * 0.13),
                [1.; 3],
            );
            let transforms = hem.step(step, body).unwrap();
            for i in 0..COUNT {
                let d = sub(hem.points[i], hem.rest[i]);
                assert!(length(d) <= MAX_DRIFT + 1e-6);
                assert!(dot(d, hem.outward[i]) >= -0.00401);
                assert!(
                    length(sub(
                        hem.points[i],
                        transforms[i].transform_point(hem.rest[i])
                    )) < 1e-5
                );
            }
        }
        assert_eq!(
            hem.step(241, Mat4::translation([999., 0., 0.])).unwrap(),
            rest
        );
        assert_eq!(hem.step(0, Mat4::IDENTITY).unwrap(), rest);
        let before = hem.clone();
        assert!(hem.step(1, Mat4::scaling([0.; 3])).is_none());
        assert_eq!(before, hem);
        assert!(Hem::bind(ring(0.), ring(0.)).is_none());
    }
}
