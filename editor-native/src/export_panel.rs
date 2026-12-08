//! 从当前工程读取离线导出配置，并将用户确认的修改交给 Core 事务。
use crate::{
    map_copy::Copy,
    project::{Action, Snapshot},
};
use eframe::egui::{self, Color32, RichText};
use gamegen_editor_native::{core_host::CoreHost, request};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use sha2::{Digest, Sha256};
const TARGETS: [(&str, &str, &str); 7] = [
    ("h5", "H5", "h5-v1"),
    ("apk", "Android APK", "apk-webview-v1"),
    ("wechat", "xWechat", "wechat-v1"),
    ("douyin", "xDouyin", "douyin-v1"),
    ("cocos", "Cocos Creator 3.8.7", "cocos-creator-3.8"),
    ("laya", "LayaAir 3.3.11", "layaair-3.3"),
    ("godot", "Godot 4.5.1", "godot-4.5"),
];
const INK: Color32 = Color32::from_rgb(23, 43, 77);
const BLUE: Color32 = Color32::from_rgb(36, 107, 238);
const BORDER: Color32 = Color32::from_rgb(226, 233, 242);

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    package_id: String,
    app_id: String,
    version_name: String,
    version_code: u32,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
struct Display {
    orientation: String,
    width: u32,
    height: u32,
    fit: String,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Body {
    target: String,
    profile_id: String,
    entry_scene: Value,
    identity: Identity,
    display: Display,
    environment: Value,
    public_options: Value,
    module_overrides: Value,
    app_display_name: String,
}
pub struct Catalog {
    head: String,
    project: String,
    name: String,
    scenes: Vec<(String, String)>,
    documents: Vec<(String, Body)>,
}
impl Catalog {
    pub fn load(host: &mut CoreHost, view: &Snapshot) -> Result<Self, String> {
        let project = view.project_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        let read =
            |h: &mut CoreHost, op: &str, params: Value| request(h, op, Some(project), None, params);
        let info = read(host, "project.read", json!({}))?;
        let expected = match info["schemaCatalogHash"].as_str() {
            Some(crate::map_adoption::EXPORT_CATALOG) => {
                "sha256:ccdf76796d988404f5985a32f47e1c3ad8ea6c35c992580d59eff67d319c224e"
            }
            Some(crate::map_adoption::PUBLIC_CATALOG | crate::map_adoption::ANIMATION_CATALOG
                | crate::map_adoption::ANIMATION_TINT_CATALOG) => {
                "sha256:5f2d807ca6a0531fbe94e40511e46b3501c417ae18f8eb297d002742a45cee30"
            }
            _ => return Err("EXPORT_SCHEMA_UNAVAILABLE".into()),
        };
        if info["formatVersion"] != 2 {
            return Err("EXPORT_SCHEMA_UNAVAILABLE".into());
        }
        let desc = read(
            host,
            "schema.describe",
            json!({"kind":"project.export","schemaVersion":2}),
        )?;
        let actual = format!(
            "sha256:{:x}",
            Sha256::digest(serde_json::to_vec(&desc["schemaJson"]).map_err(|e| e.to_string())?)
        );
        let mut paths: Vec<_> = desc["mutationPaths"]["set_field"]
            .as_array()
            .ok_or("EXPORT_SCHEMA_MISMATCH")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        paths.sort_unstable();
        if actual != expected
            || desc["schemaHash"] != expected
            || desc["status"] != "implemented"
            || paths != ["/appDisplayName", "/display", "/entryScene", "/identity"]
            || desc["mutationPaths"]["remove_field"] != json!([])
        {
            return Err("EXPORT_SCHEMA_MISMATCH".into());
        }
        let mut scenes = Vec::new();
        let mut documents = Vec::new();
        for row in &view.documents {
            let kind = row["kind"].as_str().ok_or("DOCUMENT_INVALID")?;
            if kind != "scene" && kind != "project.export" {
                continue;
            }
            let key = row["id"].as_str().ok_or("DOCUMENT_INVALID")?.to_owned();
            let doc = read(host, "document.read", json!({"documentId":key}))?;
            if doc["kind"] != kind
                || doc["documentId"] != key
                || doc["versionId"] != row["versionId"]
            {
                return Err("EXPORT_VIEW_STALE".into());
            }
            if kind == "scene" {
                scenes.push((key, doc["body"]["name"].as_str().unwrap_or("").to_owned()));
            } else {
                documents.push((
                    key,
                    serde_json::from_value(doc["body"].clone()).map_err(|e| e.to_string())?,
                ));
            }
        }
        // 先读全部文档，再核对修订。作者不能根据混合了两个修订的目录保存。
        let latest = read(host, "project.read", json!({}))?;
        if info["headRevision"] != view.head || latest["headRevision"] != view.head {
            return Err("EXPORT_VIEW_STALE".into());
        }
        let default = info["rootDocuments"]["defaultSceneId"].as_str();
        scenes.sort_by_key(|(id, _)| Some(id.as_str()) != default);
        Ok(Self {
            project: project.to_owned(),
            name: view.name.clone(),
            head: view.head.clone(),
            scenes,
            documents,
        })
    }
}
impl Catalog {
    /// 已保存的场景文档 (id, 名称)，供 APK 目标页选择启动场景。
    pub(crate) fn scenes(&self) -> &[(String, String)] {
        &self.scenes
    }
}
struct Form {
    doc: String,
    existing: bool,
    initial: Body,
    edit: Body,
}
impl Form {
    fn new(cat: &Catalog, target: &str) -> Self {
        let scene = cat.scenes.first().map(|s| s.0.as_str()).unwrap_or("");
        let edit = Body {
            target: target.into(),
            profile_id: TARGETS
                .iter()
                .find(|t| t.0 == target)
                .map(|t| t.2)
                .unwrap_or_default()
                .into(),
            app_display_name: cat.name.clone(),
            entry_scene: json!({"kind":"document","type":"scene","scopeDocumentId":null,"id":scene}),
            identity: Identity {
                package_id: String::new(),
                app_id: String::new(),
                version_name: "1.0".into(),
                version_code: 1,
            },
            display: Display {
                orientation: "auto".into(),
                width: 1280,
                height: 720,
                fit: "contain".into(),
            },
            environment: Value::Null,
            public_options: json!({}),
            module_overrides: json!({}),
        };
        Self {
            doc: Uuid::new_v4().to_string(),
            existing: false,
            initial: edit.clone(),
            edit,
        }
    }
    fn operations(&self) -> Result<Vec<Value>, String> {
        let value = serde_json::to_value(&self.edit).map_err(|e| e.to_string())?;
        if !self.existing {
            return Ok(vec![
                json!({"kind":"create_document","documentId":self.doc,"documentKind":"project.export","schemaVersion":2,"body":value}),
            ]);
        }
        let initial = serde_json::to_value(&self.initial).map_err(|e| e.to_string())?;
        // 目标和 profile 冻结；identity 与 display 按整对象修改。
        Ok(["appDisplayName","entryScene","identity","display"].iter().filter(|k|initial[**k]!=value[**k])
            .map(|k|json!({"kind":"set_field","documentId":self.doc,"path":format!("/{k}"),"value":value[*k]})).collect())
    }
}
#[derive(Default)]
pub struct ExportPanel {
    #[cfg(target_os = "android")]
    signing: crate::android_signing_panel::Panel,
    #[cfg(all(windows, target_arch = "x86_64"))]
    h5: crate::h5_panel::Panel,
    form: Option<Form>,
    sent: Option<(Uuid, Vec<Value>)>,
    reload: bool,
    selected: String,
    message: String,
    saved: String,
    icon: Option<egui::TextureHandle>,
}
pub enum Intent {
    Stay,
    Back,
    Run(Action),
}
impl ExportPanel {
    #[cfg(target_os = "android")]
    pub fn dismiss_overlay(&mut self) -> bool {
        self.signing.dismiss()
    }
    pub fn dirty(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.initial != f.edit)
    }
    pub fn receive(&mut self, v: &Snapshot, result: &Result<String, String>) {
        if let Err(e) = result {
            self.message = e.clone();
            return;
        }
        self.message.clear();
        if let Some((id, rev)) = &v.document_receipt
            && self.sent.as_ref().is_some_and(|s| s.0 == *id)
        {
            self.saved = rev.clone();
            self.selected = self
                .form
                .as_ref()
                .map(|f| f.doc.clone())
                .unwrap_or_default();
            self.form = None;
            self.sent = None;
            self.reload = true;
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        c: Copy,
        v: &Snapshot,
        busy: bool,
        #[cfg(all(windows, target_arch = "x86_64"))] hwnd: isize,
    ) -> Intent {
        if self.reload && !busy {
            self.reload = false;
            return Intent::Run(Action::ExportCatalog);
        }
        let mut intent = Intent::Stay;
        ui.style_mut().visuals = egui::Visuals::light();
        let dirty = self.dirty();
        #[cfg(all(windows, target_arch = "x86_64"))]
        if crate::h5_panel::Panel::active(v) {
            if !self.message.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.message);
            }
            return self
                .h5
                .show(ui, c, v, None, busy, hwnd)
                .map_or(Intent::Stay, Intent::Run);
        }
        let icon = self.icon.get_or_insert_with(|| {
            let alpha = include_bytes!("map_assets/发布与导出.alpha");
            ui.ctx().load_texture(
                "gamegen-export",
                egui::ColorImage::new(
                    [19, 19],
                    alpha
                        .iter()
                        .map(|a| Color32::from_white_alpha(*a))
                        .collect(),
                ),
                egui::TextureOptions::LINEAR,
            )
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!dirty && !busy, egui::Button::new(c.t("aBack")))
                .clicked()
            {
                intent = Intent::Back
            }
            ui.separator();
            ui.label(&v.name);
            ui.label("/");
            ui.add(egui::Image::new((icon.id(), egui::vec2(19., 19.))).tint(BLUE));
            ui.strong(c.t("xTitle"));
            if ui
                .add_enabled(!dirty && !busy, egui::Button::new(c.t("aReload")))
                .clicked()
            {
                self.form = None;
                intent = Intent::Run(Action::ExportCatalog)
            }
        });
        ui.separator();
        ui.add_space(12.);
        ui.label(RichText::new(c.t("xTitle")).size(23.).strong().color(INK));
        if !self.message.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.message);
        }
        if !self.saved.is_empty() {
            ui.colored_label(
                Color32::from_rgb(22, 129, 107),
                format!("{} {}", c.t("aSaved"), self.saved),
            );
        }
        if busy {
            ui.spinner();
        }
        let Some(cat) = &v.exports else { return intent };
        if self.form.is_none() {
            self.form = Some(
                cat.documents
                    .iter()
                    .find(|(id, _)| id == &self.selected)
                    .or_else(|| cat.documents.iter().find(|(_, body)| body.target == "h5"))
                    .map(|(id, b)| Form {
                        doc: id.clone(),
                        existing: true,
                        initial: b.clone(),
                        edit: b.clone(),
                    })
                    .unwrap_or_else(|| Form::new(cat, "h5")),
            );
        }
        ui.add_space(12.);
        egui::ScrollArea::vertical()
            .id_salt("export_page")
            .show(ui, |ui| {
                ui.add_enabled_ui(!busy && !dirty, |ui| {
                    ui.label(c.t("xTarget"));
                    ui.horizontal_wrapped(|ui| {
                        for (target, key, _) in TARGETS {
                            let label = if key.starts_with('x') { c.t(key) } else { key };
                            let active =
                                self.form.as_ref().is_some_and(|f| f.edit.target == target);
                            if ui.selectable_label(active, label).clicked() {
                                #[cfg(target_os = "android")]
                                {
                                    self.signing = Default::default();
                                }
                                self.selected.clear();
                                self.sent = None;
                                self.form = Some(
                                    cat.documents
                                        .iter()
                                        .find(|(_, b)| b.target == target)
                                        .map(|(id, b)| Form {
                                            doc: id.clone(),
                                            existing: true,
                                            initial: b.clone(),
                                            edit: b.clone(),
                                        })
                                        .unwrap_or_else(|| Form::new(cat, target)),
                                );
                            }
                        }
                    });
                    if let Some(f) = &mut self.form {
                        let current = f.edit.target.clone();
                        egui::ComboBox::from_id_salt("export_document")
                            .selected_text(if f.existing {
                                format!("{} · {}", f.initial.app_display_name, &f.doc[..8])
                            } else {
                                c.t("xNew").to_owned()
                            })
                            .show_ui(ui, |ui| {
                                for (id, b) in
                                    cat.documents.iter().filter(|(_, b)| b.target == current)
                                {
                                    if ui
                                        .selectable_label(
                                            f.doc == *id,
                                            format!("{} · {}", b.app_display_name, &id[..8]),
                                        )
                                        .clicked()
                                    {
                                        *f = Form {
                                            doc: id.clone(),
                                            existing: true,
                                            initial: b.clone(),
                                            edit: b.clone(),
                                        };
                                        self.sent = None;
                                    }
                                }
                                if ui.selectable_label(!f.existing, c.t("xNew")).clicked() {
                                    *f = Form::new(cat, &current);
                                    self.sent = None;
                                }
                            });
                    }
                });
                let Some(f) = &mut self.form else { return };
                ui.add_space(12.);
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(16)
                    .corner_radius(12)
                    .stroke(egui::Stroke::new(1., BORDER))
                    .show(ui, |ui| {
                        ui.strong(&f.edit.profile_id);
                        ui.separator();
                        ui.add_enabled_ui(!busy && !v.read_only, |ui| {
                            field(ui, c.t("xName"), &mut f.edit.app_display_name);
                            ui.label(c.t("xScene"));
                            let scene = f.edit.entry_scene["id"].as_str().unwrap_or("");
                            let selected = cat
                                .scenes
                                .iter()
                                .find(|s| s.0 == scene)
                                .map(|s| s.1.as_str())
                                .unwrap_or("—");
                            egui::ComboBox::from_id_salt("export_scene")
                                .selected_text(selected)
                                .show_ui(ui, |ui| {
                                    for (id, label) in &cat.scenes {
                                        ui.selectable_value(
                                            &mut f.edit.entry_scene["id"],
                                            json!(id),
                                            label,
                                        );
                                    }
                                });
                            field(ui, c.t("xPackage"), &mut f.edit.identity.package_id);
                            field(ui, "App ID", &mut f.edit.identity.app_id);
                            field(ui, c.t("xVersion"), &mut f.edit.identity.version_name);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(c.t("xCode"));
                                ui.add(egui::DragValue::new(&mut f.edit.identity.version_code));
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(c.t("xSize"));
                                ui.add(
                                    egui::DragValue::new(&mut f.edit.display.width)
                                        .range(1..=u32::MAX),
                                );
                                ui.label("×");
                                ui.add(
                                    egui::DragValue::new(&mut f.edit.display.height)
                                        .range(1..=u32::MAX),
                                );
                            });
                            for (key, field, options) in [
                                (
                                    "xOrientation",
                                    &mut f.edit.display.orientation,
                                    ["auto", "landscape", "portrait"],
                                ),
                                (
                                    "xFit",
                                    &mut f.edit.display.fit,
                                    ["contain", "cover", "expand"],
                                ),
                            ] {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(c.t(key));
                                    for item in options {
                                        ui.selectable_value(field, item.to_owned(), c.t(item));
                                    }
                                });
                            }
                            ui.add_space(12.);
                            let valid = !f.edit.app_display_name.trim().is_empty()
                                && f.edit.app_display_name.chars().count() <= 80
                                && !cat.scenes.is_empty()
                                && (f.edit.target != "apk"
                                    || (!f.edit.identity.package_id.is_empty()
                                        && f.edit.identity.version_code > 0));
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add_enabled(
                                        valid && (!f.existing || f.edit != f.initial),
                                        egui::Button::new(
                                            RichText::new(c.t("xSave")).color(Color32::WHITE),
                                        )
                                        .fill(BLUE),
                                    )
                                    .clicked()
                                {
                                    match f.operations() {
                                        Ok(ops) => {
                                            let request_id = self
                                                .sent
                                                .as_ref()
                                                .filter(|s| s.1 == ops)
                                                .map(|s| s.0)
                                                .unwrap_or_else(Uuid::new_v4);
                                            self.sent = Some((request_id, ops.clone()));
                                            intent = Intent::Run(Action::WriteDocument {
                                                project: cat.project.clone(),
                                                revision: cat.head.clone(),
                                                target: f.doc.clone(),
                                                operations: ops,
                                                request_id,
                                            });
                                        }
                                        Err(e) => self.message = e,
                                    }
                                }
                                if ui
                                    .add_enabled(
                                        f.edit != f.initial,
                                        egui::Button::new(c.t("aDiscard")),
                                    )
                                    .clicked()
                                {
                                    f.edit = f.initial.clone();
                                    self.sent = None
                                }
                            });
                        });
                        #[cfg(target_os = "android")]
                        if f.edit.target == "apk" {
                            self.signing.show(ui, c);
                        }
                        #[cfg(all(windows, target_arch = "x86_64"))]
                        if f.edit.target == "h5"
                            && let Some(action) = self.h5.show(
                                ui,
                                c,
                                v,
                                (f.existing && !dirty).then_some(f.doc.as_str()),
                                busy,
                                hwnd,
                            )
                        {
                            intent = Intent::Run(action);
                        }
                    });
            });
        intent
    }
}
fn field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.add(crate::editor_text::field(
        egui::TextEdit::singleline(value).desired_width(ui.available_width().min(480.)),
        false,
    ));
}
