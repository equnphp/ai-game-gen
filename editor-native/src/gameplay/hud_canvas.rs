//! 自由位置按读数绑定。布局使用可移动区间的千分比，换设备只重投影，不回写像素或更改读数。
use super::{
    hud::{Field, UiProgram},
    hud_drag::place,
    hud_tiles::Layout,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub field: Field,
    pub pos: [u16; 3],
}
pub type Area = [f32; 4];
const REFERENCE: Area = [0., 0., 270., 270.];
const HEIGHT: f32 = 44.;

impl UiProgram {
    // 新读数和它的自由位置要一起生效。找不到空位时不改动任何原有读数、宽度或坐标。
    pub(crate) fn try_add_readout(&mut self, field: Field, area: Area) -> bool {
        if self.fields.len() >= 6 || self.fields.contains(&field) {
            return false;
        }
        if !self.layout.pins.is_empty() {
            let Some(pin) = self.layout.vacancy(field, area) else {
                return false;
            };
            self.layout.pins.push(pin);
        }
        self.fields.push(field);
        true
    }
}

impl Layout {
    fn vacancy(&self, field: Field, area: Area) -> Option<Pin> {
        let screens = [
            (REFERENCE, self.pin_rects(REFERENCE, HEIGHT)?),
            (area, self.pin_rects(area, HEIGHT)?),
        ];
        let mut next = self.clone();
        next.pins.push(Pin { field, pos: [0; 3] });
        // 优先使用默认列宽和常用位置。窄空位允许缩到最小宽度，不挤压任何旧组件。
        for width in [470, 200] {
            let mut xs = vec![0, 1000];
            let mut ys = vec![0, 500, 1000];
            for (bounds, rects) in &screens {
                for rect in rects {
                    // 任何可放位置都能向左上收紧到边界或另一块的右/下沿。
                    // 在千分坐标上直接二分投影，避开窄屏最小宽度和浮点贴边误差。
                    for (axis, candidates) in [(0, &mut xs), (1, &mut ys)] {
                        let edge = rect[axis] + rect[axis + 2];
                        let (mut lo, mut hi) = (0u16, 1001u16);
                        while lo < hi {
                            let mid = (lo + hi) / 2;
                            let slot = place(*bounds, [mid, mid, width], HEIGHT)?;
                            if slot[axis] < edge {
                                lo = mid + 1;
                            } else {
                                hi = mid;
                            }
                        }
                        if lo <= 1000 && !candidates.contains(&lo) {
                            candidates.push(lo);
                        }
                    }
                }
            }
            for y in ys {
                for &x in &xs {
                    let pin = Pin {
                        field,
                        pos: [x, y, width],
                    };
                    next.pins[self.pins.len()] = pin;
                    if screens
                        .iter()
                        .all(|(bounds, _)| next.pin_rects(*bounds, HEIGHT).is_some())
                    {
                        return Some(pin);
                    }
                }
            }
        }
        None
    }
    pub fn pin_all(&mut self, fields: &[Field]) {
        self.pins = fields
            .iter()
            .enumerate()
            .map(|(j, &field)| Pin {
                field,
                pos: [
                    if j % 2 == 0 { 0 } else { 1000 },
                    [0, 500, 1000][j / 2],
                    470,
                ],
            })
            .collect();
    }
    pub fn pin_rects(&self, area: Area, height: f32) -> Option<Vec<Area>> {
        if self.pins.is_empty() {
            return None;
        }
        let mut slots: Vec<Area> = Vec::with_capacity(self.pins.len());
        for p in &self.pins {
            let r @ [x, y, w, h] = place(area, p.pos, height)?;
            if slots
                .iter()
                .any(|&[a, b, c, d]| x < a + c && a < x + w && y < b + d && b < y + h)
            {
                return None;
            }
            slots.push(r);
        }
        Some(slots)
    }
    pub fn valid_pins(&self, fields: &[Field]) -> bool {
        self.pins.is_empty()
            || (self.pins.len() == fields.len()
                && fields
                    .iter()
                    .all(|f| self.pins.iter().any(|p| p.field == *f))
                && self.pin_rects(REFERENCE, HEIGHT).is_some())
    }
    pub fn patch_pins(&mut self, fields: &[Field], raw: &str) -> Result<(), &'static str> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Pack {
            pins: Vec<Pin>,
        }
        let bad = "PLAY_UI_LAYOUT";
        let pack: Pack = serde_json::from_str(raw).map_err(|_| bad)?;
        let raw: serde_json::Value = serde_json::from_str(raw).map_err(|_| bad)?;
        if raw["pins"]
            .as_array()
            .is_none_or(|a| a.iter().any(|v| !v.is_object()))
        {
            return Err(bad);
        }
        let mut draft = self.clone();
        if pack.pins.is_empty() {
            draft.pins.clear()
        } else {
            if draft.pins.is_empty() {
                draft.pin_all(fields)
            }
            for (i, pin) in pack.pins.iter().enumerate() {
                if pack.pins[..i].iter().any(|p| p.field == pin.field) {
                    return Err(bad);
                }
                draft
                    .pins
                    .iter_mut()
                    .find(|p| p.field == pin.field)
                    .ok_or(bad)?
                    .pos = pin.pos;
            }
        }
        if draft == *self || !draft.valid_pins(fields) {
            return Err(bad);
        }
        *self = draft;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn add_readout_preserves_custom_pins_and_finds_a_gap_between_rows() {
        let mut p = UiProgram::default();
        p.fields = vec![Field::Title, Field::Genre, Field::Status];
        for (&field, y) in p.fields.iter().zip([0, 500, 1000]) {
            p.layout.pins.push(Pin {
                field,
                pos: [300, y, 1000],
            });
        }
        let before = p.layout.pins.clone();
        let area = [17., -31., 345., 270.];
        assert!(p.try_add_readout(Field::Steps, area));
        assert_eq!(&p.layout.pins[..3], before.as_slice());
        assert_eq!(p.layout.pins[3].field, Field::Steps);
        assert!(p.layout.valid_pins(&p.fields) && p.layout.pin_rects(area, HEIGHT).is_some());
        assert!(p.layout.pins[3].pos[1] > 0 && p.layout.pins[3].pos[1] < 500);
    }

    #[test]
    fn full_canvas_preserves_every_field_and_bands_stay_in_bands() {
        let mut p = UiProgram::default();
        assert!(p.try_add_readout(Field::Title, REFERENCE));
        assert!(p.layout.pins.is_empty());
        p.fields.push(Field::Genre);
        // 每行都占满横向，行间空白不足 44 点，不能为了新增读数切回分区。
        for (&field, y) in p.fields.iter().zip([0, 333, 667, 1000]) {
            p.layout.pins.push(Pin {
                field,
                pos: [0, y, 1000],
            });
        }
        let old = p.clone();
        assert!(p.layout.valid_pins(&p.fields));
        assert!(!p.try_add_readout(Field::Steps, [0., 0., 520., 360.]));
        assert_eq!(p, old);
    }

    #[test]
    fn pins_remain_bound_after_reorder_and_reject_overlaps() {
        let f = [Field::Title, Field::Status, Field::Steps];
        let mut l = Layout::default();
        l.pin_all(&f);
        let prior = l.clone();
        for raw in [
            r#"{"pins":[{"field":"steps","pos":[0,0,470]}]}"#,
            r#"{"pins":[{"field":"title","pos":[9999,50,600]}]}"#,
            r#"{"pins":[{"field":"stamina","pos":[0,950,600]}]}"#,
        ] {
            assert!(l.patch_pins(&f, raw).is_err());
            assert_eq!(l, prior);
        }
        l.patch_pins(&f, r#"{"pins":[{"field":"steps","pos":[600,960,610]}]}"#)
            .unwrap();
        assert!(l.valid_pins(&[f[1], f[0], f[2]]));
        for a in [[0., 0., 270., 260.], [5., 9., 540., 192.]] {
            assert!(l.pin_rects(a, 44.).is_some());
        }
        assert!(l.pin_rects([0., 0., 99., 80.], 44.).is_none());
        l.patch_pins(&f, r#"{"pins":[]}"#).unwrap();
        assert!(l.is_default());
    }
}
