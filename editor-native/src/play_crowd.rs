//! 普通居民仅消费已提交的在场名单，绘制顺序在拾取物、向导、守卫和玩家之前。
use super::*;

const HEIGHT: f32 = 495.;
const STEP: i64 = 180;

// 两脚相差半周期。支撑脚沿世界 X 反向等距补偿，摆动脚按摆线抬起再着地。
// 取模在转为浮点前完成，折返、暂停和读档都不需要保留独立的动画时钟。
fn stride(distance: i64) -> (f32, f32) {
    let d = distance.rem_euclid(2 * STEP);
    let half = STEP as f32 * 0.5;
    if d < STEP {
        return (half - d as f32, 0.);
    }
    let t = (d - STEP) as f32 / STEP as f32;
    let (sin, cos) = (t * std::f32::consts::TAU).sin_cos();
    (
        (t - sin / std::f32::consts::PI) * STEP as f32 - half,
        29. * (1. - cos),
    )
}

impl Cam {
    pub(super) fn bystanders(&self, s: &Session) {
        let Frame::Platform(state) = s.active().1 else {
            return;
        };
        let mut people = s.bystanders();
        if people.is_empty() {
            return;
        }
        // 同一出生台上最多六人。由远至近绘制，等深时按身份排序，不按临时名单顺序换装。
        people.sort_unstable_by_key(|p| {
            let [x, _, z] = p.foot;
            let depth = if self.view == View::Isometric {
                i64::from(x) + i64::from(z)
            } else {
                i64::from(z)
            };
            (depth, p.home, p.slot)
        });
        let clip = self.p.clip_rect();
        let player = self.point(state.foot.map(f64::from));
        let guide = s
            .local_guide()
            .map(|(_, p, _)| self.point(p.map(f64::from)));
        for person in people {
            if person.opacity == 0 {
                continue;
            }
            let [x, y, z] = person.foot.map(f64::from);
            let feet = self.point([x, y, z]);
            // 与 runner、sentries 共用脚底锚点和直立轮廓，鞋底则沿真实投影后的地面轴迈步。
            let axis = self.point([x + f64::from(HEIGHT), y, z]) - feet;
            let size = axis.length().min(42.);
            let bounds = Rect::from_min_max(
                feet - vec2(0.45, 1.1) * size,
                feet + vec2(0.45, 0.28) * size,
            );
            if size < 5. || !clip.intersects(bounds) {
                continue;
            }
            // 小轮廓省去肘、膝、领口等细节。接近对话对象和玩家时淡化，不改变脚点或命中。
            let detailed = size >= 17.;
            let separation = guide.map_or(feet.distance(player), |g| {
                feet.distance(player).min(feet.distance(g))
            });
            let clearance = (separation / (size * 0.67).max(9.)).min(1.);
            let alpha = f32::from(person.opacity) / 255. * (0.24 + 0.68 * clearance);
            let tint = |color: Color32| color.gamma_multiply(alpha);
            let dir = f32::from(person.facing);
            let at = |dx: f32, dy: f32| feet + vec2(dx * dir, -dy) * size;
            let line = |a: Pos2, b: Pos2, width: f32, color| {
                self.p
                    .line_segment([a, b], Stroke::new((width * size).max(0.7), tint(color)));
            };

            // 家乡和常驻槽位是跨区稳定身份。衣服与步幅起点均不依赖当前区、日程或列表下标。
            let id = (u32::from(person.home) << 16) | u32::from(person.slot);
            let style = id.wrapping_mul(0x9e37_79b9);
            let coat = [
                Color32::from_rgb(43, 135, 126),
                Color32::from_rgb(135, 97, 161),
                Color32::from_rgb(184, 111, 66),
                Color32::from_rgb(89, 119, 158),
                Color32::from_rgb(105, 135, 73),
                Color32::from_rgb(168, 91, 125),
            ][((style >> 12) % 6) as usize];
            let skin = mix(
                Color32::from_rgb(246, 195, 145),
                Color32::from_rgb(179, 114, 79),
                (style >> 30) as f32 / 3.,
            );
            let hair = mix(INK, Color32::from_rgb(114, 71, 53), (style & 3) as f32 / 3.);
            let d = i64::from(person.foot[0]) + i64::from(style % 360);
            let legs = [stride(d), stride(d + STEP)];
            let bob = (legs[0].1 + legs[1].1) / HEIGHT * 0.22;
            let hip = at(0., 0.37 + bob * 0.6);
            let neck = at(0.028, 0.65 + bob);
            if detailed {
                self.p.add(Shape::ellipse_filled(
                    feet,
                    vec2(0.245, 0.054) * size,
                    tint(Color32::from_black_alpha(52)),
                ));
            }
            for (i, (dx, lift)) in legs.into_iter().enumerate() {
                let shoe = feet + axis.normalized() * (dx / HEIGHT * size)
                    - vec2(0., 0.044 + lift / HEIGHT) * size;
                let pants = if i == 0 { NAVY } else { INK };
                if detailed {
                    let knee =
                        hip.lerp(shoe, 0.52) + vec2(dir, -0.15) * (0.04 + lift / HEIGHT) * size;
                    line(hip, knee, 0.105, pants);
                    line(knee, shoe, 0.092, pants);
                    line(shoe, shoe + vec2(dir * size * 0.048, 0.), 0.084, INK);
                } else {
                    line(hip, shoe, 0.1, pants);
                }
            }
            // 手臂与同侧腿反向摆动。远臂先画，躯干遮挡肩部，近臂最后覆盖衣袖。
            let arm = |dx: f32, color| {
                let hand = at(
                    0.04 - dx * dir / HEIGHT,
                    0.405 + bob + dx.abs() / HEIGHT * 0.32,
                );
                if detailed {
                    let elbow = neck.lerp(hand, 0.53) + vec2(-dir, 0.5) * (size * 0.055);
                    line(neck, elbow, 0.107, color);
                    line(elbow, hand, 0.085, color);
                    self.p.circle_filled(hand, size * 0.046, tint(skin));
                } else {
                    line(neck, hand, 0.098, color);
                }
            };
            arm(legs[0].0, mix(coat, INK, 0.32));
            line(hip, neck, 0.29, coat);
            if detailed {
                let collar = if person.phase == 1 {
                    GOLD
                } else {
                    mix(coat, WHITE, 0.5)
                };
                line(at(-0.08, 0.65 + bob), at(0.12, 0.64 + bob), 0.055, collar);
            }
            arm(legs[1].0, mix(coat, INK, 0.16));
            let head = at(0.035, 0.806 + bob);
            self.p.circle_filled(head, size * 0.17, tint(hair));
            self.p
                .circle_filled(at(0.088, 0.78 + bob), size * 0.129, tint(skin));
            if detailed {
                self.p
                    .circle_filled(at(0.15, 0.799 + bob), size * 0.025, tint(INK));
                line(at(-0.095, 0.89 + bob), at(0.10, 0.9 + bob), 0.075, hair);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_foot_stays_planted_and_the_other_swings_over_signed_coordinates() {
        for start in [-720, 0, 360] {
            for d in start..start + STEP {
                let (dx, height) = stride(d);
                assert_eq!(d as f32 + dx, start as f32 + 90.);
                assert_eq!(height, 0.);
                let (swing, rise) = stride(d + STEP);
                assert!(swing.abs() < 120. && (0.0..=58.).contains(&rise));
                assert_eq!(stride(d + 2 * STEP), (dx, height));
            }
        }
        assert_eq!(stride(STEP + STEP / 2).1, 58.);
    }
}
