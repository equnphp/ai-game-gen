//! 游戏内时钟是唯一时间源。设施只保留一名操作人，预约和进行中的制作都进入存档。
use super::tactics;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "SCHEDULE_RULES";
const LOCKED: &str = "SCHEDULE_LOCKED";
const BAG: &str = "INVENTORY_CAPACITY";
const BUSY: &str = "SCHEDULE_BUSY";
const MAX_TIME: u32 = 5_256_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    pub item: u16,
    pub count: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Station {
    pub id: u16,
    pub location: u16,
    /// 游戏分钟；允许跨午夜，如 1320～120。结束端不含。
    pub open: u16,
    pub close: u16,
    pub duration: u16,
    pub input: Stack,
    pub output: Stack,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Visit {
    pub from: u16,
    pub to: u16,
    pub location: u16,
    pub travel: u16,
    pub start: u16,
    pub end: u16,
    pub cost: u16,
    pub affinity: u16,
    pub grant: Option<Stack>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Battle {
    pub from: u16,
    pub win: u16,
    pub loss: u16,
    pub player_team: u8,
    pub board: tactics::Rules,
    pub reward: Option<Stack>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub minute: u32,
    pub stage: u16,
    pub capacity: u16,
    pub items: Vec<Stack>,
    pub workers: Vec<u16>,
    pub stations: Vec<Station>,
    pub visits: Vec<Visit>,
    pub battles: Vec<Battle>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Reserve { worker: u16, station: u16 },
    Cancel { worker: u16 },
    Close { station: u16 },
    Advance { minutes: u16 },
    Visit { index: u16 },
    Deploy { index: u16, party: Vec<u16> },
    Turn(tactics::Action),
}
#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub worker: u16,
    pub due: u32,
}
#[derive(Clone, Debug, Serialize, Default)]
pub struct Facility {
    pub line: VecDeque<u16>,
    pub job: Option<Job>,
    pub removed: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Encounter {
    pub index: u16,
    pub board: tactics::State,
}
#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub minute: u32,
    pub stage: u16,
    pub location: Option<u16>,
    pub affinity: u16,
    pub inventory: BTreeMap<u16, u16>,
    pub stations: BTreeMap<u16, Facility>,
    pub visits: BTreeSet<u16>,
    pub battles: BTreeSet<u16>,
    pub encounter: Option<Encounter>,
    /// 到期时缺料或满仓的排队者正常离队，保留具体原因。
    pub refused: BTreeMap<u16, &'static str>,
}
fn window(a: u16, b: u16) -> bool {
    a < 1440 && b <= 1440 && a != b
}
fn open(a: u16, b: u16, t: u32) -> bool {
    let m = (t % 1440) as u16;
    if a < b {
        a <= m && m < b
    } else {
        m >= a || m < b
    }
}
fn valid(s: &Stack) -> bool {
    s.item != 0 && s.count != 0
}
impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        let n = r.workers.iter().copied().collect::<BTreeSet<_>>();
        if r.minute > MAX_TIME
            || r.capacity == 0
            || n.len() != r.workers.len()
            || n.contains(&0)
            || n.len() > 64
            || r.items.len() > 512
            || r.stations.len() > 32
            || r.visits.len() > 256
            || r.battles.len() > 32
        {
            return Err(BAD);
        }
        let mut s = Self {
            minute: r.minute,
            stage: r.stage,
            location: None,
            affinity: 0,
            inventory: BTreeMap::new(),
            stations: BTreeMap::new(),
            visits: BTreeSet::new(),
            battles: BTreeSet::new(),
            encounter: None,
            refused: BTreeMap::new(),
        };
        for f in &r.stations {
            if f.id == 0
                || !window(f.open, f.close)
                || f.duration == 0
                || !valid(&f.input)
                || !valid(&f.output)
                || s.stations.insert(f.id, Facility::default()).is_some()
            {
                return Err(BAD);
            }
        }
        for item in &r.items {
            if !valid(item) {
                return Err(BAD);
            }
            s.add(r, item)?
        }
        for v in &r.visits {
            if v.from == v.to
                || !window(v.start, v.end)
                || v.cost == 0
                || v.grant.as_ref().is_some_and(|x| !valid(x))
            {
                return Err(BAD);
            }
        }
        for b in &r.battles {
            tactics::State::start(&b.board)?;
            if !b
                .board
                .units
                .iter()
                .any(|u| u.team == b.player_team && u.affinity == 0)
                || b.reward.as_ref().is_some_and(|x| !valid(x))
            {
                return Err(BAD);
            }
        }
        Ok(s)
    }
    fn occupied(&self, r: &Rules) -> u32 {
        // 既要能发放成品也要能取消退料。两者只预留较大一份，避免撤设施时吞料。
        let reserved: u32 = r
            .stations
            .iter()
            .filter(|f| self.stations[&f.id].job.is_some())
            .map(|f| u32::from(f.input.count.max(f.output.count)))
            .sum();
        reserved + self.inventory.values().map(|&v| u32::from(v)).sum::<u32>()
    }
    fn add(&mut self, r: &Rules, item: &Stack) -> Result<()> {
        if self.occupied(r) + u32::from(item.count) > u32::from(r.capacity) {
            return Err(BAG);
        }
        *self.inventory.entry(item.item).or_default() += item.count;
        Ok(())
    }
    fn try_start(&mut self, r: &Rules, f: &Station, worker: u16) -> Result<()> {
        if !open(f.open, f.close, self.minute) {
            return Err("SCHEDULE_CLOSED");
        }
        if self.inventory.get(&f.input.item).copied().unwrap_or(0) < f.input.count {
            return Err("INVENTORY_MISSING");
        }
        if self.occupied(r) + u32::from(f.output.count.saturating_sub(f.input.count))
            > u32::from(r.capacity)
        {
            return Err(BAG);
        }
        let due = self.minute + u32::from(f.duration);
        if due > MAX_TIME {
            return Err(LOCKED);
        }
        let stock = self.inventory.get_mut(&f.input.item).ok_or(BAG)?;
        *stock -= f.input.count;
        if *stock == 0 {
            self.inventory.remove(&f.input.item);
        }
        self.stations.get_mut(&f.id).ok_or(BAD)?.job = Some(Job { worker, due });
        Ok(())
    }
    fn next(&mut self, r: &Rules, f: &Station) -> Result<()> {
        while let Some(worker) = self.stations.get_mut(&f.id).ok_or(BAD)?.line.pop_front() {
            match self.try_start(r, f, worker) {
                Ok(()) => break,
                Err(e) => {
                    self.refused.insert(worker, e);
                }
            }
        }
        Ok(())
    }
    fn advance(&mut self, r: &Rules, minutes: u32) -> Result<()> {
        let until = self.minute + minutes;
        if minutes == 0 || until > MAX_TIME {
            return Err(LOCKED);
        }
        // 只跳到事件时刻。先发放同刻完成的全部成品，再按设施 ID 分配下一轮材料。
        while let Some(t) = self
            .stations
            .values()
            .filter_map(|s| s.job.as_ref().map(|j| j.due))
            .min()
            .filter(|&t| t <= until)
        {
            self.minute = t;
            let ready: Vec<_> = self
                .stations
                .iter()
                .filter(|(_, s)| s.job.as_ref().is_some_and(|j| j.due == t))
                .map(|(&id, _)| id)
                .collect();
            let mut done = vec![];
            for id in ready {
                let f = r.stations.iter().find(|f| f.id == id).ok_or(BAD)?;
                self.stations.get_mut(&id).ok_or(BAD)?.job = None;
                self.add(r, &f.output)?;
                done.push(f);
            }
            for f in done {
                self.next(r, f)?
            }
        }
        self.minute = until;
        Ok(())
    }
    fn reserve(&mut self, r: &Rules, w: u16, id: u16) -> Result<()> {
        let f = r.stations.iter().find(|f| f.id == id).ok_or(BAD)?;
        if !r.workers.contains(&w) || self.stations[&id].removed {
            return Err(LOCKED);
        }
        if self
            .stations
            .values()
            .any(|s| s.job.as_ref().is_some_and(|j| j.worker == w) || s.line.contains(&w))
        {
            return Err(BUSY);
        }
        self.refused.remove(&w);
        if self.stations[&id].job.is_some() {
            self.stations.get_mut(&id).ok_or(BAD)?.line.push_back(w);
            Ok(())
        } else {
            self.try_start(r, f, w)
        }
    }
    fn cancel(&mut self, r: &Rules, w: Option<u16>, id: Option<u16>) -> Result<()> {
        for f in &r.stations {
            let s = self.stations.get_mut(&f.id).ok_or(BAD)?;
            if let Some(worker) = w {
                if let Some(i) = s.line.iter().position(|&v| v == worker) {
                    s.line.remove(i);
                    return Ok(());
                }
                if !s.job.as_ref().is_some_and(|j| j.worker == worker) {
                    continue;
                }
            } else if id == Some(f.id) && !s.removed {
                s.removed = true;
                s.line.clear()
            } else {
                continue;
            }
            if s.job.take().is_some() {
                self.add(r, &f.input)?
            }
            return self.next(r, f);
        }
        Err(LOCKED)
    }
    fn visit(&mut self, r: &Rules, index: u16) -> Result<()> {
        let v = r.visits.get(index as usize).ok_or(BAD)?;
        if self.stage != v.from
            || self.visits.contains(&index)
            || !open(v.start, v.end, self.minute + u32::from(v.travel))
        {
            return Err(LOCKED);
        }
        self.advance(r, u32::from(v.travel) + u32::from(v.cost))?;
        if let Some(grant) = &v.grant {
            self.add(r, grant)?
        }
        self.affinity = self.affinity.checked_add(v.affinity).ok_or(BAD)?;
        self.stage = v.to;
        self.location = Some(v.location);
        self.visits.insert(index);
        Ok(())
    }
    fn deploy(&mut self, r: &Rules, index: u16, party: &[u16]) -> Result<()> {
        let b = r.battles.get(index as usize).ok_or(BAD)?;
        if b.from != self.stage
            || self.battles.contains(&index)
            || party.is_empty()
            || party.len() > 64
        {
            return Err(LOCKED);
        }
        // 战中不能腾空背包。部署前先为唯一战利品留位，避免胜利时被满仓永久卡住。
        if b.reward
            .as_ref()
            .is_some_and(|v| self.occupied(r) + u32::from(v.count) > u32::from(r.capacity))
        {
            return Err(BAG);
        }
        let mut board = b.board.clone();
        board.units.retain(|u| {
            u.team != b.player_team || party.contains(&u.id) && u.affinity <= self.affinity
        });
        if board
            .units
            .iter()
            .filter(|u| u.team == b.player_team)
            .count()
            != party.len()
        {
            return Err(LOCKED);
        }
        self.encounter = Some(Encounter {
            index,
            board: tactics::State::start(&board)?,
        });
        Ok(())
    }
    fn turn(&mut self, r: &Rules, input: &tactics::Action) -> Result<()> {
        let e = self.encounter.as_mut().ok_or(LOCKED)?;
        let index = e.index;
        let b = &r.battles[index as usize];
        e.board.apply(&b.board, input)?;
        if let Some(winner) = e.board.winner {
            self.encounter = None;
            if winner == b.player_team {
                if let Some(grant) = &b.reward {
                    self.add(r, grant)?
                }
                self.battles.insert(index);
                self.stage = b.win;
            } else {
                self.stage = b.loss;
            }
        }
        Ok(())
    }
    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        if self.encounter.is_some() && !matches!(a, Action::Turn(_)) {
            return Err(BUSY);
        }
        match a {
            Action::Reserve { worker, station } => self.reserve(r, *worker, *station),
            Action::Cancel { worker } => self.cancel(r, Some(*worker), None),
            Action::Close { station } => self.cancel(r, None, Some(*station)),
            Action::Advance { minutes } => self.advance(r, u32::from(*minutes)),
            Action::Visit { index } => self.visit(r, *index),
            Action::Deploy { index, party } => self.deploy(r, *index, party),
            Action::Turn(cmd) => self.turn(r, cmd),
        }
    }
}
