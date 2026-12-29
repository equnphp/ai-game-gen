//! 可复用的原生玩法执行器。指令只携带意图，不能从客户端直接灌入胜负、血量或存档状态。
//! 运行代以项目、快照和规则为边界。离线重开从同一份初始配置重放，不信任外部提供的状态树。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

mod activities;
#[cfg(test)]
mod arena_pad_tests;
#[cfg(any(target_os = "android", test))]
pub(crate) mod board_pick;
#[cfg(test)]
mod chapter_matrix_tests;
#[cfg(test)]
mod combat_param_tests;
pub mod control_copy;
mod controls;
mod counter;
#[cfg(test)]
mod course_tests;
#[cfg(test)]
mod course_tuning_tests;
pub(crate) mod deck;
#[cfg(test)]
mod deck_config_tests;
#[cfg(test)]
mod deck_flow_tests;
pub(crate) mod deck_guard;
mod drive;
mod expedition;
#[cfg(test)]
mod expedition_tests;
#[cfg(test)]
mod platform_challenge_tests;
#[cfg(test)]
mod playable_tests;
#[cfg(test)]
mod playbook_regression;
mod sequence;
#[cfg(test)]
mod sequence_gameplay_tests;
#[cfg(test)]
mod sequence_tests;
pub(crate) mod sword_pose;
mod turns;
pub use controls::Pad;
mod arcade;
pub mod arena;
pub mod assembly;
pub mod blueprint;
pub mod campaign;
pub mod duel;
pub(crate) mod field_motion;
#[cfg(test)]
mod field_motion_tests;
pub(crate) mod field_pose;
pub mod genre;
pub mod landing;
pub mod parameters;
pub mod platform;
mod presentation;
#[cfg(test)]
mod squad_tests;
#[cfg(any(target_os = "android", test))]
pub(crate) mod tap_jump;
pub use presentation::{ObjectKind, Pose};
pub mod road;
#[cfg(test)]
mod spatial_tests;
pub mod sports;
pub mod story;
pub mod tactics;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "GAMEPLAY_FORMAT";
const LIMIT: &str = "GAMEPLAY_LIMIT";
const WRONG: &str = "GAMEPLAY_BINDING";
const ORDER: &str = "GAMEPLAY_SEQUENCE";
const MISMATCH: &str = "GAMEPLAY_RULE_MISMATCH";
const MAX_RULE_BYTES: usize = 512 * 1024;
const MAX_ACTION_BYTES: usize = 4096;
const MAX_LOG: usize = 8 * 1024 * 1024;
pub(crate) const SAVE_BYTES: usize = MAX_LOG + 1024;
const MAX_STEPS: u32 = 216_000;
const FORMAT: &str = "gg-gameplay-replay/1";

/// 共用一套世界坐标。2.5D 保留高度和遮挡排序需要的深度，3D 留给宿主的透视相机。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum View {
    Side,
    Top,
    Isometric,
    Spatial,
}
impl View {
    pub fn project(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Side => [x, -y, z],
            Self::Top => [x, z, y],
            Self::Isometric => [(x - z) * 0.8660254037844386, (x + z) * 0.5 - y, x + y + z],
            Self::Spatial => [x, y, z],
        }
    }
}

// 三个枚举必须同时登记。未知或不匹配的指令不能静默回退为另一种玩法。
macro_rules! modes{
    ($($id:ident:$name:ident),+ $(,)?)=>{
        #[derive(Debug,Clone,Serialize,Deserialize)]
        #[serde(deny_unknown_fields)]
        pub enum Rules{$($id($name::Rules)),+}
        #[derive(Debug,Clone,Serialize,Deserialize)]
        #[serde(deny_unknown_fields)]
        pub enum Action{$($id($name::Action)),+}
        #[derive(Clone,Serialize)]
        pub enum Frame{$($id($name::State)),+}
        impl Rules{
            fn start(&self)->Result<Frame>{
                match self{$(Self::$id(r)=>Ok(Frame::$id($name::State::start(r)?))),+}
            }
            fn perform(&self,frame:&mut Frame,input:&Action)->Result<()>{
                match (self,frame,input){
                    $((Self::$id(r),Frame::$id(s),Action::$id(a))=>s.apply(r,a),)+
                    _=>Err(MISMATCH)
                }
            }
        }
    };
}
modes!(Tactics:tactics,Campaign:campaign,Arena:arena,Sports:sports,Platform:platform,Duel:duel,Road:road,Assembly:assembly,Story:story);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Game {
    pub project: Uuid,
    pub snapshot: Uuid,
    pub view: View,
    pub rules: Rules,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub run: Uuid,
    pub sequence: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub expected: Cursor,
    pub action: Action,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub committed: Cursor,
    pub duplicate: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    count: u32,
    action: Action,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    format: String,
    binding: [u8; 32],
    run: Uuid,
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    replay: Replay,
    checksum: [u8; 32],
}

pub struct Session {
    game: Arc<Game>,
    frame: Frame,
    cursor: Cursor,
    binding: [u8; 32],
    entries: Vec<Entry>,
    ends: Vec<u32>,
    size: usize,
    last: Vec<u8>,
}
fn bytes<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| BAD)
}
fn digest<T: Serialize>(value: &T) -> Result<[u8; 32]> {
    Ok(Sha256::digest(bytes(value)?).into())
}
fn parse<T: serde::de::DeserializeOwned>(raw: &[u8], cap: usize) -> Result<T> {
    if raw.len() > cap {
        return Err(LIMIT);
    }
    serde_json::from_slice(raw).map_err(|_| BAD)
}
impl Game {
    pub fn decode(raw: &[u8]) -> Result<Self> {
        parse(raw, MAX_RULE_BYTES)
    }
    pub fn start(self, run: Uuid) -> Result<Session> {
        if self.project.is_nil() || self.snapshot.is_nil() || run.is_nil() {
            return Err(WRONG);
        }
        let data = bytes(&self)?;
        if data.len() > MAX_RULE_BYTES {
            return Err(LIMIT);
        }
        let frame = self.rules.start()?;
        Ok(Session {
            game: Arc::new(self),
            frame,
            cursor: Cursor { run, sequence: 0 },
            binding: Sha256::digest(data).into(),
            entries: vec![],
            ends: vec![],
            size: 0,
            last: vec![],
        })
    }
    /// 校验和只检测损坏；宿主仍负责验明工程身份和存档来源，不能把它当作联网授权。
    pub fn resume(self, run: Uuid, raw: &[u8]) -> Result<Session> {
        let save: Save = parse(raw, SAVE_BYTES)?;
        let log = save.replay;
        let mut result = self.start(run)?;
        if log.format != FORMAT
            || log.binding != result.binding
            || log.run != run
            || digest(&log)? != save.checksum
        {
            return Err(WRONG);
        }
        let mut total = 0;
        for entry in &log.entries {
            if entry.count == 0 || entry.count > MAX_STEPS - total {
                return Err(LIMIT);
            }
            total += entry.count;
        }
        for Entry { count, action } in log.entries {
            let mut request = Request {
                expected: result.cursor,
                action,
            };
            for _ in 0..count {
                request.expected = result.cursor;
                result.advance(&request)?;
            }
        }
        Ok(result)
    }
}
impl Session {
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }
    pub fn frame(&self) -> &Frame {
        &self.frame
    }
    pub fn view(&self) -> View {
        match (&self.game.rules, &self.frame) {
            (Rules::Story(r), Frame::Story(s)) => r.scenes[s.scene as usize].view,
            _ => self.game.view,
        }
    }
    // 查询始终绑定当前章节的规则，不能拿旧区域的地形或 AP 预算解释新帧。
    pub(crate) fn active(&self) -> (&Rules, &Frame) {
        match (&self.game.rules, &self.frame) {
            (Rules::Story(r), Frame::Story(s)) => (&r.scenes[s.scene as usize].rules, &s.current),
            other => other,
        }
    }
    pub fn preview(&self, request: &Request) -> Result<Frame> {
        if request.expected != self.cursor {
            return Err(ORDER);
        }
        if bytes(&request.action)?.len() > MAX_ACTION_BYTES {
            return Err(LIMIT);
        }
        self.candidate(&request.action)
    }
    fn candidate(&self, input: &Action) -> Result<Frame> {
        let mut next = self.frame.clone();
        self.game.rules.perform(&mut next, input)?;
        Ok(next)
    }
    pub fn execute_json(&mut self, raw: &[u8]) -> Result<Receipt> {
        self.advance(&parse(raw, MAX_ACTION_BYTES + 256)?)
    }
    pub fn advance(&mut self, request: &Request) -> Result<Receipt> {
        let old = request.expected;
        if old.run != self.cursor.run || old.sequence > self.cursor.sequence {
            return Err(ORDER);
        }
        let encoded = bytes(&request.action)?;
        if encoded.len() > MAX_ACTION_BYTES {
            return Err(LIMIT);
        }
        if old.sequence < self.cursor.sequence {
            // 即使后续指令已经提交，迟到的相同请求仍回原游标，不再扣资源。
            let i = self.ends.partition_point(|&v| v <= old.sequence);
            if bytes(&self.entries[i].action)? != encoded {
                return Err("GAMEPLAY_REPLAY_CONFLICT");
            }
            return Ok(Receipt {
                committed: Cursor {
                    run: old.run,
                    sequence: old.sequence + 1,
                },
                duplicate: true,
            });
        }
        let repeat = self.last == encoded;
        let growth = if repeat { 0 } else { encoded.len() + 32 };
        if self.cursor.sequence >= MAX_STEPS || self.size + growth > MAX_LOG {
            return Err(LIMIT);
        }
        let next = self.candidate(&request.action)?;
        let sequence = self.cursor.sequence + 1;
        if repeat {
            let i = self.entries.len() - 1;
            self.entries[i].count += 1;
            self.ends[i] = sequence;
        } else {
            self.entries.push(Entry {
                count: 1,
                action: request.action.clone(),
            });
            self.ends.push(sequence);
            self.size += growth;
            self.last = encoded;
        }
        self.frame = next;
        self.cursor.sequence = sequence;
        Ok(Receipt {
            committed: self.cursor,
            duplicate: false,
        })
    }
    pub fn save(&self) -> Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Borrowed<'a> {
            format: &'static str,
            binding: [u8; 32],
            run: Uuid,
            entries: &'a [Entry],
        }
        #[derive(Serialize)]
        struct Output<'a> {
            replay: Borrowed<'a>,
            checksum: [u8; 32],
        }
        let replay = Borrowed {
            format: FORMAT,
            binding: self.binding,
            run: self.cursor.run,
            entries: &self.entries,
        };
        let checksum = digest(&replay)?;
        bytes(&Output { replay, checksum })
    }
    pub(crate) fn board(&self) -> Result<(&tactics::Rules, &tactics::State)> {
        match self.active() {
            (Rules::Tactics(r), Frame::Tactics(s)) => Ok((r, s)),
            (Rules::Campaign(r), Frame::Campaign(s)) => {
                let e = s.encounter.as_ref().ok_or(MISMATCH)?;
                Ok((&r.battles[e.index as usize].board, &e.board))
            }
            _ => Err(MISMATCH),
        }
    }
    pub fn reachable(&self, unit: u16) -> Result<Vec<(u16, u16)>> {
        let (r, s) = self.board()?;
        s.range(r, unit)
    }
    pub fn route(&self, unit: u16, to: u16) -> Result<tactics::Reach> {
        let (r, s) = self.board()?;
        s.preview(r, unit, to)
    }
}
