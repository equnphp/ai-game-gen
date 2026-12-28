//! Android 项目对话的单写入口。界面只能看到提交后的索引，不能直接取得数据库句柄。
pub(crate) mod history;
mod store;
use crate::{core_host::CoreHost, job_store::Result};
use history::{Page, Query, Reading};
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc, thread};
use store::Store;
use uuid::Uuid;
const STORAGE: &str = "DIALOGUE_STORAGE";
const SCOPE: &str = "DIALOGUE_SCOPE";
#[derive(Default)]
pub(crate) struct Index {
    pub first: Option<NewDraft>,
    pub items: BTreeMap<Uuid, Item>,
}
pub(crate) struct NewDraft {
    pub id: Uuid,
    pub rev: i64,
    pub text: String,
}
#[derive(Serialize, Clone, Debug)]
pub(crate) struct Record {
    pub request: Uuid,
    pub session: Uuid,
    pub hash: String,
    pub user: String,
    pub answer: String,
}
pub(crate) struct Item {
    pub project: Uuid,
    pub conversation: Uuid,
    pub name: String,
    pub shell: bool,
    pub version: i64,
    pub modified: i64,
    pub draft: String,
    pub first: String,
    pub queue: Vec<(Uuid, String)>,
    pub recent: Vec<Record>,
}
#[derive(Serialize, Clone, Debug)]
pub(crate) enum Change {
    First { id: Uuid, text: String },
    Create { draft: Uuid, title: String },
    Bind { name: String },
    Next(String),
    Record(Record),
    Enqueue(String),
    Remove { item: Uuid, edit: bool },
}
#[derive(Serialize, Clone, Debug)]
pub(crate) struct Command {
    pub op: Uuid,
    pub project: Option<Uuid>,
    pub conversation: Option<Uuid>,
    pub version: i64,
    pub change: Change,
}
impl Command {
    pub fn new(index: &Index, project: Option<Uuid>, change: Change) -> Result<Self> {
        let (project, conversation, version) = match &change {
            Change::First { id, .. } => {
                if index.first.as_ref().is_some_and(|d| d.id != *id) {
                    return Err(SCOPE.into());
                }
                (None, None, index.first.as_ref().map_or(0, |d| d.rev))
            }
            Change::Create { draft, .. } => {
                let first = index
                    .first
                    .as_ref()
                    .filter(|d| d.id == *draft)
                    .ok_or(SCOPE)?;
                (Some(Uuid::new_v4()), Some(Uuid::new_v4()), first.rev)
            }
            Change::Bind { .. } => (Some(project.ok_or(SCOPE)?), Some(Uuid::new_v4()), 0),
            _ => {
                let record = index.items.get(&project.ok_or(SCOPE)?).ok_or(SCOPE)?;
                (
                    Some(record.project),
                    Some(record.conversation),
                    record.version,
                )
            }
        };
        Ok(Self {
            op: Uuid::new_v4(),
            project,
            conversation,
            version,
            change,
        })
    }
}
enum Work {
    Write(Command),
    Read(Query, mpsc::Sender<Result<Page>>),
}
pub(crate) struct Client {
    input: Option<mpsc::SyncSender<Work>>,
    reading: Option<Reading>,
    pub page: Option<Page>,
    pub page_error: bool,
    updates: mpsc::Receiver<Result<Index>>,
    worker: Option<thread::JoinHandle<()>>,
    pub active: Option<Command>,
    pub index: Index,
    pub error: Option<String>,
    pub loaded: bool,
}
impl Client {
    pub fn start(ctx: egui::Context, projects: PathBuf) -> Self {
        // getNoBackupFilesDir 只取应用 Context 路径，不连接模型或启动 Binder 服务。
        let root = crate::android_entry::opencode_host().and_then(|host| host.scope_root());
        let (input, commands) = mpsc::sync_channel::<Work>(1);
        let (results, updates) = mpsc::channel();
        let worker = thread::spawn(move || {
            let open = || -> Result<_> {
                let dir = root?;
                let core = CoreHost::open_installed(&projects)?;
                let store = Store::open(&core, &dir, false)?;
                let index = store
                    .as_ref()
                    .map(Store::load)
                    .transpose()?
                    .unwrap_or_default();
                Ok((dir, core, store, index))
            };
            let (dir, core, mut store, index) = match open() {
                Ok(parts) => parts,
                Err(e) => {
                    let _ = results.send(Err(e));
                    ctx.request_repaint();
                    return;
                }
            };
            if results.send(Ok(index)).is_err() {
                return;
            }
            ctx.request_repaint();
            for job in commands {
                let cmd = match job {
                    Work::Write(cmd) => cmd,
                    Work::Read(key, tx) => {
                        // 查询没有建库、创建会话或打开工程的副作用。
                        let page = store
                            .as_ref()
                            .ok_or_else(|| STORAGE.to_owned())
                            .and_then(|db| db.history(key));
                        let _ = tx.send(page);
                        ctx.request_repaint();
                        continue;
                    }
                };
                let result = (|| -> Result<_> {
                    if store.is_none() {
                        store = Store::open(&core, &dir, true)?;
                    }
                    let db = store.as_ref().ok_or(STORAGE)?;
                    db.apply(&cmd)?;
                    db.load()
                })();
                if results.send(result).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            input: Some(input),
            reading: None,
            page: None,
            page_error: false,
            updates,
            worker: Some(worker),
            active: None,
            index: Index::default(),
            error: None,
            loaded: false,
        }
    }
    pub fn idle(&self) -> bool {
        self.loaded && self.reading.is_none() && self.active.is_none() && self.error.is_none()
    }
    pub fn submit(&mut self, project: Option<Uuid>, change: Change) -> bool {
        if !self.idle() {
            return false;
        }
        let command = Command::new(&self.index, project, change);
        match command {
            Ok(cmd)
                if self
                    .input
                    .as_ref()
                    .is_some_and(|tx| tx.try_send(Work::Write(cmd.clone())).is_ok()) =>
            {
                self.active = Some(cmd);
                true
            }
            Ok(_) => {
                self.error = Some(STORAGE.into());
                false
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
    pub fn poll(&mut self) -> Option<Option<Command>> {
        self.poll_page();
        match self.updates.try_recv() {
            Ok(Ok(data)) => {
                self.loaded = true;
                self.index = data;
                self.error = None;
                Some(self.active.take())
            }
            Ok(Err(e)) => {
                self.error = Some(e);
                None
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.error.get_or_insert_with(|| STORAGE.into());
                None
            }
            _ => None,
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        drop(self.input.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
