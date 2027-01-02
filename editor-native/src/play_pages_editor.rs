//! 自定义页面的编辑只更新工作流草稿，点击画布选中控件，不向游戏分派按钮事件。
use super::*;
use gameplay::hud::pages::{
    Action, Align, Artwork, Choice, Effect, Entrance, Fit, Kind, Listing, Page, Skin, Source,
    Widget,
};
#[path = "play_component_editor.rs"]
mod components;
pub(super) use components::Picker;

fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "widgetText",
        Kind::Button => "widgetButton",
        Kind::Bar => "meter",
        Kind::Panel => "widgetPanel",
        Kind::Image => "widgetImage",
        Kind::List => "widgetList",
        Kind::Map => "widgetMap",
        Kind::Gauge => "widgetGauge",
        Kind::Steps => "widgetSteps",
        Kind::Clock => "widgetClock",
        Kind::Quest => "widgetQuest",
        Kind::Score => "score",
    }
}

fn actions(p: &UiProgram, index: usize, i: usize) -> Vec<(Action, String)> {
    let mut out = Vec::new();
    for (action, key) in [
        (Action::Close, "back"),
        (Action::Resume, "continue"),
        (Action::Menu, "menu"),
        (Action::Help, "help"),
        (Action::Settings, "settings"),
        (Action::Popup, "popup"),
        (Action::Bag, "bag"),
        (Action::Shop, "shop"),
    ] {
        if p.pages[index].overlay && matches!(action, Action::Close | Action::Resume) {
            continue;
        }
        if action.enabled(p) {
            out.push((action, tr(i, key).to_owned()));
        }
    }
    for row in p
        .menu
        .buttons
        .iter()
        .filter(|b| b.action == gameplay::hud_menu::Target::Popup)
    {
        out.push((
            Action::ShowPopup(row.label.clone()),
            format!("{} · {}", tr(i, "popup"), row.label),
        ));
    }
    for (j, page) in p.pages.iter().enumerate() {
        if j != index {
            out.push((
                Action::OpenPage(page.id.clone()),
                format!("{} · {}", page.title, page.id),
            ));
        }
    }
    out
}

fn add_widget(page: &mut Page, kind: Kind, meter: Option<Field>, i: usize) -> usize {
    let id = (1..=33)
        .map(|n| format!("w{n}"))
        .find(|id| page.widgets.iter().all(|w| &w.id != id))
        .unwrap();
    let (text, field, action) = match kind {
        Kind::Button if page.overlay => (tr(i, "menu").into(), None, Some(Action::Menu)),
        Kind::Button => (tr(i, "back").to_owned(), None, Some(Action::Close)),
        Kind::Text => (tr(i, "widgetText").to_owned(), None, None),
        Kind::Bar | Kind::Gauge => (String::new(), meter, None),
        _ => (String::new(), None, None),
    };
    // 找到第一个空位，避免连续新增控件时完全遮住前一个。
    let (width, height) = match kind {
        Kind::List => (880, 380),
        Kind::Map => (420, 280),
        Kind::Quest | Kind::Steps => (880, 120),
        Kind::Image | Kind::Gauge => (420, 220),
        _ => (420, 120),
    };
    let rect = (0..12)
        .map(|n| [60 + (n % 2) * 460, 40 + (n / 2) * 155, width, height])
        .filter(|[x, y, w, h]| x + w <= 1000 && y + h <= 1000)
        .find(|&[x, y, w, h]| {
            page.widgets
                .iter()
                .filter(|v| v.kind != Kind::Panel)
                .all(|v| {
                    let [a, b, c, d] = v.rect;
                    x + w <= a || y + h <= b || x >= a + c || y >= b + d
                })
        })
        .unwrap_or([60, 40, width, height]);
    let widget = Widget {
        style: Default::default(),
        image: (kind == Kind::Image).then_some(Skin {
            art: Artwork::Star,
            fit: Fit::Contain,
            border: None,
        }),
        list: (kind == Kind::List).then_some(Listing {
            source: Source::Fields,
            columns: 1,
            choices: vec![],
        }),
        id,
        kind,
        text,
        field,
        rect,
        action,
    };
    let index = if kind == Kind::Panel {
        0
    } else {
        page.widgets.len()
    };
    page.widgets.insert(index, widget);
    index
}

pub(super) fn editor(
    u: &mut Ui,
    p: &mut UiProgram,
    selected: &mut Option<usize>,
    widget: &mut Option<usize>,
    canvas: &mut page_canvas::Canvas,
    picker: &mut Picker,
    live: Option<&Panel>,
    i: usize,
) {
    let l = |k| tr(i, k);
    if selected.is_some_and(|n| n >= p.pages.len()) {
        *selected = None;
        *widget = None;
        canvas.cancel();
    }
    timeline::paragraph(u, l("pages"), 16., INK);
    for (n, page) in p.pages.iter().enumerate() {
        let name = format!("{} · {}", page.title, page.id);
        if timeline::button_row(u, &format!("page-{n}"), &name, *selected == Some(n), true) {
            *selected = Some(n);
            *widget = None;
            canvas.cancel();
        }
    }
    if timeline::button_row(
        u,
        "add-page",
        &format!("+ {}", l("page")),
        false,
        p.pages.len() < 8,
    ) {
        let n = (1..=9)
            .find(|n| p.pages.iter().all(|page| page.id != format!("page{n}")))
            .unwrap();
        p.pages.push(Page {
            id: format!("page{n}"),
            title: format!("{} {n}", l("page")),
            background: None,
            transition: None,
            overlay: false,
            widgets: Vec::new(),
        });
        *selected = Some(p.pages.len() - 1);
        *widget = None;
        canvas.cancel();
    }
    let Some(index) = *selected else {
        return;
    };
    let overlay_free = p
        .pages
        .iter()
        .enumerate()
        .all(|(n, page)| n == index || !page.overlay);
    let page = &mut p.pages[index];
    u.push_id(page.id.clone(), |u| {
        cast::field(u, "page-title", l("pageTitle"), &mut page.title, 40);
        components::page_settings(u, page, overlay_free, &p.accent, &p.ink, i);
    });
    let meter = p
        .fields
        .iter()
        .copied()
        .find(|f| gameplay::hud_meter::supports(*f));
    let kinds = [
        Kind::Text,
        Kind::Button,
        Kind::Bar,
        Kind::Panel,
        Kind::Image,
        Kind::List,
        Kind::Map,
        Kind::Gauge,
        Kind::Steps,
        Kind::Clock,
        Kind::Quest,
        Kind::Score,
    ];
    for row in kinds.chunks(if u.available_width() < 360. { 2 } else { 4 }) {
        let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
        let step = (r.width() + 6.) / row.len() as f32;
        for (n, &kind) in row.iter().enumerate() {
            let key = kind_key(kind);
            let allowed = page.widgets.len() < 32
                && (!matches!(kind, Kind::Bar | Kind::Gauge) || meter.is_some())
                && (!page.overlay || kind != Kind::List);
            if button(
                u,
                rect(r.left() + n as f32 * step, r.top(), step - 6., 44.),
                &format!("widget-add-{key}"),
                &format!("+ {}", l(key)),
                false,
                allowed,
            ) {
                *widget = Some(add_widget(page, kind, meter, i));
                canvas.cancel();
            }
        }
    }
    if live.is_none() {
        timeline::paragraph(u, l("replay"), 14., MUTED);
    }
    picker.poll(u, p, index, *widget, live);
    canvas.show(u, p, index, widget, live, i);
    let options = actions(p, index, i);
    let linked = p.pages.iter().enumerate().any(|(j, other)| {
        j != index
            && other.widgets.iter().any(|w| {
                matches!(&w.action,Some(Action::OpenPage(id)) if id==&p.pages[index].id)
                    || w.list.as_ref().is_some_and(|l| {
                        l.choices.iter().any(
                            |c| matches!(&c.action,Action::OpenPage(id) if id==&p.pages[index].id),
                        )
                    })
            })
    });
    let page = &mut p.pages[index];
    if timeline::button_row(u, "drop-page", l("dropPage"), false, !linked) {
        p.pages.remove(index);
        *selected = None;
        *widget = None;
        canvas.cancel();
        return;
    }
    if linked {
        timeline::paragraph(u, l("pageLinked"), 14., MUTED);
    }
    for (n, w) in page.widgets.iter().enumerate() {
        let name = format!("{} · {} · {}", w.id, l(kind_key(w.kind)), w.text);
        if timeline::button_row(u, &format!("widget-{n}"), &name, *widget == Some(n), true) {
            *widget = Some(n);
            canvas.cancel();
        }
    }
    let Some(j) = *widget else { return };
    if j >= page.widgets.len() {
        *widget = None;
        return;
    }
    if timeline::button_row(
        u,
        "copy-widget",
        l("widgetCopy"),
        false,
        page.widgets.len() < 32,
    ) {
        let mut copy = page.widgets[j].clone();
        copy.id = (1..=33)
            .map(|n| format!("w{n}"))
            .find(|id| page.widgets.iter().all(|w| w.id != *id))
            .unwrap();
        for k in 0..2 {
            copy.rect[k] = (copy.rect[k] + 25).min(1000 - copy.rect[k + 2]);
        }
        page.widgets.insert(j + 1, copy);
        *widget = Some(j + 1);
        canvas.cancel();
        return;
    }
    let w = &mut page.widgets[j];
    let bg = page.background.as_deref().unwrap_or(&p.surface);
    u.push_id((&page.id, w.id.clone()), |u| {
        properties(u, w, &p.fields, &options, i);
        if let Some(list) = &mut w.list {
            components::list_settings(u, list, &options, i)
        }
        if let Some(image) = &mut w.image {
            picker.properties(u, &page.id, &w.id, image, live, i)
        }
        styles(u, w, p.size, p.corner, bg, &p.accent, &p.ink, i);
    });
    let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
    let half = (r.width() - 6.) / 2.;
    for (n, key) in ["layerDown", "layerUp"].into_iter().enumerate() {
        let other = if n == 0 {
            j.checked_sub(1)
        } else {
            (j + 1 < page.widgets.len()).then_some(j + 1)
        };
        if button(
            u,
            rect(r.left() + n as f32 * (half + 6.), r.top(), half, 44.),
            key,
            l(key),
            false,
            other.is_some(),
        ) && let Some(k) = other
        {
            page.widgets.swap(j, k);
            *widget = Some(k);
            canvas.cancel();
        }
    }
    if timeline::button_row(u, "drop-widget", l("dropWidget"), false, true) {
        page.widgets.remove(j);
        *widget = None;
        canvas.cancel();
    }
}

fn properties(
    u: &mut Ui,
    w: &mut Widget,
    fields: &[Field],
    options: &[(Action, String)],
    i: usize,
) {
    let l = |k| tr(i, k);
    if matches!(w.kind, Kind::Text | Kind::Button) {
        cast::field(
            u,
            "widget-text",
            l(if w.kind == Kind::Button {
                "buttonLabel"
            } else {
                "widgetText"
            }),
            &mut w.text,
            128,
        );
    }
    // 旧版曾允许给任意类型绑定字段或动作。保留解除入口，避免必须删掉整个控件。
    if matches!(w.kind, Kind::Bar | Kind::Gauge | Kind::Text) || w.field.is_some() {
        let choices = fields
            .iter()
            .copied()
            .filter(|f| {
                w.kind == Kind::Text
                    || matches!(w.kind, Kind::Bar | Kind::Gauge)
                        && gameplay::hud_meter::supports(*f)
            })
            .collect::<Vec<_>>();
        let field = w.field.map(|f| serde_json::to_value(f).unwrap());
        let name = field
            .as_ref()
            .and_then(|v| v.as_str())
            .map_or("—", |k| tr(i, k));
        if timeline::button_row(
            u,
            "widget-field",
            &format!("{}   {name}", l("fields")),
            false,
            true,
        ) {
            let n = choices
                .iter()
                .position(|f| Some(*f) == w.field)
                .map_or(0, |k| k + 1);
            w.field = choices.get(n).copied().or_else(|| {
                if matches!(w.kind, Kind::Bar | Kind::Gauge) {
                    choices.first().copied()
                } else {
                    None
                }
            });
        }
    }
    if w.kind == Kind::Button || w.action.is_some() {
        let current = options.iter().position(|a| Some(&a.0) == w.action.as_ref());
        let name = current.map_or("—", |n| options[n].1.as_str());
        if timeline::button_row(
            u,
            "widget-action",
            &format!("{}   {name}", l("action")),
            false,
            true,
        ) {
            w.action = (w.kind == Kind::Button).then(|| {
                options[current.map_or(0, |n| (n + 1) % options.len())]
                    .0
                    .clone()
            });
        }
    }
    for (axis, name) in ["X", "Y", l("width"), l("height")].into_iter().enumerate() {
        let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
        text(
            u,
            rect(r.left(), r.top(), r.width() - 102., 44.),
            &format!("{}   {:.1}%", name, w.rect[axis] as f32 / 10.),
            14.,
            false,
            INK,
        );
        for (step, label) in [(-10, "−"), (10, "+")] {
            let mut next = w.rect;
            page_canvas::adjust(&mut next, axis, step);
            if w.kind == Kind::List && (next[2] < 500 || next[3] < 220) {
                next = w.rect;
            }
            if button(
                u,
                rect(
                    r.right() - if step < 0 { 96. } else { 46. },
                    r.top(),
                    44.,
                    44.,
                ),
                &format!("rect-{axis}-{label}"),
                label,
                false,
                next != w.rect,
            ) {
                w.rect = next;
            }
        }
    }
}

// 与作品主题共用色板。选色只改当前控件，恢复默认后继续跟随全局主题。
fn styles(
    u: &mut Ui,
    w: &mut Widget,
    size: u8,
    corner: u8,
    bg: &str,
    accent_color: &str,
    ink_color: &str,
    i: usize,
) {
    let l = |k| tr(i, k);
    let kind = w.kind;
    let st = &mut w.style;
    let row = u.allocate_space(vec2(u.available_width(), 48.)).1;
    for (n, (surface, ink, accent)) in PALETTES.into_iter().enumerate() {
        let r = rect(
            row.left() + row.width() * n as f32 / 5.,
            row.top(),
            row.width() / 5. - 4.,
            44.,
        );
        let (a, b, enabled) = match kind {
            Kind::Text => (surface, ink, true),
            Kind::Button => (accent, surface, true),
            Kind::Panel => (surface, ink, true),
            Kind::Bar => (accent, surface, gameplay::hud::contrast(accent, bg)),
            Kind::Image => (accent, surface, true),
            _ => (
                surface,
                ink,
                gameplay::hud::contrast(accent_color, surface)
                    && gameplay::hud::contrast(ink_color, surface),
            ),
        };
        fill(u, r, 8, hud::color(a));
        if matches!(kind, Kind::Text | Kind::Button) {
            center(u, r, "Aa", 16., true, hud::color(b));
        }
        if !enabled {
            center(u, r, "×", 18., true, hud::color(b));
        }
        if hit(u, r, ("style-palette", n), a, enabled) {
            st.fill = Some(a.to_owned());
            st.ink = matches!(kind, Kind::Text | Kind::Button).then(|| b.to_owned());
        }
    }
    if matches!(kind, Kind::Text | Kind::Button) {
        let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
        let align = st.align.unwrap_or(if kind == Kind::Button {
            Align::Center
        } else {
            Align::Left
        });
        for (n, (a, key)) in [
            (Align::Left, "alignLeft"),
            (Align::Center, "center"),
            (Align::Right, "alignRight"),
        ]
        .into_iter()
        .enumerate()
        {
            let width = (r.width() + 6.) / 3.;
            if button(
                u,
                rect(r.left() + width * n as f32, r.top(), width - 6., 44.),
                key,
                l(key),
                align == a,
                true,
            ) {
                st.align = Some(a)
            }
        }
    }
    for (key, property, base, lo, hi) in [
        ("size", &mut st.size, size, 12, 32),
        ("corner", &mut st.corner, corner, 0, 20),
    ] {
        if kind == Kind::Image
            || key == "size" && matches!(kind, Kind::Bar | Kind::Panel | Kind::Map | Kind::Steps)
            || key == "corner" && kind == Kind::Text && st.fill.is_none()
        {
            continue;
        }
        let n = property.unwrap_or(base);
        let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
        text(
            u,
            rect(r.left(), r.top(), r.width() - 102., 44.),
            &format!("{}   {}", l(key), n),
            14.,
            false,
            INK,
        );
        for (step, label) in [(-1, "−"), (1, "+")] {
            let next = n.saturating_add_signed(step).clamp(lo, hi);
            if button(
                u,
                rect(
                    r.right() - if step < 0 { 96. } else { 46. },
                    r.top(),
                    44.,
                    44.,
                ),
                &format!("style-{key}-{label}"),
                label,
                false,
                next != n,
            ) {
                *property = Some(next);
            }
        }
    }
    if timeline::button_row(
        u,
        "widget-reset",
        &format!("{} · {}", l("reset"), l("theme")),
        false,
        *st != Default::default(),
    ) {
        *st = Default::default();
    }
}
