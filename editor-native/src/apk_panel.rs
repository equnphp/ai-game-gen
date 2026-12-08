//! APK 目标页（SUR-WN-057）与构建预检、产物详情页（SUR-WN-05x）。
//! 目标配置来自 project.export@2 文档，签名身份与安装代次来自本机只读核验；
//! 进度与结果只来自 APK 导出作业的事件，不用示例数据冒充结果。页面按设计稿的字级、间距与配色排布。
use crate::{
    apk_export::view::{Event, Facts, Run, Signing},
    design::{self, ButtonKind, Tone, INK, LINE, PAPER},
    export_panel::Catalog,
    map_copy::Copy,
    project::Snapshot,
};
use eframe::egui::{self, RichText, Stroke};
use serde_json::{Value, json};
use std::{
    sync::mpsc::{Receiver, Sender, channel},
    time::Duration,
};
use uuid::Uuid;

/// 设计稿的次要文字色 #6A7B93。
const SUBDUED: egui::Color32 = egui::Color32::from_rgb(106, 123, 147);
/// 提示卡底色：警示 #FFF6E5，错误 #FFF0F2。
const WARN_CARD: egui::Color32 = egui::Color32::from_rgb(255, 246, 229);
const ERROR_CARD: egui::Color32 = egui::Color32::from_rgb(255, 240, 242);
/// 只读字段底色 #F5F7FB。
const READ_ONLY: egui::Color32 = egui::Color32::from_rgb(245, 247, 251);
/// 导出作业的七个阶段，顺序与作业库一致。
const STAGES: [(&str, &str); 7] = [
    ("prepare", "apk.stage.prepare"),
    ("compile", "apk.stage.compile"),
    ("project", "apk.stage.project"),
    ("assemble", "apk.stage.assemble"),
    ("sign", "apk.stage.sign"),
    ("verify", "apk.stage.verify"),
    ("publish", "apk.stage.publish"),
];

/// 目标文档的编辑草稿；保存时按字段与初始正文比较，只提交实际改动。
#[derive(Clone, Debug, PartialEq)]
struct Draft {
    doc: String,
    version: String,
    initial: Value,
    name: String,
    package: String,
    version_name: String,
    version_code: String,
    scene: String,
    orientation: String,
    width: String,
    height: String,
    fit: String,
}

/// u32 解析失败或为 0 都视为无效，供版本号与参考尺寸共用。
fn positive(text: &str) -> bool {
    text.parse::<u32>().is_ok_and(|value| value > 0)
}

impl Draft {
    fn new(doc: &str, version: &str, body: &Value) -> Self {
        let text = |pointer: &str| body.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned();
        Self {
            doc: doc.into(),
            version: version.into(),
            initial: body.clone(),
            name: text("/appDisplayName"),
            package: text("/identity/packageId"),
            version_name: text("/identity/versionName"),
            version_code: body.pointer("/identity/versionCode").and_then(Value::as_u64).unwrap_or(1).to_string(),
            scene: text("/entryScene/id"),
            orientation: text("/display/orientation"),
            width: body.pointer("/display/width").and_then(Value::as_u64).unwrap_or(1280).to_string(),
            height: body.pointer("/display/height").and_then(Value::as_u64).unwrap_or(720).to_string(),
            fit: text("/display/fit"),
        }
    }

    fn initial_text(&self, pointer: &str) -> &str {
        self.initial.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
    }

    fn changed(&self) -> bool {
        self.name != self.initial_text("/appDisplayName")
            || self.package != self.initial_text("/identity/packageId")
            || self.version_name != self.initial_text("/identity/versionName")
            || self.version_code != self.initial["identity"]["versionCode"].as_u64().unwrap_or(1).to_string()
            || self.scene != self.initial_text("/entryScene/id")
            || self.orientation != self.initial_text("/display/orientation")
            || self.width != self.initial["display"]["width"].as_u64().unwrap_or(1280).to_string()
            || self.height != self.initial["display"]["height"].as_u64().unwrap_or(720).to_string()
            || self.fit != self.initial_text("/display/fit")
    }

    /// 保存前的本地校验，返回第一个不合格的字段名；提交后仍由 Core 做完整校验。
    fn issue(&self, copy: Copy) -> Option<&'static str> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Some(copy.t("apk.f.name"));
        }
        // Android 包名：至少两段，每段以小写字母开头，只含小写字母、数字与下划线。
        let package = self.package.trim();
        let valid_package = package.len() <= 255
            && package.split('.').count() >= 2
            && package.split('.').all(|part| {
                part.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                    && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            });
        if !valid_package {
            return Some(copy.t("apk.f.package"));
        }
        if self.version_name.trim().is_empty() || self.version_name.chars().count() > 80 {
            return Some(copy.t("apk.f.versionName"));
        }
        if !positive(&self.version_code) {
            return Some(copy.t("apk.f.versionCode"));
        }
        if !positive(&self.width) {
            return Some(copy.t("apk.f.width"));
        }
        if !positive(&self.height) {
            return Some(copy.t("apk.f.height"));
        }
        None
    }

    /// 与初始正文逐对象比较，生成 Core 的 set_field 操作；未改动的对象不提交。
    fn operations(&self) -> Vec<Value> {
        let mut next = self.initial.clone();
        next["appDisplayName"] = json!(self.name.trim());
        next["identity"]["packageId"] = json!(self.package.trim());
        next["identity"]["versionName"] = json!(self.version_name.trim());
        if let Ok(code) = self.version_code.trim().parse::<u32>() {
            next["identity"]["versionCode"] = json!(code);
        }
        next["entryScene"]["id"] = json!(self.scene);
        next["display"]["orientation"] = json!(self.orientation);
        if let Ok(width) = self.width.trim().parse::<u32>() {
            next["display"]["width"] = json!(width);
        }
        if let Ok(height) = self.height.trim().parse::<u32>() {
            next["display"]["height"] = json!(height);
        }
        next["display"]["fit"] = json!(self.fit);
        [
            ("/appDisplayName", &next["appDisplayName"], &self.initial["appDisplayName"]),
            ("/identity", &next["identity"], &self.initial["identity"]),
            ("/display", &next["display"], &self.initial["display"]),
            ("/entryScene", &next["entryScene"], &self.initial["entryScene"]),
        ]
        .into_iter()
        .filter(|(_, value, before)| value != before)
        .map(|(path, value, _)| {
            json!({"kind":"set_field","documentId":self.doc,"path":path,"value":value})
        })
        .collect()
    }
}

pub(crate) enum Intent {
    Save {
        project: String,
        revision: String,
        doc: String,
        operations: Vec<Value>,
        request_id: Uuid,
    },
    Build(Sender<Event>),
    Components,
    CreateSigning,
    Refresh,
    /// 用户要求打开已写出的文档；能否打开由系统决定。
    OpenDocument(String),
    /// 关闭结果页回到目标设置。
    BackToSettings,
}

#[derive(Default)]
pub(crate) struct Panel {
    draft: Option<Draft>,
    /// 当前展开选项的字段键：scene、orientation 或 fit。
    choice: Option<&'static str>,
    signing_confirm: bool,
    saving: Option<Uuid>,
    receiver: Option<Receiver<Event>>,
    run: Option<Run>,
    result_open: bool,
    log_open: bool,
    message: Option<String>,
}

impl Panel {
    /// 每帧取出后台作业的事件；作业未结束时持续重绘。
    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        let mut finished = false;
        if let Some(receiver) = &self.receiver {
            loop {
                match receiver.try_recv() {
                    Ok(Event::Started { job }) => {
                        self.run = Some(Run { job, stages: Vec::new(), result: None });
                    }
                    Ok(Event::Stage { job, stage, state }) => {
                        if let Some(run) = self.run.as_mut().filter(|run| run.job == job) {
                            match run.stages.iter_mut().position(|(name, _)| *name == stage) {
                                Some(index) => run.stages[index].1 = state,
                                None => run.stages.push((stage, state)),
                            }
                        }
                    }
                    Ok(Event::Finished { job, result }) => {
                        if let Some(run) = self.run.as_mut().filter(|run| run.job == job) {
                            run.result = Some(result);
                        }
                        finished = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        if finished {
            self.receiver = None;
            self.result_open = true;
            self.log_open = false;
        }
        if self.receiver.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    /// 目标文档有未保存修改时阻止离开与构建。
    pub(crate) fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::changed)
    }

    /// 后台作业仍在执行时阻止离开与切换工程。
    pub(crate) fn running(&self) -> bool {
        self.receiver.is_some()
    }

    /// 系统返回先收起页面内的展开项：结果页回到目标设置、收起选项与签名确认；作业运行中保留当前页。
    pub(crate) fn dismiss_overlay(&mut self) -> bool {
        if self.running() {
            return true;
        }
        if self.result_open {
            self.result_open = false;
            self.log_open = false;
            return true;
        }
        if self.choice.take().is_some() {
            return true;
        }
        self.signing_confirm && {
            self.signing_confirm = false;
            true
        }
    }

    pub(crate) fn receive(&mut self, view: &Snapshot, result: &Result<String, String>) {
        if let Err(error) = result {
            self.message = Some(error.clone());
        }
        if let Some((id, _)) = &view.document_receipt
            && self.saving == Some(*id)
        {
            self.saving = None;
            self.draft = None;
            self.choice = None;
        }
    }

    /// 目标文档变化（保存回执或重新打开工程）时重建草稿；保存中的请求保留到回执到达。
    pub(crate) fn sync(&mut self, facts: &Facts) {
        if self.saving.is_some() {
            return;
        }
        let stale = match (&self.draft, &facts.target) {
            (None, Some(_)) => true,
            (Some(_), None) => true,
            (Some(draft), Some((doc, version, _))) => draft.doc != *doc || draft.version != *version,
            (None, None) => false,
        };
        if stale {
            self.draft = facts.target.as_ref().map(|(doc, version, body)| Draft::new(doc, version, body));
            self.choice = None;
        }
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        copy: Copy,
        view: &Snapshot,
        facts: &Facts,
        busy: bool,
        catalog: Option<&Catalog>,
    ) -> Option<Intent> {
        let mut intent = None;
        ui.style_mut().visuals = egui::Visuals::light();
        egui::ScrollArea::vertical()
            .id_salt("apk_target_page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(15.);
                ui.horizontal(|ui| {
                    ui.add_space(17.);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(0.));
                        ui.spacing_mut().item_spacing.y = 0.;
                        if self.result_open && self.run.as_ref().is_some_and(|run| run.result.is_some()) {
                            self.result_page(ui, copy, view, &mut intent);
                        } else if self.receiver.is_some() {
                            self.progress_page(ui, copy, view);
                        } else {
                            self.settings_page(ui, copy, view, facts, busy, catalog, &mut intent);
                        }
                    });
                    ui.add_space(17.);
                });
                ui.add_space(12.);
            });
        intent
    }

    /// 目标设置：可编辑字段、本机事实与保存/构建操作；缺组件或签名时给出逐项修复入口。
    fn settings_page(
        &mut self,
        ui: &mut egui::Ui,
        copy: Copy,
        view: &Snapshot,
        facts: &Facts,
        busy: bool,
        catalog: Option<&Catalog>,
        intent: &mut Option<Intent>,
    ) {
        header(ui, copy.t("apk.page.title"), copy.t("apk.page.note"));
        let Some(mut draft) = self.draft.take() else {
            if state_card(
                ui,
                copy,
                Tone::Warn,
                copy.t("apk.s.notConfigured"),
                copy.t("apk.s.notConfigured.note"),
                "",
                &[("apk.b.refresh", ButtonKind::Primary)],
            ) == Some("apk.b.refresh")
            {
                *intent = Some(Intent::Refresh);
            }
            return;
        };
        let installation = facts
            .installation
            .clone()
            .unwrap_or(Err("APK_INSTALLATION_NOT_CHECKED".into()));
        let missing_components = installation.is_err();
        let missing_signing = !matches!(facts.signing, Signing::Ready(_));
        if missing_components || missing_signing {
            if let Err(code) = &installation {
                ui.add_space(8.);
                ui.label(RichText::new(code.as_str()).size(11.).color(SUBDUED));
            }
            // 缺组件或签名时在字段上方给出逐项修复入口；构建按钮保持不可用。
            let mut actions: Vec<(&'static str, ButtonKind)> = Vec::new();
            if missing_components {
                actions.push(("apk.b.components", ButtonKind::Primary));
            }
            if missing_signing {
                let kind = if missing_components { ButtonKind::Default } else { ButtonKind::Primary };
                actions.push(("apk.b.signing", kind));
            }
            match state_card(
                ui,
                copy,
                Tone::Warn,
                copy.t("apk.s.missing"),
                copy.t("apk.s.missing.note"),
                copy.t("apk.s.missing.sub"),
                &actions,
            ) {
                Some("apk.b.components") => *intent = Some(Intent::Components),
                Some("apk.b.signing") => self.signing_confirm = true,
                _ => {}
            }
            if self.signing_confirm && matches!(facts.signing, Signing::Absent) {
                ui.add_space(4.);
                ui.label(RichText::new(copy.t("apkKeyScope")).size(11.).color(SUBDUED));
                ui.horizontal_wrapped(|ui| {
                    if ui.add(design::button(copy.t("apkCreateIdentity"), None, ButtonKind::Primary)).clicked() {
                        self.signing_confirm = false;
                        *intent = Some(Intent::CreateSigning);
                    }
                    if ui.add(design::button(copy.t("aCancel"), None, ButtonKind::Default)).clicked() {
                        self.signing_confirm = false;
                    }
                });
                ui.add_space(12.);
            }
        }
        if let Some(message) = self.message.take() {
            ui.label(RichText::new(message).size(12.).color(design::RED));
        }
        let editable = !busy && !view.read_only;
        let changed = draft.changed();
        text_field(ui, copy.t("apk.f.name"), copy.t("apk.v.na"), &mut draft.name, editable);
        text_field(ui, copy.t("apk.f.package"), copy.t("apk.v.na"), &mut draft.package, editable);
        text_field(ui, copy.t("apk.f.versionName"), copy.t("apk.v.na"), &mut draft.version_name, editable);
        text_field(ui, copy.t("apk.f.versionCode"), copy.t("apk.h.integer"), &mut draft.version_code, editable);
        static_field(ui, copy.t("apk.f.icon"), copy.t("apk.v.defaultIcon"), copy.t("apk.h.pixels"), false);
        static_field(ui, copy.t("apk.f.splash"), copy.t("apk.v.defaultSplash"), copy.t("apk.h.pixelsOnly"), false);
        // 启动场景取工程内已保存的场景文档；没有可选场景时沿用项目指定入口。
        let scenes: Vec<(String, String)> = catalog.map(|catalog| catalog.scenes().to_vec()).unwrap_or_default();
        let scene_label = scenes
            .iter()
            .find(|(id, _)| id == &draft.scene)
            .or(if draft.scene.is_empty() { scenes.first() } else { None })
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| copy.t("apk.v.projectScene").to_owned());
        choice_field(
            ui,
            "scene",
            copy.t("apk.f.scene"),
            copy.t("apk.v.na"),
            &scene_label,
            &mut draft.scene,
            &mut self.choice,
            editable,
            &scenes.iter().map(|(id, name)| (name.clone(), id.clone())).collect::<Vec<_>>(),
        );
        choice_field(
            ui,
            "orientation",
            copy.t("apk.f.orientation"),
            copy.t("apk.h.projectDirection"),
            copy.t(&draft.orientation),
            &mut draft.orientation,
            &mut self.choice,
            editable,
            &["auto", "landscape", "portrait"].iter().map(|key| (copy.t(key).to_owned(), (*key).to_owned())).collect::<Vec<_>>(),
        );
        text_field(ui, copy.t("apk.f.width"), copy.t("apk.h.logical"), &mut draft.width, editable);
        text_field(ui, copy.t("apk.f.height"), copy.t("apk.h.logical"), &mut draft.height, editable);
        choice_field(
            ui,
            "fit",
            copy.t("apk.f.fit"),
            copy.t("apk.h.preset"),
            copy.t(&draft.fit),
            &mut draft.fit,
            &mut self.choice,
            editable,
            &["contain", "cover", "expand"].iter().map(|key| (copy.t(key).to_owned(), (*key).to_owned())).collect::<Vec<_>>(),
        );
        self.draft = Some(draft.clone());
        static_field(ui, copy.t("apk.f.input"), copy.t("apk.v.primaryTouch"), copy.t("apk.v.na"), false);
        group_box(
            ui,
            copy.t("apk.f.permissions"),
            &[(copy.t("apk.v.current"), copy.t("apk.v.none")), (copy.t("apk.v.extra"), copy.t("apk.v.none"))],
            copy,
        );
        group_box(
            ui,
            copy.t("apk.f.network"),
            &[(copy.t("apk.v.current"), copy.t("apk.v.none")), (copy.t("apk.v.extra"), copy.t("apk.v.none"))],
            copy,
        );
        static_field(ui, copy.t("apk.f.environment"), copy.t("apk.v.offlineEnv"), copy.t("apk.v.na"), false);
        static_field(ui, copy.t("apk.f.privacy"), copy.t("apk.v.viewProject"), copy.t("apk.v.na"), true);
        let signing_value = match &facts.signing {
            Signing::Ready(fingerprint) => short_fingerprint(fingerprint),
            Signing::Absent => copy.t("apk.v.signingAbsent").to_owned(),
            Signing::Error(code) => code.clone(),
            _ => "…".into(),
        };
        static_field(ui, copy.t("apk.f.signing"), &signing_value, copy.t("apk.h.certificate"), false);
        static_field(ui, copy.t("apk.f.buildType"), copy.t("apk.v.debugBuild"), copy.t("apk.v.na"), false);
        let generation = match &installation {
            Ok(value) if value.is_empty() => copy.t("apk.v.ready").to_owned(),
            Ok(value) => value.clone(),
            Err(code) => code.clone(),
        };
        group_box(
            ui,
            copy.t("apk.f.components"),
            &[(copy.t("apk.v.current"), generation.as_str()), (copy.t("apk.v.extra"), copy.t("apk.v.none"))],
            copy,
        );
        let offline = if installation.is_ok() { copy.t("apk.v.ready") } else { copy.t("apk.v.notReady") };
        group_box(
            ui,
            copy.t("apk.f.offline"),
            &[(copy.t("apk.v.current"), offline), (copy.t("apk.v.extra"), copy.t("apk.v.none"))],
            copy,
        );
        // 保存与构建：有未保存修改时只允许保存；组件、签名与草稿都就绪后才允许构建。
        ui.add_space(14.);
        let issue = draft.issue(copy);
        if let Some(field) = issue.filter(|_| changed) {
            ui.label(RichText::new(field).size(11.).color(design::RED));
            ui.add_space(4.);
        }
        let save_enabled = editable && changed && issue.is_none();
        if wide_button(ui, copy.t("apk.b.save"), save_enabled, ButtonKind::Primary) {
            let request_id = Uuid::new_v4();
            self.saving = Some(request_id);
            *intent = Some(Intent::Save {
                project: view.project_id.clone().unwrap_or_default(),
                revision: view.head.clone(),
                doc: draft.doc.clone(),
                operations: draft.operations(),
                request_id,
            });
        }
        ui.add_space(11.);
        let build_enabled = editable && !changed && installation.is_ok() && matches!(facts.signing, Signing::Ready(_));
        if wide_button(ui, copy.t("apk.b.build"), build_enabled, ButtonKind::Default) {
            let (send, receive) = channel();
            self.receiver = Some(receive);
            self.run = None;
            self.result_open = false;
            *intent = Some(Intent::Build(send));
        }
        if !build_enabled && !busy {
            // 构建不可用时写明原因：未保存、缺签名或缺组件。
            let reason = if changed {
                copy.t("apk.s.unsaved.note")
            } else if missing_signing {
                copy.t("apk.v.signingAbsent")
            } else {
                copy.t("apk.v.notReady")
            };
            ui.add_space(8.);
            ui.label(RichText::new(reason).size(10.).color(SUBDUED));
        }
    }

    /// 构建进行中：七个阶段逐项显示真实状态，完成前不显示结果。
    fn progress_page(&mut self, ui: &mut egui::Ui, copy: Copy, view: &Snapshot) {
        header(ui, copy.t("apk.build.title"), copy.t("apk.build.note"));
        ui.add_space(14.);
        let run = self.run.clone().unwrap_or_default();
        for (stage, key) in STAGES {
            let state = run
                .stages
                .iter()
                .find(|(name, _)| *name == stage)
                .map(|(_, state)| *state)
                .unwrap_or("PREPARED");
            stage_card(ui, copy, copy.t(key), state);
            ui.add_space(9.);
        }
        property_header(ui, copy, 1);
        ui.add_space(6.);
        property_row(
            ui,
            copy.t("apk.build.snapshot"),
            &format!("r{} · {}", view.head, short_job(&run.job)),
        );
        ui.add_space(30.);
        wide_button(ui, copy.t("apk.b.locate"), false, ButtonKind::Primary);
    }

    /// 产物详情：成功时列出目标、摘要与写出位置；失败时列出未完成阶段与诊断。
    fn result_page(&mut self, ui: &mut egui::Ui, copy: Copy, view: &Snapshot, intent: &mut Option<Intent>) {
        header(ui, copy.t("apk.result.title"), copy.t("apk.result.title"));
        let Some(run) = self.run.clone() else { return };
        let Ok(report) = run.result.clone().unwrap_or_else(|| Err("APK_RESULT_UNAVAILABLE".into())) else {
            self.failure(ui, copy, view, &run, intent);
            return;
        };
        let publish = report["stages"]
            .as_array()
            .and_then(|stages| stages.iter().find(|row| row["stage"] == "publish"))
            .map(|row| row["receipt"].clone())
            .unwrap_or(Value::Null);
        let verify = report["stages"]
            .as_array()
            .and_then(|stages| stages.iter().find(|row| row["stage"] == "verify"))
            .map(|row| row["receipt"].clone())
            .unwrap_or(Value::Null);
        let complete = report["outcome"]["completedThrough"] == "publish";
        ui.add_space(14.);
        // 摘要行：文件名与对应的工程修订。
        let name = view.name.clone();
        ui.add_space(3.);
        ui.label(RichText::new(format!("{name}.apk")).size(12.).strong().color(INK));
        ui.add_space(2.);
        ui.label(
            RichText::new(format!("{} r{}", copy.t("apk.result.generated"), view.head))
                .size(11.)
                .color(SUBDUED),
        );
        ui.add_space(12.);
        info_card(ui, copy.t("apk.result.manifest"), copy.t("apk.result.manifestNote"));
        ui.add_space(9.);
        info_card(ui, copy.t("apk.result.resources"), copy.t("apk.result.resourcesNote"));
        ui.add_space(9.);
        info_card(ui, copy.t("apk.result.runtime"), copy.t("apk.result.runtimeNote"));
        ui.add_space(14.);
        if complete {
            let certificate = publish["certificateSha256"].as_str().or(verify["certificateSha256"].as_str()).unwrap_or("—");
            let rows = [
                (copy.t("apk.result.actual"), copy.t("apk.v.viewProject").to_owned()),
                (copy.t("apk.result.bytes"), format!("{} B", publish["readbackBytes"].as_u64().unwrap_or_default())),
                ("SHA-256", publish["readbackSha256"].as_str().unwrap_or("—").to_owned()),
                (copy.t("apk.result.location"), publish["grantLocator"].as_str().unwrap_or("—").to_owned()),
                (copy.t("apk.result.certificate"), certificate.to_owned()),
            ];
            property_header(ui, copy, 5);
            ui.add_space(6.);
            for (key, value) in rows {
                property_row(ui, key, &value);
            }
            ui.add_space(14.);
            let picked = state_card(
                ui,
                copy,
                Tone::Ok,
                copy.t("apk.result.complete"),
                copy.t("apk.result.completeNote"),
                copy.t("apk.result.completeSub"),
                &[("apk.result.open", ButtonKind::Primary), ("apk.result.keepEditing", ButtonKind::Default)],
            );
            if picked == Some("apk.result.open")
                && let Some(locator) = publish["grantLocator"].as_str().filter(|v| !v.is_empty())
            {
                *intent = Some(Intent::OpenDocument(locator.to_owned()));
            }
            if picked == Some("apk.result.keepEditing") {
                self.result_open = false;
                *intent = Some(Intent::BackToSettings);
            }
            ui.add_space(30.);
            wide_button(ui, copy.t("apk.result.openLocal"), true, ButtonKind::Primary);
            return;
        }
        self.failure(ui, copy, view, &run, intent);
    }

    fn failure(&mut self, ui: &mut egui::Ui, copy: Copy, view: &Snapshot, run: &Run, intent: &mut Option<Intent>) {
        let error = run.result.as_ref().and_then(|result| result.as_ref().err().cloned()).unwrap_or_default();
        let report = run.result.as_ref().and_then(|result| result.as_ref().ok()).cloned().unwrap_or(Value::Null);
        let failed: Vec<&Value> = report["stages"]
            .as_array()
            .map(|stages| stages.iter().filter(|row| row["state"] == "FAILED").collect())
            .unwrap_or_default();
        property_header(ui, copy, 1);
        ui.add_space(6.);
        property_row(ui, copy.t("apk.result.actual"), &format!("r{} · {}", view.head, short_job(&run.job)));
        ui.add_space(14.);
        let picked = state_card(
            ui,
            copy,
            Tone::Error,
            copy.t("apk.result.incomplete"),
            copy.t("apk.result.incompleteNote"),
            copy.t("apk.result.incompleteSub"),
            &[("apk.result.log", ButtonKind::Primary), ("apk.result.fixAgain", ButtonKind::Default)],
        );
        if picked == Some("apk.result.log") {
            self.log_open = !self.log_open;
        }
        if picked == Some("apk.result.fixAgain") {
            self.result_open = false;
            self.log_open = false;
            *intent = Some(Intent::BackToSettings);
        }
        ui.add_space(8.);
        ui.label(RichText::new(error).size(12.).color(design::RED));
        if self.log_open {
            ui.add_space(6.);
            for stage in failed {
                let name = STAGES.iter().find(|(id, _)| Some(*id) == stage["stage"].as_str()).map(|(_, key)| copy.t(key)).unwrap_or("—");
                ui.label(RichText::new(name).size(12.).strong().color(INK));
                ui.add_space(2.);
                ui.label(RichText::new(serde_json::to_string_pretty(&stage["diagnostics"]).unwrap_or_default()).size(11.).monospace().color(INK));
                ui.add_space(8.);
            }
        }
        ui.add_space(22.);
        wide_button(ui, copy.t("apk.result.openLocal"), true, ButtonKind::Primary);
    }

}

/// 证书指纹只显示前 16 个十六进制位，完整值保留在回执中。
fn short_fingerprint(fingerprint: &str) -> String {
    let hex = fingerprint.strip_prefix("sha256:").unwrap_or(fingerprint);
    let shown: String = hex.chars().take(16).collect();
    if hex.len() > 16 { format!("{shown}…") } else { shown }
}

fn short_job(job: &str) -> String {
    job.chars().take(8).collect()
}

fn muted(text: &str, size: f32) -> RichText {
    RichText::new(text).size(size).color(SUBDUED)
}

/// 页面抬头：20 px 标题与 11 px 说明，首个字段标题在说明后约 40 px。
fn header(ui: &mut egui::Ui, title: &str, note: &str) {
    ui.label(RichText::new(title).size(20.).strong().color(INK));
    ui.add_space(1.);
    ui.label(muted(note, 11.));
    ui.add_space(31.);
}

/// 字段框：40 px 高、圆角 8、白底描边 #E2E9F2；内容区左右各 12 px。
fn field_box(ui: &mut egui::Ui, tinted: bool) -> (egui::Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.), egui::Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 8, if tinted { READ_ONLY } else { PAPER });
    painter.rect_stroke(rect, 8, Stroke::new(1., LINE), egui::StrokeKind::Inside);
    (rect, response)
}

/// 在矩形内左侧绘制单行文字并垂直居中，宽度不足时由调用方截断。
fn inline(ui: &egui::Ui, rect: egui::Rect, pad: f32, text: &str, size: f32, color: egui::Color32, strong: bool) {
    let style = |value: &str| {
        let text = RichText::new(value).size(size).color(color);
        if strong { text.strong() } else { text }
    };
    let available = (rect.width() - pad - 12.).max(0.);
    let galley = crate::shell::line(ui, text, style, available);
    if galley.size().x <= available || text.chars().count() < 8 {
        crate::shell::paint_line(
            ui.painter(),
            egui::Rect::from_min_size(egui::pos2(rect.left() + pad, rect.center().y - galley.size().y / 2.), galley.size()),
            &galley,
        );
    } else {
        // 过长的值按字符截断并以省略号收尾，完整内容保留在悬停提示里。
        let mut kept = text.chars().count();
        while kept > 1 && crate::shell::line(ui, &format!("{}\u{2026}", text.chars().take(kept).collect::<String>()), style, available).size().x > available {
            kept -= 1;
        }
        let shown = format!("{}\u{2026}", text.chars().take(kept).collect::<String>());
        let galley = crate::shell::line(ui, &shown, style, available);
        crate::shell::paint_line(
            ui.painter(),
            egui::Rect::from_min_size(egui::pos2(rect.left() + pad, rect.center().y - galley.size().y / 2.), galley.size()),
            &galley,
        );
    }
}

/// 字段下的右对齐说明（10 px），与下一字段标题间隔 18 px。
fn field_help(ui: &mut egui::Ui, help: &str) {
    ui.add_space(4.);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(muted(help, 10.));
    });
    ui.add_space(18.);
}

/// 字段标题：13 px 次要色，标题与字段框间距 9 px。
fn field_label(ui: &mut egui::Ui, label: &str) {
    ui.label(muted(label, 13.));
    ui.add_space(9.);
}

/// 可编辑字段：框内直接编辑；单次输入超过 255 字符时恢复编辑前的内容。
fn text_field(ui: &mut egui::Ui, label: &str, help: &str, text: &mut String, editable: bool) {
    ui.add_enabled_ui(editable, |ui| {
        field_label(ui, label);
        let (rect, _) = field_box(ui, false);
        let inner = rect.shrink2(egui::vec2(12., 1.));
        let mut child = ui.new_child(
            egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let before = text.clone();
        let edit = egui::TextEdit::singleline(text)
            .desired_width(inner.width())
            .frame(egui::Frame::NONE)
            .font(egui::TextStyle::Body)
            .align(egui::Align2::LEFT_CENTER);
        child.add_sized([inner.width(), inner.height()], crate::editor_text::field(edit, false));
        if text.chars().count() > 255 {
            *text = before;
        }
        field_help(ui, help);
    });
}

/// 只读字段：tinted 为真时使用 #F5F7FB 底色，表示取自当前工程。
fn static_field(ui: &mut egui::Ui, label: &str, value: &str, help: &str, tinted: bool) {
    field_label(ui, label);
    let (rect, response) = field_box(ui, tinted);
    inline(ui, rect, 12., value, 13., INK, false);
    if !value.is_empty() {
        response.on_hover_text(value);
    }
    field_help(ui, help);
}

/// 选项字段：静止时与只读字段一致；点击后在框下展开选项，选中即收起。
#[allow(clippy::too_many_arguments)]
fn choice_field(
    ui: &mut egui::Ui,
    key: &'static str,
    label: &str,
    help: &str,
    display: &str,
    value: &mut String,
    choice: &mut Option<&'static str>,
    editable: bool,
    options: &[(String, String)],
) {
    ui.add_enabled_ui(editable, |ui| {
        field_label(ui, label);
        let (rect, response) = field_box(ui, false);
        inline(ui, rect, 12., display, 13., INK, false);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, display));
        if response.clicked() {
            *choice = if *choice == Some(key) { None } else { Some(key) };
        }
        if *choice == Some(key) && !options.is_empty() {
            ui.add_space(4.);
            let width = ui.available_width();
            egui::Frame::new()
                .fill(PAPER)
                .stroke(Stroke::new(1., LINE))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.set_width(width - 24.);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(14., 6.);
                        for (name, id) in options {
                            let selected = id == value;
                            let color = if selected { design::BLUE } else { INK };
                            if ui.add(egui::Button::new(RichText::new(name.as_str()).size(13.).color(color)).frame(false)).clicked() {
                                *value = id.clone();
                                *choice = None;
                            }
                        }
                    });
                });
        }
        field_help(ui, help);
    });
}

/// 清单框：84 px 高，含两行“当前选项/附加项”与一行添加入口；未提供的添加入口保持可见但不响应。
fn group_box(ui: &mut egui::Ui, label: &str, rows: &[(&str, &str)], copy: Copy) {
    field_label(ui, label);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 84.), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 8, PAPER);
    painter.rect_stroke(rect, 8, Stroke::new(1., LINE), egui::StrokeKind::Inside);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(12., 9.)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.spacing_mut().item_spacing.y = 5.;
    for (name, value) in rows {
        let inner = width - 24.;
        child.horizontal(|ui| {
            ui.set_width(inner);
            ui.spacing_mut().item_spacing.x = 9.;
            ui.label(RichText::new(*name).size(12.).color(INK));
            // 值紧跟名称；右侧留出省略号与内边距的宽度。
            let at = ui.cursor().min;
            let room = (rect.right() - 12. - 20. - at.x).max(0.);
            let area = egui::Rect::from_min_size(at, egui::vec2(room, 15.));
            inline(ui, area, 0., value, 12., INK, false);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new("\u{22ee}").size(14.).color(SUBDUED));
            });
        });
    }
    child.horizontal(|ui| {
        ui.add(egui::Label::new(RichText::new(copy.t("apk.v.add")).size(11.).color(design::BLUE)))
            .on_hover_text(copy.t("apk.h.notProvided"));
    });
    ui.add_space(22.);
}

/// 状态卡（47 px 圆角 12）加说明与竖排操作；返回被点击的操作键。
#[allow(clippy::too_many_arguments)]
fn state_card(
    ui: &mut egui::Ui,
    copy: Copy,
    tone: Tone,
    title: &str,
    note: &str,
    sub: &str,
    actions: &[(&'static str, ButtonKind)],
) -> Option<&'static str> {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 47.), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 12, if tone == Tone::Error { ERROR_CARD } else { WARN_CARD });
    let color = if tone == Tone::Ok { design::GREEN } else { design::WARNING };
    let icon = if tone == Tone::Ok { "对勾" } else { "警告" };
    crate::icons::paint(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 17., rect.center().y - 8.5), egui::vec2(17., 17.)), icon, color);
    let title_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 42., rect.top()), egui::vec2(width - 59., rect.height()));
    inline(ui, title_rect, 0., title, 15., INK, true);
    // 卡下 14 px 是说明（12 px），再 4 px 是补充（11 px），补充与首个操作间隔 16 px。
    ui.add_space(14.);
    if !note.is_empty() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(note).size(12.).color(INK));
        });
        ui.add_space(4.);
    }
    if !sub.is_empty() {
        ui.horizontal(|ui| {
            ui.label(muted(sub, 11.));
        });
        ui.add_space(16.);
    }
    let mut picked = None;
    for (key, kind) in actions {
        // 操作比状态卡再缩进 17 px，与设计稿的 322 px 宽度一致。
        ui.horizontal(|ui| {
            ui.add_space(17.);
            let inner = ui.available_width() - 17.;
            let clicked = ui.add_enabled_ui(true, |ui| {
                ui.set_width(inner);
                ui.add_enabled(true, design::button(copy.t(key), None, *kind).min_size(egui::vec2(inner, 42.))).clicked()
            }).inner;
            if clicked {
                picked = Some(*key);
            }
        });
        ui.add_space(10.);
    }
    ui.add_space(10.);
    picked
}

/// 通栏按钮：高 44 px、圆角 8，占满当前宽度。
fn wide_button(ui: &mut egui::Ui, text: &str, enabled: bool, kind: ButtonKind) -> bool {
    let width = ui.available_width();
    ui.add_enabled(enabled, design::button(text, None, kind).min_size(egui::vec2(width, 44.))).clicked()
}

/// 阶段卡：57 px 高，标题 13 px 加粗；进行中显示等待图标，其余按状态显示标签。
fn stage_card(ui: &mut egui::Ui, copy: Copy, title: &str, state: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 57.), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 8, PAPER);
    painter.rect_stroke(rect, 8, Stroke::new(1., LINE), egui::StrokeKind::Inside);
    inline(ui, rect, 12., title, 13., INK, true);
    let mut tail = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(egui::pos2(rect.right() - 140., rect.top()), egui::pos2(rect.right() - 12., rect.bottom())))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    tail.spacing_mut().item_spacing.x = 6.;
    match state {
        "RUNNING" => {
            tail.label(muted(copy.t("apk.stage.running"), 11.));
            tail.add(egui::Spinner::new().size(14.));
        }
        "SUCCEEDED" => {
            design::pill(&mut tail, copy.t("apk.stage.done"), Tone::Ok);
        }
        "FAILED" => {
            design::pill(&mut tail, copy.t("apk.stage.failed"), Tone::Error);
        }
        _ => {
            design::pill(&mut tail, copy.t("apk.stage.pending"), Tone::Neutral);
        }
    }
}

/// 信息卡：57 px 高，左侧 19 px 图标，标题 12 px 加粗，说明 11 px。
fn info_card(ui: &mut egui::Ui, title: &str, note: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 57.), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 8, PAPER);
    painter.rect_stroke(rect, 8, Stroke::new(1., LINE), egui::StrokeKind::Inside);
    crate::icons::paint(&painter, egui::Rect::from_min_size(egui::pos2(rect.left() + 14., rect.center().y - 9.5), egui::vec2(19., 19.)), "文件夹", INK);
    let text = egui::Rect::from_min_max(egui::pos2(rect.left() + 43., rect.top()), egui::pos2(rect.right() - 9., rect.bottom()));
    inline(ui, egui::Rect::from_min_max(text.min, egui::pos2(text.right(), rect.center().y)), 0., title, 12., INK, true);
    inline(ui, egui::Rect::from_min_max(egui::pos2(text.left(), rect.center().y), text.max), 0., note, 11., SUBDUED, false);
}

/// 属性区抬头：左侧“属性”，右侧“全部 N 项 →”。
fn property_header(ui: &mut egui::Ui, copy: Copy, count: usize) {
    let width = ui.available_width();
    ui.horizontal(|ui| {
        ui.set_width(width);
        ui.label(RichText::new(copy.t("apk.result.properties")).size(13.).strong().color(INK));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} {count} {} \u{2192}", copy.t("apk.result.all"), copy.t("apk.result.items")))
                    .size(12.)
                    .color(design::BLUE),
            );
        });
    });
}

/// 属性行：40 px 高、圆角 8、白底描边；左侧标题 13 px，右侧为值。
fn property_row(ui: &mut egui::Ui, key: &str, value: &str) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 40.), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 8, PAPER);
    painter.rect_stroke(rect, 8, Stroke::new(1., LINE), egui::StrokeKind::Inside);
    inline(ui, rect, 12., key, 13., INK, false);
    let value_rect = egui::Rect::from_min_max(egui::pos2(rect.left() + width * 0.4, rect.top()), rect.max);
    inline(ui, value_rect, 0., value, 12., SUBDUED, false);
    response.on_hover_text(format!("{key}: {value}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Value {
        json!({"target":"apk","profileId":"apk-webview-v1","appDisplayName":"冒险家",
            "identity":{"packageId":"com.example.startrail","appId":"","versionName":"1.0","versionCode":3},
            "display":{"orientation":"auto","width":1280,"height":720,"fit":"contain"},
            "entryScene":{"kind":"document","type":"scene","scopeDocumentId":null,"id":"scene-1"}})
    }

    #[test]
    fn apk_draft_submits_only_changed_objects() {
        let mut draft = Draft::new("doc", "v1", &body());
        assert!(!draft.changed());
        assert!(draft.operations().is_empty());
        draft.version_code = "4".into();
        draft.width = "1920".into();
        let operations = draft.operations();
        assert_eq!(operations.len(), 2);
        assert_eq!(operations[0]["path"], "/identity");
        assert_eq!(operations[0]["value"]["versionCode"], 4);
        assert_eq!(operations[0]["value"]["packageId"], "com.example.startrail");
        assert_eq!(operations[1]["path"], "/display");
        assert_eq!(operations[1]["value"]["width"], 1920);
        // 未改动的字段保持初始值，不会被草稿覆盖。
        assert_eq!(operations[1]["value"]["height"], 720);
    }

    #[test]
    fn apk_draft_rejects_invalid_package_and_numbers() {
        let copy = Copy::for_test(1);
        let mut draft = Draft::new("doc", "v1", &body());
        assert_eq!(draft.issue(copy), None);
        draft.package = "StarTrail".into();
        assert_eq!(draft.issue(copy), Some(copy.t("apk.f.package")));
        draft.package = "com.example.startrail".into();
        draft.version_code = "0".into();
        assert_eq!(draft.issue(copy), Some(copy.t("apk.f.versionCode")));
        draft.version_code = "5".into();
        draft.height = "abc".into();
        assert_eq!(draft.issue(copy), Some(copy.t("apk.f.height")));
        draft.height = "720".into();
        draft.name = "   ".into();
        assert_eq!(draft.issue(copy), Some(copy.t("apk.f.name")));
    }

    #[test]
    fn apk_panel_tracks_stage_events_until_finished() {
        let mut panel = Panel::default();
        let (send, receive) = channel::<Event>();
        panel.receiver = Some(receive);
        let ctx = egui::Context::default();
        let _ = send.send(Event::Started { job: "job-1".into() });
        let _ = send.send(Event::Stage { job: "job-1".into(), stage: "prepare", state: "RUNNING" });
        let _ = send.send(Event::Stage { job: "job-1".into(), stage: "prepare", state: "SUCCEEDED" });
        let _ = send.send(Event::Stage { job: "job-1".into(), stage: "compile", state: "RUNNING" });
        panel.poll(&ctx);
        assert!(panel.running());
        let run = panel.run.clone().unwrap();
        assert_eq!(run.stages, vec![("prepare", "SUCCEEDED"), ("compile", "RUNNING")]);
        let _ = send.send(Event::Finished { job: "job-1".into(), result: Ok(json!({"stages":[]})) });
        panel.poll(&ctx);
        assert!(!panel.running());
        assert!(panel.result_open);
        assert!(panel.run.as_ref().unwrap().result.is_some());
    }

    #[test]
    fn apk_panel_draft_follows_target_document() {
        let mut panel = Panel::default();
        let mut facts = Facts::default();
        panel.sync(&facts);
        assert!(panel.draft.is_none());
        facts.target = Some(("doc-a".into(), "v1".into(), body()));
        panel.sync(&facts);
        assert_eq!(panel.draft.as_ref().unwrap().doc, "doc-a");
        panel.draft.as_mut().unwrap().name = "新名字".into();
        assert!(panel.dirty());
        // 同一文档与版本保留用户草稿；版本变化（已保存）时重建。
        panel.sync(&facts);
        assert_eq!(panel.draft.as_ref().unwrap().name, "新名字");
        facts.target.as_mut().unwrap().1 = "v2".into();
        panel.sync(&facts);
        assert_eq!(panel.draft.as_ref().unwrap().name, "冒险家");
        assert!(!panel.dirty());
    }

    #[test]
    fn apk_fingerprint_is_shortened() {
        assert_eq!(short_fingerprint("sha256:0123456789abcdef0123"), "0123456789abcdef…");
        assert_eq!(short_fingerprint("0123456789abcdef"), "0123456789abcdef");
    }
}
