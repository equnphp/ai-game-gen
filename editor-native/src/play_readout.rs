//! 游戏内数值反馈只读已提交的会话，缺失读数、切换绑定和恢复旧进度不能触发动画。
use super::*;

#[derive(Default)]
pub(super) struct Signals {
    identity: Option<(Uuid, usize, Vec<Field>)>,
    sequence: u32,
    events: Vec<(Field, u32, Option<f64>)>,
}

impl Signals {
    fn sample(
        &mut self,
        cursor: gameplay::Cursor,
        stage: usize,
        fields: &[Field],
        field: Field,
        value: Option<u32>,
        time: f64,
    ) -> Option<f32> {
        if !time.is_finite() || !fields.contains(&field) {
            return None;
        }
        if self.identity.as_ref().is_none_or(|(run, scene, bindings)| {
            *run != cursor.run || *scene != stage || bindings != fields
        }) || self.sequence > cursor.sequence
        {
            self.events.clear();
            self.identity = Some((cursor.run, stage, fields.to_vec()));
        }
        self.sequence = cursor.sequence;
        let Some(value) = value else {
            self.events.retain(|e| e.0 != field);
            return None;
        };
        let Some((_, old, started)) = self.events.iter_mut().find(|e| e.0 == field) else {
            self.events.push((field, value, None));
            return None;
        };
        // 冷却每步递减，只有开始或恢复可用才提示。时钟和车速不能导致整屏持续闪烁。
        if *old != value && (field != Field::ReadyIn || (*old == 0) != (value == 0)) {
            *started = Some(time);
        }
        *old = value;
        let elapsed = time - (*started)?;
        if !(0.0..0.32).contains(&elapsed) {
            *started = None;
            return None;
        }
        let t = (elapsed / 0.32) as f32;
        Some((1. - t).powi(2))
    }
}

impl State {
    pub(super) fn feedback(
        &self,
        ui: &Ui,
        s: &Session,
        stage: usize,
        field: Field,
        p: &UiProgram,
        r: Rect,
    ) {
        if !p.motion || self.still || self.page != Page::Game {
            self.signals.take();
            return;
        }
        if !matches!(
            field,
            Field::Health
                | Field::Gates
                | Field::Laps
                | Field::Rank
                | Field::ReadyIn
                | Field::Allies
                | Field::Hostiles
                | Field::Pickups
                | Field::Failures
        ) {
            return;
        }
        let strength = self.signals.borrow_mut().sample(
            s.cursor(),
            stage,
            &p.fields,
            field,
            field.value(s, stage),
            ui.input(|v| v.time),
        );
        if let Some(amount) = strength {
            // 仅沿组件内缘绘制，命中区、真实条值与正文均保持不变。
            ui.painter().with_clip_rect(r).rect_stroke(
                r,
                p.corner,
                Stroke::new(1. + 1.6 * amount, color(&p.accent).gamma_multiply(amount)),
                egui::StrokeKind::Inside,
            );
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn slot_width(ui: &Ui, p: &UiProgram, i: usize) -> f32 {
    p.fields
        .iter()
        .filter(|&&field| !p.layout.tile(field).wide)
        .map(|&field| {
            let (key, digits) = match field {
                Field::ReadyIn => ("readyInLive", "888"),
                Field::Allies => ("allies", "88"),
                Field::Hostiles => ("hostiles", "88"),
                Field::Rank => ("rank", "8/8"),
                Field::Gates => ("gates", "88/88"),
                _ => return 72.,
            };
            ui.painter()
                .layout_no_wrap(format!("{} {digits}", tr(i, key)), font(11., true), INK)
                .size()
                .x
                .ceil()
                + 25.
        })
        .fold(72., f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn events_ignore_first_read_missing_or_rebound_fields_and_cooldown_ticks() {
        let mut state = Signals::default();
        let f = Field::ReadyIn;
        let mut read = |seq, stage, value, time| {
            state.sample(
                gameplay::Cursor {
                    run: Uuid::from_u128(9),
                    sequence: seq,
                },
                stage,
                &[f],
                f,
                value,
                time,
            )
        };
        assert_eq!(read(1, 0, Some(0), 0.), None);
        assert_eq!(read(2, 0, Some(60), 1.), Some(1.));
        let next = read(3, 0, Some(59), 1.16).unwrap();
        assert!((next - 0.25).abs() < 0.001);
        assert_eq!(read(4, 0, Some(58), 1.34), None);
        assert_eq!(read(63, 0, Some(0), 2.), Some(1.));
        assert_eq!(read(64, 0, None, 2.1), None);
        assert_eq!(read(65, 0, Some(30), 2.2), None);
        assert_eq!(read(66, 1, Some(0), 2.3), None);
        assert_eq!(read(1, 1, Some(9), 2.4), None);
        let cursor = gameplay::Cursor {
            run: Uuid::from_u128(9),
            sequence: 2,
        };
        assert_eq!(
            state.sample(cursor, 1, &[Field::Rank, f], f, Some(0), 2.5),
            None
        );
    }
}
