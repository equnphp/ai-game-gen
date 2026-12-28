//! 只向固定步发送动作。角色、守卫、弹体和掉落全部读同一个已提交帧。
use super::*;
use crate::motion_snapshot::{
    CombatCommand, CombatEvent, CombatOrder as Order, CrowdBehavior as Move, CrowdStatus, GearSlot,
    InventoryOrder as Item, adventure_id as id,
};
use egui::{Color32 as C, Rect, Stroke};
use std::time::{Duration, Instant};

#[path = "adventure_actor.rs"]
mod actor;
#[path = "adventure_pose.rs"]
mod poses;

pub(super) struct Run {
    actors: poses::Cast,
    game: AdventureWorld,
    recipe: Recipe,
    lighting: light_preview::Preview,
    weather: crate::weather_profile::Profile,
    ambience: crate::weather_sound::Ambience,
    seed: u32,
    preview: bool,
    version: u64,
    paused: bool,
    clock: Instant,
    acc: f64,
    exit: bool,
    route: Option<usize>,
    notice: String,
}
impl Run {
    pub fn new(
        game: AdventureWorld,
        recipe: Recipe,
        preview: bool,
        version: u64,
        lighting: light_preview::Preview,
        weather: crate::weather_profile::Profile,
    ) -> Self {
        let paused = game.generation() > 0;
        Self {
            actors: poses::Cast::new(&game),
            game,
            weather,
            ambience: Default::default(),
            seed: crate::weather_profile::seed(&recipe.title),
            recipe,
            lighting,
            preview,
            version,
            paused,
            clock: Instant::now(),
            acc: 0.,
            exit: false,
            route: None,
            notice: String::new(),
        }
    }
    fn stop(&mut self, p: bool) {
        if p { self.ambience.stop(); }
        self.paused = p;
        self.game.pause(p);
        self.clock = Instant::now();
        self.acc = 0.;
    }
    fn save(&mut self, dest: Option<usize>, i: usize) -> bool {
        match self.game.checkpoint(dest) {
            Ok(()) => {
                self.actors.observe(&self.game);
                self.stop(self.paused);
                self.notice = if self.preview {
                    String::new()
                } else {
                    format!("{} · #{}", tr(i, "stored"), self.game.generation())
                };
                true
            }
            Err(e) => {
                self.notice = match e {
                    "ADVENTURE_PROJECTILE_PENDING"
                    | "ADVENTURE_EFFECT_PENDING"
                    | "ADVENTURE_IN_COMBAT" => tr(i, "safe").into(),
                    _ => format!("{} · {}", tr(i, "failed"), e),
                };
                false
            }
        }
    }
    fn advance(&mut self, order: Option<Order>, i: usize) {
        if self.paused || self.exit || self.game.frame().fighters[&id(1)].hp == 0 {
            return;
        }
        let now = Instant::now();
        self.acc += (now - self.clock).as_secs_f64().min(0.125) * 60.;
        self.clock = now;
        let mut orders = order.map(|order| CombatCommand { id: id(1), order });
        // 交互可以先占下一步，但不能以点击次数推进模拟时间。
        let n = (self.acc.floor().max(0.) as usize).max(usize::from(orders.is_some()));
        self.acc -= n as f64;
        for _ in 0..n {
            let current = self.game.active();
            let right = self.game.right_exit();
            match self.game.step(orders.as_slice()) {
                Err(e) => {
                    self.stop(true);
                    self.notice = e.into();
                    break;
                }
                Ok(_) => self.actors.observe(&self.game),
            }
            let frame = self.game.frame();
            orders = None;
            for event in &frame.events {
                match event {
                    CombatEvent::Reward(r) => {
                        self.notice = format!("{} · +{} XP", tr(i, "clear"), r.xp_granted)
                    }
                    CombatEvent::Learned { .. } => self.notice = tr(i, "skills").into(),
                    CombatEvent::Inventory(_) => self.notice = tr(i, "bag").into(),
                    CombatEvent::Refused { actor, reason } if *actor == id(1) => {
                        self.notice = format!("{} · {reason:?}", tr(i, "failed"))
                    }
                    _ => (),
                }
            }
            let Some(hero) = frame.movement.members.get(&id(1)) else {
                self.route = None;
                break;
            };
            if let Some(dest) = self.route {
                let x = if dest > current { right } else { 1500. };
                if (hero.position[0] - x).hypot(hero.position[1] - 4500.) < 180. {
                    self.route = None;
                    self.save(Some(dest), i);
                    break;
                }
                if matches!(
                    hero.status,
                    CrowdStatus::Blocked | CrowdStatus::Limited | CrowdStatus::Timeout
                ) {
                    self.route = None;
                    self.notice = tr(i, "safe").into()
                }
            }
        }
    }
    fn board(&self, ui: &mut Ui) -> Option<Order> {
        let width = ui.available_width().min(584.);
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, width * 8. / 12.), egui::Sense::click());
        let p = ui.painter_at(rect);
        // 世界位置与可见窗口分离，只绘制足点附近的格子，指针命中用相同偏移反算。
        let [w, h] = self.game.dimensions();
        let foot = self.actors.hero_foot().unwrap_or([2500., 4500.]);
        let left = (foot[0] as f32 / 1000. - 6.).clamp(0., w as f32 - 12.);
        let top = (foot[1] as f32 / 1000. - 4.).clamp(0., h as f32 - 8.);
        let at = |x: f32, y: f32| rect.min + vec2(x - left, y - top) * (width / 12.);
        let unit = width / 12.;
        let px = |v: [f64; 2]| at(v[0] as f32 * 0.001, v[1] as f32 * 0.001);
        let z = self.game.active();
        let mut light = crate::light_field::Field::new(rect, unit);
        let f = self.game.frame();
        // 正式读档、跨区和暂停共用玩法已提交的步数，不启动第二个计时器。
        let weather = self.weather.sample(z, f.movement.tick, self.seed);
        let sky = weather.apply(self.lighting.sky(f.movement.tick));
        let tint = [
            C::from_rgb(39, 86, 81),
            C::from_rgb(72, 72, 114),
            C::from_rgb(111, 79, 65),
            C::from_rgb(41, 68, 104),
        ][z];
        p.rect_filled(rect, 10, C::from_rgb(18, 36, 51));
        // 画外的墙也会在窗口边缘投下阴影。保留三格日照投影和门灯的邻域，不遍历整张地图。
        for y in (top as usize).saturating_sub(3)..(top as usize + 12).min(h) {
            for x in (left as usize).saturating_sub(3)..(left as usize + 16).min(w) {
                let r =
                    Rect::from_min_max(at(x as f32, y as f32), at((x + 1) as f32, (y + 1) as f32));
                let wall = self.game.blocked(x, y);
                if wall {
                    light.block(r);
                }
                if !rect.intersects(r) {
                    continue;
                }
                if wall {
                    p.rect_filled(r.shrink(1.4), 4, C::from_rgb(56, 78, 91));
                    p.rect_filled(
                        Rect::from_min_size(r.min + vec2(2., 2.), vec2(unit - 4., unit * 0.55)),
                        4,
                        C::from_rgb(97, 127, 144),
                    );
                    // 石块朝天的一面接收冷色天光，黑夜保留可通行边缘的明暗对比。
                    p.line_segment(
                        [r.left_top() + vec2(5., 3.), r.right_top() + vec2(-5., 3.)],
                        Stroke::new(1.5, C::from_rgb(157, 195, 207)),
                    );
                } else {
                    p.rect_filled(
                        r,
                        0,
                        tint.gamma_multiply(if (x + y) % 2 == 0 { 0.9 } else { 1. }),
                    );
                    p.circle_filled(r.center(), 1., C::from_white_alpha(22));
                    if weather.wet > 0. {
                        p.rect_filled(r, 0, C::from_rgba_unmultiplied(9, 29, 49, (weather.wet * 92.) as u8));
                    }
                }
                // 积雪厚度由世界格坐标决定，滚屏时纹理不会粘在镜头上。
                if weather.frost > 0. {
                    let coverage = 137. + ((x * 17 + y * 53) % 43) as f32;
                    let upper = if wall { Rect::from_min_size(r.min + vec2(2.,2.), vec2(unit-4.,unit*0.55)) } else { r };
                    p.rect_filled(upper, if wall { 4 } else { 0 }, C::from_rgba_unmultiplied(221,236,244,(weather.frost*coverage) as u8));
                }
            }
        }
        // 用角色面向和实际弹体位置产生局部光。发光不改变移动、仇恨和可达性。
        if let Some(hero) = f.movement.members.get(&id(1)) {
            let aim = vec2(hero.heading.sin() as f32, hero.heading.cos() as f32);
            self.lighting
                .lantern(&mut light, px(hero.position), aim, f.movement.tick);
        }
        for s in &f.adventure.projectiles {
            light.lamp(px(s.position), 1.9, [0.50, 2.8, 0.40], None);
        }
        for (k, m) in &f.movement.members {
            if f.adventure.effects.contains_key(k) {
                light.lamp(px(m.position), 1.55, [0.16, 1.55, 0.29], None);
            }
        }
        for &j in self.game.neighbors() {
            let gate = at(if j > z { w as f32 - 1.5 } else { 1.5 }, 4.5);
            light.lamp(gate, 2.55, [0.14, 0.91, 2.1], None);
        }
        for drop in f.progression.as_ref()?.ground.values() {
            light.lamp(px(drop.position), 1.22, [1.5, 0.66, 0.07], None);
        }
        light.paint_stone(&p, sky);
        crate::weather_paint::paint(&p, rect, weather, f.movement.tick, self.seed);
        for &j in self.game.neighbors() {
            let pos = at(if j > z { w as f32 - 1.5 } else { 1.5 }, 4.5);
            p.circle_stroke(pos, unit * 0.4, Stroke::new(2., C::LIGHT_BLUE));
            p.text(
                pos,
                egui::Align2::CENTER_CENTER,
                if j > z { "›" } else { "‹" },
                egui::FontId::proportional(21.),
                C::WHITE,
            );
        }
        for (_, drop) in &f.progression.as_ref()?.ground {
            let q = px(drop.position) + vec2(if drop.grant.item == id(71) { -5. } else { 5. }, 0.);
            p.rect_filled(Rect::from_center_size(q, vec2(9., 10.)), 2, C::GOLD);
        }
        let tint = |hero| if hero {
            C::from_rgb(92, 227, 255)
        } else {
            C::from_rgb(255, 118, 108)
        };
        let radius = unit * 0.32;
        for (hero, position, pose) in self.actors.fallen() {
            actor::draw(&p, px(position), radius, tint(hero), hero, pose);
        }
        for (k, m) in &f.movement.members {
            let pos = px(m.position);
            let hero = *k == id(1);
            let color = tint(hero);
            p.circle_filled(
                pos - vec2(sky.direction[0], sky.direction[2]) * radius * 0.6
                    + vec2(0., radius * 0.25),
                radius,
                C::from_black_alpha(95),
            );
            actor::draw(&p, pos, radius, color, hero, self.actors.pose(k));
            let hp = f.fighters[k].hp as f32
                / if hero {
                    self.recipe.hp
                } else {
                    self.recipe.enemy_hp
                } as f32;
            let origin = pos - vec2(radius * 1.35, radius * 1.85);
            p.rect_filled(
                Rect::from_min_size(origin, vec2(radius * 2.7, 4.)),
                2,
                C::from_black_alpha(130),
            );
            p.rect_filled(
                Rect::from_min_size(origin, vec2(radius * 2.7 * hp, 4.)),
                2,
                color,
            );
            if f.adventure.effects.contains_key(k) {
                p.circle_stroke(pos, radius + 2., Stroke::new(2., C::LIGHT_GREEN));
            }
        }
        for s in &f.adventure.projectiles {
            p.circle_filled(px(s.position), 4., C::YELLOW);
        }
        if response.clicked()
            && let Some(q) = response.interact_pointer_pos()
        {
            let v = (q - rect.min) * (1000. / unit) + vec2(left, top) * 1000.;
            if self
                .game
                .blocked((v.x / 1000.) as usize, (v.y / 1000.) as usize)
            {
                return None;
            }
            return Some(Order::Move(Move::MoveTo([v.x as f64, v.y as f64])));
        }
        None
    }
    pub fn show(&mut self, ui: &mut Ui, i: usize, back: bool) -> bool {
        let t = |k| tr(i, k);
        let mut close = false;
        if back {
            self.exit = !self.exit
        }
        if self.exit {
            self.stop(true);
            design::panel_heading(ui, t("exit"));
            ui.horizontal_wrapped(|ui| {
                if !self.preview && button(ui, t("checkpoint"), true) {
                    close = self.save(None, i)
                }
                if button(ui, t("leave"), false) {
                    close = true
                }
                if button(ui, t("cancel"), false) {
                    self.exit = false;
                    self.stop(false)
                }
            });
            line(ui, &self.notice);
            return close;
        }
        let z = self.game.active();
        let mut order = None;
        let mut transfer = None;
        ui.horizontal_wrapped(|ui| {
            if button(ui, t("exit"), false) {
                self.exit = true
            }
            line(
                ui,
                format!(
                    "{} · {}  {}/{}",
                    if self.preview {
                        t("try").into()
                    } else {
                        format!("v{} #{}", self.version, self.game.generation())
                    },
                    self.recipe.regions[z],
                    self.game.cleared(),
                    self.recipe.regions.len()
                ),
            );
            if button(ui, t(if self.paused { "continue" } else { "pause" }), false) {
                self.stop(!self.paused)
            }
        });
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let f = self.game.frame();
                let p = id(1);
                let e = id(2 + z as u8);
                let pf = &f.fighters[&p];
                let progress = f.progression.as_ref().expect("已验证的冒险");
                let hero = &progress.characters[&p];
                let stacks = f
                    .adventure
                    .effects
                    .get(&e)
                    .and_then(|list| list.first())
                    .map_or(0, |s| s.active.stacks);
                line(
                    ui,
                    format!(
                        "Lv.{}   XP {}   HP {}/{}   {} +{}   {} {}",
                        hero.level,
                        hero.xp,
                        pf.hp,
                        self.recipe.hp,
                        t("attack"),
                        hero.derived.attack,
                        t("point"),
                        f.adventure.points[&p]
                    ),
                );
                line(
                    ui,
                    format!(
                        "{}  HP {}   {} ×{}    {} {}  {}",
                        t("enemy"),
                        f.fighters[&e].hp,
                        t("status"),
                        stacks,
                        t("bag"),
                        hero.slots.iter().flatten().map(|s| s.count).sum::<u32>(),
                        if hero.equipped.contains_key(&GearSlot::Weapon) {
                            t("equip")
                        } else {
                            ""
                        }
                    ),
                );
                order = self.board(ui);
                if pf.hp == 0 {
                    design::panel_heading(ui, t("gameover"));
                    return;
                }
                if self.game.cleared() == self.recipe.regions.len() {
                    design::panel_heading(ui, t("done"))
                }
                line(
                    ui,
                    if self.notice.is_empty() {
                        t("move")
                    } else {
                        &self.notice
                    },
                );
                if self.paused {
                    order = None;
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    for (n, k) in [(90, "attack"), (91, "shot"), (92, "power")] {
                        let skill = id(n);
                        if n != 90 && !f.adventure.learned[&p].contains(&skill) {
                            let available = f.adventure.points[&p] > 0
                                && (n == 91
                                    || (hero.level as u32 >= self.recipe.unlock
                                        && f.adventure.learned[&p].contains(&id(91))));
                            ui.add_enabled_ui(available, |ui| {
                                if button(ui, &format!("{} {}", t("learn"), t(k)), true) {
                                    order = Some(Order::Learn(skill))
                                }
                            });
                        } else if let Some(m) = f.movement.members.get(&e) {
                            let ready = pf
                                .ready_at
                                .get(&skill)
                                .is_none_or(|v| *v <= f.movement.tick + 1);
                            ui.add_enabled_ui(ready, |ui| {
                                if button(ui, t(k), n != 90) {
                                    let a = f.movement.members[&p].position;
                                    let b = m.position;
                                    order = Some(Order::Strike {
                                        skill,
                                        target: e,
                                        heading: (b[0] - a[0]).atan2(b[1] - a[1]),
                                    })
                                }
                            });
                        }
                    }
                    if let Some((&key, drop)) = progress.ground.first_key_value()
                        && button(ui, t("pickup"), true)
                    {
                        let at = f.movement.members[&p].position;
                        if (at[0] - drop.position[0]).hypot(at[1] - drop.position[1]) > 1200. {
                            order = Some(Order::Move(Move::MoveTo(drop.position)))
                        } else {
                            order = Some(Order::Item(Item::Pickup(key)))
                        }
                    }
                    if let Some(stack) = hero.slots.iter().flatten().find(|s| s.item == id(71))
                        && button(ui, t("equip"), false)
                    {
                        order = Some(Order::Item(Item::Equip(stack.id)))
                    }
                    if let Some(stack) = hero.slots.iter().flatten().find(|s| s.item == id(73))
                        && button(ui, t("heal"), false)
                    {
                        order = Some(Order::Item(Item::Use(stack.id)))
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for &dest in self.game.neighbors() {
                        if button(
                            ui,
                            &format!(
                                "{} {}",
                                t(if dest > z { "next" } else { "prev" }),
                                self.recipe.regions[dest]
                            ),
                            true,
                        ) {
                            transfer = Some(dest);
                            order = Some(Order::Move(Move::MoveTo([
                                if dest > z {
                                    self.game.right_exit()
                                } else {
                                    1500.
                                },
                                4500.,
                            ])))
                        }
                    }
                    if !self.preview && button(ui, t("checkpoint"), false) {
                        self.save(None, i);
                    }
                });
            });
        if order.is_some() {
            self.route = transfer;
            self.notice.clear()
        }
        self.advance(order, i);
        // 过区后重读已提交区域；预览和正式游玩共享天气时钟，不向存档写入音频游标。
        let zone = self.game.active();
        let frame = self.game.frame();
        let active = !close && !self.exit && !self.paused && frame.fighters[&id(1)].hp > 0 && ui.input(|i| i.focused);
        self.ambience.update(self.weather.settings(zone), frame.movement.tick, self.seed, zone, false, active);
        if !self.paused {
            ui.ctx().request_repaint_after(Duration::from_millis(15))
        }
        close
    }
}
