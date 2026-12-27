//! 登记与放置各有独立确认。确认基于打开时的工程和文档，只能作用于该版本。
use super::{
    library::Entry,
    placement::Plan,
    placement_copy::text,
    reference::{Relation, relation},
};
use crate::{
    design::{self, ButtonKind},
    project::{Action, Snapshot},
};
use eframe::egui;
use serde_json::Value;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Control {
    review: Option<(Plan, String, String)>,
    pub jump: bool,
    awaiting: Option<Uuid>,
}

fn note(ui: &mut egui::Ui, s: impl Into<String>) {
    ui.label(egui::RichText::new(s).size(12.).color(design::MUTED));
}

pub(super) fn heading(ui: &mut egui::Ui, icon: &str, title: &str, success: bool) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(34., 34.), egui::Sense::hover());
        ui.painter().rect_filled(
            r,
            10,
            if success {
                egui::Color32::from_rgb(233, 247, 243)
            } else {
                design::SOFT
            },
        );
        crate::icons::paint(
            ui.painter(),
            r.shrink(7.),
            icon,
            if success { design::GREEN } else { design::LINK },
        );
        ui.label(
            egui::RichText::new(title)
                .strong()
                .size(17.)
                .color(design::INK),
        );
    });
}
fn field(ui: &mut egui::Ui, label: &str, content: impl Into<String>) {
    let content = content.into();
    ui.columns(2, |cols| {
        cols[0].label(egui::RichText::new(label).size(12.).color(design::MUTED));
        cols[1].with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
            ui.label(
                egui::RichText::new(content)
                    .strong()
                    .size(13.)
                    .color(design::INK),
            );
        });
    });
}
fn details(ui: &mut egui::Ui, i: usize, p: &Plan, scene: &str, saved: bool) {
    let t = |key| text(i, key);
    egui::Frame::new()
        .fill(design::CANVAS)
        .inner_margin(13)
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 9.;
            field(ui, t("target"), scene);
            ui.separator();
            field(
                ui,
                t("asset"),
                format!("{} · {:.8}", p.name, p.asset.to_string()),
            );
            ui.separator();
            field(
                ui,
                t(if p.object.is_some() {
                    "registeredVersion"
                } else {
                    "version"
                }),
                &p.version[..8],
            );
            if let Some(object) = p.object {
                ui.separator();
                if saved {
                    field(
                        ui,
                        t("instance"),
                        format!("{} · {:.8}", p.name, object.to_string()),
                    );
                } else {
                    field(ui, t("origin"), "(0, 0, 0) m");
                }
            }
        });
}
fn notice(ui: &mut egui::Ui, label: &str, warn: bool) {
    egui::Frame::new()
        .fill(if warn {
            egui::Color32::from_rgb(255, 246, 230)
        } else {
            design::SOFT
        })
        .inner_margin(10)
        .corner_radius(9)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(17., 17.), egui::Sense::hover());
                let ink = if warn { design::WARNING } else { design::LINK };
                crate::icons::paint(
                    ui.painter(),
                    r,
                    if warn { "警告" } else { "产物状态提示" },
                    ink,
                );
                ui.label(egui::RichText::new(label).size(12.).color(ink));
            });
        });
}

fn blocked(view: &Snapshot, doc: &Value, busy: bool) -> Option<&'static str> {
    if busy {
        return Some("busy");
    }
    if view.read_only {
        return Some("readOnlyNote");
    }
    if doc["kind"] != "scene3d" || !doc["documentId"].is_string() {
        return Some("noSceneNote");
    }
    if view.range_context.is_none() || doc["revision"] != view.head {
        return Some("staleNote");
    }
    // 暂不向只接受射击规则和盒状物体的试玩档写模型，避免已有游戏失去试玩入口。
    if view
        .documents
        .iter()
        .any(|d| d["kind"] == "scene3d.fps_rules")
    {
        return Some("unsupported");
    }
    if view.scene_model_receipt.as_ref().is_some_and(|r| r.2) {
        return Some("pending");
    }
    None
}

impl Control {
    pub fn dismiss(&mut self) -> bool {
        self.review.take().is_some()
    }
    pub fn receipt(&self, ui: &mut egui::Ui, i: usize, v: &Snapshot, busy: bool) -> Option<Action> {
        let Some((plan, result, unknown)) = &v.scene_model_receipt else {
            return None;
        };
        let key = |k| text(i, k);
        let place = plan.object.is_some();
        if *unknown {
            note(
                ui,
                key(if place {
                    "place.unknown"
                } else {
                    "attach.unknown"
                }),
            );
            note(ui, key("unknownNote"));
            if ui
                .add_enabled(
                    !busy,
                    design::button(
                        key(if place { "place.check" } else { "attach.check" }),
                        None,
                        ButtonKind::Primary,
                    )
                    .min_size(egui::vec2(0., 44.)),
                )
                .clicked()
            {
                return Some(Action::SceneModel(plan.clone(), true));
            }
        } else if let Err(e) = result {
            note(
                ui,
                format!(
                    "{} · {e}",
                    key(if place {
                        "place.failed"
                    } else {
                        "attach.failed"
                    })
                ),
            );
        } else if result.as_ref().is_ok_and(|r| r == &v.head) && place {
            note(ui, key("placed"));
        }
        None
    }

    pub fn row(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        view: &Snapshot,
        row: &Value,
        in_scene: bool,
        busy: bool,
    ) {
        let Some(e) = Entry::parse(row) else { return };
        let d = view.selected.as_ref().unwrap_or(&Value::Null);
        let t = |key| text(i, key);
        let body = &d["body"];
        let state = relation(body, row);
        let mut reason = blocked(view, d, busy);
        if state == Relation::Conflict && reason.is_none() {
            reason = Some("differentNote")
        }
        if in_scene && view.scene_assets.failures.contains_key(&e.id.to_string()) {
            reason = Some("unverifiedNote");
        }
        field(
            ui,
            t(if in_scene {
                "registeredVersion"
            } else {
                "version"
            }),
            &e.version.to_string()[..8],
        );
        let count = body["objects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["kind"] == "model" && o["model"]["resourceId"] == row["assetId"])
            .count();
        if state == Relation::Registered {
            note(
                ui,
                format!(
                    "{} · {} {}",
                    t(if count == 0 { "unplaced" } else { "attached" }),
                    t("instances"),
                    count
                ),
            );
        }
        if !in_scene {
            notice(ui, t("onlyLocal"), true);
        }
        if !in_scene && state == Relation::Registered {
            if ui
                .add_enabled(
                    !busy,
                    design::button(t("viewScene"), None, ButtonKind::Default)
                        .min_size(egui::vec2(0., 44.)),
                )
                .clicked()
            {
                self.jump = true
            }
            return;
        }
        if in_scene && state == Relation::Missing {
            return;
        }
        if let Some(key) = reason {
            note(ui, t(key));
        }
        let label = t(if in_scene { "place" } else { "attach" });
        let w = ui.available_width();
        let button = ui.add_enabled(
            reason.is_none() && self.review.is_none(),
            design::button(label, None, ButtonKind::Primary).min_size(egui::vec2(w, 44.)),
        );
        let file = row["metadata"]["name"].as_str().unwrap_or("GLB");
        let scene_name = body["name"].as_str().unwrap_or("");
        let desc = t("focus")
            .replace("{0}", file)
            .replace("{1}", &e.version.to_string()[..8])
            .replace("{2}", scene_name)
            .replace("{3}", label);
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), desc.clone())
        });
        if button.clicked()
            && let Some((_, registry)) = &view.range_context
        {
            self.review = Some((
                Plan {
                    project: view.project_id.clone().unwrap_or_default(),
                    head: view.head.clone(),
                    registry: registry.clone(),
                    document: d["documentId"].as_str().unwrap_or("").into(),
                    asset: e.id,
                    version: e.version.to_string(),
                    name: file.strip_suffix(".glb").unwrap_or(file).to_owned(),
                    hash: e.hash,
                    size: e.size,
                    request: Uuid::new_v4(),
                    object: in_scene.then(Uuid::new_v4),
                },
                scene_name.into(),
                file.into(),
            ));
        }
    }

    pub fn modal(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        v: &Snapshot,
        in_scene: bool,
        busy: bool,
    ) -> Option<Action> {
        let t = |key| text(i, key);
        if let Some(id) = self.awaiting
            && let Some((plan, Ok(rev), false)) = &v.scene_model_receipt
            && plan.request == id
            && rev == &v.head
            && plan.object.is_some() == in_scene
        {
            let mut navigate = false;
            let done = egui::Modal::new(egui::Id::unique("model-scene-saved"))
                .frame(
                    egui::Frame::new()
                        .fill(design::PAPER)
                        .inner_margin(20)
                        .corner_radius(16),
                )
                .backdrop_color(egui::Color32::from_rgba_unmultiplied(23, 43, 77, 92))
                .show(ui.ctx(), |ui| {
                    ui.set_width((ui.ctx().content_rect().width() - 74.).clamp(186., 420.));
                    ui.spacing_mut().item_spacing.y = 14.;
                    heading(
                        ui,
                        "对勾",
                        t(if in_scene { "placed" } else { "unplaced" }),
                        true,
                    );
                    let scene = v
                        .selected
                        .as_ref()
                        .and_then(|d| d["body"]["name"].as_str())
                        .unwrap_or("");
                    egui::ScrollArea::vertical()
                        .max_height((ui.ctx().content_rect().height() - 196.).max(80.))
                        .show(ui, |ui| {
                            note(
                                ui,
                                t(if in_scene {
                                    "placedNote"
                                } else {
                                    "attachedNote"
                                }),
                            );
                            details(ui, i, plan, scene, true);
                            if in_scene
                                && !v.scene_assets.loaded.contains_key(&plan.asset.to_string())
                            {
                                notice(ui, t("noFrame"), true);
                            }
                        });
                    ui.horizontal_wrapped(|ui| {
                        let w = if in_scene { ui.available_width() } else { 88. };
                        if ui
                            .add(
                                design::button(
                                    super::review_copy::COPY[i].close,
                                    None,
                                    ButtonKind::Default,
                                )
                                .min_size(egui::vec2(w, 44.)),
                            )
                            .clicked()
                        {
                            ui.close()
                        }
                        if !in_scene
                            && ui
                                .add(
                                    design::button(t("viewScene"), None, ButtonKind::Primary)
                                        .min_size(egui::vec2(
                                            (ui.available_width() - 2.).max(88.),
                                            44.,
                                        )),
                                )
                                .clicked()
                        {
                            navigate = true;
                            ui.close();
                        }
                    });
                });
            if done.should_close() || navigate {
                self.awaiting = None;
                self.jump = navigate;
            }
            return None;
        }
        let (p, scene, _) = self.review.as_ref()?;
        let place = p.object.is_some();
        if in_scene != place {
            self.dismiss();
            return None;
        }
        let d = v.selected.as_ref().unwrap_or(&Value::Null);
        let stale = blocked(v, d, busy).is_some()
            || v.project_id.as_ref() != Some(&p.project)
            || p.head != v.head
            || d["documentId"] != p.document
            || !v.assets.as_ref().is_some_and(|items| {
                items.iter().any(|row| {
                    row["assetId"] == p.asset.to_string()
                        && row["versionId"] == p.version
                        && row["contentHash"] == p.hash
                        && relation(&d["body"], row)
                            == if place {
                                Relation::Registered
                            } else {
                                Relation::Missing
                            }
                })
            });
        let mut submit = false;
        let frame = egui::Frame::new()
            .fill(design::PAPER)
            .inner_margin(20)
            .corner_radius(16);
        let response = egui::Modal::new(egui::Id::unique("model-scene-review"))
            .frame(frame)
            .backdrop_color(egui::Color32::from_rgba_unmultiplied(23, 43, 77, 92))
            .show(ui.ctx(), |ui| {
                ui.set_width((ui.ctx().content_rect().width() - 74.).clamp(186., 420.));
                ui.spacing_mut().item_spacing.y = 10.;
                heading(
                    ui,
                    if place { "立方体" } else { "组件包" },
                    t(if place { "place.title" } else { "attach.title" }),
                    false,
                );
                egui::ScrollArea::vertical()
                    .max_height((ui.ctx().content_rect().height() - 204.).max(100.))
                    .show(ui, |ui| {
                        note(ui, t(if place { "place.scope" } else { "attach.scope" }));
                        details(ui, i, p, scene, false);
                        if place {
                            notice(ui, t("originHint"), false);
                            note(ui, t("onlyLocal"));
                        } else {
                            notice(ui, t("onlyLocal"), true);
                        }
                        if stale {
                            note(ui, t("staleNote"));
                        }
                    });
                ui.horizontal_wrapped(|ui| {
                    let cancel = [
                        "Cancel",
                        "取消",
                        "取消",
                        "キャンセル",
                        "취소",
                        "Cancelar",
                        "Annuler",
                    ][i];
                    if ui
                        .add(
                            design::button(cancel, None, ButtonKind::Default)
                                .min_size(egui::vec2(86., 44.)),
                        )
                        .clicked()
                    {
                        ui.close()
                    }
                    let confirm = t(if place {
                        "place.confirm"
                    } else {
                        "attach.confirm"
                    });
                    if ui
                        .add_enabled(
                            !stale,
                            design::button(confirm, None, ButtonKind::Primary)
                                .min_size(egui::vec2((ui.available_width() - 2.).max(88.), 44.)),
                        )
                        .clicked()
                    {
                        submit = true;
                        ui.close()
                    }
                });
            });
        if submit {
            self.awaiting = Some(p.request);
            return self
                .review
                .take()
                .map(|(p, _, _)| Action::SceneModel(p, false));
        }
        if response.should_close() {
            self.dismiss();
        }
        None
    }
}
