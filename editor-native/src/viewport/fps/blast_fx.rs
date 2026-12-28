//! 固定时间步上的手榴弹表现。投掷、碰撞和伤害由战斗层决定，绘制不更改任何游戏状态。
use crate::viewport::{
    effects::{Batch, Quad, Style, V},
    math::{add, cross, length, normalize, scale, sub},
};
use std::f32::consts::TAU;

const UP: V = [0., 1., 0.];
const FULL: [f32; 4] = [-1., -1., 1., 1.];

// 在俯视、近距离或爆心与眼睛重合时仍保证正交，不让零向量产生 NaN。
struct Facing {
    toward: V,
    right: V,
    up: V,
}
impl Facing {
    fn new(eye: V, point: V) -> Self {
        let toward = normalize(sub(eye, point)).unwrap_or([0., 0., 1.]);
        let right = normalize(cross(UP, toward)).unwrap_or([1., 0., 0.]);
        Self {
            toward,
            right,
            up: cross(toward, right),
        }
    }
    fn point(&self, at: V, x: f32, y: f32) -> V {
        add(at, add(scale(self.right, x), scale(self.up, y)))
    }
    fn billboard(
        &self,
        origin: V,
        size: [f32; 2],
        style: Style,
        color: V,
        alpha: f32,
        seed: f32,
    ) -> Quad {
        Quad {
            origin,
            u: scale(self.right, size[0]),
            v: scale(self.up, size[1]),
            clip: FULL,
            color,
            alpha,
            style,
            seed,
        }
    }
}

fn ribbon(batch: &mut Batch, eye: V, a: V, b: V, width: f32, color: V, alpha: f32) {
    let segment = sub(b, a);
    if let Some(axis) = normalize(cross(segment, sub(eye, b))) {
        batch.push(Quad {
            origin: scale(add(a, b), 0.5),
            u: scale(segment, 0.5),
            v: scale(axis, width),
            clip: FULL,
            color,
            alpha,
            style: Style::Spark,
            seed: 0.,
        });
    }
}

/// 短尾迹只使用当前位置和瞬时速度；静止或正向接近时由外圈、弹体和引信表明方位。
pub(super) fn grenade(batch: &mut Batch, eye: V, at: V, velocity: V, remaining: u64) {
    if remaining == 0
        || !eye
            .iter()
            .chain(at.iter())
            .chain(velocity.iter())
            .all(|v| v.is_finite())
    {
        return;
    }
    let f = Facing::new(eye, at);
    let speed = length(velocity);
    let period = if remaining < 24 {
        7
    } else if remaining < 54 {
        12
    } else {
        20
    };
    let pulse = 0.5 + 0.5 * ((remaining % period) as f32 * TAU / period as f32).cos();
    let rim = [1., 0.13 + 0.34 * pulse, 0.047];
    if speed > 0.6 {
        let tail = sub(at, scale(velocity, (1.0 / speed).min(0.052)));
        ribbon(batch, eye, tail, at, 0.032, rim, 0.76);
        ribbon(batch, eye, tail, at, 0.010, [1., 0.88, 0.58], 0.9);
    }
    // 手榴弹只带警示亮边，不抢真正的枪口/爆炸点光，也不更改碰撞半径。
    let r = 0.083;
    let halo = r * (2.0 + 0.63 * pulse);
    batch.push(f.billboard(at, [halo, halo], Style::Mist, rim, 0.5 + 0.34 * pulse, 0.));
    batch.push(f.billboard(at, [r * 1.48, r * 1.62], Style::Metal, rim, 1., 0.));
    batch.push(f.billboard(
        at,
        [r * 1.14, r * 1.27],
        Style::Mist,
        [0.055, 0.068, 0.042],
        1.,
        0.,
    ));
    batch.push(f.billboard(
        at,
        [r * 0.94, r * 1.02],
        Style::Metal,
        [0.24, 0.29, 0.17],
        1.,
        0.,
    ));
    let angle = (remaining % 48) as f32 * TAU / 48.;
    let (sin, cos) = angle.sin_cos();
    let axis = if speed > 0.6 {
        add(scale(f.up, cos), scale(f.right, sin))
    } else {
        f.up
    };
    let pin = add(at, scale(axis, r * 0.82));
    batch.push(Quad {
        origin: pin,
        u: scale(cross(axis, f.toward), 0.031),
        v: scale(axis, 0.027),
        clip: FULL,
        color: [0.15, 0.15, 0.12],
        alpha: 1.,
        style: Style::Chip,
        seed: 0.,
    });
    batch.push(f.billboard(
        add(pin, scale(axis, 0.02)),
        [0.022, 0.021],
        Style::Mist,
        [1., 0.91, 0.59],
        0.69 + 0.31 * pulse,
        0.,
    ));
}

// 同一爆点在暂停、重绘和变帧率下复用相同的粒子索引，不随相机位置重新抽样。
fn scatter(mut n: u32) -> f32 {
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846c_a68b);
    n ^= n >> 16;
    (n >> 8) as f32 / 16777216.
}

/// 一次爆炸最多 50 个实例：1 个照明中心、8 簇尘浪、10 团烟、7 团火、2 层火芯和 22 颗碎屑/火星。
pub(super) fn explosion(batch: &mut Batch, eye: V, at: V, age: u64) {
    if age >= 90 || !eye.iter().chain(at.iter()).all(|v| v.is_finite()) {
        return;
    }
    let t = age as f32 / 60.;
    let seed = at[0].to_bits() ^ at[1].to_bits().rotate_left(13) ^ at[2].to_bits().rotate_left(23);
    let rnd = |i: u32| scatter(seed ^ i);
    let center = add(at, [0., 0.34 + 0.39 * (t * 3.).min(1.), 0.]);
    let f = Facing::new(eye, center);
    let heat = (1. - t * 2.4).max(0.);
    let swell = 1. - (-t * 12.).exp();

    // 先交付唯一的点光，避免大量碎片占满全帧批次。Flash 的负 seed 指定世界空间照明半径。
    if age < 17 {
        let fade = 1. - age as f32 / 17.;
        let radius = 1.28 + 1.18 * swell;
        batch.push(f.billboard(
            center,
            [radius, radius],
            Style::Flash,
            [1., 0.27 + 0.39 * fade, 0.045 + 0.21 * fade],
            fade * fade,
            -6.0,
        ));
    }

    // 环状低空膨胀带与上浮烟柱分开，烟雾从背光暖灰过渡到稀薄的冷灰。
    if age < 30 {
        let radius = 0.23 + 2.78 * (1. - (-t * 5.7).exp());
        for i in 0..8 {
            let (s, c) = (i as f32 * TAU / 8. + rnd(89)).sin_cos();
            let point = add(at, [s * radius, 0.10 + 0.36 * t, c * radius]);
            let width = radius * 0.55 + 0.14;
            batch.push(Facing::new(eye, point).billboard(
                point,
                [width, 0.22 + 0.65 * t],
                Style::Mist,
                [0.75, 0.61, 0.43],
                0.68 * (1. - t * 2.),
                0.,
            ));
        }
    }
    for i in 0..10 {
        let (s, c) = (i as f32 * 2.4 + rnd(i) * 0.92).sin_cos();
        let spread = (0.19 + 0.78 * rnd(80 + i)) * (swell + 0.46 * t);
        let rise = (0.52 + 1.27 * rnd(52 + i)) * t;
        let point = add(center, [s * spread + t * 0.37, rise, c * spread]);
        let radius = 0.28 + 0.46 * swell + t * (0.30 + 0.31 * rnd(64 + i));
        let shade = 0.15 + 0.24 * rnd(29 + i);
        let alpha = 0.68 * (t * 9.).min(1.) * (1. - t / 1.5).powi(2);
        batch.push(Facing::new(eye, point).billboard(
            point,
            [radius, radius * 1.17],
            Style::Mist,
            [shade + heat * 0.33, shade + heat * 0.11, shade],
            alpha,
            0.,
        ));
    }

    if heat > 0. {
        for i in 0..7 {
            let (s, c) = (i as f32 * 2.4 + rnd(100 + i)).sin_cos();
            let spread = (0.24 + 0.82 * rnd(110 + i)) * swell;
            let point = add(
                center,
                [s * spread, 0.92 * rnd(120 + i) * swell, c * spread],
            );
            let radius = (0.29 + swell * 0.82) * (0.66 + 0.46 * rnd(130 + i));
            let tint = [1., 0.17 + 0.40 * heat * rnd(140 + i), 0.04];
            batch.push(Facing::new(eye, point).billboard(
                point,
                [radius, 1.21 * radius],
                Style::Mist,
                tint,
                0.93 * heat,
                0.,
            ));
        }
        let extent = 0.78 + 1.13 * swell;
        batch.push(f.billboard(
            center,
            [extent, extent * 1.28],
            Style::Flame,
            [1., 0.54, 0.085],
            heat,
            4.8 * t,
        ));
        let inner = 0.64 + 0.52 * swell;
        batch.push(f.billboard(
            f.point(center, 0., -0.09),
            [inner, inner],
            Style::Mist,
            [1., 0.94, 0.67],
            heat * heat,
            0.,
        ));
    }
    if age >= 43 {
        return;
    }

    // 每个碎片由同一条带阻尼和重力的曲线取相邻两个位置，火花尾迹随顶点速度缩短。
    for i in 0..22 {
        let spark = i < 14;
        let span = if spark {
            0.24 + 0.24 * rnd(150 + i)
        } else {
            0.44 + 0.27 * rnd(150 + i)
        };
        if t >= span {
            continue;
        }
        let (s, c) = (i as f32 * 2.4 + rnd(173 + i)).sin_cos();
        let speed = if spark {
            6. + 8. * rnd(200 + i)
        } else {
            2. + 5. * rnd(200 + i)
        };
        let lift = 1.55 + 6.5 * rnd(230 + i);
        let point = |time: f32| {
            let travel = (1. - (-3.7 * time).exp()) / 3.7;
            add(
                at,
                [
                    speed * s * travel,
                    0.08 + lift * travel - 4.905 * time * time,
                    speed * c * travel,
                ],
            )
        };
        let head = point(t + 0.013);
        if head[1] < 0. {
            continue;
        }
        let fade = 1. - t / span;
        if spark {
            ribbon(
                batch,
                eye,
                point((t - 0.038).max(0.)),
                head,
                0.017 + 0.022 * fade,
                [1., 0.22 + 0.46 * fade, 0.075],
                fade,
            );
        } else {
            let (sin, cos) = (rnd(260 + i) * TAU + t * 14.).sin_cos();
            let u = add(scale(f.up, sin), scale(f.right, cos));
            let width = 0.027 + 0.042 * rnd(290 + i);
            batch.push(Quad {
                origin: head,
                u: scale(u, width),
                v: scale(cross(f.toward, u), 0.53 * width),
                clip: FULL,
                color: [0.20, 0.16, 0.135],
                alpha: fade.sqrt(),
                style: Style::Chip,
                seed: 0.,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::effects::STRIDE;
    const EYE: V = [1., 1.6, 3.];
    const AT: V = [0., 0.08, 0.];

    fn flashes(batch: &Batch) -> usize {
        batch
            .bytes()
            .chunks_exact(STRIDE)
            .filter(|row| {
                f32::from_le_bytes(row[12..16].try_into().unwrap()) == Style::Flash as u8 as f32
            })
            .count()
    }
    #[test]
    fn explosion_is_bounded_deterministic_and_extinguishes() {
        for age in 0..90 {
            let mut a = Batch::default();
            let mut b = Batch::default();
            explosion(&mut a, EYE, AT, age);
            explosion(&mut b, EYE, AT, age);
            assert_eq!(a.bytes(), b.bytes());
            assert!((1..=50).contains(&(a.bytes().len() / STRIDE)));
            assert_eq!(flashes(&a), usize::from(age < 17));
        }
        let mut end = Batch::default();
        explosion(&mut end, EYE, AT, 90);
        grenade(&mut end, EYE, AT, [0.; 3], 0);
        explosion(&mut end, EYE, [f32::NAN; 3], 2);
        assert!(end.bytes().is_empty());
    }
    #[test]
    fn moving_tail_and_static_shell_do_not_consume_point_lights() {
        let mut moving = Batch::default();
        let mut landed = Batch::default();
        grenade(&mut moving, EYE, AT, [6., -1., 0.], 11);
        grenade(&mut landed, [0., 3., 0.], AT, [0.; 3], 7);
        assert_eq!(moving.bytes().len(), 8 * STRIDE);
        assert_eq!(landed.bytes().len(), 6 * STRIDE);
        assert_eq!(flashes(&moving) + flashes(&landed), 0);
    }
}
