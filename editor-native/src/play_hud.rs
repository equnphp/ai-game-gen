//! 玩家界面和编辑器外壳分开。弹页先取得输入，暂停时不向模拟器补帧。
use super::*;
use gameplay::hud::{Dock, Field, UiProgram, copy::tr, pages::Action, rgb};
#[path = "play_components.rs"]
mod components;
pub(super) use components::chart;
#[path = "play_readout.rs"]
mod readout;
#[path = "play_custom_page.rs"]
mod custom_page;
#[path = "play_shop.rs"]
mod shop;
#[path = "play_skin.rs"]
mod skin;
pub(super) use custom_page::{page_rect, paint_page};
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    #[default]
    Cover,
    Game,
    Pause,
    Settings,
    Help,
    Result,
    Custom(usize),
}
#[derive(Default)]
pub(super) struct State {
    pub(super) draft: Draft,
    page: Page,
    from: Page,
    // 弹窗和帮助页单独处理，不占用作者页面的返回路径。
    trail: Vec<Page>,
    large: bool,
    still: bool,
    signals: std::cell::RefCell<readout::Signals>,
    art: std::cell::RefCell<skin::Bank>,
    entered: Option<(usize, f64)>,
    modal: shop::Modal,
}
impl Default for Draft {
    fn default() -> Self {
        Self {
            revision: 0,
            joint: false,
            definition: None,
        }
    }
}
pub(super) fn color(s: &str) -> Color32 {
    let [r, g, b] = rgb(s).unwrap_or_default();
    Color32::from_rgb(r, g, b)
}
impl State {
    pub(super) fn open(book: &Book, c: Option<&Candidate>, s: &Spec) -> Result<Self> {
        let draft = match c {
            Some(c) => {
                let (previous_revision, previous) = book.read_ui()?;
                let d = c.ui.clone().unwrap_or(Draft {
                    joint: true,
                    revision: 0,
                    definition: previous,
                });
                if d.joint
                    && d.definition.is_none()
                    && previous_revision > 0
                    && book.read_ui()?.1.is_some()
                {
                    return Err(STALE);
                }
                if !d.joint
                    && (book.current().is_none_or(|v| v.spec != *s)
                        || previous_revision != d.revision)
                {
                    return Err(STALE);
                }
                d
            }
            None => {
                let (revision, definition) = book.read_ui()?;
                Draft {
                    revision,
                    joint: false,
                    definition,
                }
            }
        };
        if let Some(u) = &draft.definition {
            u.check(s)?;
        }
        Ok(Self {
            draft,
            ..Default::default()
        })
    }
    #[cfg(test)]
    pub(super) fn capture_page(&mut self, status: bool) {
        self.page = if status { Page::Custom(0) } else { Page::Game };
    }
    pub(super) fn has_modal(&self) -> bool {
        // 没有界面定义的旧作品不绘制封面，必须能够进入工作流创建第一张页面。
        self.modal.index.is_some() || (self.draft.definition.is_some() && self.page != Page::Game)
    }
    pub(super) fn reset(&mut self) {
        self.signals.take();
        self.entered = None;
        self.modal = Default::default();
        self.trail.clear();
        self.page = Page::Cover;
    }
    pub(super) fn pause(&mut self) {
        self.signals.take();
        if self.draft.definition.is_some() {
            self.trail.clear();
            self.page = Page::Pause;
        }
    }
    pub(super) fn back(&mut self) -> bool {
        if self.draft.definition.is_none() {
            return false;
        }
        if self.modal.close() {
            return true;
        }
        self.page = match self.page {
            Page::Settings | Page::Help => self.from,
            Page::Game => Page::Pause,
            Page::Custom(_) => self.trail.pop().unwrap_or(Page::Cover),
            Page::Pause => Page::Game,
            _ => return false,
        };
        true
    }
    // 画布在玩法画面内按安全区缩放，避开玩法参数、人物对话和控制行。
    // 若当前设备容纳不了全部组件，本帧统一回退到自适应分区，不在挤压后覆盖别的读数。
    pub(super) fn floating(&self, area: Rect, s: &Session) -> Option<Vec<Rect>> {
        let p = self.draft.definition.as_ref()?;
        if p.layout.pins.is_empty() {
            return None;
        }
        let top = if area.height() > 210. {
            if s.local_guide().is_some() { 132. } else { 76. }
        } else if area.height() >= 160. && s.local_guide().is_some() {
            130.
        } else {
            4.
        };
        let bottom = if s.talking() || s.encounter().is_some() {
            98.
        } else {
            6.
        };
        let bounds = [
            area.left() + 4.,
            area.top() + top,
            area.width() - 8.,
            area.height() - top - bottom,
        ];
        let slots = p.layout.pin_rects(bounds, 44.)?;
        Some(
            slots
                .into_iter()
                .map(|[x, y, w, h]| rect(x, y, w, h))
                .collect(),
        )
    }
    pub(super) fn overlay(
        &self,
        ui: &Ui,
        slots: &[Rect],
        s: &Session,
        spec: &Spec,
        stage: usize,
        i: usize,
    ) {
        if let Some(p) = &self.draft.definition {
            let size = f32::from(p.size) + if self.large { 3. } else { 0. };
            for (pin, &r) in p.layout.pins.iter().zip(slots) {
                let t = p.layout.tile(pin.field);
                let text = t.field.read(s, spec, stage, i);
                let meter = t
                    .meter
                    .then(|| gameplay::hud_meter::read(t.field, s, spec, stage))
                    .flatten();
                draw_tile(ui, r, p, t, text.as_deref(), meter, size);
                self.feedback(ui, s, stage, t.field, p, r);
            }
        }
    }
    pub(super) fn band(
        &self,
        ui: &Ui,
        area: Rect,
        s: &Session,
        spec: &Spec,
        stage: usize,
        i: usize,
    ) -> Rect {
        let Some(p) = &self.draft.definition else {
            return area;
        };
        let size = f32::from(p.size) + if self.large { 3. } else { 0. };
        let h = size + 15.;
        // 新作品按稳定读数身份分区。场地不足时压回单区或状态摘要，保留暂停页完整读数。
        if !p.layout.is_default() {
            let screen = ui.ctx().content_rect();
            let mut cols = if screen.width() > screen.height() && p.layout.landscape_columns > 0 {
                p.layout.landscape_columns
            } else {
                p.columns
            };
            // 按最小可读字号估计实时数字宽度，保留三位数冷却空间，不依每帧数值重排列。
            let min_width = readout::slot_width(ui, p, i);
            while cols > 1 && (area.width() + f32::from(p.layout.gap)) / f32::from(cols)
                < min_width + f32::from(p.layout.gap) {
                cols -= 1;
            }
            let tiles: Vec<_> = p.fields.iter().map(|&f| p.layout.tile(f)).collect();
            let bands: Vec<_> = tiles.iter().map(|v| (v.bottom(p.dock), v.wide)).collect();
            if let Some(layout) = gameplay::hud_bands::arrange(
                [area.left(), area.top(), area.width(), area.height()],
                &bands,
                usize::from(cols),
                h,
                f32::from(p.layout.gap),
            ) {
                for (tile, [x, y, w, h]) in tiles.iter().zip(layout.slots) {
                    let value = tile.field.read(s, spec, stage, i);
                    let meter = tile
                        .meter
                        .then(|| gameplay::hud_meter::read(tile.field, s, spec, stage))
                        .flatten();
                    draw_tile(
                        ui,
                        rect(x, y, w, h),
                        p,
                        *tile,
                        value.as_deref(),
                        meter,
                        size,
                    );
                    self.feedback(ui, s, stage, tile.field, p, rect(x, y, w, h));
                }
                let [x, y, w, h] = layout.remaining;
                return rect(x, y, w, h);
            }
        }
        let anchor = p.dock == Dock::Bottom;
        let max_h = (area.height() - 112.).min(area.height() * 0.33);
        let cols = usize::from(p.columns)
            .min(p.fields.len())
            .min(((area.width() + 5.) / 80.) as usize)
            .max(1);
        let rows = p.fields.len().div_ceil(cols);
        let extent = rows as f32 * (h + 5.);
        // 窄屏优先保留实际操作场地，完整读数始终可从暂停页滚动查看。
        let compact = extent > max_h;
        // 矮而宽的视口可以容纳一排真实绑定。先按实际字宽分配空间，无法完整显示
        // 时才回退到状态摘要。紧凑行与摘要占用相同高度，不遮挡场景和虚拟摇杆。
        if compact && area.height() >= h + 85. && area.width() > area.height() {
            let cells = p.fields.iter().map(|&field| {
                let value = field.read(s, spec, stage, i)?;
                let width = ui.painter().layout_no_wrap(value.clone(), font(size, true), INK)
                    .size().x.ceil() + 26.;
                Some((p.layout.tile(field), value, width.max(72.)))
            }).collect::<Option<Vec<_>>>();
            if let Some(cells) = cells.filter(|v| !v.is_empty()) {
                let width = cells.iter().map(|c| c.2).sum::<f32>() + 5. * (cells.len()-1) as f32;
                if width <= area.width() {
                    let bonus = (area.width() - width) / cells.len() as f32;
                    let y = if anchor { area.bottom() - h } else { area.top() };
                    let mut x = area.left();
                    for (tile, value, w) in cells {
                        let meter = tile.meter.then(|| gameplay::hud_meter::read(tile.field,s,spec,stage)).flatten();
                        let bounds = rect(x, y, w + bonus, h);
                        draw_tile(ui, bounds, p, tile, Some(&value), meter, size);
                        self.feedback(ui, s, stage, tile.field, p, bounds);
                        x += w + bonus + 5.;
                    }
                    let mut remaining = area;
                    if anchor { remaining.max.y -= h + 5.; } else { remaining.min.y += h + 5.; }
                    return remaining;
                }
            }
        }
        let fields: &[Field] = if compact { &[Field::Status] } else { &p.fields };
        let Some(slots) = gameplay::hud_layout::arrange(
            [area.left(), area.top(), area.width(), area.height()],
            fields.len(),
            if compact { 1 } else { cols },
            h,
            5.,
            anchor,
        ) else {
            return area;
        };
        let used = if compact { h + 5. } else { extent };
        if area.height() < used + 80. {
            return area;
        }
        let mut remaining = area;
        if anchor {
            remaining.max.y -= used
        } else {
            remaining.min.y += used
        }
        for (&field, [x, y, w, h]) in fields.iter().zip(slots) {
            let r = rect(x, y, w, h);
            fill(ui, r, p.corner, color(&p.surface));
            let ink = color(&p.ink);
            let accent = color(&p.accent);
            fill(ui, rect(x + 6., y + 8., 3., h - 16.), 2, accent);
            if let Some(value) = field.read(s, spec, stage, i) {
                text(
                    ui,
                    r.shrink2(vec2(12., 0.)),
                    &value,
                    size,
                    true,
                    if field == Field::Chapter { accent } else { ink },
                );
                self.feedback(ui, s, stage, field, p, r);
            }
        }
        remaining
    }
}
// 数字始终可见，轨道只表达此帧的真实比例。零分母不画满条，读取失败不保留上一帧的数值。
pub(super) fn draw_tile(
    ui: &Ui,
    r: Rect,
    p: &UiProgram,
    tile: gameplay::hud_tiles::Tile,
    value: Option<&str>,
    meter: Option<(u64, u64)>,
    size: f32,
) {
    let accent = color(&p.accent);
    let bg = color(&p.surface);
    fill(ui, r, p.corner, bg);
    let mut bounds = r.shrink2(vec2(12., 0.));
    if let Some((now, max)) = meter.filter(|(_, max)| *max > 0) {
        let track = rect(bounds.left(), r.bottom() - 7., bounds.width(), 3.);
        fill(ui, track, 2, blend(bg, accent, 0.24));
        let width = track.width() * (now.min(max) as f32 / max as f32);
        if width > 0. {
            fill(
                ui,
                rect(track.left(), track.top(), width, track.height()),
                2,
                accent,
            );
        }
        bounds.max.y -= 6.;
    } else {
        fill(
            ui,
            rect(r.left() + 6., r.top() + 8., 3., r.height() - 16.),
            2,
            accent,
        );
    }
    let ink = if tile.field == Field::Chapter {
        accent
    } else {
        color(&p.ink)
    };
    let label = if tile.center { center } else { text };
    label(ui, bounds, value.unwrap_or("—"), size, true, ink);
}
fn caption<'a>(s: &'a str, fallback: &'a str) -> &'a str {
    if s.is_empty() { fallback } else { s }
}
fn tile(ui: &mut Ui, k: &str, word: &str, p: &UiProgram, primary: bool) -> bool {
    let r = ui.allocate_space(vec2(ui.available_width().max(1.), 46.)).1;
    let bg = color(&p.surface);
    let accent = color(&p.accent);
    let tint = if primary {
        accent
    } else {
        blend(bg, color(&p.ink), 0.09)
    };
    fill(ui, r, p.corner, tint);
    center(
        ui,
        r.shrink(3.),
        word,
        p.size as f32,
        true,
        if primary { bg } else { color(&p.ink) },
    );
    hit(ui, r, ("game-page", k), word, true)
}
fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |u: u8, v: u8| (u as f32 + (v as f32 - u as f32) * t) as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}
impl Page {
    fn tag(self) -> u8 {
        match self {
            Self::Cover => 0,
            Self::Game => 1,
            Self::Pause => 2,
            Self::Settings => 3,
            Self::Help => 4,
            Self::Result => 5,
            Self::Custom(_) => 6,
        }
    }
}
impl Panel {
    pub(super) fn show_pages(
        &mut self,
        ui: &mut Ui,
        a: Rect,
        i: usize,
        writable: bool,
    ) -> Option<bool> {
        // 无自定义菜单的作品只在真实双结局达成后借用默认结果卡，不改作者的界面定义。
        let implicit = self.interface.draft.definition.is_none();
        let mut p = match self.interface.draft.definition.clone() {
            Some(program) => program,
            None if self.session.ending().is_some() => {
                if self.interface.page != Page::Result {
                    self.pause();
                    self.interface.page = Page::Result;
                }
                Default::default()
            }
            None => return None,
        };
        let l = |k| tr(i, k);
        let t = |k| label(k, i);
        let completed = self.session.verdict();
        if self.interface.page == Page::Game {
            if completed.is_none() {
                return None;
            }
            self.pause();
            self.interface.page = Page::Result;
        }
        self.interface.signals.take();
        let page = self.interface.page;
        if !matches!(page, Page::Custom(_)) {
            self.interface.entered = None;
        }
        let cover = page == Page::Cover;
        let paused = page == Page::Pause;
        let b = rect(
            a.left(),
            a.top() + 50.,
            a.width(),
            (a.height() - 52.).max(50.),
        );
        let bg = color(&p.surface);
        let accent = color(&p.accent);
        let ink = color(&p.ink);
        fill(ui, b, p.corner, bg);
        if self.interface.large {
            p.size = p.size.saturating_add(3)
        }
        // 保留编辑器退出入口，任何自定义菜单都不能挡住退出。
        let leave = if self
            .confirm
            .is_some_and(|(k, at)| k == "退出试玩" && at.elapsed().as_secs() < 5)
        {
            t("再点确认")
        } else {
            t("退出试玩")
        };
        if button(
            ui,
            rect(a.right() - 82., a.top(), 82., 44.),
            "ui-exit",
            leave,
            false,
            true,
        ) {
            return Some(self.leave());
        }
        if self.draw_modal(ui, b, &p, i, writable) {
            return Some(false);
        }
        if let Page::Custom(index) = page {
            return self.show_custom_page(ui, b, &p, i, index);
        }
        let mut custom = None;
        let mut open_page = None;
        let default_title = self.spec.title.clone();
        let headline = match page {
            Page::Result => match completed {
                Some("失败") => caption(&p.lose, l("lose")),
                Some("平局") => t("平局"),
                _ => caption(&p.win, l("win")),
            },
            Page::Pause => t("暂停"),
            Page::Help => l("help"),
            Page::Settings => l("settings"),
            _ => caption(&p.title, &default_title),
        };
        let gutter = (b.width() * 0.065).clamp(12., 50.);
        let mut choice = "";
        flow_panel::scroll(
            ui,
            b.shrink2(vec2(gutter, 12.)),
            ("game-page", page.tag()),
            |u| {
                let w = u.available_width();
                let h = if cover {
                    (b.height() * 0.17).clamp(48., 118.)
                } else {
                    32.
                };
                let top = u.allocate_space(vec2(w, h)).1;
                let c = top.center();
                if cover {
                    let scale = if p.motion && !self.interface.still {
                        u.ctx().request_repaint_after(Duration::from_millis(42));
                        u.input(|q| (q.time * 2.3).sin() as f32) * 0.06 + 1.
                    } else {
                        1.
                    };
                    for n in [1., 0.7, 0.38] {
                        let v = h * 0.39 * scale * n;
                        let pts = vec![
                            c - vec2(v, 0.),
                            c - vec2(0., v),
                            c + vec2(v, 0.),
                            c + vec2(0., v),
                        ];
                        u.painter().add(egui::Shape::closed_line(
                            pts,
                            Stroke::new(2., blend(bg, accent, n)),
                        ));
                    }
                } else {
                    text(
                        u,
                        top,
                        caption(&p.title, &self.spec.title),
                        14.,
                        true,
                        accent,
                    );
                }
                timeline::paragraph(u, headline, (f32::from(p.size) + 12.).min(34.), ink);
                let r = u.allocate_space(vec2(w, 14.)).1;
                fill(u, rect(r.left(), r.top() + 2., w.min(54.), 3.), 2, accent);
                if let Some(e) = self.error {
                    timeline::paragraph(u, e, 14., accent);
                }
                if cover || page == Page::Help {
                    if !p.intro.is_empty() {
                        timeline::paragraph(u, &p.intro, f32::from(p.size), ink);
                    }
                    let level = self.spec.level(self.chapter_index());
                    timeline::paragraph(
                        u,
                        &format!(
                            "{}  ·  {}",
                            level.title,
                            gameplay::genre::label(level.genre, i)
                        ),
                        14.,
                        accent,
                    );
                }
                if page == Page::Result && let Some((label, text)) = self.session.ending() {
                    timeline::paragraph(u, label, 18., accent);
                    timeline::paragraph(u, text, f32::from(p.size), ink);
                }
                if paused || page == Page::Result {
                    if let gameplay::Frame::Road(car) = self.session.active().1 {
                        if let Some(cup) = car.cup_status() {
                            timeline::paragraph(u, &format!("{} {}/3   ·   {} {}",
                                t("锦标赛"), cup.round, t("积分"), cup.total_points), 17., accent);
                            if cup.points != [0; 4] {
                                timeline::paragraph(u, &format!("{} {}/4", t("总排"), cup.rank), 16., ink);
                            }
                            timeline::paragraph(u, &format!("P1 {}    P2 {}    P3 {}    P4 {}",
                                cup.points[0], cup.points[1], cup.points[2], cup.points[3]), 14., ink);
                        }
                        if let Some(v) = car.race_telemetry() {
                            timeline::paragraph(u, &format!("{} {}%   ·   {} {}%   ·   {} mm",
                                t("车损"), v.damage[0] / 10, t("抓地"), v.grip / 10, v.suspension_mm), 15., ink);
                        }
                    }
                    for &field in &p.fields {
                        if let Some(v) =
                            field.read(&self.session, &self.spec, self.chapter_index(), i)
                        {
                            timeline::paragraph(u, &v, p.size as f32, ink);
                        }
                    }
                }
                u.add_space(8.);
                if page == Page::Help {
                    for s in self.session.commands() {
                        timeline::paragraph(u, label(s, i), 16., ink);
                    }
                } else if page == Page::Settings {
                    for (key, v) in [
                        ("large", self.interface.large),
                        ("motion", p.motion && !self.interface.still),
                    ] {
                        if key == "motion" && !p.motion {
                            continue;
                        }
                        if tile(
                            u,
                            key,
                            &format!("{}    {}", l(key), l(if v { "on" } else { "off" })),
                            &p,
                            false,
                        ) {
                            choice = key;
                        }
                    }
                } else {
                    let name = if cover {
                        caption(&p.start, l("start"))
                    } else if paused {
                        l("continue")
                    } else {
                        t("重新开始")
                    };
                    if tile(u, "start", name, &p, true) {
                        choice = "start"
                    }
                    if paused || page == Page::Result {
                        if self
                            .confirm
                            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(5))
                        {
                            self.confirm = None;
                        }
                        let adopt = self.preview.is_some();
                        if writable && if adopt { self.played } else { self.dirty() } {
                            let key = if adopt {
                                "采用玩法"
                            } else {
                                "保存进度"
                            };
                            let word = if self.confirm.is_some_and(|(k, _)| k == key) {
                                t("再点确认")
                            } else if adopt && !self.interface.draft.joint {
                                l("apply")
                            } else {
                                t(key)
                            };
                            if tile(u, "save", word, &p, false) {
                                choice = "save"
                            }
                        }
                    }
                    if cover || paused {
                        for (index, row) in p.menu.buttons.iter().enumerate() {
                            if tile(u, &format!("custom-{index}"), &row.label, &p, false) {
                                custom = Some(index);
                            }
                        }
                        // 每一页都有明确入口，单页及相互引用的页面也能从菜单到达。
                        for def in &p.pages {
                            if tile(u, &format!("page-{}", def.id), &def.title, &p, false) {
                                open_page = Some(def.id.clone());
                            }
                        }
                    }
                    if implicit { return; }
                    for key in ["help", "settings"] {
                        if (cover || paused) && p.menu.buttons.iter().any(|b| b.action.key() == key)
                        {
                            continue;
                        }
                        if tile(u, key, l(key), &p, false) {
                            choice = key;
                        }
                    }
                    if !cover && tile(u, "menu", l("menu"), &p, false) {
                        choice = "menu"
                    }
                }
                if matches!(page, Page::Help | Page::Settings)
                    && tile(u, "back", l("back"), &p, true)
                {
                    choice = "back"
                }
            },
        );
        if let Some(id) = open_page {
            self.page_action(Action::OpenPage(id), &p);
            return Some(false);
        }
        if let Some(index) = custom {
            self.open_menu_action(index, &p.menu);
            return Some(false);
        }
        match choice {
            "start" if page == Page::Result => {
                if self.dirty() && !self.twice("重新开始") {
                    self.error = Some(t("再点确认"));
                } else if let Err(e) = self.restart() {
                    self.error = Some(e)
                }
            }
            "start" => self.page_action(Action::Resume, &p),
            "menu" => self.interface.page = Page::Cover,
            "help" | "settings" => {
                self.interface.from = page;
                self.interface.page = if choice == "help" {
                    Page::Help
                } else {
                    Page::Settings
                };
            }
            "back" => self.interface.page = self.interface.from,
            "large" => self.interface.large ^= true,
            "motion" => self.interface.still ^= true,
            "save" => {
                if let Err(e) = self.save() {
                    self.error = Some(e)
                }
            }
            _ => {}
        }
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_ui_can_be_created_from_a_game_without_a_menu() {
        let mut state = State::default();
        assert!(!state.has_modal());
        state.draft.definition = Some(UiProgram::default());
        assert!(state.has_modal());
        state.page = Page::Game;
        assert!(!state.has_modal());
        state.pause();
        assert!(state.has_modal());
    }
    fn world() -> Spec {
        blueprint::parse(
            r#"{"title":"山海","genre":5,"view":"Side","seed":7,"length":2,"difficulty":1}"#,
        )
        .unwrap()
    }
    fn candidate(project: Uuid, revision: u64, joint: bool) -> Candidate {
        Candidate {
            project,
            source: "confirmed".into(),
            branch: "main".into(),
            base: if joint { 0 } else { 1 },
            comparison: None,
            proposal: Uuid::new_v4(),
            spec: world(),
            ui: Some(Draft {
                revision,
                joint,
                definition: Some(UiProgram {
                    title: format!("新装{revision}"),
                    ..UiProgram::default()
                }),
            }),
        }
    }
    #[test]
    fn preview_then_change_only_ui_keeps_published_progress() {
        let project = Uuid::new_v4();
        let path = std::env::temp_dir().join(format!("panel-ui-{project}"));
        std::fs::create_dir(&path).unwrap();
        let open = || Book::open(&path, project, "main").unwrap();
        let mut p = Panel::new(open(), Some(candidate(project, 0, true))).unwrap();
        p.save().unwrap();
        assert!(p.preview.is_some() && p.book.current().is_none());
        let jump = Pad {
            press: Some(0),
            held: [true, false, false, false],
            ..Pad::default()
        };
        p.input_step(jump).unwrap();
        assert!(p.played);
        p.save().unwrap();
        assert!(p.preview.is_some());
        p.save().unwrap();
        assert!(p.preview.is_none());
        p.input_step(jump).unwrap();
        p.save().unwrap();
        let old = p.session.save().unwrap();
        let edition = p.book.current().cloned().unwrap();
        drop(p);
        let mut q = Panel::new(open(), Some(candidate(project, 1, false))).unwrap();
        assert_eq!(q.session.cursor().sequence, 0);
        q.input_step(jump).unwrap();
        q.input_step(Pad::default()).unwrap();
        q.save().unwrap();
        q.save().unwrap();
        assert!(q.preview.is_none());
        assert_eq!(q.session.save().unwrap(), old);
        assert_eq!(q.book.current(), Some(&edition));
        drop(q);
        assert!(Panel::new(open(), Some(candidate(project, 1, false))).is_err());
        let r = Panel::new(open(), None).unwrap();
        assert_eq!(r.interface.draft.revision, 2);
        assert_eq!(r.interface.draft.definition.unwrap().title, "新装1");
        assert_eq!(r.session.save().unwrap(), old);
        drop(r.book);
        std::fs::remove_dir_all(path).unwrap();
    }
}
