//! 只缓存已飞过的短段，终点受最近接触裁剪。世界空间绘制沿用场景深度，暂停时不消退。
use super::math::{add, cross, normalize, scale, sub};
use crate::viewport::effects::{Batch, Quad, Style, V};
use std::collections::VecDeque;

const STEPS: u64 = 5;

struct Segment {
    a: V,
    b: V,
    tick: u64,
    heavy: bool,
    hostile: bool,
}

#[derive(Default)]
pub(super) struct Trails(VecDeque<Segment>);
impl Trails {
    pub fn record(&mut self, a: V, b: V, tick: u64, heavy: bool, hostile: bool) {
        while self
            .0
            .front()
            .is_some_and(|s| tick.saturating_sub(s.tick) >= STEPS)
        {
            self.0.pop_front();
        }
        if self.0.len() >= 16 * STEPS as usize {
            self.0.pop_front();
        }
        self.0.push_back(Segment {
            a,
            b,
            tick,
            heavy,
            hostile,
        });
    }

    pub fn draw(&self, batch: &mut Batch, eye: V, tick: u64) {
        for s in &self.0 {
            let Some(age) = tick.checked_sub(s.tick).filter(|a| *a < STEPS) else {
                continue;
            };
            let Some(to_eye) = normalize(sub(eye, s.b)) else {
                continue;
            };
            let d = sub(s.b, s.a);
            let Some(axis) =
                normalize(cross(d, to_eye)).or_else(|| normalize(cross([0., 1., 0.], to_eye)))
            else {
                continue;
            };
            let (color, width) = if s.hostile {
                ([1., 0.24, 0.055], 0.024)
            } else if s.heavy {
                ([1., 0.74, 0.18], 0.021)
            } else {
                ([0.28, 0.96, 1.], 0.014)
            };
            let intensity = 1. - age as f32 / STEPS as f32;
            batch.push(Quad {
                origin: scale(add(s.a, s.b), 0.5),
                u: scale(d, 0.5),
                v: scale(axis, width * intensity.sqrt()),
                clip: [-1., -1., 1., 1.],
                color,
                alpha: intensity,
                style: Style::Spark,
                seed: 0.,
            });
            if age == 0 {
                // 正面飞来的弹丸会投影成一点，用深度可遮挡的亮芯补出轮廓。
                batch.push(Quad {
                    origin: s.b,
                    u: scale(axis, width * 2.8),
                    v: scale(cross(to_eye, axis), width * 2.8),
                    clip: [-1., -1., 1., 1.],
                    color,
                    alpha: 0.95,
                    style: Style::Mist,
                    seed: 0.,
                });
            }
        }
    }
}
