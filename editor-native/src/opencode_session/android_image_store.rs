//! 可信宿主保存隔离 OpenCode 的数据库映像。宿主只校验 BLOB，SQLite 始终由隔离 worker 打开。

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

#[derive(Debug, PartialEq, Eq)]
pub struct Published {
    pub request_id: String,
    pub generation: u64,
    pub image_hash: String,
    pub create_receipt: Option<CreateReceipt>,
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
}

enum CheckoutIntent {
    Read,
    Init,
    Create(String),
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
        node(&private_root.join(DB_NAME), false)?;
        node(&private_root.join(format!("{DB_NAME}-journal")), false)?;
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &private_root.join(DB_NAME),
            true,
            false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            match (scalar(db, "PRAGMA application_id")?, scalar(db, "PRAGMA user_version")?) {
                (0, 0) if scalar(db, "SELECT count(*) FROM sqlite_schema")? == 0 => {
                    db.exec(SCHEMA)?;
                    db.exec(&format!("PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=1;"))?;
                }
                (APPLICATION_ID, 1) => {}
                _ => return Err(wire::UNAVAILABLE.into()),
            }
            let fields = [json!(installation), json!(binding_hash), json!(migrations_hash)];
            let id = json!(scope.service_store_id);
            let rows = db.query(
                "SELECT installation,binding_hash,migrations_hash FROM image_store WHERE store_id=?",
                std::slice::from_ref(&id),
            )?;
            match rows.as_slice() {
                [] => db.run(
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

    /// 账本行只证明宿主已持久发布。向 Binder 确认 known 前，还须在当前已提交映像复查同库行。
    pub fn published(&self, request_id: &str, request_hash: &str) -> Result<Option<Published>> {
        if !uuid_text(request_id) || !sha256(request_hash) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let rows = self.db.query(
            "SELECT request_hash,generation,image_hash,local_id,upstream_id FROM image_publish
             WHERE store_id=? AND request_id=?",
            &[json!(self.store_id), json!(request_id)],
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
                Ok(Some(Published {
                    request_id: request_id.into(),
                    generation,
                    image_hash: image_hash.into(),
                    create_receipt,
                }))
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
        if let Intent::Create { local_session_id } = intent {
            if self.create_request_hash(request_id, local_session_id)? != request_hash {
                return Err(wire::CONFLICT.into());
            }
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
        let image = match &image_hash {
            None => Vec::new(),
            Some(hash) => self.read_committed_image(generation, hash)?,
        };
        Ok(Checkout {
            store: self,
            _slot_lock: lock,
            intent: match intent {
                Intent::Read => CheckoutIntent::Read,
                Intent::Init => CheckoutIntent::Init,
                Intent::Create { local_session_id } => {
                    CheckoutIntent::Create(local_session_id.into())
                }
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
        match (&self.intent, &verified.create_receipt) {
            (CheckoutIntent::Init, None) => {}
            (CheckoutIntent::Create(local_session_id), Some(receipt))
                if &receipt.local_session_id == local_session_id
                    && receipt.original_request_hash == self.request_hash =>
            {
                super::check_upstream_id(&receipt.upstream_session_id, "ses")?;
            }
            _ => return Err(wire::CONFLICT.into()),
        }
        let receipt = verified.create_receipt;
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
                &[json!(self.store.store_id),json!(self.request_id),json!(self.request_hash),
                  json!(generation),json!(image_hash),json!(receipt.as_ref().map(|row| &row.local_session_id)),
                  json!(receipt.as_ref().map(|row| &row.upstream_session_id))],
            )?;
            Ok(())
        })?;
        drop(active);
        let expected = Published {
            request_id: self.request_id.clone(),
            generation,
            image_hash: image_hash.into(),
            create_receipt: receipt,
        };
        check_deadline(deadline)?;
        self.epoch.require_active()?;
        // 槽锁仍在本租约中。直接按发布账本重新读取，避免复验时再次领取同一把锁。
        let committed = self.store.published(&self.request_id, &self.request_hash)?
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
        if readback.create_receipt != committed.create_receipt {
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
}
