//! 玩家菜单仅分派固定动作，货币和库存由本地商店核算，不接受脚本、链接或外部支付。
use super::blueprint::append::{MARK, PRIOR};
use serde::{Deserialize, Serialize};
pub type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "PLAY_MENU_INVALID";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Help,
    Settings,
    Popup,
    Bag,
    Shop,
}
impl Target {
    pub const ALL: [Self; 5] = [
        Self::Popup,
        Self::Bag,
        Self::Shop,
        Self::Help,
        Self::Settings,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Popup => "popup",
            Self::Bag => "bag",
            Self::Shop => "shop",
            Self::Help => "help",
            Self::Settings => "settings",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub label: String,
    pub action: Target,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: u16,
    pub name: String,
    pub price: u16,
    pub stock: u16,
}
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    pub buttons: Vec<Button>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "zero")]
    pub coins: u32,
}
fn zero(v: &u32) -> bool {
    *v == 0
}
fn valid(v: &str, limit: usize) -> bool {
    !v.is_empty()
        && v.trim() == v
        && v.chars().count() <= limit
        && !v.contains(MARK)
        && !v.contains(PRIOR)
        && !v.contains("://")
        && !v.chars().any(|c| {
            c.is_control()
                || matches!(c,'<'|'>'|'{'|'}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}
impl Menu {
    pub fn empty(&self) -> bool {
        self.buttons.is_empty() && self.items.is_empty() && self.coins == 0
    }
    pub fn check(&self) -> Result<()> {
        if self.buttons.len() > 8 || self.items.len() > 12 || self.coins > 99999 {
            return Err(INVALID);
        }
        for (n, b) in self.buttons.iter().enumerate() {
            if !valid(&b.label, 16)
                || (if b.action == Target::Popup {
                    !valid(&b.body, 128)
                } else {
                    !b.body.is_empty()
                })
                || self.buttons[..n].iter().any(|old| {
                    old.label == b.label || (b.action != Target::Popup && old.action == b.action)
                })
            {
                return Err(INVALID);
            }
        }
        let has = |t| self.buttons.iter().any(|b| b.action == t);
        // 每个商品都需要能在背包中查看。背包也可独立展示实际关卡道具。
        if has(Target::Shop) != !self.items.is_empty()
            || (has(Target::Shop) && !has(Target::Bag))
            || (self.items.is_empty() && self.coins != 0)
        {
            return Err(INVALID);
        }
        for (i, v) in self.items.iter().enumerate() {
            if v.id == 0
                || !valid(&v.name, 20)
                || v.price == 0
                || !(1..=99).contains(&v.stock)
                || self.items[..i]
                    .iter()
                    .any(|old| old.id == v.id || old.name == v.name)
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }
    pub fn apply(&self, raw: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Changes {
            #[serde(default, deserialize_with = "some")]
            buttons: Option<Vec<Button>>,
            #[serde(default, deserialize_with = "some")]
            items: Option<Vec<Item>>,
            #[serde(default, deserialize_with = "some")]
            coins: Option<u32>,
        }
        fn some<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
            d: D,
        ) -> std::result::Result<Option<T>, D::Error> {
            T::deserialize(d).map(Some)
        }
        // 仅允许命名字段。序列式反序列化会使错误顺序的模型回复被误认为合法按钮。
        let v: serde_json::Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
        if !v.is_object()
            || ["buttons", "items"]
                .iter()
                .filter_map(|k| v.get(k))
                .any(|a| {
                    a.as_array()
                        .is_none_or(|a| a.iter().any(|i| !i.is_object()))
                })
        {
            return Err(INVALID);
        }
        let d: Changes = serde_json::from_str(raw).map_err(|_| INVALID)?;
        let mut next = self.clone();
        if let Some(v) = d.buttons {
            next.buttons = v
        }
        if let Some(v) = d.items {
            next.items = v
        }
        if let Some(v) = d.coins {
            next.coins = v
        }
        next.check()?;
        if &next == self {
            return Err(INVALID);
        }
        Ok(next)
    }
    pub fn item(&self, id: u16) -> Result<&Item> {
        self.items.iter().find(|it| it.id == id).ok_or(INVALID)
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Trade {
    Buy(u16),
    Sell(u16),
}
impl Trade {
    pub fn id(self) -> u16 {
        match self {
            Self::Buy(id) | Self::Sell(id) => id,
        }
    }
}

// 交易入口和恢复账本共用同一上限。最后一笔后仍可打开背包和查看余额。
pub(crate) const MAX_TRADES: u64 = 4096;
/// 钱包由已提交的交易重放得出，余额、数量和余货均不由界面提交。无真实支付通道。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallet {
    pub balance: u32,
    owned: std::collections::BTreeMap<u16, u16>,
    pub revision: u64,
}
impl Wallet {
    pub fn new(m: &Menu) -> Self {
        Self {
            balance: m.coins,
            owned: Default::default(),
            revision: 0,
        }
    }
    pub fn count(&self, id: u16) -> u16 {
        self.owned.get(&id).copied().unwrap_or(0)
    }
    pub fn next(&self, m: &Menu, t: Trade) -> Result<Self> {
        if self.revision >= MAX_TRADES {
            return Err("tradeLimit");
        }
        let id = t.id();
        let item = m.item(id)?;
        let mut out = self.clone();
        let n = self.count(id);
        match t {
            Trade::Buy(_) => {
                if n >= item.stock {
                    return Err("stockEmpty");
                }
                out.balance = self
                    .balance
                    .checked_sub(u32::from(item.price))
                    .ok_or("noCoins")?;
                out.owned.insert(id, n + 1);
            }
            Trade::Sell(_) => {
                if n == 0 {
                    return Err("bagEmpty");
                }
                out.balance = self
                    .balance
                    .checked_add(u32::from(item.price / 2))
                    .ok_or(INVALID)?;
                if n == 1 {
                    out.owned.remove(&id);
                } else {
                    out.owned.insert(id, n - 1);
                }
            }
        }
        out.revision = self.revision.checked_add(1).ok_or(INVALID)?;
        Ok(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    pub const STORE: &str = r#"{"buttons":[{"label":"货栈","action":"shop"},{"label":"行囊","action":"bag"},{"label":"启程须知","action":"popup","body":"守住山谷。"}],"coins":12,"items":[{"id":7,"name":"灯","price":7,"stock":2},{"id":8,"name":"纸","price":2,"stock":1}]}"#;
    #[test]
    fn trades_reject_stale_input_and_never_issue_negative_units() {
        let m = Menu::default().apply(STORE).unwrap();
        let base = Wallet::new(&m);
        let w = base.next(&m, Trade::Buy(7)).unwrap();
        assert_eq!((w.balance, w.count(7), w.revision), (5, 1, 1));
        assert_eq!(w.next(&m, Trade::Buy(7)), Err("noCoins"));
        assert_eq!(w.next(&m, Trade::Sell(8)), Err("bagEmpty"));
        let w = w.next(&m, Trade::Buy(8)).unwrap();
        assert_eq!(w.next(&m, Trade::Buy(8)), Err("stockEmpty"));
        let w = w.next(&m, Trade::Sell(7)).unwrap();
        assert_eq!((w.balance, w.count(7), w.count(8)), (6, 0, 1));
        assert_eq!((base.balance, base.count(7)), (12, 0));
        assert!(w.next(&m, Trade::Buy(99)).is_err());
        let mut near = base.clone();
        near.revision = MAX_TRADES - 1;
        let full = near.next(&m, Trade::Buy(8)).unwrap();
        assert_eq!(full.revision, MAX_TRADES);
        assert_eq!(full.next(&m, Trade::Sell(8)), Err("tradeLimit"));
        assert_eq!(full.next(&m, Trade::Buy(7)), Err("tradeLimit"));
        assert_eq!((full.balance, full.count(8)), (10, 1));
    }
    #[test]
    fn typed_routes_reject_hidden_actions_and_invalid_store() {
        for raw in [
            r#"{"buttons":[{"label":"开","action":"execute"}]}"#,
            r#"{"buttons":[{"label":"开","action":"popup"}]}"#,
            r#"{"buttons":[{"label":"开","action":"popup","body":"https://invalid"}]}"#,
            r#"{"buttons":[{"label":"开","action":"bag","body":"test"}]}"#,
            r#"{"buttons":[{"label":"商店","action":"shop"}]}"#,
            r#"{"buttons":[{"label":"一","action":"bag"},{"label":"二","action":"bag"}]}"#,
            r#"{"buttons":[["开","help"]]}"#,
            r#"{"buttons":null}"#,
            r#"{"coins":3,"coins":2}"#,
            r#"{"buttons":[{"label":"一","action":"help","onClick":"run"}]}"#,
        ] {
            assert!(Menu::default().apply(raw).is_err(), "{raw}");
        }
        for invalid in [
            STORE.replace("\"id\":8", "\"id\":7"),
            STORE.replace("\"stock\":1", "\"stock\":0"),
            STORE.replace("\"price\":2", "\"price\":0"),
        ] {
            assert!(Menu::default().apply(&invalid).is_err());
        }
        let m = Menu::default().apply(STORE).unwrap();
        assert_eq!(m.apply(r#"{"coins":30}"#).unwrap().buttons, m.buttons);
    }
}
