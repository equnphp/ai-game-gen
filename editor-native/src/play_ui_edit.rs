//! 工作流中的界面编辑器使用独立草稿。对话和手改均经过同一规则检查与隔离试跑。
use super::*;
use gameplay::hud::{Dock, Field, UiProgram, copy::tr};
#[path = "play_canvas.rs"]
mod canvas;
#[path = "play_menu_editor.rs"]
mod menus;
#[path = "play_page_canvas.rs"]
mod page_canvas;
#[path = "play_pages_editor.rs"]
mod pages;
const PALETTES: [(&str, &str, &str); 5] = [
    ("#10263B", "#F5FAFF", "#56E5BE"),
    ("#261948", "#F9F8FF", "#F4B0F1"),
    ("#36151A", "#FFF5EB", "#FFBD60"),
    ("#F4F1DE", "#2E3443", "#285946"),
    ("#101213", "#FAFAFA", "#B9F04A"),
];
#[derive(Default)]
pub(super) struct EditorUi {
    pub original: Option<UiProgram>,
    pub current: Option<UiProgram>,
    drag: Option<canvas::Drag>,
    menu_open: bool,
    no_room: Option<Field>,
    history: Vec<Option<UiProgram>>,
    future: Vec<Option<UiProgram>>,
    initialized: bool,
    pub data: bool,
    pub open: bool,
    page: Option<usize>,
    widget: Option<usize>,
    page_canvas: page_canvas::Canvas,
    picker: pages::Picker,
}
impl EditorUi {
    pub fn begin(&mut self, old: Option<UiProgram>) {
        if self.initialized {
            self.open = true;
            return;
        }
        self.initialized = true;
        self.original = old.clone();
        self.current = old;
        self.open = true;
    }
    pub fn changed(&self) -> bool {
        self.original != self.current
    }
    pub fn undo(&mut self) {
        self.page_canvas.cancel();
        self.picker = Default::default();
        if let Some(v) = self.history.pop() {
            self.no_room = None;
            self.future.push(std::mem::replace(&mut self.current, v));
        }
    }
    pub fn redo(&mut self) {
        self.page_canvas.cancel();
        self.picker = Default::default();
        if let Some(v) = self.future.pop() {
            self.no_room = None;
            self.history.push(std::mem::replace(&mut self.current, v));
        }
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn reset(&mut self) {
        self.page_canvas.cancel();
        self.picker = Default::default();
        self.widget = None;
        self.page = None;
        let old = std::mem::replace(&mut self.current, self.original.clone());
        self.keep(old);
    }
    fn keep(&mut self, old: Option<UiProgram>) {
        if self.current != old {
            self.no_room = None;
            if self.history.len() >= 48 {
                self.history.remove(0);
            }
            self.history.push(old);
            self.future.clear();
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        s: &Spec,
        i: usize,
        enabled: bool,
        panel: &Panel,
    ) {
        let old = self.current.clone();
        if !enabled || self.data {
            self.page_canvas.cancel();
        }
        let l = |k| tr(i, k);
        scroll(ui, area, ("game-ui-panel", self.data), |u| {
            let Some(p) = self.current.as_mut() else {
                if timeline::button_row(u, "add-game-ui", l("add"), true, enabled) {
                    self.current = Some(UiProgram {
                        title: s.title.chars().take(28).collect(),
                        start: l("start").chars().take(12).collect(),
                        ..Default::default()
                    });
                }
                return;
            };
            let w = u.available_width();
            let mut canvas_bounds = [0., 0., w - 10., 270.];
            // 对应同一玩法修订时复用试玩绘制器。工作流刚改过玩法时不沿用旧会话数据。
            if self.data {
                timeline::paragraph(u, l("preview"), 14., INK);
                if s == &panel.spec && p.check(s).is_ok() {
                    let r = u.allocate_space(vec2(w, 280.)).1;
                    fill(u, r, 10, OFF);
                    if !p.layout.pins.is_empty() {
                        let bounds = r.shrink(5.);
                        canvas_bounds =
                            [bounds.left(), bounds.top(), bounds.width(), bounds.height()];
                        canvas::canvas(u, bounds, p, &mut self.drag, panel, s, i, enabled);
                    } else {
                        let mut preview = hud::State::default();
                        preview.draft.definition = Some(p.clone());
                        let stage = panel.chapter_index();
                        let scene = preview.band(u, r.shrink(5.), &panel.session, s, stage, i);
                        center(u, scene, &s.level(stage).title, 15., true, MUTED);
                    }
                    if enabled
                        && timeline::button_row(
                            u,
                            "toggle-free",
                            if p.layout.pins.is_empty() {
                                l("useCanvas")
                            } else {
                                l("useBands")
                            },
                            false,
                            true,
                        )
                    {
                        if p.layout.pins.is_empty() {
                            p.layout.pin_all(&p.fields)
                        } else {
                            p.layout.pins.clear()
                        }
                        self.drag = None;
                    }
                } else {
                    timeline::paragraph(u, l("replay"), 14., MUTED);
                }
            } else {
                let r = u.allocate_space(vec2(w, 128.)).1;
                let ink = hud::color(&p.ink);
                let accent = hud::color(&p.accent);
                fill(u, r, p.corner, hud::color(&p.surface));
                center(
                    u,
                    rect(r.left() + 8., r.top() + 11., w - 16., 44.),
                    if p.title.is_empty() {
                        &s.title
                    } else {
                        &p.title
                    },
                    f32::from(p.size) + 5.,
                    true,
                    ink,
                );
                let b = r.shrink2(vec2(18., 0.));
                let b = rect(b.left(), r.top() + 68., b.width(), 42.);
                fill(u, b, p.corner, accent);
                center(
                    u,
                    b,
                    if p.start.is_empty() {
                        l("start")
                    } else {
                        &p.start
                    },
                    p.size as f32,
                    true,
                    hud::color(&p.surface),
                );
            }
            if !enabled {
                return;
            }
            if let Err(e) = p.check_edit(s) {
                timeline::paragraph(
                    u,
                    match e {
                        "PLAY_UI_CONTRAST" => l("contrast"),
                        "PLAY_MENU_INVALID" => l("badMenu"),
                        "PLAY_UI_BINDING" => l("binding"),
                        "PLAY_UI_PAGE_INVALID" => l("badPage"),
                        _ => e,
                    },
                    14.,
                    AMBER,
                );
            }
            let tools = u.allocate_space(vec2(w, 46.)).1;
            let half = (w - 6.) / 2.;
            for (n, k) in ["design", "fields"].into_iter().enumerate() {
                if button(
                    u,
                    rect(
                        tools.left() + n as f32 * (half + 6.),
                        tools.top(),
                        half,
                        44.,
                    ),
                    k,
                    l(k),
                    self.data == (n == 1),
                    true,
                ) {
                    self.data = n == 1;
                }
            }
            if !self.data {
                menus::editor(u, p, i, &mut self.menu_open, self.original.as_ref());
                timeline::paragraph(u, l("theme"), 14., INK);

                let row = u.allocate_space(vec2(w, 46.)).1;
                for (n, (a, b, c)) in PALETTES.into_iter().enumerate() {
                    let r = rect(row.left() + w * n as f32 / 5., row.top(), w / 5. - 4., 44.);
                    fill(u, r, 9, hud::color(a));
                    fill(u, r.shrink2(vec2(10., 15.)), 4, hud::color(c));
                    if hit(u, r, ("palette", n), a, true) {
                        p.surface = a.into();
                        p.ink = b.into();
                        p.accent = c.into();
                    }
                }
                for (key, name, txt, max) in [
                    ("ui-name", "name", &mut p.title, 28),
                    ("ui-intro", "intro", &mut p.intro, 88),
                    ("ui-start", "start", &mut p.start, 12),
                    ("ui-win", "win", &mut p.win, 30),
                    ("ui-lose", "lose", &mut p.lose, 30),
                ] {
                    let _ = cast::field(u, key, l(name), txt, max);
                }
                pages::editor(
                    u,
                    p,
                    &mut self.page,
                    &mut self.widget,
                    &mut self.page_canvas,
                    &mut self.picker,
                    (s == &panel.spec).then_some(panel),
                    i,
                );
                for (key, n, min, max) in [
                    ("size", &mut p.size, 12, 22),
                    ("columns", &mut p.columns, 1, 3),
                    ("corner", &mut p.corner, 0, 20),
                ] {
                    let r = u.allocate_space(vec2(w, 48.)).1;
                    text(
                        u,
                        rect(r.left(), r.top(), w - 102., 44.),
                        &format!("{}  {}", l(key), n),
                        15.,
                        true,
                        INK,
                    );
                    if button(
                        u,
                        rect(r.right() - 96., r.top(), 44., 44.),
                        &format!("less-{key}"),
                        "−",
                        false,
                        *n > min,
                    ) {
                        *n -= 1
                    }
                    if button(
                        u,
                        rect(r.right() - 46., r.top(), 44., 44.),
                        &format!("more-{key}"),
                        "+",
                        false,
                        *n < max,
                    ) {
                        *n += 1
                    }
                }
                let bottom = p.dock == Dock::Bottom;
                if timeline::button_row(
                    u,
                    "ui-dock",
                    &format!(
                        "{}   {}",
                        l("dock"),
                        l(if bottom { "bottom" } else { "top" })
                    ),
                    false,
                    true,
                ) {
                    p.dock = if bottom { Dock::Top } else { Dock::Bottom };
                }
                if timeline::button_row(
                    u,
                    "ui-motion",
                    &format!(
                        "{}   {}",
                        l("motion"),
                        l(if p.motion { "on" } else { "off" })
                    ),
                    false,
                    true,
                ) {
                    p.motion ^= true;
                }
            } else {
                timeline::paragraph(u, l("fields"), 15., INK);
                for key in Field::ALL {
                    let pos = p.fields.iter().position(|v| *v == key);
                    if !key.accepts(s) && pos.is_none() {
                        continue;
                    }
                    let code = serde_json::to_value(key).unwrap();
                    let name = tr(i, code.as_str().unwrap());
                    let tag = pos
                        .map_or_else(|| format!("+   {name}"), |n| format!("{}   {name}", n + 1));
                    let valid = if pos.is_some() {
                        // 先让作者改绑或删除页面控件，再允许移除其依赖的读数。
                        p.fields.len() > 1
                            && !p
                                .pages
                                .iter()
                                .flat_map(|p| &p.widgets)
                                .any(|w| w.field == Some(key))
                    } else {
                        p.fields.len() < 6
                    };
                    if timeline::button_row(
                        u,
                        &format!("ui-field-{key:?}"),
                        &tag,
                        pos.is_some(),
                        valid,
                    ) {
                        if let Some(index) = pos {
                            p.fields.remove(index);
                            p.layout.tiles.retain(|v| v.field != key);
                            p.layout.pins.retain(|v| v.field != key);
                        } else if !p.try_add_readout(key, canvas_bounds) {
                            self.no_room = Some(key);
                        }
                    }
                    if !valid {
                        let reason = if pos.is_none() { "maxReadings" }
                            else if p.fields.len() == 1 { "lastReading" } else { "linkedReading" };
                        timeline::paragraph(u, l(reason), 14., MUTED);
                    }
                    if key == Field::ReadyIn {
                        timeline::paragraph(u, l("cooldownHelp"), 14., MUTED);
                    }
                    if self.no_room == Some(key) {
                        timeline::paragraph(u, l("noRoom"), 14., AMBER);
                    }
                }
                layout_panel(u, p, i);
                rules_panel(u, p, s, panel, i);
            }
            if timeline::button_row(u, "ui-remove", l("remove"), false, true) {
                self.current = None;
            }
        });
        self.keep(old)
    }
}

// 属性写入和对话复用相同的绑定。只编辑草稿，撤销或取消不触发试玩输入。
fn layout_panel(u: &mut Ui, p: &mut UiProgram, i: usize) {
    use gameplay::hud_tiles::Anchor;
    let l = |k| tr(i, k);
    let w = u.available_width();
    let title = |f: Field| {
        let key = serde_json::to_value(f).unwrap();
        tr(i, key.as_str().unwrap())
    };
    timeline::paragraph(u, l("layout"), 15., INK);
    for (key, n, max) in [
        ("gap", &mut p.layout.gap, 12),
        ("landscape", &mut p.layout.landscape_columns, 3),
    ] {
        let r = u.allocate_space(vec2(w, 48.)).1;
        let value = if key == "landscape" && *n == 0 {
            l("inherit").to_string()
        } else {
            n.to_string()
        };
        text(
            u,
            rect(r.left(), r.top(), w - 102., 44.),
            &format!("{}  {value}", l(key)),
            15.,
            true,
            INK,
        );
        if button(
            u,
            rect(r.right() - 96., r.top(), 44., 44.),
            &format!("layout-less-{key}"),
            "−",
            false,
            *n > 0,
        ) {
            *n -= 1;
        }
        if button(
            u,
            rect(r.right() - 46., r.top(), 44., 44.),
            &format!("layout-more-{key}"),
            "+",
            false,
            *n < max,
        ) {
            *n += 1;
        }
    }
    let mut swap = None;
    for (idx, &field) in p.fields.iter().enumerate() {
        let mut t = p.layout.tile(field);
        let caption = format!("{}  {}", idx + 1, title(field));
        let split = u.painter().layout_no_wrap(caption.clone(), font(15., true), INK).size().x > w - 102.;
        if split {
            timeline::paragraph(u, &caption, 15., INK);
        }
        let r = u.allocate_space(vec2(w, 48.)).1;
        if !split {
        text(
            u,
            rect(r.left(), r.top(), w - 102., 44.),
            &caption,
            15.,
            true,
            INK,
        );
        }
        if button(
            u,
            rect(r.right() - 96., r.top(), 44., 44.),
            &format!("layout-up-{field:?}"),
            "↑",
            false,
            idx > 0,
        ) {
            swap = Some((idx, idx - 1));
        }
        if button(
            u,
            rect(r.right() - 46., r.top(), 44., 44.),
            &format!("layout-down-{field:?}"),
            "↓",
            false,
            idx + 1 < p.fields.len(),
        ) {
            swap = Some((idx, idx + 1));
        }
        if let Some(n) = p.layout.pins.iter().position(|v| v.field == field) {
            let pos = p.layout.pins[n].pos;
            let r = u.allocate_space(vec2(w, 48.)).1;
            text(
                u,
                rect(r.left(), r.top(), w - 102., 44.),
                &format!("{}  {}%", l("width"), pos[2] / 10),
                14.,
                true,
                INK,
            );
            for (k, step) in [-50i32, 50].into_iter().enumerate() {
                let mut candidate = p.layout.clone();
                candidate.pins[n].pos[2] = (i32::from(pos[2]) + step).clamp(200, 1000) as u16;
                if button(
                    u,
                    rect(r.right() - 96. + 50. * k as f32, r.top(), 44., 44.),
                    &format!("pin-width-{idx}-{k}"),
                    if k == 0 { "−" } else { "+" },
                    false,
                    candidate != p.layout && candidate.valid_pins(&p.fields),
                ) {
                    p.layout = candidate;
                }
            }
        }
        let dock = match t.dock {
            Anchor::Top => "top",
            Anchor::Bottom => "bottom",
            Anchor::Inherit => "inherit",
        };
        let mut opts = vec![
            (dock, t.dock != Anchor::Inherit),
            ("wide", t.wide),
            ("center", t.center),
        ];
        if gameplay::hud_meter::supports(field) {
            opts.push(("meter", t.meter));
        }
        // 窄栏优先换行，不压缩触控尺寸；每次改变都进入工作流原有撤销栈。
        let cols = if w >= 350. {
            opts.len()
        } else if w >= 174. {
            2
        } else {
            1
        };
        for (row, items) in opts.chunks(cols).enumerate() {
            let r = u.allocate_space(vec2(w, 48.)).1;
            let unit = (w + 5.) / items.len() as f32;
            for (index, &(key, on)) in items.iter().enumerate() {
                let k = row * cols + index;
                if button(
                    u,
                    rect(r.left() + unit * index as f32, r.top(), unit - 5., 44.),
                    &format!("layout-{field:?}-{k}"),
                    l(key),
                    on,
                    k >= 2 || p.layout.pins.is_empty(),
                ) {
                    match k {
                        0 => {
                            t.dock = match t.dock {
                                Anchor::Inherit => Anchor::Top,
                                Anchor::Top => Anchor::Bottom,
                                Anchor::Bottom => Anchor::Inherit,
                            }
                        }
                        1 => t.wide = !t.wide,
                        2 => t.center = !t.center,
                        _ => t.meter = !t.meter,
                    }
                    p.layout.put(t);
                }
            }
        }
    }
    if let Some((a, b)) = swap {
        p.fields.swap(a, b);
    }
    if timeline::button_row(
        u,
        "reset-ui-layout",
        l("resetLayout"),
        false,
        !p.layout.is_default(),
    ) {
        p.layout = Default::default();
    }
}

// 面板内只演算当前试玩帧，不发送事件、不推进关卡。规则的名字保持稳定，不能删除仍被引用的上游。
fn rules_panel(u: &mut Ui, p: &mut UiProgram, spec: &Spec, panel: &Panel, i: usize) {
    use gameplay::hud::conditions::{Op, Rule};
    let t = |k| tr(i, k);
    let title = [
        "Conditions",
        "条件提示",
        "條件提示",
        "条件付きヒント",
        "조건부 안내",
        "Avisos condicionales",
        "Conseils conditionnels",
    ][i];
    timeline::paragraph(u, title, 16., INK);
    let labels = [
        "hint-a", "hint-b", "hint-c", "hint-d", "hint-e", "hint-f", "hint-g", "hint-h",
    ];
    let matching = spec == &panel.spec;
    let trace = if matching {
        p.trace(&panel.session, panel.chapter_index())
    } else {
        [false; 8]
    };
    let choices = Field::ALL
        .into_iter()
        .filter(|f| f.numeric() && f.accepts(spec))
        .collect::<Vec<_>>();
    let mut drop = None;
    for idx in 0..p.rules.len() {
        let (before, tail) = p.rules.split_at_mut(idx);
        let (r, after) = tail.split_first_mut().unwrap();
        let name = serde_json::to_value(r.field).unwrap();
        let word = tr(i, name.as_str().unwrap());
        let read = matching
            .then(|| r.field.value(&panel.session, panel.chapter_index()))
            .flatten()
            .map_or_else(|| "—".into(), |n| n.to_string());
        let result = if !matching {
            "…"
        } else if trace[idx] {
            "✓"
        } else {
            "–"
        };
        // 窄栏保留完整比较式。按段落实用字体测量，避免数值独自落到下一行。
        let heading = format!("{result}  {}    {word}", r.id);
        let comparison = format!("{read}  {}  {}", r.op.label(), r.value);
        let summary = format!("{heading}  {comparison}");
        let ink = if trace[idx] { LINK } else { INK };
        if u.painter().layout_no_wrap(summary.clone(), font(15., false), ink).size().x > u.available_width() {
            timeline::paragraph(u, &heading, 15., ink);
            timeline::paragraph(u, &comparison, 15., ink);
        } else {
            timeline::paragraph(u, &summary, 15., ink);
        }
        // 翻译较长时把数值操作独立成行，不能用缩小触控区换取单行。
        let split = u.painter().layout_no_wrap(word.into(), font(15., true), INK).size().x + 24. > u.available_width() - 152.;
        let row = u.allocate_space(vec2(u.available_width(), if split { 96. } else { 48. })).1;
        let y = row.top();
        let left = if split { row.width() } else { row.width() - 152. };
        if button(
            u,
            rect(row.left(), y, left, 44.),
            &format!("rule-source-{idx}"),
            word,
            false,
            true,
        ) {
            let next = choices
                .iter()
                .position(|f| *f == r.field)
                .map_or(0, |n| (n + 1) % choices.len());
            r.field = choices[next];
            r.value = 1;
        }
        let x = row.right() - 146.;
        let y = if split { y + 48. } else { y };
        if button(
            u,
            rect(x, y, 44., 44.),
            &format!("rule-op-{idx}"),
            r.op.label(),
            false,
            true,
        ) {
            r.op = r.op.next();
        }
        let max = if r.field == Field::Chapter {
            spec.chapters.len() as u32 + 1
        } else {
            1_000_000
        };
        if button(
            u,
            rect(x + 51., y, 44., 44.),
            &format!("rule-dec-{idx}"),
            "−",
            false,
            r.value > u32::from(r.field == Field::Chapter),
        ) {
            r.value -= 1;
        }
        if button(
            u,
            rect(x + 102., y, 44., 44.),
            &format!("rule-inc-{idx}"),
            "+",
            false,
            r.value < max,
        ) {
            r.value += 1;
        }
        if !before.is_empty() {
            let dep = if r.requires.is_empty() {
                "—"
            } else {
                &r.requires
            };
            let prefix = [
                "Requires",
                "前置条件",
                "前置條件",
                "前提条件",
                "선행 조건",
                "Requisito",
                "Prérequis",
            ][i];
            if timeline::button_row(
                u,
                &format!("rule-after-{idx}"),
                &format!("{prefix}   {dep}"),
                false,
                true,
            ) {
                let next = before
                    .iter()
                    .position(|a| a.id == r.requires)
                    .map_or(0, |n| n + 1);
                r.requires = before.get(next).map(|b| b.id.clone()).unwrap_or_default();
            }
        }
        cast::field(u, labels[idx], title, &mut r.text, 24);
        if timeline::button_row(
            u,
            &format!("drop-rule-{idx}"),
            &format!("−   {}", r.id),
            false,
            after.iter().all(|a| a.requires != r.id),
        ) {
            drop = Some(idx);
        }
    }
    if let Some(k) = drop {
        p.rules.remove(k);
    }
    if timeline::button_row(
        u,
        "add-rule",
        &format!("+   {title}"),
        false,
        p.rules.len() < 8,
    ) {
        let id = (1..=8)
            .map(|j| format!("r{j}"))
            .find(|id| p.rules.iter().all(|r| r.id != *id))
            .unwrap();
        p.rules.push(Rule {
            id,
            field: Field::Chapter,
            op: Op::Eq,
            value: 1,
            requires: String::new(),
            text: String::new(),
        });
    }
    if matching && let Some(msg) = p.message(&panel.session, panel.chapter_index()) {
        timeline::paragraph(u, &format!("{}   {msg}", t("preview")), 14., LINK);
    }
}
