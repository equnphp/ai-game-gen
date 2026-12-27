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
    pub(crate) fn dismiss(&mut self) -> bool {
        self.selection.take().is_some()
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        facts: &ImportFacts<'_>,
    ) -> Option<Action> {
        let items = facts.assets.unwrap_or(&[]);
        let mut models = items
            .iter()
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
        let mut action = None;
        design::panel(ui, |ui| {
            design::panel_heading(
                ui,
                [
                    "Project models",
                    "工程模型",
                    "專案模型",
                    "プロジェクトのモデル",
                    "프로젝트 모델",
                    "Modelos del proyecto",
                    "Modèles du projet",
                ][i],
            );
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
                .max_height(224.)
                .show(ui, |ui| {
                    for (row, entry) in models {
                        ui.push_id(entry.id, |ui| {
                            ui.horizontal(|ui| {
                                let w = (ui.available_width() - ui.spacing().item_spacing.x - 96.)
                                    .max(64.);
                                ui.vertical(|ui| {
                                    ui.set_width(w);
                                    ui.label(
                                        egui::RichText::new(
                                            row["metadata"]["name"].as_str().unwrap_or("GLB"),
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
                                    && self.selection.as_ref().is_some_and(|s| s.entry == entry)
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
                                            .min_size(egui::vec2(86., 44.)),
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
                                        entry,
                                        reply,
                                    });
                                }
                            });
                        });
                    }
                });
        });
        ui.add_space(10.);
        action
    }
}
