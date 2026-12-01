use crate::{
    map_draft_store::{Scope, Store},
    text_map::{Draft, Preview},
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
};
use uuid::Uuid;

#[path = "map_review.rs"]
mod review;
pub use review::{MapContext, ReviewIntent, install_fonts};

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
    details: bool,
    legend_open: bool,
    language_menu: bool,
    confirm: bool,
    icons: Vec<egui::TextureHandle>,
    requested_adoption: Option<(String, String)>,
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
            details: false,
            legend_open: false,
            language_menu: false,
            confirm: false,
            icons: Vec::new(),
            requested_adoption: None,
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
        self.confirm = false;
    }
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}
