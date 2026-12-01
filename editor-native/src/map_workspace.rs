use crate::{
    map_copy::Copy,
    map_draft_store::{Scope, Store},
    map_preview,
    text_map::{Draft, EXAMPLE, Preview},
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
};
use uuid::Uuid;

enum Read {
    Latest,
    ById(String),
    Save,
}

struct Loaded {
    ids: Vec<String>,
    id: String,
    saved: Result<Option<(Draft, String)>, String>,
}
enum Reply {
    Loaded(Loaded),
    Saved(String),
}

pub struct Workspace {
    pub refresh_requested: bool,
    root: PathBuf,
    scope: Scope,
    choices: Vec<String>,
    form: Draft,
    clean: Draft,
    token: Option<String>,
    parsed: Preview,
    job: Option<Receiver<Result<Reply, String>>>,
    readable: bool,
    error: Option<(&'static str, String)>,
    operation: &'static str,
    focus_cell: Option<(usize, usize)>,
}

impl Workspace {
    pub fn open(
        root: PathBuf,
        project: String,
        branch: String,
        revision: String,
        ctx: &egui::Context,
    ) -> Self {
        let form = Draft::new(revision);
        let mut workspace = Self {
            refresh_requested: true,
            root,
            scope: Scope {
                project,
                branch,
                draft: new_id(),
            },
            choices: vec![],
            parsed: Preview::read(&form),
            clean: form.clone(),
            form,
            token: None,
            job: None,
            readable: false,
            error: None,
            operation: "load_failed",
            focus_cell: None,
        };
        workspace.dispatch(Read::Latest, ctx);
        workspace
    }
    fn dirty(&self) -> bool {
        self.form != self.clean
    }
    pub fn blocks_close(&self) -> bool {
        self.job.is_some() || self.dirty()
    }

    fn dispatch(&mut self, command: Read, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        let saving = matches!(command, Read::Save);
        let candidate = saving.then(|| self.form.clone());
        let token = self.token.clone();
        let mut scope = self.scope.clone();
        let root = self.root.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.error = None;
        self.operation = if saving { "save_failed" } else { "load_failed" };
        // 一次只允许一个磁盘任务；持久化失败时继续保留窗口中的原文。
        thread::spawn(move || {
            let result = (|| {
                let store = Store::for_projects(&root)?;
                if let Some(draft) = candidate {
                    return store
                        .save(&scope, &draft, token.as_deref())
                        .map(Reply::Saved);
                }
                let ids = store.list(&scope.project, &scope.branch)?;
                let requested = match command {
                    Read::ById(id) => Some(id),
                    _ => ids.first().cloned(),
                };
                let saved = if let Some(id) = requested {
                    scope.draft = id;
                    store.load(&scope).and_then(|loaded| {
                        loaded
                            .map(Some)
                            .ok_or_else(|| "所选草稿已不存在".to_owned())
                    })
                } else {
                    Ok(None)
                };
                Ok(Reply::Loaded(Loaded {
                    ids,
                    id: scope.draft,
                    saved,
                }))
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn receive(&mut self, revision: &str) {
        let Some(rx) = &self.job else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("草稿服务已停止".into()),
        };
        self.job = None;
        match result {
            Ok(Reply::Loaded(load)) => {
                self.readable = true;
                self.scope.draft = load.id;
                self.choices = load.ids;
                let (draft, token) = match load.saved {
                    Ok(Some((d, t))) => (d, Some(t)),
                    Ok(None) => (Draft::new(revision.to_owned()), None),
                    Err(e) => {
                        // 保留损坏的原文件；可另选草稿或新建，不能用空草稿覆盖它。
                        self.replace(Draft::new(revision.to_owned()), None);
                        self.scope.draft = new_id();
                        self.error = Some(("load_failed", e));
                        return;
                    }
                };
                self.replace(draft, token);
            }
            Ok(Reply::Saved(token)) => {
                self.token = Some(token);
                self.clean = self.form.clone();
                self.choices.retain(|id| id != &self.scope.draft);
                self.choices.insert(0, self.scope.draft.clone());
            }
            Err(e) => self.error = Some((self.operation, e)),
        }
    }
    fn replace(&mut self, draft: Draft, token: Option<String>) {
        self.clean = draft.clone();
        self.form = draft;
        self.token = token;
        self.parsed = Preview::read(&self.form);
        self.error = None;
        self.focus_cell = None;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, copy: Copy, revision: &str) -> bool {
        self.receive(revision);
        let idle = self.job.is_none();
        let dirty = self.dirty();
        let mut back = false;
        ui.heading(copy.t("map_title"));
        ui.weak(copy.t("local_only"));
        ui.horizontal_wrapped(|ui| {
            back = ui
                .add_enabled(idle && !dirty, egui::Button::new(copy.t("back")))
                .clicked();
            if ui
                .add_enabled(
                    idle && self.readable && dirty,
                    egui::Button::new(copy.t("save")),
                )
                .clicked()
            {
                self.dispatch(Read::Save, ui.ctx());
            }
            if ui
                .add_enabled(idle && dirty, egui::Button::new(copy.t("discard")))
                .clicked()
            {
                self.replace(self.clean.clone(), self.token.clone());
            }
            if self.job.is_some() {
                ui.spinner();
            } else if self.dirty() {
                ui.label(copy.t("unsaved"));
            } else if self.token.is_some() {
                ui.label(copy.t("draft_saved"));
            }
        });
        if let Some((key, message)) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, copy.t(key));
            ui.collapsing(copy.t("detail"), |ui| ui.label(message));
        }
        ui.add_enabled_ui(self.job.is_none() && !self.dirty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(copy.t("reload")).clicked() {
                    self.refresh_requested = true;
                    let command = if self.token.is_some() {
                        Read::ById(self.scope.draft.clone())
                    } else {
                        Read::Latest
                    };
                    self.dispatch(command, ui.ctx());
                }
                if !self.readable {
                    return;
                }
                if ui.button(copy.t("new_draft")).clicked() {
                    self.scope.draft = new_id();
                    self.replace(Draft::new(revision.to_owned()), None);
                }
                let mut chosen = None;
                egui::ComboBox::from_id_salt("map_drafts")
                    .selected_text(if self.token.is_some() {
                        &self.scope.draft[..8]
                    } else {
                        copy.t("drafts")
                    })
                    .show_ui(ui, |ui| {
                        for id in &self.choices {
                            if ui.selectable_label(id == &self.scope.draft, id).clicked() {
                                chosen = Some(id.clone());
                            }
                        }
                    });
                if let Some(id) = chosen {
                    self.refresh_requested = true;
                    self.dispatch(Read::ById(id), ui.ctx());
                }
            })
        });
        if self.readable {
            ui.label(format!(
                "{} {} · {} {}",
                copy.t("old_revision"),
                self.form.base_revision,
                copy.t("revision"),
                revision
            ));
            if self.form.base_revision != revision {
                ui.colored_label(ui.visuals().warn_fg_color, copy.t("base_changed"));
            }
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("map_work")
                    .show(ui, |ui| self.fields(ui, copy));
            });
        }
        back
    }

    fn fields(&mut self, ui: &mut egui::Ui, copy: Copy) {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.strong(copy.t("layout"));
            if ui
                .add_enabled(
                    self.form.source.is_empty(),
                    egui::Button::new(copy.t("example")),
                )
                .clicked()
            {
                self.form.source = EXAMPLE.to_owned();
                changed = true;
            }
        });
        let id = ui.make_persistent_id("text_map_source");
        let mut edit = egui::TextEdit::multiline(&mut self.form.source)
            .id(id)
            .code_editor()
            .desired_width(f32::INFINITY)
            .desired_rows(5)
            .show(ui);
        changed |= edit.response.changed();
        if let Some((x, y)) = self.focus_cell.take() {
            let index = self
                .form
                .source
                .split_inclusive('\n')
                .take(y)
                .map(|line| line.chars().count())
                .sum::<usize>()
                + x;
            edit.state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(index.min(self.form.source.chars().count())),
                )));
            edit.state.store(ui.ctx(), id);
            edit.response.request_focus();
            edit.response.scroll_to_me(None);
        }
        egui::CollapsingHeader::new(copy.t("legend"))
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for entry in &mut self.form.legend {
                        ui.label(copy.t(entry.tile.key()));
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut entry.symbol).desired_width(30.0))
                            .changed();
                    }
                })
            });
        if changed {
            self.parsed = Preview::read(&self.form);
        }
        if let Some(issue) = &self.parsed.issue {
            ui.horizontal_wrapped(|ui| {
                ui.label(copy.t(issue.key));
                if let Some((x, y)) = issue.cell {
                    if ui
                        .button(format!(
                            "{} {} · {} {}",
                            copy.t("line"),
                            y + 1,
                            copy.t("column"),
                            x + 1
                        ))
                        .clicked()
                    {
                        self.form.selected = Some((x, y));
                        self.focus_cell = Some((x, y));
                        ui.ctx().request_repaint();
                    }
                }
                if let Some(i) = issue.binding {
                    ui.label(format!("{} {}", copy.t("legend"), i + 1));
                }
            });
        } else if let Some(route) = self.parsed.route {
            let rows = &self.parsed.rows;
            ui.separator();
            ui.heading(copy.t("preview"));
            ui.label(format!(
                "{}  {} × {}",
                copy.t("dimensions"),
                rows[0].len(),
                rows.len()
            ));
            ui.label(copy.t(route));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.form.isometric, false, copy.t("orthographic"));
                ui.selectable_value(&mut self.form.isometric, true, copy.t("isometric"));
            });
            if let Some(cell) = map_preview::grid(ui, rows, self.form.selected, self.form.isometric)
            {
                self.form.selected = Some(cell);
            }
            if let Some((x, y)) = self.form.selected {
                if let Some(tile) = rows.get(y).and_then(|row| row.get(x)) {
                    ui.label(format!(
                        "{} {} · {} {} · {}",
                        copy.t("line"),
                        y + 1,
                        copy.t("column"),
                        x + 1,
                        copy.t(tile.key())
                    ));
                }
            }
        }
        ui.weak(copy.t("grid_scope"));
    }
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}
