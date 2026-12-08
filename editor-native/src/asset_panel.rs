use crate::{
    map_copy::Copy,
    project::{Action, Snapshot},
};
use eframe::egui::{self, Color32, RichText};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;

const INK: Color32 = Color32::from_rgb(23, 43, 77);
const BLUE: Color32 = Color32::from_rgb(36, 107, 238);
const CANVAS: Color32 = Color32::from_rgb(245, 247, 251);
const BORDER: Color32 = Color32::from_rgb(226, 233, 242);

#[derive(Clone, PartialEq, Default)]
struct Properties {
    name: String,
    path: String,
    tags: String,
    favorite: bool,
}

struct Selection {
    id: String,
    version: String,
    head: String,
    original: Properties,
    edit: Properties,
}

pub enum Intent {
    Stay,
    Back,
    Run(Action),
}

#[derive(Default)]
pub struct AssetPanel {
    search: String,
    favorites: bool,
    selection: Option<Selection>,
    import: Option<String>,
    #[cfg(target_os = "android")]
    picked: Option<mobile::Selection>,
    request: Option<Uuid>,
    reload: bool,
    history: bool,
    message: String,
    saved: Option<String>,
    icon: Option<egui::TextureHandle>,
}

impl AssetPanel {
    pub fn dirty(&self) -> bool {
        #[cfg(target_os = "android")]
        if self.picked.is_some() {
            return true;
        }
        self.import.is_some()
            || self
                .selection
                .as_ref()
                .is_some_and(|s| s.edit != s.original)
    }
    pub fn receive(&mut self, view: &Snapshot, result: &Result<String, String>) {
        if let Err(e) = result {
            self.message = e.clone();
            self.history = false;
            return;
        }
        self.message.clear();
        if let Some((id, rev)) = &view.asset_receipt
            && self.request == Some(*id)
        {
            self.saved = Some(rev.clone());
            self.request = None;
            self.import = None;
            #[cfg(target_os = "android")]
            {
                self.picked = None;
            }
            self.selection = None;
            self.reload = true;
        }
        if std::mem::take(&mut self.history) {
            self.reload = true;
            self.selection = None;
            self.saved = None;
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, copy: Copy, view: &Snapshot, busy: bool) -> Intent {
        ui.style_mut().visuals = egui::Visuals::light();
        let mut intent = Intent::Stay;
        if self.reload && !busy {
            self.reload = false;
            return Intent::Run(Action::Assets);
        }
        #[cfg(target_os = "android")]
        if let Some(picked) = &mut self.picked {
            match picked.poll() {
                Ok(mobile::Status::Pending) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200)),
                Ok(mobile::Status::Ready) => {
                    self.import.get_or_insert_default();
                }
                Ok(mobile::Status::Cancelled) => {
                    self.picked = None;
                }
                Err(e) => {
                    self.message = e;
                    self.picked = None;
                    self.import = None;
                }
            }
        }
        // 拖放只填写导入确认框，作者明确确认之后才打开文件并写入工程。
        #[cfg(not(target_os = "android"))]
        if !busy && !view.read_only && !self.dirty() {
            let dropped = ui.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path())
                    .filter(|p| p.is_absolute())
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
            });
            if !dropped.is_empty() {
                self.import = Some(dropped.join("\n"))
            }
        }
        let dirty = self.dirty();
        let icon = self.icon.get_or_insert_with(|| {
            let mask = include_bytes!("map_assets/资源.alpha");
            let pixels = mask.iter().map(|a| Color32::from_white_alpha(*a)).collect();
            ui.ctx().load_texture(
                "asset-library-icon",
                egui::ColorImage::new([19, 19], pixels),
                egui::TextureOptions::LINEAR,
            )
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!dirty && !busy, egui::Button::new(copy.t("aBack")))
                .clicked()
            {
                intent = Intent::Back
            }
            ui.separator();
            ui.label(&view.name);
            ui.label("/");
            ui.add(egui::Image::new((icon.id(), egui::vec2(19., 19.))).tint(BLUE))
                .on_hover_text(copy.t("library"));
            ui.strong(copy.t("library"));
            ui.weak(format!("r{}", view.head));
            if ui
                .add_enabled(!dirty && !busy, egui::Button::new(copy.t("aReload")))
                .clicked()
            {
                self.selection = None;
                intent = Intent::Run(Action::Assets)
            }
            for (key, enabled, act) in [
                ("aUndo", view.undo, Action::Undo),
                ("aRedo", view.redo, Action::Redo),
            ] {
                if ui
                    .add_enabled(
                        enabled && !busy && !dirty && !view.read_only,
                        egui::Button::new(copy.t(key)),
                    )
                    .clicked()
                {
                    self.history = true;
                    intent = Intent::Run(act)
                }
            }
        });
        ui.separator();
        ui.add_space(12.);
        ui.label(
            RichText::new(copy.t("library"))
                .size(23.)
                .strong()
                .color(INK),
        );
        ui.label(
            RichText::new(copy.t("assetSubtitle"))
                .size(13.)
                .color(Color32::from_rgb(106, 123, 147)),
        );
        ui.add_space(16.);
        if let Some(rev) = &self.saved {
            ui.colored_label(
                Color32::from_rgb(22, 129, 107),
                format!("{} {}", copy.t("aSaved"), rev),
            );
        }
        if !self.message.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.message);
        }
        if busy {
            ui.spinner();
        }
        if let Some(paths) = &mut self.import {
            let mut cancel = false;
            card().show(ui, |ui| {
                ui.strong(copy.t("aImport"));
                #[cfg(not(target_os = "android"))]
                let files: Vec<PathBuf> = {
                    ui.label(copy.t("aDrop"));
                    let edit = ui.add_enabled(
                        !busy,
                        crate::editor_text::field(
                            egui::TextEdit::multiline(paths)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                            true,
                        ),
                    );
                    if edit.changed() {
                        self.request = None
                    }
                    paths
                        .lines()
                        .filter(|l| !l.is_empty())
                        .map(PathBuf::from)
                        .collect()
                };
                #[cfg(target_os = "android")]
                let files = {
                    let _ = paths;
                    let files = self
                        .picked
                        .as_ref()
                        .map(|p| p.files.clone())
                        .unwrap_or_default();
                    for file in &files {
                        if let Some(name) = file.file_name() {
                            ui.label(name.to_string_lossy());
                        }
                    }
                    files
                };
                ui.label(copy.t("aRaw"));
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !busy
                                && !view.read_only
                                && !files.is_empty()
                                && files.len() <= 64
                                && files.iter().all(|f| f.is_absolute()),
                            egui::Button::new(copy.t("aConfirm")).fill(BLUE),
                        )
                        .clicked()
                    {
                        intent = Intent::Run(Action::ImportAssets {
                            project: view.project_id.clone().unwrap_or_default(),
                            head: view.head.clone(),
                            files,
                            request_id: *self.request.get_or_insert_with(Uuid::new_v4),
                        });
                    }
                    cancel = ui
                        .add_enabled(!busy, egui::Button::new(copy.t("aCancel")))
                        .clicked();
                });
            });
            if cancel {
                self.import = None;
                #[cfg(target_os = "android")]
                {
                    self.picked = None;
                }
                self.request = None
            }
            return intent;
        }
        let entries = view.assets.clone().unwrap_or_else(|| Arc::new(Vec::new()));
        ui.horizontal_wrapped(|ui| {
            ui.add(crate::editor_text::field(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(copy.t("searchAssets"))
                    .desired_width(250.),
                false,
            ));
            ui.checkbox(&mut self.favorites, copy.t("favorite"));
            if ui
                .add_enabled(
                    !busy && !dirty && !view.read_only,
                    egui::Button::new(copy.t("aImport")),
                )
                .clicked()
            {
                #[cfg(not(target_os = "android"))]
                {
                    self.import = Some(String::new());
                }
                #[cfg(target_os = "android")]
                match mobile::Selection::new() {
                    Ok(selection) => {
                        self.picked = Some(selection);
                        ui.ctx().request_repaint();
                    }
                    Err(e) => self.message = e,
                }
                self.request = None
            }
        });
        ui.add_space(8.);
        let query = self.search.to_lowercase();
        let matches = entries
            .iter()
            .filter(|item| {
                let m = &item["metadata"];
                (!self.favorites || m["favorite"] == true)
                    && (query.is_empty()
                        || [m["name"].as_str(), m["logicalPath"].as_str()]
                            .into_iter()
                            .flatten()
                            .chain(
                                m["tags"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(Value::as_str),
                            )
                            .any(|s| s.to_lowercase().contains(&query)))
            })
            .collect::<Vec<_>>();
        let panel = |this: &mut Self, ui: &mut egui::Ui| {
            card().show(ui, |ui| {
                if view.assets.is_some() && matches.is_empty() {
                    ui.weak(copy.t("aEmpty"));
                }
                egui::ScrollArea::vertical()
                    .id_salt("library_results")
                    .max_height((ui.available_height() - 12.).max(128.))
                    .show_rows(ui, 38., matches.len(), |ui, range| {
                        for i in range {
                            let item = matches[i];
                            let m = &item["metadata"];
                            let id = item["assetId"].as_str().unwrap_or("");
                            let current = this.selection.as_ref().is_some_and(|s| s.id == id);
                            let label = format!(
                                "{}   {}",
                                m["name"].as_str().unwrap_or(""),
                                m["assetType"].as_str().unwrap_or("")
                            );
                            if ui
                                .add_enabled(
                                    !dirty && !busy,
                                    egui::Button::selectable(current, label),
                                )
                                .on_hover_text(m["logicalPath"].as_str().unwrap_or(""))
                                .clicked()
                            {
                                let props = Properties {
                                    name: str_at(m, "name"),
                                    path: str_at(m, "logicalPath"),
                                    tags: m["tags"]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                    favorite: m["favorite"] == true,
                                };
                                this.selection = Some(Selection {
                                    id: id.to_owned(),
                                    version: str_at(item, "versionId"),
                                    head: str_at(item, "headRevision"),
                                    edit: props.clone(),
                                    original: props,
                                });
                                this.request = None;
                            }
                        }
                    });
            });
        };
        if ui.available_width() > 780. {
            ui.columns(2, |columns| {
                panel(self, &mut columns[0]);
                self.properties(&mut columns[1], copy, view, busy, &entries, &mut intent)
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("library_narrow")
                .show(ui, |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(ui.available_width(), 180.),
                        )),
                        |ui| panel(self, ui),
                    );
                    self.properties(ui, copy, view, busy, &entries, &mut intent);
                });
        }
        intent
    }

    fn properties(
        &mut self,
        ui: &mut egui::Ui,
        copy: Copy,
        view: &Snapshot,
        busy: bool,
        items: &[Value],
        intent: &mut Intent,
    ) {
        let Some(s) = &mut self.selection else { return };
        let Some(item) = items.iter().find(|v| v["assetId"] == s.id) else {
            return;
        };
        card().show(ui, |ui| {
            ui.heading(copy.t("metadata"));
            ui.separator();
            ui.add_enabled_ui(!busy && !view.read_only, |ui| {
                for (key, value) in [
                    ("aName", &mut s.edit.name),
                    ("virtualPath", &mut s.edit.path),
                ] {
                    ui.label(copy.t(key));
                    if ui
                        .add(crate::editor_text::field(
                            egui::TextEdit::singleline(value).desired_width(f32::INFINITY),
                            false,
                        ))
                        .changed()
                    {
                        self.request = None;
                    }
                }
                ui.label(copy.t("aTags"));
                if ui
                    .add(crate::editor_text::field(
                        egui::TextEdit::multiline(&mut s.edit.tags).desired_rows(2),
                        true,
                    ))
                    .changed()
                {
                    self.request = None;
                }
                if ui
                    .checkbox(&mut s.edit.favorite, copy.t("favorite"))
                    .changed()
                {
                    self.request = None;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(s.edit != s.original, egui::Button::new(copy.t("aSave")))
                        .clicked()
                    {
                        *intent = Intent::Run(Action::EditAsset {
                            project: view.project_id.clone().unwrap_or_default(),
                            head: s.head.clone(),
                            asset: s.id.clone(),
                            version: s.version.clone(),
                            name: s.edit.name.clone(),
                            path: s.edit.path.clone(),
                            tags: s.edit.tags.lines().map(str::to_owned).collect(),
                            favorite: s.edit.favorite,
                            request_id: *self.request.get_or_insert_with(Uuid::new_v4),
                        });
                    }
                    if ui
                        .add_enabled(s.edit != s.original, egui::Button::new(copy.t("aDiscard")))
                        .clicked()
                    {
                        s.edit = s.original.clone();
                        self.request = None;
                    }
                });
            });
            ui.separator();
            for (key, val) in [
                ("aSource", &item["source"]["displayName"]),
                ("aLicense", &item["license"]["identifier"]),
                ("aBytes", &item["byteLength"]),
                ("aUsed", &item["usedByCount"]),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(copy.t(key));
                    ui.strong(
                        val.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| val.to_string()),
                    );
                });
            }
            ui.weak(item["contentHash"].as_str().unwrap_or(""));
        });
    }
}

#[cfg(target_os = "android")]
mod mobile {
    use super::{PathBuf, Uuid};
    use crate::android_entry::{PickerCall, documents};

    pub(super) enum Status {
        Pending,
        Cancelled,
        Ready,
    }
    pub(super) struct Selection {
        id: Uuid,
        pub(super) files: Vec<PathBuf>,
    }
    impl Selection {
        pub(super) fn new() -> Result<Self, String> {
            let id = Uuid::new_v4();
            let response = documents(PickerCall::Begin, id)?;
            if response != "ok" {
                return Err(response);
            }
            Ok(Self {
                id,
                files: Vec::new(),
            })
        }
        pub(super) fn poll(&mut self) -> Result<Status, String> {
            if !self.files.is_empty() {
                return Ok(Status::Ready);
            }
            let raw = documents(PickerCall::Poll, self.id)?;
            let response: serde_json::Value =
                serde_json::from_str(&raw).map_err(|_| "ANDROID_DOCUMENT_SELECTION_INVALID")?;
            match response["status"].as_str() {
                Some("pending") => Ok(Status::Pending),
                Some("cancelled") => Ok(Status::Cancelled),
                Some("ready") => {
                    let names = response["names"]
                        .as_array()
                        .filter(|n| (1..=64).contains(&n.len()))
                        .ok_or("ANDROID_DOCUMENT_SELECTION_INVALID")?;
                    let (_, projects) = crate::locations()?;
                    let slot = projects
                        .parent()
                        .ok_or("ANDROID_PRIVATE_STORAGE_UNAVAILABLE")?
                        .join("asset-picker")
                        .join(self.id.to_string());
                    // 只接受授权槽内的叶名。UI 显示原名；Core 沿用桌面相同的分块提交与回执。
                    let mut files = Vec::new();
                    for (index, value) in names.iter().enumerate() {
                        let name = value
                            .as_str()
                            .filter(|s| {
                                !s.is_empty()
                                    && *s != "."
                                    && *s != ".."
                                    && !s.contains(['/', '\\'])
                                    && !s.chars().any(char::is_control)
                            })
                            .ok_or("ANDROID_DOCUMENT_SELECTION_INVALID")?;
                        files.push(slot.join(index.to_string()).join(name));
                    }
                    self.files = files;
                    Ok(Status::Ready)
                }
                _ => Err("ANDROID_DOCUMENT_SELECTION_FAILED".into()),
            }
        }
    }
    impl Drop for Selection {
        fn drop(&mut self) {
            let _ = documents(PickerCall::Release, self.id);
        }
    }
}
fn str_at(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}
fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::WHITE)
        .stroke(egui::Stroke::new(1., BORDER))
        .corner_radius(12)
        .inner_margin(16)
}
pub fn background() -> egui::Frame {
    egui::Frame::new().fill(CANVAS).inner_margin(20)
}

/// 新画板复用的移动端文件选择：开始一次系统选择并逐帧轮询结果。
#[cfg(target_os = "android")]
pub(crate) enum PickStatus {
    Pending,
    Cancelled,
    Ready,
}

#[cfg(target_os = "android")]
pub(crate) struct MobilePick(mobile::Selection);

#[cfg(target_os = "android")]
impl MobilePick {
    pub(crate) fn begin() -> Result<Self, String> {
        Ok(Self(mobile::Selection::new()?))
    }

    pub(crate) fn poll(&mut self) -> Result<PickStatus, String> {
        Ok(match self.0.poll()? {
            mobile::Status::Pending => PickStatus::Pending,
            mobile::Status::Cancelled => PickStatus::Cancelled,
            mobile::Status::Ready => PickStatus::Ready,
        })
    }

    /// 借用暂存文件列表，选择句柄继续持有该槽的释放权。
    pub(crate) fn files(&self) -> &[PathBuf] {
        &self.0.files
    }
}
