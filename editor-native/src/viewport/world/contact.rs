//! 探索世界的 XZ 平面接触。角色圆形脚印与实体的旋转盒做连续检测，树冠和阴影没有碰撞。
use super::{
    data::Spec,
    footprint,
    sim::{Cell, Point, point},
};

#[cfg(test)]
#[path = "contact_tests.rs"]
mod tests;

pub(super) const RADIUS: f32 = 0.30;
// 最大地图坐标下的单精度舍入约为 0.00003 米，略留余量避免接触面反复穿入。
const GAP: f32 = 0.0001;
// 局部坐标由单精度旋转得到。只修正朝内运动时不足 1 微米的起点舍入，
// 不扩大碰撞体，也不按本次位移长度放大容差。
const START_EPS: f32 = 1e-6;

#[derive(Clone, Copy, Debug)]
struct Hit {
    t: f32,
    normal: Point,
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn advance(a: Point, b: Point, k: f32) -> Point {
    [a[0] + b[0] * k, a[1] + b[1] * k]
}
fn local([x, z]: Point, s: f32, c: f32) -> Point {
    [c * x - s * z, s * x + c * z]
}

fn earlier(best: &mut Option<Hit>, hit: Hit) {
    // 同时命中时按调用方规定的轴、全局格顺序处理，保证重放一致。
    if (0.0..=1.).contains(&hit.t) && best.is_none_or(|old| hit.t < old.t) {
        *best = Some(hit);
    }
}

/// 把圆半径加到矩形的四面和四个圆角。只取从外向内的交点，允许沿边滑动和离开。
fn sweep(origin: Point, delta: Point, half: Point, radius: f32) -> Option<Hit> {
    let mut best = None;
    for i in 0..2 {
        if delta[i] == 0. {
            continue;
        }
        let side = -delta[i].signum();
        let gap = side * origin[i] - (half[i] + radius);
        let t = if (-START_EPS..0.).contains(&gap) {
            0.
        } else {
            gap / delta[i].abs()
        };
        let j = 1 - i;
        if (origin[j] + delta[j] * t).abs() <= half[j] {
            let mut normal = [0.; 2];
            normal[i] = side;
            earlier(&mut best, Hit { t, normal });
        }
    }
    // 二次方程使用双精度，避免较长线段贴近角点时相减丢失判别式。
    let [u, v] = delta.map(f64::from);
    let a = u * u + v * v;
    if a == 0. {
        return best;
    }
    for sx in [-1., 1.] {
        for sz in [-1., 1.] {
            let x = f64::from(origin[0]) - sx * f64::from(half[0]);
            let z = f64::from(origin[1]) - sz * f64::from(half[1]);
            let b = x * u + z * v;
            if b >= 0. {
                continue;
            }
            let r = f64::from(radius);
            let disc = a * r * r - (x * v - z * u).powi(2);
            if disc <= 0. {
                continue;
            }
            let t = (-b - disc.sqrt()) / a;
            let t = if t < 0. && x * x + z * z >= (r - f64::from(START_EPS)).powi(2) {
                0.
            } else {
                t
            };
            let nx = x + t * u;
            let nz = z + t * v;
            if nx * sx >= 0. && nz * sz >= 0. && (0.0..=1.).contains(&t) {
                earlier(
                    &mut best,
                    Hit {
                        t: t as f32,
                        normal: [(nx / r) as f32, (nz / r) as f32],
                    },
                );
            }
        }
    }
    best
}

// 半对角线最大 sqrt(0.48²+0.43²)，加角色半径仍小于一米。
// 候选只查运动包围框外扩一格，包含跨块邻居，与可见场景或分块缓存无关。
fn visit(
    w: &Spec,
    a: Point,
    b: Point,
    mut f: impl FnMut(Cell, footprint::Footprint) -> bool,
) -> bool {
    let span = |i: usize| {
        let low = (a[i].min(b[i]) - 1.).ceil() as i32;
        let high = (a[i].max(b[i]) + 1.).floor() as i32;
        low.max(-w.bound())..=high.min(w.bound())
    };
    for x in span(0) {
        for z in span(1) {
            if let Some(shape) = footprint::at(w, (x, z))
                && f((x, z), shape)
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn blocked(w: &Spec, at: Point) -> bool {
    let edge = w.radius as f32 - RADIUS;
    if at.iter().any(|v| !v.is_finite() || v.abs() > edge) {
        return true;
    }
    visit(w, at, at, |cell, shape| {
        let (s, c) = shape.yaw.sin_cos();
        let p = local(sub(at, point(cell)), s, c);
        let offset: Point = std::array::from_fn(|i| (p[i].abs() - shape.half[i]).max(0.));
        dot(offset, offset) < RADIUS * RADIUS
    })
}

fn first(w: &Spec, at: Point, delta: Point) -> Option<Hit> {
    let mut best = None;
    let edge = w.radius as f32 - RADIUS;
    for i in 0..2 {
        if delta[i] == 0. {
            continue;
        }
        let side = delta[i].signum();
        let mut normal = [0.; 2];
        normal[i] = -side;
        earlier(
            &mut best,
            Hit {
                t: (side * edge - at[i]) / delta[i],
                normal,
            },
        );
    }
    visit(w, at, advance(at, delta, 1.), |cell, shape| {
        let (s, c) = shape.yaw.sin_cos();
        let o = local(sub(at, point(cell)), s, c);
        if let Some(hit) = sweep(o, local(delta, s, c), shape.half, RADIUS) {
            earlier(
                &mut best,
                Hit {
                    t: hit.t,
                    normal: local(hit.normal, -s, c),
                },
            );
        }
        false
    });
    best
}

pub(super) fn clear(w: &Spec, from: Point, to: Point) -> bool {
    !blocked(w, to) && first(w, from, sub(to, from)).is_none()
}

/// 每次截去剩余位移中撞向法线的分量，再扫掠切向位移。预算用尽停在最后安全位置。
pub(super) fn slide(w: &Spec, mut at: Point, mut delta: Point) -> Point {
    for _ in 0..4 {
        let len = delta[0].hypot(delta[1]);
        if !len.is_finite() || len < 1e-7 {
            break;
        }
        let hit = first(w, at, delta);
        let next = advance(at, delta, hit.map_or(1., |h| (h.t - GAP / len).max(0.)));
        if blocked(w, next) {
            break;
        }
        at = next;
        let Some(h) = hit else { break };
        delta = advance(delta, h.normal, -dot(delta, h.normal).min(0.)).map(|v| v * (1. - h.t));
    }
    at
}
