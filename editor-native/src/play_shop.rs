//! 仅从已验证菜单打开弹层。预览交易只写临时钱包；正式游玩要求跟同一版本的磁盘账本核对。
use super::*;
use gameplay::hud_menu::{Menu, Target, Trade, Wallet};
#[derive(Default)]
pub(super) struct Modal {
    pub index: Option<usize>,
    pub(super) wallet: Option<Wallet>,
    pending: Option<Trade>,
    note: Option<&'static str>,
}
impl Modal {
    pub fn close(&mut self) -> bool {
        if self.pending.take().is_some() {
            return true;
        }
        self.note = None;
        self.index.take().is_some()
    }
}
impl Panel {
    pub(super) fn open_menu_action(&mut self, index: usize, m: &Menu) {
        let Some(binding) = m.buttons.get(index) else {
            return;
        };
        // 先保存来源页。pause() 会把 Game 改成 Pause，不能把该临时页当作返回目标。
        self.interface.from = self.interface.page;
        if self.interface.page == Page::Game {
            self.pause();
        }
        self.confirm = None;
        let revision = self.interface.draft.revision;
        let state = &mut self.interface.modal;
        state.pending = None;
        state.note = None;
        match binding.action {
            Target::Settings => self.interface.page = Page::Settings,
            Target::Help => self.interface.page = Page::Help,
            target => {
                state.index = Some(index);
                if target != Target::Popup {
                    if self.preview.is_some() {
                        state.wallet.get_or_insert_with(|| Wallet::new(m));
                    } else if m.items.is_empty() {
                        state.wallet = Some(Wallet::new(m));
                    } else {
                        state.wallet = self.book.market(revision, m, None).ok();
                        if state.wallet.is_none() {
                            state.note = Some("shopChanged")
                        }
                    }
                }
            }
        }
    }
    fn trade(&mut self, m: &Menu, order: Trade, can_write: bool) {
        let state = &mut self.interface.modal;
        if state.pending.take() != Some(order) || !can_write {
            return;
        }
        let Some(current) = &state.wallet else { return };
        let next = if self.preview.is_some() {
            current.next(m, order)
        } else {
            self.book
                .market(self.interface.draft.revision, m, Some((current, order)))
        };
        match next {
            Ok(wallet) => {
                state.wallet = Some(wallet);
                state.note = Some(if matches!(order, Trade::Buy(_)) {
                    "bought"
                } else {
                    "sold"
                })
            }
            Err(reason) => {
                // 条件不足或账本已满不是“配置失效”。保留最后确认的钱包，让玩家能继续查看和选择。
                state.wallet = Some(current.clone());
                state.note = Some(reason);
            }
        }
    }
    pub(super) fn draw_modal(
        &mut self,
        ui: &mut Ui,
        b: Rect,
        p: &UiProgram,
        i: usize,
        writable: bool,
    ) -> bool {
        let m = &p.menu;
        let state = &mut self.interface.modal;
        let Some(index) = state.index else {
            return false;
        };
        let Some(binding) = m.buttons.get(index) else {
            state.close();
            return true;
        };
        let t = |k| tr(i, k);
        let ink = color(&p.ink);
        let accent = color(&p.accent);
        let bg = color(&p.surface);
        let size = p.size as f32;
        let outer = b.shrink2(vec2(
            (b.width() * 0.04).min(28.),
            (b.height() * 0.07).min(48.),
        ));
        fill(ui, outer, p.corner, blend(bg, ink, 0.065));
        let r = outer.shrink(14.);
        let mut close = false;
        let mut select = None;
        let mut confirm = None;
        let can_trade = self.preview.is_some() || (writable && self.online.is_none());
        let bottom = rect(r.left(), r.bottom() - 46., r.width(), 46.);
        let inner = rect(
            r.left(),
            r.top(),
            r.width(),
            (bottom.top() - r.top() - 8.).max(1.),
        );
        flow_panel::scroll(
            ui,
            inner,
            ("menu-panel", index, state.pending.is_some()),
            |u| {
                timeline::paragraph(u, &binding.label, size + 5., ink);
                let width = u.available_width();
                let stripe = u.allocate_space(vec2(width, 12.)).1;
                fill(
                    u,
                    rect(stripe.left(), stripe.top(), width.min(45.), 3.),
                    2,
                    accent,
                );
                if binding.action == Target::Popup {
                    timeline::paragraph(u, &binding.body, size, ink);
                    return;
                }
                if let Some(msg) = state.note {
                    timeline::paragraph(u, t(msg), size, accent);
                }
                let Some(w) = &state.wallet else { return };
                if !m.items.is_empty() {
                    if self.preview.is_some() {
                        timeline::paragraph(u, t("trialMoney"), size.min(14.), ink);
                    }
                    timeline::paragraph(
                        u,
                        &format!("{}   {}", t("coins"), w.balance),
                        size + 1.,
                        accent,
                    );
                    if !can_trade {
                        timeline::paragraph(u, t("lockedTrade"), size, ink);
                    }
                }
                if let Some(pending) = state.pending {
                    if let Ok(it) = m.item(pending.id()) {
                        let (verb, price) = match pending {
                            Trade::Buy(_) => ("buy", it.price),
                            Trade::Sell(_) => ("sell", it.price / 2),
                        };
                        timeline::paragraph(
                            u,
                            &format!("{}  {}  × 1", t(verb), it.name),
                            size,
                            ink,
                        );
                        timeline::paragraph(u, &format!("{}   {}", t("coins"), price), size, ink);
                        if can_trade && tile(u, "confirm-trade", t("confirmTrade"), p, true) {
                            confirm = Some(pending);
                        }
                    }
                    return;
                }
                let shop = binding.action == Target::Shop;
                let mut filled = false;
                for it in &m.items {
                    let owned = w.count(it.id);
                    if !shop && owned == 0 {
                        continue;
                    }
                    filled = true;
                    let (verb, order, amount, price) = if shop {
                        ("buy", Trade::Buy(it.id), it.stock - owned, it.price)
                    } else {
                        ("sell", Trade::Sell(it.id), owned, it.price / 2)
                    };
                    let word = if shop { "stock" } else { "owned" };
                    u.add_space(6.);
                    timeline::paragraph(
                        u,
                        &format!("{}   ·   {} {}", it.name, t(word), amount),
                        size,
                        ink,
                    );
                    match w.next(m, order) {
                        Ok(_) if can_trade => {
                            let label = format!("{}   ·   {} {}", t(verb), price, t("coins"));
                            if tile(u, &format!("store-{}", it.id), &label, p, false) {
                                select = Some(order);
                            }
                        }
                        Err(reason) => timeline::paragraph(u, t(reason), size, accent),
                        _ => {}
                    }
                }
                // 关卡道具只读，不能把实际收集物出售后骗取任务奖励。
                if !shop {
                    if let gameplay::Frame::Campaign(c) = self.session.active().1 {
                        for (id, count) in &c.inventory {
                            timeline::paragraph(
                                u,
                                &format!("{} #{}   × {}", t("material"), id, count),
                                size,
                                ink,
                            );
                            filled = true;
                        }
                    }
                    if let Some(v) = Field::Pickups.read(
                        &self.session,
                        &self.spec,
                        self.starts
                            .partition_point(|&a| a <= self.session.scene_index())
                            - 1,
                        i,
                    ) {
                        timeline::paragraph(u, &format!("{}  {v}", t("pickups")), size, ink);
                        filled = true;
                    }
                }
                if !filled {
                    timeline::paragraph(u, t("bagEmpty"), size, ink);
                }
            },
        );
        fill(ui, bottom, p.corner, accent);
        let caption = t(if state.pending.is_some() {
            "cancelTrade"
        } else {
            "back"
        });
        center(ui, bottom, caption, size, true, bg);
        if hit(ui, bottom, "modal-close", caption, true) {
            close = true;
        }
        // 一帧最多消费一次操作，返回优先于下单，点击不会透传到菜单或场景。
        if close {
            state.close();
        } else if let Some(order) = select {
            state.note = None;
            state.pending = Some(order);
        } else if let Some(order) = confirm {
            self.trade(m, order, can_trade);
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // 商店预览使用独立临时目录，失败退出也不在手机上遗留虚拟钱包。
    struct TempRoot(std::path::PathBuf);
    impl TempRoot {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("play-shop-{}", Uuid::new_v4()));
            std::fs::create_dir(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn modal_cancel_confirm_and_reopen_never_advance_preview() {
        let tmp = TempRoot::new();
        let project = Uuid::new_v4();
        let open = || Book::open(&tmp.0, project, "main").unwrap();
        let spec = blueprint::parse(
            r#"{"title":"远山","genre":5,"view":"Side","seed":7,"length":2,"difficulty":1}"#,
        )
        .unwrap();
        let m=Menu::default().apply(r#"{"buttons":[{"action":"popup","label":"信","body":"你好"},{"action":"bag","label":"包"},{"action":"shop","label":"店"},{"action":"help","label":"说明"}],"items":[{"id":1,"name":"灯","price":5,"stock":1}],"coins":12}"#).unwrap();
        let candidate = Candidate {
            project,
            source: "dialogue".into(),
            branch: "main".into(),
            base: 0,
            comparison: None,
            proposal: Uuid::new_v4(),
            spec,
            ui: Some(Draft {
                revision: 0,
                joint: true,
                definition: Some(UiProgram {
                    menu: m.clone(),
                    ..Default::default()
                }),
            }),
        };
        let mut p = Panel::new(open(), Some(candidate.clone())).unwrap();
        let before = p.session.save().unwrap();
        p.open_menu_action(0, &m);
        assert_eq!(p.interface.modal.index, Some(0));
        assert_eq!(p.interface.from, Page::Cover);
        assert!(p.interface.back());
        assert_eq!(p.interface.page, Page::Cover);
        p.open_menu_action(2, &m);
        p.interface.modal.pending = Some(Trade::Buy(1));
        assert!(p.interface.back());
        assert_eq!(p.interface.modal.index, Some(2));
        p.trade(&m, Trade::Buy(1), true);
        assert_eq!(p.interface.modal.wallet.as_ref().unwrap().balance, 12);
        p.interface.modal.pending = Some(Trade::Buy(1));
        p.trade(&m, Trade::Buy(1), true);
        p.trade(&m, Trade::Buy(1), true);
        assert_eq!(p.interface.modal.note, Some("bought"));
        p.interface.modal.pending = Some(Trade::Buy(1));
        p.trade(&m, Trade::Buy(1), true);
        assert_eq!(p.interface.modal.note, Some("stockEmpty"));
        assert_eq!(p.interface.modal.wallet.as_ref().unwrap().balance, 7);
        assert!(p.interface.back());
        p.open_menu_action(1, &m);
        let w = p.interface.modal.wallet.as_ref().unwrap();
        assert_eq!((w.revision, w.balance, w.count(1)), (1, 7, 1));
        assert!(p.interface.back());
        p.open_menu_action(3, &m);
        assert_eq!(p.interface.page, Page::Help);
        assert_eq!(p.interface.from, Page::Cover);
        assert!(p.interface.back());
        assert_eq!(p.interface.page, Page::Cover);
        assert_eq!(p.session.save().unwrap(), before);
        assert!(!p.played && p.book.current().is_none());
        drop(p);
        let mut fresh = Panel::new(open(), Some(candidate)).unwrap();
        fresh.open_menu_action(2, &m);
        assert_eq!(fresh.interface.modal.wallet.as_ref().unwrap().balance, 12);
    }
}
