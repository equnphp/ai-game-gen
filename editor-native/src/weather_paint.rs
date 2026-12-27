//! 2D 天气只生成裁剪后的装饰绘制，不读取输入或修改模拟状态。
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

const CYCLE: u64 = 65_536;
const PAD: f32 = 48.;
const RAIN_LIMIT: usize = 48;
const SNOW_LIMIT: usize = 32;
const RIPPLE_LIMIT: usize = 12;

fn mix(mut n: u32) -> u32 {
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846c_a68b);
    n ^ (n >> 16)
}

fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        0.
    }
}

// 整数取模先于浮点转换：大 tick 和周期回绕不会损失逐帧精度。
fn phase(seed: u32, tick: u64, speed: u32) -> f32 {
    let n = (u64::from(seed & 0xffff) + (tick % CYCLE) * u64::from(speed)) % CYCLE;
    n as f32 / CYCLE as f32
}

fn position(rect: Rect, seed: u32, tick: u64, speed: u32, wind: f32, flutter: f32) -> Pos2 {
    let t = phase(mix(seed), tick, speed);
    let width = rect.width() + PAD * 2.;
    // 纵向缓冲随画面增大，确保最快雨滴回绕时两端都在裁剪区域外。
    let pad_y = (rect.height() * 0.04).max(PAD);
    let height = rect.height() + pad_y * 2.;
    let base = (mix(seed ^ 0x4152_981d) & 0xffff) as f32 / CYCLE as f32 * width;
    // 横向偏移随一次下落连续变化；循环时粒子已在裁剪区域外。
    let sway = (t * std::f32::consts::TAU + (seed & 255) as f32).sin() * flutter;
    let x = (base + wind * 58. * (t - 0.5) + sway).rem_euclid(width);
    Pos2::new(rect.left() - PAD + x, rect.top() - pad_y + height * t)
}

fn protected(rect: Rect, point: Pos2, margin: f32) -> bool {
    // 2D 探索视图把角色放在中心；底部两角留给常见触控控件。
    let radius = (rect.width().min(rect.height()) * 0.10).clamp(28., 65.) + margin;
    if point.distance_sq(rect.center()) < radius * radius {
        return true;
    }
    point.y > rect.bottom() - 90. - margin
        && (point.x < rect.left() + 100. + margin || point.x > rect.right() - 100. - margin)
}

fn clear_segment(rect: Rect, a: Pos2, b: Pos2, margin: f32) -> bool {
    if protected(rect, a, margin) || protected(rect, b, margin) {
        return false;
    }
    let delta = b - a;
    let length2 = delta.length_sq();
    let t = if length2 > 0. {
        ((rect.center() - a).dot(delta) / length2).clamp(0., 1.)
    } else {
        0.
    };
    !protected(rect, a + delta * t, margin)
}

/// 先画天气、后画 HUD；裁剪不会扩大调用方已有的绘制范围。
pub(crate) fn paint(p: &Painter, rect: Rect, w: crate::weather::Weather, tick: u64, seed: u32) {
    if ![
        rect.min.x,
        rect.min.y,
        rect.max.x,
        rect.max.y,
        rect.width(),
        rect.height(),
    ]
    .into_iter()
    .all(f32::is_finite)
        || rect.width() <= 0.
        || rect.height() <= 0.
        || !(rect.width() + PAD * 2.).is_finite()
        || !(rect.height() + (rect.height() * 0.04).max(PAD) * 2.).is_finite()
    {
        return;
    }
    let painter = p.with_clip_rect(rect);
    let rain = unit(w.rain);
    let snow = unit(w.snow);
    let fog = unit(w.fog);
    let cloud = unit(w.cloud);
    let flash = unit(w.flash);
    let wind = if w.wind.is_finite() {
        w.wind.clamp(-1., 1.)
    } else {
        0.
    };

    // 云和雾仅在画面边缘轻覆，避开角色中心；HUD 由调用方随后绘制。
    if cloud > 0. {
        let band = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.right(), rect.top() + rect.height() * 0.12),
        );
        painter.rect_filled(
            band,
            0,
            Color32::from_rgba_unmultiplied(40, 53, 67, (cloud * 32.) as u8),
        );
    }
    if fog > 0. {
        let depth = rect.height() * 0.08;
        for i in 0..3 {
            let top = rect.bottom() - depth * (i + 1) as f32;
            let band = Rect::from_min_max(
                Pos2::new(rect.left(), top),
                Pos2::new(rect.right(), top + depth),
            );
            painter.rect_filled(
                band,
                0,
                Color32::from_rgba_unmultiplied(205, 219, 224, (fog * (12 - i * 3) as f32) as u8),
            );
        }
    }
    if flash > 0. {
        let x = rect.left() + rect.width() * (0.22 + (mix(seed ^ 0xf1a5) % 30) as f32 / 100.);
        let top = rect.top() + rect.height() * 0.02;
        let height = (rect.height() * 0.22).min(90.);
        let points = vec![
            Pos2::new(x, top),
            Pos2::new(x - 7., top + height * 0.38),
            Pos2::new(x + 2., top + height * 0.45),
            Pos2::new(x - 5., top + height),
        ];
        painter.add(Shape::line(
            points,
            Stroke::new(
                1.3,
                Color32::from_rgba_unmultiplied(239, 247, 255, (flash * 100.) as u8),
            ),
        ));
    }

    let rain_count = (rain * RAIN_LIMIT as f32).ceil() as usize;
    for i in 0..rain_count.min(RAIN_LIMIT) {
        let key = mix(seed.wrapping_add((i as u32).wrapping_mul(0x9e37_79b9)));
        let point = position(rect, key, tick, 950 + key % 500, wind, 0.);
        let tail = point - Vec2::new(wind * 5., 10. + (key % 9) as f32);
        if clear_segment(rect, point, tail, 2.) {
            painter.line_segment(
                [point, tail],
                Stroke::new(
                    1.,
                    Color32::from_rgba_unmultiplied(195, 220, 239, (rain * 95.) as u8),
                ),
            );
        }
    }
    let snow_count = (snow * SNOW_LIMIT as f32).ceil() as usize;
    for i in 0..snow_count.min(SNOW_LIMIT) {
        let key = mix(seed ^ 0x51c4_62b7 ^ (i as u32).wrapping_mul(0x85eb_ca6b));
        let point = position(rect, key, tick, 120 + key % 120, wind, 3.);
        let radius = 1.2 + (key % 10) as f32 * 0.1;
        if !protected(rect, point, radius) {
            painter.circle_filled(
                point,
                radius,
                Color32::from_rgba_unmultiplied(244, 250, 255, (snow * 160.) as u8),
            );
        }
    }
    let ripple_count = (rain * RIPPLE_LIMIT as f32).ceil() as usize;
    for i in 0..ripple_count.min(RIPPLE_LIMIT) {
        let key = mix(seed ^ 0x773a_2961 ^ (i as u32).wrapping_mul(0xc2b2_ae35));
        let t = phase(key, tick, 1600);
        let x = rect.left() + rect.width() * ((mix(key) & 0xffff) as f32 / CYCLE as f32);
        let y = rect.top()
            + rect.height() * (0.64 + 0.32 * ((mix(key ^ 123) & 0xffff) as f32 / CYCLE as f32));
        let center = Pos2::new(x, y);
        let radius = 2. + 6. * t;
        if protected(rect, center, radius) {
            continue;
        }
        let alpha = (rain * 60. * (1. - t)) as u8;
        let points = (0..=12)
            .map(|j| {
                let angle = j as f32 * std::f32::consts::TAU / 12.;
                center + Vec2::new(angle.cos() * radius, angle.sin() * radius * 0.36)
            })
            .collect();
        painter.add(Shape::line(
            points,
            Stroke::new(0.8, Color32::from_rgba_unmultiplied(190, 222, 240, alpha)),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_phase_is_deterministic_across_large_ticks_and_wrap() {
        let speed = 137;
        for tick in [0, 1, 65_535, 65_536, u64::MAX] {
            assert_eq!(phase(123, tick, speed), phase(123, tick % CYCLE, speed));
        }
        let before = phase(123, CYCLE - 1, speed);
        let after = phase(123, CYCLE, speed);
        let advance = (after - before).rem_euclid(1.);
        assert!((advance - speed as f32 / CYCLE as f32).abs() < 1e-6);
    }

    #[test]
    fn safe_parameters_and_actor_exclusion_are_bounded() {
        assert_eq!(unit(f32::NAN), 0.);
        assert_eq!(unit(f32::INFINITY), 0.);
        assert_eq!(unit(-1.), 0.);
        assert_eq!(unit(2.), 1.);
        let rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(400., 300.));
        assert!(protected(rect, rect.center(), 2.));
        assert!(!clear_segment(
            rect,
            Pos2::new(150., 150.),
            Pos2::new(250., 150.),
            1.
        ));
        assert!(RAIN_LIMIT + SNOW_LIMIT + RIPPLE_LIMIT <= 100);
        let a = position(rect, 123, u64::MAX, 1000, -1., 3.);
        assert_eq!(a, position(rect, 123, u64::MAX % CYCLE, 1000, -1., 3.));
        assert!(a.x.is_finite() && a.y.is_finite());
    }
}
