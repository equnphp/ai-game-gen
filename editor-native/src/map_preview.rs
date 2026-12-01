//! 字符布局和两种投影使用同一份已解析的格子与选区。

use crate::text_map::{Preview, Tile};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};

const BORDER: Color32 = Color32::from_rgb(226, 233, 242);
const BLUE: Color32 = Color32::from_rgb(36, 107, 238);

pub fn grid(
    ui: &mut egui::Ui,
    canvas: Rect,
    preview: &Preview,
    selected: Option<(usize, usize)>,
    isometric: bool,
) -> Option<(usize, usize)> {
    let painter = ui
        .painter()
        .with_clip_rect(canvas.intersect(ui.clip_rect()));
    painter.rect(
        canvas,
        10,
        Color32::from_rgb(237, 244, 247),
        Stroke::new(1.0, BORDER),
        StrokeKind::Inside,
    );
    let rows = &preview.rows;
    let cols = rows.first()?.len();
    let viewport = Rect::from_min_max(canvas.min + vec2(16.0, 17.0), canvas.max - vec2(16.0, 33.0));
    if !viewport.is_positive() {
        return None;
    }
    let projection = if isometric {
        let size = (cols + rows.len()) as f32;
        let half = (viewport.width() / size).min(viewport.height() * 2.0 / size);
        let width = half * size;
        Projection {
            origin: pos2(
                viewport.center().x - width / 2.0 + rows.len() as f32 * half,
                viewport.top() + half / 2.0,
            ),
            cell: half,
            isometric,
        }
    } else {
        let cell = (viewport.width() / cols as f32).min(viewport.height() / rows.len() as f32);
        Projection {
            origin: pos2(
                viewport.center().x - (cols as f32 - 1.0) * cell / 2.0,
                viewport.top() + cell / 2.0,
            ),
            cell,
            isometric,
        }
    };
    for (y, row) in rows.iter().enumerate() {
        for (x, &tile) in row.iter().enumerate() {
            let center = projection.center(x, y);
            if !viewport.contains(center) {
                continue;
            }
            let floor = if tile == Tile::Wall {
                Color32::from_rgb(141, 171, 171)
            } else {
                Color32::from_rgb(217, 234, 224)
            };
            projection.shape(&painter, center, 0.0, floor, Stroke::NONE);
            let Some((symbol, color)) = marker(tile) else {
                continue;
            };
            let radius = projection.cell * if isometric { 0.29 } else { 0.35 };
            painter.circle_filled(center, radius, color);
            if radius >= 4.5 {
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    symbol,
                    FontId::proportional((radius * 1.12).min(13.0)),
                    Color32::WHITE,
                );
            }
        }
    }
    let route: Vec<_> = preview
        .path
        .iter()
        .map(|&(x, y)| projection.center(x, y))
        .collect();
    if route.len() > 1 {
        let stroke = Stroke::new(3.0, Color32::from_rgb(157, 100, 29));
        painter.extend(egui::Shape::dashed_line(&route, stroke, 5.0, 4.0));
    }
    if let Some((x, y)) = selected.filter(|&(x, y)| rows.get(y).is_some_and(|row| x < row.len())) {
        projection.shape(
            &painter,
            projection.center(x, y),
            projection.cell * 0.05,
            Color32::TRANSPARENT,
            Stroke::new(2.0, BLUE),
        );
    }
    let response = ui.interact(
        viewport,
        ui.scope_id().with("map_cells"),
        egui::Sense::click(),
    );
    let clicked = response
        .interact_pointer_pos()
        .filter(|_| response.clicked())?;
    let (x, y) = projection.hit(clicked)?;
    rows.get(y)?.get(x)?;
    Some((x, y))
}

fn marker(tile: Tile) -> Option<(&'static str, Color32)> {
    let (label, rgb) = match tile {
        Tile::Spawn => ("S", [36, 107, 238]),
        Tile::Exit => ("E", [22, 129, 107]),
        Tile::Chest => ("C", [182, 138, 69]),
        Tile::Key => ("K", [121, 102, 197]),
        Tile::Door => ("D", [157, 100, 29]),
        _ => return None,
    };
    Some((label, Color32::from_rgb(rgb[0], rgb[1], rgb[2])))
}

struct Projection {
    origin: Pos2,
    cell: f32,
    isometric: bool,
}

impl Projection {
    fn center(&self, x: usize, y: usize) -> Pos2 {
        let (x, y) = (x as f32, y as f32);
        self.origin
            + if self.isometric {
                vec2((x - y) * self.cell, (x + y) * self.cell * 0.5)
            } else {
                vec2(x * self.cell, y * self.cell)
            }
    }

    fn hit(&self, pos: Pos2) -> Option<(usize, usize)> {
        let d = (pos - self.origin) / self.cell;
        let (x, y) = if self.isometric {
            (d.x * 0.5 + d.y, d.y - d.x * 0.5)
        } else {
            (d.x, d.y)
        };
        let (x, y) = ((x + 0.5).floor(), (y + 0.5).floor());
        (x >= 0.0 && y >= 0.0).then_some((x as usize, y as usize))
    }

    fn shape(
        &self,
        painter: &egui::Painter,
        center: Pos2,
        outset: f32,
        color: Color32,
        stroke: Stroke,
    ) {
        if self.isometric {
            let x = self.cell + outset;
            let y = x * 0.5;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center - vec2(0.0, y),
                    center + vec2(x, 0.0),
                    center + vec2(0.0, y),
                    center - vec2(x, 0.0),
                ],
                color,
                stroke,
            ));
        } else {
            let rect =
                Rect::from_center_size(center, vec2(self.cell, self.cell)).expand(outset - 0.5);
            painter.rect(rect, 2, color, stroke, StrokeKind::Outside);
        }
    }
}
