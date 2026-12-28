//! 模型与资源画板：本地模型导入、预检状态、对象绑定影响与已导入资源。
//! 导入沿既有的 ImportAssets 动作与回执；预检由 Core 在导入时执行，未导入前如实显示待预检。
use crate::{

    design::{self, ButtonKind, Tone},
    map_copy, project::Action,
    state_panel::{self, Content, Picked, Status},
    workflow_panel::{access, entries},
};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use uuid::Uuid;

// 只在有角色预览渲染器的安卓构建提示动捕入口，其他平台保持原稿。
const ACTOR_PREVIEW: bool = cfg!(all(target_os = "android", gg_android_fps));
fn choose_text(copy: map_copy::Copy) -> &'static str {
    copy.t(if ACTOR_PREVIEW { "imports.ui.actor.choose" } else { "imports.ui.choose" })
}

#[derive(Clone, Copy)]
pub(crate) struct ImportFacts<'a> {
    /// Core 返回的已导入资产列表；尚未读取时为 None。
    pub assets: Option<&'a [serde_json::Value]>,
    /// kind 为 scene3d 的文档；尚未加载时为 None。
    pub scene: Option<&'a serde_json::Value>,
    /// 场景页选中的对象 id。
    pub object: Option<&'a str>,
    pub project: &'a str,
    pub head: &'a str,
    /// 最近一次导入的错误码文本。
    pub notice: Option<&'a str>,
    pub writable: bool,
    pub busy: bool,
}

#[derive(Default)]
pub(crate) struct ImportsPanel {
    /// 正在选择的文件路径文本（每行一个）；没有进行中的选择时为 None。
    #[cfg(not(target_os = "android"))]
    paths: Option<String>,
    request: Option<Uuid>,
    report_open: bool,
    #[cfg(gg_android_fps)]
    pub(crate) render: Option<eframe::egui_wgpu::RenderState>,
    #[cfg(gg_android_fps)]
    actor:crate::viewport::actor_preview::Preview,
    #[cfg(gg_android_fps)]
    actor_pending:bool,
    #[cfg(target_os = "android")]
    notice: Option<String>,
    #[cfg(target_os = "android")]
    pick: Option<crate::asset_panel::MobilePick>,
    #[cfg(target_os = "android")]
    pub(crate) gallery: crate::asset3d::gallery::Gallery,
}

/// 从路径文本里取出非空行。
#[cfg(not(target_os = "android"))]
fn files(paths: &str) -> Vec<PathBuf> {
    paths.lines().filter(|line| !line.trim().is_empty()).map(PathBuf::from).collect()
}

fn file_name(path: &PathBuf) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// 所选模型对象的当前绑定：对象名、资源 id 与资源版本。
fn binding<'a>(scene: Option<&'a serde_json::Value>, object: Option<&'a str>) -> Option<(&'a str, &'a str, &'a str)> {
    let scene = scene?;
    let id = object?;
    let objects = scene.pointer("/body/objects")?.as_array()?;
    let target = objects.iter().find(|item| item["id"] == id)?;
    let resource = target["model"]["resourceId"].as_str()?;
    let version = scene.pointer("/body/resources")?.as_array()?
        .iter().find(|item| item["id"] == resource)?["version"].as_str()?;
    Some((target["name"].as_str()?, resource, version))
}

impl ImportsPanel {
    /// 当前导入请求的 id，工作区用它核对回执。
    pub(crate) fn request(&self) -> Option<Uuid> {
        self.request
    }

    /// 桌面端可粘贴或拖入绝对路径，每行一个。
    #[cfg(not(target_os = "android"))]
    fn path_input(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy) {
        const INPUT_BORDER: egui::Color32 = egui::Color32::from_rgb(212, 224, 238);
        let Some(paths) = self.paths.as_mut() else { return };
        let response = egui::Frame::new()
            .fill(design::PAPER)
            .stroke(egui::Stroke::new(1., INPUT_BORDER))
            .corner_radius(7)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let edit = egui::TextEdit::multiline(paths)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text(copy.t("imports.ui.paths"));
                ui.add(crate::editor_text::field(edit, true))
            })
            .response;
        record("imports.paths", response.rect);
    }

    /// 开始选择来源：桌面端显示路径输入，移动端打开系统文件选择。
    fn choose(&mut self, ui: &egui::Ui) {
        #[cfg(not(target_os = "android"))]
        {
            self.paths = Some(self.paths.clone().unwrap_or_default());
            let _ = ui;
        }
        #[cfg(target_os = "android")]
        {
            // 新一轮选择先释放旧授权槽，导入请求也随所选文件更换。
            self.done();
            match crate::asset_panel::MobilePick::begin() {
                Ok(pick) => {
                    self.pick = Some(pick);
                    ui.ctx().request_repaint();
                }
                Err(code) => self.notice = Some(code),
            }
        }
    }

    /// 导入回执已到：清掉路径输入，等待资产列表刷新。
    pub(crate) fn done(&mut self) {
        #[cfg(gg_android_fps)]
        {self.actor=Default::default(); self.actor_pending=false;}
        #[cfg(not(target_os = "android"))]
        {
            self.paths = None;
        }
        #[cfg(target_os = "android")]
        {
            self.pick = None;
            self.notice = None;
        }
        self.request = None;
    }

    #[cfg(target_os = "android")]
    pub(crate) fn dismiss_selection(&mut self) -> bool {
        if self.gallery.dismiss() { return true; }
        let active = self.pick.is_some() || self.notice.is_some();
        if active {
            self.done();
        }
        active
    }

    /// 绘制整页并返回需要执行的导入动作。
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: ImportFacts<'_>) -> Option<Action> {
        // 移动端保留授权槽直到持久化回执返回、取消或离开工程。
        #[cfg(target_os = "android")]
        if let Some(pick) = self.pick.as_mut() {
            match pick.poll() {
                Ok(crate::asset_panel::PickStatus::Pending) => {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
                Ok(crate::asset_panel::PickStatus::Cancelled) => self.done(),
                Ok(crate::asset_panel::PickStatus::Ready) => {}
                Err(code) => {
                    self.done();
                    self.notice = Some(code);
                }
            }
        }
        #[cfg(not(target_os = "android"))]
        let selected = self.paths.as_deref().map(files).unwrap_or_default();
        #[cfg(target_os = "android")]
        let selected = self.pick.as_ref().map_or_else(Vec::new, |pick| pick.files().to_vec());
        // 一次手动选择 OBJ 或 BVH，亦可将二者一起选择。预览不自动绑定到当前工程。
        #[cfg(all(gg_android_fps,target_os="android"))]
        {
            self.actor_pending=false;
            match self.actor.update(ui,self.render.as_ref(),&selected){
                Ok(ready)=>self.actor_pending=!ready,
                Err(code)=>{
                    // 人形拟合失败的普通 OBJ 仍允许作为原件导入，损坏的动作不能被当成有效绑定。
                    self.actor_pending=selected.iter().any(|p|p.extension().is_some_and(|e|e.eq_ignore_ascii_case("bvh")));
                    self.notice=Some(code.to_owned());
                },
            }
        }
        let name = selected.first().map(file_name);
        #[cfg(target_os = "android")]
        let choosing = self.pick.is_some() && selected.is_empty();
        #[cfg(not(target_os = "android"))]
        let choosing = false;
        // 同名来源再次导入属于重导入：按设计稿提示不会覆盖既有引用。
        let assets = facts.assets.unwrap_or(&[]);
        let diff = name.as_ref().is_some_and(|name| {
            assets.iter().any(|asset| {
                let metadata = &asset["metadata"];
                if metadata["name"].as_str() == Some(name.as_str()) {
                    return true;
                }
                metadata["logicalPath"].as_str()
                    .and_then(|path| PathBuf::from(path).file_name().map(|part| part.to_string_lossy().into_owned()))
                    .is_some_and(|base| base == *name)
            })
        });
        #[cfg(target_os = "android")]
        let local = self.notice.clone();
        #[cfg(not(target_os = "android"))]
        let local: Option<String> = None;
        let notice = local.as_deref().or(facts.notice);
        let state = match (notice, name.is_some(), diff) {
            (Some(_), _, _) => "failed",
            (_, true, true) => "diff",
            (_, true, false) => "inspect",
            _ => "empty",
        };
        let subject = binding(facts.scene, facts.object).map(|(name, _, _)| name.to_owned())
            .or_else(|| facts.scene.and_then(|scene| scene.pointer("/body/name")).and_then(|value| value.as_str()).map(str::to_owned));
        let (tone, title, note) = match state {
            "failed" => (Tone::Error, copy.t("imports.ui.failed.banner.1").to_owned(), notice.unwrap_or("").to_owned()),
            "diff" => (Tone::Info, copy.t("imports.diff.banner.1").to_owned(), copy.t("imports.diff.note.1").to_owned()),
            "inspect" => (Tone::Ok, copy.t("imports.inspect.banner.1").to_owned(), copy.t("imports.inspect.note.1").to_owned()),
            _ => (Tone::Info, copy.t("imports.state.inspect.title").to_owned(), choose_text(copy).to_owned()),
        };
        record_text("imports.state", state);
        if state == "empty" {
            // 还没有选择来源：按状态补稿写明来源、依赖与预检都未开始，导入按钮不可用。
            let rows = vec![
                copy.t("states.imports-ready.row.1").to_owned(),
                copy.t("states.imports-ready.row.2").to_owned(),
                copy.t("states.imports-ready.row.3").replace("{0}", copy.t("imports.ui.pending")),
            ];
            let content = Content {
                heading: copy.t("states.shared.content"), icon: "组件包", title: choose_text(copy).to_owned(),
                note: Some(copy.t(if ACTOR_PREVIEW { "imports.ui.actor.note" } else { "states.imports-ready.note" }).to_owned()), footnote: None, dark: false,
                action: (copy.t("states.imports-ready.action"), !choosing && !facts.busy),
            };
            let status = Status {
                heading: copy.t("states.shared.status"), pill: (copy.t("states.shared.unavailable"), Tone::Warn), rows,
                button: (copy.t("imports.shared.button.2"), false), notes: Vec::new(),
            };
            // 状态画板登记标题键，工作区栏下一帧换成画板抬头。
            crate::shell::set_board_page("states.imports-ready.page");
            if state_panel::show(ui, content, status) == Some(Picked::Action) {
                self.choose(ui);
            }
            // 桌面端在状态画板下方显示路径输入；选定来源后才切回完整的导入画板。
            #[cfg(not(target_os = "android"))]
            if self.paths.is_some() {
                ui.add_space(18.);
                self.path_input(ui, copy);
            }
            return None;
        }
        design::banner(ui, tone, &title, &note, |_ui| {});
        ui.add_space(6.);
        let mut action = None;
        let width = ui.available_width();
        if width >= 525. {
            let right = ((width - 14.) * 0.9 / 2.25).max(240.).min(width * 0.45);
            let left = width - 14. - right;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                let left_area = ui.allocate_ui_with_layout(egui::vec2(left, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| action = self.import(ui, copy, &facts, &selected, &subject, state)).response.rect;
                let right_area = ui.allocate_ui_with_layout(egui::vec2(right, ui.available_height()), egui::Layout::top_down(egui::Align::Min),
                    |ui| self.impact(ui, copy, &facts, name.as_deref(), &subject)).response.rect;
                (left_area, right_area)
            }).inner;
        } else {
            action = self.import(ui, copy, &facts, &selected, &subject, state);
            ui.add_space(12.);
            self.impact(ui, copy, &facts, name.as_deref(), &subject);
        }
        action
    }

    /// 左栏本地模型导入：来源与约定、预检行、路径输入与导入操作。
    fn import(
        &mut self,
        ui: &mut egui::Ui,
        copy: map_copy::Copy,
        facts: &ImportFacts<'_>,
        selected: &[PathBuf],
        subject: &Option<String>,
        state: &str,
    ) -> Option<Action> {
        let mut action = None;
        let name = selected.first().map(file_name);
        let name = name.as_deref();
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("imports.shared.heading.1"));
            ui.spacing_mut().item_spacing.y = 12.;
            // 范围：有所选对象时只绑定该对象，否则落到整个场景。
            let scope = subject.as_deref()
                .map(|subject| copy.t("imports.shared.value.3").replace("{0}", subject))
                .unwrap_or_else(|| copy.t("imports.ui.scene").to_owned());
            entries(ui, &[
                (copy.t("imports.shared.label.1"), name.unwrap_or("\u{2014}")),
                (copy.t("imports.shared.label.2"), copy.t("imports.shared.value.2")),
                (copy.t("imports.shared.label.3"), scope.as_str()),
                (copy.t("imports.shared.label.4"), copy.t("imports.shared.value.4")),
            ]);
            // 预检由 Core 在导入时执行：选了文件但还没导入时，三项如实显示待预检。
            if name.is_some() {
                for (index, label) in ["imports.shared.label.5", "imports.shared.label.6", "imports.shared.label.7"].into_iter().enumerate() {
                    let before = ui.cursor().min;
                    design::list_row(ui, copy.t(label), None, |ui| {
                        design::pill(ui, copy.t("imports.ui.pending"), Tone::Neutral);
                    });
                    let after = ui.cursor().min.y - ui.spacing().item_spacing.y;
                    record_index("imports.row", index, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), before.y), egui::pos2(ui.max_rect().right(), after)));
                }
            } else {
                let note = ui.label(RichText::new(choose_text(copy)).size(13.).color(design::MUTED));
                record("imports.choose", note.rect);
            }
            #[cfg(not(target_os = "android"))]
            self.path_input(ui, copy);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let response = ui.add_enabled(!facts.busy, design::button(copy.t("imports.shared.button.1"), Some("上传"), ButtonKind::Default));
                record("imports.choose_button", response.rect);
                let changed_source = response.clicked();
                if changed_source { self.choose(ui); }
                #[cfg(not(target_os = "android"))]
                let selected = self.paths.as_deref().map(files).unwrap_or_default();
                let ready = !changed_source && facts.writable && !facts.busy && !selected.is_empty()
                    && selected.len() <= 64 && selected.iter().all(|path| path.is_absolute());
                #[cfg(gg_android_fps)]
                let ready=ready && !self.actor_pending;
                let label = if state == "diff" { "imports.diff.button.1" } else { "imports.shared.button.2" };
                let response = ui.add_enabled(ready, design::button(copy.t(label), Some("对勾"), ButtonKind::Primary));
                record("imports.import_button", response.rect);
                record_text("imports.import.label", label);
                record_text("imports.import.enabled", if ready { "true" } else { "false" });
                if response.clicked() {
                    let request_id = *self.request.get_or_insert_with(Uuid::new_v4);
                    record_text("imports.import.sent", &selected.iter().map(|path| path.to_string_lossy().to_owned()).collect::<Vec<_>>().join("|"));
                    action = Some(Action::ImportAssets {
                        project: facts.project.to_owned(),
                        head: facts.head.to_owned(),
                        files: selected.to_vec(),
                        request_id,
                    });
                }
            });
        });
        record_panel(ui, top, "imports.import");
        action
    }

    /// 右栏对象与影响：对象所在场景、当前绑定与候选版本、导入报告和已导入资源。
    fn impact(&mut self, ui: &mut egui::Ui, copy: map_copy::Copy, facts: &ImportFacts<'_>, name: Option<&str>, subject: &Option<String>) {
        let top = ui.cursor().min;
        design::panel(ui, |ui| {
            design::panel_heading(ui, copy.t("imports.shared.heading.2"));
            ui.spacing_mut().item_spacing.y = 12.;
            let context = subject.as_deref()
                .map(|subject| copy.t("imports.ui.context").replace("{0}", subject))
                .unwrap_or_else(|| copy.t("imports.ui.scene").to_owned());
            #[cfg(gg_android_fps)]
            crate::clip_panel::preview_id(ui,&context,self.actor.texture());
            #[cfg(not(gg_android_fps))]
            crate::clip_panel::preview(ui, &context, None);
            let bound = binding(facts.scene, facts.object)
                .map(|(_, id, version)| copy.t("imports.ui.binding").replace("{0}", id).replace("{1}", version));
            record_text("imports.bound", bound.as_deref().unwrap_or(""));
            entries(ui, &[
                (copy.t("imports.shared.label.8"), bound.as_deref().unwrap_or("\u{2014}")),
                (copy.t("imports.shared.label.9"), name.unwrap_or("\u{2014}")),
                (copy.t("imports.shared.label.10"), copy.t("imports.shared.value.5")),
            ]);
            ui.add_space(4.);
            access(ui, copy.t("imports.shared.access.1"), copy.t("imports.shared.access.2"), &mut self.report_open);
            // 已导入资源来自 Core 的资产列表，保留既有资源面板的可见性。
            ui.add_space(4.);
            ui.label(RichText::new(copy.t("imports.ui.imported")).size(13.).strong().color(design::INK));
            let assets = facts.assets.unwrap_or(&[]);
            if assets.is_empty() {
                let note = ui.label(RichText::new(copy.t("imports.ui.empty")).size(13.).color(design::MUTED));
                record("imports.assets_empty", note.rect);
            }
            for (index, asset) in assets.iter().take(50).enumerate() {
                let metadata = &asset["metadata"];
                let title = metadata["name"].as_str().unwrap_or("");
                let detail = metadata["logicalPath"].as_str().unwrap_or("");
                let before = ui.cursor().min;
                design::list_row(ui, title, (!detail.is_empty()).then_some(detail), |ui| {
                    design::pill(ui, metadata["assetType"].as_str().unwrap_or(""), Tone::Neutral);
                });
                let after = ui.cursor().min.y - ui.spacing().item_spacing.y;
                record_index("imports.asset", index, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), before.y), egui::pos2(ui.max_rect().right(), after)));
            }
        });
        record_panel(ui, top, "imports.impact");
    }
}

#[cfg(test)]
thread_local! {
    static PROBES: std::cell::RefCell<Vec<(String, egui::Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEXTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static SENT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record(name: &str, rect: egui::Rect) {
    PROBES.with_borrow_mut(|probes| probes.push((name.to_owned(), rect)));
}

#[cfg(test)]
fn record_index(name: &str, index: usize, rect: egui::Rect) {
    record(&format!("{name}.{index}"), rect);
}

#[cfg(test)]
fn record_text(name: &str, value: &str) {
    TEXTS.with_borrow_mut(|texts| texts.push((name.to_owned(), value.to_owned())));
}

#[cfg(test)]
fn record_panel(ui: &egui::Ui, top: egui::Pos2, name: &str) {
    let bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
    record(name, egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), top.y), egui::pos2(ui.max_rect().right(), bottom)));
}

#[cfg(not(test))]
fn record(_name: &str, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_index(_name: &str, _index: usize, _rect: egui::Rect) {}

#[cfg(not(test))]
fn record_text(_name: &str, _value: &str) {}

#[cfg(not(test))]
fn record_panel(_ui: &egui::Ui, _top: egui::Pos2, _name: &str) {}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;

    const SIZE: egui::Vec2 = egui::vec2(1440., 960.);
    const GATE: &str = "81100000-0000-4000-8000-0000000000f2";

    fn scene() -> serde_json::Value {
        serde_json::json!({"documentId":"81100000-0000-4000-8000-0000000000f1","versionId":"v3","body":{"name":"Beacon Dock",
            "resources":[{"id":"81100000-0000-4000-8000-0000000000f3","version":"v3","mediaType":"model/gltf-binary",
                          "sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000","bytes":12,
                          "license":{"source":"local","rights":"local"}}],
            "objects":[{"id":GATE,"name":"Signal Gate","kind":"model","parent":null,
                        "transform":{"translation":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1]},
                        "model":{"resourceId":"81100000-0000-4000-8000-0000000000f3"}}]}})
    }

    fn assets() -> Vec<serde_json::Value> {
        vec![
            serde_json::json!({"assetId":"a1","metadata":{"name":"dock_gate.glb","assetType":"model","logicalPath":"models/dock_gate.glb"}}),
            serde_json::json!({"assetId":"a2","metadata":{"name":"paint_base.png","assetType":"image","logicalPath":"textures/paint_base.png"}}),
        ]
    }

    fn facts<'a>(assets: Option<&'a [serde_json::Value]>, scene: Option<&'a serde_json::Value>, notice: Option<&'a str>) -> ImportFacts<'a> {
        ImportFacts { assets, scene, object: Some(GATE), project: "p1", head: "17", notice, writable: true, busy: false }
    }

    fn rect<'a>(probes: &'a [(String, egui::Rect)], name: &str) -> egui::Rect {
        probes.iter().rev().find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("缺少布局探针 {name}；已有 {:?}", probes.iter().map(|(key, _)| key).collect::<Vec<_>>())).1
    }

    fn text<'a>(texts: &'a [(String, String)], name: &str) -> &'a str {
        texts.iter().rev().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("缺少文本探针 {name}"))
    }

    fn near(actual: f32, expected: f32, what: &str) {
        assert!((actual - expected).abs() < 0.6, "{what}: {actual} ≠ {expected}");
    }

    fn style(ctx: &egui::Context) {
        ctx.global_style_mut(|style| {
            for kind in [egui::TextStyle::Heading, egui::TextStyle::Body, egui::TextStyle::Button, egui::TextStyle::Small] {
                style.text_styles.insert(kind, egui::FontId::new(13., egui::FontFamily::Proportional));
            }
            style.spacing.item_spacing = egui::vec2(8., 8.);
        });
    }

    fn draw(ctx: &egui::Context, size: egui::Vec2, panel: &mut ImportsPanel, facts: ImportFacts<'_>, events: Vec<egui::Event>) {
        ctx.run_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        }, |ctx| ctx.root_ui(|ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(design::CANVAS))
                .show(ui, |ui| {
                    if let Some(Action::ImportAssets { files, .. }) = panel.show(ui, map_copy::Copy::for_test(0), facts) {
                        SENT.with_borrow_mut(|sent| sent.push(files.iter().map(|path| path.to_string_lossy().to_owned()).collect::<Vec<_>>().join("|")));
                    }
                });
        })).drop_without_applying_deltas();
    }

    fn take() -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        (PROBES.with_borrow_mut(std::mem::take), TEXTS.with_borrow_mut(std::mem::take))
    }

    fn settle(ctx: &egui::Context, size: egui::Vec2, panel: &mut ImportsPanel, facts: ImportFacts<'_>) -> (Vec<(String, egui::Rect)>, Vec<(String, String)>) {
        draw(ctx, size, panel, facts, Vec::new());
        take()
    }

    /// 命中测试按上一帧的指针位置计算：悬停、按下、松开各一帧。
    fn click(ctx: &egui::Context, size: egui::Vec2, panel: &mut ImportsPanel, facts: ImportFacts<'_>, target: egui::Pos2) {
        draw(ctx, size, panel, facts, vec![egui::Event::PointerMoved(target)]);
        take();
        draw(ctx, size, panel, facts, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        take();
        draw(ctx, size, panel, facts, vec![
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        take();
    }

    #[test]
    fn empty_state_waits_for_a_file() {
        // 没有候选文件：按状态补稿说明来源、依赖与预检都未开始，导入不可用；左栏入口打开路径输入。
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = ImportsPanel::default();
        let scene = scene();
        let assets = assets();
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(Some(&assets), Some(&scene), None));
        assert_eq!(text(&texts, "imports.state"), "empty");
        assert!(probes.iter().all(|(key, _)| !key.starts_with("imports.row.") && key != "imports.paths"), "没有来源时不画预检行和路径输入");
        let (state, state_texts) = state_panel::take_probes();
        assert_eq!(text(&state_texts, "state.button.enabled"), "false", "没有来源时导入不可用");
        assert!(state_texts.iter().any(|(key, value)| key == "state.row.2" && value.contains("Not checked yet")), "预检行如实显示待预检");
        // 画出状态画板的分支登记画板标题键。
        assert_eq!(crate::shell::take_board_page(), Some("states.imports-ready.page"));
        let action = rect(&state, "state.action");
        click(&ctx, SIZE, &mut panel, facts(Some(&assets), Some(&scene), None), action.center());
        let (probes, _) = settle(&ctx, SIZE, &mut panel, facts(Some(&assets), Some(&scene), None));
        assert!(probes.iter().any(|(key, _)| key == "imports.paths"), "选择文件后出现路径输入");
    }
    #[test]
    fn candidate_is_pending_until_core_preflights() {
        // 选了文件但未导入：三项如实显示待预检；导入按钮可用并发起 ImportAssets。
        let ctx = egui::Context::default();
        style(&ctx);
        let mut panel = ImportsPanel::default();
        panel.paths = Some("C:\\models\\dock_gate.glb\n".to_owned());
        let scene = scene();
        let (probes, texts) = settle(&ctx, SIZE, &mut panel, facts(None, Some(&scene), None));
        assert_eq!(text(&texts, "imports.state"), "inspect");
        assert_eq!(text(&texts, "imports.import.label"), "imports.shared.button.2");
        assert_eq!(text(&texts, "imports.import.enabled"), "true");
        for index in 0..3 {
            near(rect(&probes, &format!("imports.row.{index}")).height(), 37.5, "预检行高");
        }
        assert!(!probes.iter().any(|(key, _)| key == "imports.row.3"));
        click(&ctx, SIZE, &mut panel, facts(None, Some(&scene), None), rect(&probes, "imports.import_button").center());
        assert_eq!(SENT.with_borrow(|sent| sent.last().cloned()).as_deref(), Some("C:\\models\\dock_gate.glb"), "导入动作带上所选文件");
        assert!(panel.request().is_some(), "导入请求有可核对回执的 id");
        panel.done();
        assert!(panel.request().is_none() && panel.paths.is_none(), "回执到达后清掉请求与路径");
    }

    #[test]
    fn same_name_is_a_reimport() {
        // 已导入同名资源：进入重导入差异，按钮换成确认已匹配替换。
        let ctx = egui::Context::default();
        let mut panel = ImportsPanel::default();
        panel.paths = Some("C:\\models\\dock_gate.glb".to_owned());
        let assets = assets();
        let (_, texts) = settle(&ctx, SIZE, &mut panel, facts(Some(&assets), Some(&scene()), None));
        assert_eq!(text(&texts, "imports.state"), "diff");
        assert_eq!(text(&texts, "imports.import.label"), "imports.diff.button.1");
    }

    #[test]
    fn relative_paths_and_errors_block_import() {
        let ctx = egui::Context::default();
        let mut panel = ImportsPanel::default();
        panel.paths = Some("relative.glb".to_owned());
        let (_, texts) = settle(&ctx, SIZE, &mut panel, facts(None, Some(&scene()), None));
        assert_eq!(text(&texts, "imports.import.enabled"), "false", "相对路径不能导入");
        SENT.with_borrow_mut(std::mem::take);
        let (probes, _) = settle(&ctx, SIZE, &mut panel, facts(None, Some(&scene()), None));
        click(&ctx, SIZE, &mut panel, facts(None, Some(&scene()), None), rect(&probes, "imports.import_button").center());
        assert!(SENT.with_borrow(|sent| sent.is_empty()));
        let mut panel = ImportsPanel::default();
        panel.paths = Some("C:\\models\\dock_gate.glb".to_owned());
        let (_, texts) = settle(&ctx, SIZE, &mut panel, facts(None, Some(&scene()), Some("HASH_MISMATCH")));
        assert_eq!(text(&texts, "imports.state"), "failed", "导入出错时保留原始错误码");
    }

    #[test]
    fn phone_stacks_impact_below_import() {
        // 窄屏下状态画板上下堆叠，原因栏排在内容栏之后。
        let scene = scene();
        let mut panel = ImportsPanel::default();
        settle(&egui::Context::default(), egui::vec2(390., 844.), &mut panel, facts(None, Some(&scene), None));
        let (state, _) = state_panel::take_probes();
        let content = rect(&state, "state.content");
        let status = rect(&state, "state.status");
        near(content.width(), 390., "内容栏整行宽");
        assert!(status.top() >= content.bottom() + 17., "原因栏排在内容栏之后");
    }
    #[test]
    fn files_and_file_name_keep_each_selected_path() {
        // 空串没有路径；空行和前后空白行都会被过滤。
        assert!(files("").is_empty());
        assert_eq!(files("\n   \n"), Vec::<PathBuf>::new());

        // 每个非空行是一个完整路径；Windows 盘符不会在冒号处拆开。
        let paths = files("  \nC:\\assets\\keeper.glb\n\nD:/models/door.glb\n");
        assert_eq!(paths, [PathBuf::from("C:\\assets\\keeper.glb"), PathBuf::from("D:/models/door.glb")]);

        // 普通路径返回文件名；没有文件名的路径回退为原始整串。
        assert_eq!(file_name(&PathBuf::from("C:\\assets\\keeper.glb")), "keeper.glb");
        assert_eq!(file_name(&PathBuf::from("C:\\")), "C:\\");
    }

    #[test]
    fn binding_resolves_object_resource_and_version() {
        // 场景对象通过 model.resourceId 指到资源表，再读资源版本。
        let scene = serde_json::json!({"body":{
            "objects":[{"id":"gate","name":"Signal Gate","model":{"resourceId":"model-1"}}],
            "resources":[{"id":"model-1","version":"v3"}]
        }});
        assert_eq!(binding(Some(&scene), Some("gate")), Some(("Signal Gate", "model-1", "v3")));

        // 对象不存在时没有绑定。
        assert_eq!(binding(Some(&scene), Some("missing")), None);
        // 资源不存在时绑定不完整，返回 None。
        let missing_resource = serde_json::json!({"body":{
            "objects":[{"id":"gate","name":"Signal Gate","model":{"resourceId":"missing"}}],
            "resources":[]
        }});
        assert_eq!(binding(Some(&missing_resource), Some("gate")), None);
        // 对象没有 model 字段时没有绑定。
        let no_model = serde_json::json!({"body":{"objects":[{"id":"gate","name":"Signal Gate"}]}});
        assert_eq!(binding(Some(&no_model), Some("gate")), None);
    }

}
