//! 屏幕与世界坐标转换只用于点击和画线路。世界的裁定仍然来自原生固定步。
use super::*;
use crate::motion::Point;
use gameplay::arena::walk::Status;

impl Cam {
    // 与 point 的 Y=0 平面求交。透视像素先恢复深度，再反解横坐标。
    fn ground(&self, pt: Pos2) -> Option<Point> {
        let local = (pt - self.mid) / self.scale;
        let (u, v) = (f64::from(local.x), f64::from(local.y));
        let y = -self.base[1];
        let (x, z) = match self.view {
            View::Top => (u, v),
            View::Side => return None,
            View::Isometric => {
                let a = u / (2. * 0.8660254037844386);
                let sum = if self.steep {
                    v * std::f64::consts::FRAC_1_SQRT_2 + y * 0.5
                } else {
                    v + y
                };
                (sum + a, sum - a)
            }
            View::Spatial => {
                let k = 1. / (self.span * 1.6);
                let dz = 0.625 + v * 0.78 * k;
                if dz <= 0. {
                    return None;
                }
                let z = (v * (1. - y * 0.625 * k) + y * 0.78) / dz;
                let depth = 1. - (z * 0.78 + y * 0.625) * k;
                if depth < 0.2 {
                    return None;
                }
                (u * depth, z)
            }
        };
        (x.is_finite() && z.is_finite()).then_some([self.base[0] + x, self.base[2] + z])
    }
    pub(super) fn field_input(&self, ui: &Ui, rect: Rect, hi: P) -> Option<Pick> {
        let hit = ui.interact(rect, ui.scope_id().with("arena-floor"), Sense::click());
        let p = hit.interact_pointer_pos().filter(|_| hit.clicked())?;
        if rect.height() > 210. && p.y < rect.top() + 40. {
            return None;
        }
        let [x, z] = self.ground(p)?;
        (x >= 0. && z >= 0. && x < hi[0] && z < hi[2]).then_some(Pick::Point([x, z]))
    }
    pub(super) fn path(&self, walk: &Walk, frame: &gameplay::arena::State) {
        let col = match walk.status() {
            Status::Waiting => GOLD,
            Status::Blocked => RED,
            Status::Arrived => GREEN,
            Status::Following => BLUE,
        };
        let map = |[x, z]: Point| self.point([x, 0., z]);
        let mut last = map(walk.from(frame));
        for q in walk.remaining() {
            let p = map(q);
            self.p.line_segment([last, p], Stroke::new(3.8, WHITE));
            self.p.line_segment([last, p], Stroke::new(1.8, col));
            self.p.circle_filled(p, 2.6, col);
            last = p;
        }
        let pt = map(walk.goal);
        self.p.circle_stroke(pt, 8., Stroke::new(3.5, WHITE));
        self.p.circle_stroke(pt, 8., Stroke::new(2., col));
        if walk.status() == Status::Blocked {
            for y in [-4., 4.] {
                let v = vec2(4., y);
                self.p.line_segment([pt - v, pt + v], Stroke::new(2., RED));
            }
        } else {
            self.p.circle_filled(pt, 3., col);
        }
    }
    // 用接地圆真实投影表达占点范围，斜视、近大远小时不能再用屏幕等半径圆代替。
    pub(super) fn zone(&self, x: f64, z: f64, radius: f64, frac: f32) {
        let points: Vec<_> = (0..=40)
            .map(|j| {
                let a = (j as f64 / 40. - 0.25) * std::f64::consts::TAU;
                self.point([x + radius * a.cos(), 0., z + radius * a.sin()])
            })
            .collect();
        self.p.add(Shape::convex_polygon(
            points[..40].to_vec(),
            GREEN.gamma_multiply(0.23),
            Stroke::new(2., GREEN),
        ));
        let len = (40. * frac).clamp(0., 40.) as usize;
        if len > 0 {
            self.p
                .add(Shape::line(points[..=len].to_vec(), Stroke::new(3., GOLD)));
        }
    }
}

// 把视图中的摇杆方向拉回世界，消除斜视方向变形和俯仰投影导致的斜向增益。
// 仅改变屏幕输入，回放存的仍然是既有世界方向。
pub(super) fn axes(view: View, dir: egui::Vec2, free: bool, steep: bool) -> [i16; 2] {
    let len = dir.length().min(1.);
    if len < 0.12 {
        return [0; 2];
    }
    let (x, z) = (dir.x, dir.y);
    let flat = match (free, view) {
        (true, View::Isometric) => {
            let z = if steep {
                z * std::f32::consts::FRAC_1_SQRT_2
            } else {
                z
            };
            vec2(z + x * 0.57735026, z - x * 0.57735026)
        }
        (true, View::Spatial) => vec2(x, z / 0.625),
        _ => dir,
    };
    let v = flat.normalized() * len;
    [v.x, v.y].map(|n| (n * 1000.).round().clamp(-1000., 1000.) as i16)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ground_inverse_in_both_orientations() {
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            for view in [View::Top, View::Isometric, View::Spatial, View::Side] {
                for size in [vec2(346., 510.), vec2(699., 197.)] {
                    let c = Cam::new(
                        ui,
                        Rect::from_min_size(pos2(12., 65.), size),
                        view,
                        [0.; 3],
                        [14000., 750., 8000.],
                        view == View::Isometric && size.y > size.x,
                    );
                    for x in [0., 500., 7300., 13999.] {
                        for z in [0., 1700., 4500., 7999.] {
                            let p = c.point([x, 0., z]);
                            let hit = c.ground(p);
                            if view == View::Side {
                                assert!(hit.is_none())
                            } else {
                                let [u, v] = hit.unwrap();
                                assert!((x - u).hypot(z - v) < 0.02)
                            }
                        }
                    }
                }
            }
        });
        // 本用例只验证坐标反解，不提交纹理；显式清理避免测试帧携带未应用增量。
        frame.textures_delta.clear();
    }
    #[test]
    fn portrait_pitch_preserves_diagonal_stick_direction() {
        for steep in [true, false] {
            let [x, z] = axes(View::Isometric, vec2(0.6, 0.8), true, steep).map(f32::from);
            let dir = vec2(
                (x - z) * 0.8660254,
                (x + z)
                    * if steep {
                        std::f32::consts::FRAC_1_SQRT_2
                    } else {
                        0.5
                    },
            )
            .normalized();
            assert!((dir - vec2(0.6, 0.8)).length() < 0.002);
        }
    }
    #[test]
    fn equal_stick_length_in_every_heading() {
        for v in [View::Top, View::Isometric, View::Spatial] {
            for dir in [vec2(1., 0.), vec2(0., 1.), vec2(-0.6, 0.8)] {
                let [x, z] = axes(v, dir, true, false).map(f32::from);
                assert!((x.hypot(z) - 1000.).abs() < 1.);
            }
        }
        assert_eq!(axes(View::Isometric, vec2(0.1, 0.), true, false), [0, 0]);
        assert_eq!(axes(View::Isometric, vec2(1., 0.), false, false), [1000, 0]);
    }
}
