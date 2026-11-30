use crate::core_host::CoreHost;
use serde_json::{Value, json};
use std::{fs, path::Path, sync::mpsc, thread};
use uuid::Uuid;

pub fn request(
    host: &mut CoreHost,
    op: &str,
    project: Option<&str>,
    revision: Option<&str>,
    params: Value,
) -> Result<Value, String> {
    let mut message = json!({"protocolVersion":"1.1","requestId":Uuid::new_v4().to_string(),"op":op,"params":params});
    if let Some(id) = project {
        message["projectId"] = json!(id);
    }
    if let Some(head) = revision {
        message["expectedRevision"] = json!(head);
    }
    // 慢任务只续等原字节和原请求号，避免重复提交编辑。
    let reply = loop {
        match host.request(&message) {
            Err(error) if error.starts_with("CORE_RESULT_PENDING (") => continue,
            other => break other?,
        }
    };
    if reply["ok"] != true {
        return Err(reply["error"]["code"]
            .as_str()
            .unwrap_or("CORE_ERROR")
            .to_owned());
    }
    Ok(reply["data"].clone())
}

pub enum Action {
    Refresh,
    Create(String),
    Open(String, bool),
    Close,
    Select(String),
    Rename(String),
    Undo,
    Redo,
}

#[derive(Default, Clone)]
pub struct Snapshot {
    pub folders: Vec<String>,
    pub project_id: Option<String>,
    pub name: String,
    pub head: String,
    pub read_only: bool,
    pub documents: Vec<Value>,
    pub selected: Option<Value>,
    pub undo: bool,
    pub redo: bool,
}

impl Snapshot {
    fn refresh(&mut self, host: &mut CoreHost, root: &Path) -> Result<(), String> {
        let mut folders = Vec::new();
        for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                if let Ok(name) = entry.file_name().into_string() {
                    if name.ends_with(".ggproject") {
                        folders.push(name);
                    }
                }
            }
        }
        folders.sort();
        self.folders = folders;
        let Some(id) = self.project_id.as_deref() else {
            return Ok(());
        };
        let info = request(host, "project.read", Some(id), None, json!({}))?;
        self.name = string(&info, "name")?;
        self.head = string(&info, "headRevision")?;
        self.read_only = info["readOnlyReasons"]
            .as_array()
            .is_some_and(|reasons| !reasons.is_empty());
        let mut docs = Vec::new();
        let mut params = json!({"limit":100});
        loop {
            let page = request(host, "document.list", Some(id), None, params.clone())?;
            docs.extend(
                page["documents"]
                    .as_array()
                    .ok_or("CORE_CONTRACT_VIOLATION")?
                    .iter()
                    .cloned(),
            );
            let Some(next) = page["nextAfterId"].as_str() else {
                break;
            };
            // 文档按 ID 升序分页，游标必须前进；工程大小由 Core 的合同控制。
            if params["afterId"]
                .as_str()
                .is_some_and(|previous| next <= previous)
            {
                return Err("CORE_CONTRACT_VIOLATION".into());
            }
            params["afterId"] = json!(next);
        }
        self.documents = docs;
        let prior = self
            .selected
            .as_ref()
            .and_then(|v| v["documentId"].as_str());
        let selected = prior
            .filter(|key| self.documents.iter().any(|d| d["id"] == *key))
            .or(info["rootDocuments"]["defaultSceneId"].as_str());
        self.selected = match selected {
            Some(doc) => Some(request(
                host,
                "document.read",
                Some(id),
                None,
                json!({"documentId":doc}),
            )?),
            None => None,
        };
        let history = request(host, "history.read", Some(id), None, json!({"limit":1}))?;
        self.undo = history["undoCount"].as_u64().unwrap_or(0) > 0;
        self.redo = history["redoCount"].as_u64().unwrap_or(0) > 0;
        Ok(())
    }
    fn apply(&mut self, host: &mut CoreHost, action: Action) -> Result<String, String> {
        let id = self.project_id.as_deref();
        match action {
            Action::Refresh => {}
            Action::Create(name) => {
                let project = Uuid::new_v4().to_string();
                let reply = request(
                    host,
                    "project.create",
                    None,
                    None,
                    json!({"projectId":project,"name":name,
                    "directory":format!("{}.ggproject",project),"settingsId":Uuid::new_v4().to_string(),"defaultSceneId":Uuid::new_v4().to_string()}),
                )?;
                self.project_id = Some(string(&reply, "projectId")?);
            }
            Action::Open(directory, readonly) => {
                let reply = request(
                    host,
                    "project.open",
                    None,
                    None,
                    json!({"directory":directory,"mode":if readonly{"read_only"}else{"read_write"}}),
                )?;
                self.project_id = Some(string(&reply, "projectId")?);
            }
            Action::Close => {
                request(host, "project.close", id, None, json!({}))?;
                *self = Self::default();
            }
            Action::Select(doc) => {
                self.selected = Some(request(
                    host,
                    "document.read",
                    id,
                    None,
                    json!({"documentId":doc}),
                )?);
            }
            Action::Undo | Action::Redo => {
                let op = if matches!(action, Action::Undo) {
                    "history.undo"
                } else {
                    "history.redo"
                };
                request(host, op, id, Some(&self.head), json!({}))?;
            }
            Action::Rename(name) => {
                let doc = self.selected.as_ref().ok_or("未选中文档")?;
                let proposal = request(
                    host,
                    "document.propose",
                    id,
                    Some(&self.head),
                    json!({"operations":[{
                    "kind":"set_field","documentId":doc["documentId"],"path":"/name","value":name}]}),
                )?;
                let validation = request(
                    host,
                    "document.validate",
                    id,
                    None,
                    json!({"proposalId":proposal["proposalId"],"proposalHash":proposal["proposalHash"]}),
                )?;
                let receipt = request(
                    host,
                    "document.commit",
                    id,
                    Some(&self.head),
                    json!({"proposalId":proposal["proposalId"],"validatedHash":validation["validatedHash"]}),
                )?;
                if receipt["durable"] != true {
                    return Err("未收到持久化回执".into());
                }
                return Ok(format!("已保存到修订 {}", string(&receipt, "revision")?));
            }
        }
        Ok(String::new())
    }
}

fn string(value: &Value, key: &str) -> Result<String, String> {
    value[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "CORE_CONTRACT_VIOLATION".into())
}

pub struct Update {
    pub view: Snapshot,
    pub result: Result<String, String>,
    pub available: bool,
    pub refresh_error: Option<String>,
}

pub fn connect(
    bundle: std::path::PathBuf,
    root: std::path::PathBuf,
    ctx: egui::Context,
) -> (
    mpsc::Sender<Action>,
    mpsc::Receiver<Update>,
    thread::JoinHandle<()>,
) {
    let (input, commands) = mpsc::channel();
    let (results, output) = mpsc::channel();
    // 同一后台线程独占 Core。窗口重绘、输入与系统窗口消息无需等待 SQLite。
    let worker = thread::spawn(move || {
        let mut view = Snapshot::default();
        let mut host = match CoreHost::open(&bundle, &root) {
            Ok(host) => host,
            Err(error) => {
                let _ = results.send(Update {
                    view,
                    result: Err(error),
                    available: false,
                    refresh_error: None,
                });
                ctx.request_repaint();
                return;
            }
        };
        for action in commands {
            let result = view.apply(&mut host, action);
            let refresh_error = if result.is_ok() {
                view.refresh(&mut host, &root).err()
            } else {
                None
            };
            if results
                .send(Update {
                    view: view.clone(),
                    result,
                    available: true,
                    refresh_error,
                })
                .is_err()
            {
                break;
            }
            ctx.request_repaint();
        }
        let _ = host.shutdown();
    });
    (input, output, worker)
}
