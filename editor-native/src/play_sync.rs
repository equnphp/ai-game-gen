//! 同作品的横版跳跃合作模式。只把赛道数值和操作意图发送给队伍服务。
//! 世界帧不能写入单人存档，客户端只在连续两个已确认帧之间做显示插值。
use super::*;
use gameplay::{Rules, platform};
type Profile = [i32; 8];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Actor {
    id: String,
    x: i32,
    y: i32,
    online: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    ok: bool,
    game: String,
    id: String,
    me: String,
    room: String,
    lease: String,
    seq: u32,
    levels: Vec<Profile>,
    level: usize,
    routes: Vec<Vec<u16>>,
    choosing: bool,
    tick: u32,
    letters: u16,
    won: bool,
    players: Vec<Actor>,
}

pub(super) struct Relay {
    rules: Vec<platform::Rules>,
    levels: Vec<Profile>,
    routes: Vec<Vec<u16>>,
    encounters: Vec<gameplay::encounter::Encounter>,
    choice: u8,
    quitting: bool,
    current: Option<Snapshot>,
    previous: Option<Snapshot>,
    received: Instant,
    due: Instant,
    axis: i32,
    jump: bool,
}
fn nonce(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
impl Relay {
    pub(super) fn course(spec: &Spec) -> Option<Self> {
        let mut levels = Vec::new();
        let mut rules = Vec::new();
        for level in spec.levels() {
            if level.genre != 5 || level.effective_view() != gameplay::View::Side {
                return None;
            }
            let Rules::Story(story) = level.single_rules().ok()? else {
                return None;
            };
            let Rules::Platform(r) = story.scenes.into_iter().next()?.rules else {
                return None;
            };
            let gap = r.blocks.get(1)?.min[0] - r.blocks.first()?.max[0];
            levels.push([
                i32::from(level.length),
                i32::from(level.seed % 3),
                gap,
                i32::from(r.respawn_index),
                r.jump,
                i32::from(r.pickups),
                i32::from(r.pendulums),
                i32::from(r.buffer),
            ]);
            rules.push(r);
        }
        let encounters = spec.parameters.encounters.clone().unwrap_or_default();
        let mut routes = vec![Vec::new(); levels.len()];
        for e in &encounters {
            *routes.get_mut(usize::from(e.chapter).checked_sub(1)?)? =
                e.choices.iter().map(|c| c.to).collect();
        }
        Some(Self {
            routes,
            encounters,
            choice: 0,
            quitting: false,
            rules,
            levels,
            current: None,
            previous: None,
            received: Instant::now(),
            due: Instant::now(),
            axis: 0,
            jump: false,
        })
    }
    pub(super) fn active(&self) -> bool {
        self.current.is_some()
    }
    // 只撤销未发出的操作。网络层仍持有原请求，必须先按原号对账。
    pub(super) fn discard_input(&mut self) {
        self.axis = 0;
        self.jump = false;
        self.choice = 0;
        self.previous = None;
    }
    pub(super) fn finished(&self) -> bool {
        self.current.as_ref().is_none_or(|f| f.won)
    }
    pub(super) fn close(&mut self) {
        self.current = None;
        self.discard_input();
        self.quitting = false;
    }
    pub(super) fn accept(&mut self, raw: &str, c: &Call, game: &str, view: &View) -> bool {
        if raw.len() > 8192 {
            return false;
        }
        let Ok(frame) = serde_json::from_str::<Snapshot>(raw) else {
            return false;
        };
        if !frame.ok
            || frame.game != game
            || frame.id != c.id
            || frame.me != view.me
            || !nonce(&frame.room)
            || !nonce(&frame.lease)
            || frame.levels != self.levels
            || frame.level >= self.levels.len()
            || frame.players.len() < 2
            || frame.players.len() > MAX_LIVE_PLAYERS
            || frame.seq > MAX_LIVE_SEQ
            || frame.players.len() != view.party.len()
            || frame.tick > 2_000_000_000
            || frame.players.iter().zip(&view.party).any(|(p, id)| {
                &p.id != id || !(-32_000..=64_000).contains(&p.x) || !(-2400..=4000).contains(&p.y)
            })
        {
            return false;
        }
        let rule = &self.rules[frame.level];
        let mask = (1u16 << rule.pickups) - 1;
        if frame.routes != self.routes
            || frame.choosing
                && (frame.won || frame.letters != mask || self.routes[frame.level].is_empty())
            || frame.letters > mask
            || frame.won && (frame.letters != mask || frame.level + 1 != self.levels.len())
        {
            return false;
        }
        if c.op == "world_enter" {
            if frame.seq != 0 || self.active() {
                return false;
            }
        } else {
            let Some(prev) = self.current.as_ref() else {
                return false;
            };
            // 同一关、同一逻辑步只有在线状态可变化；最后的出口选择允许同一步结算。
            let same_step = frame.level == prev.level && frame.tick == prev.tick;
            let finish_choice = prev.choosing && frame.won && !frame.choosing;
            if c.op != "world_step"
                || prev.won
                || (same_step
                    && (frame.letters != prev.letters
                        || ((frame.won != prev.won || frame.choosing != prev.choosing) && !finish_choice)
                        || frame.players.iter().zip(&prev.players).any(|(p, q)| p.x != q.x || p.y != q.y)))
                || frame.room != prev.room
                || frame.lease != prev.lease
                || prev.seq.checked_add(1) != Some(frame.seq)
                || frame.level < prev.level
                || frame.level > prev.level + 1
                    && !self.routes[prev.level].contains(&(frame.level as u16 + 1))
                || prev.choosing && frame.level == prev.level && !frame.choosing && !frame.won
                || frame.level == prev.level
                    && (frame.tick < prev.tick || frame.letters & prev.letters != prev.letters)
            {
                return false;
            }
        }
        // 等待队友期间不可缓存旧动作，尤其不能在恢复后的第一个固定步补跳。
        if frame.players.iter().any(|p| !p.online) {
            self.discard_input();
        }
        if frame.choosing
            || frame.won
            || self
                .current
                .as_ref()
                .is_some_and(|p| p.level != frame.level)
        {
            self.axis = 0;
            self.jump = false;
            if !frame.choosing {
                self.choice = 0;
            }
        }
        self.previous = self
            .current
            .take()
            .filter(|p| {
                p.level == frame.level
                    && frame.tick - p.tick <= 15
                    && p.players.iter().chain(&frame.players).all(|actor| actor.online)
            });
        self.current = Some(frame);
        self.received = Instant::now();
        true
    }
    pub(super) fn next(&mut self, game: &str) -> Call {
        let id = Uuid::new_v4().simple().to_string();
        let (op, mut value) = if let Some(f) = &self.current {
            (
                "world_step",
                serde_json::json!({"room":f.room,"lease":f.lease,"seq":f.seq.checked_add(1).filter(|seq| *seq <= MAX_LIVE_SEQ).unwrap_or(MAX_LIVE_SEQ),
                "level":f.level,"choice":std::mem::take(&mut self.choice),"axis":std::mem::take(&mut self.axis),"jump":std::mem::take(&mut self.jump)}),
            )
        } else {
            (
                "world_enter",
                serde_json::json!({"levels":self.levels,"routes":self.routes}),
            )
        };
        value["op"] = op.into();
        value["game"] = game.into();
        value["id"] = id.clone().into();
        self.due = Instant::now() + Duration::from_millis(100);
        Call {
            id,
            body: value.to_string(),
            op,
        }
    }
    fn field(&self, ui: &Ui, area: Rect) {
        let Some(f) = &self.current else { return };
        let rules = &self.rules[f.level];
        let board = ui.painter().with_clip_rect(area);
        board.rect_filled(area, 10., Color32::from_rgb(221, 237, 250));
        let k = (area.width() / 12_000.).min(area.height() / 5900.);
        let alpha = (self.received.elapsed().as_secs_f32() / 0.10).min(1.);
        let interpolate = |i: usize| {
            let p = &f.players[i];
            let q = self.previous.as_ref().map_or(p, |prev| &prev.players[i]);
            let xy = |p: &Actor| vec2(p.x as f32, p.y as f32);
            if (p.x - q.x).abs() > 1800 {
                xy(p)
            } else {
                xy(q) * (1. - alpha) + xy(p) * alpha
            }
        };
        let me = f
            .players
            .iter()
            .position(|p| p.id == f.me)
            .expect("verified party");
        let center_x = interpolate(me).x.max(3300.);
        let point = |x: f32, y: f32| area.center() + vec2((x - center_x) * k, (1100. - y) * k);
        let tick = self.previous.as_ref().map_or(f.tick, |p| {
            p.tick + ((f.tick - p.tick) as f32 * alpha) as u32
        });
        for (j, block) in rules.blocks.iter().enumerate() {
            let start = block.origin(tick);
            let x = start[0] as f32;
            let y = (start[1] + block.max[1] - block.min[1]) as f32;
            let width = (block.max[0] - block.min[0]) as f32;
            let left = point(x, y);
            let slab = Rect::from_min_size(left, vec2(width * k, 480. * k));
            let finish = j + 1 == rules.blocks.len();
            board.rect_filled(slab, 3., if finish { GREEN } else { INK });
            if finish || j > 0 && j == usize::from(rules.respawn_index) {
                board.line_segment([left, left - vec2(0., 29.)], Stroke::new(1.5, INK));
                board.rect_filled(
                    rect(left.x, left.y - 29., 15., 9.),
                    1.,
                    if finish { GREEN } else { BLUE },
                );
            }
            if j > 0 && j <= usize::from(rules.pickups) && f.letters & (1 << (j - 1)) == 0 {
                board.circle_filled(
                    point(x + width / 2., y + 780.),
                    5.5,
                    Color32::from_rgb(237, 160, 23),
                );
            }
        }
        for j in 1..=usize::from(rules.pendulums) {
            let (a, b) = platform::swing::pose(rules, j, tick);
            let at = |v: [i32; 3]| point(v[0] as f32, v[1] as f32);
            board.line_segment([at(a), at(b)], Stroke::new(1.6, MUTED));
            board.circle_filled(at(b), 185. * k, Color32::from_rgb(180, 59, 68));
        }
        for (idx, p) in f.players.iter().enumerate() {
            let q = interpolate(idx);
            let foot = point(q.x, q.y);
            let ink = if !p.online {
                MUTED
            } else if idx == me {
                BLUE
            } else {
                GREEN
            };
            let x = foot.x.clamp(area.left() + 10., area.right() - 10.);
            let y = foot.y.clamp(area.top() + 30., area.bottom() - 5.);
            board.rect_filled(rect(x - 5., y - 12., 10., 12.), 2., ink);
            board.circle_filled(pos2(x, y - 16.), 5., ink);
            let suffix = if foot.x < area.left() {
                " ←"
            } else if foot.x > area.right() {
                " →"
            } else {
                ""
            };
            board.text(
                pos2(x, y - 24. - 17. * (idx % 3) as f32),
                egui::Align2::CENTER_BOTTOM,
                format!("{}{}", p.id, suffix),
                font(12., false),
                ink,
            );
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, i: usize, busy: bool, aligning: bool) -> Option<&'static str> {
        let frame = self.current.as_ref()?;
        let a = ui.max_rect().shrink(12.);
        let online = frame.players.iter().filter(|p| p.online).count();
        let ready = !aligning && online == frame.players.len();
        let status = if frame.won {
            "complete"
        } else if !ready {
            "waiting"
        } else {
            "goal"
        };
        let label = format!(
            "{} · {}/{} · {}/{}",
            tr(i, status),
            frame.level + 1,
            self.levels.len(),
            online,
            frame.players.len()
        );
        text(
            ui,
            rect(a.left(), a.top(), a.width() - 95., 44.),
            &label,
            14.,
            true,
            INK,
        );
        if button(
            ui,
            rect(a.right() - 88., a.top(), 88., 44.),
            "live-back",
            gameplay::flow_copy::tr(i, "back"),
            false,
            true,
        ) {
            self.quitting = true;
            self.jump = false;
            self.axis = 0;
            self.choice = 0;
        }
        if self.quitting && !busy && self.choice == 0 && !self.jump && self.axis == 0 {
            return Some("close");
        }
        if frame.choosing {
            let encounter = self
                .encounters
                .iter()
                .find(|e| usize::from(e.chapter) == frame.level + 1)?;
            let body = rect(
                a.left(),
                a.top() + 55.,
                a.width(),
                (a.height() - 60.).max(1.),
            );
            let mut col = ui.new_child(
                UiBuilder::new()
                    .max_rect(body)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            egui::ScrollArea::vertical().show(&mut col, |u| {
                timeline::paragraph(
                    u,
                    &format!("{} · {}", encounter.speaker, encounter.line),
                    16.,
                    INK,
                );
                let leader = frame.players[0].id == frame.me;
                for (j, c) in encounter.choices.iter().enumerate() {
                    if row(
                        u,
                        if j == 0 { "route-a" } else { "route-b" },
                        &c.label,
                        j == 0,
                        leader && ready && self.choice == 0 && !self.quitting,
                    ) {
                        self.choice = j as u8 + 1;
                    }
                }
                if !leader {
                    timeline::paragraph(
                        u,
                        &format!("{} · {}", tr(i, "waiting"), frame.players[0].id),
                        14.,
                        MUTED,
                    );
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(50));
            return (!busy && (self.choice != 0 || Instant::now() >= self.due))
                .then_some("world_step");
        }
        let info = format!(
            "{}  {}/{}    {}",
            tr(i, "collected"),
            frame.letters.count_ones(),
            self.rules[frame.level].pickups,
            frame
                .players
                .iter()
                .filter(|p| p.online)
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        );
        text(
            ui,
            rect(a.left(), a.top() + 44., a.width(), 30.),
            &info,
            13.,
            false,
            LINK,
        );
        let area = rect(
            a.left(),
            a.top() + 76.,
            a.width(),
            (a.height() - 137.).max(10.),
        );
        if area.width() > 40. && area.height() > 40. {
            self.field(ui, area)
        }
        let w = (a.width() - 16.) / 3.;
        // 第二触点不挤占主触点。方向键按住生效，跳跃按下沿锁存到下一次发包。
        let enabled = ready && !frame.won && !self.quitting;
        let mut axis = 0;
        for (j, key) in ["left", "jump", "right"].into_iter().enumerate() {
            let r = rect(a.left() + j as f32 * (w + 8.), a.bottom() - 53., w, 53.);
            let click = button(ui, r, key, tr(i, key), j == 1, enabled);
            let down = ui.input(|input| {
                input.pointer.primary_down()
                    && input.pointer.interact_pos().is_some_and(|p| r.contains(p))
            });
            let tap=ui.input(|input|input.events.iter().any(|e|matches!(e,egui::Event::Touch{phase:egui::TouchPhase::Start,pos,..} if r.contains(*pos))));
            if enabled && j == 1 {
                self.jump |= tap
                    || (click
                        && !ui.input(|inp| {
                            inp.events
                                .iter()
                                .any(|e| matches!(e, egui::Event::Touch { .. }))
                        }));
            } else if enabled && (down || click || tap) {
                axis = j as i32 - 1;
            }
        }
        // 短点按可能完全落在两次确认帧之间。至少发一次方向，发包后清零，按住才续期。
        if axis != 0 {
            self.axis = axis;
        }
        if !frame.won {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
            if !busy && self.due <= Instant::now() {
                return Some("world_step");
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gameplay_rules_and_party_boundaries_match_live_frames() {
        let spec=gameplay::blueprint::parse(r#"{"title":"桥","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2,"parameters":{"pickups":1,"platformGap":400,"jumpSpeed":190}}"#).unwrap();
        let mut r = Relay::course(&spec).unwrap();
        assert_eq!(r.levels[0], [2, 1, 400, 0, 190, 1, 0, 6]);
        let view=View::read(r#"{"ok":true,"game":"g","id":"x","me":"a","party":["a","b"],"friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]}"#,"g","x",None).unwrap();
        let c = r.next("g");
        assert!(!c.body.contains("桥"));
        let mut frame = serde_json::json!({"ok":true,"id":c.id,"game":"g","room":"a".repeat(32),"lease":"b".repeat(32),"me":"a","seq":0,"levels":r.levels,"routes":[[]],"choosing":false,"level":0,"letters":0,"tick":0,"won":false,"players":[
            {"id":"a","x":600,"y":0,"online":true},{"id":"b","x":600,"y":0,"online":true}
        ]});
        assert!(r.accept(&frame.to_string(), &c, "g", &view));
        r.axis = 1;
        r.jump = true;
        let next = r.next("g");
        let input: serde_json::Value = serde_json::from_str(&next.body).unwrap();
        assert_eq!(input["axis"], 1);
        assert_eq!(input["jump"], true);
        assert_eq!(r.axis, 0);
        assert!(!r.jump);
        frame["id"] = next.id.clone().into();
        assert!(!r.accept(&frame.to_string(), &next, "g", &view));
        frame["seq"] = (MAX_LIVE_SEQ + 1).into();
        assert!(!r.accept(&frame.to_string(), &next, "g", &view));
        assert_eq!(r.current.as_ref().unwrap().seq, 0);
        frame["seq"] = 1.into();
        frame["players"][1]["id"] = "outside".into();
        assert!(!r.accept(&frame.to_string(), &next, "g", &view));
        frame["players"][1]["id"] = "b".into();
        frame["players"][1]["x"] = 610.into();
        assert!(!r.accept(&frame.to_string(), &next, "g", &view));
        frame["players"][1]["x"] = 600.into();
        frame["won"] = true.into();
        assert!(!r.accept(&frame.to_string(), &next, "g", &view));
        frame["letters"] = 1.into();
        // 同一步变更已收集物或坐标不构成可接受的权威推进。
        assert!(!r.accept(&frame.to_string(), &next, "g", &view));
        frame["tick"] = 15.into();
        assert!(r.accept(&frame.to_string(), &next, "g", &view));
    }

    #[test]
    fn lost_receipt_preserves_original_call_and_reconnect_discards_local_intents() {
        let spec = gameplay::blueprint::parse(
            r#"{"title":"桥","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2}"#,
        ).unwrap();
        let mut r = Relay::course(&spec).unwrap();
        let view = View::read(
            r#"{"ok":true,"game":"g","id":"x","me":"a","party":["a","b"],"friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]}"#,
            "g", "x", None,
        ).unwrap();
        let join = r.next("g");
        let mut f = serde_json::json!({
            "ok":true,"id":join.id,"game":"g","room":"a".repeat(32),"lease":"b".repeat(32),
            "me":"a","seq":0,"levels":r.levels,"routes":[[]],"choosing":false,
            "level":0,"letters":0,"tick":0,"won":false,
            "players":[{"id":"a","x":600,"y":0,"online":true},{"id":"b","x":600,"y":0,"online":true}]
        });
        assert!(r.accept(&f.to_string(), &join, "g", &view));
        r.axis = 1;
        let pending = r.next("g");
        let original = pending.body.clone();
        r.jump = true;
        r.axis = -1;
        r.choice = 2;
        let mut online = Online::base("g".into(), Some(r));
        online.unknown(pending);
        assert!(online.aligning);
        let replay = online.uncertain.take().unwrap();
        assert_eq!(replay.body, original);
        let r = online.relay.as_mut().unwrap();
        assert_eq!((r.jump, r.axis, r.choice), (false, 0, 0));
        f["id"] = replay.id.clone().into();
        f["seq"] = 1.into();
        f["tick"] = 105.into();
        assert!(r.accept(&f.to_string(), &replay, "g", &view));
        assert!(r.previous.is_none());
        assert_eq!(online.next_probe(replay.op), Some("world_step"));
        assert!(online.aligning);
        let r = online.relay.as_mut().unwrap();
        let probe = r.next("g");
        let body: serde_json::Value = serde_json::from_str(&probe.body).unwrap();
        assert_eq!(body["seq"], 2);
        assert_eq!(body["axis"], 0);
        assert_eq!(body["choice"], 0);
        assert_eq!(body["jump"], false);
        f["id"] = probe.id.clone().into();
        f["seq"] = 2.into();
        f["players"][1]["online"] = false.into();
        assert!(r.accept(&f.to_string(), &probe, "g", &view));
        assert!(r.previous.is_none());
        online.retries = 0;
        online.sent_at = Instant::now();
        assert_eq!(online.next_probe(probe.op), None);
        assert!(!online.aligning);
    }
}
