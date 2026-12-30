//! 布局以读数标识绑定。旧作品不写默认布局，避免仅因升级而改变作品摘要。
use super::{
    hud::{Dock, Field, UiProgram},
    hud_meter,
};
use serde::{Deserialize, Deserializer, Serialize};
const INVALID: &str = "PLAY_UI_LAYOUT";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Anchor {
    #[default]
    Inherit,
    Top,
    Bottom,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tile {
    pub field: Field,
    pub dock: Anchor,
    pub wide: bool,
    pub center: bool,
    pub meter: bool,
}
impl Tile {
    pub fn plain(field: Field) -> Self {
        Self {
            field,
            dock: Anchor::Inherit,
            wide: false,
            center: false,
            meter: false,
        }
    }
    pub fn bottom(self, dock: Dock) -> bool {
        match self.dock {
            Anchor::Bottom => true,
            Anchor::Top => false,
            Anchor::Inherit => dock == Dock::Bottom,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Layout {
    pub gap: u8,
    pub landscape_columns: u8,
    pub tiles: Vec<Tile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<super::hud_canvas::Pin>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            gap: 5,
            landscape_columns: 0,
            tiles: Vec::new(),
            pins: Vec::new(),
        }
    }
}
impl Layout {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn tile(&self, field: Field) -> Tile {
        self.tiles
            .iter()
            .find(|t| t.field == field)
            .copied()
            .unwrap_or_else(|| Tile::plain(field))
    }
    // 只保留非默认值，排序用固定字段表，不依赖用户重排的顺序。
    pub fn put(&mut self, t: Tile) {
        self.tiles.retain(|old| old.field != t.field);
        if t != Tile::plain(t.field) {
            self.tiles.push(t);
            self.tiles.sort_by_key(|t| t.field as u8);
        }
    }
    pub fn check(&self, fields: &[Field]) -> Result<()> {
        if !self.valid_pins(fields)
            || self.gap > 12
            || self.landscape_columns > 3
            || self.tiles.len() > fields.len()
            || self
                .tiles
                .windows(2)
                .any(|p| p[0].field as u8 >= p[1].field as u8)
            || self.tiles.iter().any(|t| {
                !fields.contains(&t.field)
                    || *t == Tile::plain(t.field)
                    || (t.meter && !hud_meter::supports(t.field))
            })
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

// 缺省表示保留原值。显式 null 或数组代替对象均拒绝，避免意外重置已有界面。
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Delta {
    #[serde(default, deserialize_with = "present")]
    gap: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    landscape_columns: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    order: Option<Vec<Field>>,
    #[serde(default, deserialize_with = "present")]
    tiles: Option<Vec<Edit>>,
    #[serde(default, deserialize_with = "present")]
    reset: Option<bool>,
}
struct Edit(Edits);
impl<'de> Deserialize<'de> for Edit {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        super::encounter::object(d).map(Self)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edits {
    field: Field,
    #[serde(default, deserialize_with = "present")]
    dock: Option<Anchor>,
    #[serde(default, deserialize_with = "present")]
    wide: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    center: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    meter: Option<bool>,
}

pub(super) fn modify(base: &UiProgram, raw: &str) -> Result<UiProgram> {
    let d: Delta = serde_json::from_str(raw).map_err(|_| INVALID)?;
    let mut p = base.clone();
    if let Some(reset) = d.reset {
        if !reset
            || d.order.is_some()
            || d.gap.is_some()
            || d.landscape_columns.is_some()
            || d.tiles.is_some()
        {
            return Err(INVALID);
        }
        p.layout = Layout::default();
    } else {
        if let Some(order) = d.order {
            if order.len() != p.fields.len() || !p.fields.iter().all(|f| order.contains(f)) {
                return Err(INVALID);
            }
            p.fields = order;
        }
        if let Some(gap) = d.gap {
            p.layout.gap = gap;
        }
        if let Some(n) = d.landscape_columns {
            p.layout.landscape_columns = n;
        }
        if let Some(edits) = d.tiles {
            if edits.is_empty() || edits.len() > p.fields.len() {
                return Err(INVALID);
            }
            for (index, Edit(e)) in edits.iter().enumerate() {
                if !p.fields.contains(&e.field)
                    || edits[..index]
                        .iter()
                        .any(|Edit(prior)| prior.field == e.field)
                    || (e.dock.is_none()
                        && e.wide.is_none()
                        && e.center.is_none()
                        && e.meter.is_none())
                {
                    return Err(INVALID);
                }
                let mut t = p.layout.tile(e.field);
                if let Some(v) = e.dock {
                    t.dock = v
                }
                if let Some(v) = e.wide {
                    t.wide = v
                }
                if let Some(v) = e.center {
                    t.center = v
                }
                if let Some(v) = e.meter {
                    t.meter = v
                }
                p.layout.put(t);
            }
        }
    }
    if p == *base {
        return Err(INVALID);
    }
    p.validate()?;
    Ok(p)
}
