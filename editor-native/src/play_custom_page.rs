//! 工作流和玩家菜单共用坐标与绘制。编辑预览只读已提交帧，绝不触发交易或切换页面。
use super::*;
use gameplay::hud::pages::{Align, Kind, Page as Definition};

pub(in super::super) fn page_rect(area: Rect, [x, y, w, h]: [u16; 4]) -> Rect {
    let unit = area.size() / 1000.;
    Rect::from_min_size(
        area.min + vec2(unit.x * x as f32, unit.y * y as f32),
        vec2(unit.x * w as f32, unit.y * h as f32),
    )
}

// 热区尽量扩大到 44 点，但不覆盖其他按钮的可见部分。
fn touch_rect(area: Rect, r: Rect, others: impl Iterator<Item = Rect>) -> Rect {
    let size = r.size().max(vec2(44., 44.)).min(area.size());
    let origin = (r.center() - size * 0.5).max(area.min).min(area.max - size);
    let mut target = Rect::from_min_size(origin, size);
    for other in others {
        if !target.intersects(other) {
            continue;
        }
        if other.right() <= r.left() {
            target.min.x = target.left().max(other.right())
        } else if other.left() >= r.right() {
            target.max.x = target.right().min(other.left())
        } else if other.bottom() <= r.top() {
            target.min.y = target.top().max(other.bottom())
        } else if other.top() >= r.bottom() {
            target.max.y = target.bottom().min(other.top())
        }
    }
    target
}

pub(in super::super) fn paint_page(
    u: &Ui,
    area: Rect,
    p: &UiProgram,
    page: &Definition,
    live: Option<&Panel>,
    i: usize,
    interactive: bool,
) -> Option<Action> {
    let bg = color(page.background.as_deref().unwrap_or(&p.surface));
    let ink = color(&p.ink);
    let accent = color(&p.accent);
    fill(u, area, p.corner, bg);
    let mut action = None;
    for widget in &page.widgets {
        let r = page_rect(area, widget.rect);
        let style = &widget.style;
        let corner = style.corner.unwrap_or(p.corner);
        let tint = style.fill.as_deref().map(color);
        let label_color = style.ink.as_deref().map(color);
        let large = if interactive && live.is_some_and(|panel| panel.interface.large) {
            3
        } else {
            0
        };
        let size = style.size.map_or(p.size, |v| v + large) as f32;
        let align = match style.align {
            Some(Align::Right) => Align2::RIGHT_CENTER,
            Some(Align::Center) => Align2::CENTER_CENTER,
            None if widget.kind == Kind::Button => Align2::CENTER_CENTER,
            _ => Align2::LEFT_CENTER,
        };
        let data = live.zip(widget.field);
        match widget.kind {
            Kind::Panel => fill(u, r, corner, tint.unwrap_or_else(|| blend(bg, ink, 0.08))),
            Kind::Text => {
                if let Some(c) = tint {
                    fill(u, r, corner, c);
                }
                let value = data.and_then(|(panel, f)| {
                    f.read(&panel.session, &panel.spec, panel.chapter_index(), i)
                });
                let fallback = if widget.field.is_some() {
                    "—"
                } else {
                    widget.text.as_str()
                };
                super::super::super::label(
                    u,
                    r.shrink2(vec2(8., 3.).min(r.size() * 0.2)),
                    value.as_deref().unwrap_or(fallback),
                    size,
                    true,
                    label_color.unwrap_or(ink),
                    align,
                );
            }
            Kind::Bar => {
                let meter = data.and_then(|(panel, f)| {
                    gameplay::hud_meter::read(f, &panel.session, &panel.spec, panel.chapter_index())
                });
                fill(u, r, corner, blend(bg, ink, 0.12));
                if let Some((now, max)) = meter.filter(|(_, max)| *max > 0) {
                    if now > 0 {
                        fill(
                            u,
                            rect(
                                r.left(),
                                r.top(),
                                r.width() * (now.min(max) as f32 / max as f32),
                                r.height(),
                            ),
                            corner,
                            tint.unwrap_or(accent),
                        );
                    }
                } else {
                    center(u, r, "—", p.size as f32, true, ink);
                }
            }
            Kind::Button => {
                let enabled = widget.action.as_ref().is_some_and(|a| {
                    a.menu_key()
                        .is_none_or(|key| p.menu.buttons.iter().any(|b| b.action.key() == key))
                });
                fill(
                    u,
                    r,
                    corner,
                    if enabled {
                        tint.unwrap_or(accent)
                    } else {
                        blend(bg, ink, 0.25)
                    },
                );
                super::super::super::label(
                    u,
                    r.shrink(4.),
                    &widget.text,
                    size,
                    true,
                    if enabled {
                        label_color.unwrap_or(bg)
                    } else {
                        ink
                    },
                    align,
                );
                if interactive {
                    let others = page
                        .widgets
                        .iter()
                        .filter(|w| w.kind == Kind::Button && w.id != widget.id)
                        .map(|w| page_rect(area, w.rect));
                    let target = touch_rect(area, r, others);
                    if hit(
                        u,
                        target,
                        ("custom-page-action", &page.id, &widget.id),
                        &widget.text,
                        enabled,
                    ) {
                        action = widget.action.clone();
                    }
                }
            }
        }
    }
    action
}

impl Panel {
    pub(super) fn page_action(&mut self, action: Action, p: &UiProgram) {
        self.confirm = None;
        match action {
            Action::OpenPage(id) => {
                let Some(index) = p.pages.iter().position(|page| page.id == id) else {
                    return;
                };
                let state = &mut self.interface;
                let next = Page::Custom(index);
                if state.page == next {
                    return;
                }
                // 回到已访问页面就收起中间路径，循环跳转不会无限增加历史。
                if let Some(pos) = state.trail.iter().position(|v| *v == next) {
                    state.trail.truncate(pos);
                } else {
                    state.trail.push(state.page);
                }
                state.page = next;
            }
            Action::Close => {
                self.interface.back();
            }
            Action::Resume => {
                self.interface.trail.clear();
                self.interface.page = Page::Game;
                self.clock = Instant::now();
                self.running = self.session.verdict().is_none() && !self.boundary();
            }
            Action::Menu => {
                self.interface.trail.clear();
                self.interface.page = Page::Cover;
            }
            Action::Help | Action::Settings => {
                self.interface.from = self.interface.page;
                self.interface.page = if action == Action::Help {
                    Page::Help
                } else {
                    Page::Settings
                };
            }
            Action::Popup | Action::Bag | Action::Shop => {
                if let Some(index) = p
                    .menu
                    .buttons
                    .iter()
                    .position(|b| Some(b.action.key()) == action.menu_key())
                {
                    self.open_menu_action(index, &p.menu);
                }
            }
        }
    }

    pub(super) fn show_custom_page(
        &mut self,
        ui: &mut Ui,
        b: Rect,
        p: &UiProgram,
        i: usize,
        index: usize,
    ) -> Option<bool> {
        let Some(def) = p.pages.get(index) else {
            self.interface.back();
            return Some(false);
        };
        let bg = color(def.background.as_deref().unwrap_or(&p.surface));
        fill(ui, b, p.corner, bg);
        let gutter = (b.width() * 0.065).clamp(12., 50.);
        let bounds = b.shrink2(vec2(gutter, 10.));
        let w = (bounds.width() * 0.34).clamp(60., 110.);
        text(
            ui,
            rect(
                bounds.left(),
                bounds.top(),
                (bounds.width() - w - 6.).max(1.),
                44.,
            ),
            &def.title,
            20.,
            true,
            color(&p.ink),
        );
        let back = rect(bounds.right() - w, bounds.top(), w, 44.);
        fill(ui, back, p.corner, blend(bg, color(&p.ink), 0.12));
        center(ui, back, tr(i, "back"), p.size as f32, true, color(&p.ink));
        if hit(ui, back, ("page-back", &def.id), tr(i, "back"), true) {
            self.page_action(Action::Close, p);
            return Some(false);
        }
        let mut action = None;
        let view = rect(
            bounds.left(),
            bounds.top() + 50.,
            bounds.width(),
            (bounds.height() - 50.).max(1.),
        );
        flow_panel::scroll(ui, view, ("game-custom-page", &def.id), |u| {
            // 分配真实内容高度，横屏和大字情况下末行仍可滚动到达。
            let area = u
                .allocate_space(vec2(u.available_width(), view.height().max(520.)))
                .1;
            action = paint_page(u, area, p, def, Some(self), i, true);
        });
        if let Some(action) = action {
            self.page_action(action, p);
        }
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_targets_stay_on_canvas_and_leave_neighbour_visible() {
        let area = rect(0., 0., 300., 520.);
        let r = page_rect(area, [920, 960, 80, 40]);
        let other = page_rect(area, [820, 960, 80, 40]);
        let hit = touch_rect(area, r, [other].into_iter());
        assert!(hit.contains(r.center()) && !hit.contains(other.center()));
        assert!(hit.left() >= other.right());
        assert!((hit.bottom() - area.bottom()).abs() < 0.01);
        assert_eq!(hit.height(), 44.);
    }

    // 在真实菜单绘制器上按下、抬起，防止测试仅直接调用分发函数却遗漏玩家入口。
    fn frame(ctx: &egui::Context, panel: &mut Panel, events: Vec<egui::Event>) -> egui::FullOutput {
        let r = rect(0., 0., 390., 844.);
        let mut out = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(r),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|u| {
                    assert_eq!(panel.show_pages(u, r, 1, true), Some(false));
                });
            },
        );
        // 本测试只读取布局和输入结果，不向 GPU 提交字体图集。
        out.textures_delta.clear();
        out
    }

    fn tap(ctx: &egui::Context, panel: &mut Panel, label: &str) {
        let out = frame(ctx, panel, vec![]);
        let at = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing visible label {label}"));
        for pressed in [true, false] {
            let _ = frame(
                ctx,
                panel,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }
    #[test]
    fn custom_pages_open_from_cover_pause_and_return_without_gameplay_input() {
        let project = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("page-test-{project}"));
        std::fs::create_dir(&dir).unwrap();
        let spec = blueprint::parse(
            r#"{"title":"山海","genre":5,"view":"Side","seed":7,"length":2,"difficulty":1}"#,
        )
        .unwrap();
        let mut p = UiProgram::default();
        p.menu=p.menu.apply(r#"{"buttons":[{"action":"bag","label":"背包"},{"action":"shop","label":"商店"},{"action":"popup","label":"提示","body":"山间集市"}],"items":[{"id":1,"name":"茶","price":1,"stock":2}],"coins":10}"#).unwrap();
        p.pages=serde_json::from_str(r#"[
          {"id":"map","title":"行程","widgets":[{"id":"open","kind":"button","text":"查看补给","rect":[100,150,800,140],"action":{"openPage":"gear"}}]},
          {"id":"gear","title":"补给","widgets":[{"id":"open","kind":"button","text":"查看背包","rect":[100,250,800,140],"action":"bag"}]}
        ]"#).unwrap();
        p.check_edit(&spec).unwrap();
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
                definition: Some(p.clone()),
            }),
        };
        let mut panel =
            Panel::new(Book::open(&dir, project, "main").unwrap(), Some(candidate)).unwrap();
        let before = panel.session.save().unwrap();
        let ctx = egui::Context::default();
        crate::window::apply_theme(&ctx, CopyBook::for_test(1));
        tap(&ctx, &mut panel, "行程");
        assert_eq!(panel.interface.page, Page::Custom(0));
        tap(&ctx, &mut panel, "查看补给");
        assert_eq!(panel.interface.page, Page::Custom(1));
        tap(&ctx, &mut panel, "查看背包");
        assert_eq!(panel.interface.modal.index, Some(0));
        assert!(panel.interface.back());
        for action in [Action::Shop, Action::Popup, Action::Help, Action::Settings] {
            panel.page_action(action, &p);
            assert!(panel.interface.back());
            assert_eq!(panel.interface.page, Page::Custom(1));
        }
        tap(&ctx, &mut panel, "返回");
        assert_eq!(panel.interface.page, Page::Custom(0));
        assert!(panel.interface.back());
        assert_eq!(panel.interface.page, Page::Cover);
        panel.interface.pause();
        tap(&ctx, &mut panel, "行程");
        assert_eq!(panel.interface.page, Page::Custom(0));
        for _ in 0..12 {
            panel.page_action(Action::OpenPage("gear".into()), &p);
            panel.page_action(Action::OpenPage("map".into()), &p);
        }
        assert_eq!(panel.interface.trail, vec![Page::Pause]);
        panel.page_action(Action::Close, &p);
        assert_eq!(panel.interface.page, Page::Pause);
        panel.page_action(Action::OpenPage("map".into()), &p);
        panel.page_action(Action::Resume, &p);
        assert_eq!(panel.interface.page, Page::Game);
        assert!(panel.running && panel.interface.trail.is_empty());
        assert!(!panel.played && panel.book.current().is_none());
        assert_eq!(panel.session.save().unwrap(), before);
        drop(panel);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
