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

fn button_target(page: &Definition, area: Rect, w: &gameplay::hud::pages::Widget) -> Rect {
    let others = page
        .widgets
        .iter()
        .filter(|other| matches!(other.kind, Kind::Button | Kind::List) && other.id != w.id)
        .map(|v| page_rect(area, v.rect));
    touch_rect(area, page_rect(area, w.rect), others)
}

pub(in super::super) fn paint_page(
    u: &Ui,
    area: Rect,
    p: &UiProgram,
    page: &Definition,
    live: Option<&Panel>,
    i: usize,
    interactive: bool,
    overlay: bool,
) -> Option<Action> {
    let bg = color(page.background.as_deref().unwrap_or(&p.surface));
    let ink = color(&p.ink);
    let accent = color(&p.accent);
    if !overlay {
        fill(u, area, p.corner, bg);
    }
    let mut action = None;
    for widget in &page.widgets {
        let r = page_rect(area, widget.rect);
        if !u.is_rect_visible(r) {
            continue;
        }
        let style = &widget.style;
        let corner = style.corner.unwrap_or(p.corner);
        let tint = style.fill.as_deref().map(color);
        let label_color = style.ink.as_deref().map(color);
        let large = if (overlay || interactive) && live.is_some_and(|panel| panel.interface.large) {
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
            Kind::Image
            | Kind::List
            | Kind::Gauge
            | Kind::Steps
            | Kind::Score
            | Kind::Map
            | Kind::Clock
            | Kind::Quest => {
                if let Some(next) =
                    components::draw(u, r, p, widget, live, i, interactive, bg, size)
                {
                    action = Some(next)
                }
            }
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
                let enabled = widget.action.as_ref().is_some_and(|a| a.enabled(p));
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
                    let target = button_target(page, area, widget);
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
    // 画面和拾取共享同一安全区。只截获按钮热区，其他位置仍可点地移动。
    fn authored_area(&self, scene: Rect) -> Option<Rect> {
        if self.session.talking() || self.session.encounter().is_some() {
            return None;
        }
        let mut view = scene.shrink(5.);
        if scene.height() > 210. {
            view.min.y += if self.session.local_guide().is_some() {
                132.
            } else {
                76.
            };
        }
        (view.height() >= 60. && view.width() >= 96.).then_some(view)
    }
    pub(in super::super) fn authored_hit(&self, scene: Rect, point: Pos2) -> bool {
        let Some(area) = self.authored_area(scene) else {
            return false;
        };
        let Some(page) = self
            .interface
            .draft
            .definition
            .as_ref()
            .and_then(|p| p.pages.iter().find(|p| p.overlay))
        else {
            return false;
        };
        page.widgets
            .iter()
            .filter(|w| w.kind == Kind::Button)
            .any(|w| button_target(page, area, w).contains(point))
    }
    pub(in super::super) fn draw_authored_overlay(
        &mut self,
        u: &Ui,
        scene: Rect,
        i: usize,
    ) -> bool {
        let Some(area) = self.authored_area(scene) else {
            return false;
        };
        let Some(p) = self.interface.draft.definition.as_ref() else {
            return false;
        };
        let Some(page) = p.pages.iter().find(|p| p.overlay) else {
            return false;
        };
        if let Some(action) = paint_page(u, area, p, page, Some(self), i, true, true) {
            // 和暂停菜单共用弹层与交易逻辑。清除按住的方向、待执行射击和旧的补帧时间。
            let program = p.clone();
            self.pause();
            self.interface.pause();
            self.page_action(action, &program);
            u.ctx().request_repaint();
            return true;
        }
        false
    }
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
            Action::Popup | Action::ShowPopup(_) | Action::Bag | Action::Shop => {
                if let Some(index) = action.menu_index(p) {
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
        let now = ui.input(|input| input.time);
        if self.interface.entered.is_none_or(|(j, _)| j != index) {
            self.interface.entered = Some((index, now));
            // 钱包只在打开页面时重读一次。交易由原有弹层确认，返回时使用其已核对结果。
            if def.widgets.iter().filter_map(|w| w.list.as_ref()).any(|l| {
                matches!(
                    l.source,
                    gameplay::hud::pages::Source::Bag | gameplay::hud::pages::Source::Shop
                )
            }) {
                if self.preview.is_some() {
                    self.interface
                        .modal
                        .wallet
                        .get_or_insert_with(|| gameplay::hud_menu::Wallet::new(&p.menu));
                } else if !p.menu.items.is_empty() {
                    self.interface.modal.wallet = self
                        .book
                        .market(self.interface.draft.revision, &p.menu, None)
                        .ok();
                }
            }
        }
        let elapsed = now - self.interface.entered.unwrap().1;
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
            let (dst, alpha, ready) = entrance(
                area,
                def.transition,
                elapsed,
                p.motion && !self.interface.still,
            );
            // 动画期间不注册移动中的命中框，返回按钮位于动画之外，减少动态效果时立即可操作。
            if !ready {
                u.ctx().request_repaint()
            }
            let mut stage = u.new_child(
                egui::UiBuilder::new()
                    .id_salt(("page-art", &def.id))
                    .max_rect(area),
            );
            stage.shrink_clip_rect(area);
            stage.multiply_opacity(alpha);
            action = paint_page(&stage, dst, p, def, Some(self), i, ready, false);
        });
        if let Some(action) = action {
            self.page_action(action, p);
        }
        Some(false)
    }
}

fn entrance(
    area: Rect,
    transition: Option<gameplay::hud::pages::Entrance>,
    elapsed: f64,
    enabled: bool,
) -> (Rect, f32, bool) {
    use gameplay::hud::pages::Effect;
    let Some(t) = transition.filter(|_| enabled) else {
        return (area, 1., true);
    };
    let progress = (elapsed * 1000. / f64::from(t.ms)).clamp(0., 1.) as f32;
    if progress >= 1. {
        return (area, 1., true);
    }
    let rest = (1. - progress).powi(3);
    let dst = match t.effect {
        Effect::Slide => area.translate(vec2(area.width() * 0.25 * rest, 0.)),
        Effect::Zoom => Rect::from_center_size(area.center(), area.size() * (1. - rest * 0.15)),
        Effect::Fade => area,
    };
    (dst, 1. - rest, false)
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
        p.menu=p.menu.apply(r#"{"buttons":[{"action":"bag","label":"背包"},{"action":"shop","label":"商店"},{"action":"popup","label":"提示","body":"山间集市"},{"action":"popup","label":"公告","body":"休息中"}],"items":[{"id":1,"name":"茶","price":1,"stock":2}],"coins":10}"#).unwrap();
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
        panel.page_action(Action::ShowPopup("公告".into()), &p);
        assert_eq!(panel.interface.modal.index, Some(3));
        assert!(panel.interface.back());
        panel.page_action(Action::ShowPopup("不存在".into()), &p);
        assert_eq!(panel.interface.modal.index, None);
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

    #[test]
    fn transitions_respect_reduced_motion_and_stable_targets() {
        use gameplay::hud::pages::{Effect, Entrance};
        let area = rect(5., 4., 320., 520.);
        for effect in [Effect::Fade, Effect::Slide, Effect::Zoom] {
            let e = Some(Entrance { effect, ms: 240 });
            assert_eq!(entrance(area, e, 0., false), (area, 1., true));
            assert_eq!(entrance(area, e, 0.24, true), (area, 1., true));
            let (r, alpha, ready) = entrance(area, e, 0.12, true);
            assert!(!ready && alpha > 0. && alpha < 1.);
            assert_eq!(r == area, effect == Effect::Fade);
        }
    }
    #[test]
    fn page_grid_paginates_routes_and_renders_real_widgets() {
        let project = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("grid-{project}"));
        std::fs::create_dir(&dir).unwrap();
        let spec = blueprint::parse(
            r#"{"title":"山海","genre":5,"view":"Side","seed":7,"length":2,"difficulty":1}"#,
        )
        .unwrap();
        let mut p = UiProgram::default();
        p.pages=serde_json::from_str(r#"[{"id":"grid","title":"选单","widgets":[
            {"kind":"image","id":"frame","rect":[0,0,1000,900],"image":{"art":"frame","fit":"nine","border":[12,12,12,12]}},
            {"kind":"list","id":"choices","rect":[50,30,900,220],"list":{"source":"choices","choices":[
                {"label":"甲","action":"close"},{"label":"乙","action":"close"},{"label":"丙","action":"close"},
                {"label":"末项","action":{"openPage":"stats"}}]}},
            {"kind":"gauge","id":"gauge","rect":[100,300,350,220],"field":"chapter"},
            {"kind":"map","id":"map","rect":[500,300,420,220]}]},
            {"id":"stats","title":"路线","overlay":true,"widgets":[{"kind":"steps","id":"a","rect":[0,0,800,120]},
                {"kind":"clock","id":"time","rect":[0,150,700,150]},
                {"kind":"button","id":"menu","text":"打开选单","action":{"openPage":"grid"},"rect":[100,600,800,160]}]}]"#).unwrap();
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
                definition: Some(p),
            }),
        };
        let mut panel =
            Panel::new(Book::open(&dir, project, "main").unwrap(), Some(candidate)).unwrap();
        let before = panel.session.save().unwrap();
        let ctx = egui::Context::default();
        crate::window::apply_theme(&ctx, CopyBook::for_test(1));
        tap(&ctx, &mut panel, "选单");
        // 390×844 的短列表每页显示两项，控件翻页后再触发最后一项。
        for _ in 0..3 {
            let out = frame(&ctx, &mut panel, vec![]);
            if out
                .shapes
                .iter()
                .any(|x| matches!(&x.shape,egui::Shape::Text(t) if t.galley.text()=="末项"))
            {
                break;
            }
            tap(&ctx, &mut panel, "›");
        }
        tap(&ctx, &mut panel, "末项");
        assert_eq!(panel.interface.page, Page::Custom(1));
        let out = frame(&ctx, &mut panel, vec![]);
        assert!(
            out.shapes
                .iter()
                .any(|x| matches!(&x.shape,egui::Shape::Text(t) if t.galley.text()=="00:00"))
        );
        // 横竖屏和七种语言走相同的页面绘制及字体排版；这里核对提交给绘制器的矩形，不代替像素比对。
        for (width, height) in [(320., 640.), (780., 360.), (1024., 768.)] {
            for i in 0..7 {
                let view = rect(0., 0., width, height);
                let mut frame = ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(view),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|u| {
                            assert_eq!(panel.show_pages(u, view, i, true), Some(false));
                        });
                    },
                );
                frame.textures_delta.clear();
                assert!(!frame.shapes.is_empty());
                assert!(frame.shapes.iter().all(|item| item.clip_rect.is_finite()));
            }
        }
        // 在实际场景层上点击作者按钮，确认点击不会下发移动或补发先前的攻击。
        panel.interface.page = Page::Game;
        panel.running = true;
        panel.pending_keys = [true; 3];
        let scene = rect(0., 0., 360., 540.);
        let pos = page_rect(panel.authored_area(scene).unwrap(), [100, 600, 800, 160]).center();
        assert!(panel.authored_hit(scene, pos));
        assert!(!panel.authored_hit(scene, scene.min));
        for pressed in [None, Some(true), Some(false)] {
            let events = pressed.map_or(vec![], |pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            });
            let mut out = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(scene),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|u| {
                        assert_eq!(
                            panel.draw_authored_overlay(u, scene, 1),
                            pressed == Some(false)
                        );
                    });
                },
            );
            out.textures_delta.clear();
        }
        assert!(!panel.running && panel.pending_keys == [false; 3]);
        assert_eq!(panel.interface.page, Page::Custom(0));
        assert_eq!(panel.interface.trail, vec![Page::Pause]);
        assert_eq!(before, panel.session.save().unwrap());
        drop(panel);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
