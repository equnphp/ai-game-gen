//! 字符布局和两种投影使用同一份已解析的格子与选区。

use crate::text_map::{ExitRoute, Preview, Tile};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};

const BORDER: Color32 = Color32::from_rgb(226, 233, 242);
const BLUE: Color32 = Color32::from_rgb(36, 107, 238);
const ROUTE_DASH: Color32 = Color32::from_rgb(157, 100, 29);

pub(super) fn active_exit(preview: &Preview) -> Option<&ExitRoute> {
    let (col, row) = preview.active_exit?;
    // 出口索引按原文行列排列，绘制和诊断共用同一个目标结果。
    let index = preview
        .exits
        .binary_search_by_key(&(row, col), |exit| (exit.cell.1, exit.cell.0))
        .ok()?;
    preview.exits.get(index)
}

pub(super) fn exit_color(route: &str) -> Color32 {
    match route {
        "route_static" => Color32::from_rgb(22, 129, 107),
        "route_conditional" => Color32::from_rgb(183, 121, 31),
        "route_closed" => Color32::from_rgb(216, 76, 98),
        _ => Color32::from_rgb(106, 123, 147),
    }
}

pub(super) fn grid(
    ui: &mut egui::Ui,
    canvas: Rect,
    preview: &mut Preview,
    selected: &mut Option<(usize, usize)>,
    isometric: bool,
    editable: bool,
    mut play: Option<&mut crate::map_workspace::map_walk::Play>,
) {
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
    let Some(first_row) = preview.rows.first() else {
        return;
    };
    let cols = first_row.len();
    let rows = preview.rows.len();
    let viewport = Rect::from_min_max(
        canvas.min + vec2(16.0, 17.0),
        canvas.max - vec2(16.0, if canvas.height() < 280.0 { 29.0 } else { 49.0 }),
    );
    if !viewport.is_positive() {
        return;
    }
    let projection = if isometric {
        let size = (cols + rows) as f32;
        let half = (viewport.width() / size).min(viewport.height() * 2.0 / size);
        let width = half * size;
        Projection {
            origin: pos2(
                viewport.center().x - width / 2.0 + rows as f32 * half,
                viewport.top() + half / 2.0,
            ),
            cell: half,
            isometric,
        }
    } else {
        let cell = (viewport.width() / cols as f32).min(viewport.height() / rows as f32);
        Projection {
            origin: pos2(
                viewport.center().x - (cols as f32 - 1.0) * cell / 2.0,
                viewport.top() + cell / 2.0,
            ),
            cell,
            isometric,
        }
    };
    if editable {
        let response = ui.interact(
            viewport,
            ui.scope_id().with("map_cells"),
            egui::Sense::click(),
        );
        if response.clicked()
            && let Some(cell) = response
                .interact_pointer_pos()
                .and_then(|pos| projection.hit(pos))
            && cell.0 < cols
            && cell.1 < rows
        {
            if let Some(w) = play.as_deref_mut() {
                w.click(cell)
            } else {
                *selected = Some(cell);
                // 先更新目标再绘制。普通格仍可选中，底层会保留正在查看的出口。
                preview.select_exit(cell);
            }
        }
    }
    if let Some(play) = play.as_deref_mut() {
        let active = editable && ui.input(|i| i.focused);
        let dt = ui.input(|i| i.unstable_dt);
        if active && dt < 0.3 {
            play.step(dt.min(0.1));
        }
        if active && !play.actor.remaining().is_empty() {
            ui.ctx().request_repaint();
        }
    }
    let unlocked = play.as_ref().is_some_and(|p| p.actor.has_key());
    for (y, row) in preview.rows.iter().enumerate() {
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
            if unlocked && matches!(tile, Tile::Key | Tile::Door) {
                continue;
            }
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
    if let Some(play) = play {
        let (from, to, t) = play.actor.segment();
        let at = projection
            .center(from.0, from.1)
            .lerp(projection.center(to.0, to.1), t);
        let mut route = vec![at];
        route.extend(
            play.actor
                .remaining()
                .iter()
                .map(|&(x, y)| projection.center(x, y)),
        );
        if route.len() > 1 {
            painter.add(egui::Shape::line(route, Stroke::new(2.0, BLUE)));
        }
        painter.circle_filled(at, 7., BLUE);
        painter.circle_stroke(at, 7., Stroke::new(2., Color32::WHITE));
        painter.circle_filled(at - vec2(0., 2.), 2., Color32::WHITE);
        return;
    }
    let route: Vec<_> = preview
        .path
        .iter()
        .map(|&(x, y)| projection.center(x, y))
        .collect();
    let target = if preview.exits.len() > 1 {
        active_exit(preview)
    } else {
        None
    };
    if route.len() > 1 {
        if target.is_some_and(|exit| exit.route == "route_static") {
            painter.add(egui::Shape::line(
                route,
                Stroke::new(3.0, exit_color("route_static")),
            ));
        } else {
            painter.extend(egui::Shape::dashed_line(
                &route,
                Stroke::new(3.0, ROUTE_DASH),
                5.0,
                4.0,
            ));
        }
    }
    if let Some(exit) = target {
        painter.circle_stroke(
            projection.center(exit.cell.0, exit.cell.1),
            projection.cell * if isometric { 0.35 } else { 0.42 },
            Stroke::new(1.5, exit_color(exit.route)),
        );
    }
    if let Some((x, y)) = selected.filter(|&(x, y)| x < cols && y < rows) {
        projection.shape(
            &painter,
            projection.center(x, y),
            projection.cell * 0.05,
            Color32::TRANSPARENT,
            Stroke::new(2.0, BLUE),
        );
    }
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
