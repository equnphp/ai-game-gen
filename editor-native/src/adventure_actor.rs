//! 冒险战斗的俯视纸片角色。只消费已提交的运动和战斗相位，不在绘制时计时或判定命中。
use egui::{Color32 as C, Painter, Pos2, Shape, Stroke, Vec2, vec2};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    pub facing: Vec2,
    pub travel: Vec2,
    pub gait: f32,
    pub speed: f32,
    pub windup: f32,
    pub strike: f32,
    pub recovery: f32,
    pub hit: f32,
    pub down: f32,
    pub guarded: bool,
}

fn finite(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}
fn unit(v: Vec2, fallback: Vec2) -> Vec2 {
    let d = v.x.hypot(v.y);
    if finite(v) && d.is_finite() && d > 1e-5 {
        v / d
    } else {
        fallback
    }
}
fn fade(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.;
    }
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn turn(v: Vec2, a: f32) -> Vec2 {
    let (s, c) = a.sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}
fn blend(a: C, b: C, t: f32) -> C {
    let channel = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    C::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

struct Rig {
    front: Vec2,
    side: Vec2,
    feet: [Vec2; 2],
    chest: Vec2,
    blade: Vec2,
    hilt: Vec2,
    guard: f32,
    swipe: f32,
    down: f32,
    hit: f32,
}
impl Rig {
    fn of(p: Pose) -> Self {
        let face = unit(p.facing, vec2(0., 1.));
        let travel = unit(p.travel, Vec2::ZERO);
        let down = fade(p.down);
        let alive = 1. - down;
        let hit = alive * fade(p.hit);
        let step = if p.gait.is_finite() {
            p.gait.sin() * fade(p.speed) * alive
        } else {
            0.
        };
        let wind = fade(p.windup);
        let strike = fade(p.strike);
        let recover = fade(p.recovery);
        // 同帧收到多段过渡时采用最后发生的一段，预备与挥击、挥击与收招端点相接。
        let (angle, twist, push) = if recover > 0. {
            (
                -0.94 + 1.58 * recover,
                -0.40 * (1. - recover),
                0.11 * (1. - recover),
            )
        } else if strike > 0. {
            (
                1.95 - 2.89 * strike,
                0.32 - 0.72 * strike,
                -0.08 + 0.19 * strike,
            )
        } else {
            (0.64 + 1.31 * wind, 0.32 * wind, -0.08 * wind)
        };
        let front = turn(
            face,
            twist * alive + 1.37 * down - 0.21 * hit + 0.077 * step,
        );
        let side = vec2(-front.y, front.x);
        let chest = front * (push * alive - 0.145 * hit + 0.186 * down)
            + side * (0.039 * step + 0.074 * hit);
        let feet = [-1., 1.].map(|sign| {
            // 靴尖越过肩线后才能在小半径上看清步态，倒地时双腿伸向背侧。
            side * sign * (0.39 - 0.184 * down)
                + travel * (sign * step * 0.395)
                + front * (0.08 - 0.90 * down)
        });
        let guard = if p.guarded { alive } else { 0. };
        let blade = turn(face, angle * alive + 2.48 * down + 0.42 * hit);
        let extension = if recover > 0. { 1. - recover } else { strike };
        let hilt = side * (0.39 + 0.05 * hit)
            + blade * (0.34 + 0.04 * extension) * alive
            + front * (0.052 + push * alive + 0.05 * down);
        Self {
            front,
            side,
            feet,
            chest,
            blade,
            hilt,
            guard,
            swipe: if recover > 0. { 0. } else { strike * alive },
            down,
            hit,
        }
    }

    // 所有关键点按角色半径归一。画面上方的生命条、地图拾取及通行半径独立于表现。
    fn at(&self, x: f32, y: f32) -> Vec2 {
        self.chest + self.side * x + self.front * y
    }
}

fn visible(center: Pos2, r: f32) -> bool {
    center.x.is_finite()
        && center.y.is_finite()
        && r.is_finite()
        && r >= 0.5
        && (center.x.abs().max(center.y.abs()) + 2. * r).is_finite()
}

pub(super) fn draw(p: &Painter, center: Pos2, radius: f32, tint: C, hero: bool, pose: Pose) {
    if !visible(center, radius) {
        return;
    }
    let a = Rig::of(pose);
    let pt = |v: Vec2| center + v * radius;
    let line = |v: Vec2, w: Vec2, width: f32, color: C| {
        p.line_segment(
            [pt(v), pt(w)],
            Stroke::new((radius * width).max(0.72), color),
        );
    };
    let dot = |v: Vec2, size: f32, color: C| {
        p.circle_filled(pt(v), size * radius, color);
    };
    let poly = |points: &[Vec2], color: C| {
        p.add(Shape::convex_polygon(
            points.iter().copied().map(pt).collect(),
            color,
            Stroke::NONE,
        ));
    };
    let ink = C::from_rgb(14, 23, 36);
    let metal = C::from_rgb(74, 93, 118);
    let cloth = blend(blend(tint, C::WHITE, a.hit * 0.9), metal, a.down * 0.8);
    let trim = blend(cloth, C::WHITE, 0.56);
    let shade = blend(ink, cloth, 0.44);
    let gold = blend(C::from_rgb(255, 201, 102), metal, a.down);
    let silver = blend(C::from_rgb(229, 242, 248), metal, a.down);
    let at = |x: f32, y: f32| a.at(x, y);
    // 后脚先画，错开的靴尖沿真实运动方向迈步，后退、侧移不改变武器朝向。
    for (i, foot) in a.feet.iter().enumerate() {
        let hip = at(if i == 0 { -0.21 } else { 0.21 }, -0.07);
        line(hip, *foot, 0.32, ink);
        dot(*foot, 0.165, ink);
        line(*foot, *foot + a.front * 0.115, 0.16, metal);
    }
    let hem = 0.85 - 0.33 * a.down;
    let curl = (a.feet[0] - a.feet[1]).dot(a.front) * 0.115;
    poly(
        &[
            at(-0.43, -0.04),
            at(-0.53 + curl, -hem),
            at(0.53 + curl, -hem),
            at(0.43, -0.04),
        ],
        ink,
    );
    poly(
        &[
            at(-0.33, -0.10),
            at(-0.43 + curl, -hem + 0.09),
            at(0.43 + curl, -hem + 0.09),
            at(0.33, -0.10),
        ],
        shade,
    );
    line(
        at(-0.15, -0.36),
        at(-0.22 + curl, -hem + 0.13),
        0.105,
        cloth,
    );
    line(at(0.15, -0.36), at(0.22 + curl, -hem + 0.13), 0.105, cloth);
    line(at(-0.53, 0.), at(0.53, 0.), 0.66, ink);
    line(at(-0.53, 0.), at(0.53, 0.), 0.48, cloth);
    for sign in [-1., 1.] {
        line(at(sign * 0.6, -0.10), at(sign * 0.6, 0.10), 0.11, trim);
    }
    // 短剑和宽刃的外缘均在旧方向指示线的长度内。扫弧只随有效攻击相位显现。
    if a.swipe > 0. && a.swipe < 1. {
        let arc = (0..=6)
            .map(|i| pt(turn(a.blade, i as f32 * 0.135) * 1.065))
            .collect();
        let opacity = ((1. - a.swipe) * 173.) as u8;
        p.add(Shape::line(
            arc,
            Stroke::new((0.155 * radius).max(1.), C::from_white_alpha(opacity)),
        ));
    }
    let hand = a.hilt;
    line(at(0.5, 0.), hand, 0.246, ink);
    dot(hand, 0.165, ink);
    let edge = vec2(-a.blade.y, a.blade.x);
    let tip = hand + a.blade * (0.52 - 0.11 * a.down);
    line(hand, tip, if hero { 0.205 } else { 0.26 }, ink);
    line(hand, tip, if hero { 0.115 } else { 0.155 }, silver);
    if !hero {
        let cheek = tip - a.blade * 0.13;
        line(cheek - edge * 0.065, cheek + edge * 0.125, 0.185, silver);
    }
    let cross = hand + a.blade * 0.117;
    line(cross - edge * 0.136, cross + edge * 0.136, 0.098, gold);
    dot(hand, 0.085, shade);
    // 举盾时偏向正前，静止时挂在副手，倒地后脱离防御姿态。
    let shield = at(-0.615 + 0.27 * a.guard, 0.198 + 0.394 * a.guard);
    let half = a.side * (0.15 + 0.12 * a.guard) - a.front * 0.115;
    line(shield - half, shield + half, 0.345, ink);
    line(
        shield - half,
        shield + half,
        0.218,
        if a.guard > 0. { gold } else { metal },
    );
    dot(shield, 0.087, trim);
    // 眼缝位于前侧。头盔脊线和披肩提供方向参照，受击闪白只影响表现。
    let helmet = at(0., 0.078 + 0.215 * a.down);
    dot(helmet, 0.505, ink);
    dot(helmet, 0.406, cloth);
    dot(helmet - a.front * 0.046, 0.30, shade);
    line(
        helmet - a.front * 0.36,
        helmet + a.front * 0.057,
        0.118,
        if hero { gold } else { trim },
    );
    let visor = helmet + a.front * 0.211;
    line(visor - a.side * 0.264, visor + a.side * 0.264, 0.233, ink);
    if a.down < 0.5 {
        for s in [-1., 1.] {
            let eye = visor + a.side * 0.132 * s;
            line(
                eye,
                eye + a.side * 0.055 * s,
                0.096,
                if hero { silver } else { gold },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_fallback_and_degenerate_radii() {
        for n in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let r = Rig::of(Pose {
                facing: vec2(n, n),
                travel: vec2(n, 0.),
                gait: n,
                speed: n,
                windup: n,
                strike: n,
                recovery: n,
                hit: n,
                down: n,
                guarded: true,
            });
            assert_eq!(r.front, vec2(0., 1.));
            assert!(finite(r.chest) && finite(r.blade) && finite(r.hilt));
            assert!(r.feet.into_iter().all(finite));
            assert!(!visible(egui::pos2(n, 1.), 9.));
            assert!(!visible(egui::Pos2::ZERO, n));
        }
        for radius in [-1., 0., 0.49, f32::MAX] {
            assert!(!visible(egui::Pos2::ZERO, radius));
        }
        assert!(visible(egui::Pos2::ZERO, 8.));
    }

    #[test]
    fn attack_boundaries_match_and_guard_moves_up() {
        let start = Rig::of(Pose::default());
        let raised = Rig::of(Pose {
            windup: 1.,
            ..Default::default()
        });
        let first = Rig::of(Pose {
            strike: 0.001,
            ..Default::default()
        });
        let sweep = Rig::of(Pose {
            strike: 1.,
            ..Default::default()
        });
        let end = Rig::of(Pose {
            recovery: 0.001,
            ..Default::default()
        });
        let rest = Rig::of(Pose {
            recovery: 1.,
            ..Default::default()
        });
        assert!((raised.hilt - first.hilt).length() < 0.001);
        assert!((sweep.hilt - end.hilt).length() < 0.001);
        assert!((rest.hilt - start.hilt).length() < 0.001);
        assert!((sweep.blade - raised.blade).length() > 1.9);
        let guard = Rig::of(Pose {
            guarded: true,
            ..Default::default()
        });
        assert_eq!(guard.guard, 1.);
    }
    #[test]
    fn one_pose_cannot_move_deceased_feet_or_overrun_health_bar() {
        let base = Pose {
            facing: vec2(0., -1.),
            travel: vec2(1., 0.),
            speed: 1.,
            down: 1.,
            ..Default::default()
        };
        let dead = Rig::of(base);
        for k in 0..=32 {
            let f = k as f32 / 32.;
            let p = Pose {
                gait: f * std::f32::consts::TAU,
                strike: f,
                hit: 1.,
                guarded: true,
                ..base
            };
            let r = Rig::of(p);
            assert_eq!(r.guard, 0.);
            assert_eq!(r.feet, dead.feet);
            assert_eq!(r.hilt, dead.hilt);
            let live = Rig::of(Pose { down: 0., ..p });
            let tip = live.hilt + live.blade * 0.52;
            assert!(tip.length() < 1.40);
            assert!(finite(live.front) && finite(live.chest));
        }
    }
}
