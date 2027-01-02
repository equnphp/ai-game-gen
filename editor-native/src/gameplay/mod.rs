//! 可复用的原生玩法执行器。指令只携带意图，不能从客户端直接灌入胜负、血量或存档状态。
//! 运行代以项目、快照和规则为边界。离线重开从同一份初始配置重放，不信任外部提供的状态树。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

pub(crate) mod balance;
pub mod hud;
pub(crate) mod hud_live;
pub(crate) mod hud_layout;
pub(crate) mod hud_tiles;
pub(crate) mod hud_bands;
pub(crate) mod hud_meter;
pub(crate) mod hud_menu;
pub(crate) mod hud_drag;
pub(crate) mod hud_canvas;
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
pub mod career;
#[cfg(test)]
mod career_tests;
#[cfg(test)]
mod cup_tests;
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
pub(crate) mod encounter;
pub(crate) mod encounter_copy;
pub(crate) mod guide;
pub(crate) mod resident;
pub(crate) mod resident_chat;
pub(crate) mod social;
pub(crate) mod social_copy;
#[cfg(test)]
mod resident_flow_tests;
mod guide_runtime;
pub(crate) mod guide_copy;
#[cfg(test)]
mod guide_flow_tests;
#[cfg(test)]
mod encounter_flow_tests;
pub(crate) mod chain;
mod chain_validation;
pub(crate) mod chain_copy;
#[cfg(test)]
mod chain_flow_tests;
pub(crate) mod quest;
pub(crate) mod quest_copy;
#[cfg(test)]
mod quest_flow_tests;
#[cfg(test)]
mod quest_route_tests;
#[cfg(test)]
mod quest_spec_tests;
#[cfg(test)]
mod replay_batch_tests;
mod sequence;
pub(crate) mod flow;
pub(crate) mod flow_copy;
pub(crate) mod online_copy;
pub(crate) mod flow_goal;
mod population;
mod community;
#[cfg(test)]
mod community_tests;
mod relations;
mod recollections;
mod semantic_index;
#[cfg(test)]
mod flow_tests;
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
#[cfg(test)]
mod live_field_tests;
#[cfg(test)]
mod squad_replay_tests;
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
        pub enum Action{$($id($name::Action)),+, Career(career::Order)}
        #[derive(Clone,Serialize)]
        pub enum Frame{$($id($name::State)),+}
        impl Rules{
            fn start(&self)->Result<Frame>{
                match self{$(Self::$id(r)=>Ok(Frame::$id($name::State::start(r)?))),+}
            }
            fn perform(&self,frame:&mut Frame,input:&Action)->Result<()>{
                if let Action::Career(order) = input {
                    return career::apply(self, frame, *order);
                }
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
    // 旧回放省略字段。显式 null 和未知策略都不能被当成旧版本。
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_squad_ai")]
    squad_ai: Option<u8>,
}
fn read_squad_ai<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<u8>, D::Error> {
    u8::deserialize(d).map(Some)
}

// 小队目标分配在固定步内部计算，无法像战棋和格斗那样从已记录的动作直接恢复。
// 跨幕对局在开始时绑定整部作品，不能等到第一次进入战场才改变存档身份。
fn squad_version(rules: &Rules) -> Option<u8> {
    // 只有高级协同改变决策。基础小队仍写第二版，混合作品按全篇需要取最高版本。
    let policy = |r: &Rules| match r {
        Rules::Arena(a) => a.squad.map(|style| match style { 4 => 5, 3 => 4, 2 => 3, _ => 2 }),
        _ => None,
    };
    match rules {
        Rules::Story(story) => story.scenes.iter().filter_map(|s| policy(&s.rules)).max(),
        r => policy(r),
    }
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
    squad_ai: Option<u8>,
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
            squad_ai: squad_version(&self.rules),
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
            // 三人护卫和职业分工各自从独立版本起步，旧策略或缺字段均不能降级。
            || (matches!(result.squad_ai, Some(4 | 5)) && log.squad_ai != result.squad_ai)
            // 第三版作品可以恢复历史第二版输入，但整局都必须留在原策略上。
            || (log.squad_ai.is_some()
                && log.squad_ai != result.squad_ai
                && (log.squad_ai, result.squad_ai) != (Some(2), Some(3)))
            || digest(&log)? != save.checksum
        {
            return Err(WRONG);
        }
        // 旧局续玩仍沿用原策略，避免升级后下一次读档重算出另一份击杀或结局。
        result.squad_ai = log.squad_ai;
        let mut total = 0;
        for entry in &log.entries {
            if entry.count == 0 || entry.count > MAX_STEPS - total {
                return Err(LIMIT);
            }
            total += entry.count;
        }
        for Entry { count, action } in log.entries {
            // 临时会话从未发布，任意一步失败直接丢弃整份结果。只省下重复编码和帧复制，
            // 所有物理、AI、发奖和失败检查仍按原顺序逐步执行，不能跳步或信任输入分段。
            let encoded = bytes(&action)?;
            let growth = result.log_growth(&encoded, count)?;
            arena::State::with_squad_policy(result.squad_ai, || -> Result<()> {
                for _ in 0..count {
                    result.game.rules.perform(&mut result.frame, &action)?;
                }
                Ok(())
            })?;
            result.record_run(&action, encoded, count, growth);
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
        arena::State::with_squad_policy(self.squad_ai, || {
            self.game.rules.perform(&mut next, input)
        })?;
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
        let growth = self.log_growth(&encoded, 1)?;
        // 在线指令仍使用候选帧，失败时不改变当前可见状态或日志。
        self.frame = self.candidate(&request.action)?;
        self.record_run(&request.action, encoded, 1, growth);
        Ok(Receipt {
            committed: self.cursor,
            duplicate: false,
        })
    }
    fn log_growth(&self, encoded: &[u8], count: u32) -> Result<usize> {
        if count == 0
            || count > MAX_STEPS - self.cursor.sequence
            || encoded.len() > MAX_ACTION_BYTES
        {
            return Err(LIMIT);
        }
        let growth = if self.last == encoded {
            0
        } else {
            encoded.len() + 32
        };
        if self.size + growth > MAX_LOG {
            return Err(LIMIT);
        }
        Ok(growth)
    }
    // 在线追加与读档共用同一个分段规则，保持旧版的存档字节和迟到请求定位。
    fn record_run(&mut self, action: &Action, encoded: Vec<u8>, count: u32, growth: usize) {
        let sequence = self.cursor.sequence + count;
        if growth == 0 {
            let i = self.entries.len() - 1;
            self.entries[i].count += count;
            self.ends[i] = sequence;
        } else {
            self.entries.push(Entry {
                count,
                action: action.clone(),
            });
            self.ends.push(sequence);
            self.size += growth;
            self.last = encoded;
        }
        self.cursor.sequence = sequence;
    }
    pub fn save(&self) -> Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Borrowed<'a> {
            format: &'static str,
            binding: [u8; 32],
            run: Uuid,
            entries: &'a [Entry],
            #[serde(skip_serializing_if = "Option::is_none")]
            squad_ai: Option<u8>,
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
            squad_ai: self.squad_ai,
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

#[cfg(test)]
mod genre_series_tests;
#[cfg(test)]
mod structure_tests;
#[cfg(test)]
mod series_play_tests;
#[cfg(test)]
mod series_strategy_tests;
#[cfg(test)]
mod series_action_tests;
