//! 检查器只编辑草稿。选图完成时再次核对项目里的页和控件，避免异步结果覆盖别的选择。
use super::*;
fn row(u: &mut Ui, id: &str, key: &str, value: &str, i: usize, enabled: bool) -> bool {
    timeline::button_row(u, id, &format!("{}   {value}", tr(i, key)), false, enabled)
}
fn step(u: &mut Ui, id: &str, label: &str, value: u16, max: u16, inc: u16) -> u16 {
    let r = u.allocate_space(vec2(u.available_width(), 48.)).1;
    text(
        u,
        rect(r.left(), r.top(), r.width() - 100., 44.),
        &format!("{label}   {value}"),
        14.,
        false,
        INK,
    );
    for (x, caption, next) in [
        (96., "−", value.saturating_sub(inc)),
        (46., "+", value.saturating_add(inc).min(max)),
    ] {
        if button(
            u,
            rect(r.right() - x, r.top(), 44., 44.),
            &format!("{id}-{caption}"),
            caption,
            false,
            next != value,
        ) {
            return next;
        }
    }
    value
}
pub(super) fn page_settings(
    u: &mut Ui,
    page: &mut Page,
    free: bool,
    accent: &str,
    ink: &str,
    i: usize,
) {
    let v = page.transition.map_or("off", |t| match t.effect {
        Effect::Fade => "fade",
        Effect::Slide => "slide",
        Effect::Zoom => "zoom",
    });
    if row(u, "enter", "transition", tr(i, v), i, true) {
        let ms = page.transition.map_or(240, |t| t.ms);
        page.transition = match page.transition.map(|t| t.effect) {
            None => Some(Effect::Fade),
            Some(Effect::Fade) => Some(Effect::Slide),
            Some(Effect::Slide) => Some(Effect::Zoom),
            Some(Effect::Zoom) => None,
        }
        .map(|effect| Entrance { effect, ms });
    }
    if let Some(e) = &mut page.transition {
        e.ms = step(
            u,
            "duration",
            &format!("{} (ms)", tr(i, "duration")),
            e.ms,
            800,
            40,
        )
        .max(80);
    }
    let allowed = page.overlay
        || (free
            && !page.widgets.iter().any(|w| {
                w.kind == Kind::List || matches!(w.action, Some(Action::Close | Action::Resume))
            }));
    if row(
        u,
        "overlay",
        "overlay",
        tr(i, if page.overlay { "on" } else { "off" }),
        i,
        allowed,
    ) {
        page.overlay = !page.overlay
    }
    let mut colors = vec![None];
    colors.extend(
        PALETTES
            .iter()
            .map(|p| p.0)
            .filter(|v| gameplay::hud::contrast(ink, v) && gameplay::hud::contrast(accent, v))
            .map(|v| Some(v.to_string())),
    );
    if row(
        u,
        "page-color",
        "pageBackground",
        page.background.as_deref().unwrap_or(tr(i, "inherit")),
        i,
        true,
    ) {
        page.background = colors[colors
            .iter()
            .position(|v| *v == page.background)
            .map_or(0, |n| (n + 1) % colors.len())]
        .clone()
    }
}

pub(super) fn list_settings(
    u: &mut Ui,
    list: &mut Listing,
    actions: &[(Action, String)],
    i: usize,
) {
    let sources = [
        (Source::Fields, "listFields"),
        (Source::Chapters, "listChapters"),
        (Source::Roster, "widgetRoster"),
        (Source::Bag, "listBag"),
        (Source::Shop, "listShop"),
        (Source::Choices, "listChoices"),
    ];
    let current = sources.iter().position(|(s, _)| *s == list.source).unwrap();
    if row(u, "source", "source", tr(i, sources[current].1), i, true) {
        let allowed = |s| match s {
            Source::Bag => actions.iter().any(|a| a.0 == Action::Bag),
            Source::Shop => actions.iter().any(|a| a.0 == Action::Shop),
            _ => true,
        };
        list.source = (1..=sources.len())
            .map(|n| sources[(current + n) % sources.len()].0)
            .find(|s| allowed(*s))
            .unwrap();
        list.choices.clear();
        if list.source == Source::Choices {
            list.choices.push(Choice {
                label: tr(i, "back").into(),
                action: Action::Close,
            })
        }
    }
    if row(u, "columns", "columns", &list.columns.to_string(), i, true) {
        list.columns = list.columns % 3 + 1
    }
    if list.source != Source::Choices {
        return;
    }
    let mut drop = None;
    let can_delete = list.choices.len() > 1;
    for (n, c) in list.choices.iter_mut().enumerate() {
        u.push_id(("choice", n), |u| {
            cast::field(u, "choice-label", tr(i, "widgetChoice"), &mut c.label, 40);
            let current = actions.iter().position(|a| a.0 == c.action);
            if row(
                u,
                "choice-action",
                "action",
                current.map_or("—", |n| actions[n].1.as_str()),
                i,
                true,
            ) {
                c.action = actions[current.map_or(0, |n| (n + 1) % actions.len())]
                    .0
                    .clone()
            }
            if timeline::button_row(u, "drop", tr(i, "removeChoice"), false, can_delete) {
                drop = Some(n)
            }
        });
    }
    if let Some(n) = drop {
        list.choices.remove(n);
    }
    if timeline::button_row(
        u,
        "more",
        tr(i, "addChoice"),
        false,
        list.choices.len() < 24,
    ) {
        let label = (1..=25)
            .map(|n| format!("{} {n}", tr(i, "widgetChoice")))
            .find(|s| list.choices.iter().all(|v| &v.label != s))
            .unwrap();
        list.choices.push(Choice {
            label,
            action: Action::Close,
        });
    }
}

#[derive(Default)]
pub(in super::super) struct Picker {
    #[cfg(target_os = "android")]
    pending: Option<(String, String, Skin, crate::asset_panel::MobilePick)>,
    error: bool,
}
impl Picker {
    #[cfg(target_os = "android")]
    pub(super) fn poll(
        &mut self,
        u: &mut Ui,
        p: &mut UiProgram,
        index: usize,
        selected: Option<usize>,
        live: Option<&Panel>,
    ) {
        use crate::asset_panel::PickStatus;
        let Some((page, id, original, mut task)) = self.pending.take() else {
            return;
        };
        let current = &mut p.pages[index];
        let Some(w) = selected.and_then(|n| current.widgets.get_mut(n)) else {
            return;
        };
        if current.id != page || w.id != id || w.image.as_ref() != Some(&original) {
            return;
        }
        match task.poll() {
            Ok(PickStatus::Pending) => {
                self.pending = Some((page, id, original, task));
                u.ctx().request_repaint_after(Duration::from_millis(150));
            }
            Ok(PickStatus::Cancelled) => {}
            Ok(PickStatus::Ready) => {
                let art = match (task.files(), live) {
                    ([path], Some(panel)) => panel.book.import_ui_png(path).ok(),
                    _ => None,
                };
                self.error = art.is_none();
                if let Some(art) = art {
                    w.image = Some(Skin {
                        art,
                        fit: Fit::Contain,
                        border: None,
                    });
                }
            }
            Err(_) => self.error = true,
        }
    }
    #[cfg(not(target_os = "android"))]
    pub(super) fn poll(
        &mut self,
        u: &mut Ui,
        p: &mut UiProgram,
        index: usize,
        selected: Option<usize>,
        live: Option<&Panel>,
    ) {
        let Some(w) = selected
            .and_then(|n| p.pages[index].widgets.get_mut(n))
            .filter(|w| w.kind == Kind::Image)
        else {
            return;
        };
        let paths = u.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect::<Vec<_>>()
        });
        if paths.is_empty() {
            return;
        }
        let art = match (paths.as_slice(), live) {
            ([path], Some(panel)) => panel.book.import_ui_png(path).ok(),
            _ => None,
        };
        self.error = art.is_none();
        if let Some(art) = art {
            w.image = Some(Skin {
                art,
                fit: Fit::Contain,
                border: None,
            });
        }
    }
    pub(super) fn properties(
        &mut self,
        u: &mut Ui,
        _page: &str,
        _id: &str,
        image: &mut Skin,
        _live: Option<&Panel>,
        i: usize,
    ) {
        let art = match image.art {
            Artwork::Frame => "frameSkin",
            Artwork::Badge => "badgeSkin",
            Artwork::Star => "starSkin",
            Artwork::Heart => "heartSkin",
            Artwork::Png { .. } => "PNG",
        };
        if row(
            u,
            "art",
            "skin",
            if art == "PNG" { "PNG" } else { tr(i, art) },
            i,
            true,
        ) {
            let art = match image.art {
                Artwork::Frame => Artwork::Badge,
                Artwork::Badge => Artwork::Star,
                Artwork::Star => Artwork::Heart,
                _ => Artwork::Frame,
            };
            *image = if art == Artwork::Frame {
                Skin {
                    art,
                    fit: Fit::Nine,
                    border: Some([12; 4]),
                }
            } else {
                Skin {
                    art,
                    fit: Fit::Contain,
                    border: None,
                }
            };
            self.error = false;
        }
        #[cfg(target_os = "android")]
        if timeline::button_row(
            u,
            "choose",
            tr(i, "pickPng"),
            false,
            _live.is_some() && self.pending.is_none(),
        ) {
            self.error = false;
            match crate::asset_panel::MobilePick::begin() {
                Ok(task) => {
                    self.pending = Some((_page.into(), _id.into(), image.clone(), task));
                    u.ctx().request_repaint();
                }
                Err(_) => self.error = true,
            }
        }
        #[cfg(not(target_os = "android"))]
        timeline::paragraph(u, tr(i, "dropPng"), 14., MUTED);
        if self.error {
            timeline::paragraph(u, tr(i, "badPng"), 14., AMBER)
        }
        let [w, h] = image.art.pixels().map(|n| n as u16);
        let (key, next) = match image.fit {
            Fit::Contain => ("fitContain", Fit::Cover),
            Fit::Cover => ("fitCover", Fit::Stretch),
            Fit::Stretch => ("fitStretch", Fit::Nine),
            Fit::Nine => ("fitNine", Fit::Contain),
        };
        if timeline::button_row(u, "fit", tr(i, key), false, true) {
            image.fit = next;
            image.border = (next == Fit::Nine).then_some([w / 4, h / 4, w / 4, h / 4]);
        }
        if let Some(b) = &mut image.border {
            for (n, edge) in ["←", "↑", "→", "↓"].iter().enumerate() {
                let max = [w, h][n % 2] - 1 - b[(n + 2) % 4];
                b[n] = step(
                    u,
                    &format!("border{n}"),
                    &format!("{} {edge}", tr(i, "sliceBorder")),
                    b[n],
                    max,
                    1,
                );
            }
        }
    }
}
