//! 打开工程后的工作区：新设计稿的外壳（侧栏、工作区栏、页面内容）与导航。
//! 已有页面（场景编辑、资源、工作流、发布）先嵌入工作区，新画板逐个接入；
//! 尚未实现的页面如实说明，不用示例数据冒充结果。
use super::{Action, Editor, OpenCodePending, Workspace};
use crate::{
    chat_panel::{self, ChatFacts, ChatIntent, ChatMessage, ReadScope, Speaker},
    design::{self, ButtonKind, Tone},
    map_copy,
    scene_panel::{self, SceneFacts, SceneIntent},
    capture_panel::{CaptureFacts, CaptureIntent},
    clip_panel::{ClipFacts, ClipIntent, Encode},
    evidence_panel::{EvidenceFacts, EvidenceIntent},
    templates_panel::{TemplateFacts, TemplatesIntent},
    imports_panel::ImportFacts,
    tuning_panel::{TuningFacts, TuningIntent},
    publish_panel::{Build, PublishFacts, PublishIntent},
    workflow_panel::{WorkflowFacts, WorkflowIntent},
    shell::{self, Place, ShellState},
};
use uuid::Uuid;

#[cfg(target_os = "android")]
#[path = "workspace_opencode_android.rs"]
mod android_chat;
use eframe::egui::{self, RichText};

#[cfg(target_os = "android")]
pub(super) struct PendingApkOpen {
    job: String,
    scope: crate::project::ApkJobScope,
    state: ApkOpenState,
}

#[cfg(target_os = "android")]
enum ApkOpenState {
    Checking(std::sync::mpsc::Receiver<Result<(), String>>),
    Opening(String),
}

impl Editor {
    #[cfg(target_os="android")]
    pub(super) fn open_adventure(&mut self,proposal:Option<(Uuid,crate::motion_snapshot::recipe::Recipe)>){
        match crate::adventure_editor::Editor::open(&self.projects_root,&self.view,proposal){
            Ok(editor)=>self.adventure=Some(editor),
            Err(e)=>self.notice=format!("{} · {e}",crate::adventure_copy::tr(self.map_copy.locale(),"failed"))
        }
    }
    /// scene3d 优先。共用二维文档的等距工程由 Core 回读创建模式。
    pub(super) fn project_dimension(&self) -> &'static str {
        if self.view.documents.iter().any(|document| document["kind"] == "scene3d") {
            "3D"
        } else if self.view.isometric {
            "2.5D"
        } else {
            "2D"
        }
    }

    /// 侧栏导航。忙碌或场景页有未保存的名称草稿时保留当前页并提示。
    pub(super) fn go(&mut self, place: Place, ctx: &egui::Context) {
        if place == self.place {
            return;
        }
        if self.busy {
            self.notice = self.map_copy.t("pBusy").into();
            return;
        }
        if self.place == Place::Scene && self.dirty() && place != Place::Scene {
            self.notice = self.map_copy.t("pDirty").into();
            return;
        }
        #[cfg(target_os="android")]
        {
            if self.place==Place::Chat{self.phone.from_conversation=true;}
            if place==Place::Chat{self.phone.from_conversation=false;}
        }
        self.place = place;
        let _=shell::take_board_page();
        // 3D 画板直接读场景及资源。初始化旧面板会抢占外层窗口，导致画板下一帧消失。
        if self.project_dimension() == "3D" {
            ctx.request_repaint();
            return;
        }
        // 资源、工作流与发布沿用既有页面，首次进入时加载各自的目录。
        match place {
            Place::Imports if self.assets.is_none() => {
                self.assets = Some(Default::default());
                self.send(Action::Assets);
            }
            Place::Workflow if self.graph.is_none() => {
                self.graph = Some(crate::graph_panel::GraphPanel::open(&self.view, true));
                self.send(Action::GraphCatalog);
            }
            // Android 的 2D 工程用 APK 目标页：只加载导出目录与本机事实，不弹出旧的整页导出面板。
            #[cfg(target_os = "android")]
            Place::Publish => {
                self.view.exports = None;
                self.send(Action::ExportCatalog);
            }
            #[cfg(not(target_os = "android"))]
            Place::Publish if self.exports.is_none() => {
                self.view.exports = None;
                self.exports = Some(Default::default());
                self.send(Action::ExportCatalog);
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    fn page_title(&self) -> String {
        match (self.place, self.project_dimension()) {
            (Place::Scene, "2D" | "2.5D") => self.map_copy.t("shell.nav.scene2d").to_owned(),
            _ => self.map_copy.t(&format!("shell.nav.{}", self.place.id())).to_owned(),
        }
    }

    /// 工作区栏路径里的状态名；没有对应状态文案的页面沿用页面标题。
    fn state_title(&self) -> String {
        let key = match self.place {
            Place::Create => "create.state.mode",
            Place::Chat => match self.chat.phase() {
                chat_panel::ChatPhase::Consult => "chat.state.consult",
                chat_panel::ChatPhase::Scope => "chat.state.scope",
                chat_panel::ChatPhase::Plan => "chat.state.plan",
                chat_panel::ChatPhase::Clarify => "chat.state.clarify",
                chat_panel::ChatPhase::Quote => "chat.state.quote",
                chat_panel::ChatPhase::Unknown => "chat.state.unknown",
                chat_panel::ChatPhase::Offline => "chat.state.offline",
            },
            Place::Scene => "scene.state.edit",
            _ => "",
        };
        let title = self.map_copy.t(key);
        if title.is_empty() {
            self.page_title()
        } else {
            title.to_owned()
        }
    }

    pub(super) fn show_workspace(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(target_os = "android")]
        if self.place == Place::Chat {
            self.phone_conversation(ui);
            return;
        }
        #[cfg(target_os = "android")]
        if self.place == Place::Publish && self.apk.showing_result() {
            self.apk_phone_result(ui);
            return;
        }
        let copy = self.map_copy;
        // 样式表在 780px 以下把侧栏收成顶部导航条。
        let narrow = ui.available_width() < 780.;
        let state = ShellState {
            project: &self.view.name,
            dimension: self.project_dimension(),
            current: self.place,
            copy,
        };
        let go = if narrow { shell::strip(ui, state) } else { shell::sidebar(ui, state) };
        let path = format!("{} / {}", self.view.name, self.state_title());
        let title = self.page_title();
        // 页面在绘制状态画板时登记标题键，下一帧工作区栏换成画板抬头。
        self.board_heading = shell::take_board_page().map(|key| self.map_copy.t(key).to_owned());
        let board = self.board_heading.take().filter(|_| {
            self.place!=Place::Chat && (self.place!=Place::Scene || !self.view.selected.as_ref()
                .is_some_and(|d|d["body"]["objects"].as_array().is_some_and(|rows|!rows.is_empty())))
        });
        let mut play = false;
        #[cfg(gg_android_fps)]
        let mut world = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(design::PAPER))
            .show(ui, |ui| {
                let saved = copy.t("shell.saved").replace("{0}", &format!("r{}", self.view.head));
                let scene = self.place == Place::Scene;
                let actions = |ui: &mut egui::Ui| {
                    // 操作栏从右向左排，标签内部从左向右排。先量字并占固定矩形，避免作用域
                    // 继承标题已用尽的剩余宽度，向右溢出或与更多按钮重叠。
                    #[cfg(gg_android_fps)]
                    if scene {
                        let label=ui.painter().layout_no_wrap(saved.clone(),egui::FontId::proportional(11.),design::GREEN);
                        let (rect,_)=ui.allocate_exact_size(egui::vec2(label.size().x+29.,22.),egui::Sense::hover());
                        let mut cell=ui.new_child(egui::UiBuilder::new().max_rect(rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)));
                        design::pill(&mut cell,&saved,Tone::Ok);
                    } else {
                        design::pill(ui,&saved,Tone::Ok);
                    }
                    #[cfg(not(gg_android_fps))]
                    design::pill(ui,&saved,Tone::Ok);
                    #[cfg(gg_android_fps)]
                    if scene {
                        let more=ui.add_enabled(!self.busy,design::button("…",None,ButtonKind::Default).min_size(egui::vec2(44.,44.)));
                        more.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,more.enabled(),crate::viewport::world::tr(copy.locale(),"more")));
                        world=more.clicked();
                    }
                    if scene {
                        ui.add_space(8.);
                        let button = design::button(copy.t("workspace.playtest"), Some("播放"), ButtonKind::Primary);
                        play = ui.add(button).clicked();
                    }
                };
                if let Some(heading) = board {
                    design::workspace_bar_board(ui, &heading, actions);
                } else {
                    design::workspace_bar(ui, &path, &title, actions);
                }
                egui::Frame::new()
                    .fill(design::CANVAS)
                    .inner_margin(if narrow { 9 } else { 17 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(ui.available_height());
                        // Android 单栏的模型列表、视口、场景树和属性合计会超出屏高。
                        // 外层只接空白处的滚动手势，三维视口仍优先处理手柄和镜头拖动。
                        #[cfg(target_os = "android")]
                        if matches!(self.place, Place::Scene | Place::Imports) && self.project_dimension() == "3D" {
                            let page = (self.place == Place::Scene, self.view.project_id.clone());
                            egui::ScrollArea::vertical()
                                .id_salt(("phone-3d-page", page))
                                .auto_shrink([false, false])
                                .show(ui, |ui| self.desk(ui, frame));
                            return;
                        }
                        self.desk(ui, frame);
                    });
            });
        #[cfg(gg_android_fps)]
        if world {self.play_menu=true}
        #[cfg(gg_android_fps)]
        if self.play_menu {
            let i=copy.locale();
            let popup=egui::Modal::new(egui::Id::new("play-menu")).show(ui.ctx(),|ui|{
                ui.set_max_width(330.);
                design::panel_heading(ui,crate::viewport::world::tr(i,"more"));
                if crate::adventure_editor::button(ui,crate::adventure_copy::tr(i,"title"),true){
                    self.play_menu=false;
                    self.open_adventure(None);
                }
                if crate::adventure_editor::button(ui,crate::viewport::world::tr(i,"title"),false){
                    self.play_menu=false;
                    self.world.open();
                }
            });
            if popup.should_close(){self.play_menu=false}
            return
        }
        if play {
            #[cfg(gg_android_fps)]
            if !self.busy && self.view.documents.iter().any(|d|d["kind"]=="scene3d.fps_rules"){
                let (tx,rx)=std::sync::mpsc::channel();
                self.send(Action::RangePreview(tx));
                if self.busy {self.fps.wait(rx); ui.ctx().request_repaint();}
                return;
            }
            self.go(Place::Tuning, ui.ctx());
        }
        if let Some(place) = go {
            self.go(place, ui.ctx());
        }
    }

    fn desk(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        match self.place {
            Place::Create => {
                // 外壳已经提供工作区栏，新建页只画表单。
                if let Some(intent) = self.create_page(ui, false) {
                    match intent {
                        super::project_create::Intent::Leave => self.place = Place::Scene,
                        super::project_create::Intent::OpenReadOnly(directory) => {
                            self.open_project(directory, true)
                        }
                        super::project_create::Intent::Create(name, mode) => self.start_create(name, mode),
                    }
                }
            }
            Place::Chat => self.chat_page(ui),
            Place::Scene => {
                // 3D 工程用新场景画板；2D 工程在 2D 场景画板实现前继续用既有编辑器。
                if self.project_dimension() == "3D" {
                    self.scene_page(ui);
                } else {
                    self.legacy_editor(ui);
                }
            }
            Place::Imports => {
                // 3D 工程用新模型与资源画板；2D 工程继续用既有资源面板。
                if self.project_dimension() == "3D" {
                    self.imports_page(ui);
                } else if let Some(panel) = self.assets.as_mut() {
                    let intent = panel.show(ui, self.map_copy, &self.view, self.busy);
                    if let crate::asset_panel::Intent::Run(action) = intent {
                        self.send(action);
                    }
                } else {
                    self.pending(ui);
                }
            }
            Place::Workflow => {
                // 3D 工程用新工作流画板显示所选场景对象的规则节点；2D 工程继续用既有图编辑器。
                if self.project_dimension() == "3D" {
                    self.workflow_page(ui);
                } else if let Some(panel) = self.graph.as_mut() {
                    let intent = panel.show(ui, self.map_copy, &self.view, self.busy);
                    if let crate::graph_panel::Intent::Run(action) = intent {
                        self.send(action);
                    }
                } else {
                    self.pending(ui);
                }
            }
            Place::Publish => {
                // 3D 工程用新发布画板；Android 的 2D 工程用 APK 目标页；其余平台在导出任务接入新画板前继续用既有导出面板。
                if self.project_dimension() == "3D" {
                    self.publish_page(ui);
                }
                #[cfg(target_os = "android")]
                if self.project_dimension() != "3D" {
                    if self.view.exports.is_some() {
                        self.apk_publish_page(ui);
                    } else {
                        self.pending(ui);
                    }
                }
                #[cfg(not(target_os = "android"))]
                if self.project_dimension() != "3D" && let Some(panel) = self.exports.as_mut() {
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    let hwnd = {
                        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                        match frame.window_handle().map(|handle| handle.as_raw()) {
                            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                            _ => 0,
                        }
                    };
                    #[cfg(not(all(windows, target_arch = "x86_64")))]
                    let _ = frame;
                    let intent = panel.show(
                        ui,
                        self.map_copy,
                        &self.view,
                        self.busy,
                        #[cfg(all(windows, target_arch = "x86_64"))]
                        hwnd,
                    );
                    if let crate::export_panel::Intent::Run(action) = intent {
                        self.send(action);
                    }
                }
                #[cfg(not(target_os = "android"))]
                if self.project_dimension() != "3D" && self.exports.is_none() {
                    self.pending(ui);
                }
            }
            // 封面与截图：试玩录像的读取方接入前没有可选画面，页面按设计稿显示空态。
            Place::Capture => {
                let facts = CaptureFacts { footage: None, cover_stale: false, busy: self.busy };
                match self.capture.show(ui, self.map_copy, facts) {
                    Some(CaptureIntent::GoToRuns) => self.go(Place::Evidence, ui.ctx()),
                    Some(CaptureIntent::EditTrailer) => self.go(Place::Clip, ui.ctx()),
                    // 采用封面要等真实录像与项目封面存储接入；没有录像时按钮不可用，不会走到这里。
                    Some(CaptureIntent::Adopt) => {}
                    None => {}
                }
            }
            // 预告剪辑：片段取自已保存的试玩；本机没有已核验的编码组件时按缺组件状态显示。
            Place::Clip => {
                let facts = ClipFacts { clips: &[], seconds: 0, encoder_available: false, encode: Encode::Idle, frame: None, busy: self.busy };
                match self.clip.show(ui, self.map_copy, facts) {
                    Some(ClipIntent::SeeEncoder) => self.components = Some(Default::default()),
                    Some(ClipIntent::BackToCapture) => self.go(Place::Capture, ui.ctx()),
                    // 导出、取消与采用要等编码任务回执接入；缺组件时按钮不可用，不会走到这里。
                    Some(ClipIntent::Export | ClipIntent::CancelEncode | ClipIntent::Adopt) => {}
                    None => {}
                }
            }
            // 试玩调参：参数取自场景文档，采用经文档事务写回。
            Place::Tuning => self.tuning_page(ui),
            // 试玩与复验：运行记录来自真实试玩与回放；记录来源接入前显示空态。
            Place::Evidence => {
                let facts = EvidenceFacts { run: None, stale: None };
                match self.evidence.show(ui, self.map_copy, facts) {
                    Some(EvidenceIntent::LocateWorkflow) => self.go(Place::Workflow, ui.ctx()),
                    Some(EvidenceIntent::Tune) => self.go(Place::Tuning, ui.ctx()),
                    Some(EvidenceIntent::Capture) => self.go(Place::Capture, ui.ctx()),
                    Some(EvidenceIntent::InspectTarget) => self.go(Place::Publish, ui.ctx()),
                    // 隔离复验要等试玩运行时接入；按钮已禁用，不会走到这里。
                    Some(EvidenceIntent::Replay) => {}
                    None => {}
                }
            }
            // 模板库：模板取自随包提供并已核验的清单；当前安装包没有随附模板时显示空态。
            Place::Templates => {
                let facts = TemplateFacts { template: None, playtest_available: false, create_available: false };
                match self.templates.show(ui, self.map_copy, facts) {
                    Some(TemplatesIntent::StartBlank) => self.go(Place::Create, ui.ctx()),
                    Some(TemplatesIntent::ViewComponents) => self.components = Some(Default::default()),
                    None => {}
                }
            }
        }
    }

    /// 3D 场景页：进入时读取 kind 为 scene3d 的文档，编辑结果经既有写入事务提交。
    fn scene_page(&mut self, ui: &mut egui::Ui) {
        self.load_scene_document();
        let selected = self.view.selected.clone();
        let document = selected.as_ref().filter(|document| document["kind"] == "scene3d")
            .map(|document| document as &serde_json::Value);
        #[cfg(target_os="android")]
        {
            let has_refs=document.and_then(|d|d["body"]["resources"].as_array()).is_some_and(|a|!a.is_empty());
            if self.view.assets.is_some(){self.assets_requested=false}
            else if has_refs && !self.busy&&!self.assets_requested{
                self.assets_requested=true;
                self.send(Action::Assets);
            }
            if has_refs {
                let facts=ImportFacts{
                    scene:document, assets:self.view.assets.as_deref().map(Vec::as_slice),
                    object:self.scene.selected_object(), project:self.view.project_id.as_deref().unwrap_or(""),
                    head:&self.view.head,notice:self.scene_notice.as_deref(),writable:self.available&&!self.busy&&!self.view.read_only,busy:self.busy,
                };
                if let Some(a)=self.imports.gallery.show(ui,self.map_copy.locale(),&facts,&self.view,true,self.map_copy){self.send(a);}
            }
        }
        // 设备可用但首帧尚未渲染时也按可用处理，避免画板闪一帧；present 失败后原因有值才切到设备画板。
        let viewport_available = self.viewport.image().is_some()
            || (self.render_state.is_some() && self.viewport.reason().is_none());
        let facts = SceneFacts {
            document,
            notice: self.scene_notice.as_deref(),
            busy: self.busy,
            writable: self.available && !self.busy && !self.view.read_only,
            viewport_available,
            viewport_image: self.viewport.image(),
            device_reason: self.viewport.reason(),
            axis_gizmo: self.viewport.axis_gizmo(),
        };
        let intent = self.scene.show(ui, self.map_copy, facts);
        let outcome = self.present_viewport(ui, document, viewport_available);
        // 手柄末端的 X / Y / Z 标注画在视口上层；按下落在近乎平行的轴上时提示切换视角（文案键待设计补）。
        if viewport_available {
            for (position, text) in &outcome.labels {
                ui.painter().text(*position + egui::vec2(5., 0.), egui::Align2::LEFT_CENTER, *text, egui::FontId::proportional(13.), egui::Color32::from_rgb(229, 238, 249));
            }
        }
        let project = self.view.project_id.clone().unwrap_or_default();
        match intent {
            Some(SceneIntent::Write { document, operations }) => self.send(Action::WriteDocument {
                project,
                revision: self.view.head.clone(),
                target: document,
                operations,
                request_id: Uuid::new_v4(),
            }),
            Some(SceneIntent::Retry) => {
                self.scene_notice = None;
                self.scene_requested = None;
                self.load_scene_document();
            }
            Some(SceneIntent::ViewComponents) => self.components = Some(Default::default()),
            Some(SceneIntent::ImportModel) => self.go(Place::Imports, ui.ctx()),
            Some(SceneIntent::FindWorkflow) => self.go(Place::Workflow, ui.ctx()),
            Some(SceneIntent::ViewResources) => self.go(Place::Imports, ui.ctx()),
            Some(SceneIntent::Leave) => self.send(Action::Close),
            // 视口重建与布局提案要等原生视口组件和提案数据接通后才有实际动作。
            Some(SceneIntent::Reconnect | SceneIntent::AdoptLayout | SceneIntent::KeepDraft) => {}
            None => {}
        }
    }

    /// 把本帧的视口输入交给原生视口：调整相机、渲染离屏帧，并用同一帧的投影处理拾取。
    fn present_viewport(&mut self, ui: &mut egui::Ui, document: Option<&serde_json::Value>, available: bool) -> crate::viewport::PresentOutcome {
        let outcome = crate::viewport::PresentOutcome::default();
        if !available {
            return outcome;
        }
        let Some((rect, pixels_per_point, input)) = self.scene.take_viewport_input() else {
            return outcome;
        };
        let selected = self.scene.selected_object().map(str::to_owned);
        // 取景只随文档和对象数量变化；几何缓存随版本、内容摘要和选中对象变化。
        let (framing_key, geometry_key) = document.map_or_else(|| (String::new(), String::new()), |document| {
            let id = document["documentId"].as_str().unwrap_or("");
            (
                format!("{id}:{}", scene_panel::objects(Some(document)).len()),
                format!("{id}:{}:{}", document["versionId"].as_str().unwrap_or(""), document["contentHash"].as_str().unwrap_or("")),
            )
        });
        let geometry_key = format!("{geometry_key}:{}", selected.as_deref().unwrap_or(""));
        let request = crate::viewport::ViewportRequest {
            rect,
            pixels_per_point,
            input,
            framing_key: &framing_key,
            geometry_key: &geometry_key,
            world_axes: self.scene.world_axes(),
            editable: self.available && !self.busy && !self.view.read_only,
            tool: match self.scene.tool() {
                scene_panel::Tool::Move => crate::viewport::Tool::Move,
                scene_panel::Tool::Scale => crate::viewport::Tool::Scale,
                scene_panel::Tool::Rotate => crate::viewport::Tool::Rotate,
            },
        };
        #[cfg(target_os="android")]
        {
            self.viewport.assets=self.view.scene_assets.clone();
            if self.viewport.assets.animated(){
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            }
        }
        let mut outcome = self.viewport.present(self.render_state.as_ref(), &request, document, selected.as_deref(), self.scene.perspective());
        // 相机在动、选择变化或离屏目标尚未建立时继续重绘，让下一帧拿到稳定画面。
        let picked = outcome.picked.take();
        if let Some(hit) = &picked {
            self.scene.select(&hit.object_id);
        }
        // 拖动平移抬手：一次手势最多一笔普通属性写入，沿既有提案、校验、提交事务。
        let write = outcome.write.take();
        if let Some(write) = &write
            && let Some(document) = document
            && let Some(document_id) = document["documentId"].as_str()
        {
            self.send(Action::WriteDocument {
                project: self.view.project_id.clone().unwrap_or_default(),
                revision: self.view.head.clone(),
                target: document_id.to_owned(),
                operations: vec![match write.change {
                    crate::viewport::LocalChange::Translate(local) => scene_panel::translation_operation(document_id, write.index, local),
                    crate::viewport::LocalChange::Scale(scale) => scene_panel::scale_operation(document_id, write.index, scale),
                    crate::viewport::LocalChange::Rotate(rotation) => scene_panel::rotation_operation(document_id, write.index, rotation),
                }],
                request_id: Uuid::new_v4(),
            });
            self.scene_notice = None;
        }
        if outcome.repaint || picked.is_some() || write.is_some() || self.viewport.image().is_none() {
            ui.ctx().request_repaint();
        }
        outcome
    }

    /// 3D 画板共用：保证 kind 为 scene3d 的文档已发起读取；文档在本帧内可能被发送动作替换。
    fn load_scene_document(&mut self) {
        let scene_id = self.view.documents.iter().find(|document| document["kind"] == "scene3d")
            .map(|document| document["id"].as_str().unwrap_or("").to_owned());
        let selected = self.view.selected.clone();
        let current = selected.as_ref().filter(|document| document["kind"] == "scene3d")
            .map(|document| document["documentId"].as_str().unwrap_or(""));
        if let Some(id) = scene_id {
            if current != Some(id.as_str()) && self.scene_requested.as_deref() != Some(id.as_str()) {
                self.scene_requested = Some(id.clone());
                self.scene.reset();
                self.send(Action::Select(id));
            }
        }
    }

    /// 3D 工作流页：节点取自场景文档里所选对象的组件字段。
    fn workflow_page(&mut self, ui: &mut egui::Ui) {
        self.load_scene_document();
        let selected = self.view.selected.clone();
        let document = selected.as_ref().filter(|document| document["kind"] == "scene3d")
            .map(|document| document as &serde_json::Value);
        self.scene.ensure_selection(scene_panel::objects(document));
        let revision = format!("r{}", self.view.head);
        let facts = WorkflowFacts {
            document,
            object: self.scene.selected_object(),
            revision: &revision,
            writable: self.available && !self.busy && !self.view.read_only,
        };
        match self.workflow.show(ui, self.map_copy, facts) {
            Some(WorkflowIntent::LocateObject) => self.go(Place::Scene, ui.ctx()),
            Some(WorkflowIntent::SeeFailedStep) => self.go(Place::Evidence, ui.ctx()),
            Some(WorkflowIntent::BackToScene) => self.go(Place::Scene, ui.ctx()),
            None => {}
        }
    }

    /// Android 的 2D 发布页：APK 独立目标设置、构建预检与产物详情；数据取本机事实与真实作业事件。
    #[cfg(target_os = "android")]
    fn apk_phone_result(&mut self, ui: &mut egui::Ui) {
        use super::project_home::phone_home::{icon_button, phone_destinations};
        let copy = self.map_copy;
        let glyphs = self.phone_glyphs(ui);
        let available = !self.busy;
        // 0055–0058 沿原手机工程外壳；系统栏尺寸仍由 Android 的安全区负责。
        egui::Panel::top("apk-result-project-bar").exact_size(70.)
            .frame(egui::Frame::NONE.fill(design::PAPER)
                .inner_margin(egui::Margin { left: 6, right: 10, top: 6, bottom: 6 }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                ui.horizontal_centered(|ui| {
                    if icon_button(ui, glyphs, 0, copy.t("aBack"), available) {
                        self.apk.dismiss_overlay();
                    }
                    let width = (ui.available_width() - 92.).max(0.);
                    // 工程名在画板上从返回按钮右侧起排，缩窄时为两个末端操作保留空间。
                    let (rect, title) = ui.allocate_exact_size(egui::vec2(width, 44.), egui::Sense::hover());
                    let project = &self.view.name;
                    let text = shell::line(ui, project, |name| RichText::new(name).size(17.).strong().color(design::INK), width);
                    let origin = egui::pos2(rect.left(), rect.center().y - text.size().y / 2.);
                    shell::paint_line(ui.painter(), egui::Rect::from_min_size(origin, text.size()), &text);
                    title.on_hover_text(project);
                    if icon_button(ui, glyphs, 1, copy.t("hTitle"), available) {
                        self.open_versions();
                    }
                    if icon_button(ui, glyphs, 2, copy.t("pPreferences"), available) {
                        self.components = Some(Default::default());
                    }
                });
            });
        let destination = phone_destinations(ui, copy, glyphs, "apk-result-destinations", [available; 5]);
        let panel = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(design::CANVAS).inner_margin(egui::Margin::symmetric(16, 10)))
            .show(ui, |ui| self.apk.show_phone_result(ui, copy));
        self.apply_apk_intent(panel.inner);
        match destination {
            Some(0) => self.go(Place::Chat, ui.ctx()),
            Some(1) => self.go(Place::Scene, ui.ctx()),
            Some(2) => self.go(Place::Workflow, ui.ctx()),
            Some(3) => self.go(Place::Imports, ui.ctx()),
            Some(4) => { self.apk.dismiss_overlay(); }
            _ => {}
        }
    }

    #[cfg(target_os = "android")]
    fn apk_publish_page(&mut self, ui: &mut egui::Ui) {
        self.apk.sync(&self.view.apk);
        let facts = self.view.apk.clone();
        let intent = self.apk.show(ui, self.map_copy, &self.view, &facts, self.busy, self.view.exports.as_deref());
        self.apply_apk_intent(intent);
    }

    #[cfg(target_os = "android")]
    fn apply_apk_intent(&mut self, intent: Option<crate::apk_panel::Intent>) {
        match intent {
            Some(crate::apk_panel::Intent::Save { project, revision, doc, operations, request_id }) => self.send(
                Action::WriteDocument { project, revision, target: doc, operations, request_id },
            ),
            Some(crate::apk_panel::Intent::Build(events)) => self.send(Action::Apk(events)),
            Some(crate::apk_panel::Intent::Components) => self.components = Some(Default::default()),
            Some(crate::apk_panel::Intent::CreateSigning) => {
                // Java 在独立执行器创建密钥；这里只发起创建，结果由随后的本机事实读取确认。
                if let Err(code) = crate::android_entry::signing_identity(true) {
                    self.notice = code;
                }
                self.send(Action::ApkFacts);
            }
            Some(crate::apk_panel::Intent::Refresh) => self.send(Action::ApkFacts),
            Some(crate::apk_panel::Intent::Release(consumer)) => self.send(Action::ApkRelease(consumer)),
            Some(crate::apk_panel::Intent::OpenDocument(job)) => {
                self.request_apk_open(job);
            }
            Some(crate::apk_panel::Intent::BackToSettings) | None => {}
        }
    }

    /// 先核对当前 Core 会话与原作业，点击和重复点击都只能产生一个待处理工单。
    #[cfg(target_os = "android")]
    fn request_apk_open(&mut self, job: String) {
        if self.apk_open.is_some() || self.busy {
            return;
        }
        let Some(scope) = self.view.apk_job_scope() else { return };
        let (result, receive) = std::sync::mpsc::channel();
        self.apk.set_open_failure(&job, None);
        self.send(Action::ApkAuthorizeOpen { scope: scope.clone(), job: job.clone(), result });
        self.apk_open = Some(PendingApkOpen { job, scope, state: ApkOpenState::Checking(receive) });
    }

    /// 只在同一范围核对成功后调用系统；迟到结果不得打开另一个工程的产物。
    #[cfg(target_os = "android")]
    pub(super) fn poll_apk_open(&mut self, ctx: &egui::Context) {
        let Some(mut open) = self.apk_open.take() else { return };
        if self.view.apk_job_scope().as_ref() != Some(&open.scope) {
            return;
        }
        let status = match &open.state {
            ApkOpenState::Checking(receive) => match receive.try_recv() {
                Ok(Ok(())) => match crate::android_entry::apk_export_open(&open.job) {
                    Ok(ticket) => {
                        open.state = ApkOpenState::Opening(ticket);
                        Ok(None)
                    }
                    Err(code) => Err(code),
                },
                Ok(Err(code)) => Err(code),
                Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("APK_OPEN_UNAVAILABLE".into()),
            },
            ApkOpenState::Opening(ticket) => crate::android_entry::apk_export_open_poll(ticket),
        };
        match status {
            Ok(None) => {
                self.apk_open = Some(open);
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Ok(Some(())) => {}
            Err(code) => self.apk.set_open_failure(&open.job, Some(code)),
        }
    }

    /// 3D 发布页：出包与上传状态取真实任务回执；当前版本未提供 3D 出包，相关操作禁用并说明原因。
    fn publish_page(&mut self, ui: &mut egui::Ui) {
        let revision = format!("r{}", self.view.head);
        let facts = PublishFacts {
            build: Build::NotRun,
            revision: &revision,
            snapshot: "",
            request: "",
            build_available: false,
            upload_available: false,
            busy: self.busy,
        };
        match self.publish.show(ui, self.map_copy, facts) {
            Some(PublishIntent::LocateWorkflow) => self.go(Place::Workflow, ui.ctx()),
            Some(PublishIntent::PromotionalMedia) => self.go(Place::Capture, ui.ctx()),
            Some(PublishIntent::ViewComponents) => self.components = Some(Default::default()),
            // 3D 目标检查、出包与平台上传的回执接入前按钮保持禁用，不会走到这里。
            Some(PublishIntent::Check | PublishIntent::Build | PublishIntent::CheckUpload | PublishIntent::UploadAgain) => {}
            Some(PublishIntent::PreviewQuality) | None => {}
        }
    }

    /// 模型与资源页：导入沿既有 ImportAssets 动作，回执到达后清掉请求并刷新资产列表。
    fn imports_page(&mut self, ui: &mut egui::Ui) {
        self.load_scene_document();
        let selected = self.view.selected.clone();
        let scene = selected.as_ref().filter(|document| document["kind"] == "scene3d")
            .map(|document| document as &serde_json::Value);
        self.scene.ensure_selection(scene_panel::objects(scene));
        if self.view.assets.is_some() {
            self.assets_requested = false;
        } else if !self.busy && !self.assets_requested {
            self.assets_requested = true;
            self.send(Action::Assets);
        }
        let receipt = self.view.asset_receipt.clone();
        if let Some((id, _)) = &receipt {
            if self.imports.request() == Some(*id) {
                self.imports.done();
                self.assets_requested = true;
                self.send(Action::Assets);
            }
        }
        let assets = self.view.assets.clone();
        let assets = assets.as_deref().map(Vec::as_slice);
        let facts = ImportFacts {
            assets,
            scene,
            object: self.scene.selected_object(),
            project: self.view.project_id.as_deref().unwrap_or(""),
            head: &self.view.head,
            notice: self.scene_notice.as_deref(),
            writable: self.available && !self.busy && !self.view.read_only,
            busy: self.busy,
        };
        #[cfg(target_os="android")]
        {
            if let Some(action)=self.imports.gallery.show(ui,self.map_copy.locale(),&facts,&self.view,false,self.map_copy){
                self.send(action);
                return
            }
            if self.imports.gallery.navigate(){
                self.go(Place::Scene,ui.ctx());
                return
            }
        }
        #[cfg(gg_android_fps)]
        {self.imports.render=self.render_state.clone();}
        if let Some(action) = self.imports.show(ui, self.map_copy, facts) {
            self.scene_notice = None;
            self.send(action);
        }
    }

    /// 试玩调参页：移动速度来自 scene3d 文档；编辑器内试玩接入前试玩按钮禁用。
    fn tuning_page(&mut self, ui: &mut egui::Ui) {
        self.load_scene_document();
        let selected = self.view.selected.clone();
        let document = selected.as_ref().filter(|document| document["kind"] == "scene3d")
            .map(|document| document as &serde_json::Value);
        let revision = format!("r{}", self.view.head);
        let facts = TuningFacts {
            document,
            revision: &revision,
            notice: self.scene_notice.as_deref(),
            playtest_available: false,
            writable: self.available && !self.busy && !self.view.read_only,
            busy: self.busy,
        };
        match self.tuning.show(ui, self.map_copy, facts) {
            Some(TuningIntent::Adopt { document, value }) => {
                let project = self.view.project_id.clone().unwrap_or_default();
                let revision = self.view.head.clone();
                let target = document.clone();
                let operation = serde_json::json!({"kind":"set_field","documentId":document,"path":"/moveSpeed","value":value});
                self.tuning.adopted();
                self.send(Action::WriteDocument { project, revision, target, operations: vec![operation], request_id: Uuid::new_v4() });
            }
            Some(TuningIntent::Leave) => self.go(Place::Scene, ui.ctx()),
            Some(TuningIntent::InspectWorkflow) => self.go(Place::Workflow, ui.ctx()),
            None => {}
        }
    }

    /// 该画板尚未实现：如实说明，不展示示例数据。
    fn pending(&mut self, ui: &mut egui::Ui) {
        let copy = self.map_copy;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("shell.pending.title"));
            design::section_note(ui, copy.t("shell.pending.note"));
        });
    }

    /// 对话入口先经过受管宿主；未提交时保留草稿，不以固定助手文案冒充模型结果。
    fn chat_page(&mut self, ui: &mut egui::Ui) {
        self.poll_opencode();
        let copy = self.map_copy;
        if self.chat_messages.is_empty() {
            self.chat_messages.push(ChatMessage {
                speaker: Speaker::Assistant,
                text: copy.t("chat.offline.assistant.1").to_owned(),
            });
        }
        let revision = format!("r{}", self.view.head);
        #[cfg(target_os="android")]
        if !self.busy&&self.opencode_pending.is_none()&&self.opencode_unconfirmed.is_none(){
            ui.horizontal_wrapped(|ui|{
                if crate::adventure_editor::button(ui,crate::adventure_copy::tr(copy.locale(),"title"),false){
                    self.open_adventure(None);
                }
                design::section_note(ui,crate::adventure_copy::tr(copy.locale(),"ai"));
            });
        }
        #[cfg(target_os="android")]
        let stages=if self.model_candidate.is_some(){self.model_stages(ui)}else{self.range_stages(ui)};
        #[cfg(not(target_os="android"))]
        let stages = Vec::new();
        let facts = ChatFacts {
            saved_revision: &revision,
            stages: &stages,
            confirm_enabled: false,
            #[cfg(target_os="android")]
            model_review: self.model_candidate.as_ref().map(|_|crate::asset3d::review::title(copy.locale())),
            #[cfg(not(target_os="android"))]
            model_review: None,
            busy: self.busy || self.opencode_pending.is_some(),
            read_scope: ReadScope::Project,
        };
        if self.opencode_pending.is_some(){ui.ctx().request_repaint_after(std::time::Duration::from_millis(120));}
        let intent = self.chat.show(ui, copy, &self.chat_messages, facts);
        match intent {
            Some(ChatIntent::Send(text)) => self.start_opencode_turn(text),
            #[cfg(target_os = "android")]
            Some(ChatIntent::CheckOriginalTask) => self.check_original(),
            #[cfg(target_os="android")]
            Some(ChatIntent::OpenTemplate) if self.range_candidate.as_ref().is_some_and(|c|c.present(&self.view)) => {
                self.go(Place::Scene,ui.ctx());
            }
            #[cfg(target_os="android")]
            Some(ChatIntent::OpenSceneProposal) => {
                if let Some(c)=self.model_candidate.as_mut(){
                    c.open();
                } else if let Some(c)=self.range_candidate.clone().filter(|c|c.current(&self.view)) {
                    self.reviewing_range=true;
                    self.send(Action::InspectRange(c));
                }
            }
            _ => {}
        }
        for text in [self.opencode_notice.as_ref().map(|(_, text)| text.as_str()),
                     (!self.notice.is_empty()).then_some(self.notice.as_str())].into_iter().flatten() {
            ui.add_space(4.);
            ui.label(RichText::new(text).size(12.).color(design::RED));
        }
        if let Some((code, _)) = &self.opencode_notice {
            ui.monospace(code);
        }
    }

    pub(super) fn start_opencode_turn(&mut self, text: String) {
        self.opencode_notice = None;
        let Some(_project) = self.view.project_id.as_deref().and_then(|value| Uuid::parse_str(value).ok()) else {
            self.opencode_notice = Some(("PROJECT_REQUIRED".into(), self.map_copy.t("chat.error.component").into()));
            self.chat.set_input(text);
            return;
        };
        if self.opencode_pending.is_some() {
            self.chat.set_input(text);
            self.opencode_notice = Some(("OPENCODE_BUSY".into(), self.map_copy.t("pBusy").into()));
            return;
        }
        if text.trim().is_empty() || text.len() > 4096 {
            self.chat.set_input(text);
            self.opencode_notice = Some(("OPENCODE_PROMPT_INVALID".into(), self.map_copy.t("chat.offline.assistant.1").into()));
            return;
        }
        #[cfg(target_os="android")]
        if self.opencode_unconfirmed.is_some() {
            // 结果未明时保留新草稿，但不允许分配另一启动号。
            self.chat.set_input(text);
            self.chat.set_phase(chat_panel::ChatPhase::Unknown);
            return;
        }
        #[cfg(target_os = "android")]
        {

            // 先核对机内请求资格。实际外发须由模型轮次再校验，打开页面不发送。
            let grant=gamegen_editor_native::opencode_agent::android::check_prompt(&text);
            if let Err(code)=grant.and_then(|_|self.view.range_context.as_ref().map(|_|()).ok_or("OPENCODE_SNAPSHOT_UNAVAILABLE".into())) {
                self.chat.set_input(text);
                self.show_opencode_failure(&gamegen_editor_native::opencode_agent::Failure::not_submitted(code));
                return;
            }
        }
        #[cfg(target_os="android")]
        {
            if crate::gameplay::resident_chat::requested(&text) {
                if !self.resident_scope(&text) {return;}
            } else {
                self.range_candidate=None;
                self.model_candidate=None;
                self.chat.set_phase(chat_panel::ChatPhase::Consult);
                self.phone.submitting();
                self.chat_messages=vec![ChatMessage{speaker:Speaker::User,text:text.clone()}];
            }
        }
        let local_session_id = self.opencode_local_session.unwrap_or_else(Uuid::new_v4);
        self.submit_opencode(local_session_id, Some(text), self.opencode_local_session.is_none());
    }

    fn submit_opencode(&mut self, local_session_id: Uuid, text: Option<String>, creating: bool) {
        self.opencode_notice = None;
        let project = self.view.project_id.as_deref().and_then(|value| Uuid::parse_str(value).ok());
        let request_id = Uuid::new_v4();
        let method = if creating {
            gamegen_editor_native::opencode_agent::Method::CreateSession { local_session_id }
        } else {
            gamegen_editor_native::opencode_agent::Method::SendMessage {
                local_session_id,
                text: text.clone().unwrap_or_default(),
            }
        };
        let Some(project) = project else {
            self.chat.set_input(text.unwrap_or_default());
            self.opencode_notice = Some(("PROJECT_REQUIRED".into(), self.map_copy.t("chat.error.component").into()));
            return;
        };
        #[cfg(target_os="android")]
        let method=if !creating {
            let Some((snapshot,catalog))=self.view.range_context.clone() else {
                self.chat.set_input(text.unwrap_or_default());
                return self.show_opencode_failure(&gamegen_editor_native::opencode_agent::Failure::not_submitted("OPENCODE_SNAPSHOT_UNAVAILABLE"));
            };
            gamegen_editor_native::opencode_agent::Method::AndroidRange{
                local_session_id,text:text.clone().unwrap_or_default(),branch:self.view.branch_id.clone().unwrap_or_default(),
                revision:self.view.head.clone(),snapshot,catalog,
            }
        } else {method};
        let request = gamegen_editor_native::opencode_agent::Request { request_id, project_id: project, method };
        let pending = OpenCodePending {
            local_session_id, request_id, text, creating,
            #[cfg(target_os = "android")]
            original_request_id: None,
            #[cfg(target_os = "android")]
            restoring_play: false,
        };
        let submitted = self.opencode.as_ref().map(|controller| controller.submit(request));
        match submitted {
            Some(Ok(())) => {
                #[cfg(target_os="android")]
                if !creating && let Some(msg)=pending.text.as_deref().filter(|m|crate::gameplay::resident_chat::requested(m)) {
                    self.bind_resident_turn(msg,request_id);
                }
                self.opencode_pending = Some(pending)
            },
            Some(Err(failure)) => {
                self.chat.set_input(pending.text.unwrap_or_default());
                self.show_opencode_failure(&failure);
            }
            None => {
                self.chat.set_input(pending.text.unwrap_or_default());
                self.show_opencode_failure(&gamegen_editor_native::opencode_agent::Failure::not_submitted("OPENCODE_HOST_UNAVAILABLE"));
            }
        }
    }

    fn show_opencode_failure(&mut self, failure: &gamegen_editor_native::opencode_agent::Failure) {
        use gamegen_editor_native::opencode_agent::Submission;
        self.chat.set_phase(if failure.outcome == Submission::NotSubmitted {
            chat_panel::ChatPhase::Offline
        } else {
            chat_panel::ChatPhase::Unknown
        });
        self.opencode_notice = Some((failure.code.clone(), self.map_copy.t(failure.message_key()).into()));
    }

    pub(super) fn poll_opencode(&mut self) {
        let project = self.view.project_id.as_deref().and_then(|value| Uuid::parse_str(value).ok());
        if self.opencode_project != project {
            self.opencode = None;
            self.opencode_project = project;
            self.chat_messages.clear();
            #[cfg(target_os="android")]
            let _=self.chat.take_input();
            self.opencode_capabilities = None;
            self.opencode_local_session = None;
            self.opencode_pending = None;
            #[cfg(target_os = "android")]
            {
                self.opencode_unconfirmed = None;
                self.range_candidate=None;
                self.model_candidate=None;
                self.reviewing_range=false;
                self.chat.set_phase(chat_panel::ChatPhase::Offline);
            }
            self.opencode_notice = None;
        }
        if project.is_some() && self.opencode.is_none() && self.place == shell::Place::Chat {
            #[cfg(target_os="android")]
            if let Some(id)=project {
                self.opencode=Some(gamegen_editor_native::opencode_agent::Controller::start_android(self.projects_root.clone(),id));
                if self.opencode_local_session.is_none() && self.opencode_unconfirmed.is_none()
                    && let Some((local_session_id,request_id))=gamegen_editor_native::opencode_agent::android::last_range(&self.projects_root,id) {
                    self.opencode_unconfirmed=Some(OpenCodePending{local_session_id,request_id,
                        creating:false,text:None,original_request_id:None,restoring_play:false});
                    self.check_original();
                }
            }
            #[cfg(not(target_os="android"))]
            {
                let Some(private_root) = self.projects_root.parent() else { return };
                self.opencode = Some(gamegen_editor_native::opencode_agent::Controller::start(private_root.to_path_buf(), None));
            }
        }
        let Some(controller) = self.opencode.as_mut() else { return };
        let responses = controller.poll();
        #[cfg(target_os = "android")]
        let disconnected = controller.disconnected();
        for response in responses {
            match response {
                gamegen_editor_native::opencode_agent::Response::Capabilities(result) => {
                    if matches!(&result, Ok(value) if value.runtime_ready && value.model_ready)
                        && self.chat.phase() == chat_panel::ChatPhase::Offline {
                        self.chat.set_phase(chat_panel::ChatPhase::Consult);
                    }
                    self.opencode_capabilities = Some(result);
                }
                gamegen_editor_native::opencode_agent::Response::Finished { request_id, result } => {
                    let Some(pending) = self.opencode_pending.take_if(|value| value.request_id == request_id) else { continue };
                    #[cfg(target_os = "android")]
                    {
                        if pending.restoring_play {
                            if let Ok(value) = &result { self.finish_play_recovery(&pending, value); }
                            continue;
                        }
                        let known=pending.original_request_id.and_then(|original|{
                            if pending.creating{return None;}
                            let data=&result.as_ref().ok()?["data"];
                            // 居民对话留在本局，不写入项目制作主对话。
                            if data["proposalSchema"]==crate::gameplay::resident_chat::schema()
                                || data["proposalSchema"].as_str().is_some_and(crate::gameplay::resident_chat::previous)
                                || pending.text.as_deref().is_some_and(crate::gameplay::resident_chat::requested) {return None;}
                            let hash=data["resultHash"].as_str()?.to_owned();
                            Some((original,pending.local_session_id,hash))
                        });
                        self.finish_android_chat(pending,result);
                        if let (Some(project),Some((request,local,hash)))=(project,known)
                            && self.opencode_unconfirmed.is_none() && self.opencode_notice.is_none(){
                            self.phone.readback(project,request,local,hash);
                        }
                    }
                    #[cfg(not(target_os = "android"))]
                    match result {
                        Err(failure) => {
                            if failure.outcome == gamegen_editor_native::opencode_agent::Submission::NotSubmitted {
                                self.chat.set_input(pending.text.unwrap_or_default());
                            }
                            self.show_opencode_failure(&failure);
                        }
                        Ok(value) if value["ok"] == true => {
                            self.opencode_local_session = Some(pending.local_session_id);
                            if pending.creating && let Some(text) = pending.text {
                                self.submit_opencode(pending.local_session_id, Some(text), false);
                            } else {
                                if let Some(text) = pending.text {
                                    self.chat_messages.push(ChatMessage { speaker: Speaker::User, text });
                                }
                                self.chat.set_phase(chat_panel::ChatPhase::Consult);
                                self.opencode_notice = None;
                            }
                        }
                        Ok(_) => self.show_opencode_failure(&gamegen_editor_native::opencode_agent::Failure {
                            code: "OPENCODE_REPLY_INVALID".into(),
                            outcome: gamegen_editor_native::opencode_agent::Submission::SubmittedUnknown,
                            retryable: false,
                        }),
                    }
                }
            }
        }
        #[cfg(target_os = "android")]
        if disconnected && let Some(pending) = self.opencode_pending.take() {
            // 后台已收件但断开，不能当作未提交。重建控制器仅用于用户发起的查询。
            self.opencode = None;
            self.opencode_capabilities = None;
            if !pending.restoring_play {
                self.keep_original(pending, "OPENCODE_HOST_UNAVAILABLE".into());
            }
        }
    }

    /// 既有场景编辑页（工具栏、文档列表、检查器）。新场景画板接入前，
    /// 它作为「场景」页内容保留历史记录、组件、地图、撤销重做等全部既有能力。
    fn legacy_editor(&mut self, ui: &mut egui::Ui) {
        let open = self.view.project_id.is_some();
        let dirty = self.dirty();
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("GameGen");
                egui::ComboBox::from_id_salt("editor-language")
                    .selected_text(map_copy::LANGUAGES[self.map_copy.locale()])
                    .show_ui(ui, |ui| {
                        for (i, label) in map_copy::LANGUAGES.iter().enumerate() {
                            if ui
                                .selectable_label(i == self.map_copy.locale(), *label)
                                .clicked()
                                && let Err(e) = self.map_copy.select(i, &self.projects_root)
                            {
                                self.notice = e;
                            }
                        }
                    });
                if ui
                    .add_enabled(
                        !dirty && !self.busy,
                        egui::Button::new(self.map_copy.t("sComponents")),
                    )
                    .clicked()
                {
                    self.components = Some(Default::default());
                }
                if open {
                    ui.separator();
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("hTitle")),
                        )
                        .clicked()
                    {
                        self.open_versions();
                    }
                    let writable = self.available && !self.busy && !self.view.read_only;
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("xTitle")),
                        )
                        .clicked()
                    {
                        self.view.exports = None;
                        self.exports = Some(Default::default());
                        self.send(Action::ExportCatalog);
                    }
                    let selected_graph = self
                        .view
                        .selected
                        .as_ref()
                        .is_some_and(|d| d["kind"] == "graph" && d["schemaVersion"] == 2);
                    for (key, workflow) in [("gBehavior", false), ("gWorkflow", true)] {
                        if selected_graph && workflow {
                            continue;
                        }
                        let label = if selected_graph {
                            self.map_copy.t("gTitle")
                        } else {
                            self.map_copy.t(key)
                        };
                        if ui
                            .add_enabled(!dirty && !self.busy, egui::Button::new(label))
                            .clicked()
                        {
                            self.graph =
                                Some(crate::graph_panel::GraphPanel::open(&self.view, workflow));
                            self.send(Action::GraphCatalog);
                        }
                    }
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("library")),
                        )
                        .clicked()
                    {
                        self.assets = Some(crate::asset_panel::AssetPanel::default());
                        self.send(Action::Assets);
                    }
                    if let (Some(project), Some(branch)) =
                        (&self.view.project_id, &self.view.branch_id)
                        && ui
                            .add_enabled(
                                !dirty && !self.busy,
                                egui::Button::new(self.map_copy.t("map_title")),
                            )
                            .clicked()
                    {
                        self.map_notice = None;
                        self.map = Some(Workspace::open(
                            self.projects_root.clone(),
                            project.clone(),
                            branch.clone(),
                            self.view.head.clone(),
                            ui.ctx(),
                        ));
                    }
                    if ui
                        .add_enabled(
                            writable && dirty && !self.draft.trim().is_empty(),
                            egui::Button::new(self.map_copy.t("aSave")),
                        )
                        .clicked()
                    {
                        self.send(Action::Rename(self.draft.clone()));
                    }
                    if ui
                        .add_enabled(
                            dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("aDiscard")),
                        )
                        .clicked()
                    {
                        self.draft = self.saved_name().to_owned();
                    }
                    if ui
                        .add_enabled(
                            writable && !dirty && self.view.undo,
                            egui::Button::new(self.map_copy.t("aUndo")),
                        )
                        .clicked()
                    {
                        self.send(Action::Undo);
                    }
                    if ui
                        .add_enabled(
                            writable && !dirty && self.view.redo,
                            egui::Button::new(self.map_copy.t("aRedo")),
                        )
                        .clicked()
                    {
                        self.send(Action::Redo);
                    }
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("aReload")),
                        )
                        .clicked()
                    {
                        self.send(Action::Refresh);
                    }
                    if ui
                        .add_enabled(
                            !dirty && !self.busy,
                            egui::Button::new(self.map_copy.t("pClose")),
                        )
                        .clicked()
                    {
                        self.send(Action::Close);
                    }
                }
                if self.busy {
                    ui.spinner();
                }
            });
        });
        if !self.notice.trim().is_empty() {
            egui::Panel::bottom("status").show(ui, |ui| {
                ui.label(&self.notice);
            });
        }
        if open {
            egui::Panel::left("documents")
                .default_size(270.0)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!self.busy, |ui| self.documents(ui));
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_enabled_ui(self.available && !self.busy, |ui| {
                if open {
                    self.inspector(ui);
                } else {
                    self.projects(ui);
                }
            });
        });
    }
}
