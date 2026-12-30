//! 草稿拖动只在松手时提交一个撤销步骤；取消、失焦、尺寸变化或交叠均保留旧位置。
use super::*;
use gameplay::hud_drag::{move_by, place};
#[derive(Clone, Copy)]
pub(super) struct Drag {
    field: Field,
    area: [f32; 4],
    pos: [u16; 3],
    origin: egui::Pos2,
    button: egui::PointerButton,
}

impl Drag {
    // 松手帧不再提供 total_drag_delta。用真实释放事件结算最后一段位移，
    // 即使同帧紧随 PointerGone 也不回退到上一帧的预览位置。
    fn released(&self, events: &[egui::Event], scale: f32) -> Option<egui::Vec2> {
        events.iter().find_map(|e| match e {
            egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                ..
            } if *button == self.button => Some((*pos - self.origin) * scale),
            _ => None,
        })
    }
}

pub(super) fn canvas(
    u: &mut Ui,
    area: Rect,
    p: &mut UiProgram,
    drag: &mut Option<Drag>,
    panel: &Panel,
    s: &Spec,
    i: usize,
    enabled: bool,
) {
    let base = [area.left(), area.top(), area.width(), area.height()];
    let stage = panel.chapter_index();
    let Some(slots) = p.layout.pin_rects(base, 44.) else {
        *drag = None;
        center(u, area, tr(i, "noRoom"), 14., true, AMBER);
        return;
    };
    let cancelled = u.input(|q| {
        !q.focused
            || q.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Touch {
                        phase: egui::TouchPhase::Cancel,
                        ..
                    }
                )
            })
    });
    if cancelled || !enabled || drag.is_some_and(|d| d.area != base) {
        *drag = None;
    }
    let mut update = None;
    for (n, (pin, [x, y, w, h])) in p.layout.pins.iter().zip(slots).enumerate() {
        let tile = p.layout.tile(pin.field);
        let value = tile.field.read(&panel.session, s, stage, i);
        let meter = tile
            .meter
            .then(|| gameplay::hud_meter::read(tile.field, &panel.session, s, stage))
            .flatten();
        let mut frame = rect(x, y, w, h);
        if enabled && !cancelled {
            let res = u.interact(
                frame,
                u.make_persistent_id(("free-hud", pin.field as u8)),
                egui::Sense::drag(),
            );
            if res.drag_started() {
                use egui::PointerButton::{Extra1, Extra2, Middle, Primary, Secondary};
                let button = [Primary, Secondary, Middle, Extra1, Extra2]
                    .into_iter()
                    .find(|&button| res.drag_started_by(button));
                *drag =
                    button
                        .zip(u.input(|q| q.pointer.press_origin()))
                        .map(|(button, origin)| Drag {
                            field: pin.field,
                            area: base,
                            pos: pin.pos,
                            origin,
                            button,
                        });
            }
            if let Some(d) = drag
                .as_mut()
                .filter(|d| d.field == pin.field && pin.pos == d.pos)
            {
                let delta = if res.drag_stopped() {
                    let scale = u
                        .ctx()
                        .layer_transform_from_global(u.layer_id())
                        .map_or(1., |m| m.scaling);
                    u.input(|q| d.released(&q.events, scale))
                } else {
                    res.total_drag_delta()
                };
                let moved = delta.and_then(|v| move_by(base, d.pos, 44., [v.x, v.y]));
                if let Some(pos) = moved
                    && let Some([a, b, c, h]) = place(base, pos, 44.)
                {
                    frame = rect(a, b, c, h);
                    let mut candidate = p.layout.clone();
                    candidate.pins[n].pos = pos;
                    let valid =
                        candidate.valid_pins(&p.fields) && candidate.pin_rects(base, 44.).is_some();
                    fill(
                        u,
                        frame.expand(2.),
                        p.corner,
                        if valid { LINK } else { AMBER },
                    );
                    if res.drag_stopped() && valid {
                        update = Some(candidate)
                    }
                }
                if res.drag_stopped() || !res.dragged() {
                    *drag = None
                }
            }
        }
        hud::draw_tile(u, frame, p, tile, value.as_deref(), meter, p.size as f32);
    }
    if let Some(v) = update {
        p.layout = v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_uses_last_event_not_previous_move_and_checks_the_final_drop() {
        use egui::{Event, PointerButton, pos2};
        let mut p = UiProgram::default();
        p.layout.pin_all(&p.fields);
        let d = Drag {
            field: p.fields[0],
            area: [0., 0., 270., 270.],
            pos: p.layout.pins[0].pos,
            origin: pos2(20., 10.),
            button: PointerButton::Primary,
        };
        let release = |button| Event::PointerButton {
            pos: pos2(320., 10.),
            button,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        let other = release(PointerButton::Secondary);
        assert!(d.released(&[other, Event::PointerGone], 1.).is_none());
        let events = [
            Event::PointerMoved(pos2(22., 10.)),
            release(PointerButton::Primary),
            Event::PointerGone,
        ];
        let delta = d.released(&events, 0.5).unwrap();
        assert_eq!([delta.x, delta.y], [150., 0.]);
        let mut candidate = p.layout.clone();
        candidate.pins[0].pos = move_by(d.area, d.pos, 44., [delta.x, delta.y]).unwrap();
        assert!(!candidate.valid_pins(&p.fields));
        assert_eq!(p.layout.pins[0].pos, [0, 0, 470]);
    }
}
