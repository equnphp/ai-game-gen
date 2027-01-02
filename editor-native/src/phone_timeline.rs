//! 手机编辑器时间线。任务进行中、原号待查、已经采用和候选待审来自不同回执。
use super::*;
#[path = "phone_delivery_panel.rs"]
mod delivery_panel;
use crate::chat_panel::{ChatMessage, Speaker, Stage};
use crate::design::Tone;
pub(super) fn paragraph(ui: &mut Ui, s: &str, sz: f32, c: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(s).font(font(sz, false)).color(c)).wrap());
}
pub(super) fn block(ui: &mut Ui, r: Rect, id: &str) -> Ui {
    let mut u = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    u.shrink_clip_rect(r);
    u
}
pub(super) fn bubble(ui: &mut Ui, s: &str) {
    let w = ui.available_width();
    let avail = (w - 48.).max(64.);
    // 气泡与实际消息分开布局。中文长句在可读宽度内折行，绝不把换行写回消息。
    let limit = (avail - 32.).max(32.);
    let chinese = s.chars().take(40).any(|x| matches!(x, '一'..='鿿'));
    let wrap = if chinese {
        (limit - 36.).max(limit * 0.86)
    } else {
        limit
    };
    let mut job = egui::text::LayoutJob::simple(s.to_string(), font(15., false), INK, wrap);
    if let Some(run) = job.sections.first_mut() {
        run.format.line_height = Some(25.);
    }
    let g = ui.painter().layout_job(job);
    let (line, _) = ui.allocate_exact_size(vec2(w, g.size().y + 24.), Sense::hover());
    let width = if g.rows.len() > 1 {
        avail
    } else {
        g.size().x + 32.
    };
    let bubble = Rect::from_min_max(pos2(line.right() - width, line.top()), line.max);
    fill(ui, bubble, 15, Color32::from_rgb(223, 235, 255));
    ui.painter().galley(bubble.min + vec2(16., 10.5), g, INK);
}
pub(super) fn assistant(ui: &mut Ui, c: CopyBook, msg: &str, details: bool) -> bool {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
    logo(ui, rect(line.left(), line.top() + 12., 25., 25.));
    text(
        ui,
        rect(line.left() + 35., line.top(), 100., 44.),
        "GameGen",
        14.,
        true,
        INK,
    );
    let r = rect(line.right() - 119., line.top(), 119., 44.);
    if details {
        label(ui, r, t(c, 49), 13., false, LINK, Align2::RIGHT_CENTER);
    }
    if !msg.is_empty() {
        let mut job = egui::text::LayoutJob::simple(
            msg.into(),
            font(15., false),
            INK,
            ui.available_width().min(280.),
        );
        if let Some(run) = job.sections.first_mut() {
            run.format.line_height = Some(25.);
        }
        let g = ui.painter().layout_job(job);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
        ui.painter().galley(r.min - vec2(0., 6.), g, INK);
    }
    details && hit(ui, r, "detail", t(c, 49), true)
}
fn stage(ui: &mut Ui, c: CopyBook, item: &Stage, busy: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 113.), Sense::hover());
    card(ui, r, 12, BORDER);
    let ok = matches!(item.tone, Tone::Ok);
    text(
        ui,
        rect(r.left() + 16., r.top() + 9., r.width() - 143., 26.),
        &item.title,
        16.,
        true,
        INK,
    );
    label(
        ui,
        rect(r.right() - 116., r.top() + 9., 100., 26.),
        if ok { t(c, 6) } else { t(c, 37) },
        13.,
        false,
        if ok { GREEN } else { AMBER },
        Align2::RIGHT_CENTER,
    );
    text(
        ui,
        rect(r.left() + 16., r.top() + 36., r.width() - 32., 24.),
        &[item.status.as_str(), item.detail.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  ·  "),
        13.,
        false,
        MUTED,
    );
    rule(ui, rect(r.left() + 16., r.top() + 64., r.width() - 32., 0.));
    let action = rect(r.left() + 8., r.top() + 66., r.width() - 16., 44.);
    let s = t(c, if ok { 41 } else { 51 });
    center(ui, action, s, 14., true, LINK);
    hit(ui, action, ("stage", &item.title), s, !busy)
}
impl Editor {
    pub(in crate::window) fn phone_conversation(&mut self, ui: &mut Ui) {
        self.poll_opencode();
        let c = self.map_copy;
        let recovered = self.chat.take_input();
        // 未提交的居民问题仅保留在试玩输入框，不能混入下一次编辑工程的草稿。
        if !recovered.is_empty() && !crate::gameplay::resident_chat::requested(&recovered) {
            // 未受理时宿主退回的正文也是草稿，不能只恢复到本帧的输入框。
            if !self.view.read_only
                && let Some(id) = self
                    .view
                    .project_id
                    .as_deref()
                    .and_then(|p| Uuid::parse_str(p).ok())
            {
                self.phone.edited(id, ui.ctx());
            }
            if self.phone.input.is_empty() {
                self.phone.input = recovered
            } else if self.phone.input != recovered {
                self.phone.input = format!("{}\n{}", recovered, self.phone.input);
            }
        }
        let stages = if self.model_candidate.is_some() {
            self.model_stages(ui)
        } else {
            self.range_stages(ui)
        };
        if let Some(id) = self.view.project_id.as_ref()
            && let Some(last) = self
                .chat_messages
                .last()
                .filter(|m| m.speaker == Speaker::Assistant)
            && let Some(line) = last.text.lines().find(|s| !s.trim().is_empty())
        {
            self.phone
                .summaries
                .insert(id.clone(), line.chars().take(150).collect());
        }
        // 候选转换成公开摘要之后才记入本机。不得保存模型原始提案 JSON 作为可见答复。
        if self.view.read_only {
            self.phone.record_pending = false;
        }
        if self.phone.record_pending
            && let Some((project, request, session, ref hash)) = self.phone.latest
            && self
                .view
                .project_id
                .as_deref()
                .and_then(|v| Uuid::parse_str(v).ok())
                == Some(project)
            && let Some(client) = self.phone.storage.as_mut().filter(|s| s.idle())
            && let Some(item) = client.index.items.get(&project)
        {
            if let Some(old) = item.recent.iter().find(|r| r.request == request) {
                if old.hash != *hash || old.session != session {
                    client.error = Some("HISTORY_GAP".into());
                }
                self.phone.record_pending = false;
            } else if let [u, a] = self.chat_messages.as_slice()
                && u.speaker == Speaker::User
                && a.speaker == Speaker::Assistant
            {
                if client.submit(
                    Some(project),
                    Change::Record(crate::project_dialogue::Record {
                        request,
                        session,
                        hash: hash.clone(),
                        user: u.text.clone(),
                        answer: a.text.clone(),
                        delivery: None,
                        context: vec![],
                        decision: false,
                    }),
                ) {
                    self.phone.record_pending = false;
                }
            } else {
                self.phone.record_pending = false;
            }
        }
        let queued = self
            .active_pair_id()
            .and_then(|id| self.pair_item(id))
            .is_some_and(|i| i.pair.pending.is_some() || i.pair.has_questions());
        let running = self.opencode_pending.is_some();
        if running {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(120));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let r = ui.max_rect();
                let x = r.left();
                let y = r.top();
                let w = r.width();
                let wide = w >= 640.;
                // 竖屏的全页取代对话正文，不能让滚动间隙露出旧消息或让输入框继续接收点击。
                if w < 640. && matches!(self.phone.sheet, Sheet::Detail | Sheet::Deliverables | Sheet::History) {
                    self.phone_sheet(ui);
                    return;
                }
                fill(ui, rect(x, y, w, 68.), 0, WHITE);
                if back(ui, rect(x + 2., y + 10., 44., 48.), c)
                    && !self.busy
                    && !running
                    && self.phone.can_leave()
                    && self.opencode_unconfirmed.is_none()
                {
                    self.send(Action::Close);
                }
                text(
                    ui,
                    rect(x + 48., y + 4., w - 206., 29.),
                    &self.view.name,
                    18.,
                    true,
                    INK,
                );
                let pending = self
                    .active_pair_id()
                    .and_then(|id| self.pair_item(id))
                    .and_then(|item| item.pair.pending.as_ref());
                let saved = if let Some(p) = pending {
                    pc(
                        c,
                        self.phone
                            .pair
                            .last_status
                            .filter(|v| v.0 == p.request)
                            .map_or(8, |v| v.1),
                    )
                    .into()
                } else if self.view.read_only {
                    c.t("pProtected").into()
                } else {
                    self.play_versions()
                        .unwrap_or_else(|| format!("{} v{}", t(c, 6), self.view.head))
                };
                text(
                    ui,
                    rect(x + 48., y + 29., w - 206., 28.),
                    &saved,
                    12.,
                    false,
                    GREEN,
                );
                let d = rect(r.right() - 157., y + 9., 104., 48.);
                layers(ui, pos2(d.left() + 20., d.center().y - 2.), 10., LINK);
                text(
                    ui,
                    rect(d.left() + 39., d.top(), 65., 48.),
                    t(c, 19),
                    14.,
                    false,
                    LINK,
                );
                if hit(ui, d, "artifacts", t(c, 19), true) {
                    self.phone.playroom.reset_delivery_links();
                    self.phone.delivery_read_failed = false;
                    self.phone.delivery_filter = 0;
                    self.phone.sheet = Sheet::Deliverables
                }
                let more = rect(r.right() - 53., y + 9., 48., 48.);
                for dx in [-7., 0., 7.] {
                    ui.painter()
                        .circle_filled(more.center() + vec2(dx, 0.), 2., INK);
                }
                if hit(ui, more, "menu", c.t("mMore"), true) {
                    self.phone.sheet = Sheet::Menu
                }
                rule(ui, rect(x, y + 68., w, 0.));
                let mid = if wide { x + w * 0.5 } else { r.right() };
                let bh = if r.height() < 460. {
                    114.
                } else if !self.phone.input.is_empty() {
                    166.
                } else {
                    123.
                };
                let form = rect(
                    x + 12.,
                    (r.bottom() - bh - 9.).max(y + 69.),
                    mid - x - 24.,
                    bh,
                );
                let unknown = self.opencode_unconfirmed.is_some();
                let history = rect(x, y + 69., mid - x, (form.top() - y - 76.).max(1.));
                let target = self.phone.return_to_turn.take();
                let mut scroll = block(ui, history, "timeline");
                let mut review = false;
                egui::ScrollArea::vertical()
                    .id_salt(("messages", &self.view.project_id))
                    .stick_to_bottom(true)
                    .show(&mut scroll, |ui| {
                        egui::Frame::NONE
                            .inner_margin(egui::Margin::symmetric(16, 19))
                            .show(ui, |ui| {
                                ui.set_width((history.width() - 32.).max(1.));
                                ui.spacing_mut().item_spacing.y = 13.;
                                let item = self.active_pair_id().and_then(|id| self.pair_item(id));
                                let persisted = item.is_some_and(|item| !item.recent.is_empty() || item.pair.template.is_some());
                                let mut shown_latest = false;
                                if let Some(item) = item {
                                    if let Some(template) = &item.pair.template {
                                        // 保留原始首句，不把本地模板选择当作模型答复。
                                        if target == Some((item.project, template.intent.origin)) {
                                            ui.scroll_to_cursor(Some(egui::Align::Min));
                                        }
                                        bubble(ui, &item.first);
                                        paragraph(ui, &format!("{} · {} · {}", template::local_label(c.locale()),
                                            template.intent.mode.to_ascii_uppercase(), crate::gameplay::genre::label(template.spec.genre, c.locale())), 14., MUTED);
                                    }
                                    for row in &item.recent {
                                        shown_latest |= self
                                            .phone
                                            .latest
                                            .as_ref()
                                            .is_some_and(|v| v.1 == row.request);
                                        if target == Some((item.project, row.request)) {
                                            ui.scroll_to_cursor(Some(egui::Align::Min));
                                        }
                                        Self::dialogue_row(ui, c, row, item.pair.last_id);
                                    }
                                }
                                // 旧会话的已落库答复按原提交顺序显示一次，避免在新一轮后追加旧回复。
                                if !shown_latest {
                                    for ChatMessage { speaker, text: msg } in &self.chat_messages {
                                        match speaker {
                                            Speaker::User => {
                                                bubble(ui, playroom::chat_request(msg))
                                            }
                                            Speaker::Assistant => {
                                                if assistant(ui, c, msg, true) {
                                                    self.phone.sheet = Sheet::Detail;
                                                }
                                            }
                                        }
                                    }
                                }
                                if !persisted
                                    && self.chat_messages.is_empty()
                                    && self.phone.pending_text.is_none()
                                    && !running
                                    && !unknown
                                {
                                    assistant(ui, c, t(c, 46), false);
                                    if button_row(ui, "scene", t(c, 41), false, !self.busy) {
                                        self.go(Place::Scene, ui.ctx());
                                    }
                                }
                                if let Some(draft) = self.phone.pending_text.as_deref() {
                                    bubble(ui, playroom::chat_request(draft));
                                }
                                if running || unknown {
                                    egui::Frame::NONE
                                        .fill(WHITE)
                                        .corner_radius(12)
                                        .inner_margin(16)
                                        .stroke(Stroke::new(
                                            1.,
                                            if unknown {
                                                Color32::from_rgb(236, 202, 145)
                                            } else {
                                                BORDER
                                            },
                                        ))
                                        .show(ui, |ui| {
                                            ui.set_width((history.width() - 64.).max(50.));
                                            ui.horizontal(|ui| {
                                                if running {
                                                    ui.spinner();
                                                }
                                                ui.label(
                                                    egui::RichText::new(t(
                                                        c,
                                                        if unknown {
                                                            if running { 52 } else { 24 }
                                                        } else {
                                                            29
                                                        },
                                                    ))
                                                    .font(font(16., true))
                                                    .color(if unknown { AMBER } else { INK }),
                                                );
                                            });
                                            if unknown {
                                                paragraph(ui, t(c, 55), 14., INK);
                                                if button_row(ui, "query", t(c, 25), true, !running)
                                                {
                                                    self.check_original();
                                                }
                                                paragraph(ui, t(c, 26), 12., MUTED);
                                                if !running
                                                    && self
                                                        .opencode_unconfirmed
                                                        .as_ref()
                                                        .is_some_and(|p| !p.creating)
                                                {
                                                    paragraph(ui, rt(c, 13), 13., AMBER);
                                                    if button_row(
                                                        ui,
                                                        "close-original",
                                                        rt(c, 12),
                                                        false,
                                                        true,
                                                    ) {
                                                        self.query_original(true);
                                                    }
                                                }
                                            } else {
                                                paragraph(ui, t(c, 54), 13., MUTED);
                                            }
                                        });
                                }
                                if let Some(id) = self
                                    .view
                                    .project_id
                                    .as_deref()
                                    .and_then(|s| Uuid::parse_str(s).ok())
                                {
                                    self.pair_cards(ui, id);
                                    self.play_card(ui, id);
                                    self.queue_rows(ui, id);
                                }
                                if self
                                    .phone
                                    .storage
                                    .as_ref()
                                    .is_some_and(|s| s.error.is_some())
                                {
                                    paragraph(ui, flow(c, 23), 14., AMBER);
                                }
                                if !wide {
                                    for item in &stages {
                                        review |= stage(ui, c, item, self.busy);
                                    }
                                }
                                if let Some((code, msg)) = &self.opencode_notice {
                                    paragraph(ui, &format!("{msg} · {code}"), 13., AMBER);
                                }
                                if self.notice.contains(c.t("pError")) && !self.notice.is_empty() {
                                    paragraph(ui, &self.notice, 13., AMBER);
                                }
                            });
                    });
                if wide {
                    let mut side = block(
                        ui,
                        rect(
                            mid + 12.,
                            y + 82.,
                            r.right() - mid - 26.,
                            (r.height() - 90.).max(1.),
                        ),
                        "side",
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("desktop-summary")
                        .show(&mut side, |ui| {
                            ui.label(
                                egui::RichText::new(t(c, 19))
                                    .font(font(16., true))
                                    .color(INK),
                            );
                            for item in &stages {
                                review |= stage(ui, c, item, self.busy);
                            }
                            if stages.is_empty() {
                                paragraph(ui, t(c, 36), 14., MUTED);
                            }
                            if button_row(ui, "open", t(c, 41), false, !self.busy) {
                                self.go(Place::Scene, ui.ctx())
                            }
                        });
                }
                if review {
                    self.phone_review(ui);
                }
                let before = self.phone.input.clone();
                let id = self
                    .view
                    .project_id
                    .as_deref()
                    .and_then(|s| Uuid::parse_str(s).ok());
                let (privacy, send) = composer(
                    ui,
                    form,
                    c,
                    &mut self.phone.input,
                    false,
                    !self.busy
                        && !self.view.read_only
                        && self.phone.storage.as_ref().is_none_or(|s| {
                            s.idle()
                                && id
                                    .and_then(|key| s.index.items.get(&key))
                                    .is_some_and(|item| {
                                        !(running || unknown || queued) || item.queue.len() < 64
                                    })
                        })
                        && self.phone.edited.is_none()
                        && !self.phone.record_pending,
                    running || unknown || queued,
                    !self.view.read_only && self.phone.storage.as_ref().is_none_or(|s| s.loaded),
                );
                if before != self.phone.input
                    && !self.view.read_only
                    && let Some(id) = id
                {
                    self.phone.edited(id, ui.ctx());
                }
                if privacy {
                    self.phone.sheet = Sheet::Privacy;
                }
                if send
                    && (running || unknown || queued)
                    && let Some(id) = id
                {
                    self.phone
                        .queue(id, Change::Enqueue(self.phone.input.clone()));
                } else if send
                    && let Some(id) = id
                    && crate::project_dialogue::production::requested(self.phone.input.trim())
                {
                    self.prepare_playable(id, self.phone.input.trim().to_owned());
                } else if send && let Some(id) = id {
                    self.prepare_pair(id, false, true);
                } else if send {
                    self.phone.pending_text = Some(self.phone.input.trim().to_owned());
                    self.phone.sheet = Sheet::Confirm;
                }
                self.phone_sheet(ui);
            });
    }
    fn phone_review(&mut self, ui: &Ui) {
        if let Some(m) = self.model_candidate.as_mut() {
            if m.saved(&self.view) {
                self.go(Place::Scene, ui.ctx());
            } else {
                m.open();
            }
        } else if let Some(p) = self.range_candidate.clone() {
            if p.present(&self.view) {
                self.go(Place::Scene, ui.ctx());
            } else if p.current(&self.view) {
                #[cfg(gg_android_fps)]
                self.open_shot_flow(ui);
                #[cfg(not(gg_android_fps))]
                {
                    self.reviewing_range = true;
                    self.send(Action::InspectRange(p));
                }
            }
        }
    }
    pub(super) fn phone_sheet(&mut self, ui: &mut Ui) {
        let sheet = self.phone.sheet;
        if sheet == Sheet::None {
            return;
        }
        if matches!(sheet, Sheet::Detail | Sheet::Deliverables | Sheet::History) {
            self.full_sheet(ui, sheet);
            return;
        }
        let c = self.map_copy;
        let has_project = self.view.project_id.is_some();
        let ctx = ui.ctx().clone();
        let space = ctx.content_rect();
        // 不同底板不能共享 Area 的上一帧尺寸，否则短面板会裁掉授权按钮。
        let id =
            egui::Id::unique("phone-dialogue-sheet").with((sheet as u8, space.width() >= 640.));
        let consent = matches!(sheet, Sheet::Privacy | Sheet::Confirm);
        let wide = space.width() >= 640.;
        // 横屏统一使用右侧工作区，主对话和输入仍留在左栏。
        let anchor = if wide {
            Align2::RIGHT_BOTTOM
        } else {
            Align2::CENTER_BOTTOM
        };
        let panel_width = if wide {
            (space.width() * 0.5).min(476.)
        } else {
            space.width().min(476.)
        };
        let area = egui::Modal::default_area(id)
            .default_size(vec2(panel_width, space.height()))
            .anchor(anchor, vec2(0., 0.));
        let frame = egui::Frame::NONE
            .fill(WHITE)
            .inner_margin(20)
            .corner_radius(egui::CornerRadius {
                nw: 22,
                ne: 22,
                sw: 0,
                se: 0,
            });
        let response = egui::Modal::new(id)
            .area(area)
            .frame(if sheet == Sheet::Answer {
                frame
                    .stroke(Stroke::new(1., Color32::from_rgb(205, 219, 239)))
                    .inner_margin(egui::Margin {
                        left: 19,
                        right: 19,
                        top: 19,
                        bottom: 0,
                    })
            } else {
                frame
            })
            .backdrop_color(if wide {
                Color32::TRANSPARENT
            } else {
                Color32::from_rgba_unmultiplied(28, 65, 122, 76)
            })
            .show(&ctx, |u| {
                u.set_width((panel_width - 40.).max(190.));
                u.set_max_height((space.height() - 40.).max(100.));
                u.spacing_mut().item_spacing.y = 0.;
                let (head, _) = u.allocate_exact_size(
                    vec2(
                        u.available_width(),
                        if consent {
                            54.
                        } else if sheet == Sheet::Answer {
                            51.
                        } else {
                            62.
                        },
                    ),
                    Sense::hover(),
                );
                fill(
                    u,
                    rect(head.center().x - 20., head.top() - 9., 40., 4.),
                    2,
                    BORDER,
                );
                let title = match sheet {
                    Sheet::Confirm => sheet_text(c, 0),
                    Sheet::Privacy => t(c, 17),
                    Sheet::Question => t(c, 42),
                    Sheet::Answer => t(c, 42),
                    Sheet::Plan => pc(c, 19),
                    Sheet::Conflict => pc(c, 77),
                    Sheet::Deliverables => t(c, 19),
                    Sheet::Detail => t(c, 49),
                    Sheet::History => flow(c, 31),
                    Sheet::Templates => t(c, 14),
                    _ => t(c, if has_project { 22 } else { 13 }),
                };
                if consent {
                    consent_lock(u, pos2(head.left() + 9., head.top() + 25.));
                }
                let offset = if consent { 30. } else { 0. };
                text(
                    u,
                    rect(
                        head.left() + offset,
                        head.top() + 5.,
                        head.width() - offset - 90.,
                        44.,
                    ),
                    title,
                    if consent {
                        19.
                    } else if matches!(sheet, Sheet::Question | Sheet::Answer) {
                        13.
                    } else {
                        16.
                    },
                    true,
                    if matches!(sheet, Sheet::Question | Sheet::Answer) {
                        LINK
                    } else {
                        INK
                    },
                );
                let dismiss = rect(
                    head.right() - if sheet == Sheet::Answer { 106. } else { 84. },
                    head.top() + 5.,
                    80.,
                    44.,
                );
                if sheet == Sheet::Answer {
                    path(
                        u,
                        pos2(head.right() - 12., head.top() + 25.),
                        &[[-6., -3.], [0., 3.], [6., -3.]],
                        1.6,
                        MUTED,
                    );
                }
                label(u, dismiss, t(c, 38), 14., false, LINK, Align2::RIGHT_CENTER);
                if hit(u, dismiss, "less", t(c, 38), true) {
                    u.close();
                }
                // 只有实际提供试玩入口的候选才有固定页脚。普通建项选项随正文滚动。
                let pinned_plan = sheet == Sheet::Plan && self.phone.pair.review.is_none()
                    && self.range_candidate.as_ref().is_some_and(|p|p.current(&self.view));
                let pinned_answer = sheet == Sheet::Answer && space.height() < 520.;
                let footer = if pinned_plan || pinned_answer || matches!(sheet,Sheet::Conflict|Sheet::Confirm) {62.} else {0.};
                // 追问底板没有下内边距。按实际占位留出回答输入行，不让固定按钮横跨文字。
                let margins = if sheet == Sheet::Answer { 21. } else { 40. };
                let body_height = (space.height() - head.height() - margins - footer - 2.).max(48.);
                egui::ScrollArea::vertical()
                    .id_salt((
                        "sheet-body",
                        sheet as u8,
                        self.view.project_id.as_deref(),
                        if sheet == Sheet::History {
                            self.phone
                                .storage
                                .as_ref()
                                .and_then(|s| s.page.as_ref())
                                .map(|p| p.key)
                        } else {
                            None
                        },
                    ))
                    .max_height(body_height)
                    .stick_to_bottom(pinned_answer && self.phone.pair.answers.iter().any(|a|!a.is_empty()))
                    .show(u, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = if consent { 0. } else if pinned_answer { 3. } else { 10. };
                        self.sheet_content(ui, sheet, has_project);
                        if sheet == Sheet::Plan && !pinned_plan {
                            self.plan_actions(ui);
                        }
                    });
                if pinned_answer {
                    self.answer_actions(u);
                }
                if pinned_plan {
                    self.plan_actions(u);
                }
                if sheet == Sheet::Conflict {
                    self.conflict_actions(u);
                }
                if sheet == Sheet::Confirm {
                    self.consent_actions(u);
                }
            });
        if response.should_close() {
            let deferred = self.phone.pending_text.as_deref().is_some_and(|v| {
                !crate::gameplay::resident_chat::requested(v)
                    && crate::project_dialogue::production::requested(v)
            });
            self.phone.dismiss_sheet();
            if deferred && let Some(id) = self.active_pair_id() {
                self.phone.edited(id, &ctx);
            }
        }
    }
    fn full_sheet(&mut self, ui: &mut Ui, sheet: Sheet) {
        let c = self.map_copy;
        let ctx = ui.ctx().clone();
        let space = ctx.content_rect();
        let wide = space.width() >= 640.;
        let panel = if wide {
            rect(
                space.right() - space.width() * 0.5,
                space.top(),
                space.width() * 0.5,
                space.height(),
            )
        } else {
            space
        };
        let title = match sheet {
            Sheet::Detail => pc(c, 52),
            Sheet::Deliverables => t(c, 19),
            _ => flow(c, 31),
        };
        egui::Area::new(egui::Id::unique("phone-full-sheet").with(sheet as u8))
            .order(egui::Order::Foreground)
            .fixed_pos(panel.min)
            .show(&ctx, |ui| {
                ui.set_min_size(panel.size());
                ui.set_max_size(panel.size());
                ui.vertical(|ui| {
                    // 先铺整块不透明底色（横屏仅右半栏），再画标题栏和滚动正文，避免下层对话与按钮透出叠字。
                    let delivery = sheet == Sheet::Deliverables;
                    let height = if delivery { 130. } else { 64. };
                    let margin = if delivery { 12. } else { 16. };
                    if delivery {
                        self.delivery_header(ui, panel);
                    } else {
                        // 不透明侧栏在横屏也要覆盖背后的工作区，包括卡片间留白。
                    ui.painter().with_clip_rect(panel).rect_filled(panel.expand(1.), 0, BG);
                        fill(
                            ui,
                            rect(panel.left(), panel.top(), panel.width(), 64.),
                            0,
                            WHITE,
                        );
                        if back(ui, rect(panel.left() + 2., panel.top() + 10., 44., 48.), c) {
                            self.phone.dismiss_sheet();
                        }
                        text(
                            ui,
                            rect(
                                panel.left() + 48.,
                                panel.top() + 10.,
                                panel.width() - 64.,
                                40.,
                            ),
                            title,
                            18.,
                            true,
                            INK,
                        );
                        rule(ui, rect(panel.left(), panel.top() + 64., panel.width(), 0.));
                    }
                    let body = rect(
                        panel.left(),
                        panel.top() + height,
                        panel.width(),
                        panel.height() - height,
                    );
                    let mut scroll = block(ui, body.shrink2(vec2(margin, 0.)), "full-sheet-body");
                    egui::ScrollArea::vertical()
                        .id_salt(("full-sheet-body", sheet as u8, self.phone.delivery_filter, self.active_pair_id()))
                        .show(&mut scroll, |ui| {
                            // 保留与下层对话相同的左右留白，避免正文紧贴屏幕边缘。
                            ui.set_width((body.width() - margin * 2.).max(1.));
                            ui.set_min_height(body.height() - 16.);
                            ui.add_space(16.);
                            self.sheet_content(ui, sheet, self.view.project_id.is_some());
                        });
                });
            });
    }
    pub(super) fn dialogue_row(
        ui: &mut Ui,
        c: CopyBook,
        row: &crate::project_dialogue::Record,
        current: Option<Uuid>,
    ) {
        ui.push_id(row.request, |u| {
            u.set_width(u.available_width());
            bubble(u, playroom::chat_request(&row.user));
            if let Some(body) = row.delivery.as_ref() {
                // 完整选项和阶段仍保留在原文和详情，避免对话中重复整张底板。
                assistant(u, c, body["text"].as_str().unwrap_or(&row.answer), false);
                if body["kind"] == "clarification" && current != Some(row.request) {
                    for q in body["questions"].as_array().into_iter().flatten() {
                        paragraph(u, q["prompt"].as_str().unwrap_or_default(), 14., MUTED);
                    }
                }
            } else {
                assistant(u, c, &row.answer, false);
            }
        });
    }
    fn history_link(&mut self, ui: &mut Ui) {
        use crate::project_dialogue::history::Query;
        let Some(id) = self.active_pair_id() else {
            return;
        };
        let Some(client) = self.phone.storage.as_mut() else {
            return;
        };
        let Some(item) = client.index.items.get(&id).filter(|i| !i.recent.is_empty()) else {
            return;
        };
        let key = Query::latest(item);
        if button_row(
            ui,
            "open-transcript",
            flow(self.map_copy, 31),
            false,
            client.idle(),
        ) && client.read_page(key)
        {
            self.phone.sheet = Sheet::History;
        }
    }
    fn phone_history(&mut self, ui: &mut Ui) {
        let c = self.map_copy;
        let Some(id) = self.active_pair_id() else {
            return;
        };
        let Some(client) = self.phone.storage.as_mut() else {
            return;
        };
        if client.is_reading() {
            ui.spinner();
            return;
        }
        let page = client.page.as_ref().filter(|p| {
            p.key.project == id
                && client
                    .index
                    .items
                    .get(&id)
                    .is_some_and(|item| p.key.matches(item))
        });
        let target = self.phone.history_target.take();
        if client.page_error || page.is_none() {
            paragraph(ui, flow(c, 22), 14., AMBER);
            // 保持缺段定位，重试只回读本机原文，不能重新执行制作。
            self.phone.history_target = target;
            let retry = target.map(|t|t.0).or_else(|| client.index.items.get(&id).map(crate::project_dialogue::history::Query::latest));
            if let Some(key) = retry && button_row(ui, "retry-page", t(c,39), false, client.idle()) {
                client.read_page(key);
                return;
            }
        }
        // 翻页出错仍展示已核实的同项目内容，绝不拼接别的会话。
        let Some(page) = page else {
            if let Some(item) = client.index.items.get(&id).filter(|v|v.project == id) {
                for row in &item.recent {
                    bubble(ui, &row.user);
                    assistant(ui, c, &row.answer, false);
                }
            }
            return;
        };
        let jump = target.filter(|(key,_)| *key == page.key && !client.page_error);
        if let Some((_, req)) = jump && !page.records.iter().any(|r| r.request == req) {
            paragraph(ui,flow(c,22),14.,AMBER);
        }
        let mut query = None;
        paragraph(ui, flow(c, 12), 13., MUTED);
        if let Some(key) = page.adjacent(true)
            && button_row(ui, "older", flow(c, 32), false, client.idle())
        {
            query = Some(key);
        }
        // 只回显当时保存的正文，不恢复按钮、外发授权或旧的可写候选。
        for row in &page.records {
            if jump.is_some_and(|(_,req)|req==row.request) {
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            bubble(ui, &row.user);
            assistant(ui, c, &row.answer, false);
            ui.separator();
        }
        if let Some(key) = page.adjacent(false)
            && button_row(ui, "newer", flow(c, 33), false, client.idle())
        {
            query = Some(key);
        }
        if let Some(key) = query {
            client.read_page(key);
        }
    }
    fn sheet_content(&mut self, ui: &mut Ui, sheet: Sheet, has_project: bool) {
        let c = self.map_copy;
        let ctx = ui.ctx().clone();
        match sheet {
            Sheet::Templates => {
                self.template_sheet(ui);
                if self.phone.local_project.is_none() && self.phone.template_genre.is_none()
                    && button_row(ui, "blank", t(c, 15), false, !self.busy) {
                    self.phone.composing = false;
                    self.show_project_create = true;
                    ui.close();
                }
            }
            Sheet::Menu => {
                if has_project {
                    for (k, p) in [
                        (t(c, 41), Place::Scene),
                        (crate::shell::text(c, "shell.nav.workflow"), Place::Workflow),
                        (crate::shell::text(c, "shell.nav.imports"), Place::Imports),
                        (
                            crate::shell::text(c, "shell.nav.templates"),
                            Place::Templates,
                        ),
                        (crate::shell::text(c, "shell.nav.publish"), Place::Publish),
                    ] {
                        if !k.is_empty() && button_row(ui, k, k, false, !self.busy) {
                            self.go(p, &ctx);
                            ui.close();
                        }
                    }
                    let rpg = crate::adventure_copy::tr(c.locale(), "title");
                    if button_row(
                        ui,
                        "rpg",
                        rpg,
                        false,
                        !self.busy
                            && self.opencode_pending.is_none()
                            && self.opencode_unconfirmed.is_none(),
                    ) {
                        self.open_adventure(None);
                        ui.close();
                    }
                    self.history_link(ui);
                    if button_row(ui, "history", c.t("hTitle"), false, !self.busy) {
                        self.open_versions();
                        ui.close();
                    }
                } else if self.phone.composing
                    && button_row(ui, "blank", t(c, 15), false, !self.busy)
                {
                    self.phone.composing = false;
                    self.show_project_create = true;
                    ui.close();
                }
                if button_row(ui, "settings", c.t("pPreferences"), false, !self.busy) {
                    self.components = Some(Default::default());
                    ui.close();
                }
                for (i, name) in crate::map_copy::LANGUAGES.iter().enumerate() {
                    if button_row(ui, name, name, i == c.locale(), !self.busy) {
                        if let Err(e) = self.map_copy.select(i, &self.projects_root) {
                            self.notice = e;
                        }
                        ui.close();
                    }
                }
            }
            Sheet::Question => {
                text_row(ui, t(c, 59), 18., true);
                paragraph(ui, sheet_text(c, 18), 13., MUTED);
                for m in AuthoringMode::ALL {
                    let s = m.key().to_ascii_uppercase();
                    let on = self.phone.mode == m;
                    let available = self.phone_can_create(m);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
                    ui.painter().rect(
                        r,
                        9,
                        if on {
                            PALE
                        } else {
                            Color32::from_rgb(248, 250, 254)
                        },
                        Stroke::new(1., if on { BLUE } else { BORDER }),
                        egui::StrokeKind::Middle,
                    );
                    let p = pos2(r.left() + 23., r.center().y);
                    ui.painter().circle(
                        p,
                        8.,
                        WHITE,
                        Stroke::new(
                            1.5,
                            if on {
                                BLUE
                            } else {
                                Color32::from_rgb(132, 153, 182)
                            },
                        ),
                    );
                    if on {
                        ui.painter().circle_filled(p, 4.5, BLUE);
                    }
                    text(
                        ui,
                        rect(r.left() + 44., r.top(), r.width() - 54., 46.),
                        &s,
                        14.,
                        false,
                        if available { INK } else { MUTED },
                    );
                    if hit(ui, r, ("mode", &s), &s, available) {
                        self.phone.mode = m;
                    }
                }
                if button_row(
                    ui,
                    "choose",
                    t(c, 60),
                    true,
                    self.phone_can_create(self.phone.mode),
                ) {
                    self.create_from_message();
                    ui.close();
                }
            }
            Sheet::Privacy | Sheet::Confirm => self.consent_body(ui, sheet == Sheet::Confirm),
            Sheet::Deliverables => self.delivery_list(ui),
            Sheet::Detail => {
                let mut picked = None;
                let mut plans = 0;
                if let Some(item) = self.active_pair_id().and_then(|id| self.pair_item(id)) {
                    for row in item.recent.iter().rev() {
                        if let Some(plan) = row.delivery.as_ref().filter(|d| d["kind"] == "plan") {
                            plans += 1;
                            ui.push_id(row.request, |u| {
                                u.set_width(u.available_width());
                                paragraph(u, plan["text"].as_str().unwrap_or_default(), 14., INK);
                                if button_row(u, "inspect-delivery", pc(c, 18), false, true) {
                                    picked = Some(row.request);
                                }
                            });
                        }
                    }
                }
                if let Some(request) = picked {
                    self.phone.pair.review = Some(request);
                    self.phone.sheet = Sheet::Plan;
                    return;
                }
                if let Some(id) = self.phone.local_project {
                    if let Some(item) = self
                        .phone
                        .storage
                        .as_ref()
                        .and_then(|s| s.index.items.get(&id))
                    {
                        text_row(ui, &item.name, 16., true);
                        if plans == 0 {
                            paragraph(ui, t(c, 36), 14., MUTED);
                        }
                    }
                    self.history_link(ui);
                    return;
                }
                text_row(ui, &self.view.name, 16., true);
                paragraph(
                    ui,
                    &format!("{}  ·  v{}", self.project_dimension(), self.view.head),
                    13.,
                    MUTED,
                );
                if sheet == Sheet::Detail {
                    text_row(ui, flow(c, 10), 15., true);
                    if let Some(last) = self
                        .active_pair_id()
                        .and_then(|id| self.pair_item(id))
                        .and_then(|i| i.recent.last())
                    {
                        if last.context.is_empty() {
                            paragraph(ui, flow(c, 11), 13., MUTED);
                        } else {
                            paragraph(ui, pc(c, 4), 13., MUTED);
                            for source in &last.context {
                                paragraph(ui, source, 14., INK);
                                ui.separator();
                            }
                        }
                    }
                    self.history_link(ui);
                    if let Some(changes) = &self.phone.changes {
                        text_row(
                            ui,
                            &format!("{} · {}", flow(c, 13), changes.total),
                            14.,
                            true,
                        );
                        for item in &changes.entries {
                            use context::ChangeKind::*;
                            let key = match item.kind {
                                Added => 14,
                                Removed => 15,
                                Renamed => 16,
                                Reparented => 17,
                                Moved => 18,
                                Rotated => 19,
                                Scaled => 20,
                                ComponentsChanged => 21,
                            };
                            let name = item
                                .after_name
                                .as_ref()
                                .or(item.before_name.as_ref())
                                .unwrap_or(&item.id);
                            text_row(ui, &format!("{} · {}", flow(c, key), name), 13., false);
                        }
                        if changes.truncated {
                            paragraph(ui, "…", 13., MUTED);
                        }
                    }
                }
                if let Some(last) = self
                    .chat_messages
                    .last()
                    .filter(|a| a.speaker == Speaker::Assistant)
                {
                    paragraph(ui, &last.text, 14., INK);
                }
                if self.range_candidate.is_some() || self.model_candidate.is_some() {
                    let present = self
                        .range_candidate
                        .as_ref()
                        .is_some_and(|s| s.present(&self.view));
                    if button_row(
                        ui,
                        "see",
                        t(c, if present { 41 } else { 51 }),
                        true,
                        !self.busy,
                    ) {
                        self.phone_review(ui);
                        ui.close();
                    }
                } else if plans == 0 {
                    paragraph(ui, t(c, 36), 14., MUTED);
                }
                if button_row(ui, "history", c.t("hTitle"), false, !self.busy) {
                    self.open_versions();
                    ui.close();
                }
            }
            Sheet::History => self.phone_history(ui),
            Sheet::Conflict => self.conflict_body(ui),
            Sheet::Answer => self.answer_or_plan(ui, true),
            Sheet::Plan => self.answer_or_plan(ui, false),
            Sheet::None => {}
        }
    }
}
#[path = "phone_consent.rs"]
mod consent;
use consent::consent_lock;
pub(super) fn button_row(ui: &mut Ui, id: &str, s: &str, primary: bool, enabled: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
    button(ui, r, id, s, primary, enabled)
}
pub(super) fn text_row(ui: &mut Ui, s: &str, sz: f32, strong: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    text(ui, r, s, sz, strong, INK);
}
