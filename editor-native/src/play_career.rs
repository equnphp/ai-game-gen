//! 小队栏沿用作者的主题，按钮只产生意图，所有属性都从已提交会话重读。
use super::*;
use Command::*;
use gameplay::career::{Command, PRICE, Roster};

fn word(i: usize, key: &str) -> &'static str {
    let words = match key {
        "party" => ["Party", "小队", "小隊", "部隊", "부대", "Grupo", "Groupe"],
        "train" => [
            "Talents",
            "技能树",
            "技能樹",
            "スキル",
            "특성",
            "Talentos",
            "Talents",
        ],
        "kit" => [
            "Equipment",
            "装备",
            "裝備",
            "装備",
            "장비",
            "Equipo",
            "Équipement",
        ],
        "return" => ["Back", "返回", "返回", "戻る", "뒤로", "Volver", "Retour"],
        "rally" => ["Rally", "鼓舞", "鼓舞", "鼓舞", "격려", "Ánimo", "Élan"],
        "ward" => ["Ward", "守护", "守護", "守護", "보호", "Escudo", "Bouclier"],
        "cast" => ["Skill", "技能", "技能", "技", "스킬", "Técnica", "Pouvoir"],
        "assault" => [
            "Striker",
            "突击手",
            "突擊手",
            "突撃兵",
            "돌격병",
            "Asalto",
            "Assaut",
        ],
        "guard" => [
            "Protector",
            "守护者",
            "守護者",
            "守護者",
            "수호자",
            "Defensa",
            "Garde",
        ],
        "specialize" => [
            "Switch", "转职", "轉職", "転職", "전직", "Cambiar", "Changer",
        ],
        "points" => [
            "Skill points",
            "技能点",
            "技能點",
            "ポイント",
            "스킬 점수",
            "Puntos",
            "Points",
        ],
        "marks" => [
            "Medals",
            "勋章",
            "勳章",
            "勲章",
            "훈장",
            "Medallas",
            "Médailles",
        ],
        "learn" => [
            "Learn",
            "学习",
            "學習",
            "習得",
            "배우기",
            "Aprender",
            "Apprendre",
        ],
        "known" => [
            "Learned",
            "已学习",
            "已學習",
            "習得済み",
            "습득함",
            "Aprendido",
            "Acquis",
        ],
        "locked" => [
            "In combat",
            "技能生效中",
            "技能生效中",
            "発動中",
            "효과 중",
            "En combate",
            "En combat",
        ],
        "used" => [
            "Active",
            "使用中",
            "使用中",
            "使用中",
            "사용 중",
            "Activo",
            "Actif",
        ],
        "prev" => [
            "Previous tier",
            "先学上阶",
            "先學上階",
            "前提スキル",
            "이전 단계",
            "Nivel previo",
            "Prérequis",
        ],
        "buy" => ["Buy", "购买", "購買", "購入", "구입", "Comprar", "Acheter"],
        "sell" => ["Sell", "出售", "出售", "売却", "판매", "Vender", "Vendre"],
        "equip" => [
            "Equip", "装备", "裝備", "装着", "장착", "Equipar", "Équiper",
        ],
        "off" => [
            "Remove", "卸下", "卸下", "外す", "해제", "Quitar", "Retirer",
        ],
        "iron" => ["Iron blade", "铁刃", "鐵刃", "鉄刃", "철검", "Hoja", "Lame"],
        "steel" => [
            "Steel blade",
            "精钢刃",
            "精鋼刃",
            "鋼刃",
            "강철검",
            "Acero",
            "Acier",
        ],
        "coat" => ["Plate", "重甲", "重甲", "重装", "중갑", "Placas", "Armure"],
        "mesh" => [
            "Light mail",
            "轻甲",
            "輕甲",
            "軽装",
            "경갑",
            "Malla",
            "Cotte",
        ],
        "team" => ["Team", "全队", "全隊", "味方", "아군", "Grupo", "Équipe"],
        "objective" => [
            "Objective",
            "目标",
            "目標",
            "目標",
            "목표",
            "Objetivo",
            "Objectif",
        ],
        "fund" => [
            "First defeat of each guard",
            "每名守卫首次击倒",
            "每名守衛首次擊倒",
            "各敵の初撃破",
            "적마다 첫 처치",
            "Primera baja por rival",
            "Premier KO par garde",
        ],
        _ => return "",
    };
    words[i.min(6)]
}

#[derive(Default)]
pub(super) struct Sheet {
    pub(super) open: bool,
    pub(super) gear: bool,
    pending: Option<Command>,
}
impl Sheet {
    pub(super) fn close(&mut self) -> bool {
        if !self.open {
            return false;
        }
        if self.pending.take().is_none() {
            self.open = false;
        }
        true
    }
}
fn paint(
    ui: &Ui,
    r: Rect,
    id: &str,
    caption: &str,
    primary: bool,
    enabled: bool,
    p: &gameplay::hud::UiProgram,
) -> bool {
    let bg = hud::color(&p.surface);
    let fg = hud::color(&p.ink);
    let accent = hud::color(&p.accent);
    let bright = primary && enabled;
    fill(ui, r, p.corner.min(14), if bright { accent } else { bg });
    ui.painter().rect_stroke(
        r.shrink(0.5),
        p.corner.min(14),
        Stroke::new(
            1.,
            if enabled {
                accent
            } else {
                fg.gamma_multiply(0.3)
            },
        ),
        egui::StrokeKind::Inside,
    );
    center(
        ui,
        r.shrink2(vec2(5., 0.)),
        caption,
        f32::from(p.size).clamp(12., 16.),
        true,
        if bright {
            bg
        } else if enabled {
            fg
        } else {
            fg.gamma_multiply(0.65)
        },
    );
    // 滚动到边缘时，残缺的按钮不能触发购买或转职。
    let clip = r.intersect(ui.clip_rect());
    hit(
        ui,
        r,
        ("party-control", id),
        caption,
        enabled && clip.height() >= 44. && clip.width() >= 44.,
    )
}

fn perk(n: u8, i: usize) -> String {
    let (item, effect) = match n {
        0 => ("iron", "ATK +5"),
        1 => ("steel", "ATK +9"),
        2 => ("coat", "DMG −12%"),
        _ => ("mesh", "DMG −8%  ·  CD −20%"),
    };
    format!("{}   {effect}", word(i, item))
}

impl Panel {
    pub(super) fn career_sheet(&mut self, ui: &mut Ui, a: Rect, i: usize) -> bool {
        if !self.career.open {
            return false;
        }
        let Some(roster) = self.session.roster() else {
            self.career = Sheet::default();
            return false;
        };
        let p = self.interface.draft.definition.clone().unwrap_or_default();
        let fg = hud::color(&p.ink);
        let accent = hud::color(&p.accent);
        fill(ui, a, p.corner, hud::color(&p.surface));
        let bounds = a.shrink(10.);
        let w = (bounds.width() - 12.) / 3.;
        let tab = |k: usize| rect(bounds.left() + (w + 6.) * k as f32, bounds.top(), w, 46.);
        for (k, key) in ["train", "kit", "return"].iter().enumerate() {
            if paint(
                ui,
                tab(k),
                key,
                word(i, key),
                usize::from(self.career.gear) == k,
                true,
                &p,
            ) {
                self.career.pending = None;
                if k == 2 {
                    self.career.open = false;
                    return true;
                }
                self.career.gear = k == 1;
            }
        }
        let content = Rect::from_min_max(bounds.min + vec2(0., 54.), bounds.max);
        let gear = self.career.gear;
        let mut choice = None;
        flow_panel::scroll(ui, content, ("party-sheet", gear), |u| {
            let w = u.available_width();
            let row = |u: &mut Ui, h| u.allocate_space(vec2(w, h)).1;
            let header = format!(
                "XP {}   ·   {} {}   ·   {} {}",
                roster.xp,
                word(i, "points"),
                roster.points(),
                word(i, "marks"),
                roster.marks
            );
            let stat = row(u, 26.);
            text(u, stat, &header, 14., true, accent);
            let hint = format!("{}   +50 XP   +15 {}", word(i, "fund"), word(i, "marks"));
            let line = row(u, 22.);
            text(u, line, &hint, 12., false, fg);
            if gear {
                for n in 0..4u8 {
                    let title = row(u, 31.);
                    text(u, title, &perk(n, i), 15., true, fg);
                    let area = row(u, 48.);
                    let price = PRICE[n as usize];
                    let owned = roster.owns(n);
                    let equipped = roster.wearing(n);
                    let choices = match (owned, equipped) {
                        (false, _) => vec![(Buy(n), format!("{}  ·  {price}", word(i, "buy")))],
                        (true, true) => vec![(Remove(n), word(i, "off").to_owned())],
                        _ => vec![
                            (Equip(n), word(i, "equip").to_owned()),
                            (Sell(n), format!("{}  ·  {}", word(i, "sell"), price / 2)),
                        ],
                    };
                    let part = (area.width() + 6.) / choices.len() as f32;
                    for (k, (cmd, name)) in choices.into_iter().enumerate() {
                        let b = rect(
                            area.left() + k as f32 * part,
                            area.top(),
                            part - 6.,
                            area.height(),
                        );
                        let confirm = self.career.pending == Some(cmd);
                        let title = if confirm {
                            label("再点确认", i)
                        } else {
                            &name
                        };
                        if paint(
                            u,
                            b,
                            &format!("{cmd:?}"),
                            title,
                            k == 0,
                            roster.allows(cmd),
                            &p,
                        ) {
                            if matches!(cmd, Buy(_) | Sell(_)) && !confirm {
                                self.career.pending = Some(cmd);
                            } else {
                                choice = Some(cmd);
                            }
                        }
                    }
                }
            } else {
                for track in 0..2u8 {
                    let title = row(u, 32.);
                    let name = word(i, if track == 0 { "assault" } else { "guard" });
                    let skill = word(i, if track == 0 { "rally" } else { "ward" });
                    text(
                        u,
                        title,
                        &format!("{name}   /   {skill}"),
                        17.,
                        true,
                        accent,
                    );
                    for node in 0..3u8 {
                        let n = track * 3 + node;
                        let cmd = Learn(n);
                        let desc = [
                            "ATK +3",
                            "ATK +10",
                            "ATK +16",
                            "DMG −6%",
                            "DMG −35%",
                            "DMG −50%",
                        ][n as usize];
                        let name = if roster.knows(n) {
                            word(i, "known")
                        } else if node > 0 && !roster.knows(n - 1) {
                            word(i, "prev")
                        } else if node == 2 && roster.xp < 50 {
                            "50 XP"
                        } else if roster.points() == 0 {
                            "0 SP"
                        } else {
                            word(i, "learn")
                        };
                        let name =
                            format!("{}  ·  {} {desc}   /   {name}", node + 1, word(i, "team"));
                        let slot = row(u, 46.);
                        if paint(
                            u,
                            slot,
                            &format!("node-{n}"),
                            &name,
                            false,
                            roster.allows(cmd),
                            &p,
                        ) {
                            choice = Some(cmd);
                        }
                    }
                    let cmd = Specialize(track);
                    let action = if roster.class == Some(track) {
                        word(i, "used")
                    } else if roster.active > 0 {
                        word(i, "locked")
                    } else if !roster.knows(track * 3 + 1) {
                        word(i, "prev")
                    } else {
                        word(i, "specialize")
                    };
                    let slot = row(u, 46.);
                    if paint(
                        u,
                        slot,
                        &format!("career-{track}"),
                        &format!("{action}   ·   {name}"),
                        true,
                        roster.allows(cmd),
                        &p,
                    ) {
                        choice = Some(cmd);
                    }
                }
            }
        });
        if let Some(cmd) = choice {
            self.career.pending = None;
            self.error = self.session.manage(cmd).err();
            self.confirm = None;
        }
        true
    }
    pub(super) fn shortcuts(
        &mut self,
        ui: &Ui,
        ctrl: Rect,
        scene: Rect,
        split: bool,
        roster: &Roster,
        i: usize,
    ) -> bool {
        let p = self.interface.draft.definition.clone().unwrap_or_default();
        let x = if split {
            scene.right() + 8.
        } else {
            ctrl.left() + ctrl.height().min(ctrl.width() * 0.32) + 8.
        };
        let w = (ctrl.right() - x - 8.) / 2.;
        let b = |k: f32| rect(x + 2. + k * (w + 4.), ctrl.bottom() - 47., w, 46.);
        if paint(ui, b(0.), "team", word(i, "party"), false, true, &p) {
            self.pause();
            self.career.open = true;
            self.confirm = None;
            return true;
        }
        if split && ctrl.top() - scene.top() > 54. {
            // 真实小地图和目标只读当前公开位置。敌人不经此通道暴露。
            let h = ctrl.top() - scene.top() - 6.;
            let left = rect(ctrl.left(), scene.top(), scene.left() - ctrl.left() - 8., h);
            let right = rect(x, scene.top(), ctrl.right() - x, h);
            for area in [left, right] {
                fill(ui, area, p.corner, hud::color(&p.surface));
            }
            hud::chart(
                ui,
                left,
                self.session.chart(),
                hud::color(&p.ink),
                hud::color(&p.accent),
            );
            if let (gameplay::Rules::Arena(r), gameplay::Frame::Arena(f)) = self.session.active() {
                let upper = rect(x, scene.top(), right.width(), h * 0.5);
                let lower = upper.translate(vec2(0., h * 0.5));
                center(
                    ui,
                    upper,
                    word(i, "objective"),
                    13.,
                    true,
                    hud::color(&p.ink),
                );
                let line = format!(
                    "{}/{}   ·   XP {}",
                    (f.stage + 1).min(r.checkpoints.len()),
                    r.checkpoints.len(),
                    roster.xp
                );
                center(
                    ui,
                    lower.shrink2(vec2(4., 0.)),
                    &line,
                    13.,
                    true,
                    hud::color(&p.accent),
                );
            }
        }
        let spell = match roster.class {
            Some(0) => "rally",
            Some(_) => "ward",
            None => "cast",
        };
        let cooldown = roster.cooldown;
        let title = if cooldown > 0 {
            format!("{:.1}s", f32::from(cooldown) / 60.)
        } else {
            word(i, spell).to_owned()
        };
        if paint(ui, b(1.), "spell", &title, true, roster.allows(Cast), &p) {
            self.confirm = None;
            self.error = self.session.manage(Cast).err();
        }
        if cooldown != 0 {
            let area = b(1.).shrink(5.);
            let ratio = 1. - f32::from(cooldown) / if roster.wearing(3) { 240. } else { 300. };
            fill(
                ui,
                rect(
                    area.left(),
                    area.bottom() - 3.,
                    area.width() * ratio.clamp(0., 1.),
                    3.,
                ),
                2,
                hud::color(&p.accent),
            );
        }
        false
    }
}
