//! 采用版的界面独立修订。所有读写先锁玩法簿，再锁受管界面槽，不取玩家进度锁。
use super::super::slot_store::LIMIT;
use super::{Book, EMPTY, Edition, INVALID, STALE, Slot, SlotStore, Spec, history, json, key};
use crate::gameplay::hud::{Field, UiProgram};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, io::ErrorKind, sync::Mutex};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const MOVED: &str = "UI_BASE_MOVED";
const CONFLICT: &str = "UI_PROPOSAL_CONFLICT";
const SCOPE: &str = "UI_SCOPE_MISMATCH";
const BAD: &str = "UI_STORE_INVALID";
const FULL: &str = "UI_STORE_LIMIT";
const MISSING: &str = "UI_REQUIRED";
#[path="market.rs"]
mod market;
const FORMAT: &str = "gg-play-ui-revision/1";
const PAIR: &str = "gg-play-ui-pair/1";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Revision {
    format: String,
    ui_revision: u64,
    proposal_id: Uuid,
    base_ui_revision: u64,
    edition_hash: String,
    version: u64,
    snapshot: Uuid,
    definition_hash: String,
    catalog_hash: String,
    assets_hash: String,
    selection_hash: String,
    plan_hash: String,
    definition: Option<UiProgram>,
}

struct Scope<'a> {
    edition: &'a Edition,
    edition_hash: String,
    ui_key: String,
    catalog: String,
    assets: String,
}

impl<'a> Scope<'a> {
    fn new(book: &Book, edition: &'a Edition) -> Result<Self> {
        let edition_hash = key(edition)?;
        let ui_key = key(&("gg-play-ui-book/1", &book.key, &edition_hash))?;
        let available: Vec<_> = Field::ALL
            .into_iter()
            .filter(|f| f.accepts(&edition.spec))
            .collect();
        // 保留无素材历史版本的目录身份，分支内图片在各修订上独立核对。
        let catalog = key(&("gg-play-hud-fields/1", available))?;
        let assets = key(&[0u8; 0])?;
        Ok(Self {
            edition,
            edition_hash,
            ui_key,
            catalog,
            assets,
        })
    }

    fn revision(
        &self,
        prior: Option<&Revision>,
        proposal: Uuid,
        definition: Option<UiProgram>,
    ) -> Result<Revision> {
        if proposal.is_nil() {
            return Err(BAD);
        }
        if let Some(ui) = &definition {
            ui.check(&self.edition.spec)?;
        }
        // UiProgram 的属性名为 ASCII，数值均为整数；按对象键排序，保留数组顺序。
        let mut normalized = serde_json::to_value(&definition).map_err(|_| BAD)?;
        normalized.sort_all_objects();
        let definition_hash = key(&normalized)?;
        let base_ui_revision = prior.map_or(0, |r| r.ui_revision);
        let ui_revision = base_ui_revision.checked_add(1).ok_or(FULL)?;
        let selection_hash = key(&(
            "gg-play-hud-whole/1",
            &self.ui_key,
            base_ui_revision,
            prior.map(|r| &r.plan_hash),
            definition.is_some(),
            &definition_hash,
        ))?;
        // 旧版纯文字界面保留原摘要。含图片的版本另外绑定已核对的内容清单。
        let images = definition.as_ref().map(UiProgram::pngs).transpose()?.unwrap_or_default();
        let assets = if images.is_empty() {
            self.assets.clone()
        } else {
            key(&("gg-play-images/1", images))?
        };
        let plan_hash = key(&(
            FORMAT,
            &self.edition_hash,
            &self.catalog,
            &assets,
            &selection_hash,
            proposal,
        ))?;
        Ok(Revision {
            format: FORMAT.into(),
            ui_revision,
            proposal_id: proposal,
            base_ui_revision,
            edition_hash: self.edition_hash.clone(),
            version: self.edition.version,
            snapshot: self.edition.snapshot,
            definition_hash,
            catalog_hash: self.catalog.clone(),
            assets_hash: assets,
            selection_hash,
            plan_hash,
            definition,
        })
    }

    fn check(&self, rows: &[Revision]) -> Result<()> {
        let mut proposals = HashSet::new();
        let mut prior = None;
        for row in rows {
            if row.edition_hash != self.edition_hash
                || row.version != self.edition.version
                || row.snapshot != self.edition.snapshot
            {
                return Err(SCOPE);
            }
            if row.format != FORMAT
                || !proposals.insert(row.proposal_id)
                || row != &self.revision(prior, row.proposal_id, row.definition.clone())?
            {
                return Err(BAD);
            }
            prior = Some(row);
        }
        Ok(())
    }

    fn read(&self, store: &SlotStore) -> Result<Vec<Revision>> {
        let mut prior: Option<Vec<Revision>> = None;
        let mut present = false;
        for parity in 0..2 {
            let Some(bytes) = store.read(parity)? else {
                continue;
            };
            present = true;
            // 先验封印，再解释版本及依赖。坏字节可以回退，有效封印的未知格式不能静默跳过。
            let Ok(slot) = serde_json::from_slice::<Slot<Value>>(&bytes) else {
                continue;
            };
            if slot.checksum != Slot::digest(&slot.key, slot.generation, &slot.value)? {
                continue;
            }
            if slot.key != self.ui_key {
                return Err(SCOPE);
            }
            // 新格式只由本机紧凑编码器产生；拒绝经 Value 折叠后掩盖重复属性的输入。
            if json(&slot)? != bytes {
                return Err(BAD);
            }
            if slot.generation == 0 || slot.generation % 2 != parity as u64 {
                return Err(BAD);
            }
            let rows: Vec<Revision> = serde_json::from_value(slot.value).map_err(|_| BAD)?;
            if rows.len() as u64 != slot.generation {
                return Err(BAD);
            }
            if let Some(other) = prior.as_ref() {
                let (old, new) = if rows.len() > other.len() {
                    (other, &rows)
                } else {
                    (&rows, other)
                };
                if old.len() + 1 != new.len() || !new.starts_with(old) {
                    return Err(BAD);
                }
                if rows.len() < other.len() {
                    continue;
                }
            }
            prior = Some(rows);
        }
        match prior {
            Some(rows) => {
                self.check(&rows)?;
                Ok(rows)
            }
            None if present => Err(BAD),
            None => Ok(Vec::new()),
        }
    }

    fn write(&self, store: &SlotStore, rows: &[Revision]) -> Result<()> {
        let mut value = serde_json::to_value(rows).map_err(|_| BAD)?;
        value.sort_all_objects();
        let generation = rows.len() as u64;
        let checksum = Slot::digest(&self.ui_key, generation, &value)?;
        let slot = Slot {
            key: self.ui_key.clone(),
            generation,
            value,
            checksum,
        };
        let bytes = json(&slot)?;
        drop(slot);
        if bytes.len() > LIMIT {
            return Err(FULL);
        }
        let parity = (generation % 2) as usize;
        store.replace(parity, &bytes)?;
        if store.read(parity)?.as_deref() != Some(bytes.as_slice()) {
            return Err(BAD);
        }
        drop(bytes);
        if self.read(store)?.as_slice() != rows {
            return Err(BAD);
        }
        Ok(())
    }
}

// 检查不存在时不创建新目录或锁文件；实际内容一律由 SlotStore 相对受管目录读取。
pub(super) fn existing(book: &Book, id: &str) -> Result<Option<SlotStore>> {
    match std::fs::symlink_metadata(book.root.join(id)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Ok(m) if m.is_dir() && !m.is_symlink() => SlotStore::open(&book.root, id).map(Some),
        _ => Err(BAD),
    }
}

// 未来版本在发布前只能由同一原请求号恢复；同时作为联合版的必需界面标记。
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Prepare {
    format: String,
    prior_edition: Option<String>,
    prior_plan: Option<String>,
    edition: Edition,
    initial_plan: String,
}

fn pair_key(book: &Book, proposal: Uuid) -> Result<String> {
    key(&(PAIR, &book.key, proposal))
}

pub(super) fn prepared(book: &Book, proposal: Uuid) -> Result<Option<Prepare>> {
    let id = pair_key(book, proposal)?;
    let Some(store) = existing(book, &id)? else {
        return Ok(None);
    };
    let Some(slot) = Slot::<Prepare>::read(&store, &id)
        .map_err(|e| if e == super::WRONG { SCOPE } else { e })?
    else {
        return Ok(None);
    };
    if slot.generation != 1
        || slot.value.format != PAIR
        || slot.value.edition.proposal != proposal
        || slot.value.edition.snapshot.is_nil()
    {
        return Err(BAD);
    }
    Ok(Some(slot.value))
}

fn check_pair(pair: Option<&Prepare>, scope: &Scope, rows: &[Revision]) -> Result<()> {
    if let Some(pair) = pair {
        if pair.edition != *scope.edition {
            return Err(SCOPE);
        }
        let first = rows.first().ok_or(MISSING)?;
        if first.proposal_id != scope.edition.proposal
            || first.plan_hash != pair.initial_plan
            || first.definition.is_none()
        {
            return Err(BAD);
        }
    }
    Ok(())
}

// 独立 UI 首次采用成功后也要能识别双槽整套丢失。标记只记录首版摘要，
// 不充当另一个可见指针。写入失败时原号重试补齐，绝不覆盖后续修订。
fn required(book: &Book, scope: &Scope, rows: &[Revision], confirm: bool) -> Result<()> {
    let id = key(&("gg-play-ui-required/1", &scope.ui_key))?;
    let store = match existing(book, &id)? {
        Some(store) => store,
        None if confirm => SlotStore::open(&book.root, &id)?,
        None => return Ok(()),
    };
    let first = rows.first().ok_or(MISSING)?;
    match Slot::<String>::read(&store, &id)
        .map_err(|e| if e == super::WRONG { SCOPE } else { e })?
    {
        Some(mark) if mark.generation != 1 || mark.value != first.plan_hash => return Err(BAD),
        Some(_) if confirm => store.sync_directory()?,
        None if confirm => {
            Slot::write(&store, &id, 1, first.plan_hash.clone())?;
        }
        _ => {}
    }
    Ok(())
}

// 进入本函数时调用者已持有玩法锁。联合版和独立采用版即使两个 UI 槽全失也不能静默回退。
fn current_rows(book: &Book, edition: &Edition) -> Result<Vec<Revision>> {
    let scope = Scope::new(book, edition)?;
    let pair = prepared(book, edition.proposal)?;
    let rows = if let Some(store) = existing(book, &scope.ui_key)? {
        scope.read(&store)?
    } else {
        Vec::new()
    };
    check_pair(pair.as_ref(), &scope, &rows)?;
    if pair.is_none() {
        required(book, &scope, &rows, false)?;
    }
    Ok(rows)
}

pub(super) fn allow_plain_change(book: &Book) -> Result<()> {
    if let Some(edition) = book.current() {
        let rows = current_rows(book, edition)?;
        if rows.last().is_some_and(|r| r.definition.is_some()) {
            return Err("UI_PAIR_REQUIRED");
        }
    }
    Ok(())
}

fn stamp(edition: &Edition, rows: &[Revision]) -> (Uuid, u64, String) {
    (
        edition.snapshot,
        rows.len() as u64,
        rows.last()
            .map_or_else(String::new, |r| r.plan_hash.clone()),
    )
}

// 调用方已持有玩法锁，不能再调用 read_ui 重入；同时核对独立界面修订，防止旧面板晚写。
pub(super) fn preview_stamp(book: &Book) -> Result<Option<(Uuid, u64, String)>> {
    let Some(edition) = book.current() else { return Ok(None) };
    let current = stamp(edition, &current_rows(book, edition)?);
    if book.observed_ui.lock().map_err(|_| BAD)?.as_ref() != Some(&current) {
        return Err(MOVED);
    }
    Ok(Some(current))
}

pub(super) fn observe_open(book: &Book) -> Result<()> {
    if let Some(edition) = book.current() {
        let rows = current_rows(book, edition)?;
        *book.observed_ui.lock().map_err(|_| BAD)? = Some(stamp(edition, &rows));
    }
    Ok(())
}

impl Book {
    pub(crate) fn read_ui(&self) -> Result<(u64, Option<UiProgram>)> {
        let lock = SlotStore::open(&self.root, &self.key)?;
        if history(&lock, &self.key)?.last() != self.current() {
            return Err(MOVED);
        }
        let Some(edition) = self.current() else {
            return Ok((0, None));
        };
        let mut rows = current_rows(self, edition)?;
        *self.observed_ui.lock().map_err(|_| BAD)? = Some(stamp(edition, &rows));
        Ok((rows.len() as u64, rows.pop().and_then(|r| r.definition)))
    }

    // 原号回读允许识别已经采用的历史界面，但不能因重开对话而重放写操作或恢复旧版。
    pub(crate) fn ui_committed(
        &self,
        id: Uuid,
        revision: u64,
        def: &Option<UiProgram>,
    ) -> Result<bool> {
        let lock = SlotStore::open(&self.root, &self.key)?;
        let Some(ed) = self.current() else {
            return Ok(false);
        };
        if history(&lock, &self.key)?.last() != Some(ed) {
            return Err(MOVED);
        }
        let rows = current_rows(self, ed)?;
        if let Some(r) = rows.iter().find(|r| r.proposal_id == id) {
            if r.base_ui_revision != revision || &r.definition != def {
                return Err(CONFLICT);
            }
            return Ok(true);
        }
        if revision != rows.len() as u64 {
            return Err(MOVED);
        }
        Ok(false)
    }

    pub(crate) fn adopt_ui(
        &mut self,
        base_edition: u64,
        base_ui: u64,
        proposal: Uuid,
        definition: Option<UiProgram>,
    ) -> Result<u64> {
        let lock = SlotStore::open(&self.root, &self.key)?;
        let edition = self.current().ok_or(EMPTY)?;
        if base_edition != edition.version || history(&lock, &self.key)?.last() != Some(edition) {
            return Err(MOVED);
        }
        let pair = prepared(self, edition.proposal)?;
        let scope = Scope::new(self, edition)?;
        let store = SlotStore::open(&self.root, &scope.ui_key)?;
        let mut rows = scope.read(&store)?;
        check_pair(pair.as_ref(), &scope, &rows)?;
        if pair.is_none() {
            required(self, &scope, &rows, false)?;
        }
        if let Some(old) = rows.iter().find(|r| r.proposal_id == proposal) {
            if old.base_ui_revision != base_ui || old.definition != definition {
                return Err(CONFLICT);
            }
            // 若已被后续修订覆盖，只补同步并返回原号，不能再次置顶旧定义。
            store.sync_directory()?;
            if pair.is_none() {
                required(self, &scope, &rows, true)?;
            }
            return Ok(old.ui_revision);
        }
        if base_ui != rows.len() as u64 {
            return Err(MOVED);
        }
        // 损坏回退后可能再次出现同一个修订号，仍须核对上次看到的实际内容。
        if self
            .observed_ui
            .lock()
            .map_err(|_| BAD)?
            .as_ref()
            .is_some_and(|s| {
                s.0 == edition.snapshot && s.1 == base_ui && *s != stamp(edition, &rows)
            })
        {
            return Err(MOVED);
        }
        if let Some(ui) = &definition { self.verify_art(ui)?; }
        let next = scope.revision(rows.last(), proposal, definition)?;
        let rev = next.ui_revision;
        rows.push(next);
        scope.write(&store, &rows)?;
        if pair.is_none() && rows.len() == 1 {
            required(self, &scope, &rows, true)?;
        }
        *self.observed_ui.lock().map_err(|_| BAD)? = Some(stamp(edition, &rows));
        Ok(rev)
    }

    pub(crate) fn adopt_with_ui(
        &mut self,
        base: u64,
        source: &str,
        proposal: Uuid,
        spec: Spec,
        definition: UiProgram,
    ) -> Result<()> {
        if proposal.is_nil() || source.trim().is_empty() {
            return Err(INVALID);
        }
        spec.validate()?;
        definition.check(&spec)?;
        let version = base.checked_add(1).ok_or(STALE)?;
        let book = SlotStore::open(&self.root, &self.key)?;
        let editions = history(&book, &self.key)?;
        let prepared = prepared(self, proposal)?;
        if let Some(old) = editions.iter().find(|e| e.proposal == proposal) {
            let Some(pair) = prepared else {
                return Err(CONFLICT);
            };
            if old.version != version
                || old.spec != spec
                || old.source != source
                || pair.edition != *old
            {
                return Err(CONFLICT);
            }
            let rows = current_rows(self, old)?;
            if rows.first().and_then(|r| r.definition.as_ref()) != Some(&definition) {
                return Err(CONFLICT);
            }
            if editions.last() != Some(old) {
                return Err(MOVED);
            }
            book.sync_directory()?;
            if self.current() != Some(old) {
                self.head = Some(old.clone());
                self.writer = Mutex::new(None);
            }
            self.observed_ui = Mutex::new(Some(stamp(old, &rows)));
            return Ok(());
        }
        if editions.len() as u64 != base || editions.last() != self.current() {
            return Err(MOVED);
        }
        let mut prior_edition = None;
        let mut prior_plan = None;
        if let Some(old) = self.current() {
            let rows = current_rows(self, old)?;
            let observed = self.observed_ui.lock().map_err(|_| BAD)?;
            // 新开簿且已有修订时必须先读取，防止绕过上一轮用户核对的界面版本。
            if observed
                .as_ref()
                .map_or(!rows.is_empty(), |s| *s != stamp(old, &rows))
            {
                return Err(MOVED);
            }
            prior_edition = Some(key(old)?);
            prior_plan = rows.last().map(|r| r.plan_hash.clone());
        }
        let future = if let Some(pair) = &prepared {
            if pair.prior_edition != prior_edition || pair.prior_plan != prior_plan {
                return Err(MOVED);
            }
            if pair.edition.version != version
                || pair.edition.spec != spec
                || pair.edition.source != source
            {
                return Err(CONFLICT);
            }
            pair.edition.clone()
        } else {
            Edition {
                version,
                source: source.into(),
                proposal,
                spec,
                snapshot: Uuid::new_v4(),
            }
        };
        future
            .spec
            .game(self.project, future.snapshot)?
            .start(Uuid::new_v4())?;
        let scope = Scope::new(self, &future)?;
        self.verify_art(&definition)?;
        let first = scope.revision(None, proposal, Some(definition))?;
        let pair = Prepare {
            format: PAIR.into(),
            prior_edition,
            prior_plan,
            edition: future.clone(),
            initial_plan: first.plan_hash.clone(),
        };
        if let Some(prior) = prepared {
            if prior != pair {
                return Err(CONFLICT);
            }
            // 重试也同步先前结果未知的准备记录，不能只凭能读到文件就发布。
            SlotStore::open(&self.root, &pair_key(self, proposal)?)?.sync_directory()?;
        } else {
            let pair_id = pair_key(self, proposal)?;
            let plans = SlotStore::open(&self.root, &pair_id)?;
            Slot::write(&plans, &pair_id, 1, pair)?;
        }
        let store = SlotStore::open(&self.root, &scope.ui_key)?;
        let rows = scope.read(&store)?;
        if rows.is_empty() {
            scope.write(&store, std::slice::from_ref(&first))?;
        } else if rows.as_slice() == std::slice::from_ref(&first) {
            store.sync_directory()?;
        } else {
            return Err(CONFLICT);
        }
        let seen = stamp(&future, std::slice::from_ref(&first));
        // UI 私有槽已通过同步和回读，最后原子切换 Edition，锁一直保留到版本簿复核完毕。
        self.publish(&book, editions, future)?;
        self.observed_ui = Mutex::new(Some(seen));
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
#[path = "ui_tests.rs"]
mod tests;
