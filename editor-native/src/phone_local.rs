//! 项目壳可以在没有模型时独立保存。所有显示为“已保存”的状态均来自本机事务回执。
use super::timeline::{block, bubble, paragraph};
use super::*;
use crate::project_dialogue::Item;
use std::path::PathBuf;

// 首句只能来自同一项目的本机条目；绑定模板且尚无后续答复时才作为列表回退。
fn list_summary(project: Uuid, item: &Item) -> Option<(String, bool)> {
    if item.project != project {
        return None;
    }
    if let Some(prompt) = item.pair.last.as_ref()
        .and_then(|v| v["questions"][0]["prompt"].as_str())
    {
        return Some((prompt.to_owned(), false));
    }
    if let Some(record) = item.recent.last() {
        return Some((record.answer.lines().next().unwrap_or_default().chars().take(150).collect(), false));
    }
    let bound_template = !item.shell && item.pair.template.as_ref().is_some_and(|t| {
        t.project == project && t.branch.is_some_and(|branch| !branch.is_nil())
    });
    if (item.shell || bound_template) && !item.first.is_empty() {
        return Some((item.first.clone(), true));
    }
    None
}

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
        self.mode = projects::initial_mode(&item.first).unwrap_or_default();
        self.pair = Default::default();
        self.local_project = Some(id);
        self.composing = false;
        self.sheet = Sheet::None;
    }
    fn sync_list(&mut self) {
        let Some(client) = &self.storage else {
            return;
        };
        self.drafts.clear();
        for (&project, item) in &client.index.items {
            // 存储索引键与条目身份不一致时拒绝投影，避免正文串入其他工程。
            if project != item.project {
                continue;
            }
            let key = project.to_string();
            if !item.draft.is_empty() {
                self.drafts.insert(key.clone(), item.draft.clone());
            }
            if let Some((summary, initial)) = list_summary(project, item) {
                if initial {
                    // 内存中可能已有尚未落盘的后续答复，首句不能覆盖它。
                    self.summaries.entry(key).or_insert(summary);
                } else {
                    self.summaries.insert(key, summary);
                }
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
                || (self.edited.is_none()
                    && !self.pair.dirty
                    && !self.record_pending
                    && s.active.is_none())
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
            phone.creating_template = false;
            return;
        }
        let bound = self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok());
        let mut selected = None;
        let mut creation = None;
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
                    Change::Reserve(_) | Change::StartTemplate(_) => {
                        let intent = match &cmd.change {
                            Change::Reserve(intent) => intent,
                            Change::StartTemplate(t) => &t.intent,
                            _ => unreachable!(),
                        };
                        if let Some(id) = cmd.project
                            && Some(id) == phone.local_project
                            && bound.is_none()
                            && let Some(item) = store.index.items.get(&id)
                            && item.shell
                            && item
                                .pair
                                .intent
                                .as_ref()
                                .is_some_and(|p| p.request == intent.request)
                            && let Some(mode) = AuthoringMode::ALL
                                .into_iter()
                                .find(|m| m.key() == intent.mode)
                        {
                            creation = Some(Action::CreateReserved(
                                item.name.clone(),
                                mode,
                                [id, intent.settings, intent.scene, intent.request],
                            ));
                        }
                    }
                    Change::Joined { .. } if cmd.project == bound => {
                        phone.local_project = None;
                        phone.sheet = Sheet::None;
                        phone.pair = Default::default();
                        phone.opening = true;
                    }
                    Change::Grant(_)
                    | Change::Finish(_)
                    | Change::CloseUnknown(_)
                    | Change::Enqueue(_)
                    | Change::Remove { edit: true, .. } => {
                        if phone.edited.is_none()
                            && cmd.project == phone.local_project.or(bound)
                            && let Some(item) =
                                cmd.project.and_then(|id| store.index.items.get(&id))
                        {
                            phone.input = item.draft.clone();
                            phone.pair.due = None;
                            phone.pair.review = None;
                            if matches!(cmd.change, Change::Finish(_))
                                && item.pair.failed.is_none()
                                && phone.sheet == Sheet::None
                            {
                                if item.pair.has_questions() {
                                    phone.sheet = Sheet::Answer;
                                } else if item
                                    .pair
                                    .last
                                    .as_ref()
                                    .is_some_and(|v| v["kind"] == "plan")
                                {
                                    phone.mode =
                                        projects::initial_mode(&item.first).unwrap_or_default();
                                    phone.sheet = Sheet::Plan;
                                }
                            }
                        }
                    }
                    _ => {}
                },
            }
            phone.sync_list();
            // 仅响应这一次意图提交。重启后从 Core 核对已经存在的工程，不重复调用创建。
            if let Some(action) = creation {
                phone.sheet = Sheet::None;
                phone.opening = true;
                self.send(action);
                ctx.request_repaint();
                return;
            }
            if let Some(id) = selected {
                let dim = phone.mode;
                phone.select_local(id);
                if std::mem::take(&mut phone.creating_template) {
                    phone.mode = dim;
                    self.start_local_template(id);
                } else {
                    self.prepare_pair(id, true, true);
                }
                ctx.request_repaint();
                return;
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
        if let Some(id) = bound
            && !self.busy
            && !self.view.read_only
            && let Some(item) = store.index.items.get(&id)
            && item.shell
            && let Some(intent) = item.pair.intent.as_ref()
            && self.view.directory == format!("{id}.ggproject")
            && let Some(branch) = self
                .view
                .branch_id
                .as_deref()
                .and_then(|s| Uuid::parse_str(s).ok())
            && let Some((settings, scene)) = self.view.root_identity
            && (settings, scene) == (intent.settings, intent.scene)
            && self.view.documents.iter().any(|d| {
                d["id"] == scene.to_string()
                    && d["kind"]
                        == if intent.mode == "3d" {
                            "scene3d"
                        } else {
                            "scene"
                        }
            })
            && (intent.mode == "2.5d") == self.view.isometric
        {
            store.submit(
                Some(id),
                Change::Joined {
                    request: intent.request,
                    branch,
                    settings,
                    scene,
                },
            );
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
        let current = item.pair.last_id;
        let history = item.recent.clone();
        let queue = item.pair.pending.is_some() || item.pair.has_questions() || history.is_empty();
        let header = if let Some(p) = item.pair.pending.as_ref() {
            pc(
                c,
                self.phone
                    .pair
                    .last_status
                    .filter(|(req, _)| *req == p.request)
                    .map_or(8, |v| v.1),
            )
        } else if item.pair.failed.is_some() {
            pc(c, if item.pair.invalid { 64 } else { 26 })
        } else if item.pair.has_questions() {
            pc(c, 70)
        } else {
            pc(c, 9)
        };
        let busy = !store.idle() || self.phone.edited.is_some();
        let error = store.error.is_some();
        let can_queue = item.queue.len() < 64;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let r = ui.max_rect();
                let (x, y, w) = (r.left(), r.top(), r.width());
                let wide_sheet = w >= 640. && self.phone.sheet != Sheet::None;
                // 横屏右半屏属于任务面板，主对话控件和输入必须完整留在左侧。
                let w = if wide_sheet { w * 0.5 } else { w };
                // 竖屏的全页取代对话正文，不能让滚动间隙露出旧消息或让输入框继续接收点击。
                if !wide_sheet && matches!(self.phone.sheet, Sheet::Detail | Sheet::Deliverables | Sheet::History) {
                    self.phone_sheet(ui);
                    return;
                }
                fill(ui, rect(x, y, w, 68.), 0, WHITE);
                if back(ui, rect(x + 2., y + 10., 44., 48.), c) {
                    self.phone.back();
                }
                text(
                    ui,
                    rect(x + 48., y + 4., w - 206., 29.),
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
                    header
                };
                text(
                    ui,
                    rect(x + 48., y + 29., w - 206., 28.),
                    status,
                    12.,
                    false,
                    if busy || error {
                        AMBER
                    } else if header == pc(c, 70) {
                        MUTED
                    } else {
                        GREEN
                    },
                );
                let menu = rect(x + w - 53., y + 9., 48., 48.);
                for dx in [-7., 0., 7.] {
                    ui.painter()
                        .circle_filled(menu.center() + vec2(dx, 0.), 2., INK);
                }
                if hit(ui, menu, "menu", c.t("mMore"), true) {
                    self.phone.sheet = Sheet::Menu;
                }
                let more = rect(x + w - 157., y + 9., 104., 48.);
                layers(ui, pos2(more.left() + 20., more.center().y - 2.), 10., LINK);
                text(
                    ui,
                    rect(more.left() + 39., more.top(), 67., 48.),
                    t(c, 19),
                    14.,
                    false,
                    LINK,
                );
                if hit(ui, more, "artifacts", t(c, 19), true) {
                    self.phone.playroom.reset_delivery_links();
                    self.phone.delivery_read_failed = false;
                    self.phone.delivery_filter = 0;
                    self.phone.sheet = Sheet::Deliverables;
                }
                rule(ui, rect(x, y + 68., w, 0.));
                let bh = if !self.phone.input.is_empty() && r.height() > 460. {
                    166.
                } else {
                    123.
                };
                let form = rect(x + 12., (r.bottom() - bh - 9.).max(y + 70.), w - 24., bh);
                let mut mid = block(
                    ui,
                    rect(x + 16., y + 69., w - 32., (form.top() - y - 77.).max(1.)),
                    "shell",
                );
                egui::ScrollArea::vertical()
                    .id_salt(("shell", id))
                    .stick_to_bottom(true)
                    .show(&mut mid, |u| {
                        u.set_width(w - 32.);
                        u.add_space(19.);
                        u.spacing_mut().item_spacing.y = 13.;
                        if history.is_empty() {
                            bubble(u, &body);
                        }
                        let target = self.phone.return_to_turn.take();
                        for row in &history {
                            if target == Some((id, row.request)) {
                                u.scroll_to_cursor(Some(egui::Align::Min));
                            }
                            Self::dialogue_row(u, c, row, current);
                        }
                        self.pair_cards(u, id);
                        if error {
                            paragraph(u, flow(c, 23), 13., AMBER);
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
                    !busy && (!queue || can_queue),
                    queue,
                    true,
                );
                if before != self.phone.input {
                    self.phone.edited(id, ui.ctx());
                }
                if privacy {
                    self.phone.sheet = Sheet::Privacy;
                }
                if send && !queue {
                    self.prepare_pair(id, false, true);
                } else if send {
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

#[cfg(test)]
mod list_summary_tests {
    use super::*;
    use crate::project_dialogue::{Record, pair::{Intent, State, Template}};

    fn item(project: Uuid) -> Item {
        let template = Template {
            project,
            branch: Some(Uuid::from_u128(2)),
            intent: Intent {
                origin: Uuid::from_u128(3), request: Uuid::from_u128(4),
                settings: Uuid::from_u128(5), scene: Uuid::from_u128(6), mode: "2d".into(),
            },
            spec: crate::gameplay::blueprint::Spec {
                title: "测试".into(), genre: 5, view: crate::gameplay::View::Side,
                difficulty: 1, length: 2, seed: 0, parameters: Default::default(), chapters: vec![],
            },
            ui: Default::default(),
        };
        Item {
            project, conversation: Uuid::from_u128(7), name: "测试".into(), shell: false,
            version: 1, modified: 0, draft: String::new(), first: "创作一座山谷".into(),
            queue: vec![], recent: vec![],
            pair: State { template: Some(Box::new(template)), ..Default::default() },
        }
    }

    #[test]
    fn bound_template_uses_first_only_when_no_newer_answer_or_question() {
        let id = Uuid::from_u128(1);
        let mut row = item(id);
        assert_eq!(list_summary(id, &row), Some(("创作一座山谷".into(), true)));
        row.recent.push(Record {
            request: Uuid::from_u128(8), session: row.conversation, hash: String::new(),
            user: "继续".into(), answer: "后续答复\n其他内容".into(),
            delivery: None, context: vec![], decision: false,
        });
        assert_eq!(list_summary(id, &row), Some(("后续答复".into(), false)));
        row.pair.last = Some(serde_json::json!({"questions":[{"prompt":"新的问题"}]}));
        assert_eq!(list_summary(id, &row), Some(("新的问题".into(), false)));
    }

    #[test]
    fn fallback_is_scoped_and_does_not_override_live_answer() {
        let id = Uuid::from_u128(1);
        let mut row = item(id);
        assert_eq!(list_summary(Uuid::from_u128(9), &row), None);
        row.pair.template.as_mut().unwrap().project = Uuid::from_u128(9);
        assert_eq!(list_summary(id, &row), None);
        row.pair.template.as_mut().unwrap().project = id;
        row.pair.template.as_mut().unwrap().branch = None;
        assert_eq!(list_summary(id, &row), None);
        row.pair.template.as_mut().unwrap().branch = Some(Uuid::nil());
        assert_eq!(list_summary(id, &row), None);
        row.pair.template.as_mut().unwrap().branch = Some(Uuid::from_u128(2));
        let mut cache = std::collections::HashMap::new();
        cache.insert(id.to_string(), "已显示的后续答复".to_owned());
        let (first, initial) = list_summary(id, &row).unwrap();
        assert!(initial);
        cache.entry(id.to_string()).or_insert(first);
        assert_eq!(cache[&id.to_string()], "已显示的后续答复");
        row.pair.template = None;
        assert_eq!(list_summary(id, &row), None);
        row.shell = true;
        assert_eq!(list_summary(id, &row), Some(("创作一座山谷".into(), true)));
    }
}
