//! 按下时锁定控件、操作和画布。拖动只改预览副本，松手交给外层草稿生成一条撤销记录。
use super::*;
use gameplay::hud::pages::Page;

#[derive(Default)]
pub(super) struct Canvas {
    pub(super) resize: bool,
    drag: Option<Drag>,
}
struct Drag {
    page: String,
    widget: String,
    start: [u16; 4],
    area: Rect,
    origin: egui::Pos2,
    resize: bool,
}

fn moved(start: [u16; 4], size: egui::Vec2, delta: egui::Vec2, resize: bool) -> Option<[u16; 4]> {
    if !size.is_finite() || !delta.is_finite() || size.x <= 0. || size.y <= 0. {
        return None;
    }
    let mut out = start;
    for axis in 0..2 {
        let amount = (delta[axis] / size[axis] * 1000.)
            .round()
            .clamp(-1000., 1000.) as i32;
        adjust(&mut out, axis + if resize { 2 } else { 0 }, amount);
    }
    Some(out)
}

pub(super) fn adjust(r: &mut [u16; 4], axis: usize, step: i32) {
    // 数值微调与拖拽共用千分比边界，移动不改变尺寸，缩放固定左上角。
    let min = [0, 0, 80, 40][axis];
    let max = 1000 - i32::from(r[(axis + 2) % 4]);
    r[axis] = (i32::from(r[axis]) + step).clamp(min, max) as u16;
}

impl Drag {
    fn matches(&self, area: Rect, page: &Page, index: usize) -> bool {
        self.page == page.id
            && self.area == area
            && page
                .widgets
                .get(index)
                .is_some_and(|w| w.id == self.widget && w.rect == self.start)
    }
    fn released(&self, events: &[egui::Event]) -> Option<egui::Vec2> {
        // Android 抬指帧常同时收到 PointerGone，不能依赖上一帧缓存的指针位置。
        events.iter().find_map(|e| match e {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => Some(*pos - self.origin),
            _ => None,
        })
    }
}

impl Canvas {
    pub(super) fn cancel(&mut self) {
        self.drag = None;
    }

    pub(super) fn show(
        &mut self,
        u: &mut Ui,
        p: &mut UiProgram,
        index: usize,
        selected: &mut Option<usize>,
        panel: Option<&Panel>,
        i: usize,
    ) {
        let mode = u.allocate_space(vec2(u.available_width(), 48.)).1;
        let w = (mode.width() - 6.) / 2.;
        for (n, key) in ["moveWidget", "resizeWidget"].into_iter().enumerate() {
            if button(
                u,
                rect(mode.left() + (w + 6.) * n as f32, mode.top(), w, 44.),
                key,
                tr(i, key),
                self.resize == (n == 1),
                true,
            ) {
                self.resize = n == 1;
                self.cancel();
            }
        }
        let width = u.available_width();
        let area = u
            .allocate_space(vec2(width, (width * 1.15).clamp(260., 420.)))
            .1;
        let mut preview = p.pages[index].clone();
        let cancelled = u.input(|q| {
            !q.focused
                || q.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Touch {
                            phase: egui::TouchPhase::Cancel,
                            ..
                        } | egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed: true,
                            ..
                        }
                    )
                })
        });
        if cancelled
            || self
                .drag
                .as_ref()
                .is_some_and(|d| selected.is_none_or(|j| !d.matches(area, &preview, j)))
        {
            self.cancel();
        }
        let mut commit = None;
        let mut tracking = false;
        for (j, w) in preview.widgets.iter_mut().enumerate() {
            let frame = hud::page_rect(area, w.rect);
            let id = u.make_persistent_id(("game-widget", &preview.id, &w.id));
            let response = u.interact(frame, id, egui::Sense::click_and_drag());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &w.id));
            if cancelled {
                continue;
            }
            if response.clicked() {
                *selected = Some(j);
            }
            if response.drag_started_by(egui::PointerButton::Primary)
                && let Some(origin) = u.input(|q| q.pointer.press_origin())
            {
                *selected = Some(j);
                self.drag = Some(Drag {
                    page: preview.id.clone(),
                    widget: w.id.clone(),
                    start: w.rect,
                    area,
                    origin,
                    resize: self.resize,
                });
            }
            if let Some(d) = self
                .drag
                .as_ref()
                .filter(|d| d.widget == w.id && *selected == Some(j))
            {
                let stopped = response.drag_stopped();
                let delta = if stopped {
                    let scale = u
                        .ctx()
                        .layer_transform_from_global(u.layer_id())
                        .map_or(1., |m| m.scaling);
                    u.input(|q| d.released(&q.events)).map(|v| v * scale)
                } else {
                    response.total_drag_delta()
                };
                if let Some(mut v) = delta.and_then(|v| moved(d.start, area.size(), v, d.resize)) {
                    if w.kind == gameplay::hud::pages::Kind::List {
                        v[2] = v[2].max(500);
                        v[3] = v[3].max(220);
                    }
                    w.rect = v;
                    if stopped {
                        commit = Some((j, v));
                    }
                }
                tracking = response.dragged() && !stopped;
            }
        }
        if !tracking {
            self.cancel()
        }
        hud::paint_page(u, area, p, &preview, panel, i, false, false);
        if let Some(w) = selected.and_then(|n| preview.widgets.get(n)) {
            let r = hud::page_rect(area, w.rect);
            u.painter().rect_stroke(
                r,
                2,
                Stroke::new(2., hud::color(&p.ink)),
                egui::StrokeKind::Inside,
            );
            if self.resize {
                fill(
                    u,
                    Rect::from_center_size(r.right_bottom() - vec2(4., 4.), vec2(8., 8.)),
                    1,
                    hud::color(&p.ink),
                );
            }
        }
        if let Some((j, v)) = commit {
            p.pages[index].widgets[j].rect = v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clamped_move_and_resize_preserve_opposite_axes() {
        let size = vec2(200., 400.);
        let start = [120, 240, 360, 100];
        assert_eq!(
            moved(start, size, vec2(-10., 20.), false),
            Some([70, 290, 360, 100])
        );
        assert_eq!(
            moved(start, size, vec2(200., -400.), false),
            Some([640, 0, 360, 100])
        );
        assert_eq!(
            moved(start, size, vec2(200., -400.), true),
            Some([120, 240, 880, 40])
        );
        assert_eq!(
            moved(start, size, vec2(-200., 400.), true),
            Some([120, 240, 80, 760])
        );
        assert_eq!(moved(start, size, vec2(f32::NAN, 0.), false), None);
        assert_eq!(moved(start, vec2(0., 400.), size, true), None);
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2};

    fn frame(
        ctx: &egui::Context,
        editor: &mut EditorUi,
        events: Vec<Event>,
        focus: bool,
        width: f32,
    ) {
        let before = editor.current.clone();
        let mut out = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(rect(0., 0., width, 760.)),
                events,
                focused: focus,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|u| {
                    scroll(u, rect(0., 0., width, 660.), "page-gesture", |u| {
                        editor.page_canvas.show(
                            u,
                            editor.current.as_mut().unwrap(),
                            0,
                            &mut editor.widget,
                            None,
                            1,
                        );
                    });
                })
            },
        );
        // 无窗口输入验证，主动释放没有交给渲染器的字体增量。
        out.textures_delta.clear();
        editor.keep(before);
    }

    fn press(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn pointer_drag_commits_once_resize_undo_redo_and_focus_loss_are_isolated() {
        let ctx = egui::Context::default();
        crate::window::apply_theme(&ctx, CopyBook::for_test(1));
        let mut p = UiProgram::default();
        p.pages=serde_json::from_str(r#"[{"id":"bag","title":"行囊","widgets":[{"id":"close","kind":"button","text":"返回","rect":[50,50,500,320],"action":"close"}]}]"#).unwrap();
        let mut e = EditorUi::default();
        e.begin(Some(p.clone()));
        let bounds = |ed: &EditorUi| ed.current.as_ref().unwrap().pages[0].widgets[0].rect;
        let a = pos2(80., 115.);
        let b = a + vec2(32., 20.);
        let c = a + vec2(70., 40.);
        for ev in [
            vec![],
            vec![Event::PointerMoved(a), press(a, true)],
            vec![Event::PointerMoved(b)],
        ] {
            frame(&ctx, &mut e, ev, true, 360.);
        }
        assert_eq!(e.current, Some(p.clone()));
        assert!(e.page_canvas.drag.is_some());
        frame(
            &ctx,
            &mut e,
            vec![press(c, false), Event::PointerGone],
            true,
            360.,
        );
        assert_eq!(bounds(&e), [250, 149, 500, 320]);
        assert_eq!(e.history.len(), 1);
        e.undo();
        assert_eq!(e.current, Some(p));
        e.redo();
        e.page_canvas.resize = true;
        for ev in [
            vec![],
            vec![Event::PointerMoved(c), press(c, true)],
            vec![Event::PointerMoved(c + vec2(20., 10.))],
            vec![press(c + vec2(35., 40.), false), Event::PointerGone],
        ] {
            frame(&ctx, &mut e, ev, true, 360.);
        }
        assert_eq!(bounds(&e), [250, 149, 600, 419]);
        assert_eq!(e.history.len(), 2);
        for (focused, width) in [(false, 360.), (true, 450.)] {
            for ev in [
                vec![],
                vec![Event::PointerMoved(c), press(c, true)],
                vec![Event::PointerMoved(c + vec2(20., 10.))],
            ] {
                frame(&ctx, &mut e, ev, true, 360.);
            }
            frame(
                &ctx,
                &mut e,
                vec![press(c + vec2(30., 30.), false)],
                focused,
                width,
            );
            assert_eq!(bounds(&e), [250, 149, 600, 419]);
            assert_eq!(e.history.len(), 2);
        }
    }
}
