//! 移动端的闭合衣摆。腰部环固定，下缘用定步长 Verlet 和位置约束求解。
//! 只负责次级运动，不能反向修改骨架、碰撞体或角色速度。
use super::math::{Mat4, Quat, add, dot, length, normalize, scale, sub};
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
    drop: [f32; COUNT],
    edge: [f32; COUNT],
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
        let mut drop = [0.; COUNT];
        let mut edge = [0.; COUNT];
        for i in 0..COUNT {
            let mut d = sub(rest[i], center);
            d[1] = 0.;
            outward[i] = normalize(d)?;
            drop[i] = length(sub(rest[i], anchor[i]));
            edge[i] = length(sub(rest[i], rest[(i + 1) % COUNT]));
            if !(0.001..=1.).contains(&drop[i]) || !(0.001..=1.).contains(&edge[i]) {
                return None;
            }
        }
        Some(Self {
            rest,
            anchor,
            outward,
            drop,
            edge,
            points: rest,
            previous: rest,
            last: None,
        })
    }
    pub(super) fn step(&mut self, tick: u64, frame: Mat4) -> Option<[Mat4; COUNT]> {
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
                let gravity = inv.transform_dir([0., -9.81 / (60. * 60.), 0.]);
                let prior = self.points;
                for i in 0..COUNT {
                    let p = delta.transform_point(prior[i]);
                    let v = delta.transform_dir(sub(prior[i], self.previous[i]));
                    self.previous[i] = p;
                    self.points[i] = add(p, add(scale(v, 0.84), gravity));
                }
                // 周向长度与悬挂长度分别限伸，双向交替投影减少环缝偏置。
                for iteration in 0..5 {
                    for k in 0..COUNT {
                        let i = if iteration % 2 == 0 { k } else { COUNT - 1 - k };
                        let j = (i + 1) % COUNT;
                        let d = sub(self.points[j], self.points[i]);
                        let len = length(d);
                        if len > 1e-6 {
                            let fix = scale(d, 0.38 * (len - self.edge[i]) / len);
                            self.points[i] = add(self.points[i], fix);
                            self.points[j] = sub(self.points[j], fix);
                        }
                    }
                    for i in 0..COUNT {
                        let a = self.anchor[i];
                        let mut p = self.points[i];
                        if let Some(dir) = normalize(sub(p, a)) {
                            p = add(a, scale(dir, self.drop[i]));
                        }
                        // 局部支撑平面近似胯部。约束允许 4 毫米向内余量，随后限制离身距离。
                        let mut d = scale(sub(p, self.rest[i]), 0.973);
                        let normal = self.outward[i];
                        d = add(d, scale(normal, (-0.004 - dot(normal, d)).max(0.)));
                        self.points[i] = add(self.rest[i], capped(d, MAX_DRIFT));
                    }
                }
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
