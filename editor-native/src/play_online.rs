//! 手动连接单作品社交服务。凭据只在独立面板和一次请求中存活。
//! 玩家明确选择合作模式才发送赛道数字和操作意图。居民记忆、模型上下文和本地存档不出设备。
use super::*;
#[path = "play_sync.rs"]
mod live;
#[path = "play_world_sync.rs"]
pub(crate) mod explore;
use gameplay::online_copy::tr;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    seq: u64,
    from: String,
    to: String,
    text: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    ok: bool,
    id: String,
    game: String,
    me: String,
    friends: Vec<String>,
    requests: Vec<String>,
    invites: Vec<String>,
    party: Vec<String>,
    blocked: Vec<String>,
    messages: Vec<Message>,
}
fn player(id: &str) -> bool {
    (1..=24).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn line(s: &str) -> bool {
    s == s.trim()
        && (1..=160).contains(&s.chars().count())
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c as u32,0x2028..=0x202e|0x2066..=0x2069))
}
fn unique(list: &[String], max: usize) -> bool {
    list.len() <= max
        && list
            .iter()
            .enumerate()
            .all(|(n, x)| player(x) && !list[..n].contains(x))
}
impl View {
    fn read(raw: &str, game: &str, id: &str, me: Option<&str>) -> Option<Self> {
        if raw.len() > 65536 {
            return None;
        }
        let v: Self = serde_json::from_str(raw).ok()?;
        if !v.ok
            || v.id != id
            || v.game != game
            || !player(&v.me)
            || me.is_some_and(|m| m != v.me)
            || !unique(&v.friends, 128)
            || !unique(&v.requests, 64)
            || !unique(&v.invites, 64)
            || !unique(&v.party, 8)
            || !unique(&v.blocked, 128)
            || (!v.party.is_empty() && !v.party.contains(&v.me))
            || v.messages.len() > 50
        {
            return None;
        }
        let mut seq = 0;
        for m in &v.messages {
            if !player(&m.from)
                || !line(&m.text)
                || m.seq <= seq
                || v.blocked.contains(&m.from)
                || if m.to.is_empty() {
                    v.party.is_empty()
                } else {
                    !player(&m.to) || (m.to != v.me && m.from != v.me) || v.blocked.contains(&m.to)
                }
            {
                return None;
            }
            seq = m.seq;
        }
        Some(v)
    }
}
struct Call {
    id: String,
    body: String,
    op: &'static str,
}
// 社交队伍可以用于其他玩法，但实时房间只接受产品约定的四人上限。
const MAX_LIVE_PLAYERS: usize = 4;
// 与服务端正整数序号上限一致，客户端不能把溢出值重新解释成一次新操作。
const MAX_LIVE_SEQ: u32 = i32::MAX as u32;
// Android 传输有自己的十秒超时；这里再兜底，防止工作线程消失后界面永久停在等待。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
pub(crate) struct Online {
    expedition: Option<explore::Expedition>,
    game: String,
    relay: Option<live::Relay>,
    endpoint: String,
    token: String,
    target: String,
    text: String,
    pending: Option<(Call, Receiver<String>)>,
    uncertain: Option<Call>,
    // 网络重试恢复时，先用零输入读回当前房间，再允许客户端重新采样。
    aligning: bool,
    sent_at: Instant,
    retries:u8,
    retry_at:Option<Instant>,
    state: Option<View>,
    status: Option<String>,
    refresh: Instant,
    confirm: Option<(&'static str, String, Instant)>,
    #[cfg(target_os = "android")]
    epoch: u64,
}
impl Online {
    pub(super) fn new(spec: &Spec) -> Self {
        Self::base(format!("{:x}",Sha256::digest(serde_json::to_vec(spec).expect("validated spec"))),live::Relay::course(spec))
    }
    fn base(game:String,relay:Option<live::Relay>)->Self{
        Self {
            game, relay, expedition:None,
            endpoint: String::new(),
            token: String::new(),
            target: String::new(),
            text: String::new(),
            state: None,
            status: None,
            pending: None,
            uncertain: None,
            aligning: false,
            sent_at: Instant::now(),
            retries:0,
            retry_at:None,
            refresh: Instant::now(),
            confirm: None,
            #[cfg(target_os = "android")]
            epoch: crate::android_entry::pause_epoch(),
        }
    }
    fn call(&mut self, op: &'static str) {
        if self.pending.is_some() {
            return;
        }
        self.retry_at=None;
        if op!="retry" { self.retries=0; }
        if op == "retry" {
            if let Some(c) = self.uncertain.take() {
                self.dispatch(c)
            }
            return;
        }
        if self.uncertain.is_some() {
            return;
        }
        if matches!(op, "explore_enter" | "explore_step") {
            if let Some(e)=&mut self.expedition {
                let call=e.next(&self.game);
                self.dispatch(call);
            }
            return;
        }
        if matches!(op, "world_enter" | "world_step") {
            if let Some(r) = &mut self.relay {
                let call = r.next(&self.game);
                self.dispatch(call);
            }
            return;
        }
        let id = Uuid::new_v4().simple().to_string();
        let mut msg = serde_json::json!({"game":self.game,"id":id,"op":op});
        if !matches!(op, "sync" | "leave" | "party") {
            if !player(&self.target) {
                return;
            }
            msg["target"] = self.target.clone().into();
        }
        if matches!(op, "direct" | "party") {
            if !line(self.text.trim()) {
                return;
            }
            msg["text"] = self.text.trim().into();
        }
        self.confirm = None;
        self.dispatch(Call {
            id,
            body: msg.to_string(),
            op,
        })
    }
    fn dispatch(&mut self, c: Call) {
        self.sent_at = Instant::now();
        #[cfg(target_os = "android")]
        let result = crate::android_entry::player_post(
            self.endpoint.clone(),
            self.token.clone(),
            c.body.clone(),
        );
        #[cfg(not(target_os = "android"))]
        let result: Option<Receiver<String>> = None;
        self.status = None;
        match result {
            Some(rx) => self.pending = Some((c, rx)),
            None => self.unknown(c),
        }
    }
    fn discard_input(&mut self) {
        if let Some(r) = &mut self.relay { r.discard_input(); }
        if let Some(e) = &mut self.expedition { e.discard_input(); }
    }
    // 失联后仅对账原请求；对账成功也不把过期的摇杆、跳跃或分支决定带入队伍。
    fn accepted_live(&mut self, op: &str) {
        self.refresh = Instant::now() + Duration::from_secs(5);
        if let Some(step) = self.next_probe(op) {
            self.call(step);
        }
    }
    fn next_probe(&mut self, op: &str) -> Option<&'static str> {
        let lag = self.sent_at.elapsed();
        let resuming = self.retries != 0 || lag >= Duration::from_millis(2500);
        if self.aligning || resuming || lag >= Duration::from_millis(250) {
            self.discard_input();
        }
        let explore = op.starts_with("explore_");
        let finished = if explore {
            self.expedition.as_ref().is_none_or(explore::Expedition::finished)
        } else {
            self.relay.as_ref().is_none_or(live::Relay::finished)
        };
        self.aligning = resuming && !finished;
        self.aligning.then_some(if explore { "explore_step" } else { "world_step" })
    }
    fn unknown(&mut self, c: Call) {
        self.discard_input();
        // 实时通道只重试原序号和原正文，不给消息、邀请等普通社交操作增加自动重发。
        if matches!(c.op, "world_step" | "world_enter" | "explore_step" | "explore_enter") {
            self.aligning = true;
            if self.retries < 3 {
                self.retry_at = Some(Instant::now() + Duration::from_millis(500_u64 << self.retries));
                self.retries += 1;
            }
        }
        self.status = Some(String::new());
        // 写调用结果不明时只允许对原正文和原请求号对账，不自动新建重复消息。
        if c.op != "sync" {
            self.uncertain = Some(c)
        }
    }
    fn poll(&mut self) {
        if self.retry_at.is_some_and(|at|Instant::now()>=at) {
            self.call("retry");
            return;
        }
        if let Some((c, rx)) = self.pending.take() {
            let raw = match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    if self.sent_at.elapsed() >= REQUEST_TIMEOUT {
                        // 丢弃接收端后，迟到回执不能覆盖新状态；实时通道只按原正文和序号对账。
                        self.unknown(c);
                    } else {
                        self.pending = Some((c, rx));
                    }
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.unknown(c);
                    return;
                }
                Ok(reply) => reply,
            };
            if matches!(c.op,"explore_enter" | "explore_step") {
                if let (Some(e), Some(view))=(&mut self.expedition,&self.state)
                    && e.accept(&raw,&c,&self.game,view) {
                    self.accepted_live(c.op);
                    return;
                }
            } else if matches!(c.op,"world_enter" | "world_step") {
                if let (Some(r), Some(view))=(&mut self.relay,&self.state)
                    && r.accept(&raw,&c,&self.game,view) {
                    self.accepted_live(c.op);
                    return;
                }
            } else if let Some(state) = View::read(
                &raw,
                &self.game,
                &c.id,
                self.state.as_ref().map(|s| s.me.as_str()),
            ) {
                self.state = Some(state);
                self.refresh = Instant::now() + Duration::from_secs(5);
                if matches!(c.op, "direct" | "party") {
                    self.text.clear()
                }
                return;
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Rejection {
                ok: bool,
                code: String,
            }
            if let Ok(e) = serde_json::from_str::<Rejection>(&raw)
                && !e.ok
                && e.code.len() <= 48
                && !e.code.is_empty()
                && e.code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
                && e.code != "SOCIAL_TRANSPORT_FAILED"
            {
                if matches!(e.code.as_str(), "UNAUTHORIZED" | "GAME_MISMATCH") {
                    self.state = None;
                    self.token.clear();
                }
                if matches!(e.code.as_str(),"WORLD_RATE"|"SERVICE_UNAVAILABLE") {
                    self.unknown(c);
                    return;
                }
                // 权威已明确拒绝本次选择，事务没有前进。保留房间，用同一序号的新心跳恢复，
                // 不把玩家的旧选择再发一次。只有真正被拒绝的选择可走此分支。
                if c.op == "world_step" && e.code == "TEAM_PAUSED"
                    && serde_json::from_str::<serde_json::Value>(&c.body)
                        .ok().is_some_and(|v| v["choice"].as_u64().is_some_and(|n| n > 0))
                {
                    self.discard_input();
                    self.aligning = true;
                    self.call("world_step");
                    return;
                }
                self.aligning = false;
                if let Some(e)=&mut self.expedition{e.close();}
                if let Some(r) = &mut self.relay {r.close();}
                if matches!(e.code.as_str(),"NOT_IN_PARTY" | "ROOM_CHANGED" | "NEED_TEAM"){
                    self.state=None;
                }
                self.status = Some(e.code);
            } else {
                self.unknown(c)
            }
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(crate) fn draw(&mut self, ui: &mut Ui, i: usize) -> bool {
        #[cfg(target_os = "android")]
        if self.epoch != crate::android_entry::pause_epoch() {
            return true;
        }
        self.poll();
        let a = ui.max_rect();
        fill(ui, a, 0, BG);
        let a = a.shrink(14.);
        let l = |k| tr(i, k);
        let busy = self.busy();
        let blocked = self.uncertain.is_some();
        if let Some(when)=self.retry_at{ui.ctx().request_repaint_after(when.saturating_duration_since(Instant::now()));}
        if !blocked && let Some(relay)=&mut self.relay && relay.active() {
            match relay.draw(ui,i,busy,self.aligning) {
                Some("close") => {
                    // 离开实时页只丢弃临时操作，服务端会在心跳超时后暂停。绝不重发旧移动。
                    relay.close();
                    debug_assert!(!busy);
                    self.refresh=Instant::now();
                    ui.ctx().request_repaint();
                }
                Some("world_step") => self.call("world_step"),
                _=>{}
            }
            return false;
        }
        let has_view = self.state.is_some();
        text(
            ui,
            rect(a.left(), a.top(), a.width() - 106., 44.),
            l("online"),
            18.,
            true,
            INK,
        );
        if button(
            ui,
            rect(a.right() - 100., a.top(), 100., 44.),
            "social-back",
            if has_view {
                l("disconnect")
            } else {
                gameplay::flow_copy::tr(i, "back")
            },
            false,
            !busy,
        ) {
            return true;
        }
        let status = if busy {
            l("pending").into()
        } else if let Some(code) = &self.status {
            format!("{}  {}", l("failed"), code)
        } else if let Some(state) = &self.state {
            format!("{} · {}", l("me"), state.me)
        } else {
            l("hint").to_string()
        };
        text(
            ui,
            rect(a.left(), a.top() + 46., a.width(), 32.),
            &status,
            13.,
            false,
            if self.status.is_some() { AMBER } else { LINK },
        );
        let content = rect(
            a.left(),
            a.top() + 83.,
            a.width(),
            (a.height() - 83.).max(1.),
        );
        let mut col = ui.new_child(
            UiBuilder::new()
                .max_rect(content)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        col.shrink_clip_rect(content);
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt(("social", has_view))
            .show(&mut col, |u| {
                u.set_width((content.width() - 10.).max(1.));
                if blocked {
                    if row(u, "check", l("retry"), true, true) {
                        action = Some("retry")
                    }
                    return;
                }
                if let Some(view) = &self.state {
                    if (self.relay.is_some() || self.expedition.is_some()) && view.party.len()>=2 {
                        timeline::paragraph(u, l(if self.expedition.is_some(){"exploreShare"}else{"share"}), 13., MUTED);
                        if row(u,"world-enter",l(if self.expedition.is_some(){"explore"}else{"together"}),true,!busy) {
                            action=Some(if self.expedition.is_some() {"explore_enter"}else{"world_enter"});
                        }
                    }
                    for (key, ids) in [
                        ("party", &view.party),
                        ("friends", &view.friends),
                        ("requests", &view.requests),
                        ("invites", &view.invites),
                        ("blocked", &view.blocked),
                    ] {
                        if !ids.is_empty() {
                            timeline::paragraph(
                                u,
                                &format!("{} · {}", l(key), ids.join(", ")),
                                14.,
                                INK,
                            );
                        }
                    }
                    entry(
                        u,
                        "online-name",
                        &mut self.target,
                        l("player"),
                        24,
                        false,
                        !busy,
                    );
                    let target = player(&self.target) && self.target != view.me;
                    let friend = view.friends.contains(&self.target);
                    let req = view.requests.contains(&self.target);
                    let muted = view.blocked.contains(&self.target);
                    let ops = [
                        ("request", target && !friend && !req && !muted),
                        ("accept", req),
                        ("decline", req),
                        (
                            "invite",
                            friend
                                && (view.party.is_empty() || view.party.first() == Some(&view.me))
                                && !view.party.contains(&self.target),
                        ),
                        (
                            "join",
                            view.invites.contains(&self.target) && view.party.is_empty(),
                        ),
                        ("leave", !view.party.is_empty()),
                        ("remove", friend),
                        ("block", target && !muted),
                        ("unblock", muted),
                        ("sync", true),
                    ];
                    let mut actions: Vec<_> = ops
                        .into_iter()
                        .filter_map(|(op, yes)| yes.then_some(op))
                        .collect();
                    if !target {
                        actions.insert(0, "request");
                    }
                    for pair in actions.chunks(2) {
                        let a = u.allocate_space(vec2(u.available_width(), 49.)).1;
                        let w = (a.width() - 6.) * 0.5;
                        for (k, &op) in pair.iter().enumerate() {
                            let danger = matches!(op, "remove" | "leave" | "block");
                            let confirmed = self.confirm.as_ref().is_some_and(|(key, id, when)| {
                                *key == op
                                    && id == &self.target
                                    && when.elapsed() < Duration::from_secs(5)
                            });
                            if button(
                                u,
                                rect(a.left() + k as f32 * (w + 6.), a.top(), w, 45.),
                                op,
                                if confirmed { l("confirm") } else { l(op) },
                                false,
                                !busy && (target || matches!(op, "sync" | "leave")),
                            ) {
                                if !danger || confirmed {
                                    action = Some(op)
                                } else {
                                    self.confirm = Some((op, self.target.clone(), Instant::now()));
                                }
                            }
                        }
                    }
                    entry(
                        u,
                        "online-chat",
                        &mut self.text,
                        l("message"),
                        160,
                        false,
                        !busy,
                    );
                    let can_send = !busy && line(self.text.trim());
                    let r = u.allocate_space(vec2(u.available_width(), 52.)).1;
                    let w = (r.width() - 6.) * 0.5;
                    if button(
                        u,
                        rect(r.left(), r.top(), w, 46.),
                        "direct",
                        l("direct"),
                        true,
                        friend && can_send,
                    ) {
                        action = Some("direct")
                    }
                    if button(
                        u,
                        rect(r.right() - w, r.top(), w, 46.),
                        "party",
                        l("send"),
                        true,
                        !view.party.is_empty() && can_send,
                    ) {
                        action = Some("party")
                    }
                    for msg in view.messages.iter().rev() {
                        let to = if msg.to.is_empty() {
                            l("party")
                        } else {
                            &msg.to
                        };
                        timeline::paragraph(
                            u,
                            &format!("{} → {}   {}", msg.from, to, msg.text),
                            14.,
                            INK,
                        );
                        u.add_space(7.);
                    }
                } else {
                    timeline::paragraph(u, l("game"), 13., MUTED);
                    timeline::paragraph(u, &self.game, 13., INK);
                    if row(u, "copy-id", l("game"), false, true) {
                        u.ctx().copy_text(self.game.clone());
                    }
                    entry(
                        u,
                        "online-url",
                        &mut self.endpoint,
                        l("server"),
                        2048,
                        false,
                        !busy,
                    );
                    entry(
                        u,
                        "online-pass",
                        &mut self.token,
                        l("token"),
                        43,
                        true,
                        !busy,
                    );
                    let ready = self.endpoint.starts_with("https://")
                        && self.endpoint.ends_with("/v1/social")
                        && self.token.len() == 43;
                    if row(u, "connect", l("connect"), true, ready && !busy) {
                        action = Some("sync")
                    }
                }
            });
        if let Some(op) = action {
            self.call(op)
        }
        if self.state.is_some() && self.pending.is_none() && self.status.is_none()
            && !self.expedition.as_ref().is_some_and(|e|e.active()) {
            if self.refresh <= Instant::now() {
                self.call("sync")
            } else {
                ui.ctx()
                    .request_repaint_after(self.refresh.saturating_duration_since(Instant::now()));
            }
        }
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(150))
        }
        false
    }
}
fn entry(
    u: &mut Ui,
    id: &'static str,
    s: &mut String,
    hint: &str,
    limit: usize,
    secret: bool,
    enabled: bool,
) {
    let r = u.allocate_space(vec2(u.available_width(), 53.)).1;
    let r = rect(r.left(), r.top(), r.width(), 47.);
    card(u, r, 9, BORDER);
    let edit = egui::TextEdit::singleline(s)
        .id_salt(id)
        .font(font(14., false))
        .hint_text(hint)
        .char_limit(limit)
        .text_color(INK)
        .frame(egui::Frame::NONE);
    let mut child = u.new_child(UiBuilder::new().id_salt(id).max_rect(r.shrink(8.)));
    child.shrink_clip_rect(r);
    if !enabled {
        child.disable();
    }
    if secret {
        child.add_sized(r.shrink(8.).size(), crate::editor_text::secret(edit));
    } else {
        child.add_sized(r.shrink(8.).size(), crate::editor_text::field(edit, false));
    }
}
fn row(u: &mut Ui, key: &str, title: &str, primary: bool, enabled: bool) -> bool {
    let r = u.allocate_space(vec2(u.available_width(), 51.)).1;
    button(
        u,
        rect(r.left(), r.top(), r.width(), 46.),
        key,
        title,
        primary,
        enabled,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn missing_worker_reply_becomes_uncertain_without_freezing_or_duplicate_writes() {
        for (op, retries) in [("explore_step", 1), ("direct", 0)] {
            let mut online = Online::base("g".into(), None);
            let (tx, rx) = std::sync::mpsc::channel();
            online.pending = Some((
                Call {
                    id: "request".into(),
                    body: "{}".into(),
                    op,
                },
                rx,
            ));
            online.sent_at = Instant::now() - REQUEST_TIMEOUT - Duration::from_secs(1);
            online.poll();
            assert!(online.pending.is_none());
            assert_eq!(
                online.uncertain.as_ref().map(|c| c.id.as_str()),
                Some("request")
            );
            assert_eq!(online.retries, retries);
            assert_eq!(online.retry_at.is_some(), retries != 0);
            // 原发送端迟到结果没有接收者，不会再次改变界面或发起新的社交写入。
            assert!(tx.send(r#"{"ok":true}"#.to_string()).is_err());
            assert!(online.uncertain.is_some());
        }
    }

    #[test]
    fn scope_and_message_recipients_are_not_interchangeable() {
        let mut v = json!({"ok":true,"id":"rid","game":"game","me":"ray","friends":["sun"],"requests":[],"invites":[],"party":[],"blocked":[],"messages":[{"seq":1,"from":"sun","to":"ray","text":"你好"}]});
        let accepts = |v: &serde_json::Value| {
            View::read(&v.to_string(), "game", "rid", Some("ray")).is_some()
        };
        assert!(accepts(&v));
        for (k, bad) in [("game", "foreign"), ("id", "stale"), ("me", "other")] {
            let mut modified = v.clone();
            modified[k] = bad.into();
            assert!(!accepts(&modified));
        }
        v["messages"][0]["to"] = "other".into();
        assert!(!accepts(&v));
        v["messages"][0]["to"] = "".into();
        assert!(!accepts(&v));
        v["party"] = json!(["ray", "sun"]);
        assert!(accepts(&v));
        v["blocked"] = json!(["sun"]);
        assert!(!accepts(&v));
    }
}
