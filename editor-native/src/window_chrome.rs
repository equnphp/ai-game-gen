use crate::map_copy::Copy;
use eframe::egui::{
    self, Color32, CursorIcon, Pos2, Rect, ResizeDirection, Stroke, Ui, ViewportCommand, pos2, vec2,
};

const HEIGHT: f32 = 32.0;
const BUTTON_WIDTH: f32 = 46.0;
const BACKGROUND: Color32 = Color32::from_rgb(248, 250, 253);
const INK: Color32 = Color32::from_rgb(38, 52, 69);
const BORDER: Color32 = Color32::from_rgb(226, 233, 242);
const CLIENT_CHROME: bool = cfg!(any(windows, target_os = "linux"));

// 图集只含定稿中独立的品牌和窗口符号，标题与热区随工程、语言和实际窗口变化。
pub(super) fn load_glyphs(ctx: &egui::Context) -> egui::TextureHandle {
    let pixels = include_bytes!("map_assets/窗口标题栏符号.rgb");
    ctx.load_texture(
        "caption-symbols",
        egui::ColorImage::from_rgb([160, 20], pixels),
        egui::TextureOptions::NEAREST,
    )
}

fn paint_glyph(painter: &egui::Painter, texture: &egui::TextureHandle, index: usize, center: Pos2) {
    let u = index as f32 / 8.;
    let uv = Rect::from_min_max(pos2(u, 0.), pos2(u + 1. / 8., 1.));
    painter.image(
        texture.id(),
        Rect::from_center_size(center, vec2(20., 20.)),
        uv,
        Color32::WHITE,
    );
}

pub(super) fn viewport() -> egui::ViewportBuilder {
    // 标题栏另外占 32 个逻辑点，初始业务区域维持原设计的 1440 × 960。
    let extra = if CLIENT_CHROME { HEIGHT } else { 0.0 };
    egui::ViewportBuilder::default()
        .with_decorations(!CLIENT_CHROME)
        .with_inner_size([1440.0, 960.0 + extra])
        .with_min_inner_size([390.0, 390.0 + extra])
}

pub(super) fn show(ui: &mut Ui, copy: Copy, project: Option<&str>, glyphs: &egui::TextureHandle) {
    let title = project
        .filter(|s| !s.is_empty())
        .map_or_else(|| "GameGen".to_owned(), |name| format!("{name} — GameGen"));
    if ui.input(|i| i.viewport().title.as_deref() != Some(title.as_str())) {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Title(title.clone()));
    }
    let (maximized, fullscreen, focused) = ui.input(|i| {
        let v = i.viewport();
        (
            v.maximized.unwrap_or(false),
            v.fullscreen.unwrap_or(false),
            i.focused,
        )
    });
    // macOS 由系统标题栏承担交通灯、全屏及辅助功能；公共业务工具栏位于其下。
    if !CLIENT_CHROME || fullscreen {
        return;
    }
    let resizing = !maximized && resize_border(ui);
    egui::Panel::top("desktop-window-title")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(BACKGROUND))
        .show(ui, |ui| {
            let (bar, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), egui::Sense::hover());
            let origin = bar.min;
            let drag_area =
                Rect::from_min_max(origin, pos2(bar.right() - BUTTON_WIDTH * 3.0, bar.bottom()));
            let painter = ui.painter().with_clip_rect(drag_area);
            let ink = if focused {
                INK
            } else {
                Color32::from_rgb(154, 164, 180)
            };
            // 设计原倍率用独立切图；缩放时按路径绘制，让斜线和轮廓适应设备像素。
            let native_glyphs = (ui.ctx().pixels_per_point() == 1.).then_some(glyphs);
            if let Some(texture) = native_glyphs {
                paint_glyph(&painter, texture, 0, origin + vec2(20., 16.));
            } else {
                painter.rect_filled(
                    Rect::from_min_size(origin + vec2(12., 8.), vec2(16., 16.)),
                    4,
                    Color32::from_rgb(36, 107, 238),
                );
                let logo = [
                    (16., 17.),
                    (19., 17.),
                    (19., 13.),
                    (23., 13.),
                    (23., 20.),
                    (19., 20.),
                ];
                painter.add(egui::Shape::line(
                    logo.map(|(x, y)| origin + vec2(x, y)).to_vec(),
                    Stroke::new(1.2, Color32::WHITE),
                ));
            }
            let mut caption_font = egui::TextStyle::Body.resolve(ui.style());
            caption_font.size = 12.;
            // 窄窗和长工程名只省略可视标题，系统标题和三个按钮的热区保持完整。
            let mut job = egui::text::LayoutJob::simple_singleline(title, caption_font, ink);
            job.wrap =
                egui::text::TextWrapping::truncate_at_width((drag_area.width() - 44.).max(0.));
            let caption = painter.layout_job(job);
            let text_rect =
                egui::Align2::LEFT_CENTER.anchor_size(origin + vec2(36., 16.), caption.size());
            painter.galley(text_rect.min, caption, ink);
            ui.painter()
                .hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1., BORDER));
            let drag = ui.interact(
                drag_area,
                ui.scope_id().with("drag"),
                egui::Sense::click_and_drag(),
            );
            if drag.double_clicked_by(egui::PointerButton::Primary) {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if !resizing && drag.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let middle = if maximized {
                Control::Restore
            } else {
                Control::Maximize
            };
            for (index, control) in [Control::Minimize, middle, Control::Close]
                .into_iter()
                .enumerate()
            {
                let start = pos2(drag_area.right() + index as f32 * BUTTON_WIDTH, bar.top());
                control.show(
                    ui,
                    Rect::from_min_size(start, vec2(BUTTON_WIDTH, HEIGHT)),
                    ink,
                    copy,
                    native_glyphs,
                );
            }
        });
}

#[derive(Clone, Copy)]
enum Control {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Control {
    fn show(
        self,
        ui: &mut Ui,
        rect: Rect,
        ink: Color32,
        copy: Copy,
        glyphs: Option<&egui::TextureHandle>,
    ) {
        let (key, command) = match self {
            Self::Minimize => ("winMinimize", ViewportCommand::Minimized(true)),
            Self::Maximize => ("winMaximize", ViewportCommand::Maximized(true)),
            Self::Restore => ("winRestore", ViewportCommand::Maximized(false)),
            // 标题栏关闭与系统关闭产生相同事件，由 Editor 检查草稿和进行中的操作。
            Self::Close => ("winClose", ViewportCommand::Close),
        };
        let label = copy.t(key);
        let control_id = if matches!(self, Self::Restore) {
            "winMaximize"
        } else {
            key
        };
        let response = ui.interact(rect, ui.scope_id().with(control_id), egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let painter = ui.painter();
        let mut color = ink;
        let hovered = response.hovered() || response.is_pointer_button_down_on();
        if hovered {
            let fill = if matches!(self, Self::Close) {
                color = Color32::WHITE;
                Color32::from_rgb(196, 43, 28)
            } else {
                BORDER
            };
            painter.rect_filled(rect, 0, fill);
        }
        if response.has_focus() {
            painter.rect_stroke(
                rect.shrink(2.),
                1,
                Stroke::new(1., Color32::from_rgb(36, 107, 238)),
                egui::StrokeKind::Inside,
            );
        }
        let slot = match (self, hovered) {
            (Self::Close, true) => Some(7),
            (Self::Maximize, false) => Some(if ink == INK { 1 } else { 4 }),
            (Self::Restore, false) => Some(if ink == INK { 2 } else { 5 }),
            (Self::Close, false) => Some(if ink == INK { 3 } else { 6 }),
            _ => None,
        };
        if let Some((texture, index)) = glyphs.zip(slot) {
            paint_glyph(painter, texture, index, rect.center());
        } else {
            self.paint_vector(painter, rect.center(), color);
        }
        if response.clicked() {
            ui.ctx().send_viewport_cmd(command);
        }
        response.on_hover_text(label);
    }

    fn paint_vector(self, painter: &egui::Painter, center: Pos2, color: Color32) {
        let p = |x, y| center + vec2(x, y);
        let stroke = Stroke::new(1., color);
        match self {
            Self::Minimize => {
                painter.line_segment([p(-5., 0.5), p(5., 0.5)], stroke);
            }
            Self::Maximize => {
                painter.rect_stroke(
                    Rect::from_min_size(p(-5., -4.5), vec2(9., 9.)),
                    1,
                    stroke,
                    egui::StrokeKind::Middle,
                );
            }
            Self::Restore => {
                painter.add(egui::Shape::line(
                    vec![p(-3., -4.5), p(5., -4.5), p(5., 3.5), p(3., 3.5)],
                    stroke,
                ));
                painter.rect_stroke(
                    Rect::from_min_size(p(-5., -2.5), vec2(8., 8.)),
                    0,
                    stroke,
                    egui::StrokeKind::Middle,
                );
            }
            Self::Close => {
                let cross = Stroke::new(1.1, color);
                painter.line_segment([p(-5., -4.5), p(5., 5.5)], cross);
                painter.line_segment([p(5., -4.5), p(-5., 5.5)], cross);
            }
        }
    }
}

// 无系统边框时仍可从四边和四角调整窗口，普通窗口右上角保留四点的缩放热区。
fn resize_border(ui: &Ui) -> bool {
    let Some(point) = ui.input(|i| i.pointer.hover_pos()) else {
        return false;
    };
    let bounds = ui.ctx().content_rect();
    let Pos2 { x, y } = point;
    if !bounds.contains(point) {
        return false;
    }
    let (left, right) = (x < bounds.left() + 4., x > bounds.right() - 4.);
    let (top, bottom) = (y < bounds.top() + 4., y > bounds.bottom() - 4.);
    if y < bounds.top() + HEIGHT && x >= bounds.right() - 3.0 * BUTTON_WIDTH && !(right && top) {
        return false;
    }
    let (direction, cursor) = match (left, right, top, bottom) {
        (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNwSe),
        (_, true, true, _) => (ResizeDirection::NorthEast, CursorIcon::ResizeNeSw),
        (true, _, _, true) => (ResizeDirection::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeNwSe),
        (true, _, _, _) => (ResizeDirection::West, CursorIcon::ResizeHorizontal),
        (_, true, _, _) => (ResizeDirection::East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (ResizeDirection::North, CursorIcon::ResizeVertical),
        (_, _, _, true) => (ResizeDirection::South, CursorIcon::ResizeVertical),
        _ => return false,
    };
    ui.ctx().set_cursor_icon(cursor);
    if ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
    true
}
