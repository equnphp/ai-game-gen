//! 调试配对的资源审阅沿用软件内的候选弹窗。这里只允许显式新增，不能替换已有资产或绑定场景。
use super::*;
use crate::{
    design::{self, ButtonKind},
    project::Snapshot,
    range_objects::object_id,
};
use eframe::egui;
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(crate) fn title(i: usize) -> &'static str {
    [
        "Review 3D model",
        "审阅 3D 模型",
        "審閱 3D 模型",
        "3D モデルを確認",
        "3D 모델 검토",
        "Revisar modelo 3D",
        "Examiner le modèle 3D",
    ][i]
}

#[derive(Clone)]
pub(crate) struct Submission {
    pub project: String,
    pub head: String,
    pub asset: Uuid,
    pub id: Uuid,
    pub model: Arc<Model>,
    branch: String,
    snapshot: String,
}
impl Submission {
    pub fn current(&self, v: &Snapshot) -> bool {
        !v.read_only
            && v.project_id.as_ref() == Some(&self.project)
            && v.head == self.head
            && v.branch_id.as_ref() == Some(&self.branch)
            && v.range_context
                .as_ref()
                .is_some_and(|c| c.0 == self.snapshot)
            && v.documents.iter().any(|d| d["kind"] == "scene3d")
    }
    // 原快照已由 adopt 核对。再次核对活动版本，防止撤销或替换后误报仍在库中。
    pub(crate) fn read_current(
        &self,
        host: &mut crate::core_host::CoreHost,
    ) -> Result<Arc<Model>, String> {
        let data = crate::request(
            host,
            "asset.read",
            Some(&self.project),
            None,
            serde_json::json!({"assetId":self.asset.to_string()}),
        )?;
        if !self.matches(&data) {
            return Err("MODEL_CONTENT_MISMATCH".into());
        }
        let hash = self.model.hash();
        let bytes = host.model_blob(&hash, self.model.glb.len())?;
        let model = Model::from_verified_bytes(&bytes, &hash)?;
        if model.glb != self.model.glb {
            return Err("MODEL_CONTENT_MISMATCH".into());
        }
        Ok(Arc::new(model))
    }
    fn matches(&self, data: &Value) -> bool {
        data["assetId"] == self.asset.to_string()
            && data["contentHash"] == self.model.hash()
            && data["byteLength"] == self.model.glb.len().to_string()
            && data["metadata"]["assetType"] == "model"
            && data["metadata"]["provenance"]["sourceKind"] == "generated"
            && self
                .model
                .metadata()
                .is_ok_and(|m| m == data["metadata"]["model"])
    }
}

pub(crate) struct Candidate {
    pub submission: Submission,
    submitted: bool,
    viewer: Viewer,
    corrected: bool,
}

// 共享显示状态，不把库内模型包装成可提交的对话候选。
pub(super) struct Viewer {
    visible: bool,
    angle: f32,
    since: Instant,
    texture: Option<egui::TextureHandle>,
    last_frame: Option<u64>,
}
impl Candidate {
    pub fn new(start: Uuid, view: &Snapshot, data: &Value, text: &str) -> Result<Self, Error> {
        let project = view.project_id.clone().ok_or("PROJECT_REQUIRED")?;
        let snapshot = data["sourceSnapshot"]
            .as_str()
            .ok_or("MODEL_SNAPSHOT")?
            .to_string();
        let branch = data["sourceBranch"]
            .as_str()
            .ok_or("MODEL_BRANCH")?
            .to_string();
        let (compiled, corrected) = preview_candidate(text)?;
        let model = Arc::new(Model::reopen(&compiled.glb)?);
        model.metadata()?;
        Ok(Self {
            submission: Submission {
                project,
                head: view.head.clone(),
                branch,
                snapshot,
                asset: object_id(&start, "generated-model", 0),
                id: object_id(&start, "adopt-model", 0),
                model,
            },
            submitted: false,
            viewer: Viewer::new(false),
            corrected,
        })
    }

    pub fn saved(&mut self, view: &Snapshot) -> bool {
        if let Some((id, revision, asset)) = &view.model_readback
            && *id == self.submission.id
            && revision == &view.head
        {
            if !Arc::ptr_eq(asset, &self.submission.model) {
                self.submission.model = asset.clone();
                self.viewer.texture = None;
                self.viewer.last_frame = None;
            }
            return true;
        }
        false
    }
    pub fn checking(&self) -> bool {
        self.submitted
    }
    pub fn mark_sent(&mut self) {
        self.submitted = true
    }
    pub fn open(&mut self) {
        self.viewer.visible = true;
        self.viewer.since = Instant::now();
        self.viewer.last_frame = None;
    }
    pub fn summary(&self, i: usize, saved: bool) -> String {
        self.submission.model.summary(i, saved)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        title: &str,
        view: &Snapshot,
        busy: bool,
    ) -> bool {
        if !self.viewer.visible {
            return false;
        }
        let saved = self.saved(view);
        let controls = (!saved).then_some(Controls {
            current: self.submission.current(view),
            corrected: self.corrected,
            submitted: self.submitted,
            busy,
        });
        self.viewer
            .show(ui, i, title, &self.submission.model, controls)
    }
}

impl Model {
    fn summary(&self, i: usize, saved: bool) -> String {
        let m = self;
        let mut nouns = [
            ["parts", "triangles", "tracks", "lights", "emitters"],
            ["部件", "三角形", "动作", "光源", "发射器"],
            ["部件", "三角形", "動作", "光源", "發射器"],
            ["パーツ", "三角形", "動作", "ライト", "エミッター"],
            ["부품", "삼각형", "동작", "조명", "방출기"],
            ["piezas", "triángulos", "pistas", "luces", "emisores"],
            ["pièces", "triangles", "pistes", "lumières", "émetteurs"],
        ][i];
        if i == 0 {
            for ((word, singular), n) in nouns
                .iter_mut()
                .zip(["part", "triangle", "track", "light", "emitter"])
                .zip([m.parts(), m.triangles, m.tracks(), m.lights(), m.emitters()])
            {
                if n == 1 {
                    *word = singular
                }
            }
        }
        let [parts, tri, moves, lights, emitters] = nouns;
        let tag = if saved {
            [
                "Saved",
                "已保存",
                "已儲存",
                "保存済み",
                "저장됨",
                "Guardado",
                "Enregistré",
            ][i]
        } else {
            "GLB"
        };
        format!(
            "{} · {tag}\n{} {parts} · {} {tri}\n{} {moves} · {} {lights} · {} {emitters}",
            m.name(),
            m.parts(),
            m.triangles,
            m.tracks(),
            m.lights(),
            m.emitters()
        )
    }
}

struct Controls {
    corrected: bool,
    submitted: bool,
    current: bool,
    busy: bool,
}

impl Viewer {
    pub(super) fn new(visible: bool) -> Self {
        Self {
            visible,
            angle: 0.56,
            since: Instant::now(),
            texture: None,
            last_frame: None,
        }
    }
    pub(super) fn inspect(&mut self, ui: &mut egui::Ui, i: usize, model: &Model) -> bool {
        self.show(ui, i, title(i), model, None);
        self.visible
    }
    fn viewport(&mut self, ui: &mut egui::Ui, m: &Model) {
        let side = ui
            .available_width()
            .min((ui.ctx().content_rect().height() * 0.40).clamp(140., 272.));
        let (rect, r) =
            ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click_and_drag());
        if r.dragged() {
            self.angle += r.drag_delta().x * 0.012;
            self.last_frame = None;
        }
        if r.clicked() {
            self.since = Instant::now();
            self.last_frame = None;
        }
        let moving = m.tracks() > 0 || m.emitters() > 0;
        let frame = if moving {
            (self.since.elapsed().as_secs_f64() * 24.) as u64
        } else {
            0
        };
        if self.last_frame != Some(frame)
            && let Ok(pixels) = m.preview(384, (frame % 48) as f32 / 24., self.angle)
        {
            let image = egui::ColorImage::from_rgb([384, 384], &pixels);
            if let Some(t) = &mut self.texture {
                t.set(image, egui::TextureOptions::LINEAR)
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "asset3d-review",
                    image,
                    egui::TextureOptions::LINEAR,
                ))
            }
            self.last_frame = Some(frame);
        }
        if let Some(tex) = &self.texture {
            egui::Image::new((tex.id(), rect.size()))
                .corner_radius(10)
                .paint_at(ui, rect);
            let ink = egui::Color32::from_rgb(198, 216, 239);
            if moving {
                ui.painter().text(
                    rect.right_top() + egui::vec2(-30., 20.),
                    egui::Align2::RIGHT_CENTER,
                    format!("{:.1} s", (frame % 48) as f32 / 24.),
                    egui::FontId::proportional(12.),
                    ink,
                );
            }
            for (corner, sx, sy) in [
                (rect.left_top(), 1., 1.),
                (rect.right_top(), -1., 1.),
                (rect.left_bottom(), 1., -1.),
                (rect.right_bottom(), -1., -1.),
            ] {
                let start = corner + egui::vec2(17. * sx, 17. * sy);
                for delta in [egui::vec2(9. * sx, 0.), egui::vec2(0., 9. * sy)] {
                    ui.painter().line_segment(
                        [start, start + delta],
                        egui::Stroke::new(1.5, ink.gamma_multiply(0.6)),
                    );
                }
            }
        }
        if moving {
            ui.ctx().request_repaint_after(Duration::from_millis(41));
        }
    }
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        title: &str,
        model: &Model,
        controls: Option<Controls>,
    ) -> bool {
        let saved = controls.is_none();
        let Controls {
            corrected,
            busy,
            submitted,
            current,
        } = controls.unwrap_or(Controls {
            corrected: false,
            busy: false,
            submitted: false,
            current: false,
        });
        let mut adopt = false;
        let copy = super::review_copy::COPY[i];
        let muted = egui::Color32::from_rgb(83, 105, 132);
        let modal_frame = egui::Frame::new()
            .inner_margin(20)
            .corner_radius(16)
            .fill(design::PAPER)
            .stroke(egui::Stroke::new(1., design::LINE));
        let modal = egui::Modal::new(egui::Id::unique("model-review"))
            .frame(modal_frame)
            .backdrop_color(egui::Color32::from_rgba_unmultiplied(23, 43, 77, 92))
            .show(ui.ctx(), |ui| {
                ui.set_width((ui.ctx().content_rect().width() - 74.).clamp(180., 420.));
                ui.spacing_mut().item_spacing = egui::vec2(10., 12.);
                // 候选名来自实际制品。长名字另起一行，不固定稿中的演示编号。
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(if saved { title } else { copy.title })
                            .size(18.)
                            .strong()
                            .color(design::INK),
                    );
                    ui.label(egui::RichText::new(model.name()).size(12.).color(muted));
                });
                let max_height = (ui.ctx().content_rect().height() - 190.).max(78.);
                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .show(ui, |ui| {
                        let origin = if saved {
                            [
                                "Project asset · Original GLB",
                                "工程资源 · GLB 原件",
                                "專案資源 · GLB 原件",
                                "プロジェクト · 元の GLB",
                                "프로젝트 · 원본 GLB",
                                "Recurso del proyecto · GLB original",
                                "Ressource du projet · GLB d’origine",
                            ][i]
                        } else {
                            copy.source
                        };
                        ui.label(egui::RichText::new(origin).size(13.).color(muted));
                        if corrected {
                            ui.colored_label(design::WARNING,[
                                "Removed extra braces around shape names. Check the preview before adding.",
                                "已去掉形状名称外多余的花括号，请核对预览后再采用。",
                                "已移除形狀名稱外多餘的大括號，請確認預覽後再採用。",
                                "形状名の余分な波括弧を削除しました。追加前にプレビューを確認してください。",
                                "모양 이름의 불필요한 중괄호를 제거했습니다. 추가 전에 미리보기를 확인하세요.",
                                "Se quitaron las llaves sobrantes de los nombres de forma. Revisa la vista previa.",
                                "Accolades superflues retirées des noms de forme. Vérifiez l’aperçu avant l’ajout.",
                            ][i]);
                        }
                        ui.vertical_centered(|ui| self.viewport(ui, model));
                        let hint = if model.tracks() == 0 && model.emitters() == 0 {
                            [
                                "Drag to rotate",
                                "拖动旋转",
                                "拖動旋轉",
                                "ドラッグで回転",
                                "드래그하여 회전",
                                "Gira al arrastrar",
                                "Glisser pour tourner",
                            ][i]
                        } else {
                            copy.gesture
                        };
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new(hint)
                                    .size(13.)
                                    .color(egui::Color32::from_rgb(32, 90, 205)),
                            )
                        });
                        let rule = |ui: &mut egui::Ui| {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 1.),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, 0, design::LINE);
                        };
                        let label = |text: &str| egui::RichText::new(text).size(12.).color(muted);
                        let count = |n: usize| {
                            egui::RichText::new(n.to_string())
                                .size(15.)
                                .strong()
                                .color(design::INK)
                        };
                        rule(ui);
                        ui.columns(2, |cols| {
                            for (col, (name, n)) in cols.iter_mut().zip([
                                (copy.parts, model.parts()),
                                (copy.triangles, model.triangles),
                            ]) {
                                col.horizontal_wrapped(|ui| {
                                    ui.label(label(name));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| ui.label(count(n)),
                                    );
                                });
                            }
                        });
                        rule(ui);
                        ui.columns(3, |cols| {
                            for (col, (name, n)) in cols.iter_mut().zip([
                                (copy.tracks, model.tracks()),
                                (copy.lights, model.lights()),
                                (copy.emitters, model.emitters()),
                            ]) {
                                col.vertical_centered(|ui| {
                                    ui.spacing_mut().item_spacing.y = 7.;
                                    ui.label(label(name));
                                    ui.label(count(n));
                                });
                            }
                        });
                        egui::Frame::new()
                            .fill(egui::Color32::from_rgb(255, 246, 230))
                            .inner_margin(11)
                            .corner_radius(10)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let amber = egui::Color32::from_rgb(135, 84, 16);
                                ui.horizontal(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(14., 14.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_stroke(
                                        rect.center(),
                                        6.5,
                                        egui::Stroke::new(1., amber),
                                    );
                                    ui.painter().text(
                                        rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "i",
                                        egui::FontId::proportional(11.),
                                        amber,
                                    );
                                    ui.label(
                                        egui::RichText::new(copy.rights)
                                            .size(13.)
                                            .strong()
                                            .color(amber),
                                    );
                                });
                                ui.label(
                                    egui::RichText::new(copy.license)
                                        .size(12.)
                                        .color(design::INK),
                                );
                            });
                        if !saved {
                            ui.label(label(copy.scene));
                            if busy {
                                ui.label(
                                    [
                                        "Working…",
                                        "处理中…",
                                        "處理中…",
                                        "処理中…",
                                        "처리 중…",
                                        "Procesando…",
                                        "Traitement…",
                                    ][i],
                                );
                            } else if !current {
                                ui.label(
                                    [
                                        "Project changed",
                                        "工程版本已变化",
                                        "專案版本已變更",
                                        "プロジェクトが変わりました",
                                        "프로젝트 변경됨",
                                        "Proyecto modificado",
                                        "Projet modifié",
                                    ][i],
                                );
                            }
                        }
                    });
                ui.horizontal_wrapped(|ui| {
                    let close_width = if saved { ui.available_width() } else { 94. };
                    if ui
                        .add(
                            design::button(copy.close, None, ButtonKind::Default)
                                .min_size(egui::vec2(close_width, 44.)),
                        )
                        .clicked()
                    {
                        ui.close()
                    }
                    let apply = if submitted {
                        [
                            "Check save",
                            "核对保存结果",
                            "核對儲存結果",
                            "保存を確認",
                            "저장 확인",
                            "Comprobar",
                            "Vérifier",
                        ][i]
                    } else {
                        copy.apply
                    };
                    if !saved
                        && ui
                            .add_enabled(
                                !busy && (submitted || current) && self.texture.is_some(),
                                design::button(apply, None, ButtonKind::Primary)
                                    .min_size(egui::vec2(ui.available_width(), 44.)),
                            )
                            .clicked()
                    {
                        adopt = true;
                        ui.close()
                    }
                })
            });
        self.visible = !modal.should_close() && !adopt;
        adopt
    }
}
