//! 冒险编辑器。工程分支下的玩法版本和玩家进度分开保存，隔离试玩始终不用正式槽。
use crate::{
    adventure_copy::tr,
    design::{self, ButtonKind},
    motion_snapshot::{
        AdventureWorld, Atlas,
        adventure_book::{Book, Edition},
        recipe::Recipe,
    },
    project::Snapshot,
};
use eframe::egui::{self, RichText, Ui, vec2};
use std::path::{Path, PathBuf};
use uuid::Uuid;
#[path = "light_preview.rs"]
mod light_preview;
#[path = "adventure_play.rs"]
mod play;

const GROUPS: [&str; 6] = [
    "regions",
    "skills",
    "status",
    "projectile",
    "enemy",
    "growth",
];
type Result<T> = std::result::Result<T, &'static str>;
pub(crate) enum Action {
    Stay,
    Close,
    Chat,
}
pub(crate) struct Editor {
    root: PathBuf,
    project: String,
    branch: String,
    snapshot: String,
    book: Book,
    base: u64,
    draft: Recipe,
    original: Recipe,
    terrain: Option<Atlas>,
    original_terrain: Option<Atlas>,
    sources: Vec<Atlas>,
    source_count: usize,
    proposal: Option<(Uuid, Recipe)>,
    groups: [bool; 6],
    tab: usize,
    history: bool,
    confirm_leave: bool,
    notice: String,
    run: Option<play::Run>,
    preview_light: light_preview::Preview,
    weather_panel: crate::weather_panel::Panel,
    weather: crate::weather_profile::Profile,
    original_weather: crate::weather_profile::Profile,
}
pub(super) fn button(ui: &mut Ui, text: &str, primary: bool) -> bool {
    ui.add(
        design::button(
            text,
            None,
            if primary {
                ButtonKind::Primary
            } else {
                ButtonKind::Default
            },
        )
        .min_size(vec2(44., 44.)),
    )
    .clicked()
}
fn snapshot(view: &Snapshot) -> String {
    view.range_context
        .as_ref()
        .map(|(s, _)| s.clone())
        .unwrap_or_else(|| format!("revision/{}", view.head))
}
fn line(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(13.).color(design::INK));
}
fn card(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(design::PAPER)
        .corner_radius(12)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui);
        });
}
fn summary(r: &Recipe, group: usize, i: usize) -> String {
    let t = |k| tr(i, k);
    match group {
        0 => format!("{} · {}", r.title, r.regions.join(" → ")),
        1 => format!(
            "{} {} → {} → {} Lv.{}",
            t("damage"),
            r.damage,
            t("shot"),
            t("power"),
            r.unlock
        ),
        2 => format!(
            "{} {} · {} ×{}",
            t("poison"),
            r.poison,
            t("stacks"),
            r.stacks
        ),
        3 => format!(
            "{} {} · {} {}",
            t("speed"),
            r.speed,
            t("cooldown"),
            r.cooldown
        ),
        4 => format!(
            "HP {} · {} {} · {} {}",
            r.enemy_hp,
            t("enemy_damage"),
            r.enemy_damage,
            t("aggro"),
            r.aggro
        ),
        _ => format!(
            "HP {} · XP +{} · Lv.2/3 {}/{} · {} +{}",
            r.hp,
            r.xp,
            r.level_xp,
            r.level_xp * 2,
            t("bonus"),
            r.bonus
        ),
    }
}
fn tune(ui: &mut Ui, t: &str, value: &mut u32, min: u32, max: u32, step: u32) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(t).size(13.));
        ui.label(
            RichText::new(value.to_string())
                .strong()
                .color(egui::Color32::from_rgb(34, 95, 210)),
        );
    });
    ui.horizontal(|ui| {
        if button(ui, "−", false) {
            *value = value.saturating_sub(step).max(min)
        }
        ui.spacing_mut().slider_width = (ui.available_width() - 60.).max(55.);
        ui.add(
            egui::Slider::new(value, min..=max)
                .show_value(false)
                .step_by(f64::from(step)),
        );
        if button(ui, "+", false) {
            *value = (*value + step).min(max)
        }
    });
}
fn fields(ui: &mut Ui, r: &mut Recipe, tab: usize, i: usize) {
    let t = |k| tr(i, k);
    ui.spacing_mut().interact_size.y = 44.;
    match tab {
        0 => {
            design::field(ui, t("name"), &mut r.title);
            ui.horizontal_wrapped(|ui| {
                line(ui, t("regions"));
                for n in 2..=4 {
                    if ui
                        .add(
                            egui::Button::new(n.to_string())
                                .selected(n == r.regions.len())
                                .min_size(vec2(44., 44.)),
                        )
                        .clicked()
                    {
                        r.regions.truncate(n);
                        while r.regions.len() < n {
                            r.regions
                                .push(format!("{} {}", t("regions"), r.regions.len() + 1));
                        }
                    }
                }
            });
            for (j, name) in r.regions.iter_mut().enumerate() {
                ui.push_id(j, |ui| {
                    design::field(ui, &format!("{} {}", t("regions"), j + 1), name)
                });
            }
        }
        1 => {
            line(
                ui,
                format!("{} → {} → {}", t("attack"), t("shot"), t("power")),
            );
            tune(ui, t("damage"), &mut r.damage, 8, 48, 1);
            tune(ui, t("unlock"), &mut r.unlock, 2, 3, 1);
        }
        2 => {
            line(ui, format!("{} → {} · 0.5 s × 12", t("shot"), t("status")));
            tune(ui, t("poison"), &mut r.poison, 1, 6, 1);
            let mut n = r.stacks as u32;
            tune(ui, t("stacks"), &mut n, 1, 3, 1);
            r.stacks = n as u8;
        }
        3 => {
            tune(ui, t("speed"), &mut r.speed, 6000, 18000, 100);
            let mut n = r.cooldown as u32;
            tune(ui, t("cooldown"), &mut n, 20, 100, 1);
            r.cooldown = n as u16;
        }
        4 => {
            tune(ui, t("enemy_hp"), &mut r.enemy_hp, 12, 90, 1);
            tune(ui, t("enemy_damage"), &mut r.enemy_damage, 2, 14, 1);
            tune(ui, t("aggro"), &mut r.aggro, 2500, 7000, 100);
        }
        _ => {
            tune(ui, t("hp"), &mut r.hp, 80, 300, 1);
            tune(ui, t("xp"), &mut r.xp, 8, 50, 1);
            r.level_xp = r.level_xp.min(r.xp);
            tune(ui, t("level_xp"), &mut r.level_xp, 1, r.xp, 1);
            tune(ui, t("bonus"), &mut r.bonus, 1, 10, 1);
        }
    }
}
impl Editor {
    pub(crate) fn open(
        projects: &Path,
        v: &Snapshot,
        proposal: Option<(Uuid, Recipe)>,
    ) -> Result<Self> {
        let project = v.project_id.clone().ok_or("PROJECT_REQUIRED")?;
        let branch = v.branch_id.clone().ok_or("BRANCH_REQUIRED")?;
        let root = projects
            .parent()
            .ok_or("PROJECT_REQUIRED")?
            .join("adventures");
        std::fs::create_dir_all(&root).map_err(|_| "ADVENTURE_STORAGE")?;
        let book = Book::open(&root, &project, &branch)?;
        let draft = book
            .versions
            .last()
            .map(|v| v.recipe.clone())
            .unwrap_or_default();
        // 原号恢复再次投递同一回复时，已采用的方案只能回看，不能重复转为一次新修改。
        let proposal =
            proposal.filter(|(id, _)| !book.versions.iter().any(|v| v.proposal == Some(*id)));
        let base = book.versions.len() as u64;
        let weather = book.versions.last().map(|v| v.weather.unwrap_or_else(crate::weather_profile::Profile::legacy)).unwrap_or_default();
        let terrain = book.versions.last().and_then(|v| v.terrain.clone());
        Ok(Self {
            root,
            project,
            branch,
            snapshot: snapshot(v),
            book,
            base,
            terrain: terrain.clone(),
            original_terrain: terrain,
            sources: Vec::new(),
            source_count: 0,
            original: draft.clone(),
            draft,
            proposal,
            groups: [base == 0; 6],
            tab: 1,
            history: false,
            notice: String::new(),
            confirm_leave: false,
            run: None,
            preview_light: light_preview::Preview::default(),
            weather_panel: Default::default(),
            weather,
            original_weather: weather,
        })
    }
    fn current(&self, v: &Snapshot) -> bool {
        v.project_id.as_ref() == Some(&self.project)
            && v.branch_id.as_ref() == Some(&self.branch)
            && snapshot(v) == self.snapshot
    }
    fn save(&mut self, i: usize) -> Result<()> {
        let mut recipe = self.draft.clone();
        if let Some((_, r)) = &self.proposal {
            for j in 0..6 {
                if self.groups[j] {
                    recipe.merge(r, j)
                }
            }
        }
        recipe.validate()?;
        let revision = self.book.versions.len() as u64 + 1;
        let terrain = if self.proposal.is_some() && self.groups[0] {
            Some(Atlas::landscape(&recipe, 24)?)
        } else {
            self.terrain.clone()
        };
        let weather = self.weather.rebind(&self.draft.regions, &recipe.regions);
        let ver = Edition {
            weather: Some(weather),
            terrain: terrain.clone(),
            revision,
            recipe: recipe.clone(),
            parent: self.base,
            snapshot: self.snapshot.clone(),
            proposal: self.proposal.as_ref().map(|x| x.0),
            groups: if self.proposal.is_some() {
                self.groups
            } else {
                [false; 6]
            },
        };
        self.book.append(&self.root, ver)?;
        self.weather = weather;
        self.original_weather = weather;
        self.original_terrain = terrain.clone();
        self.terrain = terrain;
        self.draft = recipe.clone();
        self.original = recipe;
        self.base = revision;
        self.proposal = None;
        self.notice = format!("{} · v{revision}", tr(i, "saved"));
        Ok(())
    }
    fn start(&mut self, preview: bool) -> Result<()> {
        let (world, recipe, weather) = if preview {
            (
                AdventureWorld::open_on(None, "preview", &self.draft, self.terrain.as_ref())?,
                &self.draft,
                self.weather,
            )
        } else {
            let v = self
                .book
                .versions
                .get(self.base.saturating_sub(1) as usize)
                .ok_or("REVISION_REQUIRED")?;
            (
                AdventureWorld::open_on(
                    Some(&self.root),
                    &self.book.identity(v)?,
                    &v.recipe,
                    v.terrain.as_ref(),
                )?,
                &v.recipe,
                v.weather.unwrap_or_else(crate::weather_profile::Profile::legacy),
            )
        };
        self.run = Some(play::Run::new(
            world,
            recipe.clone(),
            preview,
            self.base,
            self.preview_light,
            weather,
        ));
        Ok(())
    }
    pub(crate) fn show(&mut self, ui: &mut Ui, view: &Snapshot, i: usize, busy: bool) -> Action {
        let mut outcome = Action::Stay;
        let t = |k| tr(i, k);
        let back = crate::android_entry::take_back()
            || ui.input_mut(|v| v.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(design::CANVAS).inner_margin(12))
            .show(ui, |ui| {
                if let Some(run) = &mut self.run {
                    if run.show(ui, i, back) {
                        self.run = None;
                        ui.ctx().request_repaint()
                    }
                    return;
                }
                let review = self.proposal.is_some();
                let dirty = self.original != self.draft || self.terrain != self.original_terrain
                    || self.weather != self.original_weather;
                let mut exit = back;
                ui.horizontal_wrapped(|ui| {
                    exit |= button(ui, t("back"), false);
                    ui.label(
                        RichText::new(t(if review { "review" } else { "title" }))
                            .size(18.)
                            .strong(),
                    );
                    if !review && !dirty && button(ui, t("versions"), false) {
                        self.history = !self.history
                    }
                });
                if exit {
                    if self.history {
                        self.history = false
                    } else if dirty || review {
                        self.confirm_leave = true
                    } else {
                        outcome = Action::Close
                    }
                }
                if self.confirm_leave {
                    ui.horizontal_wrapped(|ui| {
                        if button(ui, t("leave"), true) {
                            outcome = Action::Close
                        }
                        if button(ui, t("cancel"), false) {
                            self.confirm_leave = false
                        }
                    });
                    return;
                }
                if !self.current(view) {
                    ui.colored_label(design::WARNING, t("stale"));
                    return;
                }
                if !self.notice.is_empty() {
                    line(ui, &self.notice)
                }
                let mut save = false;
                let mut start = None;
                if !self.history {
                    ui.horizontal_wrapped(|ui| {
                        if !busy && !view.read_only {
                            if review {
                                if self.groups.iter().any(|x| *x) {
                                    save = button(ui, t("adopt"), true)
                                }
                            } else if dirty || self.base == 0 {
                                save = button(ui, t("save"), true)
                            }
                        }
                        if !review {
                            if self.base > 0 && !dirty && button(ui, t("play"), true) {
                                start = Some(false)
                            }
                            if button(ui, t("try"), false) {
                                start = Some(true)
                            }
                            if !dirty && button(ui, t("toChat"), false) {
                                outcome = Action::Chat
                            }
                        }
                    });
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(("recipe", review, self.history, self.tab))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if self.history {
                            line(ui, t("history"));
                            for v in self.book.versions.iter().rev() {
                                if button(
                                    ui,
                                    &format!("v{} · {}", v.revision, v.recipe.title),
                                    v.revision == self.base,
                                ) {
                                    self.base = v.revision;
                                    self.weather = v.weather.unwrap_or_else(crate::weather_profile::Profile::legacy);
                                    self.original_weather = self.weather;
                                    self.weather_panel = Default::default();
                                    self.terrain = v.terrain.clone();
                                    self.original_terrain = v.terrain.clone();
                                    self.draft = v.recipe.clone();
                                    self.original = self.draft.clone();
                                    self.history = false;
                                    self.notice.clear()
                                }
                            }
                            return;
                        }
                        if let Some((_, candidate)) = &self.proposal {
                            line(ui, t("hint"));
                            ui.horizontal_wrapped(|ui| {
                                if button(ui, t("replace"), false) {
                                    self.groups = [true; 6]
                                }
                                if button(ui, t("keep"), false) {
                                    self.groups = [false; 6]
                                }
                            });
                            for (j, key) in GROUPS.iter().enumerate() {
                                card(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        design::panel_heading(ui, t(key));
                                        if button(
                                            ui,
                                            t(if self.groups[j] { "replace" } else { "keep" }),
                                            self.groups[j],
                                        ) {
                                            self.groups[j] = !self.groups[j]
                                        }
                                    });
                                    if self.base > 0 {
                                        design::section_note(
                                            ui,
                                            &format!(
                                                "v{} · {}",
                                                self.base,
                                                summary(&self.draft, j, i)
                                            ),
                                        )
                                    }
                                    line(ui, summary(candidate, j, i));
                                });
                            }
                        } else {
                            let status = if self.base == 0 || dirty {
                                t("draft").to_owned()
                            } else {
                                format!("v{}", self.base)
                            };
                            line(
                                ui,
                                format!(
                                    "{status} · {} · {}",
                                    self.draft.title,
                                    self.draft.regions.join(" → ")
                                ),
                            );
                            ui.horizontal_wrapped(|ui| {
                                for (j, key) in GROUPS.iter().enumerate() {
                                    if button(ui, t(key), self.tab == j) {
                                        self.tab = j;
                                        self.notice.clear()
                                    }
                                }
                            });
                            card(ui, |ui| {
                                design::panel_heading(ui, t(GROUPS[self.tab]));
                                if self.tab == 0 {
                                    let count = self.draft.regions.len();
                                    if self.source_count != count {
                                        self.source_count = count;
                                        self.sources.clear();
                                        if let Some(a) = &view.adventure_terrain
                                            && a.count() == count
                                        {
                                            self.sources.push((**a).clone())
                                        }
                                        #[cfg(gg_android_fps)]
                                        if let Ok(mut worlds) =
                                            crate::viewport::world::adventure_land(count)
                                        {
                                            self.sources.append(&mut worlds);
                                        }
                                    }
                                    line(
                                        ui,
                                        format!(
                                            "{} · {}",
                                            t("regions"),
                                            self.terrain
                                                .as_ref()
                                                .map_or("12 × 8", |a| a.name.as_str())
                                        ),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        if button(ui, "12 × 8", self.terrain.is_none()) {
                                            self.terrain = None
                                        }
                                        for width in [24, 48, 96] {
                                            let label = format!("{} × {}", width, width * 2 / 3);
                                            if button(
                                                ui,
                                                &label,
                                                self.terrain
                                                    .as_ref()
                                                    .is_some_and(|a| a.name == label),
                                            ) {
                                                self.terrain =
                                                    Atlas::landscape(&self.draft, width).ok()
                                            }
                                        }
                                        for a in &self.sources {
                                            if button(ui, &a.name, self.terrain.as_ref() == Some(a))
                                            {
                                                self.terrain = Some(a.clone())
                                            }
                                        }
                                    });
                                }
                                fields(ui, &mut self.draft, self.tab, i);
                                if self.tab == 0 {
                                    self.preview_light.controls(ui, i);
                                    self.weather.trim(self.draft.regions.len());
                                    self.weather_panel.controls(ui, i, &self.draft.regions, &mut self.weather);
                                }
                                if self
                                    .terrain
                                    .as_ref()
                                    .is_some_and(|a| a.count() != self.draft.regions.len())
                                {
                                    self.terrain = Atlas::landscape(&self.draft, 24).ok()
                                }
                            });
                            design::section_note(ui, t("separate"));
                            design::section_note(ui, t("ai"));
                        }
                    });
                let result = if save {
                    self.save(i)
                } else if let Some(preview) = start {
                    self.start(preview)
                } else {
                    Ok(())
                };
                if let Err(e) = result {
                    self.notice = format!(
                        "{} · {e}",
                        t(if e == "RPG_RECIPE_INVALID" {
                            "invalid"
                        } else {
                            "failed"
                        })
                    )
                }
            });
        outcome
    }
}
