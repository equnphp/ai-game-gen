//! 每次授权只绑定一个已提交的版本。任何重开、关闭和刷新都不能产生第二次调用。
use super::timeline::{bubble, button_row, paragraph, text_row};
use super::*;
use crate::project_dialogue::{
    Item,
    pair::{self, Plan},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub(super) struct Conflict {
    pub object: String,
    pub base: String,
    pub manual: String,
    pub proposal: String,
}

#[derive(Default)]
pub(super) struct UiState {
    pub grant: Option<Plan>,
    pub target: Option<(Uuid, bool)>,
    pub error: Option<usize>,
    pub due: Option<Instant>,
    pub last_status: Option<(Uuid, usize)>,
    pub answers: Vec<String>,
    pub answer_id: Option<Uuid>,
    pub dirty: bool,
    pub question: usize,
    pub details: bool,
    pub review: Option<Uuid>,
    pub progress: Option<pair::Progress>,
    pub stop: Option<(Uuid, bool)>,
    pub conflict: Option<Conflict>,
}
fn why(code: &str) -> usize {
    match code {
        "DIALOGUE_EXPIRED" => 27,
        "DIALOGUE_PRIVATE" => 28,
        "DIALOGUE_SIZE" => 29,
        "SCOPE_CHANGED" => 30,
        "DIALOGUE_RECEIPT" => 44,
        _ => 43,
    }
}
impl Editor {
    fn pair_basis(&self, id: Uuid) -> Value {
        if self.phone.local_project == Some(id) {
            json!({"type":"shell","projectId":id})
        } else {
            json!({"type":"bound","projectId":self.view.project_id,"branchId":self.view.branch_id,"revision":self.view.head,"snapshot":self.view.range_context})
        }
    }
    pub(super) fn pair_item(&self, id: Uuid) -> Option<&Item> {
        self.phone.storage.as_ref()?.index.items.get(&id)
    }
    pub(super) fn active_pair_id(&self) -> Option<Uuid> {
        self.phone.local_project.or_else(|| {
            self.view
                .project_id
                .as_deref()
                .and_then(|s| Uuid::parse_str(s).ok())
        })
    }
    // 同一入口按已保存的规则代次选择任务。旧双点与训练档没有隐式迁移。
    pub(super) fn can_tune(&self) -> bool {
        self.view.head != "0"
            && self
                .view
                .documents
                .iter()
                .filter(|d| d["kind"] == "scene3d.fps_rules")
                .count()
                == 1
            && self.view.documents.iter().any(|d| {
                d["kind"] == "scene3d.fps_rules"
                    && matches!(d["schemaVersion"].as_u64(), Some(2 | 4 | 5))
            })
    }
    pub(super) fn playable_scope(&self, text: &str) -> bool {
        if crate::gameplay::resident_chat::requested(text) {
            return self.view.range_context.is_some()
                && self.view.branch_id.is_some()
                && self.resident_scope(text);
        }
        if crate::gameplay::blueprint::requested(text) {
            return self.view.range_context.is_some() && self.view.branch_id.is_some();
        }
        if crate::project_dialogue::production::tuning(text) {
            self.can_tune()
        } else {
            self.view.head == "0"
        }
    }
    pub(super) fn prepare_playable(&mut self, id: Uuid, text: String) {
        if self.active_pair_id() != Some(id) || self.view.read_only || !self.playable_scope(&text) {
            return;
        }
        self.phone.pair.target = None;
        self.phone.pair.grant = None;
        // 将本地采用版绑定到用户实际确认过的请求，旧消息回查不能覆盖新版本。
        let text = self.bind_play_request(id, text);
        self.phone.pair.error =
            crate::project_dialogue::production::preflight(&self.projects_root, id, &text)
                .err()
                .map(|e| why(&e));
        self.phone.pending_text = Some(text);
        self.phone.expanded = true;
        self.phone.sheet = Sheet::Confirm;
    }
    pub(super) fn prepare_pair(&mut self, id: Uuid, first: bool, include: bool) {
        self.prepare_pair_scope(id, first, include, false)
    }
    pub(super) fn prepare_pair_scope(
        &mut self,
        id: Uuid,
        first: bool,
        include: bool,
        earlier: bool,
    ) {
        if self.active_pair_id() != Some(id) {
            return;
        }
        let result: Result<Plan, String> = (|| {
            let item = self.pair_item(id).ok_or("SCOPE_CHANGED")?;
            let offer = pair::offer(&self.projects_root)?;
            Plan::prepare(item, self.pair_basis(id), offer, first, include, earlier)
        })();
        self.phone.pair.target = Some((id, first));
        self.phone.pair.error = result.as_ref().err().map(|s| why(s));
        self.phone.pair.grant = result.ok();
        self.phone.sheet = Sheet::Confirm;
        self.phone.expanded = false;
    }
    pub(super) fn authorize_pair(&mut self) -> bool {
        let Some((id, first)) = self.phone.pair.target else {
            return false;
        };
        let Some(p) = self.phone.pair.grant.clone() else {
            self.prepare_pair(id, first, true);
            return false;
        };
        if self.active_pair_id() != Some(id)
            || self.phone.edited.is_some()
            || self.phone.pair.dirty
            || self.busy
            || (!p.first && self.phone.local_project.is_none() && self.view.read_only)
        {
            return false;
        }
        let Some(item) = self.pair_item(id) else {
            return false;
        };
        if let Err(err) = p.check(item, &self.pair_basis(id), &self.projects_root) {
            self.phone.pair.error = Some(why(&err));
            self.phone.pair.grant = None;
            return false;
        }
        self.phone
            .storage
            .as_mut()
            .is_some_and(|s| s.submit(Some(id), Change::Grant(p)))
    }
    pub(in crate::window) fn check_pair(&mut self, ctx: &egui::Context) {
        let Some(id) = self.active_pair_id() else {
            return;
        };
        let Some(store) = self.phone.storage.as_mut().filter(|s| s.idle()) else {
            return;
        };
        let Some(item) = store.index.items.get(&id) else {
            return;
        };
        let state = &mut self.phone.pair;
        if state.answer_id != item.pair.last_id {
            state.answer_id = item.pair.last_id;
            state.answers = item.pair.answers.clone();
            state.dirty = false;
            state.question = 0;
            state.details = false;
        }
        if state.dirty {
            if state.answers != item.pair.answers {
                if let Some(request) = state.answer_id {
                    store.submit(Some(id), Change::Answers(request, state.answers.clone()));
                }
                return;
            }
            state.dirty = false;
        }
        let Some(p) = item.pair.pending.as_ref() else {
            return;
        };
        if state
            .progress
            .as_ref()
            .is_some_and(|g| g.start_request_id != p.request)
        {
            state.progress = None;
            state.due = None;
        }
        let expired = crate::job_store::now() > p.plan["expiresAtUnixMs"].as_i64().unwrap_or(0);
        if let Some(due) = state.due
            && due > Instant::now()
        {
            if !expired {
                ctx.request_repaint_after(Duration::from_millis(165));
            }
            return;
        }
        // 唯一的自动行为是读本机同一启动号回执。超时只允许显式核对。
        state.due =
            Some(Instant::now() + Duration::from_millis(if expired { 86400000 } else { 160 }));
        if !expired {
            ctx.request_repaint_after(Duration::from_millis(165));
        }
        let status = match p.read(&self.projects_root) {
            Ok(r) if matches!(r.status.as_str(), "succeeded" | "failed" | "cancelled") => {
                state.progress = None;
                state.stop = None;
                store.submit(Some(id), Change::Finish(r));
                state.due = None;
                return;
            }
            Ok(r) if r.status == "accepted" && !expired => {
                if let Ok(g) = p.progress(&self.projects_root, &r)
                    && state.progress.as_ref().is_none_or(|old| g.seq > old.seq)
                {
                    state.progress = Some(g);
                }
                if p.stopping(&self.projects_root) {
                    state.stop = Some((p.request, true));
                }
                23
            }
            Ok(_) => 24,
            Err(e) if e == "DIALOGUE_RECEIPT" => 44,
            Err(_) if expired => 24,
            Err(_) => 8,
        };
        if matches!(status, 24 | 44) {
            state.due = Some(Instant::now() + Duration::from_secs(86400));
        }
        state.last_status = Some((p.request, status));
    }
    pub(super) fn pair_cards(&mut self, ui: &mut Ui, id: Uuid) {
        let c = self.map_copy;
        let Some(item) = self.pair_item(id) else {
            return;
        };
        let first = item.shell && item.recent.is_empty();
        let invalid = item.pair.invalid;
        let cancelled = item.pair.cancelled;
        let closed_unknown = item.pair.closed_unknown;
        let failed = item.pair.failed.clone();
        let last = item.pair.last.clone();
        let idle =
            self.phone.storage.as_ref().is_some_and(Client::idle) && self.phone.edited.is_none();
        if let Some(p) = item.pair.pending.clone() {
            let g = self
                .phone
                .pair
                .progress
                .as_ref()
                .filter(|g| g.start_request_id == p.request)
                .cloned();
            let stopping = self
                .phone
                .pair
                .stop
                .filter(|stop| stop.0 == p.request)
                .map(|s| s.1);
            if !p.first {
                bubble(ui, p.input());
            }
            let k = self
                .phone
                .pair
                .last_status
                .filter(|v| v.0 == p.request)
                .map_or(8, |p| p.1);
            ui.add_space(12.);
            egui::Frame::NONE
                .fill(WHITE)
                .inner_margin(15)
                .stroke(Stroke::new(1., BORDER))
                .corner_radius(13)
                .show(ui, |u| {
                    u.set_width((ui_width(u) - 30.).max(96.));
                    u.horizontal(|u| {
                        if k != 24 && k != 44 {
                            u.spinner();
                        }
                        let title = if matches!(k, 24 | 44) {
                            pc(c, k)
                        } else if stopping == Some(true) {
                            rt(c, 2)
                        } else if g.is_some() {
                            rt(c, 0)
                        } else {
                            pc(c, k)
                        };
                        paragraph(u, title, 15., if k == 23 { BLUE } else { AMBER });
                    });
                    if matches!(k, 24 | 44) {
                        paragraph(u, t(c, 55), 14., INK);
                        paragraph(u, sheet_text(c, 5), 13., MUTED);
                    } else {
                        if let Some(progress) = g.as_ref().filter(|g| !g.text.is_empty()) {
                            paragraph(u, &progress.text, 15., INK);
                            paragraph(u, rt(c, 4), 12., MUTED);
                        } else {
                            paragraph(u, pc(c, 60), 13., MUTED);
                        }
                        if stopping == Some(false) {
                            paragraph(u, rt(c, 9), 13., AMBER);
                        }
                        if stopping != Some(true)
                            && button_row(u, "stop-generation", rt(c, 1), false, true)
                        {
                            self.phone.pair.stop =
                                Some((p.request, p.stop(&self.projects_root).is_ok()));
                            self.phone.pair.due = None;
                        }
                    }
                    if matches!(k, 24 | 44) && button_row(u, "check-offer", pc(c, 25), true, idle) {
                        self.phone.pair.due = None;
                        u.ctx().request_repaint();
                    }
                    if matches!(k, 24 | 44) {
                        paragraph(u, t(c, 26), 12., MUTED);
                    }
                    // 过期、缺失、损坏或仍在执行的回执均不能当作已停止。
                    if k == 24
                        && let Ok(r) = p.read(&self.projects_root)
                        && r.status == "unknown"
                    {
                        paragraph(u, rt(c, 13), 13., AMBER);
                        if button_row(u, "close-unknown-pair", rt(c, 12), false, idle)
                            && let Some(store) = self.phone.storage.as_mut()
                        {
                            store.submit(Some(id), Change::CloseUnknown(r));
                        }
                    }
                });
            return;
        }
        if let Some(msg) = failed {
            paragraph(
                ui,
                if closed_unknown {
                    rt(c, 13)
                } else if cancelled {
                    rt(c, 3)
                } else {
                    pc(c, if invalid { 64 } else { 26 })
                },
                14.,
                AMBER,
            );
            // 原首条消息已在模板卡片上方，保留未知结果提醒即可。
            if !first && self.phone.input != msg
                && (item.pair.template.is_none() || item.first != msg)
            {
                paragraph(ui, &msg, 14., MUTED);
            }
        }
        if first {
            if item.pair.intent.is_some() {
                paragraph(ui, pc(c, 63), 14., AMBER);
                return;
            }
            ui.add_space(12.);
            paragraph(ui, flow(c, 24), 14., AMBER);
            if button_row(ui, "send-first", pc(c, 59), true, idle) {
                self.prepare_pair(id, true, true);
            }
            if timeline::button_row(ui, "start-template", t(c, 14), false, idle && !self.busy) {
                self.phone.template_genre = None;
                self.phone.sheet = Sheet::Templates;
            }
            return;
        }
        if !item.shell
            && !self.view.read_only
            && self.view.range_context.is_some()
            && self.opencode_pending.is_none()
            && self.opencode_unconfirmed.is_none()
            && self.phone.input.is_empty()
            && !self.can_tune()
            && !(self.view.head == "0"
                && self.view.documents.iter().any(|d| d["kind"] == "scene3d")
                && crate::project_dialogue::production::prompt(item).is_some())
            && let Some(text) = crate::project_dialogue::production::game_prompt(item)
            && button_row(ui, "create-play", rt(c, 5), true, idle && !self.busy)
        {
            self.prepare_playable(id, text);
            return;
        }
        // 已建档 3D 项目可在最近一轮讨论后直接制作，不需要复制旧方案或向电脑手填命令。
        if !item.shell
            && (self.view.head == "0" || self.can_tune())
            && !self.view.read_only
            && self.view.range_context.is_some()
            && self.view.documents.iter().any(|d| d["kind"] == "scene3d")
            && self
                .range_candidate
                .as_ref()
                .is_none_or(|c| c.present(&self.view))
            && self.opencode_pending.is_none()
            && self.opencode_unconfirmed.is_none()
            && let Some(text) = (if self.can_tune() {
                crate::project_dialogue::production::tune_prompt(item)
            } else {
                crate::project_dialogue::production::prompt(item)
            })
            && self.phone.input.is_empty()
            && button_row(
                ui,
                "make-playable",
                if self.can_tune() {
                    [
                        "Update combat from chat",
                        "根据对话调整战斗",
                        "根據對話調整戰鬥",
                        "会話から戦闘を調整",
                        "대화로 전투 조정",
                        "Ajustar combate",
                        "Ajuster le combat",
                    ][c.locale()]
                } else {
                    rt(c, 5)
                },
                true,
                idle && !self.busy,
            )
        {
            self.prepare_playable(id, text);
            return;
        }
        let Some(last) = last else { return };
        match last["kind"].as_str() {
            Some("clarification") => {
                egui::Frame::NONE
                    .fill(Color32::from_rgb(255, 243, 218))
                    .corner_radius(11)
                    .inner_margin(4)
                    .show(ui, |ui| {
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
                        for dx in [16., 22.] {
                            fill(
                                ui,
                                rect(r.left() + dx, r.center().y - 6., 3., 12.),
                                0,
                                AMBER,
                            );
                        }
                        text(
                            ui,
                            rect(r.left() + 37., r.top(), r.width() - 142., 44.),
                            pc(c, 71),
                            14.,
                            false,
                            AMBER,
                        );
                        label(
                            ui,
                            r.shrink(6.),
                            t(c, 49),
                            13.,
                            false,
                            AMBER,
                            Align2::RIGHT_CENTER,
                        );
                        if hit(ui, r, "reopen-question", pc(c, 46), true) {
                            self.phone.sheet = Sheet::Answer;
                        }
                    });
            }
            Some("plan") => {
                if button_row(ui, "see-plan", pc(c, 18), false, true) {
                    self.phone.pair.review = None;
                    self.phone.sheet = Sheet::Plan;
                }
            }
            _ => {}
        }
    }
    pub(super) fn conflict_body(&mut self, ui: &mut Ui) {
        let c = self.map_copy;
        paragraph(ui, pc(c, 41), 14., AMBER);
        let Some(conflict) = self.phone.pair.conflict.clone() else {
            return;
        };
        text_row(ui, &conflict.object, 15., true);
        for (label, value) in [
            (pc(c, 78), &conflict.base),
            (pc(c, 79), &conflict.manual),
            (pc(c, 80), &conflict.proposal),
        ] {
            paragraph(ui, label, 13., MUTED);
            paragraph(ui, value, 14., INK);
            ui.separator();
        }
        paragraph(ui, pc(c, 81), 13., MUTED);
    }
    pub(super) fn conflict_actions(&mut self, ui: &mut Ui) {
        let c = self.map_copy;
        let w = ui.available_width();
        let (actions, _) = ui.allocate_exact_size(vec2(w, 62.), Sense::hover());
        let left = rect(
            actions.left(),
            actions.top() + 8.,
            (w * 136. / 390.).max(108.),
            44.,
        );
        let right = rect(
            left.right() + 10.,
            left.top(),
            actions.right() - left.right() - 10.,
            44.,
        );
        if button(ui, left, "conflict-cancel", pc(c, 82), false, true) {
            ui.close();
        }
        if button(ui, right, "conflict-review", pc(c, 83), true, true) {
            self.phone.sheet = Sheet::Plan;
        }
    }
    pub(super) fn plan_actions(&mut self, ui: &mut Ui) {
        let Some(id) = self.active_pair_id() else {
            return;
        };
        let c = self.map_copy;
        let w = ui.available_width();
        // 选中的历史方案只有查看权限，不得借当前工程的其他候选展示采用按钮。
        if self.phone.pair.review.is_none() && let Some(candidate) = self
            .range_candidate
            .clone()
            .filter(|candidate| candidate.current(&self.view))
        {
            let (actions, _) = ui.allocate_exact_size(vec2(w, 62.), Sense::hover());
            let left = rect(
                actions.left(),
                actions.top() + 8.,
                (w * 123. / 390.).max(108.),
                44.,
            );
            let right = rect(
                left.right() + 10.,
                left.top(),
                actions.right() - left.right() - 10.,
                44.,
            );
            if button(ui, left, "delivery-trial", t(c, 50), false, true) {
                self.open_shot_flow(ui);
                ui.close();
            }
            if button(ui, right, "delivery-adopt", pc(c, 76), true, true) {
                // 先走现有候选审阅，确认依赖和基点后再允许一次采用。
                self.reviewing_range = true;
                self.send(Action::InspectRange(candidate));
                ui.close();
            }
            return;
        }
        let selected = self.phone.pair.review;
        let Some(item) = self
            .pair_item(id)
            .filter(|i| i.shell && (selected.is_none() || selected == i.pair.last_id))
        else {
            return;
        };
        let origin = item.pair.last_id;
        let reserved = item.pair.intent.is_some();
        let ready = item.pair.pending.is_none()
            && self.phone.edited.is_none()
            && self.phone.storage.as_ref().is_some_and(Client::idle);
        if reserved {
            paragraph(ui, pc(c, 63), 14., AMBER);
        } else if let Some(origin) = origin {
            paragraph(ui, pc(c, 62), 13., MUTED);
            ui.horizontal(|u| {
                for mode in AuthoringMode::ALL {
                    let enabled = self.phone_can_create(mode);
                    let label = ["2D", "2.5D", "3D"][mode.index()];
                    if u.add_enabled(
                        enabled,
                        egui::Button::new(label)
                            .min_size(vec2(72., 44.))
                            .selected(mode == self.phone.mode),
                    )
                    .clicked()
                    {
                        self.phone.mode = mode;
                    }
                }
            });
            if button_row(
                ui,
                "create-confirmed-plan",
                pc(c, 61),
                true,
                ready && self.phone_can_create(self.phone.mode),
            ) {
                self.phone.queue(
                    id,
                    Change::Reserve(pair::Intent {
                        origin,
                        request: Uuid::new_v4(),
                        settings: Uuid::new_v4(),
                        scene: Uuid::new_v4(),
                        mode: self.phone.mode.key().into(),
                    }),
                );
                ui.ctx().request_repaint();
            }
        } else {
            paragraph(ui, pc(c, 31), 13., MUTED);
        }
        if button_row(ui, "continue-discussion", pc(c, 12), false, true) {
            ui.close();
        }
    }
    // 短屏滚动区仅承载问题和输入，回答按钮始终位于可见页脚，且只绑定当前原题。
    pub(super) fn answer_actions(&mut self, ui: &mut Ui) {
        let Some(id) = self.active_pair_id() else {return};
        let Some(item) = self.pair_item(id) else {return};
        let p = &self.phone.pair;
        let questions = item.pair.last.as_ref().and_then(|v| v["questions"].as_array());
        let ready = item.pair.last_id.is_some() && item.pair.last_id == p.answer_id
            && item.pair.pending.is_none() && !p.dirty
            && self.phone.storage.as_ref().is_some_and(Client::idle)
            && questions.is_some_and(|q| q.len()==p.answers.len()
                && q.iter().zip(&p.answers).all(|(q,a)| q["required"]==false || !a.trim().is_empty()))
            && p.answers.iter().any(|a|!a.trim().is_empty());
        let c = self.map_copy;
        let (row,_) = ui.allocate_exact_size(vec2(ui.available_width(),62.),Sense::hover());
        let w=(row.width()*0.41).clamp(108.,166.);
        text(ui,rect(row.left(),row.top()+7.,row.width()-w-10.,44.),if p.dirty {t(c,5)} else {pc(c,67)},12.,false,MUTED);
        if button(ui, rect(row.right()-w,row.top()+7.,w,44.),"answer-now",pc(c,11),true,ready) {
            self.prepare_pair(id,false,true);
        }
    }

    pub(super) fn answer_or_plan(&mut self, ui: &mut Ui, answer: bool) {
        let Some(id) = self.active_pair_id() else {
            return;
        };
        let c = self.map_copy;
        let selected = if answer { None } else { self.phone.pair.review };
        let Some(body) = self.pair_item(id).and_then(|i| match selected {
            Some(req) => i
                .recent
                .iter()
                .find(|row| row.request == req)?
                .delivery
                .clone(),
            None => i.pair.last.clone(),
        }) else {
            return;
        };
        if !answer {
            let (name, version) = self
                .pair_item(id)
                .map(|item| (item.name.clone(), item.version))
                .unwrap_or_default();
            paragraph(ui, body["text"].as_str().unwrap_or_default(), 15., INK);
            text_row(ui, &format!("{} · v{}", name, version), 13., false);
            let (badge, _) = ui.allocate_exact_size(vec2(88., 25.), Sense::hover());
            fill(ui, badge, 7, Color32::from_rgb(255, 243, 218));
            center(ui, badge, t(c, 37), 12., false, AMBER);
            ui.add_space(4.);
            let width = ui.available_width();
            for (index, row) in body["stages"].as_array().into_iter().flatten().enumerate() {
                let (card_rect, _) = ui.allocate_exact_size(vec2(width, 92.), Sense::hover());
                ui.painter().rect(
                    card_rect,
                    12,
                    if index == 0 { PALE } else { OFF },
                    Stroke::new(1., if index == 0 { BLUE } else { BORDER }),
                    egui::StrokeKind::Middle,
                );
                let check = rect(card_rect.left() + 16., card_rect.top() + 15., 20., 20.);
                fill(ui, check, 5, if index == 0 { BLUE } else { OFF });
                if index == 0 {
                    path(
                        ui,
                        pos2(check.left() + 4., check.center().y),
                        &[[0., 0.], [4., 4.], [10., -5.]],
                        1.8,
                        WHITE,
                    );
                }
                text(
                    ui,
                    rect(
                        card_rect.left() + 45.,
                        card_rect.top() + 8.,
                        card_rect.width() - 150.,
                        26.,
                    ),
                    row["title"].as_str().unwrap_or_default(),
                    16.,
                    true,
                    INK,
                );
                text(
                    ui,
                    rect(card_rect.right() - 102., card_rect.top() + 8., 88., 26.),
                    if index == 0 { pc(c, 84) } else { t(c, 37) },
                    13.,
                    false,
                    if index == 0 { GREEN } else { AMBER },
                );
                paragraph(ui, row["summary"].as_str().unwrap_or_default(), 13., MUTED);
                ui.add_space(10.);
            }
            text_row(ui, pc(c, 85), 13., false);
            text_row(ui, pc(c, 86), 13., false);
            // 方案正文在滚动区内，主操作固定在面板底部，避免小屏被内容推出可见区。
            return;
        }
        let Some(questions) = body["questions"].as_array().filter(|q| !q.is_empty()) else {
            return;
        };
        let p = &mut self.phone.pair;
        p.answers.resize(questions.len(), String::new());
        let i = p.question.min(questions.len() - 1);
        let q = &questions[i];
        if questions.len() > 1 {
            ui.horizontal(|ui| {
                for n in 0..questions.len() {
                    if ui
                        .add_sized(
                            [44., 44.],
                            egui::Button::new((n + 1).to_string()).selected(n == i),
                        )
                        .clicked()
                    {
                        p.question = n;
                    }
                }
            });
        }
        ui.label(
            egui::RichText::new(q["prompt"].as_str().unwrap_or_default())
                .font(font(18., true))
                .color(INK),
        );
        // 原因和影响保留到可展开详情。短问题与设计稿同高，长文本用实际字形高度。
        if q["allowFree"] == true && !q["choices"].as_array().is_none_or(Vec::is_empty) {
            paragraph(ui, pc(c, 69), 13., MUTED);
            ui.add_space(3.);
        }
        if p.details || q["allowFree"] != true {
            paragraph(ui, q["reason"].as_str().unwrap_or_default(), 13., MUTED);
            paragraph(ui, q["impact"].as_str().unwrap_or_default(), 13., MUTED);
        }
        let answer = &mut p.answers[i];
        let original = answer.clone();
        for choice in q["choices"].as_array().into_iter().flatten() {
            let v = choice["label"].as_str().unwrap_or_default();
            let active = v == answer;
            let width = ui.available_width();
            let galley =
                ui.painter()
                    .layout(v.into(), font(14., false), INK, (width - 60.).max(50.));
            let (r, _) = ui.allocate_exact_size(
                vec2(width, (galley.size().y + 20.).max(46.)),
                Sense::hover(),
            );
            ui.painter().rect(
                r,
                10,
                Color32::from_rgb(248, 250, 254),
                Stroke::new(1., if active { BLUE } else { BORDER }),
                egui::StrokeKind::Middle,
            );
            let point = pos2(r.left() + 22., r.center().y);
            ui.painter().circle_stroke(
                point,
                8.,
                Stroke::new(1.5, if active { BLUE } else { MUTED }),
            );
            if active {
                ui.painter().circle_filled(point, 4.8, BLUE);
            }
            ui.painter().galley(
                pos2(r.left() + 42., r.center().y - galley.size().y * 0.5),
                galley,
                INK,
            );
            if hit(ui, r, ("choice", i, v), v, true) {
                *answer = v.to_owned();
            }
        }
        let free = q["allowFree"] == true;
        let mut free_panel = None;
        let pinned = self.phone.sheet == Sheet::Answer && ui.ctx().content_rect().height() < 520.;
        if free {
            ui.add_space(7.);
            // 输入区与按钮不重叠。按实际行高扩至四行，更多内容仍可在独立输入区滚动。
            let max_width = (ui.available_width() - 20.).clamp(48., 277.);
            let lines = ui
                .painter()
                .layout(answer.clone(), font(15., false), INK, max_width)
                .rows
                .len()
                .clamp(1, 4);
            let edit_height = 27. * lines as f32 + 4.;
            let (r, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), (if pinned { 51. } else { 105. }) + edit_height),
                Sense::hover(),
            );
            let r = r.expand2(vec2(4., 0.));
            ui.painter().rect(
                r,
                13,
                WHITE,
                Stroke::new(1.6, Color32::from_rgb(36, 107, 238)),
                egui::StrokeKind::Middle,
            );
            path(
                ui,
                pos2(r.left() + 101., r.top() + 22.),
                &[[-5., -2.], [0., 3.], [5., -2.]],
                1.6,
                LINK,
            );
            if hit(
                ui,
                rect(r.left(), r.top(), r.width(), 32.),
                "answer-details",
                t(c, 49),
                true,
            ) {
                p.details = !p.details;
            }
            text(
                ui,
                rect(r.left() + 14., r.top() + 7., r.width() - 28., 24.),
                pc(c, 66),
                12.,
                false,
                LINK,
            );
            ui.push_id(("free", id, i), |u| {
                input(
                    u,
                    rect(r.left() + 14., r.top() + 39., r.width() - 28., edit_height),
                    "free-text",
                    answer,
                    pc(c, 56),
                    true,
                );
            });
            free_panel = Some(r);
        }
        if original != *answer {
            p.dirty = true;
            ui.ctx().request_repaint();
        }
        let ready = questions
            .iter()
            .zip(&p.answers)
            .all(|(q, a)| q["required"] == false || !a.trim().is_empty())
            && p.answers.iter().any(|v| !v.trim().is_empty());
        let idle = !p.dirty && self.phone.storage.as_ref().is_some_and(Client::idle);
        if i + 1 < questions.len() && button_row(ui, "next-question", pc(c, 36), false, true) {
            p.question += 1;
        }
        if pinned { return; }
        let submit = if let Some(r) = free_panel {
            let w = (r.width() * 137. / 358.).clamp(108., 166.);
            text(
                ui,
                rect(
                    r.left() + 14.,
                    r.bottom() - 57.,
                    (r.width() - w - 34.).max(1.),
                    46.,
                ),
                if idle { pc(c, 67) } else { t(c, 5) },
                12.,
                false,
                MUTED,
            );
            button(
                ui,
                rect(r.right() - w - 14., r.bottom() - 57., w, 44.),
                "answer-now",
                pc(c, 11),
                true,
                idle && ready,
            )
        } else {
            button_row(ui, "answer-now", pc(c, 11), true, idle && ready)
        };
        if submit {
            self.prepare_pair(id, false, true);
        }
    }
}
fn ui_width(ui: &Ui) -> f32 {
    ui.available_width()
}
