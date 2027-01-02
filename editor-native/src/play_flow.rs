//! 只编辑当前作品的作者节点。试跑前保留原会话，任何校验失败都不影响原进度。
use super::*;
#[path = "play_balance.rs"]
mod balance_ui;
#[path = "play_cast.rs"]
mod cast;
#[path = "play_ui_edit.rs"]
mod game_ui;
use gameplay::{
    flow::{Edit, Program},
    flow_copy::tr,
};
pub(super) struct Sheet {
    confirm_discard: bool,
    interface: game_ui::EditorUi,
    report: balance_ui::Report,
    original: Program,
    graph: Program,
    undo: Vec<Program>,
    node: usize,
    current: usize,
    last_error: Option<&'static str>,
}
impl Sheet {
    // 系统返回和页面返回走同一个确认框。二次系统返回取消放弃，不默许删除草稿。
    pub(super) fn back(&mut self) -> bool {
        if self.confirm_discard {
            self.confirm_discard = false;
            return false;
        }
        if self.interface.open {
            self.interface.open = false;
            return false;
        }
        if self.graph != self.original || self.interface.changed() {
            self.confirm_discard = true;
            return false;
        }
        self.close_level()
    }
    fn close_level(&mut self) -> bool {
        self.confirm_discard = false;
        true
    }
    pub(super) fn open(spec: &Spec, node: usize) -> Result<Self> {
        let graph = Program::read(spec)?;
        Ok(Self {
            confirm_discard: false,
            interface: Default::default(),
            report: Default::default(),
            original: graph.clone(),
            graph,
            undo: Vec::new(),
            node,
            current: node,
            last_error: None,
        })
    }
    fn edit(&mut self, edit: Edit) {
        let before = self.graph.clone();
        self.last_error = self.graph.edit(self.node, edit).err();
        if self.last_error.is_none() {
            if self.undo.len() == 32 {
                self.undo.remove(0);
            }
            self.undo.push(before);
        }
    }
    fn map(&mut self, ui: &mut Ui, area: Rect, i: usize) {
        scroll(ui, area, "flow-map", |u| {
            let n = self.graph.len();
            let w = u.available_width() - 5.;
            let canvas = u.allocate_space(vec2(w, 84. * n as f32 + 44.)).1;
            let block = |j: usize| {
                rect(
                    canvas.left() + 5.,
                    canvas.top() + 84. * (j - 1) as f32,
                    w - 57.,
                    65.,
                )
            };
            let pen = Stroke::new(1.65, LINK);
            let mut track = 0;
            for j in 1..=n {
                let a = block(j);
                if let Some(e) = &self.graph.node(j).unwrap().exit
                    && let Some(c) = e.choices.get(1)
                {
                    let b = block(usize::from(c.to));
                    let x = a.right() + 9. + 5. * track as f32;
                    track += 1;
                    let from = a.right_center() - vec2(0., 7.);
                    let to = b.right_center() + vec2(0., 7.);
                    let line = Stroke::new(
                        if self.node == j { 2.5 } else { 1.4 },
                        if self.node == j { BLUE } else { MUTED },
                    );
                    u.painter().line_segment([from, pos2(x, from.y)], line);
                    u.painter()
                        .line_segment([pos2(x, from.y), pos2(x, to.y)], line);
                    u.painter().arrow(pos2(x, to.y), vec2(to.x - x, 0.), line);
                }
                u.painter().arrow(a.center_bottom(), vec2(0., 18.), pen);
            }
            for j in 1..=n {
                let a = block(j);
                let sel = self.node == j;
                let node = self.graph.node(j).unwrap();
                let heading = format!(
                    "#{j}   {}{}",
                    node.level.title,
                    if j == self.current {
                        format!(" · {}", tr(i, "active"))
                    } else {
                        String::new()
                    }
                );
                let sub = if let Some(e) = &node.exit {
                    e.choices
                        .iter()
                        .map(|c| {
                            format!(
                                "{} → {}",
                                c.label,
                                if c.to == 0 {
                                    tr(i, "end").to_string()
                                } else {
                                    format!("#{}", c.to)
                                }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("    ")
                } else {
                    format!(
                        "{}   ·   {} {}",
                        gameplay::genre::label(node.level.genre, i),
                        tr(i, "difficulty"),
                        node.level.difficulty
                    )
                };
                if sel {
                    fill(u, a, 11, BLUE)
                } else {
                    card(u, a, 11, BORDER)
                }
                text(
                    u,
                    rect(a.left() + 11., a.top() + 4., a.width() - 21., 28.),
                    &heading,
                    15.,
                    true,
                    if sel { WHITE } else { INK },
                );
                text(
                    u,
                    rect(a.left() + 11., a.top() + 31., a.width() - 21., 28.),
                    &sub,
                    13.,
                    false,
                    if sel { WHITE } else { LINK },
                );
                if hit(u, a, ("flow-node", j), &heading, true) {
                    self.node = j;
                    self.last_error = None;
                }
                if j == self.current
                    && u.memory(|m| {
                        !m.data
                            .get_temp::<bool>(u.id().with("scrolled"))
                            .unwrap_or(false)
                    })
                {
                    u.scroll_to_rect(a, Some(egui::Align::Center));
                    u.memory_mut(|m| m.data.insert_temp(u.id().with("scrolled"), true));
                }
            }
            center(
                u,
                rect(
                    block(n + 1).left(),
                    block(n + 1).top(),
                    block(n + 1).width(),
                    44.,
                ),
                tr(i, "end"),
                14.,
                true,
                MUTED,
            );
        });
    }
    fn props(&mut self, ui: &mut Ui, area: Rect, i: usize, enabled: bool, panel: &Panel) {
        let id = self.node;
        let node = self.graph.node(id).unwrap().clone();
        let l = &node.level;
        let live = self.graph == self.original;
        scroll(ui, area, ("flow-fields", id), |u| {
            let header = format!(
                "#{}   {}  ·  {}",
                id,
                l.title,
                gameplay::genre::label(l.genre, i)
            );
            timeline::paragraph(u, &header, 16., INK);
            self.report.draw(u, i, &self.original, &self.graph, id);
            let count = self.original.len() as u16;
            let mut adjust = |u: &mut Ui,
                              key: &str,
                              name: &str,
                              v: u16,
                              min: u16,
                              max: u16,
                              step: u16,
                              f: &dyn Fn(u16) -> Edit| {
                let r = u.allocate_space(vec2(u.available_width() - 4., 50.)).1;
                let value = format!("{name}    {v}");
                text(
                    u,
                    rect(r.left(), r.top(), r.width() - 105., 44.),
                    &value,
                    14.,
                    false,
                    INK,
                );
                for (up, x, sign) in [(false, r.right() - 96., "−"), (true, r.right() - 44., "+")]
                {
                    let b = rect(x, r.top(), 44., 44.);
                    let valid = enabled && if up { v < max } else { v > min };
                    if valid {
                        card(u, b, 9, BORDER)
                    } else {
                        fill(u, b, 9, OFF)
                    }
                    center(u, b, sign, 21., true, if valid { LINK } else { MUTED });
                    if hit(
                        u,
                        b,
                        ("flow-step", id, key, up),
                        &format!("{value} {sign}"),
                        valid,
                    ) {
                        self.edit(f(if up {
                            v.saturating_add(step).min(max)
                        } else {
                            v.saturating_sub(step).max(min)
                        }));
                    }
                }
            };
            adjust(
                u,
                "difficulty",
                tr(i, "difficulty"),
                l.difficulty.into(),
                1,
                5,
                1,
                &|v| Edit::Difficulty(v as u8),
            );
            adjust(
                u,
                "length",
                tr(i, "length"),
                l.length.into(),
                2,
                6,
                1,
                &|v| Edit::Length(v as u8),
            );
            if let Some(g) = &node.guide {
                timeline::paragraph(
                    u,
                    &format!("{} · {}", tr(i, "resident"), g.speaker),
                    14.,
                    LINK,
                );
                if let Some(life) = &g.life {
                    timeline::paragraph(
                        u,
                        &format!("{} · {} ↔ {}", life.job, life.faction, life.rival),
                        13.,
                        MUTED,
                    );
                    if live && let gameplay::Frame::Story(st) = panel.session.frame() {
                        let home = panel.starts[id - 1] as u16;
                        let chapter =
                            |scene: u16| panel.starts.partition_point(|&v| v <= scene as usize);
                        if let Some((total, visits, where_now)) = panel.session.census(home) {
                            timeline::paragraph(
                                u,
                                &format!(
                                    "{} #{} · {} {} · {} {}",
                                    tr(i, "route"),
                                    chapter(where_now),
                                    tr(i, "residents"),
                                    total,
                                    tr(i, "visiting"),
                                    visits
                                ),
                                13.,
                                LINK,
                            );
                        }
                        if let Some(s) = &st.social {
                            timeline::paragraph(
                                u,
                                &format!(
                                    "{} {:+} · {} {:+}",
                                    tr(i, "trust"),
                                    s.affinity(home),
                                    tr(i, "network"),
                                    s.links.influence(home)
                                ),
                                13.,
                                MUTED,
                            );
                            for other in panel
                                .spec
                                .parameters
                                .guides
                                .iter()
                                .flatten()
                                .filter(|g| g.life.is_some() && g.chapter as usize != id)
                            {
                                let bond = s
                                    .links
                                    .bond(home, panel.starts[other.chapter as usize - 1] as u16);
                                timeline::paragraph(
                                    u,
                                    &format!("{} ↔ {}  {:+}", g.speaker, other.speaker, bond),
                                    13.,
                                    MUTED,
                                );
                            }
                        }
                    }
                    adjust(u, "pace", tr(i, "pace"), life.pace, 10, 60, 1, &Edit::Pace);
                    adjust(
                        u,
                        "density",
                        tr(i, "residents"),
                        life.residents,
                        1 + g.shifts.len() as u16,
                        1024,
                        16,
                        &Edit::Density,
                    );
                    // 名单采用作者关号，关系和当前班次必须用实际起始幕号加班次定位。
                    let home = panel.starts[id - 1] as u16;
                    for (k, person) in g.shifts.iter().enumerate() {
                        let Some(life) = &person.life else { continue };
                        let key = home + (k as u16 + 1) * gameplay::guide::REGION_COUNT;
                        let mut line = format!(
                            "{} #{} · {} · {}",
                            tr(i, "daily"),
                            k + 2,
                            person.speaker,
                            life.job
                        );
                        if live && let gameplay::Frame::Story(st) = panel.session.frame() {
                            if st.actor_home() == key {
                                line.push_str(&format!(" · {}", tr(i, "active")));
                            }
                            if let Some(s) = &st.social {
                                line.push_str(&format!(
                                    " · {} {:+}",
                                    tr(i, "trust"),
                                    s.affinity(key)
                                ));
                            }
                        }
                        timeline::paragraph(u, &line, 14., LINK);
                        timeline::paragraph(
                            u,
                            &format!("{} ↔ {} · {}", life.faction, life.rival, person.greeting),
                            13.,
                            MUTED,
                        );
                        adjust(
                            u,
                            &format!("pace-{k}"),
                            tr(i, "pace"),
                            life.pace,
                            10,
                            60,
                            1,
                            &|v| Edit::ShiftPace(k, v),
                        );
                    }
                }
            }
            if let Some(q) = l.parameters.quest() {
                timeline::paragraph(
                    u,
                    &gameplay::quest_copy::progress(i, 0, q.kills, 0, q.letters, q.xp, false),
                    14.,
                    INK,
                );
            }
            for (k, step) in node.steps.iter().enumerate() {
                timeline::paragraph(
                    u,
                    &gameplay::chain_copy::progress(
                        i,
                        k,
                        node.steps.len(),
                        id as u16,
                        step.goal.label(),
                        0,
                        step.count,
                        step.xp,
                    ),
                    14.,
                    LINK,
                );
                adjust(
                    u,
                    &format!("xp-{k}"),
                    tr(i, "reward"),
                    step.xp,
                    1,
                    500,
                    1,
                    &|v| {
                        if k == 0 {
                            Edit::Reward(v)
                        } else {
                            Edit::StepReward(k, v)
                        }
                    },
                );
            }
            if let Some(e) = &node.exit {
                timeline::paragraph(u, &format!("{} · {}", e.speaker, e.line), 14., INK);
                if let [_, choice] = e.choices.as_slice() {
                    adjust(
                        u,
                        "destination",
                        &format!("{} → #", choice.label),
                        choice.to,
                        id as u16 + 2,
                        count,
                        1,
                        &Edit::Route,
                    );
                    let a = u.allocate_space(vec2(u.available_width() - 5., 50.)).1;
                    if button(u, a, "flow-fork", tr(i, "swap"), false, enabled) {
                        self.edit(Edit::Swap);
                    }
                }
            }
            // 只展示由当前草稿实际编译得到的条件，不假设同类型关卡的出口相同。
            if let Ok(routes) = self.graph.goals(id) {
                for route in routes {
                    let mut line = format!(
                        "{} · {}",
                        tr(i, "goal"),
                        gameplay::flow_goal::describe(&route.goal, i)
                    );
                    if let Some(k) = route.requires {
                        line.push_str(&format!(" · {} #{k}", tr(i, "requires")));
                    }
                    if let Some(k) = route.grant {
                        line.push_str(&format!(" · {} #{k}", tr(i, "grant")));
                    }
                    timeline::paragraph(u, &line, 13., MUTED);
                }
            }
            cast::draw(self, u, i, enabled);
            u.add_space(10.);
        });
    }
}
pub(super) fn scroll(
    ui: &mut Ui,
    a: Rect,
    salt: impl std::hash::Hash + std::fmt::Debug,
    body: impl FnOnce(&mut Ui),
) {
    let mut column = ui.new_child(
        UiBuilder::new()
            .id_salt(&salt)
            .max_rect(a)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    column.shrink_clip_rect(a);
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .show(&mut column, |u| {
            u.set_width((a.width() - 10.).max(1.));
            body(u)
        });
}

impl Panel {
    fn restart_flow(&mut self, spec: Spec, scope: (Uuid, String, String)) -> Result<()> {
        let (project, branch, source) = scope;
        if self.dirty() || !self.book.matches_scope(project, &branch) || source.is_empty() {
            return Err(STALE);
        }
        let base = self.book.current().map_or(0, |h| h.version);
        if self.preview.as_ref().is_some_and(|v| {
            v.branch != branch || v.source != source || v.project != project || v.base != base
        }) {
            return Err(STALE);
        }
        // 手工修改要用新提案身份，不能冒用模型的原回执，也不能沿用原试玩进度。
        let proposal = Uuid::new_v4();
        let comparison = self
            .book
            .current()
            .map(|v| delta::Resolved::new(&v.spec, &spec))
            .transpose()?;
        let starts = spec.chapter_starts()?;
        let session = spec.game(project, proposal)?.start(Uuid::new_v4())?;
        self.pause();
        let mut draft = self.interface.draft.clone();
        if self.book.current().is_none_or(|edition| edition.spec != spec) {
            draft.joint = true;
            draft.revision = 0;
        }
        if let Some(p) = &draft.definition {
            p.check(&spec)?;
        }
        // 点击重新试玩后才保存已验证的作者候选，未点击预览的编辑和游戏输入不会写进正式存档。
        // 从正式版手改也保存独立草稿，原版和玩家进度保持不变。
        let previous = self.preview.as_ref().map(|p| p.proposal);
        let origin = previous.or_else(||self.book.current().map(|e|e.proposal)).ok_or(STALE)?;
        self.book.save_author_preview(previous, AuthorPreview {
            source: source.clone(), origin, proposal,
            spec: spec.clone(), ui: Some(draft.clone()),
        })?;
        self.interface = hud::State::default();
        self.interface.draft = draft.clone();
        self.preview = Some(Candidate {
            ui: draft.definition.is_some().then_some(draft),
            project,
            branch,
            source,
            base,
            proposal,
            comparison,
            spec: spec.clone(),
        });
        self.spec = spec;
        self.starts = starts;
        self.session = session;
        self.played = false;
        self.selection = None;
        self.error = None;
        self.confirm = None;
        self.saved = 0;
        Ok(())
    }

    fn preview_sheet(&mut self, sheet: &Sheet, scope: (Uuid, String, String)) -> Result<()> {
        let spec = sheet.graph.spec();
        let mut draft = self.interface.draft.clone();
        if sheet.interface.changed() {
            draft.definition = sheet.interface.current.clone();
        }
        if sheet.graph != sheet.original {
            draft.joint = true;
            draft.revision = 0;
        }
        if let Some(def) = &draft.definition {
            if sheet.interface.changed() {
                def.check_edit(&spec)?;
                self.book.verify_art(def)?;
            } else {
                def.check(&spec)?;
            }
        }
        // 已采用界面不能因改玩法顺带消失。先单独移除界面，或在同一候选保留有效定义。
        if draft.joint && draft.definition.is_none() && self.book.read_ui()?.1.is_some() {
            return Err("UI_PAIR_REQUIRED");
        }
        let prior = std::mem::replace(&mut self.interface.draft, draft.clone());
        if let Err(e) = self.restart_flow(spec, scope) {
            self.interface.draft = prior;
            return Err(e);
        }
        if let Some(c) = self.preview.as_mut() {
            c.ui = Some(draft.clone());
        }
        self.interface.draft = draft;
        Ok(())
    }
    pub(super) fn draw_flow(
        &mut self,
        ui: &mut Ui,
        i: usize,
        scope: Option<(Uuid, String, String)>,
    ) {
        let dirty = self.dirty();
        let Some(mut sheet) = self.sheet.take() else {
            return;
        };
        let a = ui.max_rect();
        fill(ui, a, 0, BG);
        let a = a.shrink(12.);
        let (x, y, w) = (a.left(), a.top(), a.width());
        if sheet.confirm_discard {
            let prompt = [
                "Discard untested edits?",
                "放弃未试跑的修改？",
                "放棄未試玩的修改？",
                "未試行の編集を破棄しますか？",
                "테스트 전 변경사항을 버릴까요?",
                "¿Descartar cambios sin probar?",
                "Abandonner les changements non testés ?",
            ][i];
            let discard = [
                "Discard",
                "放弃修改",
                "放棄修改",
                "破棄",
                "버리기",
                "Descartar",
                "Abandonner",
            ][i];
            let top = a.center().y - 64.;
            center(ui, rect(x, top, w, 52.), prompt, 16., true, INK);
            let half = (w - 10.) / 2.;
            if button(
                ui,
                rect(x, top + 68., half, 46.),
                "keep-flow",
                label("取消", i),
                true,
                true,
            ) {
                sheet.confirm_discard = false;
            }
            if button(
                ui,
                rect(x + half + 10., top + 68., half, 46.),
                "discard-flow",
                discard,
                false,
                true,
            ) && sheet.close_level()
            {
                return;
            }
            self.sheet = Some(sheet);
            return;
        }
        let allowed = scope.is_some() && !dirty;
        let l = |key| tr(i, key);
        text(ui, rect(x, y, w - 198., 44.), l("flow"), 18., true, INK);
        // 游戏网络与创作模型有独立权限。未试跑的参数修改不能混用上次作品的服务。
        if button(
            ui,
            rect(a.right() - 192., y, 96., 44.),
            "players",
            gameplay::online_copy::tr(i, "online"),
            false,
            sheet.graph == sheet.original && !sheet.interface.open && !sheet.interface.changed(),
        ) {
            self.online = Some(online_panel::Online::new(&self.spec));
            self.sheet = Some(sheet);
            return;
        }
        if button(
            ui,
            rect(a.right() - 89., y, 89., 44.),
            "flow-close",
            l("back"),
            false,
            true,
        ) {
            if !sheet.back() {
                self.sheet = Some(sheet);
            }
            return;
        }
        let ui_word = gameplay::hud::copy::tr(i, "ui");
        let play_word = [
            "Gameplay",
            "玩法",
            "玩法",
            "ゲームプレイ",
            "게임플레이",
            "Jugabilidad",
            "Jouabilité",
        ][i];
        let half = (w - 6.) / 2.;
        // 同一份工作流的两种编辑范围，切换不替换草稿、玩家会话或撤销历史。
        if button(
            ui,
            rect(x, y + 49., half, 44.),
            "tab-play",
            play_word,
            !sheet.interface.open,
            true,
        ) {
            sheet.interface.open = false;
        }
        if button(
            ui,
            rect(x + half + 6., y + 49., half, 44.),
            "tab-ui",
            ui_word,
            sheet.interface.open,
            true,
        ) {
            sheet
                .interface
                .begin(self.interface.draft.definition.clone());
        }
        let b = rect(x, y + 100., w, (a.height() - 191.).max(40.));
        let (map, props) = if b.width() > 560. && b.width() > b.height() {
            let left = b.width() * 0.45;
            (
                rect(x, b.top(), left, b.height()),
                rect(x + left + 10., b.top(), w - left - 10., b.height()),
            )
        } else {
            let h = b.height() * 0.44;
            (
                rect(x, b.top(), w, h),
                rect(x, b.top() + h + 9., w, b.height() - h - 9.),
            )
        };
        if sheet.interface.open {
            let t = |k| gameplay::hud::copy::tr(i, k);
            let spec = sheet.graph.spec();
            sheet.interface.draw(ui, b, &spec, i, allowed, self);
            let changed = sheet.interface.changed() || sheet.original != sheet.graph;
            let valid = sheet
                .interface
                .current
                .as_ref()
                .is_none_or(|v| v.check_edit(&spec).is_ok());
            let y = a.bottom() - 46.;
            let width = (w - 18.) / 4.;
            let message = sheet
                .last_error
                .unwrap_or_else(|| if changed { l("pending") } else { t("design") });
            text(
                ui,
                rect(x, y - 38., w, 30.),
                message,
                14.,
                false,
                if valid { INK } else { AMBER },
            );
            if button(
                ui,
                rect(x, y, width, 46.),
                "ui-undo",
                l("restore"),
                false,
                sheet.interface.can_undo(),
            ) {
                sheet.interface.undo();
            }
            let redo = [
                "Redo",
                "重做",
                "重做",
                "やり直す",
                "다시 실행",
                "Rehacer",
                "Rétablir",
            ][i];
            if button(
                ui,
                rect(x + width + 6., y, width, 46.),
                "ui-redo",
                redo,
                false,
                sheet.interface.can_redo(),
            ) {
                sheet.interface.redo();
            }
            if button(
                ui,
                rect(x + 2. * width + 12., y, width, 46.),
                "ui-reset",
                t("reset"),
                false,
                sheet.interface.changed(),
            ) {
                sheet.interface.reset();
            }
            if button(
                ui,
                rect(x + 3. * width + 18., y, width, 46.),
                "ui-test",
                t("preview"),
                true,
                changed && valid && allowed,
            ) && let Some(scope) = scope
            {
                match self.preview_sheet(&sheet, scope) {
                    Ok(()) => return,
                    Err(e) => sheet.last_error = Some(e),
                }
            }
            self.sheet = Some(sheet);
            return;
        }
        sheet.map(ui, map, i);
        card(ui, props, 12, LINE);
        sheet.props(ui, props.shrink(10.), i, allowed, self);
        let changed = sheet.graph != sheet.original || sheet.interface.changed();
        let err = sheet.last_error;
        let status = if dirty {
            label("未保存", i)
        } else if !allowed || err.is_some() {
            l("blocked")
        } else if changed {
            l("pending")
        } else {
            l("preview")
        };
        text(
            ui,
            rect(x, a.bottom() - 83., w, 33.),
            status,
            13.,
            false,
            if err.is_some() || !allowed {
                AMBER
            } else {
                MUTED
            },
        );
        let y = a.bottom() - 46.;
        let bw = (w - 16.) / 3.;
        if button(
            ui,
            rect(x, y, bw, 46.),
            "flow-undo",
            l("restore"),
            false,
            !sheet.undo.is_empty(),
        ) {
            sheet.graph = sheet.undo.pop().unwrap();
            sheet.last_error = None;
        }
        if button(
            ui,
            rect(x + bw + 8., y, bw, 46.),
            "flow-reset",
            l("reset"),
            false,
            sheet.original != sheet.graph,
        ) {
            sheet.graph = sheet.original.clone();
            sheet.undo.clear();
            sheet.last_error = None;
        }
        if button(
            ui,
            rect(x + 2. * bw + 16., y, bw, 46.),
            "flow-preview",
            l("run"),
            true,
            allowed && changed,
        ) && let Some(scope) = scope
        {
            match self.preview_sheet(&sheet, scope) {
                Ok(()) => return,
                Err(e) => sheet.last_error = Some(e),
            }
        }
        self.sheet = Some(sheet);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_pages_preview_adopt_and_reopen_without_replacing_level() {
        let project = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("play-pages-{project}"));
        std::fs::create_dir(&dir).unwrap();
        let open = || Book::open(&dir, project, "main").unwrap();
        let mut book = open();
        let spec = blueprint::parse(
            r#"{"title":"山径","genre":5,"view":"Isometric","length":2,"difficulty":2,"seed":7}"#,
        )
        .unwrap();
        book.adopt(0, "scene", Uuid::new_v4(), spec.clone())
            .unwrap();
        let mut panel = Panel::new(book, None).unwrap();
        // 没有检查点时每次开局都会分配新 run。先保存真实进度，再逐字节对照重开结果。
        panel
            .input_step(Pad {
                axis: [1, 0],
                ..Default::default()
            })
            .unwrap();
        panel.save().unwrap();
        let old = panel.session.save().unwrap();
        let mut sheet = Sheet::open(&spec, 1).unwrap();
        sheet.interface.begin(None);
        let mut program = gameplay::hud::UiProgram::default();
        program.pages=serde_json::from_str(r##"[{"id":"stage","title":"旅程","widgets":[
            {"id":"reading","kind":"text","field":"chapter","text":"章节","rect":[10,50,900,120],"style":{"align":"right","size":24}},
            {"id":"progress","kind":"bar","field":"chapter","rect":[10,200,900,90]},
            {"id":"back","kind":"button","action":"close","text":"返回","rect":[500,810,470,120],"style":{"ink":"#000000","fill":"#FBCE54"}}]}]"##).unwrap();
        sheet.interface.current = Some(program.clone());
        panel
            .preview_sheet(&sheet, (project, "main".to_owned(), "scene".to_owned()))
            .unwrap();
        assert_eq!(open().read_ui().unwrap(), (0, None));
        panel
            .input_step(Pad {
                axis: [1, 0],
                ..Default::default()
            })
            .unwrap();
        panel.save().unwrap();
        assert_eq!(open().read_ui().unwrap(), (0, None));
        panel.save().unwrap();
        drop(panel);
        let restored = Panel::new(open(), None).unwrap();
        assert_eq!(restored.book.current().unwrap().version, 1);
        assert_eq!(restored.interface.draft.definition.as_ref(), Some(&program));
        assert_eq!(restored.session.save().unwrap(), old);
        drop(restored);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn manual_flow_replays_then_adopts_in_isolation_and_reopens() {
        let project = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("play-flow-{project}"));
        std::fs::create_dir(&dir).unwrap();
        let open = || Book::open(&dir, project, "main").unwrap();
        let mut book = open();
        let source = "scene";
        let orig = blueprint::parse(
            r#"{"title":"浮岛","genre":5,"view":"Isometric","seed":3,"difficulty":2,"length":2}"#,
        )
        .unwrap();
        book.adopt(0, source, Uuid::new_v4(), orig.clone()).unwrap();
        let mut panel = Panel::new(book, None).unwrap();
        panel.open_flow().unwrap();
        assert!(panel.sheet.is_some());
        let mut state = State {
            panel: Some(panel),
            ..Default::default()
        };
        assert!(state.back());
        let mut panel = state.panel.take().unwrap();
        assert!(panel.sheet.is_none());
        let mut graph = Program::read(&panel.spec).unwrap();
        graph.edit(1, Edit::Length(4)).unwrap();
        let scope = (project, "main".to_owned(), source.to_owned());
        assert!(
            panel
                .restart_flow(graph.spec(), (project, "other".into(), source.into()))
                .is_err()
        );
        panel.restart_flow(graph.spec(), scope.clone()).unwrap();
        let reopened = open();
        let prior = reopened.current().unwrap();
        let kept = reopened.author_preview(prior.proposal, source).unwrap().unwrap();
        assert_eq!(kept.spec,graph.spec());
        assert_eq!(prior.spec,orig);
        assert_eq!(prior.version,1);
        assert!(panel.preview.is_some());
        assert_eq!(panel.session.cursor().sequence, 0);
        panel.save().unwrap();
        panel.save().unwrap();
        assert_eq!(open().current().unwrap().spec, orig);
        panel
            .input_step(Pad {
                axis: [1, 0],
                ..Default::default()
            })
            .unwrap();
        assert!(panel.played);
        panel.save().unwrap();
        assert_eq!(open().current().unwrap().spec, orig);
        panel.save().unwrap();
        let mut next = Panel::new(open(), None).unwrap();
        assert_eq!(next.spec, graph.spec());
        assert_eq!(next.book.current().unwrap().version, 2);
        next.input_step(Pad {
            axis: [1, 0],
            ..Default::default()
        })
        .unwrap();
        assert!(next.restart_flow(orig, scope).is_err());
        drop((panel, next));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
#[test]
fn discard_requires_an_explicit_choice_in_each_mode() {
    let spec = blueprint::parse(
        r#"{"title":"落日","genre":5,"view":"Side","difficulty":1,"length":2,"seed":5}"#,
    )
    .unwrap();
    let mut sheet = Sheet::open(&spec, 1).unwrap();
    sheet.interface.begin(None);
    sheet.interface.current = Some(gameplay::hud::UiProgram::default());
    assert!(!sheet.back() && !sheet.interface.open && sheet.interface.changed());
    assert!(!sheet.back() && sheet.confirm_discard);
    assert!(!sheet.back() && !sheet.confirm_discard && sheet.interface.changed());
    sheet.interface.begin(None);
    assert!(sheet.interface.current.is_some());
    sheet.interface.reset();
    sheet.interface.undo();
    assert!(sheet.interface.current.is_some());
    sheet.interface.redo();
    assert!(sheet.interface.current.is_none());
    assert!(!sheet.back() && !sheet.interface.open);
    sheet.edit(Edit::Length(3));
    assert!(!sheet.back() && sheet.confirm_discard);
    assert!(sheet.close_level());
}

// 复用正式编排面板的校验、文案与布局，分别触发组件引用、上限和最后一项保护。
#[cfg(test)]
pub(super) fn capture_binding_editor(ui: &mut Ui, panel: &Panel, number: usize) {
    use gameplay::hud::{Field, conditions::{Op,Rule}};
    let mut editor = game_ui::EditorUi::default();
    let mut def = panel.interface.draft.definition.clone().unwrap();
    if matches!(number, 31 | 33) {
        def.fields.extend([Field::Title, Field::Steps]);
        def.rules.push(Rule {
            id: "ready".into(), field: Field::ReadyIn, op: Op::Eq, value: 0,
            requires: String::new(), text: "Ready".into(),
        });
    } else if number == 32 {
        def.fields = vec![Field::Gates];
    }
    def.check(&panel.spec).unwrap();
    editor.begin(Some(def));
    editor.data = true;
    let area = ui.max_rect().shrink(8.);
    editor.draw(ui, area, &panel.spec, if matches!(number, 31 | 33) { 0 } else { 1 }, true, panel);
    assert!(!editor.changed());
}
