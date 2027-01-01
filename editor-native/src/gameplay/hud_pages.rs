//! 游戏内自定义页面与控件。模型只产类型化描述，运行时按固定动作分派，不能执行脚本。
use super::{Field, UiProgram, contrast};
use serde::{Deserialize, Serialize};

pub type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLAY_UI_PAGE_INVALID";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Button,
    Bar,
    Panel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    OpenPage(String),
    Close,
    Resume,
    Menu,
    Help,
    Settings,
    Popup,
    Bag,
    Shop,
}

impl Action {
    /// 菜单负责实际交易和弹窗内容，页面按钮只能引用已经配置的入口。
    pub(crate) fn menu_key(&self) -> Option<&'static str> {
        match self {
            Self::Bag => Some("bag"),
            Self::Shop => Some("shop"),
            Self::Popup => Some("popup"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
}

/// 未设置的样式跟随作品主题。空样式不进旧版正文和历史摘要。
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
}
impl Style {
    fn empty(&self) -> bool {
        *self == Self::default()
    }

    fn check(&self, kind: Kind, program: &UiProgram, bg: &str) -> Result<()> {
        if self.size.is_some_and(|n| !(12..=32).contains(&n))
            || self.corner.is_some_and(|n| n > 20)
            || (matches!(kind, Kind::Panel | Kind::Bar)
                && (self.size.is_some() || self.ink.is_some() || self.align.is_some()))
            || (kind == Kind::Text && self.corner.is_some() && self.fill.is_none())
        {
            return Err(BAD);
        }
        let fill = self.fill.as_deref();
        let ink = self.ink.as_deref();
        let readable = match kind {
            Kind::Text => contrast(fill.unwrap_or(bg), ink.unwrap_or(&program.ink)),
            Kind::Button => contrast(fill.unwrap_or(&program.accent), ink.unwrap_or(bg)),
            Kind::Bar => contrast(bg, fill.unwrap_or(&program.accent)),
            Kind::Panel => fill.is_none_or(|v| super::rgb(v).is_some()),
        };
        if !readable {
            return Err("PLAY_UI_CONTRAST");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub id: String,
    pub kind: Kind,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Field>,
    /// [x, y, 宽, 高]，均为 0..=1000 的页面千分比。
    pub rect: [u16; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    #[serde(default, skip_serializing_if = "Style::empty")]
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    pub widgets: Vec<Widget>,
}

fn id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn text_ok(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.trim() == s
        && s.chars().count() <= max
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | '{' | '}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !s.contains("://")
        && !s.contains(super::super::blueprint::append::MARK)
        && !s.contains(super::super::blueprint::append::PRIOR)
}

impl Widget {
    pub fn check(&self, program: &UiProgram) -> Result<()> {
        if !id_ok(&self.id) {
            return Err(BAD);
        }
        if matches!(self.kind, Kind::Text | Kind::Button) && !text_ok(&self.text, 128) {
            return Err(BAD);
        }
        if !self.text.is_empty() && !text_ok(&self.text, 128) {
            return Err(BAD);
        }
        let [x, y, w, h] = self.rect;
        // 模型可传入任意 u16。先判宽高上界，避免加法溢出使越界矩形通过。
        if !(80..=1000).contains(&w) || !(40..=1000).contains(&h) || x > 1000 - w || y > 1000 - h {
            return Err(BAD);
        }
        match self.kind {
            Kind::Bar => {
                if self.field.is_none() {
                    return Err(BAD);
                }
            }
            Kind::Button => {
                if self.action.is_none() {
                    return Err(BAD);
                }
            }
            Kind::Text | Kind::Panel => {}
        }
        if let Some(field) = self.field
            && !program.fields.contains(&field)
        {
            return Err("PLAY_UI_BINDING");
        }
        if let Some(Action::OpenPage(id)) = &self.action
            && !program.pages.iter().any(|p| &p.id == id)
        {
            return Err(BAD);
        }
        Ok(())
    }
}

impl Page {
    pub fn check(&self, program: &UiProgram) -> Result<()> {
        if !id_ok(&self.id) || !text_ok(&self.title, 40) || self.widgets.len() > 32 {
            return Err(BAD);
        }
        if let Some(bg) = &self.background
            && (!contrast(bg, &program.ink) || !contrast(bg, &program.accent))
        {
            return Err("PLAY_UI_CONTRAST");
        }
        let mut ids = std::collections::BTreeSet::new();
        for w in &self.widgets {
            if !ids.insert(w.id.as_str()) {
                return Err(BAD);
            }
            w.check(program)?;
            w.style.check(
                w.kind,
                program,
                self.background.as_deref().unwrap_or(&program.surface),
            )?;
        }
        Ok(())
    }
}

impl UiProgram {
    /// 旧存档可能包含当时允许的无效动作或无分母的进度条。保留读取能力，
    /// 对话或手改产生的新界面另做可执行性检查，避免升级后整份存档无法打开。
    pub(crate) fn check_edit(&self, spec: &super::Spec) -> Result<()> {
        self.check(spec)?;
        for page in &self.pages {
            for w in &page.widgets {
                if (w.kind != Kind::Button && w.action.is_some())
                    || (matches!(w.kind, Kind::Button | Kind::Panel) && w.field.is_some())
                    || matches!(&w.action, Some(Action::OpenPage(id)) if id == &page.id)
                {
                    return Err(BAD);
                }
                if w.kind == Kind::Bar && !w.field.is_some_and(super::super::hud_meter::supports) {
                    return Err("PLAY_UI_BINDING");
                }
                if let Some(key) = w.action.as_ref().and_then(Action::menu_key)
                    && !self.menu.buttons.iter().any(|b| b.action.key() == key)
                {
                    return Err("PLAY_MENU_INVALID");
                }
            }
        }
        Ok(())
    }
    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }
    pub fn check_pages(&self) -> Result<()> {
        if self.pages.len() > 8 {
            return Err(BAD);
        }
        let mut ids = std::collections::BTreeSet::new();
        for p in &self.pages {
            if !ids.insert(p.id.as_str()) {
                return Err(BAD);
            }
            p.check(self)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page() -> Page {
        Page {
            id: "inventory".into(),
            title: "行囊".into(),
            background: None,
            widgets: vec![Widget {
                id: "close".into(),
                kind: Kind::Button,
                text: "返回".into(),
                field: None,
                rect: [800, 880, 180, 100],
                action: Some(Action::Resume),
                style: Style::default(),
            }],
        }
    }
    #[test]
    fn page_requires_unique_ids_valid_rects_and_bound_actions() {
        let mut u = UiProgram::default();
        u.pages = vec![page()];
        assert!(u.check_pages().is_ok());
        let mut bad = page();
        bad.widgets[0].rect = [900, 900, 200, 200];
        u.pages = vec![bad];
        assert!(u.check_pages().is_err());
        let mut bad = page();
        bad.widgets[0].action = Some(Action::OpenPage("missing".into()));
        u.pages = vec![bad];
        assert!(u.check_pages().is_err());
        let mut bad = page();
        bad.widgets[0].field = Some(Field::Health);
        u.pages = vec![bad];
        assert_eq!(u.check_pages(), Err("PLAY_UI_BINDING"));
    }
    #[test]
    fn new_edits_require_executable_buttons_and_measurable_bars() {
        let spec = crate::gameplay::blueprint::parse(
            r#"{"title":"山海","genre":5,"view":"Side","seed":7,"length":2,"difficulty":1}"#,
        )
        .unwrap();
        let mut p = UiProgram {
            pages: vec![page()],
            ..Default::default()
        };
        p.pages[0].widgets[0].rect = [100, 10, u16::MAX, 80];
        assert_eq!(p.check(&spec), Err(BAD));
        p.pages[0] = page();
        for a in [Action::Popup, Action::Bag, Action::Shop] {
            p.pages[0].widgets[0].action = Some(a);
            assert!(p.check(&spec).is_ok());
            assert_eq!(p.check_edit(&spec), Err("PLAY_MENU_INVALID"));
        }
        p.pages[0].widgets[0].action = Some(Action::OpenPage("inventory".into()));
        assert_eq!(p.check_edit(&spec), Err(BAD));
        let w = &mut p.pages[0].widgets[0];
        w.kind = Kind::Bar;
        w.action = None;
        w.field = Some(Field::Status);
        assert_eq!(p.check_edit(&spec), Err("PLAY_UI_BINDING"));
        p.pages[0].widgets[0].field = Some(Field::Chapter);
        assert!(p.check_edit(&spec).is_ok());
    }
    #[test]
    fn optional_style_roundtrips_and_inherits_the_page_background() {
        let mut p = UiProgram {
            pages: vec![page()],
            ..Default::default()
        };
        assert!(!serde_json::to_string(&p).unwrap().contains("style"));
        p.pages[0].widgets[0].style = Style {
            ink: Some("#FFFFFF".into()),
            fill: Some("#10263B".into()),
            size: Some(30),
            corner: Some(18),
            align: Some(Align::Right),
        };
        p.validate().unwrap();
        let raw = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<UiProgram>(&raw).unwrap(), p);
        p.pages[0].widgets[0].style.size = Some(33);
        assert_eq!(p.validate(), Err(BAD));
        p.pages[0].widgets[0].style.size = None;
        p.pages[0].widgets[0].style.fill = Some("#FFFFFE".into());
        assert_eq!(p.validate(), Err("PLAY_UI_CONTRAST"));
        p.pages[0].widgets[0].style = Style::default();
        p.pages[0].background = Some("#FFFFFF".into());
        assert_eq!(p.validate(), Err("PLAY_UI_CONTRAST"));
    }
    #[test]
    fn page_roundtrip_keeps_actions_and_rejects_unknown_fields() {
        let mut u = UiProgram::default();
        u.pages = vec![page()];
        let raw = serde_json::to_string(&u).unwrap();
        let back: UiProgram = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.pages, u.pages);
        let mut value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        value["pages"][0]["widgets"][0]["onClick"] = serde_json::json!("run");
        assert!(serde_json::from_value::<UiProgram>(value).is_err());
    }
}
