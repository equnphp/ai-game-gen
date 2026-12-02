//! Graph2 原生作者界面使用 Core 返回的目录；草稿操作与最终持久化分开。
use crate::{
    map_copy::Copy,
    project::{Action, Snapshot},
};
use eframe::egui::{self, Color32, RichText, vec2};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

pub enum Intent {
    Stay,
    Back,
    Run(Action),
}
pub struct GraphPanel {
    project: String,
    head: String,
    target: String,
    scene: String,
    entity: String,
    new: bool,
    clean: Value,
    body: Value,
    selected: String,
    params: String,
    params_saved: String,
    from: Option<(String, String, String)>,
    pan: egui::Vec2,
    sent: Option<Uuid>,
    sent_ops: Vec<Value>,
    component_id: String,
    reloading: bool,
    message: String,
    revision: String,
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}
impl GraphPanel {
    pub fn open(v: &Snapshot, workflow: bool) -> Self {
        let doc = &v.selected.as_ref().unwrap_or(&Value::Null);
        let creating = !(doc["kind"] == "graph" && doc["schemaVersion"] == 2);
        let event = id();
        let body = if !creating {
            doc["body"].clone()
        } else if workflow {
            json!({"name":"Workflow","graphType":"workflow","executionDomain":"editor_local","signature":{"interfaceVersion":1,"inputs":{},"outputs":{}},"variables":{},"nodes":{},"edges":{},"entries":{},"extensions":{}})
        } else {
            json!({"name":"Behavior","graphType":"behavior","executionDomain":"game_client","signature":{"interfaceVersion":1,"inputs":{},"outputs":{}},"variables":{},"nodes":{(&event):{"type":"event.start","typeVersion":1,"parameters":{},"position":{"x":24,"y":24}}},"edges":{},"entries":{"start":event},"extensions":{}})
        };
        Self {
            project: v.project_id.clone().unwrap_or_default(),
            head: v.head.clone(),
            target: if creating { id() } else { s(doc, "documentId") },
            scene: if doc["kind"] == "scene" && doc["schemaVersion"] == 2 {
                s(doc, "documentId")
            } else {
                String::new()
            },
            entity: String::new(),
            new: creating,
            clean: body.clone(),
            body,
            selected: String::new(),
            params: String::new(),
            params_saved: String::new(),
            from: None,
            pan: vec2(10., 10.),
            sent: None,
            sent_ops: Vec::new(),
            component_id: id(),
            reloading: false,
            message: String::new(),
            revision: String::new(),
        }
    }
    pub fn dirty(&self) -> bool {
        self.body != self.clean
            || self.params != self.params_saved
            || self.new && !self.entity.is_empty()
    }
    pub fn receive(&mut self, v: &Snapshot, result: &Result<String, String>) {
        let reloading = std::mem::take(&mut self.reloading);
        if let Err(e) = result {
            self.message = e.clone();
            return;
        }
        if reloading {
            if self.new {
                self.head = v.head.clone();
            } else if let Some(doc) = v.selected.as_ref().filter(|d| {
                d["documentId"] == self.target && d["kind"] == "graph" && d["schemaVersion"] == 2
            }) {
                self.clean = doc["body"].clone();
                self.body = self.clean.clone();
                self.head = v.head.clone();
                self.selected.clear();
                self.params.clear();
                self.params_saved.clear();
                self.from = None;
            } else {
                self.message = "GRAPH_NO_LONGER_AVAILABLE".into();
                return;
            }
            self.message.clear();
        }
        if let Some((id, rev)) = &v.document_receipt
            && self.sent == Some(*id)
        {
            self.new = false;
            self.clean = self.body.clone();
            self.sent = None;
            self.head = rev.clone();
            self.revision = rev.clone();
            self.message.clear();
        }
    }
    fn select(&mut self, key: String) {
        self.params = serde_json::to_string_pretty(&self.body["nodes"][&key]["parameters"])
            .unwrap_or_default();
        self.params_saved = self.params.clone();
        self.selected = key;
    }
    fn write(&mut self) -> Result<Action, String> {
        if self.params != self.params_saved {
            return Err("APPLY_NODE_PARAMETERS_FIRST".into());
        }
        let mut ops = vec![];
        if self.new {
            ops.push(json!({"kind":"create_document","documentId":self.target,"documentKind":"graph","schemaVersion":2,"body":self.body}));
            if !self.entity.is_empty()
                && !self.scene.is_empty()
                && self.body["graphType"] == "behavior"
            {
                let key = &self.component_id;
                let component = json!({"id":key,"type":"graph.behavior","schemaVersion":2,"enabled":true,"data":{"graph":{"kind":"document","id":self.target,"type":"graph","scopeDocumentId":null},"defaultEntryId":null,"initialVariables":{}}});
                ops.push(json!({"kind":"set_field","documentId":self.scene,"path":format!("/entities/{}/components/{key}",self.entity),"value":component}));
            }
        } else {
            if self.body["name"] != self.clean["name"] {
                ops.push(json!({"kind":"set_field","documentId":self.target,"path":"/name","value":self.body["name"]}));
            }
            // 一次保存只修改实际变化的节点、边和入口，让原 UUID 与外部引用保持有效。
            for group in ["nodes", "edges", "entries"] {
                let old = self.clean[group].as_object().ok_or("INVALID_GRAPH")?;
                let next = self.body[group].as_object().ok_or("INVALID_GRAPH")?;
                for key in old.keys().chain(next.keys()).collect::<BTreeSet<_>>() {
                    if old.get(key) == next.get(key) {
                        continue;
                    }
                    let path = format!("/{group}/{}", key.replace('~', "~0").replace('/', "~1"));
                    ops.push(match next.get(key){Some(value)=>json!({"kind":"set_field","documentId":self.target,"path":path,"value":value}),
                        None=>json!({"kind":"remove_field","documentId":self.target,"path":path})});
                }
            }
        }
        if ops.is_empty() || ops.len() > 64 {
            return Err("OPERATION_LIMIT".into());
        }
        // 修改后的草稿必须用新请求；重试完全相同的操作才能复用原持久回执。
        if self.sent_ops != ops {
            self.sent = None;
            self.sent_ops = ops.clone();
        }
        Ok(Action::WriteDocument {
            project: self.project.clone(),
            revision: self.head.clone(),
            target: self.target.clone(),
            operations: ops,
            request_id: *self.sent.get_or_insert_with(Uuid::new_v4),
        })
    }
    fn canvas(&mut self, ui: &mut egui::Ui, writable: bool, allow_select: bool) {
        let (response, p) = ui.allocate_painter(
            vec2(ui.available_width().max(1.), 320.),
            egui::Sense::drag(),
        );
        if response.dragged() {
            self.pan += response.drag_delta();
        }
        let rect = response.rect;
        let origin = rect.min + self.pan;
        p.rect_filled(rect, 8, Color32::from_rgb(245, 247, 251));
        let mut nodes = vec![];
        if let Some(items) = self.body["nodes"].as_object() {
            for (key, n) in items {
                let pos = &n["position"];
                let pt = origin
                    + vec2(
                        pos["x"].as_f64().unwrap_or(0.) as f32,
                        pos["y"].as_f64().unwrap_or(0.) as f32,
                    );
                nodes.push((
                    key.clone(),
                    s(n, "type"),
                    egui::Rect::from_min_size(pt, vec2(158., 46.)),
                ));
            }
        }
        let positions: std::collections::HashMap<_, _> =
            nodes.iter().map(|(id, _, r)| (id.as_str(), *r)).collect();
        if let Some(edges) = self.body["edges"].as_object() {
            for e in edges.values() {
                let a = e["from"]["node"].as_str().and_then(|n| positions.get(n));
                let b = e["to"]["node"].as_str().and_then(|n| positions.get(n));
                if let (Some(a), Some(b)) = (a, b) {
                    p.line_segment(
                        [a.right_center(), b.left_center()],
                        egui::Stroke::new(
                            2.,
                            if e["kind"] == "exec" {
                                Color32::from_rgb(36, 107, 238)
                            } else {
                                Color32::from_rgb(22, 129, 107)
                            },
                        ),
                    );
                }
            }
        }
        for (key, name, r) in nodes {
            if !r.intersects(rect) {
                continue;
            }
            let button = ui.interact(
                r.intersect(rect),
                ui.scope_id().with(&key),
                egui::Sense::click_and_drag(),
            );
            if button.clicked() && allow_select {
                self.select(key.clone());
            }
            if button.dragged() && writable {
                let delta = button.drag_delta();
                let pos = &mut self.body["nodes"][&key]["position"];
                let x = pos["x"].as_f64().unwrap_or(0.) + delta.x as f64;
                let y = pos["y"].as_f64().unwrap_or(0.) + delta.y as f64;
                *pos = json!({"x":x,"y":y});
            }
            p.rect_filled(r, 8, Color32::WHITE);
            p.rect_stroke(
                r,
                8,
                egui::Stroke::new(
                    if self.selected == key { 2. } else { 1. },
                    Color32::from_rgb(36, 107, 238),
                ),
                egui::StrokeKind::Inside,
            );
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                name,
                egui::FontId::proportional(13.),
                Color32::from_rgb(23, 43, 77),
            );
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, c: Copy, v: &Snapshot, busy: bool) -> Intent {
        let mut intent = Intent::Stay;
        let descriptors: Vec<_> = v
            .graph_nodes
            .iter()
            .filter(|n| {
                n["graphSchemaVersion"] == 2 && n["executionDomain"] == self.body["executionDomain"]
            })
            .collect();
        let writable = !v.read_only && !busy && !descriptors.is_empty();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.dirty() && !busy, egui::Button::new(c.t("aBack")))
                .clicked()
            {
                intent = Intent::Back;
            }
            ui.strong(c.t("gTitle"));
            ui.weak(format!("{} · r{}", v.name, self.head));
            if ui
                .add_enabled(!busy && !self.dirty(), egui::Button::new(c.t("aReload")))
                .clicked()
            {
                self.reloading = true;
                intent = Intent::Run(Action::GraphCatalog)
            }
            if ui
                .add_enabled(
                    writable && (self.new || self.dirty()),
                    egui::Button::new(c.t("aSave")),
                )
                .clicked()
            {
                match self.write() {
                    Ok(a) => intent = Intent::Run(a),
                    Err(e) => self.message = e,
                }
            }
            if ui
                .add_enabled(!busy && self.dirty(), egui::Button::new(c.t("aDiscard")))
                .clicked()
            {
                self.body = self.clean.clone();
                self.entity.clear();
                self.selected.clear();
                self.params.clear();
                self.params_saved.clear();
                self.sent = None;
                self.from = None;
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.message);
        }
        if !self.revision.is_empty() {
            ui.label(format!("{} {}", c.t("aSaved"), self.revision));
        }
        ui.separator();
        egui::ScrollArea::vertical().id_salt("graph_workspace").show(ui,|ui|{
            let mut name=s(&self.body,"name");
            ui.horizontal_wrapped(|ui|{ui.label(c.t("aName"));if ui.add_enabled(writable,crate::editor_text::field(egui::TextEdit::singleline(&mut name), false)).changed(){self.body["name"]=json!(name);}
                ui.weak(s(&self.body,"executionDomain"));
                if self.new&&!self.scene.is_empty()&&self.body["graphType"]=="behavior"{
                    let doc=&v.selected.as_ref().unwrap_or(&Value::Null);
                    ui.label(c.t("gAttach"));
                    egui::ComboBox::from_id_salt("graph_entity").selected_text(if self.entity.is_empty(){c.t("gStandalone")}else{&self.entity}).show_ui(ui,|ui|{
                        ui.selectable_value(&mut self.entity,String::new(),c.t("gStandalone"));
                        if let Some(es)=doc["body"]["entities"].as_object(){for(k,e)in es{ui.selectable_value(&mut self.entity,k.clone(),e["name"].as_str().unwrap_or(k));}}
                    });
                }
            });
            self.canvas(ui,writable,self.params==self.params_saved);
            ui.horizontal_wrapped(|ui|{
                ui.add_enabled_ui(writable && self.params==self.params_saved,|ui|{
                    ui.menu_button(c.t("gAdd"),|ui|{for row in &descriptors{
                        let kind=s(row,"id");if ui.button(&kind).clicked(){let key=id();let slot=self.body["nodes"].as_object().map_or(0,|n|n.len());
                            self.body["nodes"][&key]=json!({"type":kind,"typeVersion":row["version"],"parameters":if kind=="value.constant"{json!({"value":{"type":"i32","value":0}})}else{json!({})},"position":{"x":24+180*(slot%3),"y":24+62*(slot/3)}});
                            if row["effect"]=="event"{self.body["entries"][&key]=json!(key);}
                            self.select(key);ui.close();
                        }
                    }});
                });
                // 键盘也可以选择不在当前画布视域中的节点。
                egui::ComboBox::from_id_salt("graph_node").selected_text(self.body["nodes"][&self.selected]["type"].as_str().unwrap_or(c.t("gNode"))).show_ui(ui,|ui|{
                    let rows=self.body["nodes"].as_object().into_iter().flatten().map(|(k,v)|(k.clone(),s(v,"type"))).collect::<Vec<_>>();
                    for (k,n) in rows{if ui.add_enabled(self.params==self.params_saved,egui::Button::selectable(self.selected==k,format!("{n} · {}",&k[..8]))).clicked(){self.select(k);}}
                });
            });
            if let Some(row)=descriptors.iter().find(|n|n["id"]==self.body["nodes"][&self.selected]["type"]){
                ui.label(RichText::new(c.t("gParams")).strong());
                ui.add_enabled(writable,crate::editor_text::field(egui::TextEdit::multiline(&mut self.params).code_editor().desired_rows(3).desired_width(f32::INFINITY), true));
                if ui.add_enabled(writable&&self.params!=self.params_saved,egui::Button::new(c.t("gApply"))).clicked(){match serde_json::from_str::<Value>(&self.params){
                    Ok(v) if v.is_object()=>{self.body["nodes"][&self.selected]["parameters"]=v;self.params_saved=self.params.clone();self.message.clear();}
                    _=>self.message="INVALID_PARAMETER_OBJECT".into()
                }}
                ui.horizontal_wrapped(|ui|{
                    ui.label(c.t("gOutputs"));if let Some(ports)=row["outputs"].as_object(){for (k,port) in ports{
                        if ui.add_enabled(writable,egui::Button::selectable(self.from.as_ref().is_some_and(|f|f.0==self.selected&&f.1==*k),k)).clicked(){self.from=Some((self.selected.clone(),k.clone(),s(port,"type")))}
                    }}
                    ui.label(c.t("gInputs"));if let Some(ports)=row["inputs"].as_object(){for (k,port) in ports{
                        let compatible=self.from.as_ref().is_some_and(|f|f.0!=self.selected && (f.2=="exec")==(port["type"]=="exec"));
                        if ui.add_enabled(writable&&compatible,egui::Button::new(k)).clicked(){if let Some((node,output,kind))=self.from.take(){
                            self.body["edges"][id()]=json!({"kind":if kind=="exec"{"exec"}else{"data"},"from":{"node":node,"port":output},"to":{"node":self.selected,"port":k}});
                        }}
                    }}
                });
                if ui.add_enabled(writable,egui::Button::new(c.t("gRemove"))).clicked(){
                    self.body["nodes"].as_object_mut().unwrap().remove(&self.selected);
                    self.body["edges"].as_object_mut().unwrap().retain(|_,e|e["from"]["node"]!=self.selected&&e["to"]["node"]!=self.selected);
                    self.body["entries"].as_object_mut().unwrap().retain(|_,value|*value!=self.selected);self.selected.clear();self.params.clear();self.params_saved.clear();self.from=None;
                }
            }
            let mut remove=None;
            if let Some(edges)=self.body["edges"].as_object(){for (k,e) in edges{ui.horizontal(|ui|{
                let port=|side:&str|format!("{}.{}",self.body["nodes"][e[side]["node"].as_str().unwrap_or("")]["type"].as_str().unwrap_or("?"),e[side]["port"].as_str().unwrap_or("?"));
                ui.label(format!("{} → {}",port("from"),port("to")));if ui.add_enabled(writable,egui::Button::new(c.t("gDisconnect"))).clicked(){remove=Some(k.clone());}
            });}}
            if let Some(k)=remove{self.body["edges"].as_object_mut().unwrap().remove(&k);}
        });
        intent
    }
}
