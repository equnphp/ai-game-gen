use gamegen_editor_native::{core_host::CoreHost, request};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::mpsc, thread};
use uuid::Uuid;

pub enum Action {
    #[cfg(gg_android_fps)]
    RangePreview(mpsc::Sender<Result<crate::viewport::fps::Level,String>>),
    #[cfg(gg_android_fps)]
    RangeTrial(crate::range_adoption::Candidate, mpsc::Sender<Result<crate::viewport::fps::Level,String>>),
    #[cfg(target_os="android")]
    InspectRange(crate::range_adoption::Candidate),
    #[cfg(target_os="android")]
    AdoptModel(crate::asset3d::review::Submission),
    #[cfg(target_os="android")]
    CheckModel(crate::asset3d::review::Submission),
    #[cfg(target_os="android")]
    SceneModel(crate::asset3d::placement::Plan,bool),
    #[cfg(target_os="android")]
    ReadModel {
        project: String,
        head: String,
        entry: crate::asset3d::library::Entry,
        reply: mpsc::Sender<Result<crate::asset3d::Model,String>>,
    },
    #[cfg(target_os="android")]
    AdoptRange(Uuid),
    #[cfg(all(windows, target_arch = "x86_64"))]
    H5(crate::h5_panel::Command),
    /// Android：以当前修订固定快照并启动 APK 导出作业；进度事件由窗口线程接收。
    #[cfg(target_os = "android")]
    Apk(std::sync::mpsc::Sender<crate::apk_export::view::Event>),
    /// Android：重新读取 APK 目标页的本机事实（目标文档、签名身份与安装代次）。
    #[cfg(target_os = "android")]
    ApkFacts,
    /// Android：作业登记前失败时释放已固定的快照 consumer。
    #[cfg(target_os = "android")]
    ApkRelease(String),
    /// Android：由 Core 会话核对原作业的完整发布状态，结果页收到确认后再调用系统。
    #[cfg(target_os = "android")]
    ApkAuthorizeOpen {
        scope: ApkJobScope,
        job: String,
        result: mpsc::Sender<Result<(), String>>,
    },
    Versions(crate::versions::Page),
    CompareVersion {
        project: String,
        head: String,
        document: String,
        snapshot: String,
        comparison: Option<String>,
    },
    RestoreVersion {
        project: String,
        head: String,
        snapshot: String,
        id: Uuid,
    },
    MoreProjects,
    ExportCatalog,
    GraphCatalog,
    WriteDocument {
        project: String,
        revision: String,
        target: String,
        operations: Vec<Value>,
        request_id: Uuid,
    },
    Assets,
    ImportAssets {
        project: String,
        head: String,
        files: Vec<std::path::PathBuf>,
        request_id: Uuid,
    },
    EditAsset {
        project: String,
        head: String,
        asset: String,
        version: String,
        name: String,
        path: String,
        tags: Vec<String>,
        favorite: bool,
        request_id: Uuid,
    },
    Refresh,
    Create(String, AuthoringMode),
    #[cfg(target_os="android")]
    CreateReserved(String, AuthoringMode, [Uuid; 4]),
    Open(String, bool),
    Close,
    Select(String),
    Rename(String),
    Undo,
    Redo,
    PlayMap {
        source: crate::map_adoption::Observation,
        reply: mpsc::Sender<Result<crate::map_adoption::playback::Terrain, String>>,
    },
    InspectMap {
        scope: crate::map_draft_store::Scope,
        token: String,
    },
    AdoptMap {
        scope: crate::map_draft_store::Scope,
        draft: crate::text_map::Draft,
    },
}

#[cfg(target_os = "android")]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ApkJobScope {
    project: String,
    branch: String,
    directory: String,
}

/// 新建工程时由用户确认的游戏空间；对话给出的建议只用于预选。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuthoringMode {
    #[default]
    Flat,
    Isometric,
    ThreeDimensional,
}

impl AuthoringMode {
    pub const ALL: [Self; 3] = [Self::Flat, Self::Isometric, Self::ThreeDimensional];

    pub fn index(self) -> usize {
        match self {
            Self::Flat => 0,
            Self::Isometric => 1,
            Self::ThreeDimensional => 2,
        }
    }

    /// 与 Core 的 authoringMode 取值一致。
    pub fn key(self) -> &'static str {
        match self {
            Self::Flat => "2d",
            Self::Isometric => "2.5d",
            Self::ThreeDimensional => "3d",
        }
    }
}

/// Core 对某种游戏空间能否新建的如实回答。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModeCapability {
    pub available: bool,
    pub reason_codes: Vec<String>,
}

#[derive(Clone)]
pub struct ProjectCard {
    // Android 列表只按 Core 返回的真实项目 ID 匹配草稿，同名目录不能串用消息。
    #[cfg(target_os = "android")]
    pub project_id: Option<String>,
    pub directory: String,
    pub title: String,
    pub revision: Option<String>,
    pub issue: Option<String>,
    pub modified: Option<std::time::SystemTime>,
}
#[derive(Default, Clone)]
pub struct Snapshot {
    pub history: crate::versions::History,
    pub version_diff: Option<Value>,
    pub restore_receipt: Option<(Uuid, String)>,
    pub graph_nodes: std::sync::Arc<Vec<Value>>,
    pub document_receipt: Option<(Uuid, String)>,
    /// APK 发布页的本机事实；非 Android 平台保持默认空值。
    pub apk: crate::apk_export::view::Facts,
    desired_selection: Option<String>,
    pub exports: Option<std::sync::Arc<crate::export_panel::Catalog>>,
    pub(crate) directory: String,
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) h5: crate::h5_panel::State,
    pub assets: Option<std::sync::Arc<Vec<Value>>>,
    pub asset_receipt: Option<(Uuid, String)>,
    /// 完成回执和两次版本核对后，才向 UI 提供从项目读出的 GLB。
    #[cfg(target_os="android")]
    pub scene_assets: crate::asset3d::stage::Assets,
    #[cfg(target_os="android")]
    pub scene_model_receipt:Option<(crate::asset3d::placement::Plan,Result<String,String>,bool)>,
    #[cfg(target_os="android")]
    pub model_readback: Option<(Uuid, String, std::sync::Arc<crate::asset3d::Model>)>,
    folders: Vec<String>,
    pub projects: Vec<ProjectCard>,
    pub more_projects: bool,
    pub project_id: Option<String>,
    pub isometric: bool,
    #[cfg(target_os="android")]
    pub root_identity: Option<(Uuid, Uuid)>,
    pub branch_id: Option<String>,
    pub name: String,
    pub head: String,
    pub read_only: bool,
    pub documents: Vec<Value>,
    pub selected: Option<Value>,
    pub undo: bool,
    pub redo: bool,
    #[cfg(target_os="android")]
    pub range_context: Option<(String,String)>,
    #[cfg(target_os="android")]
    pub actor_settings: Option<Value>,
    #[cfg(gg_android_fps)]
    pub fps_flow_rules: Option<Value>,
    #[cfg(gg_android_fps)]
    pub fps_blank: bool,
    #[cfg(target_os="android")]
    pub adventure_terrain:Option<std::sync::Arc<crate::motion_snapshot::Atlas>>,
    #[cfg(target_os="android")]
    pub range_review: Option<crate::range_adoption::Review>,
    pub map_registry: bool,
    pub map_observation: Option<crate::map_adoption::Observation>,
    /// None 表示当前 Core 没有回答新建能力查询；此时只允许沿旧入口新建 2D 工程。
    pub create_modes: Option<[ModeCapability; 3]>,
}

fn create_capabilities(reply: &Value) -> [ModeCapability; 3] {
    let mut modes = std::array::from_fn(|_| ModeCapability::default());
    for (index, mode) in AuthoringMode::ALL.into_iter().enumerate() {
        if let Some(entry) = reply["modes"].get(mode.key()) {
            modes[index] = ModeCapability {
                available: entry["available"] == true,
                reason_codes: entry["reasonCodes"]
                    .as_array()
                    .map(|codes| {
                        codes
                            .iter()
                            .filter_map(|code| code.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
            };
        }
    }
    modes
}

impl Snapshot {
    fn refresh(&mut self, host: &mut CoreHost, root: &Path) -> Result<(), String> {
        let Some(id) = self.project_id.as_deref() else {
            let mut folders = Vec::new();
            for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if entry.file_type().map_err(|e| e.to_string())?.is_dir()
                    && let Ok(name) = entry.file_name().into_string()
                    && name.ends_with(".ggproject")
                {
                    folders.push(name);
                }
            }
            folders.sort();
            if self.folders != folders {
                self.projects.clear();
                self.folders = folders;
            }
            if self.projects.is_empty() {
                self.more(host, root);
            }
            if self.create_modes.is_none() {
                // 只读查询。旧版 Core 不认识该操作时保持未知，新建页据此只开放旧的 2D 入口。
                if let Ok(reply) = request(host, "project.create.capabilities", None, None, json!({})) {
                    self.create_modes = Some(create_capabilities(&reply));
                }
            }
            return Ok(());
        };
        let info = request(host, "project.read", Some(id), None, json!({}))?;
        self.name = string(&info, "name")?;
        self.isometric = info["authoringMode"] == "2.5d";
        #[cfg(target_os="android")]
        {
            let roots = &info["rootDocuments"];
            let id = |k: &str| roots[k].as_str().and_then(|s| Uuid::parse_str(s).ok());
            self.root_identity = id("settingsId").zip(id("defaultSceneId"));
        }
        let next_head = string(&info, "headRevision")?;
        if self.head!=next_head {self.assets=None;}
        self.head=next_head;
        self.map_registry = crate::map_adoption::supports_catalog(&info["schemaCatalogHash"])
            && info["formatVersion"] == 2
            && crate::map_adoption::check_catalog(host, id, &info["schemaCatalogHash"]).is_ok();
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
        #[cfg(target_os="android")]
        {
            // 只引用 Core 已提交的同修订快照。不向模型外发文档正文或资源。
            self.range_context=None;
            self.actor_settings=None;
            #[cfg(gg_android_fps)]
            { self.fps_flow_rules = None; self.fps_blank=false; }
            self.adventure_terrain=None;
            if let Some(catalog)=info["schemaCatalogHash"].as_str() {
                let mut query=json!({"limit":100});
                loop {
                    let Ok(page)=request(host,"snapshot.list",Some(id),None,query.clone()) else {break};
                    if let Some(row)=page["snapshots"].as_array().and_then(|items|items.iter()
                        .find(|row|row["revision"]==self.head))
                        && let Some(hash)=row["manifestHash"].as_str(){
                        self.range_context=Some((hash.to_owned(),catalog.to_owned()));
                        #[cfg(gg_android_fps)]
                        if !self.read_only && !docs.iter().any(|v|v["kind"]=="scene3d.fps_rules")
                            && let Some(scene)=docs.iter().find(|v|v["kind"]=="scene3d" && v["id"]==info["rootDocuments"]["defaultSceneId"])
                            && let Ok(v)=request(host,"document.read",Some(id),None,json!({"snapshotId":row["snapshotId"],"documentId":scene["id"]})){
                            // 空白入口仅对无对象、无资源的入口场景显示。采用时再核对实时修订。
                            self.fps_blank=v["contentHash"]==scene["contentHash"] && v["schemaVersion"]==1
                                && v["body"]["objects"]==json!([]) && v["body"]["resources"]==json!([]);
                        }
                        // 只用同快照的角色设置判定重复提案。不向模型发送这些字段，也不复用旧版采用回执。
                        if let Some(rule)=docs.iter().find(|d|d["kind"]=="scene3d.fps_rules")
                            && let Ok(v)=request(host,"document.read",Some(id),None,
                                json!({"snapshotId":row["snapshotId"],"documentId":rule["id"]}))
                            && v["contentHash"]==rule["contentHash"] && v["kind"]==rule["kind"]
                            && v["schemaVersion"]==rule["schemaVersion"] {
                            // 工作流只展示本机同快照的规则，绝不把它拼进外发正文。
                            #[cfg(gg_android_fps)]
                            { self.fps_flow_rules = Some(v["body"].clone()); }
                            let combat=&v["body"]["combat"];
                            if rule["schemaVersion"]==5 && combat["actor"].is_object(){
                                self.actor_settings=Some(json!({"outfit":combat["enemy"]["outfit"],"actor":combat["actor"]}));
                            }
                        }
                        // 仅展示已核对同版本且适合冒险的静态区域。预览租约在工作线程内取得和释放。
                        if catalog==crate::map_adoption::MOTION_CATALOG
                            &&let Some(entry)=docs.iter().find(|d|d["kind"]=="motion.space").and_then(|d|d["id"].as_str()){
                            let selected=json!({"projectId":id,"branchId":self.branch_id,"snapshotId":row["snapshotId"],
                                "headRevision":self.head,"manifestHash":hash,"schemaCatalogHash":catalog});
                            if let Ok(map)=crate::motion_snapshot::read_preview(host,&selected,entry)
                                && let Ok(atlas)=crate::motion_snapshot::Atlas::from_core(&map){
                                self.adventure_terrain=Some(std::sync::Arc::new(atlas))
                            }
                        }
                        break;
                    }
                    let Some(next)=page["nextAfterId"].as_str() else {break};
                    if next<=query["afterId"].as_str().unwrap_or_default(){break}
                    query["afterId"]=json!(next);
                }
            }
        }
        self.documents = docs;
        let prior = self
            .selected
            .as_ref()
            .and_then(|v| v["documentId"].as_str());
        let desired = self.desired_selection.clone();
        let selected = desired
            .as_deref()
            .or(prior)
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
        self.desired_selection = None;
        #[cfg(target_os="android")]
        self.scene_assets.reload(host,id,&self.head,self.selected.as_ref());
        let history = request(host, "history.read", Some(id), None, json!({"limit":1}))?;
        self.undo = history["undoCount"].as_u64().unwrap_or(0) > 0;
        self.redo = history["redoCount"].as_u64().unwrap_or(0) > 0;
        Ok(())
    }
    fn more(&mut self, host: &CoreHost, root: &Path) {
        // 只读会话按批释放，坏工程保留可定位的目录名，其余工程仍可浏览。
        for directory in self.folders.iter().skip(self.projects.len()).take(24) {
            let metadata = (|| -> Result<(String, String, String), String> {
                let mut reader = host.sibling(root)?;
                let opened = request(
                    &mut reader,
                    "project.open",
                    None,
                    None,
                    json!({"directory":directory,"mode":"read_only"}),
                )?;
                let id = string(&opened, "projectId")?;
                let info = request(&mut reader, "project.read", Some(&id), None, json!({}))?;
                reader.shutdown()?;
                Ok((id, string(&info, "name")?, string(&info, "headRevision")?))
            })();
            let (_project, title, revision, issue) = match metadata {
                Ok((id, title, rev)) => (Some(id), title, Some(rev), None),
                Err(e) => (None, directory.clone(), None, Some(e)),
            };
            self.projects.push(ProjectCard {
                #[cfg(target_os = "android")]
                project_id: _project,
                directory: directory.clone(),
                title,
                revision,
                issue,
                // WAL 中尚未 checkpoint 的作者修订也参与本机最近修改排序。
                modified: ["project.sqlite", "project.sqlite-wal"]
                    .iter()
                    .filter_map(|name| fs::symlink_metadata(root.join(directory).join(name)).ok())
                    .filter(|file| file.is_file())
                    .filter_map(|file| file.modified().ok())
                    .max(),
            });
        }
        self.more_projects = self.projects.len() < self.folders.len();
    }
    fn create(&mut self, host: &mut CoreHost, name: String, mode: AuthoringMode,
              [project_id, settings, scene, request_id]: [Uuid; 4]) -> Result<(), String> {
        // 用户确认空白场景后才建档；能力未确认的空间不提交创建请求。
        match &self.create_modes {
            Some(modes) if !modes[mode.index()].available => {
                return Err("当前版本无法新建此类型的工程".into());
            }
            None if mode != AuthoringMode::Flat => {
                return Err("当前版本无法新建此类型的工程".into());
            }
            _ => {}
        }
        let project = project_id.to_string();
        let directory = format!("{project}.ggproject");
        let mut params = json!({"projectId":project,"name":name,
            "directory":directory,"settingsId":settings.to_string(),"defaultSceneId":scene.to_string()});
        // 2D 沿用旧请求字节；其他空间才带 authoringMode，交给支持该字段的 Core 处理。
        if mode != AuthoringMode::Flat {
            params["authoringMode"] = json!(mode.key());
        }
        let reply = gamegen_editor_native::request_with_id(host, request_id, "project.create", None, None, params)?;
        if reply["projectId"]!=project || reply["settingsId"]!=settings.to_string() || reply["defaultSceneId"]!=scene.to_string() {
            return Err("CORE_CONTRACT_VIOLATION".into());
        }
        self.directory = directory;
        self.project_id = Some(string(&reply, "projectId")?);
        self.branch_id = Some(string(&reply, "branchId")?);
        Ok(())
    }
    fn apply(
        &mut self,
        host: &mut CoreHost,
        root: &Path,
        action: Action,
        #[cfg(all(windows, target_arch = "x86_64"))] exporter: &mut Option<
            crate::h5_export::ExportWorker,
        >,
    ) -> Result<String, String> {
        let project_id = self.project_id.clone();
        let id = project_id.as_deref();
        match action {
            #[cfg(all(windows, target_arch = "x86_64"))]
            Action::H5(command) => {
                return crate::h5_panel::execute(
                    exporter.as_mut().ok_or("H5_COMPONENT_REQUIRED")?,
                    host,
                    self,
                    command,
                );
            }
            #[cfg(gg_android_fps)]
            Action::RangeTrial(c,reply) => {
                // 校验和构建都在 Core 线程完成。草稿没有发布或导出凭据，也没有快照释放义务。
                self.range_review = None;
                let value = c.inspect(host,self,root).and_then(|review|{
                    let level=crate::viewport::fps::trial(host, id.ok_or("PROJECT_REQUIRED")?,&review)?;
                    self.range_review=Some(review);
                    Ok(level)
                });
                let _=reply.send(value);
                return Ok(String::new())
            }
            #[cfg(gg_android_fps)]
            Action::RangePreview(reply) => {
                let value=crate::viewport::fps::capture(host,self);
                if let Err(mpsc::SendError(Ok(level)))=reply.send(value) {
                    request(host,"snapshot.release",id,None,json!({"consumerId":level.consumer}))?;
                }
                return Ok(String::new())
            }
            Action::Versions(page) => {
                self.history
                    .load(host, id.ok_or("PROJECT_REQUIRED")?, page)?;
                self.version_diff = None;
                return Ok(String::new());
            }
            Action::CompareVersion {
                project,
                head,
                document,
                snapshot,
                comparison,
            } => {
                if id != Some(&project) {
                    return Err("PROJECT_CHANGED".into());
                }
                self.version_diff = Some(crate::versions::difference(
                    host,
                    &project,
                    &head,
                    &document,
                    &snapshot,
                    comparison.as_deref(),
                )?);
                return Ok(String::new());
            }
            Action::RestoreVersion {
                project,
                head,
                snapshot,
                id: request_id,
            } => {
                if self.read_only || id != Some(&project) {
                    return Err("WRITE_UNAVAILABLE".into());
                }
                let revision =
                    crate::versions::restore(host, &project, &head, &snapshot, request_id)?;
                self.restore_receipt = Some((request_id, revision));
                self.version_diff = None;
            }
            #[cfg(target_os = "android")]
            Action::SceneModel(plan,reconcile)=>{
                use crate::asset3d::placement;
                // 查询只认上一次未确认的提交。登记与放置各一次，不能绕过待核对状态。
                let pending=self.scene_model_receipt.as_ref().filter(|s|s.2);
                if id!=Some(plan.project.as_str()) {return Err("PROJECT_CHANGED".into())}
                let result=if reconcile {
                    let last=pending.filter(|s|s.0.request==plan.request).ok_or("MODEL_NO_PENDING_COMMIT")?;
                    placement::recover(host,&last.0)
                }else{
                    if pending.is_some(){return Err("MODEL_CHECK_REQUIRED".into())}
                    if self.read_only || self.head!=plan.head || self.selected.as_ref().is_none_or(|d|d["documentId"]!=plan.document)
                        || self.documents.iter().any(|d|d["kind"]=="scene3d.fps_rules"){
                        return Err("MODEL_SCENE_UNAVAILABLE".into())
                    }
                    placement::apply(host,&plan)
                };
                let unknown=result.as_ref().is_err_and(|e|reconcile || e.starts_with("MODEL_COMMIT_OUTCOME_UNKNOWN") || e.starts_with("MODEL_COMMIT_VERIFY_UNKNOWN"));
                self.scene_model_receipt=Some((plan,result,unknown));
                return Ok(String::new())
            }
            #[cfg(target_os="android")]
            Action::ReadModel {project,head,entry,reply} => {
                // 只读入口走工程线程，不改变对话回执、当前选区和撤销历史。
                let result=if id==Some(project.as_str()) && self.head==head {
                    entry.read(host,&project,&head)
                }else{Err("PROJECT_CHANGED".into())};
                let _=reply.send(result);
                return Ok(String::new())
            }
            #[cfg(target_os = "android")]
            Action::CheckModel(s) => {
                if id!=Some(s.project.as_str()) {return Err("PROJECT_REQUIRED".into())}
                let revision=crate::asset3d::adopt::recover(host,&s.project,s.asset,s.id,&s.model)?;
                self.model_readback=Some((s.id,self.head.clone(),s.read_current(host)?));
                self.asset_receipt=Some((s.id,revision));
                return Ok(String::new());
            }
            #[cfg(target_os="android")]
            Action::AdoptModel(s) => {
                // 资源只进入锚定的工程版本。模型不决定文件名、写入路径或授权范围。
                if !s.current(self){return Err("REVISION_CONFLICT".into())}
                let revision=crate::asset3d::adopt::adopt(host,&s.project,&s.head,s.asset,s.id,&s.model)?;
                self.model_readback=Some((s.id,revision.clone(),s.read_current(host)?));
                self.asset_receipt=Some((s.id,revision));
                self.assets=None;
            }
            #[cfg(target_os="android")]
            Action::InspectRange(c) => {
                self.range_review=None;
                self.range_review=Some(c.inspect(host,self,root)?);
            }
            #[cfg(target_os="android")]
            Action::AdoptRange(start) => {
                let review=self.range_review.take().filter(|r|r.candidate.start==start).ok_or("PROPOSAL_EXPIRED")?;
                review.adopt(host,self)?;
                self.desired_selection=Some(review.scene);
            }
            #[cfg(target_os="android")]
            Action::ApkFacts => {
                self.apk = crate::apk_export::runner::collect_facts(host, id.ok_or("PROJECT_REQUIRED")?, &self.documents);
                return Ok(String::new());
            }
            #[cfg(target_os = "android")]
            Action::ApkRelease(consumer) => {
                request(host, "snapshot.release", id, None, json!({"consumerId": consumer}))?;
                return Ok(String::new());
            }
            #[cfg(target_os = "android")]
            Action::ApkAuthorizeOpen { scope, job, result } => {
                let checked = if self.apk_job_scope().as_ref() == Some(&scope) {
                    crate::apk_export::jobs::ApkJobs::validate_published_job(
                        host, root, &scope.project, &scope.branch, &scope.directory, &job,
                    )
                } else {
                    Err("SAF_JOB_SCOPE_MISMATCH".into())
                };
                let _ = result.send(checked);
                return Ok(String::new());
            }
            #[cfg(target_os = "android")]
            Action::Apk(events) => {
                let project = id.ok_or("PROJECT_REQUIRED")?;
                if self.read_only {
                    return Err("WRITE_UNAVAILABLE".into());
                }
                let branch = self.branch_id.clone().ok_or("PROJECT_REQUIRED")?;
                let (doc, version, _) = self.apk.target.clone().ok_or("APK_TARGET_NOT_CONFIGURED")?;
                // 预检后目标文档若被改动，要求按新内容重新预检，不把旧表单混进新快照。
                let current = request(host, "document.read", Some(project), None, json!({"documentId":doc}))?;
                if current["versionId"] != version || current["body"]["target"] != "apk" {
                    return Err("APK_TARGET_CHANGED".into());
                }
                let export = crate::apk_export::worker::ExportDocument {
                    id: doc,
                    version_id: version,
                    bytes: serde_json::to_vec(&current["body"]).map_err(|error| error.to_string())?,
                    body: current["body"].clone(),
                };
                crate::apk_export::runner::start(
                    host, root, project, &branch, &self.directory, &self.head, export, events,
                )?;
                return Ok(String::new());
            }
            Action::MoreProjects => {
                if id.is_none() {
                    self.more(host, root);
                }
                return Ok(String::new());
            }
            Action::ExportCatalog => {
                self.exports = None;
                self.refresh(host, root)?;
                let catalog = crate::export_panel::Catalog::load(host, self)?;
                self.exports = Some(std::sync::Arc::new(catalog));
                #[cfg(all(windows, target_arch = "x86_64"))]
                crate::h5_panel::inspect(exporter, host, root, self);
                // Android 发布页同时固定 APK 目标、签名身份与安装代次；耗时核验在 Core 线程一次完成。
                #[cfg(target_os = "android")]
                {
                    self.apk = crate::apk_export::runner::collect_facts(host, id.ok_or("PROJECT_REQUIRED")?, &self.documents);
                }
                return Ok(String::new());
            }
            Action::GraphCatalog => {
                self.graph_nodes = Default::default();
                self.graph_nodes = std::sync::Arc::new(crate::graph_catalog::nodes(
                    host,
                    id.ok_or("PROJECT_REQUIRED")?,
                )?);
                return Ok(String::new());
            }
            Action::WriteDocument {
                project,
                revision,
                target,
                operations,
                request_id,
            } => {
                if self.read_only || id != Some(&project) {
                    return Err("WRITE_UNAVAILABLE".into());
                }
                let saved = if let Some(rev) =
                    crate::author_transaction::lookup(host, &project, request_id)?
                {
                    rev
                } else {
                    crate::author_transaction::commit(
                        host,
                        &project,
                        &revision,
                        request_id,
                        json!({"operations":operations}),
                    )?
                };
                self.document_receipt = Some((request_id, saved));
                // 持久提交完成后，读回失败单独报告，下一次刷新仍定位原文档。
                self.desired_selection = Some(target);
            }
            Action::Assets => {
                self.assets = None;
                let entries = crate::asset_library::browse(
                    host,
                    root,
                    &self.directory,
                    id.ok_or("PROJECT_REQUIRED")?,
                    self.branch_id.as_deref().ok_or("BRANCH_REQUIRED")?,
                )?;
                self.assets = Some(std::sync::Arc::new(entries));
                return Ok(String::new());
            }
            Action::ImportAssets {
                project,
                head,
                files,
                request_id,
            } => {
                if self.read_only || id != Some(&project) {
                    return Err("WRITE_UNAVAILABLE".into());
                }
                let revision =
                    crate::asset_library::import(host, &project, &head, &files, request_id)?;
                self.asset_receipt = Some((request_id, revision));
                self.assets = None;
            }
            Action::EditAsset {
                project,
                head,
                asset,
                version,
                name,
                path,
                tags,
                favorite,
                request_id,
            } => {
                if self.read_only || id != Some(&project) {
                    return Err("WRITE_UNAVAILABLE".into());
                }
                let revision = if let Some(saved) =
                    crate::author_transaction::lookup(host, &project, request_id)?
                {
                    saved
                } else {
                    let current = request(host, "asset.read", id, None, json!({"assetId":asset}))?;
                    if current["versionId"] != version {
                        return Err("VERSION_MISMATCH".into());
                    }
                    let mut meta = current["metadata"].clone();
                    meta["name"] = json!(name);
                    meta["logicalPath"] = json!(path);
                    meta["tags"] = json!(tags);
                    meta["favorite"] = json!(favorite);
                    let params = json!({"operations":[{"kind":"set_asset_metadata","assetId":asset,"expectedVersionId":version,"metadata":meta}]});
                    crate::author_transaction::commit(host, &project, &head, request_id, params)?
                };
                self.asset_receipt = Some((request_id, revision));
                self.assets = None;
            }
            Action::Refresh => {
                if id.is_none() {
                    self.projects.clear();
                }
                self.map_observation = None;
            }
            Action::PlayMap { source, reply } => {
                // 每次点按固定一份当前工程头，在工作线程读取和释放，窗口不持有 Core 句柄。
                let result = if self.map_observation.as_ref() == Some(&source)
                    && id == Some(&source.scope.project)
                    && self.branch_id.as_ref() == Some(&source.scope.branch)
                    && source.head == self.head && !self.read_only && self.map_registry
                {
                    crate::map_adoption::playback::capture(host, root, &source, &self.documents)
                } else { Err("MAP_PREVIEW_CHANGED".to_owned()) };
                let _ = reply.send(result);
                return Ok(String::new());
            }
            Action::InspectMap { scope, token } => {
                use crate::map_adoption::{AdoptionState, Observation};
                let result = (|| {
                    if self.project_id.as_ref() != Some(&scope.project)
                        || self.branch_id.as_ref() != Some(&scope.branch)
                    {
                        return Err("草稿所属工程或分支已变化".to_owned());
                    }
                    // 在一次后台查询内读取当前文档清单，最后核对 head，防止分页期间跨修订。
                    self.refresh(host, root)?;
                    if !self.map_registry {
                        return Ok(AdoptionState::Unavailable);
                    }
                    let store = crate::map_draft_store::Store::for_projects(root)?;
                    let (draft, saved_token) = store.load(&scope)?.ok_or("原草稿已不存在")?;
                    if token != saved_token {
                        return Err("草稿已更新，请重新加载".into());
                    }
                    let state =
                        crate::map_adoption::inspect(host, &scope, &draft, &self.documents)?;
                    let latest =
                        request(host, "project.read", Some(&scope.project), None, json!({}))?;
                    if latest["headRevision"] != self.head {
                        return Err("核对期间工程已更新，请刷新".into());
                    }
                    Ok(state)
                })();
                self.map_observation = Some(Observation {
                    scope,
                    token,
                    head: self.head.clone(),
                    state: result
                        .as_ref()
                        .cloned()
                        .unwrap_or(AdoptionState::Unavailable),
                });
                return result.map(|_| String::new());
            }
            Action::AdoptMap { scope, draft } => {
                self.map_observation = None;
                if id != Some(&scope.project) || self.branch_id.as_deref() != Some(&scope.branch) {
                    return Err("草稿所属工程或分支已变化".into());
                }
                if self.read_only || !self.map_registry {
                    return Err("当前工程未开放地图写入".into());
                }
                // 在工作线程核对作者刚确认的已存草稿，避免另一窗口更新后仍采用过期布局。
                let store = crate::map_draft_store::Store::for_projects(root)?;
                let (stored, _) = store.load(&scope)?.ok_or("请先保存地图草稿")?;
                if stored != draft {
                    return Err("已存草稿发生变化，请重读后再确认".into());
                }
                let revision = crate::map_adoption::adopt(host, &scope, &draft)?;
                return Ok(format!("独立逻辑地图已采用到修订 {revision}"));
            }
            Action::Create(name, mode) => self.create(host, name, mode, std::array::from_fn(|_| Uuid::new_v4()))?,
            #[cfg(target_os="android")]
            Action::CreateReserved(name, mode, ids) => {
                // 启动号和三个对象身份已由主对话事务锁定，恢复时不另建目录。
                if self.project_id.is_some() || root.join(format!("{}.ggproject",ids[0])).try_exists().unwrap_or(true) {
                    return Err("DIALOGUE_SCOPE".into());
                }
                self.create(host, name, mode, ids)?;
            }
            Action::Open(directory, readonly) => {
                let reply = request(
                    host,
                    "project.open",
                    None,
                    None,
                    json!({"directory":directory,"mode":if readonly{"read_only"}else{"read_write"}}),
                )?;
                self.directory = directory;
                self.project_id = Some(string(&reply, "projectId")?);
                self.branch_id = Some(string(&reply, "branchId")?);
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

#[cfg(target_os = "android")]
impl Snapshot {
    pub(crate) fn apk_job_scope(&self) -> Option<ApkJobScope> {
        Some(ApkJobScope {
            project: self.project_id.clone()?,
            branch: self.branch_id.clone()?,
            directory: self.directory.clone(),
        })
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
        #[cfg(all(windows, target_arch = "x86_64"))]
        let mut exporter = None;
        for action in commands {
            let inspecting = matches!(action, Action::InspectMap { .. } | Action::PlayMap { .. });
            #[cfg(target_os = "android")]
            let refresh = !inspecting && !matches!(action, Action::ApkAuthorizeOpen { .. });
            #[cfg(not(target_os = "android"))]
            let refresh = !inspecting;
            let result = view.apply(
                &mut host,
                &root,
                action,
                #[cfg(all(windows, target_arch = "x86_64"))]
                &mut exporter,
            );
            let refresh_error = if result.is_ok() && refresh {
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
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(mut exporter) = exporter {
            let _ = exporter.close(&mut host);
        }
        let _ = host.shutdown();
    });
    (input, output, worker)
}
