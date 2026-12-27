//! 资源面板只持有当前选择的转台。离开、换工程或目录变化后丢弃迟到的响应。
use super::{Model, library::Entry, review::Viewer};
use crate::{
    design::{self, ButtonKind},
    imports_panel::ImportFacts,
    project::Action,
};
use eframe::egui;
use std::sync::mpsc;

#[derive(Default)]
pub(crate) struct Gallery {
    selection: Option<Selection>,
    control: super::placement_panel::Control,
}
struct Selection {
    project: String,
    head: String,
    entry: Entry,
    state: State,
}
enum State {
    Waiting(mpsc::Receiver<Result<Model, String>>),
    Ready(Model, Viewer),
    Failed(String),
}

impl Gallery {
    pub(crate) fn navigate(&mut self) -> bool {
        std::mem::take(&mut self.control.jump)
    }
    pub(crate) fn dismiss(&mut self) -> bool {
        self.control.dismiss() || self.selection.take().is_some()
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        facts: &ImportFacts<'_>,
        view: &crate::project::Snapshot,
        in_scene: bool,
        copy: crate::map_copy::Copy,
    ) -> Option<Action> {
        let items = facts.assets.unwrap_or(&[]);
        let d = view.selected.as_ref().unwrap_or(&serde_json::Value::Null);
        let mut models = items
            .iter()
            .filter(|row| {
                !in_scene
                    || d["body"]["resources"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|r| r["id"] == row["assetId"]))
            })
            .filter_map(|row| Entry::parse(row).map(|e| (row, e)))
            .peekable();
        if self.selection.as_ref().is_some_and(|s| {
            s.project != facts.project
                || s.head != facts.head
                || !models.clone().any(|(_, e)| e == s.entry)
        }) {
            self.dismiss();
        }
        if models.peek().is_none() {
            self.control.dismiss();
            if let Some(action) = self.control.receipt(ui, i, view, facts.busy) {
                return Some(action);
            }
            if in_scene && !view.scene_assets.failures.is_empty() {
                ui.label(super::placement_copy::text(i, "removed"));
            }
            return None;
        }
        if let Some(s) = &mut self.selection {
            if let State::Waiting(rx) = &s.state {
                match rx.try_recv() {
                    Ok(Ok(model)) => s.state = State::Ready(model, Viewer::new(true)),
                    Ok(Err(code)) => s.state = State::Failed(code),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        s.state = State::Failed("MODEL_READ_FAILED".into())
                    }
                    Err(mpsc::TryRecvError::Empty) => ui
                        .ctx()
                        .request_repaint_after(std::time::Duration::from_millis(80)),
                }
            }
            if let State::Ready(model, viewer) = &mut s.state
                && !viewer.inspect(ui, i, model)
            {
                self.dismiss();
            }
        }
        let mut action = self.control.modal(ui, i, view, in_scene, facts.busy);
        design::panel(ui, |ui| {
            super::placement_panel::heading(
                ui,
                "组件包",
                if in_scene {
                    super::placement_copy::text(i, "registry")
                } else {
                    [
                        "Project models",
                        "工程模型",
                        "專案模型",
                        "プロジェクトのモデル",
                        "프로젝트 모델",
                        "Modelos del proyecto",
                        "Modèles du projet",
                    ][i]
                },
                false,
            );
            ui.separator();
            if let Some(check) = self.control.receipt(ui, i, view, facts.busy) {
                action = Some(check)
            }
            if in_scene && !view.scene_assets.failures.is_empty() {
                ui.label(super::placement_copy::text(i, "removed"));
            }
            let waiting = matches!(
                self.selection.as_ref().map(|s| &s.state),
                Some(State::Waiting(_))
            );
            if let Some(Selection {
                state: State::Failed(code),
                ..
            }) = &self.selection
            {
                let error = [
                    "Cannot open original",
                    "无法打开原件",
                    "無法開啟原件",
                    "元のモデルを開けません",
                    "원본을 열 수 없음",
                    "No se puede abrir el original",
                    "Impossible d’ouvrir l’original",
                ][i];
                ui.label(format!("{error} · {code}"));
                let refresh = [
                    "Refresh",
                    "刷新",
                    "重新整理",
                    "更新",
                    "새로 고침",
                    "Actualizar",
                    "Actualiser",
                ][i];
                if ui
                    .add_enabled(
                        !facts.busy,
                        design::button(refresh, None, ButtonKind::Default),
                    )
                    .clicked()
                {
                    self.dismiss();
                    action = Some(Action::Assets);
                }
            }
            // 区分同名资源；行内固定预览按钮的宽度，长名称可折行，不挤压触控区。
            egui::ScrollArea::vertical()
                .id_salt("project-glb")
                .max_height(if in_scene { 238. } else { 324. })
                .show(ui, |ui| {
                    for (row, entry) in models {
                        ui.push_id(entry.id, |ui| {
                            egui::Frame::new()
                                .fill(design::CANVAS)
                                .corner_radius(10)
                                .inner_margin(9)
                                .stroke(egui::Stroke::new(
                                    1.,
                                    egui::Color32::from_rgb(199, 216, 252),
                                ))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (r, _) = ui.allocate_exact_size(
                                            egui::vec2(18., 18.),
                                            egui::Sense::hover(),
                                        );
                                        crate::icons::paint(
                                            ui.painter(),
                                            r,
                                            "立方体",
                                            design::LINK,
                                        );
                                        let w = (ui.available_width()
                                            - ui.spacing().item_spacing.x
                                            - 96.)
                                            .max(64.);
                                        ui.vertical(|ui| {
                                            ui.set_width(w);
                                            ui.label(
                                                egui::RichText::new(
                                                    row["metadata"]["name"]
                                                        .as_str()
                                                        .unwrap_or("GLB"),
                                                )
                                                .size(13.)
                                                .color(design::INK),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "GLB · {} KiB · {:.8}",
                                                    entry.size.div_ceil(1024),
                                                    entry.id.to_string()
                                                ))
                                                .size(11.)
                                                .color(design::MUTED),
                                            );
                                        });
                                        let label = if waiting
                                            && self
                                                .selection
                                                .as_ref()
                                                .is_some_and(|s| s.entry == entry)
                                        {
                                            [
                                                "Loading…",
                                                "读取中…",
                                                "讀取中…",
                                                "読込中…",
                                                "읽는 중…",
                                                "Cargando…",
                                                "Lecture…",
                                            ][i]
                                        } else {
                                            [
                                                "Preview",
                                                "预览",
                                                "預覽",
                                                "プレビュー",
                                                "미리보기",
                                                "Ver",
                                                "Aperçu",
                                            ][i]
                                        };
                                        if ui
                                            .add_enabled(
                                                !facts.busy && !waiting && action.is_none(),
                                                design::button(label, None, ButtonKind::Default)
                                                    .min_size(egui::vec2(96., 44.)),
                                            )
                                            .clicked()
                                        {
                                            let (reply, rx) = mpsc::channel();
                                            self.selection = Some(Selection {
                                                project: facts.project.into(),
                                                head: facts.head.into(),
                                                entry: entry.clone(),
                                                state: State::Waiting(rx),
                                            });
                                            action = Some(Action::ReadModel {
                                                project: facts.project.into(),
                                                head: facts.head.into(),
                                                entry: entry.clone(),
                                                reply,
                                            });
                                        }
                                    });
                                });
                            self.control.row(
                                ui,
                                i,
                                view,
                                row,
                                in_scene,
                                facts.busy || waiting || action.is_some(),
                            );
                        });
                    }
                });
            // 撤销和重做完全沿用工程历史，所有回执都由 Core 重新读取。
            if !view.read_only
                && !view
                    .documents
                    .iter()
                    .any(|d| d["kind"] == "scene3d.fps_rules")
            {
                ui.horizontal_wrapped(|ui| {
                    for (label, enabled, op) in [
                        (copy.t("aUndo"), view.undo, Action::Undo),
                        (copy.t("aRedo"), view.redo, Action::Redo),
                    ] {
                        if ui
                            .add_enabled(
                                enabled
                                    && !facts.busy
                                    && !waiting
                                    && action.is_none()
                                    && !view.scene_model_receipt.as_ref().is_some_and(|s| s.2),
                                design::button(label, None, ButtonKind::Default)
                                    .min_size(egui::vec2(80., 44.)),
                            )
                            .clicked()
                        {
                            action = Some(op);
                        }
                    }
                });
            }
        });
        ui.add_space(10.);
        action
    }
}
