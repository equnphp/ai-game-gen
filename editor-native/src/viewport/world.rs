//! 原生探索世界与已有工程独立保存。编辑器只传用户选定的版本，玩家只读包内配方。
mod budget;
mod catalog;
mod contact;
mod copy;
mod data;
mod detail;
mod footprint;
mod land;
#[cfg(test)]
mod movement_tests;
mod play;
mod progress;
#[cfg(test)]
mod route_clearance_tests;
mod sim;
mod stream;
mod terrain;
mod team;

// 设备测试用实际分块网格及两种相机，不读写任何玩家槽位。
#[cfg(test)]
pub(super) fn lighting_view(iso: bool) -> (super::scene::Scene, [f32;3], super::math::Mat4) {
    let mut spec = data::fixture();
    spec.view = if iso { View::Iso } else { View::Third };
    let game=sim::Sim::new(spec, Default::default()).unwrap();
    let mut land=land::Landscape::default();
    land.pose(&game);
    let (eye,vp)=land::camera(&game,0.,128./96.).unwrap();
    (land.scene,eye,vp)
}
use super::{RenderState, Viewport, fps::package::Export};
use crate::design::{self, ButtonKind};
use catalog::Record;
use data::{BAD, Package, Result, Spec, View};
use eframe::egui;
use std::path::PathBuf;
use std::time::Instant;
pub(crate) fn tr(i: usize, key: &str) -> &'static str {
    copy::NAMES
        .iter()
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| v.get(i))
        .copied()
        .unwrap_or("")
}
// 复用已保存世界的种子、整数格障碍及版本身份，抽出从西往东的相邻区域供冒险编辑器采用。
// 保留独立探索世界的原存档，冒险自己的角色与战利品绑定新版本。
pub(crate) fn adventure_land(count:usize)->Result<Vec<crate::motion_snapshot::Atlas>>{
    let mut out=Vec::new();
    for record in catalog::list(&crate::android_entry::world_slot(false)?)?.iter().take(12){
        let span=record.world.radius as usize*2;
        let w=(span/count).min(128);
        if w<12{continue}
        let h=span.min(128);
        let name=format!("{} · r{}",record.world.name,record.revision);
        let key=format!("{}/{}:{}",record.world_id,record.revision,record.snapshot);
        out.push(crate::motion_snapshot::Atlas::generate(name,key,count,w,h,|index,x,y|{
            // 边缘划作区界，第四行是两端出入口与战斗出生点之间的安全通路。
            x==0||y==0||x==w-1||y==h-1|| (y!=4&&sim::obstacle(&record.world,(index*w+x)as i32-(count*w/2)as i32,y as i32-(h/2)as i32))
        })?);
    }
    Ok(out)
}

#[derive(Default)]
pub(crate) struct Editor {
    form: Option<Form>,
    game: Option<play::Game>,
    waiting: Option<Instant>,
    failure: Option<String>,
    export: Export,
}
struct Form {
    root: PathBuf,
    records: Vec<Record>,
    base: Option<Record>,
    name: String,
    seed: String,
    radius: String,
    goal: String,
    view: View,
    weather: crate::weather_profile::Profile,
    weather_panel: crate::weather_panel::Panel,
}
fn random() -> String {
    u32::from_le_bytes(uuid::Uuid::new_v4().as_bytes()[..4].try_into().unwrap()).to_string()
}
fn export_world(bytes: &[u8]) -> std::result::Result<String, String> {
    use crate::android_entry::{fps_export, world_slot};
    Package::decode(bytes)?;
    if fps_export("worldPoll") == "busy" {
        return Err("WORLD_EXPORT_BUSY".into());
    }
    data::write(&world_slot(true)?.join("level.json"), bytes)?;
    Ok(fps_export("worldBuild"))
}
impl Form {
    fn new() -> Result<Self> {
        let root = crate::android_entry::world_slot(false)?;
        let records = catalog::list(&root)?;
        Ok(Self {
            root,
            records,
            base: None,
            name: "".into(),
            seed: random(),
            radius: "128".into(),
            goal: "3".into(),
            view: View::Third,
            weather: Default::default(),
            weather_panel: Default::default(),
        })
    }
    fn select(&mut self, r: Record) {
        self.name = r.world.name.clone();
        self.seed = r.world.seed.to_string();
        self.goal = r.world.goal.to_string();
        self.radius = r.world.radius.to_string();
        self.view = r.world.view;
        self.weather.global = r.world.weather.unwrap_or_default();
        self.weather_panel = Default::default();
        self.base = Some(r);
    }
    fn spec(&self) -> Result<Spec> {
        let number = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
        if !number(&self.seed) || !number(&self.goal) || !number(&self.radius) {
            return Err(BAD);
        }
        let s = Spec {
            name: self.name.clone(),
            seed: self.seed.parse().map_err(|_| BAD)?,
            view: self.view,
            // 默认值继续生成旧格式。已读入的显式默认值仍沿用所选版本的原始身份。
            weather: (self.weather.global != Default::default()
                || self.base.as_ref().is_some_and(|b| b.world.weather==Some(self.weather.global)))
                .then_some(self.weather.global),
            goal: self.goal.parse().map_err(|_| BAD)?,
            radius: self.radius.parse().map_err(|_| BAD)?,
        };
        s.check()?;
        Ok(s)
    }
    fn current(&self) -> Result<Record> {
        let r = self.base.as_ref().ok_or(BAD)?;
        let record = catalog::load(&self.root, r.world_id, r.revision)?;
        if record != *r || record.world != self.spec()? {
            return Err("WORLD_SNAPSHOT_STALE");
        }
        Ok(record)
    }
    fn save(&mut self) -> Result<()> {
        let rec = catalog::save(&self.root, self.base.as_ref(), &self.spec()?)?;
        self.select(rec);
        self.records = catalog::list(&self.root)?;
        self.current().map(|_| ())
    }
}
impl Editor {
    pub fn open(&mut self) {
        *self = Self::default();
        match Form::new() {
            Ok(f) => self.form = Some(f),
            Err(e) => self.failure = Some(e.into()),
        }
    }
    pub fn active(&self) -> bool {
        self.form.is_some() || self.failure.is_some() || self.game.is_some()
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        state: Option<&RenderState>,
        viewport: &mut Viewport,
        i: usize,
    ) {
        if let Some(g) = self.game.as_mut() {
            if let Some(start) = self.waiting {
                if ui.max_rect().width() < ui.max_rect().height()
                    || start.elapsed().as_millis() < 400
                    || !ui.input(|s| s.focused)
                {
                    ui.ctx().request_repaint();
                    if start.elapsed().as_secs() < 6 {
                        if ui.input(|s| s.focused) { g.prime(); }
                        return;
                    }
                }
                self.waiting = None;
            }
            match g.frame(ui, state, viewport, i, true) {
                Ok(false) => return,
                Ok(true) => {}
                Err(e) => self.failure = Some(e.into()),
            }
            self.game = None;
            crate::android_entry::preview_orientation(false);
            ui.ctx().request_repaint();
            return;
        }
        let t = |key| tr(i, key);
        let back = crate::android_entry::take_back();
        if self.export.active() {
            let Some(f) = &self.form else { return };
            let result = self.export.show_named(ui, &f.name, i, true, || {
                let selected = f.current()?;
                let bytes = Package::encode(selected.world, i)?;
                export_world(&bytes)
            });
            if let Err(e) = result {
                self.failure = Some(e)
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        if back {
            *self = Default::default();
            ui.ctx().request_repaint();
            return;
        }
        let mut close = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(design::CANVAS).inner_margin(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    close = ui
                        .add(
                            design::button(t("back"), None, ButtonKind::Default)
                                .min_size(egui::vec2(72., 44.)),
                        )
                        .clicked();
                    ui.label(
                        egui::RichText::new(t("title"))
                            .strong()
                            .size(17.)
                            .color(design::INK),
                    );
                });
                if let Some(e) = &self.failure {
                    ui.colored_label(design::WARNING, format!("{} · {e}", t("failed")));
                }
                let Some(f) = self.form.as_mut() else { return };
                let mut choose = None;
                let height = (ui.available_height() - 116.).max(90.);
                egui::ScrollArea::vertical()
                    .id_salt("world-content")
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(t("isolated"));
                        let title = |r: &Record| {
                            format!(
                                "{} · r{} · {:.6}",
                                r.world.name,
                                r.revision,
                                r.world_id.to_string()
                            )
                        };
                        if !f.records.is_empty() {
                            egui::ComboBox::from_id_salt("world-saved")
                                .width(ui.available_width() - 4.)
                                .selected_text(
                                    f.base
                                        .as_ref()
                                        .map(title)
                                        .unwrap_or_else(|| t("new").into()),
                                )
                                .show_ui(ui, |ui| {
                                    ui.spacing_mut().interact_size.y = 44.;
                                    if ui.selectable_label(f.base.is_none(), t("new")).clicked() {
                                        choose = Some(None);
                                    }
                                    for r in &f.records {
                                        if ui
                                            .selectable_label(f.base.as_ref() == Some(r), title(r))
                                            .clicked()
                                        {
                                            choose = Some(Some(r.clone()));
                                        }
                                    }
                                });
                        }
                        ui.add_space(7.);
                        design::panel(ui, |ui| {
                            ui.spacing_mut().interact_size.y = 44.;
                            design::field(ui, t("name"), &mut f.name);
                            ui.add_space(5.);
                            ui.horizontal_wrapped(|ui| {
                                for (key, view, label) in [
                                    ("view2d", View::Flat, "2D"),
                                    ("viewIso", View::Iso, "2.5D"),
                                    ("view3d", View::Third, "3D"),
                                ] {
                                    let b = ui.add(
                                        egui::Button::new(label)
                                            .selected(f.view == view)
                                            .min_size(egui::vec2(66., 44.)),
                                    );
                                    if b.clicked() {
                                        f.view = view;
                                    }
                                    b.on_hover_text(t(key));
                                }
                            });
                            ui.label(t(match f.view {
                                View::Flat => "view2d",
                                View::Iso => "viewIso",
                                View::Third => "view3d",
                            }));
                            ui.horizontal(|ui| {
                                let w = (ui.available_width() - 113.).max(92.);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(w, 64.),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        design::field(ui, t("seed"), &mut f.seed);
                                    },
                                );
                                if ui
                                    .add(
                                        design::button(t("random"), None, ButtonKind::Default)
                                            .min_size(egui::vec2(85., 44.)),
                                    )
                                    .clicked()
                                {
                                    f.seed = random()
                                }
                            });
                            design::field(ui, &format!("{} · 16–512", t("radius")), &mut f.radius);
                            ui.weak(t("unit"));
                            design::field(ui, &format!("{} · 1–128", t("goal")), &mut f.goal);
                            f.weather_panel.controls(ui, i, &[], &mut f.weather);
                            if f.spec().is_err() && !f.name.is_empty() {
                                ui.colored_label(design::WARNING, t("invalid"));
                            }
                            if f.base
                                .as_ref()
                                .is_some_and(|b| f.spec().as_ref() != Ok(&b.world))
                            {
                                ui.label(t("dirty"));
                            }
                        });
                    });
                if let Some(selected) = choose {
                    if let Some(r) = selected {
                        f.select(r)
                    } else if let Ok(new) = Form::new() {
                        *f = new
                    }
                    self.failure = None;
                }
                let spec = f.spec();
                let ready = f
                    .base
                    .as_ref()
                    .is_some_and(|b| spec.as_ref() == Ok(&b.world));
                ui.add_space(7.);
                ui.horizontal_wrapped(|ui| {
                    let w = ui.available_width();
                    if !ready {
                        if ui
                            .add_enabled(
                                spec.is_ok(),
                                design::button(t("save"), None, ButtonKind::Primary)
                                    .min_size(egui::vec2(w, 44.)),
                            )
                            .clicked()
                        {
                            self.failure = f.save().err().map(Into::into);
                        }
                    } else {
                        // 联机只从磁盘重读已保存版本，避免把未保存的同名草稿带入其他房间。
                        if ui.add(design::button(crate::gameplay::online_copy::tr(i,"explore"),None,ButtonKind::Default)
                            .min_size(egui::vec2(w,44.))).clicked() {
                            match f.current().and_then(|r| play::Game::cooperative(r.world)) {
                                Ok(game)=>{
                                    self.game=Some(game);
                                    self.failure=None;
                                    self.waiting=Some(Instant::now());
                                    crate::android_entry::preview_orientation(true);
                                }
                                Err(e)=>self.failure=Some(e.into()),
                            }
                            ui.ctx().request_repaint();
                        }
                        let half = (w - 12.) / 2.;
                        if ui
                            .add(
                                design::button(t("play"), Some("播放"), ButtonKind::Primary)
                                    .min_size(egui::vec2(half, 44.)),
                            )
                            .clicked()
                        {
                            let run = f
                                .current()
                                .and_then(|r| play::Game::new(&r.world_id.to_string(), r.world));
                            match run {
                                Ok(game) => {
                                    self.game = Some(game);
                                    self.failure = None;
                                    self.waiting = Some(Instant::now());
                                    crate::android_entry::preview_orientation(true);
                                }
                                Err(e) => self.failure = Some(e.into()),
                            }
                            ui.ctx().request_repaint();
                        }
                        if ui
                            .add(
                                design::button(t("export"), None, ButtonKind::Default)
                                    .min_size(egui::vec2(half, 44.)),
                            )
                            .clicked()
                        {
                            self.export.confirm();
                            ui.ctx().request_repaint();
                        }
                    }
                });
            });
        if close {
            *self = Default::default();
            ui.ctx().request_repaint();
        }
    }
}
struct Standalone {
    game: play::Game,
    viewport: Viewport,
    render: Option<RenderState>,
    locale: usize,
}
impl eframe::App for Standalone {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if let Err(e) = self.game.frame(
            ui,
            self.render.as_ref(),
            &mut self.viewport,
            self.locale,
            false,
        ) {
            ui.label(e);
        }
    }
}
pub(crate) fn standalone(
    bytes: Vec<u8>,
    options: eframe::NativeOptions,
) -> std::result::Result<(), String> {
    let p = Package::decode(&bytes)?;
    let game = play::Game::new("player", p.world)?;
    let locale = p.locale;
    eframe::run_native(
        "GameGen World",
        options,
        Box::new(move |cc| {
            crate::android_fonts::apply(&cc.egui_ctx, locale);
            Ok(Box::new(Standalone {
                game,
                viewport: Viewport::new(),
                render: cc.wgpu_render_state.clone(),
                locale,
            }))
        }),
    )
    .map_err(|e| e.to_string())
}
