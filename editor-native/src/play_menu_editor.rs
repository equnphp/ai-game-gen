//! 菜单只允许绑定内置动作。顺序、文案、弹窗和商品都在同一个可撤销 UI 草稿中。
use super::*;
use gameplay::hud_menu::{Button, Item, Target};
fn number(u: &mut Ui, key: &str, caption: &str, value: u32, max: u32, min: u32) -> u32 {
    let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
    text(
        u,
        rect(r.left(), r.top(), r.width() - 102., 44.),
        &format!("{caption}   {value}"),
        14.,
        true,
        INK,
    );
    if button(
        u,
        rect(r.right() - 96., r.top(), 44., 44.),
        &format!("dec-{key}"),
        "−",
        false,
        value > min,
    ) {
        return value - 1;
    }
    if button(
        u,
        rect(r.right() - 46., r.top(), 44., 44.),
        &format!("inc-{key}"),
        "+",
        false,
        value < max,
    ) {
        return value + 1;
    }
    value
}
// 原始修订中的编号在本次编辑内保留，避免删后改建的商品继承同价商品的持有量。
fn new_item(menu: &gameplay::hud_menu::Menu, original: Option<&UiProgram>, i: usize) -> Item {
    let reserved = original.into_iter().flat_map(|p| &p.menu.items);
    let id = (1..=u16::MAX)
        .find(|id| {
            menu.items
                .iter()
                .chain(reserved.clone())
                .all(|it| it.id != *id)
        })
        .expect("两份目录合计最多 24 个商品");
    let name = unique_name(tr(i, "item"), 20, true, |s| {
        menu.items.iter().any(|it| it.name == s)
    });
    Item {
        id,
        name,
        price: 10,
        stock: 3,
    }
}

fn unique_name(base: &str, limit: usize, numbered: bool, used: impl Fn(&str) -> bool) -> String {
    for n in usize::from(numbered)..=13 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!(" {n}")
        };
        let mut label = base.chars().take(limit - suffix.len()).collect::<String>();
        label.truncate(label.trim_end().len());
        label.push_str(&suffix);
        if !used(&label) {
            return label;
        }
    }
    unreachable!("最多十二个不同名称")
}

pub(super) fn editor(
    u: &mut Ui,
    p: &mut UiProgram,
    i: usize,
    open: &mut bool,
    original: Option<&UiProgram>,
) {
    let l = |k| tr(i, k);
    let menu = &mut p.menu;
    if timeline::button_row(
        u,
        "menu-bindings",
        &format!("{}   ·   {}", l("menuBind"), menu.buttons.len()),
        *open,
        true,
    ) {
        *open = !*open
    }
    if !*open {
        return;
    }
    let mut drop = None;
    let mut swap = None;
    let count = menu.buttons.len();
    let shop = menu.buttons.iter().any(|b| b.action == Target::Shop);
    for (idx, b) in menu.buttons.iter_mut().enumerate() {
        u.push_id(("action", idx), |u| {
            let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
            text(
                u,
                rect(r.left(), r.top(), r.width() - 148., 44.),
                &format!("{}   →   {}", idx + 1, l(b.action.key())),
                14.,
                true,
                INK,
            );
            for (n, key) in ["↑", "↓", "−"].iter().enumerate() {
                let ok = match n {
                    0 => idx > 0,
                    1 => idx + 1 < count,
                    _ => !(b.action == Target::Bag && shop),
                };
                if button(
                    u,
                    rect(r.right() - 144. + n as f32 * 49., r.top(), 44., 44.),
                    key,
                    key,
                    false,
                    ok,
                ) {
                    match n {
                        0 => swap = Some((idx, idx - 1)),
                        1 => swap = Some((idx, idx + 1)),
                        _ => drop = Some(idx),
                    }
                }
            }
            cast::field(u, "menu-label", l("buttonLabel"), &mut b.label, 16);
            if b.action == Target::Popup {
                cast::field(u, "menu-body", l("body"), &mut b.body, 128);
            }
        });
    }
    if let Some(idx) = drop {
        if menu.buttons.remove(idx).action == Target::Shop {
            menu.coins = 0;
            menu.items.clear();
        }
    } else if let Some((a, b)) = swap {
        menu.buttons.swap(a, b);
    }
    for action in Target::ALL {
        if action != Target::Popup && menu.buttons.iter().any(|b| b.action == action) {
            continue;
        }
        let bag = action == Target::Shop && !menu.buttons.iter().any(|b| b.action == Target::Bag);
        if timeline::button_row(
            u,
            action.key(),
            &format!("+   {}", l(action.key())),
            false,
            menu.buttons.len() + usize::from(bag) < 8,
        ) {
            if bag {
                menu.buttons.push(Button {
                    action: Target::Bag,
                    label: unique_name(l("bag"), 16, false, |s| {
                        menu.buttons.iter().any(|b| b.label == s)
                    }),
                    body: String::new(),
                });
            }
            let label = unique_name(l(action.key()), 16, action == Target::Popup, |s| {
                menu.buttons.iter().any(|b| b.label == s)
            });
            menu.buttons.push(Button {
                label,
                action,
                body: if action == Target::Popup {
                    l("body").into()
                } else {
                    String::new()
                },
            });
            if action == Target::Shop {
                menu.coins = 100;
                menu.items.push(new_item(menu, original, i));
            }
        }
    }
    if !menu.items.is_empty() {
        menu.coins = number(u, "coin", l("wallet"), menu.coins, 99999, 0);
        let mut del = None;
        let n = menu.items.len();
        for (index, it) in menu.items.iter_mut().enumerate() {
            u.push_id(("sku", it.id), |u| {
                cast::field(u, "item-name", l("item"), &mut it.name, 20);
                it.price = number(u, "price", l("price"), it.price.into(), 65535, 1) as u16;
                it.stock = number(u, "stock", l("stock"), it.stock.into(), 99, 1) as u16;
                if timeline::button_row(u, "drop-item", &format!("−   {}", it.name), false, n > 1)
                {
                    del = Some(index);
                }
            });
        }
        if let Some(k) = del {
            menu.items.remove(k);
        }
        if timeline::button_row(u, "add-item", &format!("+   {}", l("item")), false, n < 12) {
            menu.items.push(new_item(menu, original, i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_labels_and_replacements_keep_unique_valid_identities() {
        for i in 0..7 {
            for action in Target::ALL {
                let base = tr(i, action.key());
                let name = unique_name(base, 16, action == Target::Popup, |s| s == base);
                assert!(!name.trim().is_empty() && name.chars().count() <= 16 && name != base);
            }
        }
        let mut original = UiProgram::default();
        original.menu.items.push(new_item(&original.menu, None, 1));
        let mut current = original.clone();
        current.menu.items.clear();
        let added = new_item(&current.menu, Some(&original), 1);
        assert_ne!(added.id, original.menu.items[0].id);
        current.menu.items.push(added);
        let next = new_item(&current.menu, Some(&original), 1);
        assert_eq!(next.id, 3);
        assert_ne!(next.name, current.menu.items[0].name);
    }
}
