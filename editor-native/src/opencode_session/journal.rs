//! OpenCode 本机会话的宿主私有存储。上游进程无权访问此目录。

use super::{
    Intent, Journal, Result, SessionScope, SessionState, check_intent_scope, check_upstream_id,
    validate_scope, wire,
};
use crate::{
    core_host::CoreHost,
    h5_save::sqlite::{Sqlite, SqliteApi},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, RawHandle},
    },
    path::{Component, Path, Prefix},
};

const DB_NAME: &str = "opencode-session-v1.sqlite";
const DB_VERSION: i64 = 2;
const APPLICATION_ID: i64 = 0x47474f43;
const SCHEMA: &str = "
CREATE TABLE service_store(
    store_id TEXT PRIMARY KEY NOT NULL,
    binding TEXT NOT NULL,
    current_epoch TEXT
) STRICT;
CREATE TABLE run_epoch(
    epoch TEXT PRIMARY KEY NOT NULL,
    store_id TEXT NOT NULL REFERENCES service_store(store_id)
) STRICT;
CREATE TABLE session_record(
    local_session_id TEXT PRIMARY KEY NOT NULL,
    request_id TEXT NOT NULL UNIQUE,
    store_id TEXT NOT NULL REFERENCES service_store(store_id),
    run_epoch TEXT NOT NULL REFERENCES run_epoch(epoch),
    phase INTEGER NOT NULL CHECK(phase IN (0,1,2)),
    record TEXT NOT NULL,
    upstream_id TEXT,
    UNIQUE(store_id, upstream_id),
    CHECK((phase=1) = (upstream_id IS NOT NULL))
) STRICT;
CREATE INDEX sessions_by_store ON session_record(store_id, local_session_id);
CREATE INDEX pending_by_store ON session_record(store_id, phase, local_session_id);
";
const TURN_SCHEMA: &str = "
CREATE TABLE turn_record(
    request_id TEXT PRIMARY KEY NOT NULL,
    local_session_id TEXT NOT NULL REFERENCES session_record(local_session_id),
    store_id TEXT NOT NULL REFERENCES service_store(store_id),
    run_epoch TEXT NOT NULL REFERENCES run_epoch(epoch),
    phase INTEGER NOT NULL CHECK(phase IN (0,1,2,3)),
    record TEXT NOT NULL,
    upstream_message_id TEXT NOT NULL,
    UNIQUE(store_id, upstream_message_id)
) STRICT;
CREATE INDEX active_turns ON turn_record(store_id, local_session_id, phase);
";
const SELECT_COLUMNS: &str = "SELECT local_session_id,request_id,run_epoch,phase,record,upstream_id
    FROM session_record WHERE store_id=?";

/// 跨重启保留的稳定身份；每次 OS 进程启动另有一次性的 runEpoch。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceStoreBinding {
    pub local_principal_id: String,
    pub local_project_id: String,
    pub service_store_id: String,
    pub component_version_hash: String,
    pub executable_hash: String,
    pub effective_config_hash: String,
    pub network_policy_hash: String,
    pub tool_policy_hash: String,
}

impl ServiceStoreBinding {
    pub fn session_scope(&self, local_session_id: &str) -> SessionScope {
        SessionScope {
            local_project_id: self.local_project_id.clone(),
            local_session_id: local_session_id.into(),
            service_store_id: self.service_store_id.clone(),
            component_version_hash: self.component_version_hash.clone(),
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        if ![
            &self.local_principal_id,
            &self.local_project_id,
            &self.service_store_id,
        ]
        .iter()
        .all(|id| wire::uuid(id))
            || ![
                &self.component_version_hash,
                &self.executable_hash,
                &self.effective_config_hash,
                &self.network_policy_hash,
                &self.tool_policy_hash,
            ]
            .iter()
            .all(|digest| {
                digest.strip_prefix("sha256:").is_some_and(|hex| {
                    hex.len() == 64
                        && hex
                            .bytes()
                            .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
                })
            })
        {
            return Err("OPENCODE_STORE_BINDING_INVALID".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredSession {
    pub run_epoch: String,
    pub state: SessionState,
}

/// 根目录由设备宿主提供并通过 ACL 与 service slot 分离。可用同一个根保存多个历史 store。
pub struct SessionJournal {
    pub(super) db: Sqlite,
    _directory_leases: Vec<File>,
    pub(super) binding: ServiceStoreBinding,
    pub(super) run_epoch: Option<String>,
}

impl SessionJournal {
    pub fn open(
        core: &CoreHost,
        private_root: &Path,
        binding: ServiceStoreBinding,
    ) -> Result<Self> {
        binding.validate()?;
        let (path, directory_leases) = private_database(private_root)?;
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &path,
            true,
            false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            let application = scalar(db, "PRAGMA application_id", &[])?;
            let version = scalar(db, "PRAGMA user_version", &[])?;
            match (application, version) {
                (0, 0) if scalar(db, "SELECT COUNT(*) FROM sqlite_schema", &[])? == 0 => {
                    db.exec(SCHEMA)?;
                    db.exec(TURN_SCHEMA)?;
                    db.exec(&format!(
                        "PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version={DB_VERSION};"
                    ))?;
                }
                (APPLICATION_ID, 1) => {
                    // v1 只含会话表；在同一宿主私有库内增补轮次意图，不重写旧会话。
                    if scalar(db, "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='turn_record'", &[])? != 0 {
                        return Err("OPENCODE_JOURNAL_SCHEMA_MISMATCH".into());
                    }
                    db.exec(TURN_SCHEMA)?;
                    db.exec("PRAGMA user_version=2;")?;
                }
                (APPLICATION_ID, DB_VERSION) => {}
                _ => return Err("OPENCODE_JOURNAL_SCHEMA_MISMATCH".into()),
            }
            let store = json!(binding.service_store_id);
            let encoded = encode(&binding)?;
            let rows = db.query(
                "SELECT binding FROM service_store WHERE store_id=?",
                std::slice::from_ref(&store),
            )?;
            match rows.as_slice() {
                [] => db.run(
                    "INSERT INTO service_store(store_id,binding) VALUES(?,?)",
                    &[store, json!(encoded)],
                ),
                [row] if row == &[json!(encoded)] => Ok(()),
                _ => Err("OPENCODE_STORE_BINDING_MISMATCH".into()),
            }
        })?;
        Ok(Self {
            db,
            _directory_leases: directory_leases,
            binding,
            run_epoch: None,
        })
    }

    pub fn binding(&self) -> &ServiceStoreBinding {
        &self.binding
    }

    /// 仅回读最后登记的 epoch，供重开对账使用；记录不表示进程还在线。
    pub fn recorded_epoch(&self) -> Result<Option<String>> {
        let rows = self.db.query(
            "SELECT current_epoch FROM service_store WHERE store_id=?",
            &[json!(self.binding.service_store_id)],
        )?;
        match rows.as_slice() {
            [row] => match row.as_slice() {
                [Value::Null] => Ok(None),
                [Value::String(epoch)] if wire::uuid(epoch) => Ok(Some(epoch.clone())),
                _ => Err("OPENCODE_JOURNAL_CORRUPT".into()),
            },
            _ => Err("OPENCODE_JOURNAL_CORRUPT".into()),
        }
    }

    /// 只有宿主确认旧进程已退出并独占服务槽后，才记录一次全新的 epoch。
    /// 这项记录只挡住过期的 journal 写入，进程的独占和退出仍由宿主负责。
    pub fn begin_epoch(&mut self, run_epoch: &str) -> Result<()> {
        if !wire::uuid(run_epoch) {
            return Err("OPENCODE_RUN_EPOCH_INVALID".into());
        }
        self.db.transaction(|db| {
            let epoch = json!(run_epoch);
            let store = json!(self.binding.service_store_id);
            if scalar(
                db,
                "SELECT COUNT(*) FROM run_epoch WHERE epoch=?",
                std::slice::from_ref(&epoch),
            )? != 0
            {
                return Err("OPENCODE_RUN_EPOCH_EXISTS".into());
            }
            db.run(
                "INSERT INTO run_epoch(epoch,store_id) VALUES(?,?)",
                &[epoch.clone(), store.clone()],
            )?;
            db.run(
                "UPDATE service_store SET current_epoch=? WHERE store_id=?",
                &[epoch, store],
            )?;
            changed_one(db)
        })?;
        self.run_epoch = Some(run_epoch.into());
        Ok(())
    }

    /// 同一个请求的后续读取不会重新生成 POST，一律从私有表查询记录。
    pub fn request_status(&self, request_id: &str) -> Result<Option<StoredSession>> {
        if !wire::uuid(request_id) {
            return Err("OPENCODE_REQUEST_ID_INVALID".into());
        }
        self.one(" AND request_id=?", request_id)
    }

    pub fn session_status(&self, local_session_id: &str) -> Result<Option<StoredSession>> {
        if !wire::uuid(local_session_id) {
            return Err("OPENCODE_SESSION_SCOPE_INVALID".into());
        }
        self.one(" AND local_session_id=?", local_session_id)
    }

    /// 分页读取固定 store 的会话，调用方继续传最后一行的 localSessionId。
    pub fn list_sessions(&self, after: Option<&str>, limit: u16) -> Result<Vec<StoredSession>> {
        if after.is_some_and(|id| !wire::uuid(id)) || !(1..=256).contains(&limit) {
            return Err("OPENCODE_SESSION_PAGE_INVALID".into());
        }
        self.db
            .query(
                &format!(
                    "{SELECT_COLUMNS} AND local_session_id>? ORDER BY local_session_id LIMIT ?"
                ),
                &[
                    json!(self.binding.service_store_id),
                    json!(after.unwrap_or("")),
                    json!(limit),
                ],
            )?
            .iter()
            .map(|row| self.decode_row(row))
            .collect()
    }

    /// 从上一代恢复最多 limit 条意图。仅在旧进程已收口后调用，可重复直到返回空表。
    /// 同一代在途意图留给原请求处理；旧代没有明确回执的一律需要确认。
    pub fn recover_pending(&mut self, limit: u16) -> Result<Vec<StoredSession>> {
        if !(1..=256).contains(&limit) {
            return Err("OPENCODE_SESSION_PAGE_INVALID".into());
        }
        self.db.transaction(|db| {
            let epoch = self.current_epoch(db)?;
            let rows = db.query(
                &format!("{SELECT_COLUMNS} AND phase=0 AND run_epoch<>? ORDER BY local_session_id LIMIT ?"),
                &[json!(self.binding.service_store_id), json!(epoch), json!(limit)],
            )?;
            rows.iter().map(|row| {
                let mut stored = self.decode_row(row)?;
                let SessionState::Prepared(intent) = stored.state else {
                    return Err("OPENCODE_JOURNAL_CORRUPT".into());
                };
                stored.state = SessionState::NeedsConfirmation(intent.clone());
                self.update(db, &intent, &stored.state, &stored.run_epoch)?;
                Ok(stored)
            }).collect()
        })
    }

    pub(super) fn current_epoch<'a>(&'a self, db: &Sqlite) -> Result<&'a str> {
        let epoch = self
            .run_epoch
            .as_deref()
            .ok_or("OPENCODE_RUN_EPOCH_REQUIRED")?;
        if scalar(
            db,
            "SELECT COUNT(*) FROM service_store WHERE store_id=? AND current_epoch=?",
            &[json!(self.binding.service_store_id), json!(epoch)],
        )? != 1
        {
            return Err("OPENCODE_RUN_EPOCH_STALE".into());
        }
        Ok(epoch)
    }

    fn check_scope(&self, scope: &SessionScope) -> Result<()> {
        validate_scope(scope)?;
        if *scope != self.binding.session_scope(&scope.local_session_id) {
            return Err("OPENCODE_JOURNAL_SCOPE_MISMATCH".into());
        }
        Ok(())
    }

    fn one(&self, clause: &str, key: &str) -> Result<Option<StoredSession>> {
        let rows = self.db.query(
            &format!("{SELECT_COLUMNS}{clause}"),
            &[json!(self.binding.service_store_id), json!(key)],
        )?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => self.decode_row(row).map(Some),
            _ => Err("OPENCODE_JOURNAL_CORRUPT".into()),
        }
    }

    fn decode_row(&self, row: &[Value]) -> Result<StoredSession> {
        let [id, request, epoch, phase, record, remote] = row else {
            return Err("OPENCODE_JOURNAL_CORRUPT".into());
        };
        let scope = self.binding.session_scope(as_text(id)?);
        let raw = as_text(record)?;
        let state: SessionState = serde_json::from_value(
            wire::parse(raw.as_bytes(), 4096).map_err(|_| "OPENCODE_JOURNAL_CORRUPT")?,
        )
        .map_err(|_| "OPENCODE_JOURNAL_CORRUPT")?;
        let intent = state_intent(&state);
        self.check_scope(&scope)?;
        validate_state(&state, &scope)?;
        if request.as_str() != Some(intent.request_id.as_str())
            || phase.as_i64() != Some(phase_id(&state))
            || !wire::uuid(as_text(epoch)?)
            || *remote != json!(upstream_id(&state))
        {
            return Err("OPENCODE_JOURNAL_CORRUPT".into());
        }
        Ok(StoredSession {
            run_epoch: as_text(epoch)?.into(),
            state,
        })
    }

    fn update(
        &self,
        db: &Sqlite,
        intent: &Intent,
        result: &SessionState,
        epoch: &str,
    ) -> Result<()> {
        db.run(
            "UPDATE session_record SET phase=?,record=?,upstream_id=? WHERE store_id=? AND local_session_id=?
             AND request_id=? AND run_epoch=? AND phase=0 AND record=?",
            &[
                json!(phase_id(result)), json!(encode(result)?), json!(upstream_id(result)),
                json!(self.binding.service_store_id),
                json!(intent.scope.local_session_id), json!(intent.request_id), json!(epoch),
                json!(encode(&SessionState::Prepared(intent.clone()))?),
            ],
        )?;
        changed_one(db)
    }
}

impl Journal for SessionJournal {
    fn insert_prepared(&mut self, intent: &Intent) -> Result<()> {
        self.check_scope(&intent.scope)?;
        check_intent_scope(intent, &intent.scope)?;
        let record = encode(&SessionState::Prepared(intent.clone()))?;
        self.db.transaction(|db| {
            let epoch = self.current_epoch(db)?;
            let request = json!(intent.request_id);
            let session = json!(intent.scope.local_session_id);
            // 在同一写事务内去重，即使组件或 store 切换也不能再次提交原请求。
            if scalar(db, "SELECT COUNT(*) FROM session_record WHERE request_id=?", std::slice::from_ref(&request))? != 0 {
                return Err("OPENCODE_REQUEST_ALREADY_RECORDED".into());
            }
            if scalar(db, "SELECT COUNT(*) FROM session_record WHERE local_session_id=?", std::slice::from_ref(&session))? != 0 {
                return Err("OPENCODE_SESSION_ALREADY_RECORDED".into());
            }
            db.run(
                "INSERT INTO session_record(local_session_id,request_id,store_id,run_epoch,phase,record)
                 VALUES(?,?,?,?,0,?)",
                &[session, request, json!(self.binding.service_store_id), json!(epoch), json!(record)],
            )?;
            changed_one(db)
        })
    }

    fn resolve_prepared(&mut self, intent: &Intent, result: &SessionState) -> Result<()> {
        self.check_scope(&intent.scope)?;
        validate_state(result, &intent.scope)?;
        if matches!(result, SessionState::Prepared(_)) || state_intent(result) != intent {
            return Err("OPENCODE_JOURNAL_TRANSITION_INVALID".into());
        }
        self.db.transaction(|db| {
            let epoch = self.current_epoch(db)?;
            self.update(db, intent, result, epoch)
        })
    }

    fn read(&self, scope: &SessionScope) -> Result<Option<SessionState>> {
        self.check_scope(scope)?;
        Ok(self
            .session_status(&scope.local_session_id)?
            .map(|record| record.state))
    }
}

fn state_intent(state: &SessionState) -> &Intent {
    match state {
        SessionState::Prepared(intent)
        | SessionState::NeedsConfirmation(intent)
        | SessionState::Known { intent, .. } => intent,
    }
}

fn validate_state(state: &SessionState, scope: &SessionScope) -> Result<()> {
    let intent = state_intent(state);
    check_intent_scope(intent, scope)?;
    if let SessionState::Known { session, .. } = state {
        check_upstream_id(&session.upstream_id, "ses")?;
        if session.scope != *scope
            || session.upstream_parent_id != intent.fork_from
            || intent.fork_from.as_deref() == Some(session.upstream_id.as_str())
        {
            return Err("OPENCODE_JOURNAL_SCOPE_MISMATCH".into());
        }
    }
    Ok(())
}

fn phase_id(state: &SessionState) -> i64 {
    match state {
        SessionState::Prepared(_) => 0,
        SessionState::Known { .. } => 1,
        SessionState::NeedsConfirmation(_) => 2,
    }
}

fn upstream_id(state: &SessionState) -> Option<&str> {
    match state {
        SessionState::Known { session, .. } => Some(session.upstream_id.as_str()),
        _ => None,
    }
}

pub(super) fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| "OPENCODE_JOURNAL_CORRUPT".into())
}

pub(super) fn scalar(db: &Sqlite, sql: &str, params: &[Value]) -> Result<i64> {
    match db.query(sql, params)?.as_slice() {
        [row] if row.len() == 1 => row[0]
            .as_i64()
            .ok_or_else(|| "OPENCODE_JOURNAL_CORRUPT".into()),
        _ => Err("OPENCODE_JOURNAL_CORRUPT".into()),
    }
}

pub(super) fn changed_one(db: &Sqlite) -> Result<()> {
    if scalar(db, "SELECT changes()", &[])? != 1 {
        return Err("OPENCODE_JOURNAL_TRANSITION_CONFLICT".into());
    }
    Ok(())
}

fn as_text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .ok_or_else(|| "OPENCODE_JOURNAL_CORRUPT".into())
}

fn private_database(root: &Path) -> Result<(std::path::PathBuf, Vec<File>)> {
    let letter = match root.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return Err("OPENCODE_JOURNAL_PATH_UNSAFE".into()),
        },
        _ => return Err("OPENCODE_JOURNAL_PATH_UNSAFE".into()),
    };
    let drive = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    if !root.is_absolute()
        || unsafe { GetDriveTypeW(drive.as_ptr()) } != 3
        || root.components().any(|part| {
            matches!(part, Component::ParentDir | Component::CurDir)
                || matches!(part, Component::Normal(name) if name.to_str().is_none_or(|name|
                name.contains([':', '\0']) || name.ends_with(['.', ' '])))
        })
    {
        return Err("OPENCODE_JOURNAL_PATH_UNSAFE".into());
    }
    // 逐层固定目录，避免 SQLite 打开数据库或回滚日志期间祖先被替换。
    let ancestors: Vec<_> = root.ancestors().collect();
    let mut leases = Vec::with_capacity(ancestors.len() + 1);
    for parent in ancestors.into_iter().rev() {
        leases.push(directory_lease(parent)?);
    }
    let directory = root.join("opencode-session-store");
    match fs::create_dir(&directory) {
        Ok(()) => (),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
        Err(_) => return Err("OPENCODE_JOURNAL_PATH_UNAVAILABLE".into()),
    }
    leases.push(directory_lease(&directory)?);
    for name in [
        DB_NAME,
        "opencode-session-v1.sqlite-journal",
        "opencode-session-v1.sqlite-wal",
        "opencode-session-v1.sqlite-shm",
    ] {
        let path = directory.join(name);
        // 只读文件属性并兼容其他 SQLite 连接。日志本身可由 SQLite 创建或移除。
        match OpenOptions::new()
            .access_mode(0x80)
            .share_mode(7)
            .custom_flags(0x00200000)
            .open(path)
        {
            Ok(file) if regular_single_link(&file) => (),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            _ => return Err("OPENCODE_JOURNAL_PATH_UNSAFE".into()),
        }
    }
    Ok((directory.join(DB_NAME), leases))
}

#[repr(C)]
struct FileStandardInfo {
    allocation_size: i64,
    end_of_file: i64,
    links: u32,
    delete_pending: u8,
    directory: u8,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetFileInformationByHandleEx(
        file: RawHandle,
        class: u32,
        data: *mut std::ffi::c_void,
        size: u32,
    ) -> i32;
}

fn regular_single_link(file: &File) -> bool {
    let mut info: FileStandardInfo = unsafe { std::mem::zeroed() };
    let loaded = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            1,
            (&mut info as *mut FileStandardInfo).cast(),
            size_of::<FileStandardInfo>() as u32,
        )
    };
    loaded != 0
        && info.links == 1
        && info.delete_pending == 0
        && info.directory == 0
        && file
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.file_attributes() & 0x400 == 0)
}

fn directory_lease(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(0x80)
        .share_mode(3)
        .custom_flags(0x02200000)
        .open(path)
        .map_err(|_| "OPENCODE_JOURNAL_PATH_UNAVAILABLE")?;
    if !file
        .metadata()
        .is_ok_and(|meta| meta.is_dir() && meta.file_attributes() & 0x400 == 0)
    {
        return Err("OPENCODE_JOURNAL_PATH_UNSAFE".into());
    }
    Ok(file)
}
