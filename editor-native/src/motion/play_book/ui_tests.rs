use super::*;
use crate::{
    gameplay::{Pad, View},
    motion_snapshot::resume_tests::TempRoot,
};
use std::fs;

fn spec() -> Spec {
    Spec {
        title: "风谷".into(),
        parameters: Default::default(),
        chapters: vec![],
        genre: 5,
        view: View::Side,
        seed: 7,
        difficulty: 2,
        length: 3,
    }
}
fn hud(title: &str) -> UiProgram {
    UiProgram {
        title: title.into(),
        ..Default::default()
    }
}
fn ui_key(book: &Book) -> String {
    Scope::new(book, book.current().unwrap()).unwrap().ui_key
}
fn fresh(root: &TempRoot) -> Book {
    let mut book = Book::open(&root.0, Uuid::new_v4(), "main").unwrap();
    book.adopt(0, "game", Uuid::new_v4(), spec()).unwrap();
    book
}
fn saved(book: &Book) -> (String, Vec<u8>) {
    let (_lock, saves, key) = book.slots().unwrap();
    (key, saves.read(1).unwrap().unwrap())
}

#[test]
fn store_confirm_reopen_and_prevent_double_spend_across_handles() {
    use crate::gameplay::hud_menu::{Menu, Trade};
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let project = book.project;
    let mut u = hud("秋田");
    u.menu=Menu::default().apply(r#"{"buttons":[{"label":"商店","action":"shop"},{"label":"道具","action":"bag"}],"coins":20,"items":[{"id":2,"name":"灯","price":9,"stock":2}]}"#).unwrap();
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    let open = || Book::open(&root.0, project, "main").unwrap();
    let other = open();
    let w = book.market(1, &u.menu, None).unwrap();
    let prior = other.market(1, &u.menu, None).unwrap();
    let a = book.market(1, &u.menu, Some((&w, Trade::Buy(2)))).unwrap();
    assert_eq!(a.balance, 11);
    assert!(
        other
            .market(1, &u.menu, Some((&prior, Trade::Buy(2))))
            .is_err()
    );
    assert_eq!(open().market(1, &u.menu, None).unwrap(), a);
    u.title = "冬城".into();
    book.adopt_ui(1, 1, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    assert!(
        other
            .market(1, &u.menu, Some((&a, Trade::Sell(2))))
            .is_err()
    );
    let owner = open();
    assert_eq!(owner.market(2, &u.menu, None).unwrap(), a);
    let out = owner
        .market(2, &u.menu, Some((&a, Trade::Sell(2))))
        .unwrap();
    assert_eq!((out.balance, out.count(2)), (15, 0));
    let foreign = Book::open(&root.0, project, "dev").unwrap();
    assert!(foreign.market(2, &u.menu, None).is_err());
}

#[test]
fn market_follows_only_contiguous_economic_revisions() {
    use crate::gameplay::hud_menu::{Menu, Trade, Wallet};
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let project = book.project;
    let reopen = || Book::open(&root.0, project, "main").unwrap();
    let mut u = hud("海岸");
    u.menu=Menu::default().apply(r#"{"buttons":[{"label":"商店","action":"shop"},{"label":"道具","action":"bag"}],"coins":30,"items":[{"id":1,"name":"灯","price":10,"stock":3},{"id":2,"name":"纸","price":2,"stock":4}]}"#).unwrap();
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    let buy = |b: &Book, r, m: &Menu| {
        b.market(r, m, Some((&Wallet::new(m), Trade::Buy(1))))
            .unwrap()
    };
    let owned = buy(&book, 1, &u.menu);
    u.corner = 8;
    u.menu.items[0].name = "灯笼".into();
    u.menu.items.reverse();
    u.menu.buttons.reverse();
    book.adopt_ui(1, 1, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    assert_eq!(reopen().market(2, &u.menu, None).unwrap(), owned);

    // 连续两个采用回执之间商店确实消失过。新商品即使编号、售价、库存都相同也不能自动入包。
    let mut removed = u.clone();
    removed.menu = Menu::default();
    book.adopt_ui(1, 2, Uuid::new_v4(), Some(removed)).unwrap();
    u.menu.items[1].name = "粮袋".into();
    book.adopt_ui(1, 3, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    assert_eq!(
        reopen().market(4, &u.menu, None).unwrap(),
        Wallet::new(&u.menu)
    );
    assert!(
        book.market(4, &u.menu, Some((&owned, Trade::Sell(1))))
            .is_err()
    );
    let second = buy(&book, 4, &u.menu);
    assert_eq!(reopen().market(4, &u.menu, None).unwrap(), second);

    // 改价再恢复同样会结束原经济配置的有效区间。
    u.menu.items[1].price = 11;
    book.adopt_ui(1, 4, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    u.menu.items[1].price = 10;
    book.adopt_ui(1, 5, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    assert_eq!(
        reopen().market(6, &u.menu, None).unwrap(),
        Wallet::new(&u.menu)
    );
}

#[test]
fn legacy_market_import_is_read_only_until_confirm_and_never_crosses_removal() {
    use crate::gameplay::hud_menu::{Menu, Trade, Wallet};
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let mut u = hud("港口");
    u.menu=Menu::default().apply(r#"{"buttons":[{"label":"商店","action":"shop"},{"label":"道具","action":"bag"}],"coins":30,"items":[{"id":1,"name":"灯","price":10,"stock":3}]}"#).unwrap();
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    let edition = book.current().unwrap();
    let legacy = key(&(
        "gg-local-market/1",
        &book.key,
        edition.snapshot,
        30_u32,
        std::collections::BTreeMap::from([(1_u16, (10_u16, 3_u16))]),
    ))
    .unwrap();
    let first = {
        let _lock = SlotStore::open(&book.root, &book.key).unwrap();
        current_rows(&book, edition).unwrap().pop().unwrap()
    };
    let current = key(&("gg-local-market/2", &legacy, 1_u64, &first.plan_hash)).unwrap();
    {
        let store = SlotStore::open(&book.root, &legacy).unwrap();
        Slot::write(&store, &legacy, 1, vec![Trade::Buy(1)]).unwrap();
    }
    let old = book.market(1, &u.menu, None).unwrap();
    assert_eq!((old.balance, old.count(1)), (20, 1));
    assert!(!book.root.join(current).exists());
    let next = book
        .market(1, &u.menu, Some((&old, Trade::Buy(1))))
        .unwrap();
    assert_eq!((next.balance, next.count(1)), (10, 2));
    assert_eq!(book.market(1, &u.menu, None).unwrap(), next);
    book.adopt_ui(1, 1, Uuid::new_v4(), None).unwrap();
    book.adopt_ui(1, 2, Uuid::new_v4(), Some(u.clone()))
        .unwrap();
    assert_eq!(book.market(3, &u.menu, None).unwrap(), Wallet::new(&u.menu));
}

#[test]
fn layout_readback_has_its_own_revision_not_a_new_game() {
    use crate::gameplay::hud::{Dock, Field};
    use crate::gameplay::hud_tiles::{Anchor, Tile};
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let project = book.project;
    let run = book.resume().unwrap();
    book.checkpoint(&run).unwrap();
    let before = saved(&book);
    let mut ui = hud("风谷");
    let mut tile = Tile::plain(Field::Chapter);
    tile.dock = Anchor::Bottom;
    tile.meter = true;
    ui.layout.put(tile);
    let id = Uuid::new_v4();
    assert_eq!(book.adopt_ui(1, 0, id, Some(ui.clone())), Ok(1));
    drop(book);
    let mut reopened = Book::open(&root.0, project, "main").unwrap();
    let (revision, definition) = reopened.read_ui().unwrap();
    assert_eq!(revision, 1);
    assert_eq!(definition, Some(ui.clone()));
    assert!(
        definition
            .unwrap()
            .layout
            .tile(Field::Chapter)
            .bottom(Dock::Top)
    );
    ui.layout.gap = 6;
    assert_eq!(reopened.adopt_ui(1, 0, id, Some(ui)), Err(CONFLICT));
    assert_eq!(saved(&reopened), before);
}

#[test]
fn edit_reopen_remove_and_old_receipt_leave_progress_untouched() {
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let project = book.project;
    let open = || Book::open(&root.0, project, "main").unwrap();
    let edition = book.current().unwrap().clone();
    let mut run = book.resume().unwrap();
    run.control(Pad {
        axis: [1000, 0],
        ..Default::default()
    })
    .unwrap();
    book.checkpoint(&run).unwrap();
    let before = saved(&book);
    assert_eq!(book.read_ui(), Ok((0, None)));
    assert!(!root.0.join(ui_key(&book)).exists());
    let id = Uuid::new_v4();
    assert_eq!(book.adopt_ui(1, 0, id, Some(hud("计时"))), Ok(1));
    assert_eq!(open().read_ui(), Ok((1, Some(hud("计时")))));
    assert_eq!(open().ui_committed(id, 0, &Some(hud("计时"))), Ok(true));
    assert_eq!(open().ui_committed(id, 0, &None), Err(CONFLICT));
    assert_eq!(open().ui_committed(Uuid::new_v4(), 1, &None), Ok(false));
    assert_eq!(book.adopt_ui(1, 0, id, Some(hud("计分"))), Err(CONFLICT));
    assert_eq!(book.adopt_ui(1, 1, id, Some(hud("计时"))), Err(CONFLICT));
    assert_eq!(book.adopt_ui(1, 1, Uuid::new_v4(), None), Ok(2));
    assert_eq!(book.adopt_ui(1, 0, id, Some(hud("计时"))), Ok(1));
    assert_eq!(open().read_ui(), Ok((2, None)));
    assert_eq!(book.current(), Some(&edition));
    assert_eq!(saved(&book), before);
    assert_eq!(
        open().resume().unwrap().save().unwrap(),
        run.save().unwrap()
    );
    // 仍使用最初开局时的 Book 写者，在 UI 重开后继续提交下一步。
    run.control(Pad {
        axis: [-1000, 0],
        ..Default::default()
    })
    .unwrap();
    book.checkpoint(&run).unwrap();
    assert_eq!(
        open().resume().unwrap().save().unwrap(),
        run.save().unwrap()
    );
    let old_key = ui_key(&book);
    book.adopt(1, "next", Uuid::new_v4(), spec()).unwrap();
    assert_eq!(book.read_ui(), Ok((0, None)));
    assert!(
        SlotStore::open(&root.0, &old_key)
            .unwrap()
            .read(0)
            .unwrap()
            .is_some()
    );
}

#[test]
fn ui_checks_real_dependencies_disk_head_and_shared_lock() {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let open = || Book::open(&root.0, project, "main").unwrap();
    let mut book = open();
    assert_eq!(book.read_ui(), Ok((0, None)));
    assert_eq!(
        book.adopt_ui(0, 0, Uuid::new_v4(), Some(hud("首幕"))),
        Err(EMPTY)
    );
    book.adopt(0, "s", Uuid::new_v4(), spec()).unwrap();
    let mut stale = open();
    assert_eq!(stale.read_ui(), Ok((0, None)));
    let bad = UiProgram {
        fields: vec![Field::Health],
        ..hud("无效绑定")
    };
    assert!(
        book.adopt_ui(1, 0, Uuid::new_v4(), Some(bad.clone()))
            .is_err()
    );
    assert!(
        book.adopt_with_ui(1, "s", Uuid::new_v4(), spec(), bad)
            .is_err()
    );
    {
        let _lock = SlotStore::open(&root.0, &book.key).unwrap();
        assert!(book.read_ui().is_err());
        assert!(
            book.adopt_ui(1, 0, Uuid::new_v4(), Some(hud("跳跃")))
                .is_err()
        );
    }
    assert_eq!(book.read_ui(), Ok((0, None)));
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(hud("跳跃")))
        .unwrap();
    assert_eq!(stale.adopt_ui(1, 0, Uuid::new_v4(), None), Err(MOVED));
    assert_eq!(
        stale.adopt_with_ui(1, "s2", Uuid::new_v4(), spec(), hud("第二幕")),
        Err(MOVED)
    );
    assert_eq!(
        book.adopt(1, "s2", Uuid::new_v4(), spec()),
        Err("UI_PAIR_REQUIRED")
    );
    book.adopt_with_ui(1, "s2", Uuid::new_v4(), spec(), hud("第二幕"))
        .unwrap();
    assert_eq!(stale.read_ui(), Err(MOVED));
    assert_eq!(stale.adopt_ui(1, 1, Uuid::new_v4(), None), Err(MOVED));
    assert_eq!(open().read_ui(), Ok((1, Some(hud("第二幕")))));
}

#[test]
fn damaged_neighbor_recovers_but_unknown_sealed_version_and_foreign_book_fail() {
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let other = fresh(&root);
    let id = ui_key(&book);
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(hud("第一版")))
        .unwrap();
    book.adopt_ui(1, 1, Uuid::new_v4(), Some(hud("第二版")))
        .unwrap();
    {
        let store = SlotStore::open(&root.0, &id).unwrap();
        let bytes = store.read(1).unwrap().unwrap();
        SlotStore::open(&root.0, &ui_key(&other))
            .unwrap()
            .replace(1, &bytes)
            .unwrap();
        let mut rows = Slot::<Value>::read(&store, &id).unwrap().unwrap().value;
        rows[1]["format"] = Value::String("future".into());
        Slot::write(&store, &id, 2, rows).unwrap();
    }
    assert_eq!(other.read_ui(), Err(SCOPE));
    assert_eq!(book.read_ui(), Err(BAD));
    SlotStore::open(&root.0, &id)
        .unwrap()
        .replace(0, b"bad")
        .unwrap();
    assert_eq!(book.read_ui(), Ok((1, Some(hud("第一版")))));
    SlotStore::open(&root.0, &id)
        .unwrap()
        .replace(1, b"bad")
        .unwrap();
    assert_eq!(book.read_ui(), Err(BAD));
    assert_eq!(book.adopt_ui(1, 0, Uuid::new_v4(), None), Err(BAD));
}

#[test]
fn joint_adoption_retries_prepared_snapshot_then_preserves_later_edits() {
    let root = TempRoot::new();
    let mut book = fresh(&root);
    let project = book.project;
    let open = || Book::open(&root.0, project, "main").unwrap();
    let id = Uuid::new_v4();
    let pending = root.0.join(&book.key).join(".pending.tmp");
    // 仅阻断玩法簿最后的替换，未来 UI 已写入也必须对正常读者不可见。
    fs::create_dir(&pending).unwrap();
    assert!(
        book.adopt_with_ui(1, "joint", id, spec(), hud("新幕"))
            .is_err()
    );
    let next = prepared(&book, id).unwrap().unwrap().edition;
    assert_eq!(open().current().unwrap().version, 1);
    assert_eq!(open().read_ui(), Ok((0, None)));
    fs::remove_dir(&pending).unwrap();
    let mut retry = open();
    assert!(retry.adopt(1, "joint", id, spec()).is_err());
    assert_eq!(
        retry.adopt_with_ui(1, "joint", id, spec(), hud("另一个")),
        Err(CONFLICT)
    );
    retry
        .adopt_with_ui(1, "joint", id, spec(), hud("新幕"))
        .unwrap();
    assert_eq!(open().current(), Some(&next));
    assert_eq!(open().read_ui(), Ok((1, Some(hud("新幕")))));
    let run = retry.resume().unwrap();
    retry
        .adopt_ui(2, 1, Uuid::new_v4(), Some(hud("再改")))
        .unwrap();
    retry
        .adopt_with_ui(1, "joint", id, spec(), hud("新幕"))
        .unwrap();
    retry.checkpoint(&run).unwrap();
    assert_eq!(open().read_ui(), Ok((2, Some(hud("再改")))));
    assert_eq!(
        retry.adopt_with_ui(1, "joint", id, spec(), hud("再改")),
        Err(CONFLICT)
    );
    assert_eq!(open().current(), Some(&next));
}

#[test]
fn joint_initial_edition_cannot_silently_lose_its_required_ui() {
    let root = TempRoot::new();
    let mut book = Book::open(&root.0, Uuid::new_v4(), "main").unwrap();
    let id = Uuid::new_v4();
    book.adopt_with_ui(0, "first", id, spec(), hud("首幕"))
        .unwrap();
    let key = ui_key(&book);
    fs::remove_file(root.0.join(&key).join(format!("{key}-1.json"))).unwrap();
    assert_eq!(book.read_ui(), Err(MISSING));
    assert_eq!(
        book.adopt_ui(1, 0, Uuid::new_v4(), Some(hud("覆盖"))),
        Err(MISSING)
    );
    assert_eq!(
        book.adopt_with_ui(0, "first", id, spec(), hud("首幕")),
        Err(MISSING)
    );
}

#[test]
fn old_game_with_independent_ui_detects_missing_both_slots_on_reopen() {
    let root = TempRoot::new();
    let mut book = fresh(&root);
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(hud("一")))
        .unwrap();
    book.adopt_ui(1, 1, Uuid::new_v4(), Some(hud("二")))
        .unwrap();
    let key = ui_key(&book);
    for i in 0..2 {
        fs::remove_file(root.0.join(&key).join(format!("{key}-{i}.json"))).unwrap();
    }
    assert_eq!(book.read_ui(), Err(MISSING));
    assert!(matches!(
        Book::open(&root.0, book.project, "main"),
        Err(MISSING)
    ));
}

#[test]
fn overflow_keeps_both_ui_slots() {
    let root = TempRoot::new();
    let mut book = fresh(&root);
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(hud("一")))
        .unwrap();
    book.adopt_ui(1, 1, Uuid::new_v4(), Some(hud("二")))
        .unwrap();
    let scope = Scope::new(&book, book.current().unwrap()).unwrap();
    let _lock = SlotStore::open(&root.0, &book.key).unwrap();
    let store = SlotStore::open(&root.0, &scope.ui_key).unwrap();
    let before = || [store.read(0).unwrap(), store.read(1).unwrap()];
    let slots = before();
    let mut rows = scope.read(&store).unwrap();
    // 仅向序列化层传大字节，避免重复生成数千个真实修订拖慢单测。
    rows[1].definition.as_mut().unwrap().title = "e".repeat(LIMIT);
    assert_eq!(scope.write(&store, &rows), Err(FULL));
    assert_eq!(before(), slots);
}
