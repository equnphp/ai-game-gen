//! 自定义游戏页面的基础编辑入口。先保证页面、控件和动作可手改，复杂画布编辑后续接在同一数据上。
use super::*;
use gameplay::hud::{
    copy::tr,
    pages::{Action, Kind, Page, Widget},
};

pub(super) fn editor(
    u: &mut Ui,
    p: &mut UiProgram,
    selected: &mut Option<usize>,
    widget_selected: &mut Option<usize>,
    i: usize,
    enabled: bool,
) {
    let l = |k| tr(i, k);
    if selected.is_some_and(|n| n >= p.pages.len()) {
        *selected = None;
        *widget_selected = None;
    }
    timeline::paragraph(u, l("layout"), 16., INK);
    for (n, page) in p.pages.iter().enumerate() {
        let name = if page.title.is_empty() {
            format!("{} {}", l("name"), n + 1)
        } else {
            page.title.clone()
        };
        if timeline::button_row(
            u,
            &format!("page-{n}"),
            &name,
            *selected == Some(n),
            enabled,
        ) {
            *selected = Some(n);
        }
    }
    if enabled
        && timeline::button_row(
            u,
            "add-page",
            &format!("+ {}", l("add")),
            false,
            p.pages.len() < 8,
        )
    {
        let id = (1..=9)
            .map(|n| format!("page{n}"))
            .find(|id| p.pages.iter().all(|page| &page.id != id))
            .unwrap();
        p.pages.push(Page {
            id,
            title: format!("{} {}", l("name"), p.pages.len() + 1),
            background: None,
            widgets: Vec::new(),
        });
        *selected = Some(p.pages.len() - 1);
    }
    let Some(index) = *selected else {
        return;
    };
    let first_field = p.fields.first().copied();
    let fields = p.fields.clone();
    let first_page = p
        .pages
        .iter()
        .find(|page| p.pages[index].id != page.id)
        .map(|page| page.id.clone());
    let Some(page) = p.pages.get_mut(index) else {
        *selected = None;
        return;
    };
    let mut drop_page = false;
    let mut add = None;
    let mut drop_widget = None;
    let _ = cast::field(u, "page-title", l("name"), &mut page.title, 40);
    let kinds = [
        (Kind::Text, "text"),
        (Kind::Button, "button"),
        (Kind::Bar, "bar"),
        (Kind::Panel, "panel"),
    ];
    let row = u.allocate_space(vec2(u.available_width(), 46.)).1;
    let width = (row.width() - 18.) / 4.;
    for (n, (kind, name)) in kinds.into_iter().enumerate() {
        if button(
            u,
            rect(row.left() + n as f32 * (width + 6.), row.top(), width, 44.),
            &format!("add-widget-{name}"),
            &format!("+ {name}"),
            false,
            enabled && page.widgets.len() < 32,
        ) {
            add = Some(kind);
        }
    }
    if enabled && timeline::button_row(u, "drop-page", &format!("− {}", l("remove")), false, true)
    {
        drop_page = true;
    }
    for (n, widget) in page.widgets.iter().enumerate() {
        let label = format!(
            "{} · {} · {}",
            widget.id,
            widget_kind(widget.kind),
            widget.text
        );
        if timeline::button_row(
            u,
            &format!("widget-{n}"),
            &label,
            *widget_selected == Some(n),
            enabled,
        ) {
            *widget_selected = Some(n);
        }
    }
    if let Some(index) = *widget_selected {
        if index >= page.widgets.len() {
            *widget_selected = None;
        } else {
            let w = &mut page.widgets[index];
            let _ = cast::field(u, "widget-text", l("name"), &mut w.text, 128);
            let field_name = w
                .field
                .map(|f| format!("{f:?}"))
                .unwrap_or_else(|| "—".into());
            if timeline::button_row(
                u,
                "widget-field",
                &format!("field  {field_name}"),
                false,
                enabled,
            ) {
                w.field = if let Some(current) = w.field {
                    let next = fields
                        .iter()
                        .position(|f| *f == current)
                        .map_or(0, |n| n + 1);
                    fields.get(next).copied()
                } else {
                    fields.first().copied()
                };
            }
            let action_name = match &w.action {
                None => "—".to_string(),
                Some(Action::Resume) => "resume".into(),
                Some(Action::Menu) => "menu".into(),
                Some(Action::Bag) => "bag".into(),
                Some(Action::Shop) => "shop".into(),
                Some(Action::Help) => "help".into(),
                Some(Action::Settings) => "settings".into(),
                Some(Action::OpenPage(id)) => format!("openPage {id}"),
                Some(Action::Close) => "close".into(),
                Some(Action::Popup) => "popup".into(),
            };
            if enabled
                && timeline::button_row(
                    u,
                    "widget-action",
                    &format!("action  {action_name}"),
                    false,
                    true,
                )
            {
                w.action = Some(match w.action {
                    None => Action::Resume,
                    Some(Action::Resume) => Action::Menu,
                    Some(Action::Menu) => Action::Bag,
                    Some(Action::Bag) => Action::Shop,
                    Some(Action::Shop) => Action::Help,
                    Some(Action::Help) => Action::Settings,
                    Some(Action::Settings) => {
                        Action::OpenPage(first_page.clone().unwrap_or_default())
                    }
                    Some(Action::OpenPage(_)) => Action::Close,
                    Some(Action::Close) => Action::Popup,
                    Some(Action::Popup) => Action::Resume,
                });
            }
            for (axis, name) in ["x", "y", "w", "h"].into_iter().enumerate() {
                let row = u.allocate_space(vec2(u.available_width(), 44.)).1;
                text(
                    u,
                    rect(row.left(), row.top(), row.width() - 102., 44.),
                    &format!("{name}  {}", w.rect[axis]),
                    14.,
                    false,
                    INK,
                );
                for (delta, label) in [(-10i16, "−"), (10, "+")] {
                    if button(
                        u,
                        rect(
                            row.right() - if delta < 0 { 96. } else { 46. },
                            row.top(),
                            44.,
                            44.,
                        ),
                        &format!("rect-{axis}-{label}"),
                        label,
                        false,
                        enabled,
                    ) {
                        w.rect[axis] = ((w.rect[axis] as i16) + delta).clamp(0, 1000) as u16;
                    }
                }
            }
            if enabled
                && timeline::button_row(
                    u,
                    "drop-widget",
                    &format!("− {}", l("remove")),
                    false,
                    true,
                )
            {
                drop_widget = Some(index);
            }
        }
    }
    if let Some(kind) = add {
        let id = (1..=40)
            .map(|n| format!("w{n}"))
            .find(|id| page.widgets.iter().all(|w| &w.id != id))
            .unwrap();
        let text = match kind {
            Kind::Text => l("name").to_owned(),
            Kind::Button => l("add").to_owned(),
            _ => String::new(),
        };
        let action = (kind == Kind::Button).then_some(Action::Resume);
        let field = (kind == Kind::Bar)
            .then(|| p.fields.first().copied())
            .flatten();
        page.widgets.push(Widget {
            id,
            kind,
            text,
            field,
            rect: [80, 140 + (page.widgets.len() as u16 % 4) * 180, 360, 100],
            action,
        });
    }
    if let Some(n) = drop_widget {
        page.widgets.remove(n);
    }
    if drop_page {
        p.pages.remove(index);
        *selected = None;
        *widget_selected = None;
    }
}

fn widget_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "text",
        Kind::Button => "button",
        Kind::Bar => "bar",
        Kind::Panel => "panel",
    }
}
