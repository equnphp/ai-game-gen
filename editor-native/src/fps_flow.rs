//! 现有射击工程按节点投影，不替换场景对象或导入资源。每次试跑重新走同一份校验与转换。
use super::*;
#[path = "fps_flow_copy.rs"]
mod copy;
#[path = "fps_layout.rs"]
mod layout;
use crate::{opencode_session::android_fps, range_adoption::Candidate as Shot};
use copy::word;
use gameplay::flow_copy::tr;
use serde_json::{Value, json};
use std::sync::mpsc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Node {
    Start,
    Weapons,
    Opposition,
    Objective,
}
impl Node {
    fn title(self, i: usize) -> &'static str {
        (match self {
            Self::Start => [
                "Spawn",
                "场景与出生",
                "場景與出生",
                "出現位置",
                "시작 위치",
                "Inicio",
                "Départ",
            ],
            Self::Weapons => [
                "Loadout",
                "武器与反馈",
                "武器與回饋",
                "装備",
                "무장",
                "Armas",
                "Armes",
            ],
            Self::Opposition => [
                "Opponents",
                "目标与敌人",
                "目標與敵人",
                "敵と標的",
                "적과 표적",
                "Enemigos",
                "Ennemis",
            ],
            Self::Objective => [
                "Win rules",
                "模式与胜负",
                "模式與勝負",
                "勝利条件",
                "승리 조건",
                "Victoria",
                "Victoire",
            ],
        })[i]
    }
}
const NODES: [Node; 4] = [
    Node::Start,
    Node::Weapons,
    Node::Opposition,
    Node::Objective,
];
pub(super) struct Graph {
    base: Shot,
    draft: Shot,
    tool: layout::Tool,
    undo: Vec<Value>,
    version: u64,
    node: Node,
    confirming: bool,
    error: Option<String>,
    waiting: bool,
    adopting: bool,
}
impl Graph {
    fn new(base: Shot, version: u64) -> Self {
        Self {
            tool: layout::Tool::default(),
            draft: base.clone(),
            base,
            version,
            node: Node::Start,
            undo: Vec::new(),
            confirming: false,
            error: None,
            waiting: false,
            adopting: false,
        }
    }
    fn saved(&self) -> bool {
        self.base.data["format"] == "local-fps-flow/1"
    }
    fn clean(&self) -> bool {
        self.base.data == self.draft.data
    }
    fn replay(&self) -> bool {
        self.saved() && self.clean()
    }
    fn replace(&mut self, data: Value) {
        self.draft.data = data;
        // 撤销和还原同样使上轮的提案与试玩凭据失效，不能与模型原提交共用请求号。
        self.draft.start = Uuid::new_v4();
        self.confirming = false;
        self.error = None;
    }
    fn edit(&mut self, path: &str, value: Value) {
        let mut data = self.draft.data.clone();
        let Some(at) = data.pointer_mut(path) else {
            return;
        };
        if *at == value {
            return;
        }
        *at = value;
        // 关闭可用武器时一并修正当前选择，禁止留下非法组合。
        if path == "/rules/combat/ak47"
            && data["rules"]["combat"]["ak47"] == false
            && data["rules"]["combat"]["weapon"] == "ak47"
        {
            data["rules"]["combat"]["weapon"] = json!("mp5");
        }
        let check = match data["format"].as_str() {
            Some("local-fps-flow/1") => {
                crate::range_adoption::flow_patch(&self.base.data["rules"], &data, self.version)
                    .map(|_| ())
            }
            Some("fps-tune/1") => android_fps::tune(&data.to_string()).map(|_| ()),
            Some("fps-actor/1") => return,
            _ => android_fps::validate_layout(&data.to_string(), true).map(|_| ()),
        };
        if let Err(e) = check
            && self.version != 0
            && data != self.base.data
        {
            self.error = Some(e);
            self.confirming = false;
            return;
        }
        if self.undo.len() == 32 {
            self.undo.remove(0);
        }
        self.undo.push(self.draft.data.clone());
        self.replace(data);
    }
    fn fields(&self, ui: &mut Ui, i: usize, enabled: bool) -> Option<(String, Value)> {
        let raw = &self.draft.data;
        let (scene, prefix) = if self.saved() {
            (&raw["rules"], "/rules")
        } else {
            (raw, "")
        };
        let tuning = raw["format"] == "fps-tune/1";
        let cn = i == 1 || i == 2;
        let mut edit = None;
        let mut param = |u: &mut Ui, key: String, title: &str, kind: Step| {
            let full = format!("{prefix}{key}");
            let Some(v) = raw.pointer(&full) else { return };
            let disp = match v {
                Value::String(s) => match s.as_str() {
                    "mp5" | "rail" | "pulse" | "ak47" => s.to_uppercase(),
                    v => word(i, v).to_owned(),
                },
                Value::Bool(on) => {
                    if *on {
                        "✓".into()
                    } else {
                        "—".into()
                    }
                }
                _ if key.ends_with("yawCdeg") => {
                    format!("{}°", v.as_f64().unwrap_or_default() / 100.)
                }
                _ => v.to_string(),
            };
            let w = u.available_width();
            let a = u.allocate_space(vec2(w, 50.)).1;
            center(
                u,
                rect(a.left() + 45., a.top(), w - 90., 44.),
                &format!("{title}  {disp}"),
                13.,
                true,
                INK,
            );
            for (d, x, t) in [(-1, a.left(), "−"), (1, a.right() - 44., "+")] {
                if button(
                    u,
                    rect(x, a.top(), 44., 44.),
                    &format!("fps-{key}-{d}"),
                    t,
                    false,
                    enabled,
                ) && let Some(next) = kind.shift(v, d)
                {
                    edit = Some((full.clone(), next))
                }
            }
        };
        let combat = if tuning { "" } else { "/combat" };
        let guns = ["mp5", "rail", "pulse", "ak47"];
        match self.node {
            Node::Start => {
                if scene["arena"].is_object() {
                    timeline::paragraph(
                        ui,
                        &format!(
                            "{} × {} m  ·  {} {}",
                            scene["arena"]["widthM"],
                            scene["arena"]["depthM"],
                            word(i, "Cover"),
                            scene["arena"]["cover"].as_array().map_or(0, Vec::len)
                        ),
                        14.,
                        INK,
                    );
                    param(
                        ui,
                        "/arena/widthM".into(),
                        word(i, "Width"),
                        Step::Bound(8, 48),
                    );
                    param(
                        ui,
                        "/arena/depthM".into(),
                        word(i, "Depth"),
                        Step::Bound(8, 48),
                    );
                    for k in ["xM", "zM"] {
                        param(ui, format!("/spawn/{k}"), k, Step::Meters)
                    }
                }
                param(
                    ui,
                    if self.saved() {
                        "/yawCdeg"
                    } else {
                        "/spawn/yawCdeg"
                    }
                    .into(),
                    word(i, "Yaw"),
                    Step::Angle,
                );
                if self.draft.tuning() && !self.saved() {
                    timeline::paragraph(ui, word(i, "Current scene and spawn"), 14., MUTED)
                }
            }
            Node::Weapons => {
                let n = if self.saved() && scene["combat"]["ak47"] == true {
                    4
                } else {
                    3
                };
                param(
                    ui,
                    "/combat/weapon".into(),
                    word(i, "Weapon"),
                    Step::Pick(&guns[..n]),
                );
                param(
                    ui,
                    "/combat/recoil".into(),
                    word(i, "Recoil"),
                    Step::Pick(&["light", "standard", "strong"]),
                );
                for (k, t) in [
                    ("shotAudio", "枪声"),
                    ("ak47", "AK47"),
                    ("playerGrenades", "手榴弹"),
                ] {
                    param(
                        ui,
                        format!("{combat}/{k}"),
                        if cn { t } else { word(i, k) },
                        Step::Toggle,
                    )
                }
                if !tuning && scene["combat"].is_null() {
                    timeline::paragraph(ui, word(i, "Keep loadout"), 14., MUTED)
                }
            }
            Node::Opposition => {
                let c = if tuning { scene } else { &scene["combat"] };
                if raw["format"] == "fps-actor/1" {
                    timeline::paragraph(ui, word(i, "Verified actor and motion"), 14., INK)
                }
                for (k, t) in [("squad", "小队配合"), ("enemyGrenades", "敌方投掷")] {
                    param(
                        ui,
                        format!("{combat}/{k}"),
                        if cn { t } else { word(i, k) },
                        Step::Toggle,
                    )
                }
                if !self.draft.tuning() {
                    param(
                        ui,
                        "/combat/enemy/outfit".into(),
                        word(i, "Outfit"),
                        Step::Pick(&["urban", "desert", "woodland"]),
                    );
                }
                if tuning {
                    param(
                        ui,
                        "/outfit".into(),
                        word(i, "Outfit"),
                        Step::Pick(&["keep", "human_urban", "human_desert", "human_woodland"]),
                    )
                }
                if let Some(weapons) = c["enemyWeapons"].as_array() {
                    for j in 0..weapons.len() {
                        param(
                            ui,
                            format!("{combat}/enemyWeapons/{j}"),
                            &format!("#{}", j + 1),
                            Step::Pick(&guns),
                        )
                    }
                } else if let Some(targets) = scene["targets"].as_array() {
                    for j in 0..targets.len() {
                        for key in ["xM", "zM"] {
                            param(
                                ui,
                                format!("/targets/{j}/{key}"),
                                &format!("#{}  {key}", j + 1),
                                Step::Meters,
                            )
                        }
                    }
                } else if let Some(targets) = scene["targetObjectIds"].as_array() {
                    timeline::paragraph(
                        ui,
                        &format!("{} · {}", self.node.title(i), targets.len()),
                        14.,
                        INK,
                    );
                }
            }
            Node::Objective => {
                if scene["objective"].is_object() {
                    param(
                        ui,
                        "/objective/plan".into(),
                        word(i, "Plan"),
                        Step::Pick(&["rush", "split", "flank"]),
                    );
                    param(
                        ui,
                        "/objective/roundsToWin".into(),
                        word(i, "Rounds"),
                        Step::Bound(1, 5),
                    );
                    param(
                        ui,
                        "/objective/fuseSeconds".into(),
                        word(i, "Time (s)"),
                        Step::Bound(20, 60),
                    );
                } else {
                    timeline::paragraph(
                        ui,
                        match (scene["goal"].as_str(), cn) {
                            (Some("hit_all_targets"), true) => "命中全部目标后获胜",
                            (Some("hit_all_targets"), false) => word(i, "Hit all targets"),
                            (_, true) => "沿用当前胜负条件",
                            _ => word(i, "Keep win rules"),
                        },
                        14.,
                        INK,
                    )
                }
            }
        }
        edit
    }
}
enum Step<'a> {
    Toggle,
    Angle,
    Pick(&'a [&'a str]),
    Bound(i64, i64),
    Meters,
}
impl Step<'_> {
    fn shift(&self, v: &Value, d: i64) -> Option<Value> {
        Some(match self {
            Self::Toggle => json!(!v.as_bool()?),
            Self::Angle => json!((v.as_i64()? + 18000 + d * 1500).rem_euclid(36000) - 18000),
            Self::Bound(min, max) => json!((v.as_i64()? + d).clamp(*min, *max)),
            Self::Pick(items) => {
                let at = items.iter().position(|x| *x == v.as_str().unwrap_or(""))? as i64;
                json!(items[(at + d).rem_euclid(items.len() as i64) as usize])
            }
            Self::Meters => json!(v.as_f64()? + d as f64 * 0.5),
        })
    }
}
impl Editor {
    fn shot_source(&self) -> Option<(Shot, u64)> {
        let version = self
            .view
            .documents
            .iter()
            .find(|d| d["kind"] == "scene3d.fps_rules")
            .and_then(|d| d["schemaVersion"].as_u64())
            .unwrap_or_default();
        if let Some(c) = self
            .range_candidate
            .as_ref()
            .filter(|c| c.current(&self.view))
        {
            return Some((c.clone(), version));
        }
        if version == 0 && self.view.fps_blank {
            return Some((
                Shot {
                    start: Uuid::new_v4(),
                    base: self.view.head.clone(),
                    branch: self.view.branch_id.clone()?,
                    snapshot: self.view.range_context.as_ref()?.0.clone(),
                    data: layout::blank(&self.view.name),
                },
                0,
            ));
        }
        if !(1..=5).contains(&version) {
            return None;
        }
        let rules = self.view.fps_flow_rules.as_ref()?;
        Some((
            Shot {
                start: Uuid::new_v4(),
                base: self.view.head.clone(),
                branch: self.view.branch_id.clone()?,
                snapshot: self.view.range_context.as_ref()?.0.clone(),
                data: json!({"format":"local-fps-flow/1","rules":rules}),
            },
            version,
        ))
    }
    pub(super) fn fps_flow_card(&mut self, ui: &mut Ui) {
        if !self.view.fps_blank
            && self.view.fps_flow_rules.is_none()
            && self
                .range_candidate
                .as_ref()
                .is_none_or(|c| !c.current(&self.view))
        {
            return;
        }
        let i = self.map_copy.locale();
        let status = if self
            .range_candidate
            .as_ref()
            .is_some_and(|c| c.current(&self.view))
        {
            "试玩候选"
        } else {
            "已采用"
        };
        let subtitle = if self.view.fps_blank && status == "已采用" {
            word(i, "Create")
        } else {
            label(status, i)
        };
        let caption = format!("{} · 3D FPS · {}", tr(i, "flow"), subtitle);
        if timeline::button_row(
            ui,
            "open-fps-flow",
            &caption,
            false,
            !self.busy && self.opencode_pending.is_none() && self.opencode_unconfirmed.is_none(),
        ) {
            self.open_shot_flow(ui)
        }
    }
    // 主对话的“核对”与工作流卡片共用入口，不能从旧的确认框绕过重新试玩。
    pub(in crate::window) fn open_shot_flow(&mut self, ui: &Ui) {
        self.reviewing_range = false;
        if let Some((source, v)) = self.shot_source() {
            self.phone.playroom.fps_flow = Some(Graph::new(source, v));
            ui.ctx().request_repaint();
        }
    }
    pub(super) fn show_fps_flow(&mut self, ui: &mut Ui) -> bool {
        let Some(mut graph) = self.phone.playroom.fps_flow.take() else {
            return false;
        };
        let i = self.map_copy.locale();
        let nav = crate::android_entry::take_back();
        let key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack));
        let a = ui.max_rect();
        fill(ui, a, 0, BG);
        let a = a.shrink(12.);
        let (x, y, w) = (a.left(), a.top(), a.width());
        let idle =
            !self.busy && self.opencode_pending.is_none() && self.opencode_unconfirmed.is_none();
        let submitted = graph.adopting && graph.draft.present(&self.view);
        let fresh = graph.draft.current(&self.view);
        let mut checked = self.fps.played == Some(graph.draft.start)
            && fresh
            && self.view.range_review.as_ref().is_some_and(|r| {
                r.candidate.start == graph.draft.start && r.candidate.data == graph.draft.data
            });
        if idle && graph.waiting {
            graph.waiting = false;
            if !graph.replay() && !checked {
                graph.error = Some(tr(i, "blocked").to_string())
            }
        }
        if idle && graph.adopting && !submitted {
            graph.adopting = false;
            graph.error = Some(tr(i, "blocked").to_string())
        }
        let editable = fresh && idle && !submitted;
        text(
            ui,
            rect(x, y, w - 86., 44.),
            &format!("{} · 3D FPS", tr(i, "flow")),
            17.,
            true,
            INK,
        );
        if nav
            || key
            || button(
                ui,
                rect(a.right() - 80., y, 80., 44.),
                "fps-back",
                tr(i, "back"),
                false,
                idle,
            )
        {
            if idle {
                ui.ctx().request_repaint();
                return true;
            }
        }
        let map = rect(x, y + 50., w, (a.height() - 175.).clamp(52., 190.));
        flow_panel::scroll(ui, map, "shot-nodes", |u| {
            let n = u.available_width();
            let all = u.allocate_space(vec2(n, 186.)).1;
            let p = all.left_top();
            for (idx, node) in NODES.into_iter().enumerate() {
                let top = p.y + idx as f32 * 47.;
                if idx > 0 {
                    u.painter().line_segment(
                        [pos2(p.x + 14., top - 5.), pos2(p.x + 14., top + 2.)],
                        Stroke::new(2., LINK),
                    );
                }
                let r = rect(p.x, top, n, 44.);
                let sel = graph.node == node;
                if sel {
                    fill(u, r, 10, BLUE)
                } else {
                    card(u, r, 10, BORDER)
                }
                let title = format!("{:02}   {}", idx + 1, node.title(i));
                text(
                    u,
                    rect(r.left() + 12., top, n - 22., 44.),
                    &title,
                    14.,
                    true,
                    if sel { WHITE } else { INK },
                );
                if hit(u, r, ("shot-node", idx), &title, idle) {
                    graph.node = node;
                    graph.confirming = false
                }
            }
        });
        let bottom = a.bottom() - 46.;
        let body = rect(
            x,
            map.bottom() + 6.,
            w,
            (bottom - map.bottom() - 48.).max(1.),
        );
        let old_id = graph.draft.start;
        flow_panel::scroll(ui, body, ("shot-props", graph.node as u8), |u| {
            if graph.node == Node::Start && !graph.draft.tuning() {
                layout::render(&mut graph, u, i, editable)
            }
            if let Some((path, value)) = graph.fields(u, i, editable) {
                graph.edit(&path, value)
            }
            if graph.saved() {
                timeline::paragraph(
                    u,
                    [
                        "Scene and assets stay unchanged",
                        "保留原场景和资产，仅调整规则",
                        "保留原場景與資產，僅調整規則",
                        "シーンと素材は維持",
                        "장면과 에셋 유지",
                        "Se conservan escena y recursos",
                        "Scène et ressources conservées",
                    ][i],
                    13.,
                    MUTED,
                )
            }
        });
        checked &= old_id == graph.draft.start;
        let msg = if submitted {
            label("已采用", i)
        } else if !fresh && !self.view.read_only {
            tr(i, "blocked")
        } else if let Some(e) = graph.error.as_deref() {
            e
        } else if graph.replay() {
            label("已采用", i)
        } else if checked {
            label("采用玩法", i)
        } else {
            tr(i, "preview")
        };
        text(ui, rect(x, bottom - 38., w, 32.), msg, 13., false, MUTED);
        let cell = (w - 12.) / 4.;
        let slot = |j: f32| rect(x + j * (cell + 4.), bottom, cell, 44.);
        if button(
            ui,
            slot(0.),
            "shot-undo",
            [
                "Undo",
                "撤销",
                "撤銷",
                "戻す",
                "실행 취소",
                "Deshacer",
                "Annuler",
            ][i],
            false,
            editable && !graph.undo.is_empty(),
        ) && let Some(v) = graph.undo.pop()
        {
            graph.replace(v);
            checked = false;
        }
        if button(
            ui,
            slot(1.),
            "shot-reset",
            tr(i, "reset"),
            false,
            editable && !graph.clean(),
        ) {
            graph.replace(graph.base.data.clone());
            graph.undo.clear();
            checked = false;
        }
        let preview = graph.replay() || submitted;
        let replay_ok = preview
            && (submitted
                || self.view.head == graph.base.base
                    && self.view.branch_id.as_ref() == Some(&graph.base.branch));
        if button(
            ui,
            slot(2.),
            "shot-trial",
            label(
                if preview {
                    "打开试玩"
                } else {
                    "试玩候选"
                },
                i,
            ),
            true,
            idle && (replay_ok || fresh),
        ) {
            if graph.version == 0
                && let Err(e) = android_fps::validate_layout(&graph.draft.data.to_string(), true)
            {
                graph.error = Some(e);
                graph.confirming = false;
                self.phone.playroom.fps_flow = Some(graph);
                ui.ctx().request_repaint();
                return true;
            }
            let (tx, rx) = mpsc::channel();
            self.send(if preview {
                Action::RangePreview(tx)
            } else {
                Action::RangeTrial(graph.draft.clone(), tx)
            });
            if self.busy {
                self.fps.wait(rx);
                self.fps.trial_id = (!preview).then_some(graph.draft.start);
                graph.waiting = !preview;
                graph.confirming = false;
                graph.error = None;
                checked = false;
            }
        }
        let caption = if graph.confirming {
            [
                "Confirm",
                "确认采用",
                "確認採用",
                "確定",
                "확인",
                "Confirmar",
                "Confirmer",
            ][i]
        } else {
            label("采用玩法", i)
        };
        if button(
            ui,
            slot(3.),
            "shot-adopt",
            caption,
            checked,
            checked && editable && !preview,
        ) {
            if graph.confirming {
                self.send(Action::AdoptRange(graph.draft.start));
                graph.adopting = self.busy;
                graph.confirming = false
            } else {
                graph.confirming = true;
            }
        }
        self.phone.playroom.fps_flow = Some(graph);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Graph {
        Graph::new(
            Shot {
                start: Uuid::new_v4(),
                base: "2".into(),
                branch: "main".into(),
                snapshot: "snap".into(),
                data: json!({"format":"local-fps-flow/1","rules":{"yawCdeg":0,"sceneDocumentId":"abc","targetObjectIds":["t"],
        "combat":{"weapon":"mp5","recoil":"standard"},"objective":{"fuseSeconds":30,"roundsToWin":2,"plan":"split"}}}),
            },
            3,
        )
    }
    #[test]
    fn manual_adjustment_retains_scene_and_invalidates_review() {
        let mut g = sample();
        assert!(g.replay());
        g.confirming = true;
        g.edit("/rules/objective/plan", json!("flank"));
        assert_ne!(g.base.start, g.draft.start);
        assert!(!g.confirming && !g.replay());
        let current = g.draft.start;
        g.edit("/rules/sceneDocumentId", json!("inject"));
        assert_eq!(current, g.draft.start);
        g.edit("/rules/objective/fuseSeconds", json!(65));
        assert_eq!(current, g.draft.start);
        assert_eq!(g.draft.data["rules"]["sceneDocumentId"], "abc");
        let prior = g.undo.pop().unwrap();
        g.replace(prior);
        assert!(g.replay());
        assert_ne!(current, g.draft.start);
    }
    #[test]
    fn turning_off_loadout_preserves_actor_and_enemy_order() {
        let mut g = sample();
        g.version = 5;
        g.base.data["rules"]["combat"] = json!({"weapon":"ak47","ak47":true,"squad":true,"shotAudio":true,"enemyWeapons":["mp5"],"enemyGrenades":true,"playerGrenades":true,"actor":{"asset":"kept"},"recoil":"light"});
        g.draft = g.base.clone();
        g.edit("/rules/combat/ak47", json!(false));
        let c = &g.draft.data["rules"]["combat"];
        assert_eq!(c["weapon"], "mp5");
        assert_eq!(c["actor"]["asset"], "kept");
        assert_eq!(c["enemyWeapons"][0], "mp5");
        g.edit("/rules/combat/actor/asset", json!("new"));
        assert!(g.error.is_some())
    }
}
