//! 手机对话里的玩法候选、采用与读档。预览只使用内存中的会话，采用后从正式版本重新开局。
use super::*;
use crate::gameplay::{
    self, Pad, Session,
    blueprint::{self, Spec},
    control_copy::label,
};
use crate::motion_snapshot::play_book::{Book, Edition};
use gameplay::{arena::walk::Walk, tap_jump::Flight};
use std::time::{Duration, Instant};
#[path = "play_delta.rs"]
mod delta;
#[path = "playfield.rs"]
mod field;
type Result<T> = std::result::Result<T, &'static str>;
const STALE: &str = "PLAY_SCOPE_CHANGED";
const MARK: &str = "。试玩基线 v";
const PRIOR: &str = "。当前设置为";
fn bind_prompt(text: &str, prior: Option<&Spec>, version: u64, camera: &str) -> String {
    // 暂不发送会将完整确认正文交还草稿。再次确认时重新绑定，避免旧配置无限嵌套。
    let clean = text
        .rsplit_once(MARK)
        .filter(|(_, v)| v.parse::<u64>().is_ok())
        .map_or(text, |(body, _)| {
            body.rsplit_once(PRIOR).map_or(body, |v| v.0)
        });
    let settings = prior
        .map(Spec::describe)
        .unwrap_or_else(|| camera.to_string());
    format!("{clean}{PRIOR}{settings}{MARK}{version}")
}
#[derive(Clone)]
struct Candidate {
    project: Uuid,
    branch: String,
    source: String,
    base: u64,
    comparison: Option<delta::Resolved>,
    proposal: Uuid,
    spec: Spec,
}
#[derive(Default)]
pub(super) struct State {
    cache: Option<(Uuid, String, Option<Edition>)>,
    candidate: Option<Candidate>,
    panel: Option<Panel>,
    error: Option<&'static str>,
}
impl State {
    pub(super) fn back(&mut self) -> bool {
        if let Some(panel) = &mut self.panel {
            if panel.leave() {
                self.panel = None
            }
            return true;
        }
        false
    }
    pub(super) fn discard_preview(&mut self) {
        self.candidate = None
    }
}
impl Editor {
    fn play_book(&self, id: Uuid) -> Result<Book> {
        if self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            != Some(id)
        {
            return Err(STALE);
        }
        let dir = self.projects_root.parent().ok_or(STALE)?.join("gameplay");
        std::fs::create_dir_all(&dir).map_err(|_| "PLAY_STORE")?;
        Book::open(&dir, id, self.view.branch_id.as_deref().ok_or(STALE)?)
    }
    pub(super) fn bind_play_request(&self, id: Uuid, text: String) -> String {
        if !blueprint::requested(&text) {
            return text;
        }
        let Ok(book) = self.play_book(id) else {
            return text;
        };
        let latest = self.phone.playroom.candidate.as_ref().filter(|p| {
            p.project == id
                && self.view.branch_id.as_deref() == Some(p.branch.as_str())
                && self
                    .view
                    .range_context
                    .as_ref()
                    .is_some_and(|(v, _)| v == &p.source)
                && book.current().map_or(0, |e| e.version) == p.base
        });
        let prior = latest
            .map(|p| &p.spec)
            .or_else(|| book.current().map(|e| &e.spec));
        let camera = if self.view.isometric {
            "2.5D Isometric"
        } else if self.view.documents.iter().any(|d| d["kind"] == "scene3d") {
            "3D Spatial"
        } else {
            "2D"
        };
        bind_prompt(
            &text,
            prior,
            book.current().map_or(0, |e| e.version),
            camera,
        )
    }
    pub(in crate::window) fn receive_play(
        &mut self,
        proposal: Uuid,
        user: &str,
        answer: &str,
        revision: blueprint::ReceiptSchema,
        branch: Option<&str>,
        source: Option<&str>,
    ) -> Result<String> {
        self.phone.playroom.candidate = None;
        let project = self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(STALE)?;
        let branch = branch
            .filter(|s| Some(*s) == self.view.branch_id.as_deref())
            .ok_or(STALE)?
            .to_owned();
        let source = source
            .filter(|s| {
                self.view
                    .range_context
                    .as_ref()
                    .is_some_and(|(v, _)| v == s)
            })
            .ok_or(STALE)?
            .to_owned();
        let spec = blueprint::parse_receipt(answer, revision)?;
        spec.game(project, proposal)?.start(Uuid::new_v4())?;
        let book = self.play_book(project)?;
        let base = user
            .rsplit_once(MARK)
            .map(|(_, v)| v.parse::<u64>().map_err(|_| STALE))
            .transpose()?
            .unwrap_or(0);
        let adopted = book
            .current()
            .is_some_and(|e| e.proposal == proposal && e.spec == spec && e.source == source);
        if !adopted && book.current().map_or(0, |h| h.version) != base {
            return Err(STALE);
        }
        let lang = self.map_copy.locale();
        let msg = format!(
            "{} · {} · {}",
            spec.title,
            gameplay::genre::label(spec.genre, lang),
            label(if adopted { "已采用" } else { "试玩候选" }, lang)
        );
        if !adopted {
            let comparison = book
                .current()
                .map(|e| delta::Resolved::new(&e.spec, &spec))
                .transpose()?;
            self.phone.playroom.candidate = Some(Candidate {
                comparison,
                project,
                branch,
                source,
                base,
                proposal,
                spec,
            })
        }
        self.phone.playroom.error = None;
        self.phone.playroom.cache = None;
        Ok(msg)
    }
    // 工程修订和本机采用簿分别计数。只显示已读出的当前工程、分支版本。
    pub(super) fn play_versions(&self) -> Option<String> {
        let (id, branch, edition) = self.phone.playroom.cache.as_ref()?;
        if self.view.branch_id.as_ref() != Some(branch)
            || self.view.project_id.as_deref()?.parse::<Uuid>().ok()? != *id
        {
            return None;
        }
        Some(delta::versions(
            self.map_copy.locale(),
            &self.view.head,
            edition.as_ref()?.version,
        ))
    }
    pub(super) fn play_card(&mut self, ui: &mut Ui, id: Uuid) {
        let Some(branch) = self.view.branch_id.as_ref() else {
            return;
        };
        if self
            .phone
            .playroom
            .cache
            .as_ref()
            .is_none_or(|(p, b, _)| *p != id || b != branch)
        {
            match self.play_book(id) {
                Ok(book) => {
                    self.phone.playroom.cache = Some((id, branch.clone(), book.current().cloned()));
                    if book.current().is_some() {
                        ui.ctx().request_repaint()
                    }
                }
                Err(e) => {
                    self.phone.playroom.error = Some(e);
                    self.phone.playroom.cache = Some((id, branch.clone(), None))
                }
            }
        }
        let i = self.map_copy.locale();
        let idle =
            !self.busy && self.opencode_pending.is_none() && self.opencode_unconfirmed.is_none();
        let mut open = None;
        if let Some(c) = self
            .phone
            .playroom
            .candidate
            .as_ref()
            .filter(|p| p.project == id && p.branch == *branch)
        {
            if let (Some((_, _, Some(saved))), Some(values)) =
                (&self.phone.playroom.cache, &c.comparison)
                && saved.version == c.base
            {
                timeline::paragraph(ui, &delta::summary(saved, &c.spec, values, i), 13., MUTED);
            }
            if timeline::button_row(
                ui,
                "test-candidate",
                &format!("{} · {}", label("试玩候选", i), c.spec.title),
                true,
                idle,
            ) {
                open = Some(Some(c.clone()))
            }
        }
        if let Some((_, _, Some(e))) = &self.phone.playroom.cache {
            if timeline::button_row(
                ui,
                "play-saved",
                &format!("{} · {} v{}", label("恢复进度", i), e.spec.title, e.version),
                false,
                idle,
            ) {
                open = Some(None)
            }
        }
        if let Some(err) = self.phone.playroom.error {
            timeline::paragraph(ui, &format!("{} · {err}", label("暂不可用", i)), 13., AMBER)
        }
        if let Some(preview) = open {
            match self
                .play_book(id)
                .and_then(|book| Panel::new(book, preview))
            {
                Ok(p) => {
                    self.phone.playroom.panel = Some(p);
                    self.phone.playroom.error = None;
                    ui.ctx().request_repaint()
                }
                Err(e) => self.phone.playroom.error = Some(e),
            }
        }
    }
    pub(in crate::window) fn show_playroom(&mut self, ui: &mut Ui) -> bool {
        let play = &mut self.phone.playroom;
        let Some(panel) = &mut play.panel else {
            return false;
        };
        let valid = panel.preview.as_ref().is_none_or(|p| {
            self.view
                .range_context
                .as_ref()
                .is_some_and(|v| v.0 == p.source)
                && self.view.branch_id.as_deref() == Some(p.branch.as_str())
                && self
                    .view
                    .project_id
                    .as_deref()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    == Some(p.project)
        });
        let preview = panel.preview.is_some();
        let leave = panel.draw(
            ui,
            self.map_copy.locale(),
            valid && !self.view.read_only && !self.busy,
        );
        if preview && panel.preview.is_none() {
            play.cache = None;
            play.candidate = None
        }
        if leave {
            play.panel = None;
            ui.ctx().request_repaint()
        }
        true
    }
}
struct Panel {
    book: Book,
    preview: Option<Candidate>,
    spec: Spec,
    session: Session,
    running: bool,
    clock: Instant,
    acc: f32,
    edge: Option<usize>,
    touch: HashMap<u64, Pos2>,
    confirm: Option<(&'static str, Instant)>,
    error: Option<&'static str>,
    saved: u32,
    played: bool,
    selection: Option<gameplay::board_pick::Selection>,
    walk: Option<Walk>,
    flight: Option<Flight>,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dialogue_rebinds_once_and_honors_message_limit() {
        let mut spec = Spec {
            title: "远方".into(),
            genre: 1,
            seed: 42,
            difficulty: 2,
            length: 3,
            view: gameplay::View::Isometric,
            parameters: Default::default(),
        };
        spec.parameters.batch_minutes = Some(27);
        let input = "调整玩法：只将时间改为二十分钟";
        let prompt = bind_prompt(input, Some(&spec), 4, "2D");
        assert!(prompt.contains("batchMinutes=27"));
        assert_eq!(prompt, bind_prompt(&prompt, Some(&spec), 4, "2D"));
        let updated = bind_prompt(&prompt, None, 0, "2D");
        assert!(!updated.contains("远方"));
        assert!(updated.ends_with("v0"));
        assert!(crate::project_dialogue::production::requested(&prompt));
        assert!(prompt.len() + blueprint::TASK.len() + 3 <= 4096);
    }
}
impl Panel {
    fn new(book: Book, preview: Option<Candidate>) -> Result<Self> {
        let (spec, session) = if let Some(p) = &preview {
            (
                {
                    // 读卡到点击之间也可能有新的采用回执，过期对比不得进入试玩。
                    if book.current().map_or(0, |e| e.version) != p.base {
                        return Err(STALE);
                    }
                    p.spec.clone()
                },
                p.spec.game(p.project, p.proposal)?.start(Uuid::new_v4())?,
            )
        } else {
            (book.current().ok_or(STALE)?.spec.clone(), book.resume()?)
        };
        let saved = session.cursor().sequence;
        Ok(Self {
            book,
            preview,
            spec,
            session,
            running: false,
            clock: Instant::now(),
            acc: 0.,
            edge: None,
            touch: HashMap::new(),
            confirm: None,
            error: None,
            saved,
            played: false,
            selection: None,
            walk: None,
            flight: None,
        })
    }
    fn pause(&mut self) {
        self.running = false;
        self.acc = 0.;
        self.edge = None;
        self.walk = None;
        self.flight = None;
        self.touch.clear()
    }
    fn twice(&mut self, k: &'static str) -> bool {
        if self
            .confirm
            .is_some_and(|(key, t)| k == key && t.elapsed().as_secs() < 5)
        {
            self.confirm = None;
            return true;
        }
        self.confirm = Some((k, Instant::now()));
        false
    }
    fn dirty(&self) -> bool {
        self.preview.is_none() && self.saved != self.session.cursor().sequence
    }
    fn leave(&mut self) -> bool {
        self.pause();
        !self.dirty() || self.twice("退出试玩")
    }
    fn restart(&mut self) -> Result<()> {
        self.session = match &self.preview {
            Some(p) => p.spec.game(p.project, p.proposal)?.start(Uuid::new_v4())?,
            None => self.book.restart()?,
        };
        self.played = false;
        self.selection = None;
        self.saved = u32::MAX;
        self.error = None;
        Ok(())
    }
    fn save(&mut self) -> Result<()> {
        self.pause();
        if let Some(c) = self.preview.clone() {
            if !self.played || !self.twice("采用玩法") {
                return Ok(());
            }
            self.book.adopt(c.base, &c.source, c.proposal, c.spec)?;
            self.session = self.book.resume()?;
            self.selection = None;
            self.preview = None;
        } else {
            self.book.checkpoint(&self.session)?
        }
        self.saved = self.session.cursor().sequence;
        self.error = None;
        Ok(())
    }
    // AI 回合和空转帧不算用户试玩，拒绝只靠流逝时间解锁采用。
    fn input_step(&mut self, p: Pad) -> Result<()> {
        let manual =
            p.press.is_some() || p.held.iter().any(|v| *v) || p.axis != [0; 2] || p.other != [0; 2];
        let available = !self.session.turn_based() || !self.session.commands().is_empty();
        let jump = Flight::next(&mut self.flight, &self.session, manual);
        let pos = |session: &Session, walk: &Option<Walk>| match (session.active().1, walk) {
            (gameplay::Frame::Arena(v), Some(w)) => Some(w.from(v)),
            _ => None,
        };
        let before = pos(&self.session, &self.walk);
        let changed = Walk::control(&mut self.walk, &mut self.session, jump.unwrap_or(p))?;
        // 被队友占住时空等也会推进时钟，只有实际位移才计为自动行走。
        let moved = before
            .zip(pos(&self.session, &self.walk))
            .is_some_and(|(a, b)| a != b);
        self.played |= (manual || moved || jump.is_some()) && available && changed;
        Ok(())
    }
    fn advance(&mut self, pad: Pad) {
        let dt = self.clock.elapsed().as_secs_f32();
        self.clock = Instant::now();
        if !self.running {
            return;
        }
        // 系统切后台不补算离开期间的输入，触点和短按边沿都要清掉。
        if dt > 0.5 {
            self.pause();
            return;
        }
        if self.session.turn_based() {
            if pad.press.is_none() && self.acc < 0.30 {
                self.acc += dt;
                return;
            }
            self.acc = 0.;
            if let Err(e) = self.input_step(pad) {
                self.error = Some(e);
                self.pause()
            }
        } else {
            // 哪怕本帧还没积满一步也必须接受手动接管。
            if pad.axis != [0; 2] {
                self.walk = None;
            }
            if pad.axis != [0; 2] || pad.press.is_some() || pad.held.iter().any(|x| *x) {
                self.flight = None;
            }
            if let Some(i) = pad.press {
                self.edge = Some(i)
            }
            self.acc = (self.acc + dt).min(0.1);
            while self.acc >= 1. / 60. {
                self.acc -= 1. / 60.;
                let p = Pad {
                    press: self.edge.take(),
                    ..pad
                };
                if let Err(e) = self.input_step(p) {
                    self.error = Some(e);
                    self.pause();
                    break;
                }
            }
        }
        if self.session.verdict().is_some() {
            self.pause()
        }
    }
    fn draw(&mut self, ui: &mut Ui, i: usize, writable: bool) -> bool {
        let a = ui.max_rect();
        fill(ui, a, 0, BG);
        let a = a.shrink(12.);
        let w = a.width();
        let x = a.left();
        let y = a.top();
        let l = |k: &'static str| label(k, i);
        let heading = format!(
            "{} · {}",
            self.spec.title,
            gameplay::genre::label(self.spec.genre, i)
        );
        text(ui, rect(x, y, w - 84., 34.), &heading, 16., true, INK);
        let mut note = if self.preview.is_some() {
            if !self.played {
                "试玩后可采用"
            } else {
                "试玩候选"
            }
        } else if self.dirty() {
            "未保存"
        } else {
            "已保存"
        };
        if let Some((k, t)) = self.confirm {
            if t.elapsed().as_secs() >= 5 {
                self.confirm = None
            } else {
                note = if k == "退出试玩" {
                    "放弃进度"
                } else {
                    "再点确认"
                };
                ui.ctx().request_repaint_after(Duration::from_millis(300))
            }
        }
        let msg = if let Some(e) = self.error {
            format!("{} · {e}", l("暂不可用"))
        } else {
            format!("{}   {}", l(note), self.session.readout_in(i))
        };
        text(
            ui,
            rect(x, y + 36., w, 26.),
            &msg,
            13.,
            false,
            if self.error.is_some() { AMBER } else { MUTED },
        );
        let h = (a.height() * 0.21).clamp(90., 142.);
        let bottom = a.bottom() - 44.;
        let ctrl = rect(x, bottom - h - 9., w, h);
        let scene = rect(x, y + 66., w, (ctrl.top() - y - 74.).max(24.));
        if let Some(pick) = field::draw(
            ui,
            scene,
            &self.session,
            self.selection.as_ref(),
            self.walk.as_ref(),
            self.flight.as_ref(),
        ) && self.session.verdict().is_none()
        {
            self.confirm = None;
            match pick {
                field::Pick::Cell(cell) if !self.session.commands().is_empty() => {
                    self.selection = self.session.select_cell(cell).ok()
                }
                field::Pick::Ledge(target) => {
                    if let Some(route) = Flight::begin(&self.session, target) {
                        self.flight = Some(route);
                        if !self.running {
                            self.clock = Instant::now();
                            self.running = true;
                            self.error = None;
                        }
                        ui.ctx().request_repaint();
                    }
                }
                field::Pick::Point(goal) => {
                    if let Some(walk) = Walk::begin(&self.session, goal) {
                        self.walk = Some(walk);
                    }
                    if self.walk.as_ref().is_some_and(Walk::active) && !self.running {
                        self.clock = Instant::now();
                        self.running = true;
                        self.error = None;
                    }
                    ui.ctx().request_repaint();
                }
                _ => {}
            }
        }
        // 先展示决定玩法规模和时间的真实配置，便于采用前与要求核对。
        if scene.height() > 210. {
            let mut detail = format!(
                "{} {}   ·   {} {}",
                [
                    "Level",
                    "难度",
                    "難度",
                    "難易度",
                    "난이도",
                    "Nivel",
                    "Niveau"
                ][i],
                self.spec.difficulty,
                ["Size", "规模", "規模", "規模", "규모", "Tamaño", "Taille"][i],
                self.spec.length
            );
            let (rules, _) = self.session.active();
            use gameplay::Rules;
            let suffix = match rules {
                Rules::Campaign(r) if !r.stations.is_empty() => {
                    format!("{} min × {}", r.stations[0].duration, self.spec.length)
                }
                Rules::Duel(r) => format!("HP {} · {}s", r.hp, r.round_ticks / 60),
                Rules::Arena(r) => format!("HP {} · ATK {}", r.actors[0].hp, r.actors[0].power),
                Rules::Sports(r) => format!("{}s", r.ticks / 60),
                Rules::Platform(r) if self.spec.genre == 5 && r.blocks.len() >= 2 => {
                    let a = &r.blocks[0];
                    let b = &r.blocks[1];
                    let gap = b.min[0] - a.max[0];
                    let offset = (b.max[2] + b.min[2] - a.max[2] - a.min[2]).abs() / 2;
                    if r.depth {
                        format!("↔ {gap}  ↕ {offset} mm")
                    } else {
                        format!("↔ {gap} mm")
                    }
                }
                Rules::Assembly(r) => format!("{} {}", l("体力"), r.stamina),
                Rules::Road(r) => format!("{} km/h", u32::from(r.max_speed) * 216 / 1000),
                _ => String::new(),
            };
            if !suffix.is_empty() {
                detail.push_str("   ·   ");
                detail.push_str(&suffix)
            }
            let stripe = rect(
                scene.left() + 10.,
                scene.top() + 10.,
                scene.width() - 20.,
                30.,
            );
            card(ui, stripe, 10, LINE);
            center(ui, stripe, &detail, 13., true, INK);
        }
        if button(
            ui,
            rect(a.right() - 80., y, 80., 34.),
            "play-exit",
            if self.confirm.is_some_and(|v| v.0 == "退出试玩") {
                l("再点确认")
            } else {
                l("退出试玩")
            },
            false,
            true,
        ) && self.leave()
        {
            return true;
        }
        let done = self.session.verdict();
        let bw = (w - 16.) / 3.;
        if button(
            ui,
            rect(x, bottom, bw, 44.),
            "play-toggle",
            if self.running {
                l("暂停")
            } else {
                l("继续")
            },
            !self.running,
            done.is_none(),
        ) {
            if self.running {
                self.pause()
            } else {
                self.clock = Instant::now();
                self.running = true;
                self.error = None;
                self.confirm = None
            }
        }
        let title = |key: &'static str, confirm: Option<(&'static str, Instant)>| {
            if confirm.is_some_and(|v| v.0 == key) {
                l("再点确认")
            } else {
                l(key)
            }
        };
        if button(
            ui,
            rect(x + bw + 8., bottom, bw, 44.),
            "play-retry",
            title("重新开始", self.confirm),
            false,
            true,
        ) {
            self.pause();
            if (!self.dirty() || self.twice("重新开始"))
                && let Err(e) = self.restart()
            {
                self.error = Some(e)
            }
        }
        let preview = self.preview.is_some();
        if button(
            ui,
            rect(x + 2. * bw + 16., bottom, bw, 44.),
            "play-save",
            title(
                if preview {
                    "采用玩法"
                } else {
                    "保存进度"
                },
                self.confirm,
            ),
            true,
            writable && (if preview { self.played } else { self.dirty() }),
        ) && let Err(e) = self.save()
        {
            self.error = Some(e)
        }
        let pad = if let Some(selected) = self.selection.as_ref() {
            // 预览不消费行动点。确认时仍用原来的运行号与序号，棋盘变化后旧操作必定失效。
            let verb = if selected.target.is_some() {
                [
                    "Attack", "攻击", "攻擊", "攻撃", "공격", "Atacar", "Attaquer",
                ][i]
            } else {
                ["Move", "移动", "移動", "移動", "이동", "Mover", "Déplacer"][i]
            };
            let info = format!("{verb}  ·  {} AP", selected.cost);
            let x = ctrl.left();
            let y = ctrl.center().y - 22.;
            let w = ctrl.width();
            if button(
                ui,
                rect(x, y, w * 0.63, 44.),
                "board-commit",
                &info,
                true,
                true,
            ) {
                let request = self.selection.take().unwrap().request;
                match self.session.advance(&request) {
                    Ok(_) => {
                        self.running = true;
                        self.played = true;
                        self.error = None;
                        self.acc = 0.;
                        self.clock = Instant::now()
                    }
                    Err(e) => self.error = Some(e),
                }
            } else if button(
                ui,
                rect(x + w * 0.63 + 8., y, w * 0.37 - 8., 44.),
                "board-cancel",
                [
                    "Cancel", "取消", "取消", "取消", "취소", "Cancelar", "Annuler",
                ][i],
                false,
                true,
            ) {
                self.selection = None;
            }
            Pad::default()
        } else {
            field::controls(ui, ctrl, &self.session, i, &mut self.touch, scene)
        };
        if let Some(verdict) = done {
            let banner = Rect::from_center_size(
                if scene.height() > 240. {
                    scene.center_bottom() - vec2(0., 40.)
                } else {
                    scene.center()
                },
                vec2(w * 0.6, 44.),
            );
            card(ui, banner, 12, LINE);
            center(ui, banner, l(verdict), 18., true, GREEN);
        } else if !self.running
            && (pad.press.is_some() || pad.axis != [0; 2] || pad.other != [0; 2])
        {
            self.running = true;
            self.clock = Instant::now();
            self.confirm = None;
            self.error = None
        }
        let ticking = self.running;
        self.advance(pad);
        // 本轮先画上次提交帧再处理输入。终场、死亡或错误使时钟停下时，仍需将最后一帧送给屏幕。
        if ticking && !self.running {
            ui.ctx().request_repaint();
        }
        if self.running {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if self.session.turn_based() {
                    70
                } else {
                    12
                }))
        }
        false
    }
}
