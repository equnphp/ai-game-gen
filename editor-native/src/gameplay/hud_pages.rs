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
        if w < 80 || h < 40 || x > 1000 || y > 1000 || x + w > 1000 || y + h > 1000 {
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
        }
        Ok(())
    }
}

impl UiProgram {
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
