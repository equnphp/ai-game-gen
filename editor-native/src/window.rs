use crate::project::{self, Action, Snapshot, Update};
use crate::{
    chat_panel, map_copy,
    map_workspace::{self, MapContext, ReviewIntent, Workspace},
    capture_panel, clip_panel, evidence_panel, imports_panel, publish_panel, scene_panel, shell, templates_panel, tuning_panel,
    workflow_panel,
};
use eframe::egui;
use uuid::Uuid;
use std::{path::PathBuf, sync::mpsc};

#[cfg(not(target_os = "android"))]
pub fn run(bundle: PathBuf, projects: PathBuf) -> Result<(), String> {
    open(
        bundle,
        projects,
        eframe::NativeOptions {
            viewport: window_chrome::viewport(),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        },
    )
}

pub(crate) fn open(
    bundle: PathBuf,
    projects: PathBuf,
    options: eframe::NativeOptions,
) -> Result<(), String> {
    eframe::run_native(
        "GameGen",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "android")]
            crate::android_entry::attach_window(&cc.egui_ctx);
            map_workspace::install_fonts(&cc.egui_ctx);
            let map_copy = map_copy::Copy::for_projects(&projects);
            cc.egui_ctx.set_theme(egui::Theme::Light);
            apply_theme(&cc.egui_ctx, map_copy);
            let projects_root = projects.clone();
            let (commands, updates, worker) =
                project::connect(bundle, projects, cc.egui_ctx.clone());
            let mut app=Editor::unconnected(&cc.egui_ctx,cc.wgpu_render_state.clone(),map_copy,projects_root,updates);
            #[cfg(target_os="android")]
            app.phone.start_storage(cc.egui_ctx.clone(),app.projects_root.clone());
            app.commands=Some(commands);
            app.worker=Some(worker);
            app.send(Action::Refresh);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}

#[cfg(target_os="android")]
#[path = "phone_dialogue.rs"]
mod phone_dialogue;
#[cfg(all(target_os="android",gg_android_fps))]
pub(crate) use phone_dialogue::playroom::online_panel::Online;
#[path = "project_home.rs"]
mod project_home;
#[path = "project_create.rs"]
mod project_create;
#[path = "window_chrome.rs"]
mod window_chrome;
#[path = "workspace.rs"]
mod workspace;
struct Editor {
    versions: Option<crate::versions::Panel>,
    title_glyphs: egui::TextureHandle,
    home_icons: Vec<egui::TextureHandle>,
    #[cfg(target_os = "android")]
    phone_icons: Option<egui::TextureHandle>,
    #[cfg(target_os="android")]
    phone: phone_dialogue::Phone,
    home_target: Option<project_home::Target>,
    components: Option<crate::component_panel::Panel>,
    search_projects: String,
    sort_by_name: bool,
    home_details: bool,
    project_choice: String,
    exports: Option<crate::export_panel::ExportPanel>,
    graph: Option<crate::graph_panel::GraphPanel>,
    assets: Option<crate::asset_panel::AssetPanel>,
    projects_root: PathBuf,
    map_copy: map_copy::Copy,
    map: Option<Workspace>,
    commands: Option<mpsc::Sender<Action>>,
    worker: Option<std::thread::JoinHandle<()>>,
    updates: mpsc::Receiver<Update>,
    view: Snapshot,
    available: bool,
    busy: bool,
    map_inspecting: bool,
    map_adopting: bool,
    project_create: project_create::Form,
    illustrations: project_create::Illustrations,
    show_project_create: bool,
    /// 已打开工程时侧栏所在的页面。
    place: shell::Place,
    chat: chat_panel::ChatPanel,
    chat_messages: Vec<chat_panel::ChatMessage>,
    opencode: Option<gamegen_editor_native::opencode_agent::Controller>,
    opencode_project: Option<Uuid>,
    opencode_capabilities: Option<Result<gamegen_editor_native::opencode_agent::Capabilities,
        gamegen_editor_native::opencode_agent::Failure>>,
    opencode_local_session: Option<Uuid>,
    opencode_pending: Option<OpenCodePending>,
    #[cfg(target_os = "android")]
    opencode_unconfirmed: Option<OpenCodePending>,
    #[cfg(target_os="android")]
    range_candidate: Option<crate::range_adoption::Candidate>,
    #[cfg(target_os="android")]
    model_candidate: Option<crate::asset3d::review::Candidate>,
    #[cfg(target_os="android")]
    adventure:Option<crate::adventure_editor::Editor>,
    #[cfg(gg_android_fps)]
    play_menu:bool,
    #[cfg(target_os="android")]
    reviewing_range: bool,
    opencode_notice: Option<(String, String)>,
    /// 3D 场景页的树选择、工具与变换草稿。
    scene: scene_panel::ScenePanel,
    /// 场景文档读取请求尚未回执时登记的文档 id，避免重复发起。
    scene_requested: Option<String>,
    /// 场景页最近一次写入的错误码；下一次成功回执清除。
    scene_notice: Option<String>,
    /// 工作流页的节点选择与折叠状态。
    workflow: workflow_panel::WorkflowPanel,
    /// 封面与截图页的画幅、复选与审阅状态。
    capture: capture_panel::CapturePanel,
    /// 发布与导出页的目标选择、画质预览与 Mac 架构选项。
    publish: publish_panel::PublishPanel,
    /// APK 目标页的草稿、选项与后台导出作业进度。
    apk: crate::apk_panel::Panel,
    #[cfg(target_os = "android")]
    apk_open: Option<workspace::PendingApkOpen>,
    /// 预告剪辑页的片段顺序、播放头与标题字幕。
    clip: clip_panel::ClipPanel,
    /// 试玩调参页的草稿、基准与审阅阶段。
    tuning: tuning_panel::TuningPanel,
    /// 模型与资源页的路径输入与导入请求。
    imports: imports_panel::ImportsPanel,
    /// 试玩与复验页的复验准备与折叠状态。
    evidence: evidence_panel::EvidencePanel,
    /// 模板库页的试玩与换皮阶段。
    templates: templates_panel::TemplatesPanel,
    /// 已发起资产列表读取，回执到达前不重复发起。
    assets_requested: bool,
    /// 已有工程打开时排队的新建意图，等关闭回执到达后再创建。
    queued_create: Option<(String, project::AuthoringMode)>,
    created_pending: bool,
    /// 已发出打开请求、尚未收到回执的工程目录，用来把 Core 的只读拒绝落到对应提示。
    pending_open: Option<String>,
    read_only: bool,
    draft: String,
    notice: String,
    map_notice: Option<String>,
    /// eframe 的 wgpu 渲染状态；原生 3D 视口复用它的设备、队列和 egui renderer。
    render_state: Option<eframe::egui_wgpu::RenderState>,
    /// 3D 场景页的原生视口：离屏目标、相机与当前交互帧。
    viewport: crate::viewport::Viewport,
    #[cfg(gg_android_fps)]
    fps: crate::viewport::fps::Player,
    #[cfg(gg_android_fps)]
    world: crate::viewport::world::Editor,
    /// 状态画板在上一帧登记的画板标题；工作区栏据此换成「标题在上、说明在下」的抬头。
    board_heading: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenCodePending {
    local_session_id: Uuid,
    request_id: Uuid,
    text: Option<String>,
    creating: bool,
    /// 查询请求有自己的请求号，不能替换原始创建或发送号。
    #[cfg(target_os = "android")]
    original_request_id: Option<Uuid>,
    // 只读补回上一份候选，不能进入外发、未知任务对账或消息写入路径。
    #[cfg(target_os = "android")]
    restoring_play: bool,
}

impl Editor {
    // 构造控件不启动后台服务；离屏布局测试不访问工程、设备账户或模型。
    fn unconnected(ctx:&egui::Context,render_state:Option<eframe::egui_wgpu::RenderState>,map_copy:map_copy::Copy,projects_root:PathBuf,updates:mpsc::Receiver<Update>)->Self{
            Editor {
                commands: None,
                worker: None,
                updates,
                view: Snapshot::default(),
                available: false,
                busy: false,
                map_inspecting: false,
                map_adopting: false,
                project_create: Default::default(),
                illustrations: Default::default(),
                show_project_create: false,
                place: shell::Place::Scene,
                chat: Default::default(),
                chat_messages: Vec::new(),
                opencode: None,
                opencode_project: None,
                opencode_capabilities: None,
                opencode_local_session: None,
                opencode_pending: None,
                #[cfg(target_os = "android")]
                opencode_unconfirmed: None,
                #[cfg(target_os="android")]
                range_candidate: None,
                #[cfg(target_os="android")]
                model_candidate: None,
                #[cfg(target_os="android")]
                adventure: None,
                #[cfg(gg_android_fps)]
                play_menu:false,
                #[cfg(target_os="android")]
                reviewing_range: false,
                opencode_notice: None,
                scene: Default::default(),
                workflow: Default::default(),
                capture: Default::default(),
                publish: Default::default(),
                apk: Default::default(),
                #[cfg(target_os = "android")]
                apk_open: None,
                clip: Default::default(),
                tuning: Default::default(),
                imports: Default::default(),
                evidence: Default::default(),
                templates: Default::default(),
                assets_requested: false,
                scene_requested: None,
                scene_notice: None,
                queued_create: None,
                created_pending: false,
                pending_open: None,
                read_only: false,
                draft: String::new(),
                notice: String::new(),
                map_notice: None,
                projects_root,
                map_copy,
                map: None,
                assets: None,
                graph: None,
                exports: None,
                versions: None,
                title_glyphs: window_chrome::load_glyphs(ctx),
                home_icons: Vec::new(),
                #[cfg(target_os = "android")]
                phone_icons: None,
                #[cfg(target_os="android")]
                phone: Default::default(),
                home_target: None,
                components: None,
                search_projects: String::new(),
                sort_by_name: false,
                home_details: false,
                project_choice: String::new(),
                render_state: render_state,
                viewport: crate::viewport::Viewport::new(),
                #[cfg(gg_android_fps)]
                fps: Default::default(),
                #[cfg(gg_android_fps)]
                world: Default::default(),
                board_heading: None,
            }
    }
    fn send(&mut self, action: Action) {
        if self.busy {
            return;
        }
        let inspecting = matches!(action, Action::InspectMap { .. });
        let adopting = matches!(action, Action::AdoptMap { .. });
        self.busy = self
            .commands
            .as_ref()
            .is_some_and(|tx| tx.send(action).is_ok());
        self.map_inspecting = self.busy && inspecting;
        self.map_adopting = self.busy && adopting;
        if inspecting {
            self.view.map_observation = None;
            return;
        }
        if !self.busy {
            self.notice = self.map_copy.t("pService").into();
            if self.map.is_some() {
                self.map_notice = Some(self.notice.clone());
            }
        }
    }
    fn open_versions(&mut self) {
        self.view.history = Default::default();
        self.view.version_diff = None;
        self.versions = Some(Default::default());
        self.send(Action::Versions(crate::versions::Page::First));
    }
    fn saved_name(&self) -> &str {
        self.view
            .selected
            .as_ref()
            .and_then(|d| d["body"]["name"].as_str())
            .unwrap_or("")
    }
    fn dirty(&self) -> bool {
        self.view.selected.is_some() && self.draft != self.saved_name()
    }
    fn receive(&mut self) {
        self.poll_opencode();
        while let Ok(update) = self.updates.try_recv() {
            if let Some(panel) = &mut self.versions {
                panel.receive(&update.view, &update.result);
            }
            if let Some(panel) = &mut self.exports {
                panel.receive(&update.view, &update.result);
            }
            self.apk.receive(&update.view, &update.result);
            if let Some(panel) = &mut self.graph {
                panel.receive(&update.view, &update.result);
            }
            if let Some(panel) = &mut self.assets {
                panel.receive(&update.view, &update.result);
            }
            let adopting = std::mem::take(&mut self.map_adopting);
            self.busy = false;
            if update.result.is_err() {
                self.home_target = None;
            }
            // 场景页按 Core 的原始错误码判断冲突与过期；成功回执清除上一次的错误。
            if self.place == shell::Place::Scene || self.place == shell::Place::Tuning || self.place == shell::Place::Imports {
                match &update.result {
                    Err(error) => self.scene_notice = Some(error.clone()),
                    Ok(_) => self.scene_notice = None,
                }
            }
            if self.scene_requested.is_some() && self.view.selected.is_some() {
                self.scene_requested = None;
            }
            // 读写打开被格式原因拒绝时，保留原工程并进入新建页的「此工程只能读取」状态。
            if let (Some(directory), Err(error)) = (self.pending_open.take(), &update.result) {
                let (read_only, unsupported) = (
                    error.contains("FORMAT_UPGRADE_REQUIRED"),
                    error.contains("UNSUPPORTED_FORMAT") || error.contains("SNAPSHOT_FORMAT_UNSUPPORTED"),
                );
                if read_only || unsupported {
                    self.project_create = Default::default();
                    self.project_create.legacy = Some(project_create::LegacyProject {
                        directory,
                        can_read: read_only,
                    });
                    self.show_project_create = true;
                    self.home_details = false;
                }
            }
            self.available = update.available;
            #[cfg(target_os = "android")]
            if self.view.apk_job_scope() != update.view.apk_job_scope() {
                // 切换工程后丢弃旧的打开请求和结果页，仍运行的作业保留接收通道。
                self.apk_open = None;
                if !self.apk.running() {
                    self.apk = Default::default();
                }
            }
            #[cfg(target_os = "android")]
            if self.view.project_id != update.view.project_id
                || self.view.branch_id != update.view.branch_id
            {
                // 导入候选属于原工程和分支，切换后只保留已持久化的资源。
                self.imports = Default::default();
                self.place = shell::Place::Scene;
                self.assets_requested = false;
            }
            #[cfg(target_os="android")]
            if let Some((plan,Ok(rev),false))=&update.view.scene_model_receipt
               && let Some(object)=plan.object && &update.view.head==rev && self.view.head!=*rev {
                self.scene.select(&object.to_string());
            }
            #[cfg(target_os="android")]
            {
                self.phone.observe(&self.view,&update.view);
                self.phone.received(update.result.is_ok(),update.view.project_id.as_deref());
            }
            self.view = update.view;
            if self.show_project_create && update.result.is_ok() && self.view.project_id.is_some() {
                self.show_project_create = false;
                self.home_details = false;
                self.project_create = Default::default();
            }
            // 已有工程关闭后执行排队的新建；创建成功回到场景页。
            if self.view.project_id.is_none() && let Some((name, mode)) = self.queued_create.take() {
                self.created_pending = true;
                self.send(Action::Create(name, mode));
            }
            if self.created_pending && self.view.project_id.is_some() {
                self.created_pending = false;
                self.place = shell::Place::Scene;
                self.project_create = Default::default();
            }
            // 只读查询保留编辑内容和最近的写入回执；其结果只更新采用状态。
            if std::mem::take(&mut self.map_inspecting) {
                if let (Some(map), Some(observation)) = (&mut self.map, &self.view.map_observation)
                {
                    map.finish_inspection(observation, &self.view.head);
                }
                continue;
            }
            match update.result {
                Ok(status) => {
                    if adopting && let Some(map) = &mut self.map {
                        map.record_adoption(&status);
                    }
                    self.map_notice = None;
                    self.notice = status;
                    self.draft = self.saved_name().to_owned();
                }
                Err(error) => {
                    self.notice = format!("{} · {error}", self.map_copy.t("pError"));
                    if self.map.is_some() {
                        self.map_notice = Some(self.notice.clone());
                    }
                }
            }
            if let Some(error) = update.refresh_error {
                self.notice = format!(
                    "{}  {} · {error}",
                    self.notice,
                    self.map_copy.t("pRefreshError")
                );
                if self.map.is_some() {
                    self.map_notice = Some(self.notice.clone());
                }
            }
        }
    }
    fn projects(&mut self, ui: &mut egui::Ui) {
        if self.show_project_create {
            self.project_creation(ui);
            return;
        }
        let c = self.map_copy;
        ui.horizontal(|ui| {
            ui.heading(c.t("pDesk"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(c.t("pCreate")).clicked() {
                    self.show_project_create = true;
                }
                if ui
                    .add_sized([128., 34.], egui::Button::new(c.t("pAllProperties")))
                    .clicked()
                {
                    self.home_details = !self.home_details;
                }
            });
        });
        ui.add_space(4.);
        ui.weak(c.t("pSubtitle"));
        ui.add_space(2.);
        let mut open = None;
        let list = |this: &mut Self, ui: &mut egui::Ui, open: &mut Option<String>| {
            let search = this.search_projects.to_lowercase();
            let mut results = this
                .view
                .projects
                .iter()
                .filter(|p| {
                    p.title.to_lowercase().contains(&search)
                        || p.directory.to_lowercase().contains(&search)
                })
                .collect::<Vec<_>>();
            results.sort_by(|a, b| {
                if !this.sort_by_name && a.modified != b.modified {
                    return b.modified.cmp(&a.modified);
                }
                a.title
                    .cmp(&b.title)
                    .then_with(|| a.directory.cmp(&b.directory))
            });
            ui.label(
                egui::RichText::new(c.t(if this.sort_by_name {
                    "pLocal"
                } else {
                    "pRecent"
                }))
                .size(16.)
                .strong(),
            );
            ui.weak(c.t("pFind"));
            ui.add_space(12.);
            if results.is_empty() {
                ui.label(c.t(if search.is_empty() {
                    "pEmpty"
                } else {
                    "pNoMatches"
                }));
                if search.is_empty() && ui.button(c.t("pCreate")).clicked() {
                    this.show_project_create = true;
                }
            }
            egui::ScrollArea::vertical()
                .id_salt("projects-grid")
                .max_height((ui.available_height() - 60.).max(96.))
                .show(ui, |ui| {
                    let columns = if ui.available_width() >= 660. {
                        3
                    } else if ui.available_width() >= 410. {
                        2
                    } else {
                        1
                    };
                    let colors = [
                        egui::Color32::from_rgb(223, 237, 240),
                        egui::Color32::from_rgb(229, 240, 231),
                        egui::Color32::from_rgb(237, 240, 250),
                    ];
                    for (index, batch) in results.chunks(columns).enumerate() {
                        ui.columns(columns, |cols| {
                            for (i, row) in batch.iter().enumerate() {
                                let col = &mut cols[i];
                                let thumb = colors[(index * columns + i) % colors.len()];
                                let selected = row.directory == this.project_choice;
                                let surface = egui::Frame::new()
                                    .fill(egui::Color32::WHITE)
                                    .stroke(egui::Stroke::new(
                                        1.,
                                        if selected {
                                            egui::Color32::from_rgb(36, 107, 238)
                                        } else {
                                            egui::Color32::from_rgb(226, 233, 242)
                                        },
                                    ))
                                    .corner_radius(9)
                                    .inner_margin(8);
                                let frame = surface.show(col, |ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width(), 66.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(rect, 5, thumb);
                                    let variant = (index * columns + i) % 3;
                                    if let Some(icon) = this.home_icons.get(8 + variant) {
                                        ui.painter().image(
                                            icon.id(),
                                            egui::Rect::from_center_size(
                                                rect.center(),
                                                egui::vec2(32., 32.),
                                            ),
                                            egui::Rect::from_min_max(
                                                egui::pos2(0., 0.),
                                                egui::pos2(1., 1.),
                                            ),
                                            [
                                                egui::Color32::from_rgb(36, 107, 238),
                                                egui::Color32::from_rgb(0, 134, 110),
                                                egui::Color32::from_rgb(121, 98, 212),
                                            ][variant],
                                        );
                                    }
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(&row.title).size(13.))
                                            .truncate(),
                                    );
                                });
                                let response = col
                                    .interact(
                                        frame.response.rect,
                                        col.scope_id().with(&row.directory),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_text(&row.directory);
                                response.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::Button,
                                        true,
                                        selected,
                                        &row.title,
                                    )
                                });
                                if response.clicked() {
                                    this.project_choice = row.directory.clone();
                                }
                                if response.double_clicked() {
                                    *open = Some(row.directory.clone());
                                }
                            }
                        });
                    }
                });
            if this.view.more_projects && ui.button(c.t("pMore")).clicked() {
                this.send(Action::MoreProjects);
            }
        };
        ui.add_space(16.);
        let details = |this: &mut Self, ui: &mut egui::Ui, open: &mut Option<String>| {
            egui::Frame::new()
                .fill(egui::Color32::WHITE)
                .inner_margin(16)
                .corner_radius(12)
                .stroke(egui::Stroke::new(
                    1.,
                    egui::Color32::from_rgb(226, 233, 242),
                ))
                .show(ui, |ui| {
                    ui.set_min_height(if ui.available_width() > 230. {
                        652.
                    } else {
                        0.
                    });
                    ui.strong(c.t("pProperties"));
                    ui.weak(c.t("pDesk"));
                    ui.separator();
                    ui.add_space(8.);
                    ui.label(c.t("pSearch"));
                    ui.add_sized(
                        [ui.available_width(), 40.],
                        crate::editor_text::field(
                            egui::TextEdit::singleline(&mut this.search_projects)
                                .desired_width(ui.available_width()),
                            false,
                        ),
                    );
                    ui.add_space(12.);
                    ui.label(c.t("pSort"));
                    egui::ComboBox::from_id_salt("projects-sort")
                        .width(ui.available_width())
                        .selected_text(c.t(if this.sort_by_name {
                            "pDocName"
                        } else {
                            "pModified"
                        }))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut this.sort_by_name, false, c.t("pModified"));
                            ui.selectable_value(&mut this.sort_by_name, true, c.t("pDocName"));
                        });
                    ui.add_space(12.);
                    ui.label(c.t("pLocation"));
                    ui.label(
                        egui::RichText::new(this.projects_root.display().to_string()).size(12.),
                    );
                    ui.add_space(12.);
                    ui.label(c.t("pSelected"));
                    let chosen = this
                        .view
                        .projects
                        .iter()
                        .find(|p| p.directory == this.project_choice)
                        .map_or(c.t("pPick"), |p| p.title.as_str());
                    egui::ComboBox::from_id_salt("project-picker")
                        .width(ui.available_width())
                        .selected_text(chosen)
                        .show_ui(ui, |ui| {
                            for row in &this.view.projects {
                                ui.selectable_value(
                                    &mut this.project_choice,
                                    row.directory.clone(),
                                    &row.title,
                                );
                            }
                        });
                    if let Some(p) = this
                        .view
                        .projects
                        .iter()
                        .find(|p| p.directory == this.project_choice)
                    {
                        if let Some(rev) = &p.revision {
                            ui.label(format!("{} {rev}", c.t("pRevision")));
                        }
                        if let Some(e) = &p.issue {
                            ui.colored_label(ui.visuals().error_fg_color, e);
                        }
                    }
                    ui.add_space(12.);
                    ui.checkbox(&mut this.read_only, c.t("pReadonly"));
                    ui.add_space(if ui.available_width() > 230. {
                        110.
                    } else {
                        12.
                    });
                    let width = ui.available_width();
                    if ui
                        .add_sized([width, 36.], egui::Button::new(c.t("pAllProperties")))
                        .clicked()
                    {
                        this.home_details = !this.home_details;
                    }
                    if ui
                        .add_enabled(
                            !this.project_choice.is_empty(),
                            egui::Button::new(
                                egui::RichText::new(c.t("pOpen")).color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(36, 107, 238))
                            .min_size(egui::vec2(width, 38.)),
                        )
                        .clicked()
                    {
                        *open = Some(this.project_choice.clone());
                    }
                });
            if this.home_details {
                egui::Window::new(c.t("pAllProperties"))
                    .collapsible(false)
                    .show(ui.ctx(), |ui| {
                        if ui.button(c.t("aReload")).clicked() {
                            this.send(Action::Refresh);
                        }
                        if ui.button(c.t("pCreate")).clicked() {
                            this.show_project_create = true;
                            this.home_details = false;
                        }
                        if ui.button(c.t("aBack")).clicked() {
                            this.home_details = false;
                        }
                    });
            }
        };
        if ui.available_width() > 760. {
            let width = (ui.available_width() - 312.).max(380.);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    egui::Frame::new()
                        .fill(egui::Color32::WHITE)
                        .corner_radius(12)
                        .inner_margin(18)
                        .stroke(egui::Stroke::new(
                            1.,
                            egui::Color32::from_rgb(226, 233, 242),
                        ))
                        .show(ui, |ui| {
                            ui.set_width(width - 38.);
                            ui.set_min_height((ui.available_height() - 74.).clamp(280., 582.));
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                list(self, ui, &mut open)
                            });
                        });
                    ui.add_space(16.);
                    egui::Frame::new()
                        .fill(egui::Color32::WHITE)
                        .inner_margin(16)
                        .corner_radius(9)
                        .stroke(egui::Stroke::new(
                            1.,
                            egui::Color32::from_rgb(226, 233, 242),
                        ))
                        .show(ui, |ui| {
                            ui.set_width(width - 34.);
                            ui.horizontal(|ui| {
                                if let Some(icon) = self.home_icons.get(13) {
                                    ui.add(
                                        egui::Image::new((icon.id(), egui::vec2(18., 18.)))
                                            .tint(egui::Color32::from_rgb(36, 107, 238)),
                                    );
                                }
                                ui.label(c.t("pSubtitle"));
                            });
                            ui.weak(c.t("pLocalHint"));
                        });
                });
                ui.add_space(8.);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 2.).max(220.));
                    details(self, ui, &mut open);
                });
            });
        } else {
            list(self, ui, &mut open);
            ui.add_space(12.);
            details(self, ui, &mut open);
        }
        if let Some(directory) = open {
            self.open_project(directory, self.read_only);
        }
    }
    /// 打开请求记下目录；Core 以格式原因拒绝时新建页才能指出是哪个工程只能读取。
    fn open_project(&mut self, directory: String, read_only: bool) {
        if !self.busy {
            self.pending_open = Some(directory.clone());
        }
        self.send(Action::Open(directory, read_only));
    }
    fn documents(&mut self, ui: &mut egui::Ui) {
        ui.heading(&self.view.name);
        ui.label(format!(
            "{} {}",
            self.map_copy.t("pRevision"),
            self.view.head
        ));
        if self.view.read_only {
            ui.label(self.map_copy.t("pProtected"));
        }
        ui.separator();
        let mut select = None;
        let clean = !self.dirty();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for doc in &self.view.documents {
                let id = doc["id"].as_str().unwrap_or("");
                let kind = doc["kind"].as_str().unwrap_or("");
                let current = self
                    .view
                    .selected
                    .as_ref()
                    .is_some_and(|d| d["documentId"] == id);
                let label = format!("{}   {}", kind, id.get(..8).unwrap_or(id));
                if ui
                    .add_enabled(clean, egui::Button::selectable(current, label))
                    .on_hover_text(id)
                    .clicked()
                {
                    select = Some(id.to_owned());
                }
            }
        });
        if let Some(id) = select {
            self.send(Action::Select(id));
        }
    }
    fn inspector(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = self.view.selected.as_ref() else {
            ui.label(self.map_copy.t("pPickDoc"));
            return;
        };
        ui.heading(
            doc["body"]["name"]
                .as_str()
                .unwrap_or(self.map_copy.t("pDocument")),
        );
        ui.weak(format!(
            "{}  ·  v{}",
            doc["kind"].as_str().unwrap_or(""),
            doc["schemaVersion"]
        ));
        ui.separator();
        if doc["body"]["name"].is_string() {
            ui.label(self.map_copy.t("pDocName"));
            ui.add_enabled(
                !self.view.read_only,
                crate::editor_text::field(
                    egui::TextEdit::singleline(&mut self.draft).desired_width(360.0),
                    false,
                ),
            );
        }
        let body = &doc["body"];
        let rows = body
            .get("entities")
            .or_else(|| body.get("nodes"))
            .and_then(|v| v.as_object());
        if let Some(rows) = rows {
            ui.separator();
            ui.strong(if body.get("entities").is_some() {
                self.map_copy.t("pEntities")
            } else {
                self.map_copy.t("pNodes")
            });
            if rows.is_empty() {
                ui.label(self.map_copy.t("pNoObjects"));
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (id, item) in rows {
                    ui.horizontal(|ui| {
                        ui.label(
                            item["name"]
                                .as_str()
                                .or_else(|| item["type"].as_str())
                                .unwrap_or(self.map_copy.t("pObject")),
                        );
                        ui.weak(id);
                    });
                }
            });
        }
    }
}

fn apply_theme(ctx: &egui::Context, copy: map_copy::Copy) {
    #[cfg(target_os = "android")]
    crate::android_fonts::apply(ctx, copy.locale());
    // 区域字体来自操作系统；按钮和正文沿用设计中的字级和间距。
    let family = if cfg!(windows) {
        let name = match copy.locale() {
            1 | 2 => "zh",
            3 => "ja",
            4 => "ko",
            _ => "latin",
        };
        egui::FontFamily::Name(format!("map-{name}-0").into())
    } else {
        egui::FontFamily::Proportional
    };
    ctx.global_style_mut(|style| {
        for (key, size) in [
            (egui::TextStyle::Heading, 23.),
            (egui::TextStyle::Body, 13.),
            (egui::TextStyle::Button, 13.),
            (egui::TextStyle::Small, 11.),
        ] {
            style
                .text_styles
                .insert(key, egui::FontId::new(size, family.clone()));
        }
        style.spacing.item_spacing = egui::vec2(8., 8.);
        style.visuals.widgets.inactive.bg_stroke =
            egui::Stroke::new(1., egui::Color32::from_rgb(226, 233, 242));
        style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
        style.spacing.button_padding = egui::vec2(12., 6.);
        style.visuals.panel_fill = egui::Color32::from_rgb(245, 247, 251);
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(237, 244, 255);
        style.visuals.selection.stroke.color = egui::Color32::from_rgb(36, 107, 238);
        style.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_rgb(23, 43, 77);
    });
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("theme-locale"), copy.locale()));
}
impl Drop for Editor {
    fn drop(&mut self) {
        // 先结束命令队列，等工作线程关闭工程、释放 Core 后再退出进程。
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
// Android 的后台线程把需要 Activity 的调用排队到这里执行。
#[cfg(target_os = "android")]
crate::android_entry::run_pending();
self.receive();
        #[cfg(target_os="android")]
        self.poll_dialogue(ui.ctx());
        #[cfg(target_os="android")]
        self.check_pair(ui.ctx());
        #[cfg(target_os="android")]
        if self.show_playroom(ui) { return; }
        #[cfg(target_os="android")]
        if let Some(panel)=&mut self.adventure{
            use crate::adventure_editor::Action;
            let action=panel.show(ui,&self.view,self.map_copy.locale(),self.busy);
            if !matches!(action,Action::Stay){
                self.adventure=None;
                if matches!(action,Action::Chat){
                    self.go(shell::Place::Chat,ui.ctx());
                    self.chat.set_input("RPG: ".into());
                }
                ui.ctx().request_repaint();
            }
            return
        }
        #[cfg(gg_android_fps)]
        if self.world.active() {
            self.world.show(ui,self.render_state.as_ref(),&mut self.viewport,self.map_copy.locale());
            return;
        }
        #[cfg(gg_android_fps)]
        if self.fps.active() {
            let result=self.fps.show(ui,self.render_state.as_ref(),&mut self.viewport,self.map_copy.locale());
            if let Some(consumer)=self.fps.take_release() {
                if let Some(tx)=&self.commands {let _=tx.send(Action::ApkRelease(consumer));}
            }
            if let Err(code)=result {self.scene_notice=Some(code)}
            return;
        }
        // APK 导出作业在独立线程运行；每帧取出阶段事件，未结束时持续重绘。
        self.apk.poll(ui.ctx());
        #[cfg(target_os = "android")]
        self.poll_apk_open(ui.ctx());
        if ui
            .ctx()
            .data(|d| d.get_temp::<usize>(egui::Id::unique("theme-locale")))
            != Some(self.map_copy.locale())
        {
            apply_theme(ui.ctx(), self.map_copy);
        }
        let protected = (self.busy && !self.map_inspecting)
            || self.dirty()
            || self
                .assets
                .as_ref()
                .is_some_and(crate::asset_panel::AssetPanel::dirty)
            || self
                .graph
                .as_ref()
                .is_some_and(crate::graph_panel::GraphPanel::dirty)
            || self
                .exports
                .as_ref()
                .is_some_and(crate::export_panel::ExportPanel::dirty)
            || self.apk.dirty()
            || self.apk.running()
            || self.map.as_ref().is_some_and(Workspace::blocks_close);
        #[cfg(target_os = "android")]
        if crate::android_entry::take_back()
            || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack))
        {
            if self.phone.back() {
                ui.ctx().request_repaint();
            } else if self.apk.dismiss_overlay() {
                ui.ctx().request_repaint();
            } else if self
                .exports
                .as_mut()
                .is_some_and(|panel| panel.dismiss_overlay())
            {
                ui.ctx().request_repaint();
            } else if protected {
                self.notice = self
                    .map_copy
                    .t(if self.busy { "pBusy" } else { "pDirty" })
                    .into();
            } else if self.place == shell::Place::Scene && self.imports.gallery.dismiss(){
                ui.ctx().request_repaint();
            } else if self.place == shell::Place::Imports && self.imports.dismiss_selection() {
                ui.ctx().request_repaint();
            } else if self.components.take().is_some()
                || self.versions.take().is_some()
                || self.graph.take().is_some()
                || self.assets.take().is_some()
                || self.exports.take().is_some()
                || self.map.take().is_some()
            {
                ui.ctx().request_repaint();
            }
            // Android 发布页没有旧面板可弹出：返回键回到场景页，不关闭工程。
            else if cfg!(target_os = "android")
                && self.place == shell::Place::Publish
                && self.project_dimension() != "3D"
            {
                let _ = self.apk.dismiss_overlay();
                self.go(shell::Place::Scene, ui.ctx());
            } else if self.view.project_id.is_some() && self.phone.from_conversation && self.place!=shell::Place::Chat {
                // 对话打开的编辑器退出后回到原对话，先经过上面的未保存检查。
                self.go(shell::Place::Chat,ui.ctx());
            } else if self.view.project_id.is_some() {
                if self.phone.can_leave() && self.opencode_pending.is_none() && self.opencode_unconfirmed.is_none() {
                    self.send(Action::Close);
                }
            } else if self.show_project_create {
                self.show_project_create = false;
                ui.ctx().request_repaint();
            } else if self.home_details {
                self.home_details = false;
            } else {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if ui.ctx().input(|i| i.viewport().close_requested()) && protected {
            // 窗口退出前保留未提交草稿，用户可保存或明确放弃。
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = if self.busy {
                self.map_copy.t("pBusy")
            } else {
                self.map_copy.t("pDirty")
            }
            .into();
            if self.map.is_some() {
                self.map_notice = Some(self.notice.clone());
            }
        }
        // 所有编辑页共用一个顶层窗口，工程切换和返回工作台都沿用实际窗口状态。
        let project_title = self
            .view
            .project_id
            .as_ref()
            .map(|_| self.view.name.as_str());
        window_chrome::show(ui, self.map_copy, project_title, &self.title_glyphs);
        if let Some(panel) = self.versions.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::versions::Intent::Run(a) => self.send(a),
                crate::versions::Intent::Back => self.versions = None,
                crate::versions::Intent::Stay => {}
            }
            return;
        }
        if let Some(panel) = self.components.as_mut() {
            if egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| panel.show(ui, self.map_copy, &self.projects_root))
                .inner
            {
                self.components = None;
            }
            return;
        }
        if let Some(panel) = self.exports.as_mut() {
            #[cfg(all(windows, target_arch = "x86_64"))]
            let hwnd = {
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                match _frame.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => 0,
                }
            };
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(
                        ui,
                        self.map_copy,
                        &self.view,
                        self.busy,
                        #[cfg(all(windows, target_arch = "x86_64"))]
                        hwnd,
                    )
                })
                .inner;
            match intent {
                crate::export_panel::Intent::Run(action) => self.send(action),
                crate::export_panel::Intent::Back => self.exports = None,
                crate::export_panel::Intent::Stay => {}
            }
            return;
        }
        if let Some(panel) = self.graph.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::graph_panel::Intent::Run(a) => self.send(a),
                crate::graph_panel::Intent::Back => self.graph = None,
                crate::graph_panel::Intent::Stay => {}
            }
            return;
        }
        if let Some(panel) = self.assets.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(crate::asset_panel::background())
                .show(ui, |ui| {
                    panel.show(ui, self.map_copy, &self.view, self.busy)
                })
                .inner;
            match intent {
                crate::asset_panel::Intent::Run(action) => self.send(action),
                crate::asset_panel::Intent::Back => self.assets = None,
                crate::asset_panel::Intent::Stay => {}
            }
            return;
        }
        if let Some(map) = self.map.as_mut() {
            let intent = egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    map.show(
                        ui,
                        &mut self.map_copy,
                        MapContext {
                            project: &self.view.name,
                            revision: &self.view.head,
                            notice: self.map_notice.as_deref(),
                            available: self.available && !self.view.read_only,
                            map_registry: self.view.map_registry,
                            observation: self.view.map_observation.as_ref(),
                            inspecting: self.map_inspecting,
                            busy: self.busy && !self.map_inspecting,
                        },
                    )
                })
                .inner;
            match intent {
                ReviewIntent::Back => {
                    self.map = None;
                }
                ReviewIntent::Navigate(place) => {
                    // 手机地图页只在已保存且空闲时允许切换，复用正常目录加载与平台能力限制。
                    if !self.busy && !map.blocks_close() {
                        self.map=None;
                        self.go(place,ui.ctx());
                    }
                }
                ReviewIntent::Play { source, reply } => self.send(Action::PlayMap { source, reply }),
                ReviewIntent::Adopt { scope, draft } => {
                    map.invalidate_inspection();
                    self.send(Action::AdoptMap { scope, draft })
                }
                ReviewIntent::None if !self.busy => {
                    if std::mem::take(&mut map.refresh_requested) {
                        map.invalidate_inspection();
                        self.send(Action::Refresh);
                    } else if let Some((scope, token)) = map.take_inspection(
                        self.view.project_id.as_deref(),
                        self.view.branch_id.as_deref(),
                        &self.view.head,
                    ) {
                        self.send(Action::InspectMap { scope, token });
                        ui.ctx().request_repaint();
                    }
                }
                ReviewIntent::None => {}
            }
            return;
        }
        let open = self.view.project_id.is_some();
        #[cfg(target_os="android")]
        {
            if open && std::mem::take(&mut self.phone.opening) {
                self.place=shell::Place::Chat;
                self.home_target=None;
            }
            // 竖屏设计的宽度为 390 逻辑点，系统安全区和输入法占用高度由宿主扣除。
            let ctx=ui.ctx();
            let width=ui.available_width()*ctx.zoom_factor();
            let zoom=if width<540. && ((!open&&!self.home_details&&!self.show_project_create)||
                      (open&&self.place==shell::Place::Chat)) {(width/390.).clamp(0.9,1.20)}else{1.};
            if (zoom-ctx.zoom_factor()).abs()>0.005{ctx.set_zoom_factor(zoom);}
            if !open&&!self.home_details&&!self.show_project_create{
                if self.phone.local_project.is_some(){self.phone_local(ui);}else{self.phone_projects(ui);}
                return;
            }
        }
        if !open {
            self.show_home(ui);
            return;
        }
        if let Some(target) = self.home_target.take() {
            self.navigate(target, ui.ctx());
            ui.ctx().request_repaint();
        }
        self.show_workspace(ui, _frame);
    }
}
