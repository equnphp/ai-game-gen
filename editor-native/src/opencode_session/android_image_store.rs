//! 可信宿主保存隔离 OpenCode 的数据库映像。宿主只校验 BLOB，SQLite 始终由隔离 worker 打开。
//! turn 两阶段发布复用 image_publish 事务，并在同一事务登记 TurnReceipt 账本。

use super::{Result, android_journal, android_pie_wire::stable_binding, android_wire as wire};
use crate::{
    core_host::CoreHost,
    job_store::{
        digest,
        journal::{directory_lease, node},
        sqlite::{Sqlite, SqliteApi},
        uuid_text,
    },
};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

const DB_NAME: &str = "opencode-android-images-v1.sqlite";
const APPLICATION_ID: i64 = 0x47474f49;
pub const MAX_IMAGE: usize = 8 * 1024 * 1024;
const SCHEMA: &str = "
CREATE TABLE image_store(
    store_id TEXT PRIMARY KEY NOT NULL,
    installation TEXT NOT NULL,
    binding_hash TEXT NOT NULL,
    migrations_hash TEXT NOT NULL,
    generation INTEGER NOT NULL DEFAULT 0 CHECK(generation >= 0),
    image_hash TEXT,
    image BLOB,
    CHECK ((generation = 0 AND image_hash IS NULL AND image IS NULL)
        OR (generation > 0 AND image_hash IS NOT NULL AND image IS NOT NULL AND length(image) BETWEEN 512 AND 8388608))
) STRICT;
CREATE TABLE image_publish(
    store_id TEXT NOT NULL REFERENCES image_store(store_id),
    request_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation > 0),
    image_hash TEXT NOT NULL,
    local_id TEXT,
    upstream_id TEXT,
    PRIMARY KEY(store_id, request_id),
    UNIQUE(store_id, generation),
    UNIQUE(store_id, local_id),
    UNIQUE(store_id, upstream_id),
    CHECK ((local_id IS NULL) = (upstream_id IS NULL))
) STRICT;";
/// turn 账本与 image_publish 同事务登记；start/result 各一笔且 result 必须沿用 start 身份。
const TURN_SCHEMA: &str = "
CREATE TABLE turn_receipt(
    store_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    task TEXT NOT NULL CHECK(task IN ('persistTurnStart','persistTurnResult')),
    turn_id TEXT NOT NULL,
    start_request_id TEXT NOT NULL,
    plan_hash TEXT NOT NULL,
    user_message_id TEXT NOT NULL,
    assistant_message_id TEXT,
    result_hash TEXT,
    generation INTEGER NOT NULL CHECK(generation > 0),
    image_hash TEXT NOT NULL,
    PRIMARY KEY(store_id, request_id),
    UNIQUE(store_id, turn_id, task),
    UNIQUE(store_id, assistant_message_id),
    FOREIGN KEY(store_id, request_id) REFERENCES image_publish(store_id, request_id),
    CHECK ((task = 'persistTurnStart' AND assistant_message_id IS NULL AND result_hash IS NULL)
        OR (task = 'persistTurnResult' AND assistant_message_id IS NOT NULL AND result_hash IS NOT NULL))
) STRICT;";

pub struct AndroidImageStore {
    db: Sqlite,
    _directory: File,
    lock_path: PathBuf,
    store_id: String,
    binding: String,
    binding_hash: String,
    migrations_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateReceipt {
    pub local_session_id: String,
    pub upstream_session_id: String,
    pub original_request_hash: String,
}

impl CreateReceipt {
    /// 回执为空(null/非对象)时返回 None；对象形态只严格取三字段。
    pub(super) fn from_json_opt(value: &Value) -> Result<Option<Self>> {
        let Some(fields) = value.as_object() else {
            return Ok(None);
        };
        let text = |name: &str| -> Result<String> {
            fields[name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| wire::INVALID_REQUEST.into())
        };
        Ok(Some(Self {
            local_session_id: text("localSessionId")?,
            upstream_session_id: text("upstreamSessionId")?,
            original_request_hash: text("originalRequestHash")?,
        }))
    }
}

/// turn 两阶段任务形态：start 固定用户消息身份，result 追加助手消息与结果摘要。
pub const TURN_START_TASK: &str = "persistTurnStart";
pub const TURN_RESULT_TASK: &str = "persistTurnResult";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnReceipt {
    pub task: &'static str,
    pub turn_id: String,
    pub start_request_id: String,
    pub plan_hash: String,
    pub user_message_id: String,
    pub assistant_message_id: Option<String>,
    pub result_hash: Option<String>,
}

impl TurnReceipt {
    /// 严格校验字段格式与任务形态；start 与 result 的可空字段互斥。
    pub fn validate(&self) -> Result<()> {
        let result = match self.task {
            TURN_START_TASK => false,
            TURN_RESULT_TASK => true,
            _ => return Err(wire::INVALID_REQUEST.into()),
        };
        if !uuid_text(&self.turn_id)
            || !uuid_text(&self.start_request_id)
            || !sha256(&self.plan_hash)
            || result != self.assistant_message_id.is_some()
            || result != self.result_hash.is_some()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        super::check_upstream_id(&self.user_message_id, "msg")?;
        if let Some(id) = &self.assistant_message_id {
            super::check_upstream_id(id, "msg")?;
        }
        if let Some(hash) = &self.result_hash {
            if !sha256(hash) {
                return Err(wire::INVALID_REQUEST.into());
            }
        }
        Ok(())
    }

    /// 只接受恰好七个回执键；多键、缺键或类型不符一律拒绝。
    pub fn from_json(value: &Value) -> Result<Self> {
        let fields = value
            .as_object()
            .filter(|fields| fields.len() == 7)
            .ok_or(wire::INVALID_REQUEST)?;
        for name in ["task", "turnId", "startRequestId", "planHash", "userMessageId", "assistantMessageId", "resultHash"] {
            if !fields.contains_key(name) {
                return Err(wire::INVALID_REQUEST.into());
            }
        }
        let task = match fields["task"].as_str() {
            Some(TURN_START_TASK) => TURN_START_TASK,
            Some(TURN_RESULT_TASK) => TURN_RESULT_TASK,
            _ => return Err(wire::INVALID_REQUEST.into()),
        };
        let text = |name: &str| -> Result<String> {
            fields[name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| wire::INVALID_REQUEST.into())
        };
        let receipt = Self {
            task,
            turn_id: text("turnId")?,
            start_request_id: text("startRequestId")?,
            plan_hash: text("planHash")?,
            user_message_id: text("userMessageId")?,
            assistant_message_id: fields["assistantMessageId"].as_str().map(str::to_owned),
            result_hash: fields["resultHash"].as_str().map(str::to_owned),
        };
        receipt.validate()?;
        Ok(receipt)
    }

    /// 回执为空(null)时返回 None；其余形态交给 from_json 严格还原。
    pub fn from_json_opt(value: &Value) -> Result<Option<Self>> {
        if value.is_null() {
            return Ok(None);
        }
        Ok(Some(Self::from_json(value)?))
    }

    /// 发布/核验载荷中的规范回执形态；键序由 binder 的 canonical encode 统一。
    pub fn to_json(&self) -> Value {
        json!({
            "task":self.task,"turnId":self.turn_id,"startRequestId":self.start_request_id,
            "planHash":self.plan_hash,"userMessageId":self.user_message_id,
            "assistantMessageId":self.assistant_message_id,"resultHash":self.result_hash,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Published {
    pub request_id: String,
    pub generation: u64,
    pub image_hash: String,
    pub create_receipt: Option<CreateReceipt>,
    pub turn_receipt: Option<TurnReceipt>,
}

/// 成功回执出库后，外层事务仍持有槽锁直到远端结果核验结束。
#[derive(Debug)]
pub struct Publication {
    pub committed: Published,
    _slot_lock: File,
}

#[derive(Clone, Copy)]
pub enum Intent<'a> {
    Read,
    Init,
    Create { local_session_id: &'a str },
    TurnStart { receipt: &'a TurnReceipt },
    TurnResult { receipt: &'a TurnReceipt },
}

enum CheckoutIntent {
    Read,
    Init,
    Create(String),
    TurnStart(TurnReceipt),
    TurnResult(TurnReceipt),
}

/// 只由已鉴权的 Binder 连接创建。死亡通知与最终发布共用同一把锁。
pub struct ActiveEpoch {
    id: String,
    active: Mutex<bool>,
}

impl ActiveEpoch {
    pub fn new(id: String) -> Result<Self> {
        if !uuid_text(&id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(Self {
            id,
            active: Mutex::new(true),
        })
    }

    pub fn revoke(&self) {
        if let Ok(mut active) = self.active.lock() {
            *active = false;
        }
    }

    pub(super) fn require_active(&self) -> Result<()> {
        drop(self.claim()?);
        Ok(())
    }

    fn claim(&self) -> Result<MutexGuard<'_, bool>> {
        let active = self.active.lock().map_err(|_| wire::UNAVAILABLE)?;
        if !*active {
            return Err(wire::STALE_EPOCH.into());
        }
        Ok(active)
    }
}

pub struct Checkout<'a> {
    store: &'a AndroidImageStore,
    _slot_lock: File,
    intent: CheckoutIntent,
    publication_id: String,
    request_id: String,
    request_hash: String,
    epoch: &'a ActiveEpoch,
    generation: u64,
    image_hash: Option<String>,
    image: Vec<u8>,
}

/// 验证器通过同一受信 worker 重新以只读连接打开候选。这些值取该次核对的真实回执。
pub struct ImageVerification {
    pub generation: u64,
    pub image_hash: String,
    pub migrations_hash: String,
    pub create_receipt: Option<CreateReceipt>,
    pub turn_receipt: Option<TurnReceipt>,
}

pub struct Candidate<'a> {
    pub phase: VerificationPhase,
    pub generation: u64,
    pub image_hash: &'a str,
    pub image: &'a [u8],
    pub migrations_hash: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationPhase {
    Candidate,
    Committed,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CommittedHead {
    pub generation: u64,
    pub image_hash: String,
    pub bytes: usize,
}

impl AndroidImageStore {
    /// private_root 必须是宿主管理的应用私有目录。migrations_hash 取已核安装闭包。
    pub fn open(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
        migrations_hash: &str,
    ) -> Result<Self> {
        Self::open_mode(core, private_root, installed, scope, migrations_hash, true, true)
    }

    /// 查询或恢复可使用已登记的存储，不能新建映像数据库、插入空槽或触发迁移。
    pub(super) fn open_existing(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
        migrations_hash: &str,
    ) -> Result<Self> {
        Self::open_mode(core, private_root, installed, scope, migrations_hash, false, false)
    }

    /// 已有创建记录的旧档首次显式启用时可升级表，仍禁止新建文件、重置旧槽。
    pub(super) fn upgrade_existing(
        core: &CoreHost, private_root: &Path, installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope, migrations_hash: &str,
    ) -> Result<Self> {
        Self::open_mode(core, private_root, installed, scope, migrations_hash, false, true)
    }

    fn open_mode(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
        migrations_hash: &str,
        create: bool,
        migrate: bool,
    ) -> Result<Self> {
        let installation = android_journal::identity(installed, scope)?;
        if !sha256(migrations_hash) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let binding = stable_binding([
            &scope.local_principal_id,
            &scope.project_id,
            &scope.service_store_id,
            &installed.binding.component_id,
            &installed.binding.generation,
            &installed.binding.runtime_build,
        ])?;
        let binding_hash = digest(binding.as_bytes());
        let directory = directory_lease(private_root)?;
        if !node(&private_root.join(DB_NAME), false)? && !create {
            return Err(wire::NOT_FOUND.into());
        }
        node(&private_root.join(format!("{DB_NAME}-journal")), false)?;
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &private_root.join(DB_NAME),
            create,
            false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            match (scalar(db, "PRAGMA application_id")?, scalar(db, "PRAGMA user_version")?) {
                (0, 0) if create && scalar(db, "SELECT count(*) FROM sqlite_schema")? == 0 => {
                    db.exec(SCHEMA)?;
                    db.exec(TURN_SCHEMA)?;
                    db.exec(&format!("PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=3;"))?;
                }
                // v1→v2 迁移只追加 turn 账本，既有映像与 create 发布历史保持原值。
                (APPLICATION_ID, 1) if migrate => {
                    db.exec(TURN_SCHEMA)?;
                    db.exec(&format!("PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=3;"))?;
                }
                // 相同正文可以属于不同轮次。保留旧映像及发布外键，仅去掉正文摘要的全槽唯一约束。
                (APPLICATION_ID, 2) if migrate => {
                    db.exec("ALTER TABLE turn_receipt RENAME TO turn_receipt_v2;")?;
                    db.exec(TURN_SCHEMA)?;
                    db.exec("INSERT INTO turn_receipt SELECT * FROM turn_receipt_v2;
                             DROP TABLE turn_receipt_v2; PRAGMA user_version=3;")?;
                }
                (APPLICATION_ID, 3) => {}
                _ => return Err(wire::UNAVAILABLE.into()),
            }
            let fields = [json!(installation), json!(binding_hash), json!(migrations_hash)];
            let id = json!(scope.service_store_id);
            let rows = db.query(
                "SELECT installation,binding_hash,migrations_hash FROM image_store WHERE store_id=?",
                std::slice::from_ref(&id),
            )?;
            match rows.as_slice() {
                [] if create => db.run(
                    "INSERT INTO image_store(store_id,installation,binding_hash,migrations_hash) VALUES(?,?,?,?)",
                    &[id, fields[0].clone(), fields[1].clone(), fields[2].clone()],
                ),
                [row] if row.as_slice() == fields => Ok(()),
                _ => Err(wire::SCOPE_MISMATCH.into()),
            }
        })?;
        Ok(Self {
            db,
            _directory: directory,
            lock_path: private_root.join(format!("opencode-image-{}.lock", scope.service_store_id)),
            store_id: scope.service_store_id.clone(),
            binding,
            binding_hash,
            migrations_hash: migrations_hash.into(),
        })
    }

    pub fn binding_hash(&self) -> &str {
        &self.binding_hash
    }

    pub fn migrations_hash(&self) -> &str {
        &self.migrations_hash
    }

    pub(super) fn db_binding(&self) -> Result<Value> {
        // 这是宿主生成且持久绑定的六字段预像，外部 checkout 不可替换这些值。
        let (_, principal, project, store, component, generation, build): (
            &str,
            &str,
            &str,
            &str,
            &str,
            &str,
            &str,
        ) = serde_json::from_str(&self.binding).map_err(|_| wire::UNAVAILABLE)?;
        Ok(json!({
            "localPrincipalId":principal,"projectId":project,"serviceStoreId":store,
            "componentId":component,"generation":generation,"runtimeBuild":build,
        }))
    }

    /// 只用于准备任务选择。正式领取槽锁后仍要重查代次并按原字节验证映像。
    pub fn committed_head(&self) -> Result<Option<CommittedHead>> {
        let rows = self.db.query(
            "SELECT generation,image_hash,length(image) FROM image_store WHERE store_id=?",
            &[json!(self.store_id)],
        )?;
        match rows.as_slice() {
            [row] if row[0] == 0 && row[1].is_null() && row[2].is_null() => Ok(None),
            [row] => {
                let generation = positive_counter(&row[0])?;
                let image_hash = row[1]
                    .as_str()
                    .filter(|hash| sha256(hash))
                    .ok_or(wire::UNAVAILABLE)?;
                let bytes = row[2]
                    .as_u64()
                    .and_then(|bytes| usize::try_from(bytes).ok())
                    .filter(|bytes| (512..=MAX_IMAGE).contains(bytes))
                    .ok_or(wire::UNAVAILABLE)?;
                Ok(Some(CommittedHead {
                    generation,
                    image_hash: image_hash.into(),
                    bytes,
                }))
            }
            _ => Err(wire::UNAVAILABLE.into()),
        }
    }

    pub fn create_request_hash(&self, request_id: &str, local_session_id: &str) -> Result<String> {
        if !uuid_text(request_id) || !uuid_text(local_session_id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let bytes = serde_json::to_vec(&(&self.binding, request_id, local_session_id))
            .map_err(|_| wire::INVALID_REQUEST)?;
        Ok(digest(&bytes))
    }

    /// turn 原写命令摘要：固定 binding、请求号与回执全字段，防止字段跨请求换用。
    pub fn turn_request_hash(&self, request_id: &str, receipt: &TurnReceipt) -> Result<String> {
        receipt.validate()?;
        if !uuid_text(request_id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let bytes = serde_json::to_vec(&(
            &self.binding,
            receipt.task,
            request_id,
            &receipt.turn_id,
            &receipt.start_request_id,
            &receipt.plan_hash,
            &receipt.user_message_id,
            &receipt.assistant_message_id,
            &receipt.result_hash,
        ))
        .map_err(|_| wire::INVALID_REQUEST)?;
        Ok(digest(&bytes))
    }

    /// 账本行只证明宿主已持久发布。向 Binder 确认 known 前，还须在当前已提交映像复查同库行。
    pub fn published(&self, request_id: &str, request_hash: &str) -> Result<Option<Published>> {
        if !uuid_text(request_id) || !sha256(request_hash) {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.published_at(request_id, request_id, request_hash)
    }

    // 两次写共用外层原号。仅在 SQLite 内按操作区分键，旧五方法和历史原号保持原义。
    pub(super) fn turn_publication(&self, id: &str, task: &str, hash: &str) -> Result<Option<Published>> {
        if !uuid_text(id) || !sha256(hash) || !matches!(task, TURN_START_TASK | TURN_RESULT_TASK) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let key = if task == TURN_RESULT_TASK { format!("result/{id}") } else { id.into() };
        let row = self.published_at(&key, id, hash)?;
        if let Some(value) = &row {
            if !value.turn_receipt.as_ref().is_some_and(|r| r.task == task && r.start_request_id == id) {
                return Err(wire::CONFLICT.into());
            }
        }
        Ok(row)
    }

    fn published_at(&self, key: &str, request_id: &str, request_hash: &str) -> Result<Option<Published>> {
        let rows = self.db.query(
            "SELECT request_hash,generation,image_hash,local_id,upstream_id FROM image_publish
             WHERE store_id=? AND request_id=?",
            &[json!(self.store_id), json!(key)],
        )?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] if row[0] != request_hash => Err(wire::CONFLICT.into()),
            [row] => {
                let generation = positive_counter(&row[1])?;
                let image_hash = row[2]
                    .as_str()
                    .filter(|value| sha256(value))
                    .ok_or(wire::UNAVAILABLE)?;
                let create_receipt = match (&row[3], &row[4]) {
                    (Value::Null, Value::Null) => None,
                    (Value::String(local), Value::String(upstream))
                        if self.create_request_hash(request_id, local)? == request_hash =>
                    {
                        super::check_upstream_id(upstream, "ses")?;
                        Some(CreateReceipt {
                            local_session_id: local.clone(),
                            upstream_session_id: upstream.clone(),
                            original_request_hash: request_hash.into(),
                        })
                    }
                    _ => return Err(wire::UNAVAILABLE.into()),
                };
                let turn_receipt = self.turn_receipt(key, request_hash)?;
                Ok(Some(Published {
                    request_id: request_id.into(),
                    generation,
                    image_hash: image_hash.into(),
                    create_receipt,
                    turn_receipt,
                }))
            }
            _ => Err(wire::UNAVAILABLE.into()),
        }
    }

    /// 同请求号登记的 turn 回执；缺行视为无 turn 任务，行存在则严格还原。
    fn turn_receipt(&self, request_id: &str, request_hash: &str) -> Result<Option<TurnReceipt>> {
        let rows = self.db.query(
            "SELECT request_hash,task,turn_id,start_request_id,plan_hash,user_message_id,assistant_message_id,result_hash
             FROM turn_receipt WHERE store_id=? AND request_id=?",
            &[json!(self.store_id), json!(request_id)],
        )?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => {
                if row[0] != request_hash {
                    return Err(wire::CONFLICT.into());
                }
                let task = match row[1].as_str() {
                    Some(TURN_START_TASK) => TURN_START_TASK,
                    Some(TURN_RESULT_TASK) => TURN_RESULT_TASK,
                    _ => return Err(wire::UNAVAILABLE.into()),
                };
                let text = |index: usize| -> Result<String> {
                    row[index]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| wire::UNAVAILABLE.into())
                };
                let receipt = TurnReceipt {
                    task,
                    turn_id: text(2)?,
                    start_request_id: text(3)?,
                    plan_hash: text(4)?,
                    user_message_id: text(5)?,
                    assistant_message_id: row[6].as_str().map(str::to_owned),
                    result_hash: row[7].as_str().map(str::to_owned),
                };
                // 宿主自有账本形态被破坏属于不可用，而不是无效请求。
                receipt.validate().map_err(|_| wire::UNAVAILABLE.to_owned())?;
                Ok(Some(receipt))
            }
            _ => Err(wire::UNAVAILABLE.into()),
        }
    }

    /// 仅供可信宿主调用，Binder 的 UID、组件代次、限时和 epoch 须由调用方先核实。
    pub fn checkout<'a>(
        &'a self,
        intent: Intent<'_>,
        request_id: &str,
        request_hash: &str,
        epoch: &'a ActiveEpoch,
    ) -> Result<Checkout<'a>> {
        drop(epoch.claim()?);
        if !uuid_text(request_id) || !sha256(request_hash) {
            return Err(wire::INVALID_REQUEST.into());
        }
        match intent {
            Intent::Create { local_session_id } => {
                if self.create_request_hash(request_id, local_session_id)? != request_hash {
                    return Err(wire::CONFLICT.into());
                }
            }
            Intent::TurnStart { receipt } | Intent::TurnResult { receipt } => {
                if self.turn_request_hash(request_id, receipt)? != request_hash {
                    return Err(wire::CONFLICT.into());
                }
            }
            _ => {}
        }
        node(&self.lock_path, false)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock_path)
            .map_err(|_| wire::UNAVAILABLE)?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => wire::BUSY,
            TryLockError::Error(_) => wire::UNAVAILABLE,
        })?;
        if !matches!(intent, Intent::Read) && self.published(request_id, request_hash)?.is_some() {
            return Err(wire::CONFLICT.into());
        }
        let (generation, image_hash) = self.head(&self.db)?;
        if matches!(intent, Intent::Init) != (generation == 0) {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        // turn 必须发生在已初始化的会话映像之上。
        if generation == 0 && matches!(intent, Intent::TurnStart { .. } | Intent::TurnResult { .. }) {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let image = match &image_hash {
            None => Vec::new(),
            Some(hash) => self.read_committed_image(generation, hash)?,
        };
        Ok(Checkout {
            store: self,
            _slot_lock: lock,
            publication_id: request_id.into(),
            intent: match intent {
                Intent::Read => CheckoutIntent::Read,
                Intent::Init => CheckoutIntent::Init,
                Intent::Create { local_session_id } => {
                    CheckoutIntent::Create(local_session_id.into())
                }
                Intent::TurnStart { receipt } => CheckoutIntent::TurnStart(receipt.clone()),
                Intent::TurnResult { receipt } => CheckoutIntent::TurnResult(receipt.clone()),
            },
            request_id: request_id.into(),
            request_hash: request_hash.into(),
            epoch,
            generation,
            image_hash,
            image,
        })
    }

    fn read_committed_image(&self, generation: u64, image_hash: &str) -> Result<Vec<u8>> {
        let image = self.db.read_blob_bounded(
            "SELECT image FROM image_store WHERE store_id=? AND generation=? AND image_hash=?",
            &[json!(self.store_id), json!(generation), json!(image_hash)], MAX_IMAGE,
        )?.ok_or(wire::UNAVAILABLE)?;
        validate_image(&image, image_hash)?;
        Ok(image)
    }

    fn head(&self, db: &Sqlite) -> Result<(u64, Option<String>)> {
        match db
            .query(
                "SELECT generation,image_hash FROM image_store WHERE store_id=?",
                &[json!(self.store_id)],
            )?
            .as_slice()
        {
            [row] if row[0] == 0 && row[1].is_null() => Ok((0, None)),
            [row] => {
                let hash = row[1]
                    .as_str()
                    .filter(|value| sha256(value))
                    .ok_or(wire::UNAVAILABLE)?;
                Ok((positive_counter(&row[0])?, Some(hash.into())))
            }
            _ => Err(wire::UNAVAILABLE.into()),
        }
    }
}

impl Checkout<'_> {
    pub fn epoch(&self) -> &str {
        &self.epoch.id
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn image_hash(&self) -> Option<&str> {
        self.image_hash.as_deref()
    }
    pub fn image(&self) -> &[u8] {
        &self.image
    }

    /// 带票候选返回后才有真实助手 ID。调用方已经逐字段核对原授权和 worker 写帧摘要。
    pub(super) fn bind_stage(&mut self, receipt: TurnReceipt) -> Result<()> {
        receipt.validate()?;
        if !matches!(self.intent, CheckoutIntent::Read) || self.generation == 0
            || receipt.start_request_id != self.request_id
            || self.store.turn_publication(&self.request_id, receipt.task, &self.request_hash)?.is_some()
        { return Err(wire::CONFLICT.into()); }
        self.intent = if receipt.task == TURN_RESULT_TASK {
            self.publication_id = format!("result/{}", self.request_id);
            CheckoutIntent::TurnResult(receipt)
        } else { CheckoutIntent::TurnStart(receipt) };
        Ok(())
    }

    pub(super) fn publication_scope(&self) -> (&str, &str, &str, &str) {
        (
            &self.request_id,
            &self.request_hash,
            self.store.binding_hash(),
            self.store.migrations_hash(),
        )
    }

    /// 先核候选，持久提交后再核真实落盘映像。后一次失败时保留原请求的持久结果。
    pub fn publish(
        self,
        image: &[u8],
        image_hash: &str,
        deadline: Instant,
        mut verify: impl FnMut(Candidate<'_>) -> Result<ImageVerification>,
    ) -> Result<Publication> {
        drop(self.epoch.claim()?);
        check_deadline(deadline)?;
        if matches!(self.intent, CheckoutIntent::Read) {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        validate_image(image, image_hash)?;
        let generation = self
            .generation
            .checked_add(1)
            .filter(|value| i64::try_from(*value).is_ok())
            .ok_or(wire::LIMIT)?;
        let verified = verify_image(&mut verify, Candidate {
            phase: VerificationPhase::Candidate,
            generation,
            image_hash,
            image,
            migrations_hash: &self.store.migrations_hash,
        })?;
        match (&self.intent, &verified.create_receipt, &verified.turn_receipt) {
            (CheckoutIntent::Init, None, None) => {}
            (CheckoutIntent::Create(local_session_id), Some(receipt), None)
                if &receipt.local_session_id == local_session_id
                    && receipt.original_request_hash == self.request_hash =>
            {
                super::check_upstream_id(&receipt.upstream_session_id, "ses")?;
            }
            // turn 回执必须与领取时的意图逐字段一致。
            (CheckoutIntent::TurnStart(expected), None, Some(receipt))
            | (CheckoutIntent::TurnResult(expected), None, Some(receipt))
                if receipt == expected => {}
            _ => return Err(wire::CONFLICT.into()),
        }
        let receipt = verified.create_receipt;
        let turn_receipt = verified.turn_receipt;
        // 只在提交时持有代次锁，避免耗时验证挡住死亡通知。
        let active = self.epoch.claim()?;
        check_deadline(deadline)?;
        self.store.db.transaction(|db| {
            check_deadline(deadline)?;
            let (current, current_hash) = self.store.head(db)?;
            if current != self.generation || current_hash != self.image_hash {
                return Err(wire::CONFLICT.into());
            }
            if let Some(row) = &receipt {
                let occupied = db.query(
                    "SELECT 1 FROM image_publish WHERE store_id=? AND (local_id=? OR upstream_id=?)",
                    &[json!(self.store.store_id), json!(row.local_session_id), json!(row.upstream_session_id)],
                )?;
                if !occupied.is_empty() {
                    return Err(wire::CONFLICT.into());
                }
            }
            // turn 账本约束：start 与 result 各一笔；result 必须沿用同 start 身份。
            match (&self.intent, &turn_receipt) {
                (CheckoutIntent::TurnStart(_), Some(row)) => {
                    let occupied = db.query(
                        "SELECT 1 FROM turn_receipt WHERE store_id=? AND turn_id=?",
                        &[json!(self.store.store_id), json!(row.turn_id)],
                    )?;
                    if !occupied.is_empty() {
                        return Err(wire::CONFLICT.into());
                    }
                }
                (CheckoutIntent::TurnResult(_), Some(row)) => {
                    let started = db.query(
                        "SELECT 1 FROM turn_receipt WHERE store_id=? AND task=? AND turn_id=?
                         AND start_request_id=? AND plan_hash=? AND user_message_id=?",
                        &[json!(self.store.store_id), json!(TURN_START_TASK), json!(row.turn_id),
                          json!(row.start_request_id), json!(row.plan_hash), json!(row.user_message_id)],
                    )?;
                    let done = db.query(
                        "SELECT 1 FROM turn_receipt WHERE store_id=? AND task=? AND turn_id=?",
                        &[json!(self.store.store_id), json!(TURN_RESULT_TASK), json!(row.turn_id)],
                    )?;
                    if started.is_empty() || !done.is_empty() {
                        return Err(wire::CONFLICT.into());
                    }
                }
                _ => {}
            }
            // 比较前代、写原始 BLOB 和原请求收据都在同一 IMMEDIATE 事务。
            db.run_blob_bounded(
                "UPDATE image_store SET generation=?,image_hash=?,image=?
                 WHERE store_id=? AND generation=? AND image_hash IS ?",
                &[json!(generation),json!(image_hash),Value::Null,json!(self.store.store_id),
                   json!(self.generation),json!(self.image_hash)], 3, image, MAX_IMAGE,
            )?;
            if scalar(db, "SELECT changes()")? != 1 {
                return Err(wire::CONFLICT.into());
            }
            db.run(
                "INSERT INTO image_publish(store_id,request_id,request_hash,generation,image_hash,local_id,upstream_id)
                 VALUES(?,?,?,?,?,?,?)",
                &[json!(self.store.store_id),json!(self.publication_id),json!(self.request_hash),
                  json!(generation),json!(image_hash),json!(receipt.as_ref().map(|row| &row.local_session_id)),
                  json!(receipt.as_ref().map(|row| &row.upstream_session_id))],
            )?;
            // turn 账本在 image_publish 之后登记，外键指向同一发布行。
            if let Some(row) = &turn_receipt {
                db.run(
                    "INSERT INTO turn_receipt(store_id,request_id,request_hash,task,turn_id,start_request_id,plan_hash,user_message_id,assistant_message_id,result_hash,generation,image_hash)
                     VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                    &[json!(self.store.store_id),json!(self.publication_id),json!(self.request_hash),
                      json!(row.task),json!(row.turn_id),json!(row.start_request_id),json!(row.plan_hash),
                      json!(row.user_message_id),json!(row.assistant_message_id),json!(row.result_hash),
                      json!(generation),json!(image_hash)],
                )?;
            }
            Ok(())
        })?;
        drop(active);
        let expected = Published {
            request_id: self.request_id.clone(),
            generation,
            image_hash: image_hash.into(),
            create_receipt: receipt,
            turn_receipt,
        };
        check_deadline(deadline)?;
        self.epoch.require_active()?;
        // 槽锁仍在本租约中。直接按发布账本重新读取，避免复验时再次领取同一把锁。
        let committed = self.store.published_at(&self.publication_id, &self.request_id, &self.request_hash)?
            .filter(|row| row == &expected)
            .ok_or(wire::UNAVAILABLE)?;
        let image = self.store.read_committed_image(generation, image_hash)?;
        check_deadline(deadline)?;
        let readback = verify_image(&mut verify, Candidate {
            phase: VerificationPhase::Committed,
            generation,
            image_hash,
            image: &image,
            migrations_hash: &self.store.migrations_hash,
        })?;
        if readback.create_receipt != committed.create_receipt
            || readback.turn_receipt != committed.turn_receipt
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let _active = self.epoch.claim()?;
        check_deadline(deadline)?;
        Ok(Publication {
            committed,
            _slot_lock: self._slot_lock,
        })
    }
}

fn check_deadline(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline {
        return Err(wire::TIMEOUT.into());
    }
    Ok(())
}

fn verify_image(
    verify: &mut impl FnMut(Candidate<'_>) -> Result<ImageVerification>,
    candidate: Candidate<'_>,
) -> Result<ImageVerification> {
    let generation = candidate.generation;
    let image_hash = candidate.image_hash;
    let migrations_hash = candidate.migrations_hash;
    let verified = verify(candidate)?;
    if verified.generation != generation
        || verified.image_hash != image_hash
        || verified.migrations_hash != migrations_hash
    {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    Ok(verified)
}

fn sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn validate_image(image: &[u8], expected: &str) -> Result<()> {
    if image.len() > MAX_IMAGE {
        return Err(wire::LIMIT.into());
    }
    if image.len() < 512
        || !image.starts_with(b"SQLite format 3\0")
        || image[18..20] != [1, 1]
        || image[21..24] != [64, 32, 32]
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    let raw_page = usize::from(u16::from_be_bytes([image[16], image[17]]));
    let page = if raw_page == 1 { 65536 } else { raw_page };
    if !(512..=65536).contains(&page)
        || !page.is_power_of_two()
        || !image.len().is_multiple_of(page)
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    if digest(image) != expected {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    Ok(())
}

fn positive_counter(value: &Value) -> Result<u64> {
    value
        .as_u64()
        .filter(|value| *value > 0)
        .ok_or_else(|| wire::UNAVAILABLE.into())
}

fn scalar(db: &Sqlite, sql: &str) -> Result<i64> {
    db.query(sql, &[])?
        .first()
        .and_then(|row| row.first())
        .and_then(Value::as_i64)
        .ok_or_else(|| wire::UNAVAILABLE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opencode_session::{AIDL_SHA256, Deployment, OPENAPI_SHA256, RuntimeBinding};
    use crate::opencode_session::android_store_binder::{
        AttachAuthority, AttachIdentity, CallbackOrigin, InitPreparation, Operation,
        ReadPreparation, Request,
    };
    use uuid::Uuid;

    #[test]
    fn publication_survives_reopen_and_rejects_conflicting_writes() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let uid = || Uuid::new_v4().to_string();
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("out")
            .join(format!("opencode-pie-store-test-{}", uid()));
        let projects = directory.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let core = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let scope = wire::HandshakeScope {
            local_principal_id: uid(),
            project_id: uid(),
            service_store_id: uid(),
        };
        let installed = wire::InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.OpenCodeService".into(),
            signer_sha256: digest(b"test cert"),
            runtime_artifact_sha256: digest(b"test runtime"),
            binding: RuntimeBinding {
                component_id: "opencode".into(),
                generation: "d1".into(),
                runtime_build: "r1".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        };
        // 用真实 SQLite 生成超过旧 2 MiB 包装器上限的映像。
        let source = directory.join("test-image.sqlite");
        let sqlite = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider().unwrap()).unwrap(),
            &source,
            true,
            false,
        )
        .unwrap();
        sqlite
            .exec("CREATE TABLE source(value BLOB); INSERT INTO source VALUES(zeroblob(3000000));")
            .unwrap();
        drop(sqlite);
        let image = std::fs::read(source).unwrap();
        let image_hash = digest(&image);
        let migrations = digest(b"synthetic migrations");
        let open =
            || AndroidImageStore::open(&core, &directory, &installed, &scope, &migrations).unwrap();
        let first = open();
        let second = open();
        let epoch = ActiveEpoch::new(uid()).unwrap();
        let init = uid();
        let init_hash = digest(b"init");
        let lease = first
            .checkout(Intent::Init, &init, &init_hash, &epoch)
            .unwrap();
        assert!(lease.image().is_empty());
        assert!(
            matches!(second.checkout(Intent::Init, &init, &init_hash, &epoch), Err(code) if code == wire::BUSY)
        );
        let verified = |candidate: Candidate<'_>, create_receipt| {
            Ok(ImageVerification {
                generation: candidate.generation,
                image_hash: candidate.image_hash.into(),
                migrations_hash: candidate.migrations_hash.into(),
                create_receipt,
                turn_receipt: None,
            })
        };
        let deadline = || Instant::now() + std::time::Duration::from_secs(15);
        drop(lease);
        let (authority, service, host, attach) = attach_store(&first, &migrations);
        let (mut ready, request) = InitPreparation::start(&authority, &first, &init, deadline()).unwrap();
        let prepare = Request::parse(Operation::PrepareStore, &request).unwrap();
        let encode = |op, params| {
            Request::encode(op, &init, attach.epoch(), attach.binding_hash(), params).unwrap()
        };
        let checkout = encode(Operation::Checkout,
            json!({"task":"initStore","mode":"write","requestHash":prepare.params()["requestHash"]}));
        assert!(matches!(ready.checkout(host, &checkout), Err(code) if code == wire::IDENTITY_MISMATCH));
        let raw = ready.checkout(service, &checkout).unwrap();
        let checked_out = Request::parse(Operation::Checkout, &checkout).unwrap().verify_reply(&raw).unwrap();
        let ticket = &checked_out["ticket"];
        assert_eq!(checked_out["bytes"], 0);
        assert!(matches!(ready.checkout(service, &checkout), Err(code) if code == wire::CONFLICT));
        let request = encode(Operation::Publish,
            json!({"ticket":ticket,"candidateHash":image_hash,"candidateBytes":image.len(),
                "migrationsHash":migrations,"baseGeneration":"0","baseImageHash":null,"createReceipt":null}));
        let mut checks = Vec::new();
        let response = ready.publish(service, &request, &image, |raw, bytes, _| {
            let verification = Request::parse(Operation::VerifyImage, raw)?;
            checks.push((verification.params()["phase"].clone(), verification.params()["verifyId"].clone()));
            assert_eq!(bytes, image.as_slice());
            let mut data = verification.params().clone();
            data.as_object_mut().unwrap().remove("bytes");
            data["valid"] = json!(true);
            verification.reply(data)
        }).unwrap();
        let published = Request::parse(Operation::Publish, &request).unwrap().verify_reply(&response).unwrap();
        assert_eq!(published["generation"], "1");
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].0, "candidate");
        assert_eq!(checks[1].0, "committed");
        assert_ne!(checks[0].1, checks[1].1);
        assert!(matches!(second.checkout(Intent::Read, &init, &init_hash, &epoch), Err(code) if code == wire::BUSY));
        assert!(matches!(
            ready.publish(service, &request, &image, |_, _, _| panic!("重复发布不得复验")),
            Err(code) if code == wire::CONFLICT
        ));
        let release = encode(Operation::Release, json!({"ticket":ticket,"reason":"finish","observation":null}));
        let released = ready.release(service, &release).unwrap();
        assert_eq!(ready.release(service, &release).unwrap(), released);
        let finished = prepare.reply(json!({
            "task":"initStore","migrationsHash":migrations,"head":{"generation":"1","imageHash":image_hash},
        })).unwrap();
        assert_eq!(ready.finish(&finished).unwrap().generation, 1);
        assert!(matches!(
            InitPreparation::start(&authority, &first, &uid(), deadline()),
            Err(code) if code == wire::CONFLICT
        ));
        drop(first);
        check_read_preparation(&second, &image, &image_hash, &migrations);

        let request = uid();
        let local = uid();
        let create_hash = second.create_request_hash(&request, &local).unwrap();
        let create = Intent::Create {
            local_session_id: &local,
        };
        let receipt = CreateReceipt {
            local_session_id: local.clone(),
            upstream_session_id: "ses_candidate".into(),
            original_request_hash: create_hash.clone(),
        };
        let lease = second
            .checkout(create, &request, &create_hash, &epoch)
            .unwrap();
        assert_eq!(lease.image(), image);
        assert_eq!(
            lease
                .publish(&image, &image_hash, deadline(), |candidate| {
                    epoch.revoke();
                    verified(candidate, Some(receipt.clone()))
                })
                .unwrap_err(),
            wire::STALE_EPOCH
        );
        assert!(second.published(&request, &create_hash).unwrap().is_none());
        let epoch = ActiveEpoch::new(uid()).unwrap();
        let lease = second
            .checkout(create, &request, &create_hash, &epoch)
            .unwrap();
        assert_eq!(
            lease
                .publish(&image, &image_hash, deadline(), |_| Err("rejected candidate".into()))
                .unwrap_err(),
            "rejected candidate"
        );
        assert!(second.published(&request, &create_hash).unwrap().is_none());

        let lease = second
            .checkout(create, &request, &create_hash, &epoch)
            .unwrap();
        assert_eq!(
            lease
                .publish(&image, &image_hash, deadline(), |candidate| {
                    if candidate.phase == VerificationPhase::Committed {
                        return Err("rejected readback".into());
                    }
                    verified(candidate, Some(receipt.clone()))
                })
                .unwrap_err(),
            "rejected readback"
        );
        drop(second);
        let reopened = open();
        let published = reopened.published(&request, &create_hash).unwrap().unwrap();
        assert_eq!(published.create_receipt, Some(receipt));
        assert!(
            matches!(reopened.published(&request, &digest(b"wrong")), Err(code) if code == wire::CONFLICT)
        );
        assert!(
            matches!(reopened.checkout(create, &request, &create_hash, &epoch), Err(code) if code == wire::CONFLICT)
        );
        let read_id = uid();
        let read_hash = digest(b"read");
        let read = reopened.checkout(Intent::Read, &read_id, &read_hash, &epoch);
        // 在读租约期间保留请求和摘要，核新一代未被拒写覆盖。
        assert_eq!(read.unwrap().generation(), 2);
    }

    fn attach_store(store: &AndroidImageStore, migrations: &str)
        -> (AttachAuthority, CallbackOrigin, CallbackOrigin, Request) {
        use std::time::{Duration, Instant};

        let uid = || Uuid::new_v4().to_string();
        let host = CallbackOrigin {
            uid: 10100,
            android_user: 0,
        };
        let service = CallbackOrigin {
            uid: 99015,
            android_user: 0,
        };
        let (authority, bytes) = AttachAuthority::new(
            AttachIdentity {
                request_id: uid(),
                epoch: uid(),
                handshake_id: uid(),
                binding_hash: store.binding_hash().into(),
                challenge: "1a".repeat(32),
                closure_hash: digest(b"fixture"),
                migrations_hash: migrations.into(),
            },
            host,
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        let attach = Request::parse(Operation::Attach, &bytes).unwrap();
        authority
            .confirm(
                service,
                &Request::encode(
                    Operation::Confirm,
                    attach.request_id(),
                    attach.epoch(),
                    attach.binding_hash(),
                    attach.params().clone(),
                )
                .unwrap(),
            )
            .unwrap();
        let mut data = attach.params().clone();
        data["attached"] = json!(true);
        authority
            .finish_attach(&attach.reply(data).unwrap())
            .unwrap();
        (authority, service, host, attach)
    }

    fn check_read_preparation(store: &AndroidImageStore, image: &[u8], hash: &str, migrations: &str) {
        use std::time::Duration;
        let (authority, service, host, attach) = attach_store(store, migrations);
        let uid = || Uuid::new_v4().to_string();
        let read_id = uid();
        let patience = Instant::now() + Duration::from_secs(15);
        let (mut preparation, bytes) =
            ReadPreparation::start(&authority, store, &read_id, patience).unwrap();
        assert!(
            matches!(ReadPreparation::start(&authority, store, &uid(), patience), Err(code) if code == wire::BUSY)
        );
        let prepare = Request::parse(Operation::PrepareStore, &bytes).unwrap();
        let encode = |op, params| {
            Request::encode(op, &read_id, attach.epoch(), attach.binding_hash(), params).unwrap()
        };
        let query = encode(
            Operation::Checkout,
            json!({
                "task":"verifyStore","mode":"read","requestHash":prepare.params()["requestHash"],
            }),
        );
        assert!(
            matches!(preparation.checkout(host, &query), Err(code) if code == wire::IDENTITY_MISMATCH)
        );
        let received = preparation.checkout(service, &query).unwrap();
        assert_eq!(received.image, image);
        let data = Request::parse(Operation::Checkout, &query)
            .unwrap()
            .verify_reply(&received.envelope)
            .unwrap();
        assert_eq!(data["sha256"], hash);
        assert!(
            matches!(preparation.checkout(service, &query), Err(code) if code == wire::CONFLICT)
        );
        let release = encode(
            Operation::Release,
            json!({"ticket":data["ticket"],"reason":"read_complete","observation":null}),
        );
        let reply = preparation.release(service, &release).unwrap();
        assert_eq!(preparation.release(service, &release).unwrap(), reply);
        let finished = prepare.reply(json!({
            "task":"verifyStore","migrationsHash":migrations,"head":{"generation":"1","imageHash":hash},
        })).unwrap();
        let head = preparation.finish(&finished).unwrap();
        assert_eq!(head.bytes, image.len());
        assert_eq!(head.image_hash, hash);
    }

    #[test]
    fn turn_receipts_validate_task_shapes_and_json_round_trip() {
        let start = TurnReceipt {
            task: TURN_START_TASK,
            turn_id: "66666666-6666-4666-8666-666666666666".into(),
            start_request_id: "77777777-7777-4777-8777-777777777777".into(),
            plan_hash: format!("sha256:{}", "a".repeat(64)),
            user_message_id: "msg_user".into(),
            assistant_message_id: None,
            result_hash: None,
        };
        start.validate().unwrap();
        assert_eq!(TurnReceipt::from_json(&start.to_json()).unwrap(), start);
        let result = TurnReceipt {
            task: TURN_RESULT_TASK,
            assistant_message_id: Some("msg_reply".into()),
            result_hash: Some(format!("sha256:{}", "b".repeat(64))),
            ..start.clone()
        };
        result.validate().unwrap();
        assert_eq!(TurnReceipt::from_json(&result.to_json()).unwrap(), result);
        // start 不得携带助手侧字段，result 不得缺失任一字段。
        assert!(TurnReceipt {
            assistant_message_id: Some("msg_reply".into()),
            result_hash: None,
            ..start.clone()
        }
        .validate()
        .is_err());
        assert!(TurnReceipt {
            assistant_message_id: None,
            result_hash: Some(format!("sha256:{}", "b".repeat(64))),
            ..start.clone()
        }
        .validate()
        .is_err());
        assert!(TurnReceipt { task: "persistTurnReset", ..start.clone() }.validate().is_err());
        assert!(TurnReceipt { plan_hash: "sha256:nothex".into(), ..start.clone() }.validate().is_err());
        assert!(TurnReceipt { user_message_id: "ses_wrong_prefix".into(), ..start.clone() }.validate().is_err());
        assert!(TurnReceipt { turn_id: "not-a-uuid".into(), ..start.clone() }.validate().is_err());
        // JSON 还原严格：多键、缺键、类型不符一律拒绝。
        let mut extra = start.to_json();
        extra["extra"] = json!(1);
        assert!(TurnReceipt::from_json(&extra).is_err());
        let mut missing = start.to_json();
        missing.as_object_mut().unwrap().remove("planHash");
        assert!(TurnReceipt::from_json(&missing).is_err());
        assert!(TurnReceipt::from_json(&json!("not an object")).is_err());
        assert!(TurnReceipt::from_json_opt(&Value::Null).unwrap().is_none());
        assert!(TurnReceipt::from_json_opt(&start.to_json()).unwrap().is_some());
    }

    fn turn_test_env(
        bundle: &std::ffi::OsStr,
    ) -> (CoreHost, PathBuf, wire::HandshakeScope, wire::InstalledBinding, String) {
        let uid = || Uuid::new_v4().to_string();
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("out")
            .join(format!("opencode-pie-turn-test-{}", uid()));
        let projects = directory.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let core = CoreHost::open(Path::new(bundle), &projects).unwrap();
        let scope = wire::HandshakeScope {
            local_principal_id: uid(),
            project_id: uid(),
            service_store_id: uid(),
        };
        let installed = wire::InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.OpenCodeService".into(),
            signer_sha256: digest(b"test cert"),
            runtime_artifact_sha256: digest(b"test runtime"),
            binding: RuntimeBinding {
                component_id: "opencode".into(),
                generation: "d1".into(),
                runtime_build: "r1".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        };
        let migrations = digest(b"turn synthetic migrations");
        (core, directory, scope, installed, migrations)
    }

    fn turn_test_image(core: &CoreHost, directory: &Path) -> (Vec<u8>, String) {
        let source = directory.join("turn-image.sqlite");
        let sqlite = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider().unwrap()).unwrap(),
            &source,
            true,
            false,
        )
        .unwrap();
        sqlite
            .exec("CREATE TABLE source(value BLOB); INSERT INTO source VALUES(zeroblob(600000));")
            .unwrap();
        drop(sqlite);
        let image = std::fs::read(source).unwrap();
        let hash = digest(&image);
        (image, hash)
    }

    /// 固定回执的核验器；候选与提交回读都原样确认。
    fn turn_verified(
        receipt: Option<TurnReceipt>,
    ) -> impl FnMut(Candidate<'_>) -> Result<ImageVerification> {
        move |candidate: Candidate<'_>| {
            Ok(ImageVerification {
                generation: candidate.generation,
                image_hash: candidate.image_hash.into(),
                migrations_hash: candidate.migrations_hash.into(),
                create_receipt: None,
                turn_receipt: receipt.clone(),
            })
        }
    }

    #[test]
    fn turn_start_and_result_publish_in_order_without_republish() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let uid = || Uuid::new_v4().to_string();
        let (core, directory, scope, installed, migrations) = turn_test_env(&bundle);
        let (image, image_hash) = turn_test_image(&core, &directory);
        let open =
            || AndroidImageStore::open(&core, &directory, &installed, &scope, &migrations).unwrap();
        let store = open();
        let epoch = ActiveEpoch::new(uid()).unwrap();
        let deadline = || Instant::now() + std::time::Duration::from_secs(15);
        // 先建立第 1 代：turn 必须发生在已有会话映像之上。
        let init = uid();
        let init_hash = digest(b"init");
        let lease = store.checkout(Intent::Init, &init, &init_hash, &epoch).unwrap();
        let published = lease
            .publish(&image, &image_hash, deadline(), turn_verified(None))
            .unwrap();
        assert_eq!(published.committed.generation, 1);
        drop(published);

        let start = TurnReceipt {
            task: TURN_START_TASK,
            turn_id: uid(),
            start_request_id: uid(),
            plan_hash: digest(b"turn plan"),
            user_message_id: "msg_user".into(),
            assistant_message_id: None,
            result_hash: None,
        };
        let start_id = uid();
        let start_hash = store.turn_request_hash(&start_id, &start).unwrap();
        // 原请求摘要不匹配时不得领取写租约。
        assert!(matches!(
            store.checkout(Intent::TurnStart { receipt: &start }, &start_id, &digest(b"wrong"), &epoch),
            Err(code) if code == wire::CONFLICT
        ));
        // 核验器回执与意图不一致被拒，账本不落行。
        let tampered = TurnReceipt { user_message_id: "msg_other".into(), ..start.clone() };
        let lease = store
            .checkout(Intent::TurnStart { receipt: &start }, &start_id, &start_hash, &epoch)
            .unwrap();
        assert_eq!(
            lease
                .publish(&image, &image_hash, deadline(), turn_verified(Some(tampered)))
                .unwrap_err(),
            wire::CONFLICT
        );
        assert!(store.published(&start_id, &start_hash).unwrap().is_none());
        // 正常 start：第 2 代并登记回执。
        let lease = store
            .checkout(Intent::TurnStart { receipt: &start }, &start_id, &start_hash, &epoch)
            .unwrap();
        let published = lease
            .publish(&image, &image_hash, deadline(), turn_verified(Some(start.clone())))
            .unwrap();
        assert_eq!(published.committed.generation, 2);
        assert_eq!(published.committed.turn_receipt, Some(start.clone()));
        drop(published);
        // 同 turnId 重复 start（换请求号）在提交事务内被拒。
        let dup_start_id = uid();
        let dup_start_hash = store.turn_request_hash(&dup_start_id, &start).unwrap();
        let dup = store
            .checkout(Intent::TurnStart { receipt: &start }, &dup_start_id, &dup_start_hash, &epoch)
            .unwrap();
        assert_eq!(
            dup.publish(&image, &image_hash, deadline(), turn_verified(Some(start.clone())))
                .unwrap_err(),
            wire::CONFLICT
        );
        assert!(store.published(&dup_start_id, &dup_start_hash).unwrap().is_none());
        // 未 start 的 turn 直接 result 被拒。
        let orphan = TurnReceipt {
            task: TURN_RESULT_TASK,
            turn_id: uid(),
            assistant_message_id: Some("msg_orphan".into()),
            result_hash: Some(digest(b"orphan result")),
            ..start.clone()
        };
        let orphan_id = uid();
        let orphan_hash = store.turn_request_hash(&orphan_id, &orphan).unwrap();
        let orphan_lease = store
            .checkout(Intent::TurnResult { receipt: &orphan }, &orphan_id, &orphan_hash, &epoch)
            .unwrap();
        assert_eq!(
            orphan_lease
                .publish(&image, &image_hash, deadline(), turn_verified(Some(orphan.clone())))
                .unwrap_err(),
            wire::CONFLICT
        );
        assert!(store.published(&orphan_id, &orphan_hash).unwrap().is_none());
        // 正常 result：沿用 start 身份，第 3 代。
        let result = TurnReceipt {
            task: TURN_RESULT_TASK,
            assistant_message_id: Some("msg_reply".into()),
            result_hash: Some(digest(b"turn result")),
            ..start.clone()
        };
        let result_id = uid();
        let result_hash = store.turn_request_hash(&result_id, &result).unwrap();
        let lease = store
            .checkout(Intent::TurnResult { receipt: &result }, &result_id, &result_hash, &epoch)
            .unwrap();
        let published = lease
            .publish(&image, &image_hash, deadline(), turn_verified(Some(result.clone())))
            .unwrap();
        assert_eq!(published.committed.generation, 3);
        assert_eq!(published.committed.turn_receipt, Some(result.clone()));
        drop(published);
        // 同 turnId 重复 result 被拒。
        let dup_result_id = uid();
        let dup_result_hash = store.turn_request_hash(&dup_result_id, &result).unwrap();
        let dup = store
            .checkout(Intent::TurnResult { receipt: &result }, &dup_result_id, &dup_result_hash, &epoch)
            .unwrap();
        assert_eq!(
            dup.publish(&image, &image_hash, deadline(), turn_verified(Some(result.clone())))
                .unwrap_err(),
            wire::CONFLICT
        );
        // 重开后 start/result 两笔回执连同代次都可复查。
        drop(store);
        let reopened = open();
        let row = reopened.published(&start_id, &start_hash).unwrap().unwrap();
        assert_eq!(row.generation, 2);
        assert_eq!(row.turn_receipt, Some(start.clone()));
        assert!(row.create_receipt.is_none());
        let row = reopened.published(&result_id, &result_hash).unwrap().unwrap();
        assert_eq!(row.generation, 3);
        assert_eq!(row.turn_receipt, Some(result));
    }

    #[test]
    fn v1_store_migrates_to_turn_receipts_without_rewrite() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let uid = || Uuid::new_v4().to_string();
        let (core, directory, scope, installed, migrations) = turn_test_env(&bundle);
        let (image, image_hash) = turn_test_image(&core, &directory);
        let store = AndroidImageStore::open(&core, &directory, &installed, &scope, &migrations).unwrap();
        let epoch = ActiveEpoch::new(uid()).unwrap();
        let deadline = || Instant::now() + std::time::Duration::from_secs(15);
        let init = uid();
        let init_hash = digest(b"init");
        let lease = store.checkout(Intent::Init, &init, &init_hash, &epoch).unwrap();
        lease
            .publish(&image, &image_hash, deadline(), turn_verified(None))
            .unwrap();
        // 降级为 v1 形态模拟旧库：移除 turn 账本并回拨版本号。
        store.db.exec("DROP TABLE turn_receipt; PRAGMA user_version=1;").unwrap();
        drop(store);
        // 重开触发 v1→v2 迁移：第 1 代历史保持原值。
        let migrated = AndroidImageStore::open(&core, &directory, &installed, &scope, &migrations).unwrap();
        let row = migrated.published(&init, &init_hash).unwrap().unwrap();
        assert_eq!(row.generation, 1);
        assert_eq!(row.image_hash, image_hash);
        assert!(row.create_receipt.is_none() && row.turn_receipt.is_none());
        // 迁移后 turn 账本可继续登记。
        let start = TurnReceipt {
            task: TURN_START_TASK,
            turn_id: uid(),
            start_request_id: uid(),
            plan_hash: digest(b"turn plan"),
            user_message_id: "msg_user".into(),
            assistant_message_id: None,
            result_hash: None,
        };
        let start_id = uid();
        let start_hash = migrated.turn_request_hash(&start_id, &start).unwrap();
        let lease = migrated
            .checkout(Intent::TurnStart { receipt: &start }, &start_id, &start_hash, &epoch)
            .unwrap();
        let published = lease
            .publish(&image, &image_hash, deadline(), turn_verified(Some(start.clone())))
            .unwrap();
        assert_eq!(published.committed.generation, 2);
        // 历史与新增回执并存。
        assert_eq!(migrated.published(&init, &init_hash).unwrap().unwrap().generation, 1);
        assert_eq!(
            migrated.published(&start_id, &start_hash).unwrap().unwrap().turn_receipt,
            Some(start)
        );
    }
}
