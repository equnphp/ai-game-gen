use crate::{
    map_adoption::{AdoptionState, Observation},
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
#[path = "map_walk.rs"]
pub(crate) mod map_walk;
pub(crate) use review::ICONS;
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

struct Inspection {
    scope: Scope,
    token: String,
    head: String,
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
    center_preview: bool,
    walking: Option<map_walk::Play>,
    terrain_reply: Option<Receiver<Result<crate::map_adoption::playback::Terrain, String>>>,
    job: Option<Receiver<Result<Reply, String>>>,
    readable: bool,
    error: Option<(&'static str, String)>,
    operation: &'static str,
    focus_cell: Option<(usize, usize)>,
    focus_binding: Option<usize>,
    details: bool,
    legend_open: bool,
    language_menu: bool,
    confirm: bool,
    icons: Vec<egui::TextureHandle>,
    inspection: Option<Inspection>,
    receipt: Option<(String, String)>,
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
            center_preview:false,
            walking: None,
            terrain_reply: None,
            clean: form.clone(),
            form,
            token: None,
            job: None,
            readable: false,
            error: None,
            operation: "load_failed",
            focus_cell: None,
            focus_binding: None,
            details: false,
            legend_open: false,
            language_menu: false,
            confirm: false,
            icons: Vec::new(),
            inspection: None,
            receipt: None,
        };
        workspace.dispatch(Read::Latest, ctx);
        workspace
    }
    fn dirty(&self) -> bool {
        self.form != self.clean
    }
    pub fn blocks_close(&self) -> bool {
        self.job.is_some() || self.terrain_reply.is_some() || self.dirty()
    }

    fn saved_token(&self) -> Option<&str> {
        if self.readable && self.job.is_none() && !self.dirty() {
            self.token.as_deref()
        } else {
            None
        }
    }

    pub fn invalidate_inspection(&mut self) {
        self.inspection = None;
    }

    pub fn record_adoption(&mut self, message: &str) {
        self.receipt = self
            .saved_token()
            .map(|token| (token.to_owned(), message.to_owned()));
    }

    pub fn take_inspection(
        &mut self,
        project: Option<&str>,
        branch: Option<&str>,
        head: &str,
    ) -> Option<(Scope, String)> {
        let token = self.saved_token()?;
        if head.is_empty()
            || project != Some(self.scope.project.as_str())
            || branch != Some(self.scope.branch.as_str())
            || self.inspection_matches(token, head)
        {
            return None;
        }
        // 按已保存版本与工程头去重；失败后也只响应显式重试或新的身份。
        let token = token.to_owned();
        self.inspection = Some(Inspection {
            scope: self.scope.clone(),
            token: token.clone(),
            head: head.to_owned(),
        });
        Some((self.scope.clone(), token))
    }

    fn inspection_matches(&self, token: &str, head: &str) -> bool {
        self.inspection.as_ref().is_some_and(|sent| {
            sent.scope == self.scope && sent.token == token && sent.head == head
        })
    }

    pub fn finish_inspection(&mut self, observation: &Observation, head: &str) {
        // Core 可在同一次查询中读到新 head。已核对该 head 时无需重复读取。
        if let Some(sent) = &mut self.inspection
            && observation.scope == sent.scope
            && observation.token == sent.token
            && observation.head == head
        {
            sent.head = head.to_owned();
        }
    }

    fn adoption_state<'a>(
        &self,
        head: &str,
        observation: Option<&'a Observation>,
    ) -> Option<&'a AdoptionState> {
        let token = self.saved_token()?;
        let observation = observation?;
        (self.inspection_matches(token, head)
            && observation.scope == self.scope
            && observation.token == token
            && observation.head == head)
            .then_some(&observation.state)
    }

    // 读取结束前用户可能换稿。仅当前作用域与回执完全相同才接纳结果，不降级成草稿试玩。
    fn receive_terrain(&mut self, current: Option<&Observation>) {
        let Some(rx) = self.terrain_reply.as_ref() else { return };
        let result = match rx.try_recv() {
            Ok(data) => data,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("MAP_PREVIEW_DISCONNECTED".into()),
        };
        self.terrain_reply = None;
        let loaded = result.and_then(|terrain| {
            if current != Some(&terrain.source) { return Err("MAP_PREVIEW_CHANGED".into()); }
            map_walk::Play::start(&self.parsed, self.form.isometric, &self.scope.draft, Some(terrain))
                .ok_or_else(|| "MAP_PREVIEW_INVALID".into())
        });
        match loaded {
            Ok(play) => { self.error = None; self.walking = Some(play); }
            Err(e) => { self.error = Some(("load_failed", e)); self.refresh_requested = true; }
        }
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
        self.terrain_reply = None;
        self.walking = None;
        self.clean = draft.clone();
        self.form = draft;
        self.token = token;
        self.parsed = Preview::read(&self.form);
        self.error = None;
        self.focus_cell = None;
        self.focus_binding = None;
        self.confirm = false;
        self.receipt = None;
        self.invalidate_inspection();
    }
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}
