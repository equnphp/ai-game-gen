//! 原生文本地图的网格预览（浅色蓝白视觉）。
//!
//! 支持两种投影：
//! * 正交模式：方格平铺；
//! * 斜45度（等距）模式：2:1 迷你钻石格，相邻钻石共享顶点、四边完整相接。
//!
//! 两种投影共用同一套逻辑格编号与点击反解：等距公式是绘制映射的精确
//! 逆变换，点击命中的钻石/方格即其逻辑格 `(x, y)`（从零起，x=列、y=行）。
//!
//! 访问预算：行、列各裁剪到 128；每帧仅访问“可见矩形四角反解所得包围
//! 盒（外扩一格）”内的格子，屏幕外的格子不生成绘制指令。

use crate::text_map::{MAX_SIDE, Tile};
use eframe::egui;

// 画布与网格线：浅蓝白底、淡蓝细线。
const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(235, 241, 249);
const GRID_LINE: egui::Stroke = egui::Stroke {
    width: 1.0,
    color: egui::Color32::from_rgba_unmultiplied_const(120, 145, 180, 70),
};

// 地块配色：地板近白，墙为浅蓝灰并带深色边界；特殊地块各自符号配色。
const FLOOR: egui::Color32 = egui::Color32::from_rgb(252, 254, 255);
const FLOOR_EDGE: egui::Stroke = egui::Stroke {
    width: 1.0,
    color: egui::Color32::from_rgba_unmultiplied_const(150, 172, 200, 110),
};
const WALL: egui::Color32 = egui::Color32::from_rgb(197, 210, 228);
const WALL_EDGE: egui::Stroke = egui::Stroke {
    width: 1.5,
    color: egui::Color32::from_rgb(84, 106, 134),
};
const WALL_JOINT: egui::Color32 = egui::Color32::from_rgb(146, 164, 190);
const SPAWN: egui::Color32 = egui::Color32::from_rgb(30, 150, 86);
const EXIT: egui::Color32 = egui::Color32::from_rgb(28, 116, 190);
const CHEST_BODY: egui::Color32 = egui::Color32::from_rgb(214, 158, 44);
const CHEST_SEAM: egui::Color32 = egui::Color32::from_rgb(140, 98, 20);
const CHEST_LOCK: egui::Color32 = egui::Color32::from_rgb(84, 58, 10);
const DOOR: egui::Color32 = egui::Color32::from_rgb(184, 122, 66);
const DOOR_FRAME: egui::Color32 = egui::Color32::from_rgb(110, 66, 30);

// 选中格：淡蓝填充加蓝色描边。
const SELECTION_FILL: egui::Color32 = egui::Color32::from_rgba_unmultiplied_const(36, 112, 216, 34);
const SELECTION_STROKE: egui::Stroke = egui::Stroke {
    width: 2.0,
    color: egui::Color32::from_rgb(36, 112, 216),
};

/// 绘制地图网格，返回本次被点击的逻辑格位。
///
/// * `isometric`：`false` 正交方格；`true` 斜45度钻石格；
/// * `rows`：逐行存放的地图，允许各行长短不一；
/// * `selected`：需要醒目标记的选中格位；
/// * 点击落在画布之外、越界或短行空缺处时返回 `None`。
pub fn grid(
    ui: &mut egui::Ui,
    rows: &[Vec<Tile>],
    selected: Option<(usize, usize)>,
    isometric: bool,
) -> Option<(usize, usize)> {
    let rows_count = rows.len().min(MAX_SIDE);
    let cols = rows
        .iter()
        .map(|row| row.len())
        .max()
        .unwrap_or(0)
        .min(MAX_SIDE);
    let proj = Projection::new(isometric, cols, rows_count);

    let mut clicked = None;
    egui::ScrollArea::both()
        .id_salt(("map_preview_grid", isometric))
        .max_height(400.0)
        .show(ui, |ui| {
            // 整块画布注册为一个可点击控件，再由指针位置反解命中的逻辑格。
            let (area, response) = ui.allocate_exact_size(proj.canvas_size(), egui::Sense::click());
            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    clicked = proj
                        .hit(area, pos)
                        .filter(|&(x, y)| rows[y].get(x).is_some());
                }
            }

            // 只处理视口可见区域，屏幕外的格子不生成几何。
            let visible = ui.clip_rect().intersect(area);
            if !visible.is_positive() {
                return;
            }
            let painter = ui.painter();
            painter.rect_filled(visible, egui::CornerRadius::ZERO, BACKGROUND);
            if !isometric {
                draw_grid_lines(painter, area, visible, proj.cell, cols, rows_count);
            }

            // 访问预算：可见包围盒内的格子才会被访问与绘制。
            let (x0, x1, y0, y1) = proj.visible_range(area, visible);
            for y in y0..y1 {
                let line = &rows[y];
                for x in x0..x1 {
                    let Some(&tile) = line.get(x) else {
                        continue;
                    };
                    let surface = proj.cell_surface(area, x, y);
                    if !surface.intersects(visible) {
                        continue;
                    }
                    draw_tile(painter, surface, tile);
                }
            }

            // 选中格叠加半透明填充与描边，保证在任何地块上都醒目。
            if let Some((x, y)) = selected {
                if y < rows_count && x < cols && x < rows[y].len() {
                    let surface = proj.cell_surface(area, x, y);
                    surface.fill(painter, SELECTION_FILL, SELECTION_STROKE);
                }
            }
        });
    clicked
}

/// 投影描述：逻辑格与画布坐标互转。两种投影共用同一逻辑格编号，
/// 点击反解在两种模式下返回相同的 `(x, y)`。
struct Projection {
    isometric: bool,
    /// 正交：格边长；等距：钻石半宽。
    cell: f32,
    /// 等距：钻石半高（半宽的一半，构成 2:1 钻石）。
    half: f32,
    /// 等距画布原点偏移，使整片钻石网格完整落在画布内。
    origin: egui::Vec2,
    cols: usize,
    rows: usize,
}

impl Projection {
    fn new(isometric: bool, cols: usize, rows: usize) -> Self {
        // 按地图规模缩放：小图大格、大图小格，更大范围交给滚动。
        let tier = cols.max(rows);
        if isometric {
            let hw = match tier {
                0..=32 => 16.0,
                33..=64 => 12.0,
                _ => 9.0,
            };
            let hh = hw * 0.5;
            // 钻石 (0,0) 顶点在 (0,-hh)、(0,rows-1) 左顶点在 -rows*hw，
            // 故原点偏移 rows*hw 与 hh 后画布恰好包住全部钻石。
            let origin = egui::vec2(rows as f32 * hw, hh);
            Self {
                isometric,
                cell: hw,
                half: hh,
                origin,
                cols,
                rows,
            }
        } else {
            let cell = match tier {
                0..=32 => 30.0,
                33..=64 => 22.0,
                _ => 16.0,
            };
            Self {
                isometric,
                cell,
                half: 0.0,
                origin: egui::Vec2::ZERO,
                cols,
                rows,
            }
        }
    }

    fn canvas_size(&self) -> egui::Vec2 {
        if self.isometric {
            let span = (self.cols + self.rows) as f32;
            egui::vec2(span * self.cell, span * self.half)
        } else {
            egui::vec2(self.cols as f32 * self.cell, self.rows as f32 * self.cell)
        }
    }

    /// 画布坐标 -> 浮点逻辑格坐标（裁切包围盒与点击反解共用）。
    fn cell_coords(&self, area: egui::Rect, pos: egui::Pos2) -> (f32, f32) {
        let px = pos.x - area.left();
        let py = pos.y - area.top();
        if self.isometric {
            let a = (px - self.origin.x) / self.cell;
            let b = (py - self.origin.y) / self.half;
            // 钻石中心位于 (i-j, i+j)；|a|+|b|<=1 的菱形映射回同一格。
            ((a + b) * 0.5, (b - a) * 0.5)
        } else {
            (px / self.cell, py / self.cell)
        }
    }

    /// 点击反解（两种投影同一入口，返回相同逻辑格）。
    fn hit(&self, area: egui::Rect, pos: egui::Pos2) -> Option<(usize, usize)> {
        if !area.contains(pos) {
            return None;
        }
        let (fx, fy) = self.cell_coords(area, pos);
        let (fx, fy) = if self.isometric {
            // ±1 边界归属：floor((u)+0.5) 即最近格，与绘制顶点严格对齐。
            ((fx + 0.5).floor(), (fy + 0.5).floor())
        } else {
            (fx.floor(), fy.floor())
        };
        if fx < 0.0 || fy < 0.0 {
            return None;
        }
        let (x, y) = (fx as usize, fy as usize);
        if x >= self.cols || y >= self.rows {
            return None;
        }
        Some((x, y))
    }

    /// 逻辑格在画布上的表面：正交=方格矩形，等距=钻石。
    fn cell_surface(&self, area: egui::Rect, x: usize, y: usize) -> Surface {
        let (fx, fy) = (x as f32, y as f32);
        if self.isometric {
            let center = egui::pos2(
                area.left() + self.origin.x + (fx - fy) * self.cell,
                area.top() + self.origin.y + (fx + fy) * self.half,
            );
            Surface::Diamond {
                center,
                hw: self.cell,
                hh: self.half,
            }
        } else {
            Surface::Square(egui::Rect::from_min_size(
                egui::pos2(area.left() + fx * self.cell, area.top() + fy * self.cell),
                egui::vec2(self.cell, self.cell),
            ))
        }
    }

    /// 视口可见区域的访问预算：可见矩形四角反解为格坐标取包围盒，
    /// 外扩一格并夹紧到网格内；仅此范围内的格子会被访问与绘制。
    fn visible_range(&self, area: egui::Rect, visible: egui::Rect) -> (usize, usize, usize, usize) {
        let mut lo = (f32::INFINITY, f32::INFINITY);
        let mut hi = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for px in [visible.left(), visible.right()] {
            for py in [visible.top(), visible.bottom()] {
                let (u, v) = self.cell_coords(area, egui::pos2(px, py));
                lo.0 = lo.0.min(u);
                lo.1 = lo.1.min(v);
                hi.0 = hi.0.max(u);
                hi.1 = hi.1.max(v);
            }
        }
        let x0 = ((lo.0.floor() as i32) - 1).clamp(0, self.cols as i32) as usize;
        let x1 = ((hi.0.ceil() as i32) + 1).clamp(0, self.cols as i32) as usize;
        let y0 = ((lo.1.floor() as i32) - 1).clamp(0, self.rows as i32) as usize;
        let y1 = ((hi.1.ceil() as i32) + 1).clamp(0, self.rows as i32) as usize;
        (x0, x1, y0, y1)
    }
}

/// 单格表面：正交方格或等距钻石，提供同一套填充/描边/几何查询。
#[derive(Clone, Copy)]
enum Surface {
    Square(egui::Rect),
    Diamond {
        center: egui::Pos2,
        hw: f32,
        hh: f32,
    },
}

impl Surface {
    fn center(&self) -> egui::Pos2 {
        match *self {
            Surface::Square(rect) => rect.center(),
            Surface::Diamond { center, .. } => center,
        }
    }

    /// 符号特征尺寸：方格取边长；钻石取宽度的 62.5%，保证符号完整落在钻石内。
    fn symbol_size(&self) -> f32 {
        match *self {
            Surface::Square(rect) => rect.width().min(rect.height()),
            Surface::Diamond { hw, .. } => hw * 1.25,
        }
    }

    fn bbox(&self) -> egui::Rect {
        match *self {
            Surface::Square(rect) => rect,
            Surface::Diamond { center, hw, hh } => {
                egui::Rect::from_center_size(center, egui::vec2(hw * 2.0, hh * 2.0))
            }
        }
    }

    /// 视口裁切测试：钻石用其外接矩形粗判即可（外扩一格已兜底）。
    fn intersects(&self, clip: egui::Rect) -> bool {
        self.bbox().intersects(clip)
    }

    fn fill(&self, painter: &egui::Painter, color: egui::Color32, stroke: egui::Stroke) {
        match *self {
            Surface::Square(rect) => {
                painter.rect_filled(rect, egui::CornerRadius::ZERO, color);
                if stroke.width > 0.0 {
                    painter.rect_stroke(
                        rect,
                        egui::CornerRadius::ZERO,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
            Surface::Diamond { center, hw, hh } => {
                painter.add(egui::Shape::convex_polygon(
                    diamond_points(center, hw, hh).to_vec(),
                    color,
                    stroke,
                ));
            }
        }
    }

    fn floor(&self, painter: &egui::Painter) {
        match *self {
            Surface::Square(rect) => {
                painter.rect_filled(
                    rect.shrink(rect.width() * 0.08),
                    egui::CornerRadius::same(2),
                    FLOOR,
                );
            }
            Surface::Diamond { .. } => self.fill(painter, FLOOR, FLOOR_EDGE),
        }
    }
}

/// 钻石四顶点（上、右、下、左）：相邻格共享顶点，故四边完整相接无缝。
fn diamond_points(center: egui::Pos2, hw: f32, hh: f32) -> [egui::Pos2; 4] {
    [
        egui::pos2(center.x, center.y - hh),
        egui::pos2(center.x + hw, center.y),
        egui::pos2(center.x, center.y + hh),
        egui::pos2(center.x - hw, center.y),
    ]
}

/// 只画正交视口内的网格细线（等距模式的分隔由钻石描边承担）。
fn draw_grid_lines(
    painter: &egui::Painter,
    area: egui::Rect,
    visible: egui::Rect,
    cell: f32,
    cols: usize,
    rows: usize,
) {
    let first_col = ((visible.left() - area.left()) / cell).floor().max(0.0) as usize;
    let last_col = (((visible.right() - area.left()) / cell).ceil() as usize).min(cols);
    for col in first_col..=last_col {
        let x = area.left() + col as f32 * cell;
        painter.line_segment(
            [
                egui::pos2(x, visible.top()),
                egui::pos2(x, visible.bottom()),
            ],
            GRID_LINE,
        );
    }
    let first_row = ((visible.top() - area.top()) / cell).floor().max(0.0) as usize;
    let last_row = (((visible.bottom() - area.top()) / cell).ceil() as usize).min(rows);
    for row in first_row..=last_row {
        let y = area.top() + row as f32 * cell;
        painter.line_segment(
            [
                egui::pos2(visible.left(), y),
                egui::pos2(visible.right(), y),
            ],
            GRID_LINE,
        );
    }
}

/// 单个地块：不同 `Tile` 用不同几何与颜色区分，特殊地块下垫地面再叠符号。
fn draw_tile(painter: &egui::Painter, surface: Surface, tile: Tile) {
    match tile {
        // 地板：正交留缝圆角方格；等距为满幅钻石并描出完整四边。
        Tile::Floor => surface.floor(painter),
        // 墙：实心填充加深色描边保证边界清晰，内部砖缝线区分于地板。
        Tile::Wall => {
            surface.fill(painter, WALL, WALL_EDGE);
            let joint = egui::Stroke::new(1.0, WALL_JOINT);
            match surface {
                Surface::Square(rect) => {
                    let mid = rect.center().y;
                    painter.line_segment(
                        [egui::pos2(rect.left(), mid), egui::pos2(rect.right(), mid)],
                        joint,
                    );
                    for (ratio, upper) in [(0.5, true), (0.25, false), (0.75, false)] {
                        let x = rect.left() + rect.width() * ratio;
                        let (y0, y1) = if upper {
                            (rect.top(), mid)
                        } else {
                            (mid, rect.bottom())
                        };
                        painter.line_segment([egui::pos2(x, y0), egui::pos2(x, y1)], joint);
                    }
                }
                Surface::Diamond { center, hw, hh } => {
                    // 沿两条对角线的砖缝，与方格砖缝同为内部纹理。
                    painter.line_segment(
                        [
                            egui::pos2(center.x - hw * 0.7, center.y),
                            egui::pos2(center.x + hw * 0.7, center.y),
                        ],
                        joint,
                    );
                    painter.line_segment(
                        [
                            egui::pos2(center.x, center.y - hh * 0.7),
                            egui::pos2(center.x, center.y + hh * 0.7),
                        ],
                        joint,
                    );
                }
            }
        }
        // 特殊地块：先垫地面（等距下满幅钻石），再叠居中符号。
        tile => {
            surface.floor(painter);
            let (c, size) = (surface.center(), surface.symbol_size());
            match tile {
                // 出生点符号：圆环套圆点。
                Tile::Spawn => {
                    painter.circle_filled(c, size * 0.13, SPAWN);
                    painter.circle_stroke(c, size * 0.28, egui::Stroke::new(1.5, SPAWN));
                }
                // 出口符号：右向三角箭头。
                Tile::Exit => {
                    let r = size * 0.26;
                    let cx = c.x - size * 0.05;
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            egui::pos2(cx - r * 0.55, c.y - r),
                            egui::pos2(cx + r * 0.75, c.y),
                            egui::pos2(cx - r * 0.55, c.y + r),
                        ],
                        EXIT,
                        egui::Stroke::NONE,
                    ));
                }
                // 宝箱符号：箱体、盖缝与锁扣圆点。
                Tile::Chest => {
                    let body = egui::Rect::from_min_size(
                        egui::pos2(c.x - size * 0.31, c.y - size * 0.21),
                        egui::vec2(size * 0.62, size * 0.42),
                    );
                    painter.rect_filled(body, egui::CornerRadius::same(2), CHEST_BODY);
                    let seam = body.top() + body.height() * 0.35;
                    painter.line_segment(
                        [
                            egui::pos2(body.left(), seam),
                            egui::pos2(body.right(), seam),
                        ],
                        egui::Stroke::new(1.2, CHEST_SEAM),
                    );
                    painter.circle_filled(egui::pos2(c.x, seam), size * 0.05, CHEST_LOCK);
                }
                // 门符号：拱形门板加门框描边与门把圆点。
                Tile::Door => {
                    let arch = (size * 0.09) as u8;
                    let corner = egui::CornerRadius {
                        nw: arch,
                        ne: arch,
                        sw: 0,
                        se: 0,
                    };
                    let door = egui::Rect::from_min_size(
                        egui::pos2(c.x - size * 0.22, c.y - size * 0.28),
                        egui::vec2(size * 0.44, size * 0.56),
                    );
                    painter.rect_filled(door, corner, DOOR);
                    painter.rect_stroke(
                        door,
                        corner,
                        egui::Stroke::new(1.2, DOOR_FRAME),
                        egui::StrokeKind::Inside,
                    );
                    painter.circle_filled(
                        egui::pos2(door.right() - size * 0.09, c.y),
                        size * 0.05,
                        DOOR_FRAME,
                    );
                }
                Tile::Floor | Tile::Wall => unreachable!(),
            }
        }
    }
}
