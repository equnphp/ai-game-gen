//! 交易映射到当前工程、分支、玩法版本和商品配置。文案或排版修改不重置同一商店的库存。
use super::*;
use crate::gameplay::hud_menu::{MAX_TRADES, Menu, Trade, Wallet};
use std::collections::BTreeMap;

const SHOP_CHANGED: &str = "shopChanged";

fn read_log(book: &Book, id: &str) -> Result<Option<Vec<Trade>>> {
    let Some(store) = existing(book, id)? else {
        return Ok(None);
    };
    match Slot::<Vec<Trade>>::read(&store, id)? {
        Some(slot)
            if slot.generation == slot.value.len() as u64 && slot.generation <= MAX_TRADES =>
        {
            Ok(Some(slot.value))
        }
        Some(_) => Err(INVALID),
        None => Ok(None),
    }
}
impl Book {
    pub(crate) fn market(
        &self,
        revision: u64,
        menu: &Menu,
        order: Option<(&Wallet, Trade)>,
    ) -> Result<Wallet> {
        menu.check()?;
        // 永远先取玩法锁，再取界面和交易槽。旧页面绝不在新菜单上自动执行交易。
        let lock = SlotStore::open(&self.root, &self.key)?;
        if history(&lock, &self.key)?.last() != self.current() {
            return Err(SHOP_CHANGED);
        }
        let edition = self.current().ok_or(EMPTY)?;
        let rows = current_rows(self, edition)?;
        if rows.len() as u64 != revision
            || rows
                .last()
                .and_then(|r| r.definition.as_ref())
                .map(|u| &u.menu)
                != Some(menu)
        {
            return Err(SHOP_CHANGED);
        }
        let catalog: BTreeMap<_, _> = menu
            .items
            .iter()
            .map(|a| (a.id, (a.price, a.stock)))
            .collect();
        // 使用连续相同经济配置的首份修订。商品名、按钮和顺序允许修改；
        // 下架后重建、改价再改回等情况即使复用编号，也必须开启独立账本。
        let same = |r: &Revision| {
            r.definition.as_ref().is_some_and(|ui| {
                let m = &ui.menu;
                m.coins == menu.coins
                    && m.items.len() == catalog.len()
                    && m.items
                        .iter()
                        .all(|it| catalog.get(&it.id) == Some(&(it.price, it.stock)))
            })
        };
        let start = rows.iter().rposition(|r| !same(r)).map_or(0, |i| i + 1);
        let first = rows.get(start).ok_or(SHOP_CHANGED)?;
        let legacy = key(&(
            "gg-local-market/1",
            &self.key,
            edition.snapshot,
            menu.coins,
            &catalog,
        ))?;
        // 同一个修订号在历史槽回退后可能再次出现，首份计划摘要同时绑定了提案和前驱。
        let id = key(&(
            "gg-local-market/2",
            &legacy,
            first.ui_revision,
            &first.plan_hash,
        ))?;
        let mut log = match read_log(self, &id)? {
            Some(log) => log,
            // 旧版未区分重建，只有此前从未出现过这一配置时，旧交易才可无歧义地归入本段。
            // 仅查看不迁移，下次确认成功时把完整日志写入新版槽。
            None if !rows[..start].iter().any(same) => read_log(self, &legacy)?.unwrap_or_default(),
            None => Vec::new(),
        };
        let mut wallet = Wallet::new(menu);
        for &trade in &log {
            wallet = wallet.next(menu, trade)?;
        }
        if let Some((base, trade)) = order {
            if &wallet != base {
                return Err(SHOP_CHANGED);
            }
            if wallet.revision >= MAX_TRADES {
                return Err(FULL);
            }
            let next = wallet.next(menu, trade)?;
            log.push(trade);
            let store = SlotStore::open(&self.root, &id)?;
            Slot::write(&store, &id, next.revision, log)?;
            return Ok(next);
        }
        Ok(wallet)
    }
}
