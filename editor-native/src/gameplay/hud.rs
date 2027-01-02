//! 用户作品的原生界面程序。只读取已提交的玩法状态，不把结算值或动作代码交给作者。
#[path = "hud_rules.rs"]
pub(crate) mod conditions;
#[path = "hud_copy.rs"]
pub(crate) mod copy;
#[path = "hud_pages.rs"]
pub(crate) mod pages;
use super::{Frame, Rules, Session, blueprint::Spec};
use serde::{Deserialize, Serialize};
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLAY_UI_INVALID";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    Chapter,
    Title,
    Genre,
    Status,
    Steps,
    Health,
    Failures,
    Pickups,
    Speed,
    Laps,
    Stamina,
    Rank,
    Gates,
    Allies,
    Hostiles,
    ReadyIn,
}
impl Field {
    pub const ALL: [Self; 16] = [
        Self::Chapter,
        Self::Title,
        Self::Genre,
        Self::Status,
        Self::Steps,
        Self::Health,
        Self::Failures,
        Self::Pickups,
        Self::Speed,
        Self::Laps,
        Self::Stamina,
        Self::Rank,
        Self::Gates,
        Self::Allies,
        Self::Hostiles,
        Self::ReadyIn,
    ];
    pub fn accepts(self, s: &Spec) -> bool {
        s.levels().all(|l| match self {
            Self::Health | Self::Allies | Self::Hostiles | Self::ReadyIn => matches!(l.genre, 6 | 7 | 9 | 10 | 11),
            Self::Failures | Self::Pickups => matches!(l.genre, 4 | 5 | 15),
            Self::Speed => matches!(l.genre, 3 | 19),
            Self::Laps | Self::Rank | Self::Gates => l.genre == 19,
            Self::Stamina => l.genre == 2,
            _ => true,
        })
    }
    pub fn read(self, s: &Session, spec: &Spec, stage: usize, i: usize) -> Option<String> {
        let (r, f) = s.active();
        let l = spec.level(stage);
        Some(match (self, r, f) {
            (Self::Chapter, ..) => format!("{:02} / {:02}", stage + 1, spec.chapters.len() + 1),
            (Self::Title, ..) => l.title.clone(),
            (Self::Genre, ..) => super::genre::label(l.genre, i).to_owned(),
            (Self::Status, ..) => s.readout_in(i),
            (Self::Steps, ..) => format!("▶ {}", s.cursor().sequence),
            (Self::Health, Rules::Arena(r), Frame::Arena(s)) => format!(
                "HP {}",
                r.actors
                    .iter()
                    .filter(|a| matches!(a.role, super::arena::Role::Player { .. }))
                    .map(|a| s.bodies.get(&a.id).map(|b| b.hp.to_string()))
                    .collect::<Option<Vec<_>>>()?
                    .join(" + ")
            ),
            // 条件、浮层和自定义页面共用同一组数值，名次与进度额外显示总数。
            (Self::Rank, _, Frame::Road(road)) => {
                let (rank, total) = road.standings()?;
                format!("{} {rank}/{total}", copy::tr(i, "rank"))
            }
            (Self::Gates, Rules::Road(track), Frame::Road(road)) if !track.checkpoints.is_empty() => {
                format!("{} {}/{}", copy::tr(i, "gates"), road.next_gate, track.checkpoints.len())
            }
            (Self::Allies | Self::Hostiles | Self::ReadyIn, Rules::Arena(_), Frame::Arena(_)) => {
                let key = match self {
                    Self::Allies => "allies",
                    Self::Hostiles => "hostiles",
                    _ => "readyInLive",
                };
                format!("{} {}", copy::tr(i, key), self.value(s, stage)?)
            }
            (Self::Failures, _, Frame::Platform(s)) => format!("× {}", s.failures),
            (Self::Pickups, Rules::Platform(r), Frame::Platform(s)) => {
                format!("◆ {} / {}", s.collected.len(), r.pickups)
            }
            (Self::Speed, _, Frame::Road(s)) => format!("{} km/h", i64::from(s.speed) * 216 / 1000),
            (Self::Laps, Rules::Road(r), Frame::Road(s)) if !r.checkpoints.is_empty() => {
                format!("{} {}", super::control_copy::label("圈", i), s.laps)
            }
            (Self::Stamina, Rules::Assembly(r), Frame::Assembly(s)) => format!(
                "{} {} / {}",
                super::control_copy::label("体力", i),
                s.stamina,
                r.stamina
            ),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dock {
    Top,
    Bottom,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiProgram {
    pub title: String,
    pub intro: String,
    pub start: String,
    pub win: String,
    pub lose: String,
    pub surface: String,
    pub ink: String,
    pub accent: String,
    pub dock: Dock,
    pub columns: u8,
    pub size: u8,
    pub corner: u8,
    pub motion: bool,
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<conditions::Rule>,
    #[serde(default, skip_serializing_if = "super::hud_tiles::Layout::is_default")]
    pub layout: super::hud_tiles::Layout,
    #[serde(default, skip_serializing_if = "super::hud_menu::Menu::empty")]
    pub menu: super::hud_menu::Menu,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<pages::Page>,
}
impl Default for UiProgram {
    fn default() -> Self {
        Self {
            title: String::new(),
            intro: String::new(),
            start: String::new(),
            win: String::new(),
            lose: String::new(),
            surface: "#10263B".into(),
            ink: "#F5FAFF".into(),
            accent: "#56E5BE".into(),
            dock: Dock::Top,
            columns: 2,
            size: 15,
            corner: 10,
            motion: true,
            fields: vec![Field::Chapter, Field::Status],
            rules: vec![],
            layout: Default::default(),
            menu: Default::default(),
            pages: Vec::new(),
        }
    }
}
pub(crate) fn contrast(a: &str, b: &str) -> bool {
    match (lum(a), lum(b)) {
        (Ok(a), Ok(b)) => a.max(b) / a.min(b) >= 4.5,
        _ => false,
    }
}
pub fn rgb(v: &str) -> Option<[u8; 3]> {
    if v.len() != 7 || !v.starts_with('#') || !v.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let n = u32::from_str_radix(&v[1..], 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}
fn lum(v: &str) -> Result<f64> {
    let [r, g, b] = rgb(v).ok_or(BAD)?.map(|v| {
        let c = f64::from(v) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    Ok(0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05)
}
impl UiProgram {
    pub fn validate(&self) -> Result<()> {
        self.check_rules(None)?;
        self.layout.check(&self.fields)?;
        self.menu.check()?;
        self.check_pages()?;
        let base = lum(&self.surface)?;
        for c in [&self.ink, &self.accent] {
            let c = lum(c)?;
            if c.max(base) / c.min(base) < 4.5 {
                return Err("PLAY_UI_CONTRAST");
            }
        }
        for (s, max) in [
            (&self.title, 28),
            (&self.start, 12),
            (&self.intro, 88),
            (&self.win, 30),
            (&self.lose, 30),
        ]
        .into_iter()
        .chain(self.rules.iter().map(|r| (&r.text, 24)))
        {
            if s.trim() != s || s.chars().count() > max || s.chars().any(|c| {
                c.is_control()
                    || matches!(c,'<'|'>'|'{'|'}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            }) || s.contains("://") || s.contains(super::blueprint::append::MARK)
                || s.contains(super::blueprint::append::PRIOR)
            {
                return Err(BAD);
            }
        }
        if !(1..=3).contains(&self.columns)
            || !(12..=22).contains(&self.size)
            || self.corner > 20
            || !(1..=6).contains(&self.fields.len())
            || self
                .fields
                .iter()
                .enumerate()
                .any(|(n, f)| self.fields[..n].contains(f))
        {
            return Err(BAD);
        }
        Ok(())
    }
    pub fn check(&self, spec: &Spec) -> Result<()> {
        self.validate()?;
        self.check_rules(Some(spec))?;
        if !self.fields.iter().all(|f| f.accepts(spec)) {
            return Err("PLAY_UI_BINDING");
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_limits() {
        let mut u = UiProgram::default();
        u.validate().unwrap();
        u.accent = u.surface.clone();
        assert!(u.validate().is_err());
        u = UiProgram::default();
        u.fields.push(Field::Chapter);
        assert!(u.validate().is_err());
        assert_eq!(rgb("#12加4"), None);
        u = UiProgram::default();
        u.start = "<script>".into();
        assert!(u.validate().is_err());
    }
}
