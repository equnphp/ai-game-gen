//! 原生玩法的采用簿和进度。宿主负责提供受管目录与当前工程分支。
//! 采用只追加版本，进度仅保存 Session 生成的输入回放，不接受外部帧或路径。
use super::slot_store::SlotStore;
#[path = "play_replay.rs"]
mod play_replay;
#[path = "play_book/ui.rs"]
mod ui;
#[path="play_book/ui_art.rs"]
mod ui_art;
#[path = "play_book/preview.rs"]
mod preview;
pub(crate) use preview::AuthorPreview;
use crate::gameplay::{Cursor, Session, blueprint::Spec};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

const INVALID: &str = "PLAY_BOOK_INVALID";
const STALE: &str = "PLAY_BOOK_CHANGED";
const CONFLICT: &str = "PLAY_PROPOSAL_CONFLICT";
const OLD_RUN: &str = "PLAY_CHECKPOINT_STALE";
const WRONG: &str = "PLAY_BINDING_MISMATCH";
const EMPTY: &str = "PLAY_EDITION_REQUIRED";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edition {
    pub version: u64,
    pub source: String,
    pub proposal: Uuid,
    pub spec: Spec,
    pub snapshot: Uuid,
}

pub(crate) struct Book {
    root: PathBuf,
    project: Uuid,
    key: String,
    head: Option<Edition>,
    // 仅用于复核联合采用前读过的界面头，不参与 Edition 序列化或进度寻址。
    observed_ui: Mutex<Option<(Uuid, u64, String)>>,
    // 同一 Book 最近一次成功打开的局才可保存。另一 Book 还须通过磁盘代次比较。
    writer: Mutex<Option<Writer>>,
}

struct Writer {
    run: Uuid,
    binding: [u8; 32],
    seen: Option<(u64, [u8; 32])>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Progress {
    cursor: Cursor,
    replay: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot<T> {
    key: String,
    generation: u64,
    value: T,
    checksum: [u8; 32],
}

fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, &'static str> {
    serde_json::to_vec(value).map_err(|_| INVALID)
}

fn key<T: Serialize>(value: &T) -> Result<String, &'static str> {
    Ok(format!("{:x}", Sha256::digest(json(value)?)))
}

impl<T: Serialize> Slot<T> {
    fn digest(key: &str, generation: u64, value: &T) -> Result<[u8; 32], &'static str> {
        Ok(Sha256::digest(json(&(key, generation, value))?).into())
    }

    fn stamp(&self) -> (u64, [u8; 32]) {
        (self.generation, self.checksum)
    }

    fn write(
        store: &SlotStore,
        key: &str,
        generation: u64,
        value: T,
    ) -> Result<Self, &'static str> {
        let slot = Self {
            key: key.into(),
            generation,
            checksum: Self::digest(key, generation, &value)?,
            value,
        };
        let bytes = json(&slot)?;
        let parity = (generation % 2) as usize;
        // SlotStore 在临时文件同步后原子替换，超出单槽 4 MiB 时保留原有两槽。
        store.replace(parity, &bytes)?;
        if store.read(parity)?.as_deref() != Some(bytes.as_slice()) {
            return Err(INVALID);
        }
        Ok(slot)
    }
}

impl<T: Serialize + DeserializeOwned> Slot<T> {
    fn read(store: &SlotStore, key: &str) -> Result<Option<Self>, &'static str> {
        let mut present = false;
        let mut best: Option<Self> = None;
        for parity in 0..2 {
            let Some(bytes) = store.read(parity)? else {
                continue;
            };
            present = true;
            let Ok(slot) = serde_json::from_slice::<Self>(&bytes) else {
                continue;
            };
            if slot.checksum != Self::digest(&slot.key, slot.generation, &slot.value)? {
                continue;
            }
            // 损坏的槽可以回退。封印完好却来自另一工程、分支或版本时禁止串用。
            if slot.key != key {
                return Err(WRONG);
            }
            if slot.generation == 0 || slot.generation % 2 != parity as u64 {
                return Err(INVALID);
            }
            if let Some(other) = &best {
                if other.generation.abs_diff(slot.generation) != 1 {
                    return Err(INVALID);
                }
                if other.generation > slot.generation {
                    continue;
                }
            }
            best = Some(slot);
        }
        if present && best.is_none() {
            return Err(INVALID);
        }
        Ok(best)
    }
}

fn history(store: &SlotStore, key: &str) -> Result<Vec<Edition>, &'static str> {
    let Some(slot) = Slot::<Vec<Edition>>::read(store, key)? else {
        return Ok(Vec::new());
    };
    let mut proposals = HashSet::new();
    let mut snapshots = HashSet::new();
    if slot.generation != slot.value.len() as u64 {
        return Err(INVALID);
    }
    for (i, edition) in slot.value.iter().enumerate() {
        if edition.version != i as u64 + 1
            || edition.source.trim().is_empty()
            || edition.proposal.is_nil()
            || edition.snapshot.is_nil()
            || !proposals.insert(edition.proposal)
            || !snapshots.insert(edition.snapshot)
        {
            return Err(INVALID);
        }
        edition.spec.validate()?;
    }
    Ok(slot.value)
}

// 只读 gg-gameplay-replay/1 的绑定及游标前缀。完整校验与实际重放仍由 Game::resume 负责。
// 不能仅比较步数，同一局恢复两次后，较长的分歧路线也可能覆盖已经提交的动作。
#[derive(Deserialize)]
struct Log {
    replay: Replay,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    format: String,
    binding: [u8; 32],
    run: Uuid,
    entries: Vec<Span>,
    // 旧档省略策略号。显式 null 不能把新版小队逻辑伪装成旧版。
    #[serde(default, deserialize_with = "read_squad_ai")]
    squad_ai: Option<u8>,
}

fn read_squad_ai<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    u8::deserialize(d).map(Some)
}

#[derive(Deserialize, PartialEq)]
struct Span {
    count: u32,
    #[serde(deserialize_with = "action_digest")]
    action: [u8; 32],
}

// 两份长回放逐项解码，只保留动作摘要，避免在手机上同时展开两棵完整的 JSON 树。
fn action_digest<'de, D: serde::Deserializer<'de>>(input: D) -> Result<[u8; 32], D::Error> {
    let action = crate::gameplay::Action::deserialize(input)?;
    let bytes = serde_json::to_vec(&action).map_err(serde::de::Error::custom)?;
    Ok(Sha256::digest(bytes).into())
}

impl Progress {
    fn checked_replay(&self, writer: &Writer) -> Result<Replay, &'static str> {
        let log = serde_json::from_str::<Log>(&self.replay)
            .map_err(|_| INVALID)?
            .replay;
        if log.format != "gg-gameplay-replay/1"
            || log.squad_ai.is_some_and(|version| !matches!(version, 2..=5))
            || log.binding != writer.binding
            || log.run != writer.run
            || log.run != self.cursor.run
        {
            return Err(WRONG);
        }
        let steps = log.entries.iter().try_fold(0u32, |n, row| {
            if row.count == 0 {
                None
            } else {
                n.checked_add(row.count)
            }
        });
        if steps != Some(self.cursor.sequence) {
            return Err(INVALID);
        }
        Ok(log)
    }

    fn check_extension(&self, writer: &Writer, prior: Option<&Self>) -> Result<(), &'static str> {
        let next = self.checked_replay(writer)?;
        let Some(old) = prior.filter(|p| p.cursor.run == self.cursor.run) else {
            // 只有显式 restart 或原先无进度时，才持有与旧存档不同的运行号。
            return Ok(());
        };
        if old.cursor.sequence >= self.cursor.sequence {
            return Err(OLD_RUN);
        }
        let previous = old.checked_replay(writer)?;
        // 同一局即便输入前缀相同，小队决策算法改变也会重算出不同后果。
        if previous.squad_ai != next.squad_ai {
            return Err(OLD_RUN);
        }
        let entries = next.entries;
        if let Some((last, prefix)) = previous.entries.split_last() {
            // 连续相同动作会合并计数，旧末项可增长，之前各项必须完全相同。
            if !entries.starts_with(prefix)
                || entries
                    .get(prefix.len())
                    .is_none_or(|row| row.action != last.action || row.count < last.count)
            {
                return Err(OLD_RUN);
            }
        }
        Ok(())
    }
}

impl Book {
    pub(crate) fn open(root: &Path, project: Uuid, branch: &str) -> Result<Self, &'static str> {
        if project.is_nil() || branch.trim().is_empty() {
            return Err(INVALID);
        }
        let key = key(&("gg-play-book/1", project, branch))?;
        let store = SlotStore::open(root, &key)?;
        let head = history(&store, &key)?.pop();
        let book = Self {
            root: root.to_owned(),
            project,
            key,
            head,
            observed_ui: Mutex::new(None),
            writer: Mutex::new(None),
        };
        // 联合候选可能直接从预览采用。打开时在同一玩法锁下记住当前 UI 头。
        ui::observe_open(&book)?;
        Ok(book)
    }

    // 试玩中的模型回合不能跨工程或分支复用，已采用版本也要检查。
    pub(crate) fn matches_scope(&self, project: Uuid, branch: &str) -> bool {
        project == self.project
            && key(&("gg-play-book/1", project, branch)).is_ok_and(|k| k == self.key)
    }
    pub(crate) fn current(&self) -> Option<&Edition> {
        self.head.as_ref()
    }

    pub(crate) fn adopt(
        &mut self,
        expected: u64,
        source: &str,
        proposal: Uuid,
        spec: Spec,
    ) -> Result<(), &'static str> {
        if source.trim().is_empty() || proposal.is_nil() {
            return Err(INVALID);
        }
        spec.validate()?;
        let store = SlotStore::open(&self.root, &self.key)?;
        let editions = history(&store, &self.key)?;
        let version = expected.checked_add(1).ok_or(STALE)?;
        // 同一原号不能把准备中的联合提案降级为单独玩法采用。
        if ui::prepared(self, proposal)?.is_some() {
            return Err(CONFLICT);
        }
        if let Some(old) = editions.iter().find(|v| v.proposal == proposal) {
            if old.source != source || old.spec != spec {
                return Err(CONFLICT);
            }
            if old.version != version || editions.last() != Some(old) {
                return Err(STALE);
            }
            // 同一请求在改名后丢失回执时，补同步即可。再次采用不能重置进行中的局。
            store.sync_directory()?;
            if self.current() != Some(old) {
                self.head = Some(old.clone());
                self.writer = Mutex::new(None);
            }
            return Ok(());
        }
        if expected != editions.len() as u64 || editions.last() != self.current() {
            return Err(STALE);
        }
        ui::allow_plain_change(self)?;
        let snapshot = Uuid::new_v4();
        // 规则能生成且能真正开局，才允许替换当前采用版。
        spec.game(self.project, snapshot)?.start(Uuid::new_v4())?;
        self.publish(
            &store,
            editions,
            Edition {
                version,
                source: source.into(),
                proposal,
                spec,
                snapshot,
            },
        )
    }

    // 玩法簿是唯一可见切换点。调用者已验证并一直持有同一把玩法簿锁。
    fn publish(
        &mut self,
        store: &SlotStore,
        mut editions: Vec<Edition>,
        next: Edition,
    ) -> Result<(), &'static str> {
        let version = next.version;
        editions.push(next);
        let written = Slot::write(store, &self.key, version, editions)?;
        let mut check = history(store, &self.key)?;
        if check != written.value {
            return Err(INVALID);
        }
        self.head = check.pop();
        self.observed_ui = Mutex::new(None);
        self.writer = Mutex::new(None);
        Ok(())
    }

    // 持有版本簿锁直到进度操作完成，防止在核对版本和写入之间发生采用。
    fn slots(&self) -> Result<(SlotStore, SlotStore, String), &'static str> {
        let edition = self.current().ok_or(EMPTY)?;
        let book = SlotStore::open(&self.root, &self.key)?;
        if history(&book, &self.key)?.last() != Some(edition) {
            return Err(STALE);
        }
        let key = key(&("gg-play-progress/1", &self.key, edition))?;
        let saves = SlotStore::open(&self.root, &key)?;
        Ok((book, saves, key))
    }

    fn begin(&self, restart: bool) -> Result<Session, &'static str> {
        let edition = self.current().ok_or(EMPTY)?;
        let (_book, saves, key) = self.slots()?;
        let prior = Slot::<Progress>::read(&saves, &key)?;
        let game = edition.spec.game(self.project, edition.snapshot)?;
        // 与 Game::start 同源，校验时只读 Session::save，不在每次存档时重跑全部固定步。
        let binding = Sha256::digest(json(&game)?).into();
        let session = match prior.as_ref() {
            Some(row) if !restart => {
                let saved = &row.value;
                let bytes = play_replay::decode(&saved.replay, !edition.spec.chapters.is_empty())?;
                let restored = game.resume(saved.cursor.run, bytes.as_ref())?;
                if restored.cursor() != saved.cursor {
                    return Err(INVALID);
                }
                restored
            }
            _ => game.start(Uuid::new_v4())?,
        };
        *self.writer.lock().map_err(|_| INVALID)? = Some(Writer {
            run: session.cursor().run,
            binding,
            seen: prior.as_ref().map(Slot::stamp),
        });
        Ok(session)
    }

    pub(crate) fn resume(&self) -> Result<Session, &'static str> {
        self.begin(false)
    }

    pub(crate) fn restart(&self) -> Result<Session, &'static str> {
        self.begin(true)
    }

    /// 请保留调用 resume 或 restart 的原 Book 实例。重开 Book 后需先重新恢复。
    pub(crate) fn checkpoint(&self, session: &Session) -> Result<(), &'static str> {
        let (_book, saves, key) = self.slots()?;
        let mut guard = self.writer.lock().map_err(|_| INVALID)?;
        let writer = guard.as_mut().ok_or(OLD_RUN)?;
        if session.cursor().run != writer.run {
            return Err(OLD_RUN);
        }
        let next = Progress {
            cursor: session.cursor(),
            replay: String::from_utf8(session.save()?).map_err(|_| INVALID)?,
        };
        let multi = !self.current().ok_or(EMPTY)?.spec.chapters.is_empty();
        let prior = Slot::<Progress>::read(&saves, &key)?;
        let stamp = prior.as_ref().map(Slot::stamp);
        // 先验证磁盘原件并记住真实代次，再还原进度。前缀与幂等判断永远比较未压缩内容。
        let prior = prior
            .map(|row| -> Result<Progress, &'static str> {
                let mut p = row.value;
                if let std::borrow::Cow::Owned(bytes) = play_replay::decode(&p.replay, multi)? {
                    p.replay = String::from_utf8(bytes).map_err(|_| INVALID)?;
                }
                Ok(p)
            })
            .transpose()?;
        let generation = writer
            .seen
            .map_or(0, |s| s.0)
            .checked_add(1)
            .ok_or(INVALID)?;
        if prior.as_ref() == Some(&next)
            && (stamp == writer.seen || stamp.is_some_and(|v| v.0 == generation))
        {
            // 允许同一批字节补确认，不能借重试覆盖别人已提交的不同进度。
            saves.sync_directory()?;
            writer.seen = stamp;
            return Ok(());
        }
        if stamp != writer.seen {
            return Err(OLD_RUN);
        }
        next.check_extension(writer, prior.as_ref())?;
        drop(prior);
        let next = play_replay::prepare(&key, generation, next, multi)?;
        let saved = Slot::write(&saves, &key, generation, next)?;
        writer.seen = Some(saved.stamp());
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use super::*;
    use crate::{
        gameplay::{Action, Request, View, campaign},
        motion_snapshot::resume_tests::TempRoot,
    };

    fn spec() -> Spec {
        Spec {
            title: "小工坊".into(),
            parameters: Default::default(),
            chapters: vec![],
            genre: 1,
            view: View::Top,
            seed: 7,
            difficulty: 2,
            length: 3,
        }
    }

    fn advance(session: &mut Session, minutes: u16) {
        session
            .advance(&Request {
                expected: session.cursor(),
                action: Action::Campaign(campaign::Action::Advance { minutes }),
            })
            .unwrap();
    }

    #[test]
    fn both_escort_versions_checkpoint_and_reopen_after_real_input() {
        use crate::gameplay::Pad;
        for (style, version) in [(3, 4), (4, 5)] {
            let root = TempRoot::new();
            let project = Uuid::new_v4();
            let mut book = Book::open(&root.0, project, "main").unwrap();
            let mut level = Spec { genre: 11, ..spec() };
            level.parameters.squad = Some(style);
            book.adopt(0, "party", Uuid::new_v4(), level).unwrap();
            let mut s = book.restart().unwrap();
            for _ in 0..18 {
                assert!(s.control(Pad { axis: [1000, 0], ..Default::default() }).unwrap());
            }
            let log: Log = serde_json::from_slice(&s.save().unwrap()).unwrap();
            assert_eq!(log.replay.squad_ai, Some(version));
            book.checkpoint(&s).unwrap();
            let mut resumed = Book::open(&root.0, project, "main").unwrap().resume().unwrap();
            assert_eq!(resumed.save().unwrap(), s.save().unwrap());
            assert!(resumed.control(Pad::default()).unwrap());
            book.checkpoint(&resumed).unwrap();
        }
    }

    #[test]
    fn squad_policy_is_part_of_the_same_run_prefix() {
        use crate::gameplay::Pad;
        let root = TempRoot::new();
        let mut book = Book::open(&root.0, Uuid::new_v4(), "main").unwrap();
        let mut level = Spec { genre: 6, ..spec() };
        level.parameters.squad = Some(2);
        book.adopt(0, "squad", Uuid::new_v4(), level.clone())
            .unwrap();
        let game = level
            .game(book.project, book.current().unwrap().snapshot)
            .unwrap();
        let run = Uuid::new_v4();
        // 构造没有 squad_ai 的真实旧档，按旧序列化字段顺序封存。
        #[derive(Serialize)]
        struct Legacy {
            format: &'static str,
            binding: [u8; 32],
            run: Uuid,
            entries: Vec<()>,
        }
        let replay = Legacy {
            format: "gg-gameplay-replay/1",
            binding: Sha256::digest(json(&game).unwrap()).into(),
            run,
            entries: Vec::new(),
        };
        let checksum: [u8; 32] = Sha256::digest(json(&replay).unwrap()).into();
        let old = Progress {
            cursor: Cursor { run, sequence: 0 },
            replay: serde_json::json!({"replay": replay, "checksum":checksum}).to_string(),
        };
        {
            let (_lock, saves, key) = book.slots().unwrap();
            Slot::write(&saves, &key, 1, old).unwrap();
        }
        let mut legacy = book.resume().unwrap();
        let mut modern = game.start(run).unwrap();
        assert!(modern.control(Pad::default()).unwrap());
        assert_eq!(book.checkpoint(&modern), Err(OLD_RUN));
        assert!(legacy.control(Pad::default()).unwrap());
        book.checkpoint(&legacy).unwrap();
        assert_eq!(
            book.resume().unwrap().save().unwrap(),
            legacy.save().unwrap()
        );
        let mut fresh = book.restart().unwrap();
        assert!(fresh.control(Pad::default()).unwrap());
        book.checkpoint(&fresh).unwrap();
        assert_eq!(
            book.resume().unwrap().save().unwrap(),
            fresh.save().unwrap()
        );
    }

    #[test]
    fn adopt_is_bound_to_base_and_original_proposal() {
        let root = TempRoot::new();
        let project = Uuid::new_v4();
        let open = || Book::open(&root.0, project, "main").unwrap();
        let mut first = open();
        let mut stale = open();
        assert!(matches!(first.resume(), Err(EMPTY)));
        let id = Uuid::new_v4();
        assert_eq!(first.adopt(0, "", id, spec()), Err(INVALID));
        assert_eq!(first.adopt(0, "s1", Uuid::nil(), spec()), Err(INVALID));
        let mut bad = spec();
        bad.difficulty = 0;
        assert!(first.adopt(0, "s1", id, bad).is_err());
        assert!(open().current().is_none());
        first.adopt(0, "s1", id, spec()).unwrap();
        let original = first.current().unwrap().clone();
        let play = first.resume().unwrap();
        first.adopt(0, "s1", id, spec()).unwrap();
        first.checkpoint(&play).unwrap();
        assert_eq!(first.current(), Some(&original));
        assert_eq!(first.adopt(0, "s2", id, spec()), Err(CONFLICT));
        let mut changed = spec();
        changed.seed += 1;
        assert_eq!(first.adopt(0, "s1", id, changed), Err(CONFLICT));
        assert_eq!(stale.adopt(0, "s1", Uuid::new_v4(), spec()), Err(STALE));
        stale.adopt(0, "s1", id, spec()).unwrap();
        assert_eq!(stale.current(), Some(&original));
        stale.adopt(1, "s2", Uuid::new_v4(), spec()).unwrap();
        assert_eq!(first.checkpoint(&play), Err(STALE));
        assert!(matches!(first.resume(), Err(STALE)));
        assert_eq!(stale.adopt(2, "s1", id, spec()), Err(STALE));
        let latest = open();
        assert_eq!(latest.current().unwrap().version, 2);
        assert_ne!(latest.current().unwrap().snapshot, original.snapshot);
        assert_ne!(latest.resume().unwrap().cursor().run, play.cursor().run);
    }

    #[test]
    fn branch_project_and_same_run_foreign_game_are_isolated() {
        let root = TempRoot::new();
        let project = Uuid::new_v4();
        let mut a = Book::open(&root.0, project, "main").unwrap();
        let proposal = Uuid::new_v4();
        a.adopt(0, "same", proposal, spec()).unwrap();
        let mut run = a.resume().unwrap();
        advance(&mut run, 1);
        a.checkpoint(&run).unwrap();
        for (owner, branch) in [(project, "other"), (Uuid::new_v4(), "main")] {
            let mut other = Book::open(&root.0, owner, branch).unwrap();
            assert!(other.current().is_none());
            other.adopt(0, "same", proposal, spec()).unwrap();
            let local = other.resume().unwrap();
            assert_eq!(local.cursor().sequence, 0);
            assert_eq!(other.checkpoint(&run), Err(OLD_RUN));
            let foreign = spec()
                .game(owner, other.current().unwrap().snapshot)
                .unwrap()
                .start(run.cursor().run)
                .unwrap();
            assert_eq!(a.checkpoint(&foreign), Err(WRONG));
            // 即便完整复制了另一分支的已封印文件，也不能用它恢复本分支。
            let bytes = {
                let (_lock, slots, _) = a.slots().unwrap();
                slots.read(1).unwrap().unwrap()
            };
            {
                let (_lock, slots, _) = other.slots().unwrap();
                slots.replace(1, &bytes).unwrap();
            }
            assert!(matches!(other.resume(), Err(WRONG)));
        }
        assert_eq!(a.resume().unwrap().save().unwrap(), run.save().unwrap());
    }

    #[test]
    fn real_long_replay_crosses_slots_restores_and_reconfirms_without_rewriting() {
        use crate::gameplay::Pad;
        let root = TempRoot::new();
        let project = Uuid::new_v4();
        let open = || Book::open(&root.0, project, "main").unwrap();
        let mut book = open();
        let level = Spec {
            genre: 5,
            view: View::Side,
            ..spec()
        };
        let mut multi = level.clone();
        multi.chapters.push(level);
        book.adopt(0, "s", Uuid::new_v4(), multi).unwrap();
        let mut run = book.resume().unwrap();
        let pair = |run: &mut Session, n: usize| {
            // 交替短移避免相同指令合并，始终站在首个平台。
            for _ in 0..n {
                for x in [1000, -1000] {
                    assert!(
                        run.control(Pad {
                            axis: [x, 0],
                            ..Pad::default()
                        })
                        .unwrap()
                    );
                }
            }
        };
        pair(&mut run, 5);
        book.checkpoint(&run).unwrap();
        pair(&mut run, 7000);
        assert!(run.save().unwrap().len() > 1024 * 1024);
        book.checkpoint(&run).unwrap();
        let raw = run.save().unwrap();
        let read = |b: &Book| {
            let (_, s, k) = b.slots().unwrap();
            Slot::<Progress>::read(&s, &k).unwrap().unwrap()
        };
        let stored = read(&book);
        assert_eq!(stored.generation, 2);
        assert!(stored.value.replay.starts_with("zlib1:"));
        let reopened = open();
        let mut recovered = reopened.resume().unwrap();
        assert_eq!(recovered.save().unwrap(), raw);
        reopened.checkpoint(&recovered).unwrap();
        assert_eq!(read(&reopened).stamp(), stored.stamp());
        pair(&mut recovered, 3);
        reopened.checkpoint(&recovered).unwrap();
        assert_eq!(
            open().resume().unwrap().save().unwrap(),
            recovered.save().unwrap()
        );
        assert_eq!(book.checkpoint(&run), Err(OLD_RUN));
    }
    #[test]
    fn cross_chapter_checkpoint_reopens_the_second_game_and_preserves_old_version() {
        use crate::gameplay::{Frame, Pad};
        let root = TempRoot::new();
        let project = Uuid::new_v4();
        let open = || Book::open(&root.0, project, "main").unwrap();
        let mut book = open();
        let mut multi = spec();
        multi.chapters.push(Spec {
            title: "弯道".into(),
            genre: 19,
            view: View::Isometric,
            ..spec()
        });
        book.adopt(0, "s", Uuid::new_v4(), multi.clone()).unwrap();
        let mut run = book.resume().unwrap();
        // 以真实订单完成事件开门，存盘后重开同工程，不要求模型重建第二关。
        for _ in 0..40 {
            if run.scene_index() == 1 {
                break;
            }
            assert!(
                run.control(Pad {
                    press: Some(0),
                    ..Pad::default()
                })
                .unwrap()
            );
        }
        assert!(matches!(run.active().1, Frame::Road(_)));
        let gas = Pad {
            held: [true, false, false, false],
            ..Pad::default()
        };
        for _ in 0..10 {
            assert!(run.control(gas).unwrap())
        }
        book.checkpoint(&run).unwrap();
        drop(book);
        let mut book = open();
        let restored = book.resume().unwrap();
        assert_eq!(restored.view(), View::Isometric);
        assert_eq!(restored.save().unwrap(), run.save().unwrap());
        let mut changed = multi;
        changed.chapters[0].difficulty = 5;
        book.adopt(1, "s", Uuid::new_v4(), changed).unwrap();
        let new_run = book.resume().unwrap();
        assert_ne!(new_run.cursor().run, restored.cursor().run);
        assert_eq!(new_run.scene_index(), 0);
        assert!(book.checkpoint(&restored).is_err());
    }
    #[test]
    fn restart_only_supersedes_saved_run_on_checkpoint() {
        let root = TempRoot::new();
        let project = Uuid::new_v4();
        let open = || Book::open(&root.0, project, "main").unwrap();
        let mut book = open();
        book.adopt(0, "s", Uuid::new_v4(), spec()).unwrap();
        let mut old = book.resume().unwrap();
        advance(&mut old, 2);
        book.checkpoint(&old).unwrap();
        advance(&mut old, 2);
        book.checkpoint(&old).unwrap();
        book.checkpoint(&old).unwrap();
        let replacement = book.restart().unwrap();
        assert_ne!(replacement.cursor().run, old.cursor().run);
        assert_eq!(replacement.cursor().sequence, 0);
        assert_eq!(book.checkpoint(&old), Err(OLD_RUN));
        let sibling = open();
        let mut prior = sibling.resume().unwrap();
        assert_eq!(prior.save().unwrap(), old.save().unwrap());
        book.checkpoint(&replacement).unwrap();
        advance(&mut prior, 1);
        assert_eq!(sibling.checkpoint(&prior), Err(OLD_RUN));
        assert_eq!(open().resume().unwrap().cursor(), replacement.cursor());
    }

    #[test]
    fn rejects_longer_divergence_and_recovers_last_intact_slot() {
        let root = TempRoot::new();
        let project = Uuid::new_v4();
        let open = || Book::open(&root.0, project, "main").unwrap();
        let mut book = open();
        book.adopt(0, "s", Uuid::new_v4(), spec()).unwrap();
        let mut first = book.resume().unwrap();
        advance(&mut first, 1);
        book.checkpoint(&first).unwrap();
        let mut fork = book.resume().unwrap();
        let mut latest = book.resume().unwrap();
        advance(&mut latest, 1);
        book.checkpoint(&latest).unwrap();
        advance(&mut fork, 2);
        advance(&mut fork, 2);
        assert_eq!(book.checkpoint(&fork), Err(OLD_RUN));
        assert_eq!(book.checkpoint(&first), Err(OLD_RUN));
        assert_eq!(open().resume().unwrap().cursor(), latest.cursor());
        {
            let (_lock, slots, _) = book.slots().unwrap();
            slots.replace(0, b"damaged").unwrap();
        }
        assert_eq!(book.checkpoint(&latest), Err(OLD_RUN));
        assert_eq!(open().resume().unwrap().cursor(), first.cursor());
        {
            let (_lock, slots, _) = book.slots().unwrap();
            slots.replace(1, b"damaged").unwrap();
        }
        assert!(matches!(open().resume(), Err(INVALID)));
    }
}
