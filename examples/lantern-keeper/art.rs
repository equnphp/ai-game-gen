//! 《守灯人》俯视像素画：全部用 egui 图元手绘，无外部资源、无文字。

use egui::{Color32, CornerRadius, Pos2, Rect, Shape, Stroke, Vec2};

/// 夜色海港地砖底色：按 (x+y) 奇偶微差，铺出码头石板感。
fn floor_color(x: usize, y: usize) -> Color32 {
    if (x + y) % 2 == 0 {
        Color32::from_rgb(30, 37, 52)
    } else {
        Color32::from_rgb(35, 43, 60)
    }
}

/// 每格按序绘制：地砖 → 石墙 → 青色灯座 → 琥珀灯箱 → 守灯人。
pub fn tile(
    p: &egui::Painter,
    cell: Rect,
    x: usize,
    y: usize,
    wall: bool,
    beacon: bool,
    lantern: bool,
    keeper: bool,
) {
    let s = cell.width().min(cell.height()); // 以格子短边为缩放基准
    let c = cell.center();
    let g = (s * 0.06).max(1.0); // 砖缝留白

    // —— 地砖：深蓝夜色石板 + 底边砖缝 + 偶发水光 ——
    p.rect_filled(cell, CornerRadius::same(2), floor_color(x, y));
    p.line_segment(
        [cell.left_bottom(), cell.right_bottom()],
        Stroke::new(1.0, Color32::from_rgb(24, 30, 44)),
    );
    if (x * 7 + y * 13) % 5 == 0 {
        p.circle_filled(
            c + Vec2::new(s * 0.2, -s * 0.2),
            s * 0.05,
            Color32::from_rgb(54, 68, 92),
        );
    }

    // —— 石墙：灰浆底 + 砖面 + 顶部高光 + 错缝灰浆线，实心整格直接返回 ——
    if wall {
        let mortar = Color32::from_rgb(56, 60, 72);
        p.rect_filled(cell.shrink2(Vec2::splat(g)), CornerRadius::same(2), mortar);
        p.rect_filled(
            cell.shrink2(Vec2::splat(g * 2.0)),
            CornerRadius::same(2),
            Color32::from_rgb(96, 101, 114),
        );
        p.rect_filled(
            Rect::from_min_size(
                cell.left_top() + Vec2::splat(g * 2.0),
                Vec2::new(s - g * 4.0, s * 0.18),
            ),
            CornerRadius::same(1),
            Color32::from_rgb(120, 125, 138),
        );
        let mid = cell.top() + s * 0.55; // 中缝横线
        p.line_segment(
            [
                Pos2::new(cell.left() + g, mid),
                Pos2::new(cell.right() - g, mid),
            ],
            Stroke::new(1.0, mortar),
        );
        let vx = cell.left() + s * if x % 2 == 0 { 0.35 } else { 0.65 }; // 竖缝随列错开
        p.line_segment(
            [Pos2::new(vx, cell.top() + g * 2.0), Pos2::new(vx, mid)],
            Stroke::new(1.0, mortar),
        );
        return;
    }

    // —— 青色灯座（目标格）：柔光晕 + 座环 + 座心亮点 ——
    if beacon {
        let cyan = Color32::from_rgb(80, 235, 228);
        p.circle_filled(
            c,
            s * 0.40,
            Color32::from_rgba_unmultiplied(60, 200, 195, 26),
        );
        p.circle(
            c,
            s * 0.26,
            Color32::from_rgb(44, 54, 72),
            Stroke::new(1.5, cyan),
        );
        p.circle_filled(c, s * 0.09, cyan);
    }

    // —— 琥珀灯箱：落在灯座上即点亮（亮体 + 灯芯 + 光晕），未就位为暗箱 ——
    if lantern {
        let lit = beacon;
        let body = if lit {
            Color32::from_rgb(255, 178, 66)
        } else {
            Color32::from_rgb(158, 112, 52)
        };
        let trim = if lit {
            Color32::from_rgb(118, 72, 26)
        } else {
            Color32::from_rgb(84, 58, 24)
        };
        if lit {
            p.circle_filled(
                c,
                s * 0.48,
                Color32::from_rgba_unmultiplied(255, 172, 64, 30),
            );
        }
        let r = Rect::from_center_size(c, Vec2::splat(s * 0.56));
        p.rect_filled(r, CornerRadius::same(3), trim); // 外框
        p.rect_filled(r.shrink(s * 0.07), CornerRadius::same(2), body); // 灯体
        let top = r.top(); // 提梁拱：两段斜线
        let arm = Stroke::new((s * 0.10).max(1.5), trim);
        p.line_segment(
            [
                Pos2::new(c.x - s * 0.14, top),
                Pos2::new(c.x, top - s * 0.10),
            ],
            arm,
        );
        p.line_segment(
            [
                Pos2::new(c.x, top - s * 0.10),
                Pos2::new(c.x + s * 0.14, top),
            ],
            arm,
        );
        if lit {
            p.circle_filled(
                c + Vec2::new(0.0, s * 0.02),
                s * 0.07,
                Color32::from_rgb(255, 246, 205),
            ); // 灯芯
        } else {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(s * 0.16)),
                CornerRadius::same(1),
                trim,
            ); // 暗窗
        }
    }

    // —— 守灯人：深蓝斗篷三角身 + 兜帽暖脸 + 手边小灯，压在灯座上仍可辨认 ——
    if keeper {
        let cloak = Color32::from_rgb(40, 46, 74);
        let rim = Color32::from_rgb(70, 80, 118);
        let hood = c + Vec2::new(0.0, -s * 0.30);
        let foot_l = c + Vec2::new(-s * 0.20, s * 0.30);
        let foot_r = c + Vec2::new(s * 0.20, s * 0.30);
        p.add(Shape::convex_polygon(
            vec![hood, foot_l, foot_r],
            cloak,
            Stroke::new(1.5, rim),
        ));
        p.circle_filled(c + Vec2::new(0.0, -s * 0.16), s * 0.11, rim); // 兜帽
        p.circle_filled(
            c + Vec2::new(0.0, -s * 0.13),
            s * 0.055,
            Color32::from_rgb(255, 204, 150),
        ); // 脸
        p.circle_filled(
            c + Vec2::new(s * 0.24, s * 0.04),
            s * 0.05,
            Color32::from_rgb(255, 190, 92),
        ); // 小灯
    }
}
