//! 二维光场只读取已发布的画面。把遮挡物的背光边投影成四边形，逐行填充阴影。
//! 固定屏幕预算，先合成环境光与局部光，再由调用者绘制血条、交互提示等。
use crate::sky_cycle::Sky;
use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Vec2, vec2};

const MAX_LIGHTS: usize = 10;
const LONG_SIDE: usize = 144;
type Rgb = [f32; 3];

#[derive(Clone, Copy)]
struct Lamp {
    center: Pos2,
    radius: f32,
    color: Rgb,
    aim: Option<Vec2>,
}

pub(crate) struct Field {
    area: Rect,
    cell: f32,
    w: usize,
    h: usize,
    step: Vec2,
    blocks: Vec<Rect>,
    lights: Vec<Lamp>,
    shade: Vec<u8>,
    energy: Vec<Rgb>,
}

impl Field {
    pub fn new(area: Rect, unit: f32) -> Self {
        let pitch = (unit / 12.)
            .max(area.width().max(area.height()) / LONG_SIDE as f32)
            .max(0.5);
        let w = (area.width() / pitch).ceil().clamp(1., LONG_SIDE as f32) as usize + 1;
        let h = (area.height() / pitch).ceil().clamp(1., LONG_SIDE as f32) as usize + 1;
        Self {
            area,
            cell: unit,
            w,
            h,
            step: area.size().max(Vec2::splat(0.1)) / vec2((w - 1) as f32, (h - 1) as f32),
            blocks: Vec::new(),
            lights: Vec::with_capacity(MAX_LIGHTS),
            shade: vec![0; w * h],
            energy: vec![[0.; 3]; w * h],
        }
    }
    pub fn block(&mut self, r: Rect) {
        if r.is_positive() && r.is_finite() {
            self.blocks.push(r)
        }
    }
    /// 半径单位是地块边长，光源优先级按提交顺序。先剔除屏外无贡献的灯。
    pub fn lamp(&mut self, center: Pos2, cells: f32, color: Rgb, aim: Option<Vec2>) {
        let radius = cells * self.cell;
        if self.lights.len() >= MAX_LIGHTS
            || !(radius > 0. && radius.is_finite())
            || !self.area.expand(radius).contains(center)
            || !color.iter().all(|x| x.is_finite())
        {
            return;
        }
        self.lights.push(Lamp {
            center,
            radius,
            color,
            aim,
        });
    }

    // 投影出光源背面的边，不把面向灯的墙顶也涂黑。相邻墙的重叠投影取并集。
    fn raster(&mut self, point: Option<Lamp>, shift: Vec2) {
        self.shade.fill(0);
        for rect in &self.blocks {
            let corners = [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ];
            let mut end = corners;
            if let Some(light) = point {
                if rect.distance_to_pos(light.center) >= light.radius || rect.contains(light.center)
                {
                    continue;
                }
                // 共用同一比例延长两端，斜边接合处没有裂缝。投影远端超出光源半径。
                let scale = 1. + light.radius / rect.distance_to_pos(light.center).max(0.01);
                for v in &mut end {
                    *v = light.center + (*v - light.center) * scale;
                }
            } else {
                for v in &mut end {
                    *v += shift
                }
            }
            for a in 0..4 {
                let b = (a + 1) % 4;
                let edge = corners[b] - corners[a];
                if edge.rot90().dot(end[a] - corners[a]) <= 0. {
                    continue;
                }
                let quad = [corners[a], corners[b], end[b], end[a]]
                    .map(|v| (v - self.area.min) / self.step);
                fill(&mut self.shade, self.w, self.h, quad);
            }
        }
    }

    fn visibility(&self, index: usize) -> f32 {
        if self.shade[index] != 0 {
            return 0.;
        }
        let x = index % self.w;
        let y = index / self.w;
        if x == 0 || y == 0 || x + 1 == self.w || y + 1 == self.h {
            return 1.;
        }
        let a = &self.shade;
        1. - 0.14 * f32::from(a[index - 1] + a[index + 1] + a[index - self.w] + a[index + self.w])
    }

    fn illuminate(&mut self, sky: Sky) {
        let [x, y, z] = sky.direction;
        let offset = vec2(-x, -z) * (self.cell * 0.88 / y.max(0.34));
        self.raster(None, offset);
        for i in 0..self.energy.len() {
            let light = y.max(0.) * self.visibility(i);
            self.energy[i] = std::array::from_fn(|j| sky.ambient[j] + sky.sun[j] * light);
        }
        for n in 0..self.lights.len() {
            let lamp = self.lights[n];
            self.raster(Some(lamp), Vec2::ZERO);
            // 坐标换算在一处完成。聚光使用连续的半影，中心保留少量近身散射。
            let local = lamp.center - self.area.min;
            let start = (local - Vec2::splat(lamp.radius)) / self.step;
            let end = (local + Vec2::splat(lamp.radius)) / self.step;
            for row in start.y as usize..=(end.y as usize).min(self.h - 1) {
                for col in start.x as usize..=(end.x as usize).min(self.w - 1) {
                    let i = row * self.w + col;
                    let d = (vec2(col as f32, row as f32) * self.step - local) / lamp.radius;
                    let d2 = d.length_sq();
                    if d2 >= 1. || self.shade[i] != 0 {
                        continue;
                    }
                    let mut strength = (1. - d2).powi(2) / (1. + 7. * d2) * self.visibility(i);
                    if let Some(dir) = lamp.aim {
                        let a = ((dir.dot(d) / d2.max(0.00001).sqrt() - 0.62) / 0.28).clamp(0., 1.);
                        strength *= 0.1 + 0.9 * a * a * (3. - 2. * a);
                    }
                    for j in 0..3 {
                        self.energy[i][j] += strength * lamp.color[j]
                    }
                }
            }
        }
    }

    pub fn paint(self, p: &Painter, sky: Sky) {
        self.draw(p, sky, false)
    }
    pub fn paint_stone(self, p: &Painter, sky: Sky) {
        self.draw(p, sky, true)
    }

    fn draw(mut self, p: &Painter, sky: Sky, stone: bool) {
        self.illuminate(sky);
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(self.w * self.h);
        mesh.reserve_triangles(2 * (self.w - 1) * (self.h - 1));
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                let pos = self.area.min + vec2(x as f32, y as f32) * self.step;
                let [r, g, b] = self.energy[i].map(|v| v.max(0.).sqrt());
                // 预乘混合中的透射量用于压暗原材质，剩余通道叠加光色，可同时表达冷暗部和暖高光。
                let trans = r.min(g).min(b).clamp(0.19, 1.);
                let glow = |v: f32| {
                    let surplus = (v - trans).max(0.);
                    (132. * surplus / (1. + 0.64 * surplus)) as u8
                };
                mesh.colored_vertex(
                    pos,
                    Color32::from_rgba_premultiplied(
                        glow(r),
                        glow(g),
                        glow(b),
                        ((1. - trans) * 255.) as u8,
                    ),
                );
                if x > 0 && y > 0 {
                    let k = i as u32;
                    let w = self.w as u32;
                    mesh.add_triangle(k - w - 1, k - w, k);
                    mesh.add_triangle(k - w - 1, k, k - 1);
                }
            }
        }
        let clip = p.with_clip_rect(self.area);
        clip.add(mesh);
        if stone {
            // 暗处给石块顶部留窄边；亮处随天光渐隐。地面、人物及面板不套此描边。
            let opacity = ((0.38 - sky.ambient[0] - sky.sun[0] * sky.direction[1].max(0.))
                .clamp(0., 0.38)
                * 170.) as u8;
            if opacity > 0 {
                let tint = Color32::from_rgba_unmultiplied(103, 172, 215, opacity);
                for r in self.blocks.iter().filter(|r| self.area.intersects(**r)) {
                    clip.rect_stroke(
                        r.shrink(1.5),
                        4,
                        (1.3, tint),
                        eframe::egui::StrokeKind::Inside,
                    );
                }
            }
        }
    }
}

// 以整数网格顶点为采样位置，左闭右闭。对近水平边只由相邻两边给出交点。
fn fill(mask: &mut [u8], w: usize, h: usize, q: [Vec2; 4]) {
    let low = q.iter().map(|p| p.y).fold(f32::INFINITY, f32::min).ceil() as usize;
    let high = q.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
    if high < 0. {
        return;
    }
    for row in low..=(high as usize).min(h - 1) {
        let y = row as f32;
        let (mut l, mut r) = (f32::INFINITY, f32::NEG_INFINITY);
        for i in 0..4 {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            if y < a.y.min(b.y) || y > a.y.max(b.y) || a.y == b.y {
                continue;
            }
            let x = a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x);
            l = l.min(x);
            r = r.max(x);
        }
        let start = l.ceil() as usize;
        let end = (r as usize).min(w - 1);
        if r >= 0. && start <= end {
            mask[row * w + start..=row * w + end].fill(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;
    fn scene() -> Field {
        Field::new(Rect::from_min_max(pos2(0., 0.), pos2(120., 80.)), 10.)
    }
    fn value(f: &Field, x: usize, y: usize) -> f32 {
        f.energy[(y * 12 / 10) * f.w + (x * 12 / 10)][0]
    }
    #[test]
    fn wall_casts_behind_and_not_toward_lantern() {
        let mut f = scene();
        f.block(Rect::from_min_max(pos2(40., 25.), pos2(50., 55.)));
        f.lamp(pos2(30., 40.), 6., [3.; 3], None);
        let sky = crate::sky_cycle::sample(0., 0.);
        f.illuminate(sky);
        assert!(value(&f, 35, 40) > 1.);
        assert_eq!(value(&f, 55, 40), sky.ambient[0]);
        assert!(value(&f, 30, 60) > sky.ambient[0]);
        f.lights.clear();
        f.lamp(pos2(60., 40.), 6., [3.; 3], None);
        f.illuminate(sky);
        assert!(value(&f, 55, 40) > 1.);
        assert_eq!(value(&f, 35, 40), sky.ambient[0]);
    }
    #[test]
    fn daylight_rotates_wall_shadow_and_leaves_ambient() {
        let mut f = scene();
        f.block(Rect::from_min_max(pos2(40., 20.), pos2(50., 60.)));
        let morning = crate::sky_cycle::sample(8., 0.);
        f.illuminate(morning);
        assert_eq!(value(&f, 55, 40), morning.ambient[0]);
        assert!(value(&f, 35, 40) > value(&f, 55, 40));
        f.illuminate(crate::sky_cycle::sample(16., 0.));
        assert!(value(&f, 35, 40) < value(&f, 55, 40));
    }
    #[test]
    fn cone_facing_range_invalid_and_budget() {
        let mut f = scene();
        let sky = crate::sky_cycle::sample(0., 0.);
        let p = pos2(60., 40.);
        f.lamp(p, 0., [1.; 3], None);
        f.lamp(p, 3., [f32::NAN; 3], None);
        f.lamp(pos2(-200., 10.), 4., [1.; 3], None);
        assert!(f.lights.is_empty());
        f.lamp(p, 4., [2.; 3], Some(Vec2::X));
        f.illuminate(sky);
        assert!(value(&f, 80, 40) > value(&f, 40, 40));
        assert_eq!(value(&f, 100, 40), sky.ambient[0]);
        for _ in 0..1000 {
            f.lamp(p, 1., [1.; 3], None);
        }
        assert_eq!(f.lights.len(), MAX_LIGHTS);
        let huge = Field::new(Rect::from_min_max(pos2(-10., 0.), pos2(5000., 4000.)), 1.);
        assert!(huge.w * huge.h <= 145 * 145);
    }
}
