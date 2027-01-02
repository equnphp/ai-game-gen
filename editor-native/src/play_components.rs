//! 作品内的复合控件。列表只发出已有动作，购买仍须进入商店，按原账本确认。
use super::*;
use gameplay::hud::pages::{Kind, Listing, Source, Widget};

type Row = (String, Option<Action>);
fn entries(list: &Listing, p: &UiProgram, live: Option<&Panel>, i: usize) -> Vec<Row> {
    if list.source == Source::Choices {
        return list
            .choices
            .iter()
            .map(|v| (v.label.clone(), Some(v.action.clone())))
            .collect();
    }
    let Some(panel) = live else { return vec![] };
    let s = &panel.session;
    let stage = panel.chapter_index();
    match list.source {
        Source::Fields => p
            .fields
            .iter()
            .filter_map(|f| {
                f.read(s, &panel.spec, stage, i).map(|v| {
                    let name = serde_json::to_value(f).unwrap_or_default();
                    // 已经包含标签的绑定直接复用读数，不依赖本地化文本做前缀猜测。
                    if matches!(f, Field::Rank | Field::Allies | Field::Hostiles | Field::ReadyIn
                        | Field::Gates | Field::Laps | Field::Stamina) {
                        (v, None)
                    } else {
                        (format!("{}   {v}", tr(i, name.as_str().unwrap_or_default())), None)
                    }
                })
            })
            .collect(),
        Source::Chapters => panel
            .spec
            .levels()
            .enumerate()
            .map(|(n, l)| {
                (
                    format!(
                        "{} {:02}  {}",
                        if n == stage { "▶" } else { " " },
                        n + 1,
                        l.title
                    ),
                    None,
                )
            })
            .collect(),
        Source::Roster => s.roster_rows(i).into_iter().map(|v| (v, None)).collect(),
        Source::Shop | Source::Bag => {
            let shop = list.source == Source::Shop;
            let mut rows = vec![];
            if !p.menu.items.is_empty() {
                let wallet = panel.interface.modal.wallet.as_ref().filter(|_| {
                    panel
                        .interface
                        .draft
                        .definition
                        .as_ref()
                        .is_some_and(|u| u.menu == p.menu)
                });
                if let Some(w) = wallet {
                    for item in &p.menu.items {
                        let owned = w.count(item.id);
                        if shop {
                            rows.push((
                                format!(
                                    "{} · {} {} · {} {}",
                                    item.name,
                                    item.price,
                                    tr(i, "coins"),
                                    tr(i, "stock"),
                                    item.stock.saturating_sub(owned)
                                ),
                                Some(Action::Shop),
                            ))
                        } else if owned > 0 {
                            rows.push((format!("{} × {owned}", item.name), Some(Action::Bag)))
                        }
                    }
                } else if shop {
                    for item in &p.menu.items {
                        rows.push((
                            format!("{} · {} {}", item.name, item.price, tr(i, "coins")),
                            Some(Action::Shop),
                        ))
                    }
                } else {
                    rows.push((tr(i, "bag").into(), Some(Action::Bag)))
                }
            }
            if !shop {
                if let gameplay::Frame::Campaign(c) = s.active().1 {
                    for (id, count) in &c.inventory {
                        rows.push((
                            format!("{} #{id} × {count}", tr(i, "material")),
                            Some(Action::Bag),
                        ))
                    }
                }
                if let Some(v) = Field::Pickups.read(s, &panel.spec, stage, i) {
                    rows.push((v, Some(Action::Bag)))
                }
            }
            rows
        }
        Source::Choices => unreachable!(),
    }
}

fn grid(
    u: &Ui,
    r: Rect,
    w: &Widget,
    p: &UiProgram,
    live: Option<&Panel>,
    i: usize,
    interactive: bool,
    ink: Color32,
    bg: Color32,
    size: f32,
) -> Option<Action> {
    let list = w.list.as_ref()?;
    let data = entries(list, p, live, i);
    if data.is_empty() {
        center(
            u,
            r,
            tr(
                i,
                if live.is_some() {
                    "listEmpty"
                } else {
                    "replay"
                },
            ),
            size,
            false,
            ink,
        );
        return None;
    }
    let cols = (list.columns as usize).min((r.width() / 84.).floor().max(1.) as usize);
    let lines = ((r.height() - 4.) / 48.).floor().max(1.) as usize;
    let paged = data.len() > cols * lines;
    let count = cols
        * if paged {
            lines.saturating_sub(1).max(1)
        } else {
            lines
        };
    let pages = data.len().div_ceil(count);
    // 每个运行代和页面各自保存浏览位置，窗口缩放与交易减项后收回过期页码。
    let id = u.make_persistent_id(("game-list", live.map(|a| a.session.cursor().run), &w.id));
    let page = if interactive {
        u.ctx()
            .data(|d| d.get_temp::<usize>(id))
            .unwrap_or(0)
            .min(pages - 1)
    } else {
        0
    };
    let accent = color(&p.accent);
    let width = (r.width() - 4.) / cols as f32;
    let mut chosen = None;
    for (n, (name, action)) in data.iter().skip(page * count).take(count).enumerate() {
        let cell = rect(
            r.left() + 4. + width * (n % cols) as f32,
            r.top() + 4. + 48. * (n / cols) as f32,
            width - 4.,
            44.,
        );
        if cell.bottom() > r.bottom() {
            break;
        }
        fill(u, cell, 6, blend(bg, ink, 0.08));
        center(
            u,
            cell.shrink(3.),
            name,
            size,
            action.is_some(),
            if action.is_some() { accent } else { ink },
        );
        if interactive && action.is_some() && hit(u, cell, (id, page, n), name, true) {
            chosen = action.clone()
        }
    }
    if paged && r.height() >= 96. && r.width() >= 104. {
        let y = r.bottom() - 48.;
        for (n, k, txt, allowed) in [
            (0, "firstPage", "‹", page > 0),
            (1, "nextPage", "›", page + 1 < pages),
        ] {
            let b = rect(
                if n == 0 {
                    r.left() + 4.
                } else {
                    r.right() - 48.
                },
                y,
                44.,
                44.,
            );
            fill(u, b, 6, blend(bg, ink, if allowed { 0.16 } else { 0.04 }));
            center(
                u,
                b,
                txt,
                22.,
                true,
                if allowed {
                    accent
                } else {
                    blend(bg, ink, 0.45)
                },
            );
            if interactive && hit(u, b, (id, k), tr(i, k), allowed) {
                let next = if n == 0 {
                    page.saturating_sub(1)
                } else {
                    page + 1
                };
                u.ctx().data_mut(|d| d.insert_temp(id, next));
                u.ctx().request_repaint();
            }
        }
        center(
            u,
            rect(r.left() + 49., y, r.width() - 98., 44.),
            &format!("{}/{}", page + 1, pages),
            12.,
            true,
            ink,
        );
    }
    chosen
}

pub(in super::super) fn chart(u: &Ui, r: Rect, c: gameplay::hud_live::Chart, ink: Color32, accent: Color32) {
    let mut range = Rect::NOTHING;
    for point in c
        .lines
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .chain(c.dots.iter().map(|&(p, _)| p))
    {
        range.extend_with(egui::pos2(point[0], point[1]));
    }
    let bounds = r.shrink(7.);
    let scale =
        (bounds.width() / range.width().max(1.)).min(bounds.height() / range.height().max(1.));
    let map = |[x, y]: [f32; 2]| bounds.center() + (egui::pos2(x, y) - range.center()) * scale;
    let painter = u.painter().with_clip_rect(r);
    for (a, b) in c.lines {
        painter.line_segment([map(a), map(b)], Stroke::new(2., ink.gamma_multiply(0.55)));
    }
    for (pt, mine) in c.dots {
        painter.circle_filled(
            map(pt),
            if mine { 4. } else { 2.5 },
            if mine { accent } else { ink },
        );
        if mine {
            painter.circle_stroke(map(pt), 6., Stroke::new(1., accent));
        }
    }
}
pub(super) fn draw(
    u: &Ui,
    r: Rect,
    p: &UiProgram,
    w: &Widget,
    live: Option<&Panel>,
    i: usize,
    interactive: bool,
    background: Color32,
    size: f32,
) -> Option<Action> {
    let bg = w.style.fill.as_deref().map(color).unwrap_or(background);
    let ink = color(w.style.ink.as_deref().unwrap_or(&p.ink));
    let accent = color(&p.accent);
    if let Some(image) = &w.image {
        super::skin::draw(
            u,
            r,
            image,
            live,
            w.style.fill.as_deref().map(color).unwrap_or(accent),
            i,
        );
        return None;
    }
    fill(u, r, w.style.corner.unwrap_or(p.corner), bg);
    if w.kind == Kind::List {
        return grid(u, r, w, p, live, i, interactive, ink, bg, size);
    }
    let inner = r.shrink2(vec2(5., 3.).min(r.size() * 0.2));
    let value = live.and_then(|panel| {
        let session = &panel.session;
        let stage = panel.chapter_index();
        match w.kind {
            Kind::Map => {
                let data = session.chart();
                if data.lines.is_empty() && data.dots.is_empty() || r.width().min(r.height()) < 15.
                {
                    return None;
                }
                chart(u, r, data, ink, accent);
                Some(String::new())
            }
            Kind::Gauge => {
                let (now, max) = gameplay::hud_meter::read(w.field?, session, &panel.spec, stage)?;
                let portion = now as f32 / max as f32;
                let radius = inner.width().min(inner.height()) * 0.45;
                let stroke = (radius * 0.16).clamp(1., 9.);
                let painter = u.painter().with_clip_rect(r);
                painter.circle_stroke(
                    r.center(),
                    radius,
                    Stroke::new(stroke, blend(bg, ink, 0.18)),
                );
                if portion > 0. {
                    let points = (0..=48)
                        .map(|n| {
                            let a = std::f32::consts::TAU * (portion * n as f32 / 48. - 0.25);
                            r.center() + vec2(a.cos(), a.sin()) * radius
                        })
                        .collect();
                    painter.add(egui::Shape::line(points, Stroke::new(stroke, accent)));
                }
                if radius > 15. {
                    center(
                        u,
                        Rect::from_center_size(r.center(), vec2(radius * 1.55, radius)),
                        &format!("{now}/{max}"),
                        size,
                        true,
                        ink,
                    )
                }
                Some(String::new())
            }
            Kind::Steps => {
                let count = panel.spec.chapters.len() + 1;
                let y = inner.center().y;
                let gap = inner.width() / count as f32;
                let pos = |n: usize| egui::pos2(inner.left() + (n as f32 + 0.5) * gap, y);
                let painter = u.painter().with_clip_rect(r);
                painter.line_segment(
                    [pos(0), pos(count - 1)],
                    Stroke::new(2., blend(bg, ink, 0.3)),
                );
                for n in 0..count {
                    let radius = (gap * 0.35).min(inner.height() * 0.4).min(18.);
                    painter.circle_filled(
                        pos(n),
                        radius,
                        if n <= stage {
                            accent
                        } else {
                            blend(bg, ink, 0.22)
                        },
                    );
                    if n == stage {
                        painter.circle_stroke(pos(n), radius + 2., Stroke::new(1., accent));
                    }
                    if radius >= 8. {
                        center(
                            u,
                            Rect::from_center_size(pos(n), vec2(radius * 1.6, radius * 2.)),
                            &(n + 1).to_string(),
                            size,
                            true,
                            if n <= stage { bg } else { ink },
                        );
                    }
                }
                Some(String::new())
            }
            Kind::Score => Some(session.hud_score(i)),
            Kind::Clock => session.hud_clock(),
            Kind::Quest => session.hud_quest(&panel.spec, i),
            _ => None,
        }
    });
    let value = value
        .as_deref()
        .unwrap_or_else(|| tr(i, "componentMissing"));
    if !value.is_empty() {
        center(u, inner, value, size, true, ink)
    }
    None
}
