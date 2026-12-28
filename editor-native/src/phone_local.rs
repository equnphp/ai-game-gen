//! 项目壳可以在没有模型时独立保存。所有显示为“已保存”的状态均来自本机事务回执。
use super::timeline::{block, bubble, paragraph};
use super::*;
use crate::project_dialogue::Item;
use std::path::PathBuf;

impl Phone {
    pub(in crate::window) fn start_storage(&mut self, ctx: egui::Context, projects: PathBuf) {
        self.storage = Some(Client::start(ctx, projects));
    }
    pub(super) fn select_local(&mut self, id: Uuid) {
        let Some(item) = self
            .storage
            .as_ref()
            .and_then(|s| s.index.items.get(&id))
            .filter(|v| v.shell)
        else {
            return;
        };
        self.input = item.draft.clone();
        self.local_project = Some(id);
        self.composing = false;
        self.sheet = Sheet::None;
    }
    fn sync_list(&mut self) {
        let Some(client) = &self.storage else {
            return;
        };
        self.drafts.clear();
        for item in client.index.items.values() {
            let key = item.project.to_string();
            if !item.draft.is_empty() {
                self.drafts.insert(key.clone(), item.draft.clone());
            }
            if item.shell {
                self.summaries.insert(key, item.first.clone());
            } else if let Some(r) = item.recent.last() {
                // 冷启动时也显示已核对的公开答复摘要，不能从当前工程猜测用户之前说过什么。
                self.summaries.insert(
                    key,
                    r.answer
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(150)
                        .collect(),
                );
            }
        }
    }
    pub(super) fn queue(&mut self, id: Uuid, change: Change) {
        if let Some(client) = self.storage.as_mut().filter(|s| s.idle()) {
            if client.submit(Some(id), change) {
                self.edited = None;
            }
        }
    }
    pub(super) fn edited(&mut self, id: Uuid, ctx: &egui::Context) {
        self.edited = Some(id);
        ctx.request_repaint();
    }
    pub(in crate::window) fn can_leave(&self) -> bool {
        // 库不可用时仍可退出。只在当前工程有待处理的本机写入时等待。
        self.storage.as_ref().is_none_or(|s| {
            s.error.is_some()
                || (self.edited.is_none() && !self.record_pending && s.active.is_none())
        })
    }
}
impl Editor {
    pub(in crate::window) fn poll_dialogue(&mut self, ctx: &egui::Context) {
        let phone = &mut self.phone;
        let Some(store) = phone.storage.as_mut() else {
            return;
        };
        let loaded = store.poll();
        if store.error.is_some() {
            phone.creating_local = false;
            return;
        }
        let bound = self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok());
        let mut selected = None;
        if let Some(done) = loaded {
            match done {
                None => {
                    if !phone.first_changed {
                        phone.first = store
                            .index
                            .first
                            .as_ref()
                            .map(|v| v.text.clone())
                            .unwrap_or_default();
                    }
                    if let Some(item) = bound.and_then(|id| store.index.items.get(&id))
                        && phone.edited.is_none()
                    {
                        phone.input = item.draft.clone();
                    }
                }
                Some(cmd) => match cmd.change {
                    Change::Create { .. } => {
                        phone.creating_local = false;
                        phone.first.clear();
                        phone.first_changed = false;
                        selected = cmd.project;
                    }
                    Change::Enqueue(_) | Change::Remove { edit: true, .. } => {
                        if phone.edited.is_none()
                            && cmd.project == phone.local_project.or(bound)
                            && let Some(item) =
                                cmd.project.and_then(|id| store.index.items.get(&id))
                        {
                            phone.input = item.draft.clone();
                        }
                    }
                    _ => {}
                },
            }
            phone.sync_list();
            if let Some(id) = selected {
                phone.select_local(id);
            }
            ctx.request_repaint();
        }
        let store = phone.storage.as_mut().unwrap();
        if !store.idle() {
            return;
        }
        if phone.first_changed {
            let first = store.index.first.as_ref();
            if first.map_or("", |v| v.text.as_str()) != phone.first {
                let id = first.map_or_else(Uuid::new_v4, |d| d.id);
                store.submit(
                    None,
                    Change::First {
                        id,
                        text: phone.first.clone(),
                    },
                );
                return;
            }
            phone.first_changed = false;
        }
        if phone.creating_local {
            if let Some(first) = &store.index.first
                && !first.text.trim().is_empty()
            {
                let title = projects::project_name(&first.text, t(self.map_copy, 0));
                store.submit(
                    None,
                    Change::Create {
                        draft: first.id,
                        title,
                    },
                );
            } else {
                phone.creating_local = false;
                phone.start_error = true;
            }
            return;
        }
        // 绑定只依据成功打开的 Core 身份；只读工程仍可看历史，不能补造工程。
        if let Some(id) = bound
            && !self.view.read_only
            && !store.index.items.contains_key(&id)
        {
            store.submit(
                Some(id),
                Change::Bind {
                    name: self.view.name.clone(),
                },
            );
            return;
        }
        if let Some(id) = phone.edited
            && Some(id) == phone.local_project.or(bound)
            && let Some(item) = store.index.items.get(&id)
        {
            if phone.input == item.draft {
                phone.edited = None;
            } else {
                store.submit(Some(id), Change::Next(phone.input.clone()));
            }
        }
    }

    pub(in crate::window) fn phone_local(&mut self, ui: &mut Ui) {
        let Some(id) = self.phone.local_project else {
            return;
        };
        let Some(store) = self.phone.storage.as_ref() else {
            return;
        };
        let Some(item) = store.index.items.get(&id) else {
            return;
        };
        let c = self.map_copy;
        let title = item.name.clone();
        let body = item.first.clone();
        let busy = !store.idle() || self.phone.edited.is_some();
        let error = store.error.is_some();
        let can_queue = item.queue.len() < 64;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let r = ui.max_rect();
                let (x, y, w) = (r.left(), r.top(), r.width());
                fill(ui, rect(x, y, w, 68.), 0, WHITE);
                if back(ui, rect(x + 2., y + 10., 44., 48.), c) {
                    self.phone.back();
                }
                text(
                    ui,
                    rect(x + 48., y + 4., w - 174., 29.),
                    &title,
                    18.,
                    true,
                    INK,
                );
                let status = if error {
                    flow(c, 23)
                } else if busy {
                    t(c, 5)
                } else {
                    t(c, 23)
                };
                text(
                    ui,
                    rect(x + 48., y + 29., w - 174., 28.),
                    status,
                    12.,
                    false,
                    if busy || error { AMBER } else { GREEN },
                );
                let more = rect(r.right() - 113., y + 9., 103., 48.);
                layers(ui, pos2(more.left() + 17., more.center().y - 2.), 10., LINK);
                text(
                    ui,
                    rect(more.left() + 35., more.top(), 67., 48.),
                    t(c, 19),
                    14.,
                    false,
                    LINK,
                );
                if hit(ui, more, "artifacts", t(c, 19), true) {
                    self.phone.sheet = Sheet::Deliverables;
                }
                rule(ui, rect(x, y + 68., w, 0.));
                let form = rect(x + 12., (r.bottom() - 132.).max(y + 70.), w - 24., 123.);
                let mut mid = block(
                    ui,
                    rect(x + 16., y + 69., w - 32., (form.top() - y - 77.).max(1.)),
                    "shell",
                );
                egui::ScrollArea::vertical()
                    .id_salt(("shell", id))
                    .show(&mut mid, |u| {
                        u.set_width(w - 32.);
                        u.add_space(19.);
                        bubble(u, &body);
                        u.add_space(14.);
                        let (tag, _) =
                            u.allocate_exact_size(vec2(u.available_width(), 46.), Sense::hover());
                        fill(u, tag, 10, Color32::from_rgb(255, 243, 218));
                        text(
                            u,
                            rect(tag.left() + 15., tag.top(), tag.width() - 132., 46.),
                            flow(c, 24),
                            14.,
                            true,
                            AMBER,
                        );
                        let privacy = rect(tag.right() - 115., tag.top(), 101., 46.);
                        label(u, privacy, t(c, 17), 13., false, LINK, Align2::RIGHT_CENTER);
                        if hit(u, privacy, "details", t(c, 17), true) {
                            self.phone.sheet = Sheet::Privacy;
                        }
                        u.add_space(9.);
                        paragraph(u, flow(c, 30), 13., MUTED);
                        if error {
                            paragraph(u, flow(c, 23), 14., AMBER);
                        }
                        self.queue_rows(u, id);
                    });
                let before = self.phone.input.clone();
                let (privacy, send) = composer(
                    ui,
                    form,
                    c,
                    &mut self.phone.input,
                    false,
                    !busy && can_queue,
                    true,
                    true,
                );
                if before != self.phone.input {
                    self.phone.edited(id, ui.ctx());
                }
                if privacy {
                    self.phone.sheet = Sheet::Privacy;
                }
                if send {
                    self.phone
                        .queue(id, Change::Enqueue(self.phone.input.clone()));
                }
                self.phone_sheet(ui);
            });
    }
    pub(super) fn queue_rows(&mut self, ui: &mut Ui, id: Uuid) {
        let Some(store) = self.phone.storage.as_ref() else {
            return;
        };
        let Some(Item { queue, .. }) = store.index.items.get(&id) else {
            return;
        };
        let ready = store.idle() && self.phone.edited.is_none();
        let mut intent = None;
        let c = self.map_copy;
        for (item, text_body) in queue {
            ui.add_space(10.);
            let w = ui.available_width();
            egui::Frame::NONE
                .fill(WHITE)
                .inner_margin(12)
                .stroke(Stroke::new(1., BORDER))
                .corner_radius(12)
                .show(ui, |ui| {
                    ui.set_width((w - 26.).max(50.));
                    paragraph(ui, flow(c, 4), 12., MUTED);
                    paragraph(ui, text_body, 15., INK);
                    let (actions, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
                    for (i, key) in [5, 6].into_iter().enumerate() {
                        let r = rect(
                            actions.left() + i as f32 * actions.width() / 2.,
                            actions.top(),
                            actions.width() / 2.,
                            44.,
                        );
                        let enabled = ready && (i != 0 || self.phone.input.is_empty());
                        center(
                            ui,
                            r,
                            flow(c, key),
                            13.,
                            false,
                            if enabled { LINK } else { MUTED },
                        );
                        if hit(ui, r, (*item, key), flow(c, key), enabled) {
                            intent = Some(Change::Remove {
                                item: *item,
                                edit: i == 0,
                            });
                        }
                    }
                });
        }
        if let Some(action) = intent {
            self.phone.queue(id, action);
        }
    }
}
