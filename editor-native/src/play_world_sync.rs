//! 原生探索视口只读此帧，位置以微米传送，显示时换算回米。客户端不可上传坐标。
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Peer {
    pub id: String,
    x: i32,
    z: i32,
    pub online: bool,
}
impl Peer {
    pub fn pos(&self) -> [f32; 2] {
        [self.x as f32 / 1e6, self.z as f32 / 1e6]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    ok: bool,
    id: String,
    game: String,
    room: String,
    lease: String,
    seq: u32,
    map: [u32; 3],
    pub me: String,
    pub players: Vec<Peer>,
    pub tick: u64,
    pub collected: Vec<usize>,
    pub won: bool,
}
pub(super) struct Expedition {
    map: [u32; 3],
    frame: Option<Frame>,
    // 同一时刻只有一个有效请求。重试沿用原号，离房后连同旧请求一起迟到的回包也不能入场。
    awaiting: Option<String>,
    axis: [i32; 2],
    moving: bool,
    due: Instant,
}
fn nonce(s: &str) -> bool {
    s.len() == 32
        && s.as_bytes()
            .iter()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
impl Expedition {
    pub(super) fn accept(&mut self, raw: &str, call: &Call, game: &str, view: &View) -> bool {
        if self.awaiting.as_deref() != Some(call.id.as_str()) || raw.len() > 8192 {
            return false;
        }
        let Ok(f) = serde_json::from_str::<Frame>(raw) else {
            return false;
        };
        let edge = i64::from(self.map[1]) * 1000000 - 300000;
        if !f.ok
            || f.tick > 1 << 54
            || f.seq > MAX_LIVE_SEQ
            || f.game != game
            || f.map != self.map
            || f.me != view.me
            || f.id != call.id
            || !nonce(&f.room)
            || !nonce(&f.lease)
            || f.players.len() != view.party.len()
            || f.players.len() < 2
            || f.players.len() > MAX_LIVE_PLAYERS
            || f.players.iter().zip(&view.party).any(|(p, id)| {
                &p.id != id || i64::from(p.x).abs() > edge || i64::from(p.z).abs() > edge
            })
            || f.collected.windows(2).any(|pair| pair[0] >= pair[1])
            || f.collected.iter().any(|&id| id >= self.map[2] as usize)
            || f.won != (f.collected.len() == self.map[2] as usize)
        {
            return false;
        }
        if let Some(prev) = &self.frame {
            // 同一租约的席位与本人不可改变，即使社交页已刷新队伍，仍须重新入场。
            if prev.won
                || call.op != "explore_step"
                || f.me != prev.me
                || !f.players.iter().map(|p| &p.id).eq(prev.players.iter().map(|p| &p.id))
                || f.room != prev.room
                || f.lease != prev.lease
                || prev.seq.checked_add(1) != Some(f.seq)
                || f.tick < prev.tick
                || f.tick == prev.tick
                    && (f.collected != prev.collected
                        || f.players
                            .iter()
                            .zip(&prev.players)
                            .any(|(new, old)| new.x != old.x || new.z != old.z))
                || prev
                    .collected
                    .iter()
                    .any(|id| f.collected.binary_search(id).is_err())
            {
                return false;
            }
        } else if f.seq != 0 || call.op != "explore_enter" {
            return false;
        }
        self.awaiting = None;
        self.frame = Some(f);
        true
    }
    pub(super) fn active(&self) -> bool {
        self.frame.is_some()
    }
    pub(super) fn discard_input(&mut self) {
        self.axis = [0, 0];
    }
    pub(super) fn finished(&self) -> bool {
        self.frame.as_ref().is_none_or(|f| f.won)
    }
    pub(super) fn close(&mut self) {
        self.axis = [0, 0];
        self.moving = false;
        self.awaiting = None;
        self.frame = None;
    }
    pub(super) fn next(&mut self, game: &str) -> Call {
        let id = Uuid::new_v4().simple().to_string();
        let (op, mut body) = if let Some(f) = &self.frame {
            let [dx, dz] = std::mem::take(&mut self.axis);
            self.moving = dx != 0 || dz != 0;
            (
                "explore_step",
                // 到达边界时保留可被服务端明确拒绝的序号，不能绕回 1 后覆盖旧操作。
                serde_json::json!({"lease":f.lease,"room":f.room,"seq":f.seq.checked_add(1).filter(|seq| *seq <= MAX_LIVE_SEQ).unwrap_or(MAX_LIVE_SEQ),"dx":dx,"dz":dz}),
            )
        } else {
            ("explore_enter", serde_json::json!({"map":self.map}))
        };
        body["op"] = op.into();
        body["id"] = id.clone().into();
        body["game"] = game.into();
        self.awaiting = Some(id.clone());
        self.due = Instant::now() + Duration::from_millis(100);
        Call {
            op,
            id,
            body: body.to_string(),
        }
    }
}

impl Online {
    pub(crate) fn for_world(hash: &str, seed: u32, radius: u16, goal: u8) -> Self {
        let mut online = Self::base(
            hash.strip_prefix("sha256:").unwrap_or(hash).to_owned(),
            None,
        );
        online.expedition = Some(Expedition {
            map: [seed, radius.into(), goal.into()],
            frame: None,
            awaiting: None,
            axis: [0, 0],
            moving: false,
            due: Instant::now(),
        });
        online
    }
    /// 每帧调用一次。无帧时由上层调用 draw 展示登录、组队、重试页。
    pub(crate) fn world_frame(&mut self, axis: [f32; 2]) -> Option<&Frame> {
        #[cfg(target_os = "android")]
        if self.epoch != crate::android_entry::pause_epoch() {
            return None;
        }
        self.poll();
        if self.uncertain.is_some() {
            return None;
        }
        let free = self.pending.is_none();
        let e = self.expedition.as_mut()?;
        let f = e.frame.as_ref()?;
        // 摇杆表示当前方向，释放或暂停必须覆盖尚未发送的旧值。已发请求仍由原序号确认。
        // 对账期间保留权威画面，不接受跨断线积压的手势。
        e.axis = if !f.won && !self.aligning && f.players.iter().all(|p| p.online)
            && axis.iter().all(|v| v.is_finite())
            && axis[0].hypot(axis[1]) > 0.08
        {
            axis.map(|v| (v.clamp(-1., 1.) * 1000.).round() as i32)
        } else {
            [0, 0]
        };
        if free && !f.won && Instant::now() >= e.due {
            self.call("explore_step");
        }
        self.expedition.as_ref()?.frame.as_ref()
    }
    // 暂停时确认在途输入并发一次零轴，之后停止心跳；超时后服务端冻结队伍。
    pub(crate) fn stop_world(&mut self) -> bool {
        if let Some(e) = &mut self.expedition {
            e.axis = [0, 0];
        }
        self.poll();
        if self.busy() || self.uncertain.is_some() {
            return false;
        }
        if self
            .expedition
            .as_ref()
            .is_some_and(|e| e.moving && e.frame.as_ref().is_some_and(|f| !f.won))
        {
            self.call("explore_step");
            return false;
        }
        true
    }
    pub(crate) fn leave_world(&mut self) -> bool {
        if !self.stop_world() {
            return false;
        }
        if let Some(e) = &mut self.expedition {
            e.close();
        }
        self.refresh = Instant::now();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn region_rejoin_replaces_lease_and_rejects_partial_progress() {
        // 与 test_opposite_region_pickups_and_lease_rejoin 共用同一探索配方及地块分布。
        let mut online = Online::for_world("g", 1562, 64, 4);
        let view = View::read(
            r#"{"ok":true,"game":"g","id":"x","me":"b","party":["a","b"],"friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]}"#,
            "g", "x", None,
        ).unwrap();
        let e = online.expedition.as_mut().unwrap();
        let join = e.next("g");
        let mut f = serde_json::json!({
            "ok":true,"game":"g","id":join.id,"me":"b","map":[1562,64,4],
            "room":"a".repeat(32),"lease":"b".repeat(32),"seq":0,"tick":228,
            "won":false,"collected":[0,1],"players":[
                {"id":"a","x":1040000,"z":18720000,"online":true},
                {"id":"b","x":-1040000,"z":-18720000,"online":true}]
        });
        assert!(e.accept(&f.to_string(), &join, "g", &view));
        e.close();
        let rejoin = e.next("g");
        f["id"] = rejoin.id.clone().into();
        f["lease"] = "c".repeat(32).into();
        assert!(e.accept(&f.to_string(), &rejoin, "g", &view));
        let step = e.next("g");
        f["id"] = step.id.clone().into();
        f["seq"] = 1.into();
        f["tick"] = 438.into();
        f["players"][0]["z"] = 520000.into();
        f["players"][1]["z"] = (-520000).into();
        f["lease"] = "b".repeat(32).into();
        assert!(!e.accept(&f.to_string(), &step, "g", &view));
        f["lease"] = "c".repeat(32).into();
        f["collected"] = serde_json::json!([1]);
        assert!(!e.accept(&f.to_string(), &step, "g", &view));
        assert_eq!(e.frame.as_ref().unwrap().tick, 228);
        f["collected"] = serde_json::json!([0, 1]);
        assert!(e.accept(&f.to_string(), &step, "g", &view));
    }
    #[test]
    fn stale_calls_and_reordered_seats_cannot_replace_a_live_frame() {
        let view = |party: [&str; 2], me: &str| {
            let data = serde_json::json!({
                "ok":true,"game":"g","id":"x","me":me,"party":party,
                "friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]
            });
            View::read(&data.to_string(), "g", "x", None).unwrap()
        };
        let current = view(["a", "b"], "a");
        let mut online = Online::for_world("g", 5, 16, 1);
        let e = online.expedition.as_mut().unwrap();
        let old = e.next("g");
        let mut f = serde_json::json!({
            "ok":true,"game":"g","id":old.id,"me":"a","map":[5,16,1],
            "room":"a".repeat(32),"lease":"b".repeat(32),"seq":0,"tick":10,
            "won":false,"collected":[],"players":[
                {"id":"a","x":0,"z":0,"online":true},
                {"id":"b","x":0,"z":0,"online":true}]
        });
        e.close();
        assert!(!e.accept(&f.to_string(), &old, "g", &current));
        let join = e.next("g");
        assert!(!e.accept(&f.to_string(), &old, "g", &current));
        assert!(!e.accept(&f.to_string(), &join, "g", &current));
        assert!(e.frame.is_none());
        f["id"] = join.id.clone().into();
        assert!(e.accept(&f.to_string(), &join, "g", &current));

        let step = e.next("g");
        f["id"] = step.id.clone().into();
        f["seq"] = 1.into();
        // 乱序、跨步和旧身份都不能消费当前请求，原号仍可接收合法重试。
        for (seq, tick) in [(0, 10), (2, 11), (1, 9)] {
            f["seq"] = seq.into();
            f["tick"] = tick.into();
            assert!(!e.accept(&f.to_string(), &step, "g", &current));
        }
        f["tick"] = 10.into();
        f["players"][0]["x"] = 1.into();
        assert!(!e.accept(&f.to_string(), &step, "g", &current));
        f["players"][0]["x"] = 0.into();
        f["players"].as_array_mut().unwrap().swap(0, 1);
        assert!(!e.accept(&f.to_string(), &step, "g", &view(["b", "a"], "a")));
        f["players"].as_array_mut().unwrap().swap(0, 1);
        f["me"] = "b".into();
        assert!(!e.accept(&f.to_string(), &step, "g", &view(["a", "b"], "b")));
        assert_eq!(e.frame.as_ref().unwrap().seq, 0);
        f["me"] = "a".into();
        f["players"][1]["online"] = false.into();
        assert!(e.accept(&f.to_string(), &step, "g", &current));
        assert!(!e.accept(&f.to_string(), &step, "g", &current));
        let accepted = e.frame.as_ref().unwrap();
        assert_eq!((accepted.seq, accepted.tick), (1, 10));
        assert!(!accepted.players[1].online);
    }

    #[test]
    fn joystick_release_overwrites_queued_axis_and_old_rooms_never_apply() {
        let mut online = Online::for_world("g", 5, 16, 1);
        let view=View::read(r#"{"ok":true,"game":"g","id":"x","me":"a","party":["a","b"],"friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]}"#,"g","x",None).unwrap();
        let e = online.expedition.as_mut().unwrap();
        let join = e.next("g");
        let mut f = serde_json::json!({"ok":true,"game":"g","id":join.id,"me":"a","map":[5,16,1],
            "room":"a".repeat(32),"lease":"b".repeat(32),"seq":0,"tick":1,"won":false,
            "collected":[],"players":[{"id":"a","x":0,"z":0,"online":true},{"id":"b","x":0,"z":0,"online":true}]});
        assert!(e.accept(&f.to_string(), &join, "g", &view));
        // 固定在两次发送之间，无网络、凭据或设备请求。
        e.due = Instant::now() + Duration::from_secs(3600);
        assert!(online.world_frame([1., 0.]).is_some());
        assert_eq!(online.expedition.as_ref().unwrap().axis, [1000, 0]);
        assert!(online.world_frame([0., 0.]).is_some());
        assert_eq!(online.expedition.as_ref().unwrap().axis, [0, 0]);
        // 明确收到重连后的空轴心跳前，即使摇杆仍按下，也不能向旧房间续发移动。
        online.aligning = true;
        assert!(online.world_frame([1., 1.]).is_some());
        assert_eq!(online.expedition.as_ref().unwrap().axis, [0, 0]);
        online.retries = 1;
        assert_eq!(online.next_probe("explore_step"), Some("explore_step"));
        let e = online.expedition.as_mut().unwrap();
        let step = e.next("g");
        let body: serde_json::Value = serde_json::from_str(&step.body).unwrap();
        assert_eq!(body["dx"], 0);
        assert_eq!(body["dz"], 0);
        f["id"] = step.id.clone().into();
        f["seq"] = 1.into();
        f["room"] = "c".repeat(32).into();
        assert!(!e.accept(&f.to_string(), &step, "g", &view));
        assert!(online.leave_world());
    }
    #[test]
    fn party_limit_and_sequence_boundary_preserve_the_last_frame() {
        let mut online = Online::for_world("g", 5, 16, 1);
        let view = View::read(r#"{"ok":true,"game":"g","id":"x","me":"a","party":["a","b"],"friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]}"#,"g","x",None).unwrap();
        let e = online.expedition.as_mut().unwrap();
        let join = e.next("g");
        let mut f = serde_json::json!({"ok":true,"game":"g","id":join.id,"me":"a","map":[5,16,1],
            "room":"a".repeat(32),"lease":"b".repeat(32),"seq":0,"tick":1,"won":false,
            "collected":[],"players":[{"id":"a","x":0,"z":0,"online":true},{"id":"b","x":0,"z":0,"online":true}]});
        assert!(e.accept(&f.to_string(), &join, "g", &view));
        let step = e.next("g");
        f["id"] = step.id.clone().into();
        f["seq"] = (MAX_LIVE_SEQ + 1).into();
        f["tick"] = 2.into();
        assert!(!e.accept(&f.to_string(), &step, "g", &view));
        assert_eq!(e.frame.as_ref().unwrap().seq, 0);
        e.frame.as_mut().unwrap().seq = MAX_LIVE_SEQ;
        let bounded = e.next("g");
        let body: serde_json::Value = serde_json::from_str(&bounded.body).unwrap();
        assert_eq!(body["seq"], MAX_LIVE_SEQ);
    }
    #[test]
    fn social_party_above_four_cannot_enter_a_live_room() {
        let party = serde_json::json!(["a", "b", "c", "d", "e"]).to_string();
        let raw = format!(
            r#"{{"ok":true,"game":"g","id":"x","me":"a","party":{party},"friends":[],"blocked":[],"messages":[],"requests":[],"invites":[]}}"#
        );
        let view = View::read(&raw, "g", "x", None).unwrap();
        let mut online = Online::for_world("g", 5, 16, 1);
        let e = online.expedition.as_mut().unwrap();
        let join = e.next("g");
        let players: Vec<_> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| serde_json::json!({"id":id,"x":0,"z":0,"online":true}))
            .collect();
        let f = serde_json::json!({"ok":true,"game":"g","id":join.id,"me":"a","map":[5,16,1],
            "room":"a".repeat(32),"lease":"b".repeat(32),"seq":0,"tick":1,"won":false,"collected":[],
            "players":players});
        assert!(!e.accept(&f.to_string(), &join, "g", &view));
        assert!(e.frame.is_none());
    }
}
