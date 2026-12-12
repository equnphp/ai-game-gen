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

#[derive(Clone, Copy)]
pub enum Intent<'a> {
    Read,
    Init,
    Create { local_session_id: &'a str },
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
    intent: Intent<'a>,
    request_id: &'a str,
    request_hash: &'a str,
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
    pub generation: u64,
    pub image_hash: &'a str,
    pub image: &'a [u8],
    pub migrations_hash: &'a str,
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
        intent: Intent<'a>,
        request_id: &'a str,
        request_hash: &'a str,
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
            Some(hash) => {
                let image = self.db.read_blob_bounded(
                    "SELECT image FROM image_store WHERE store_id=? AND generation=? AND image_hash=?",
                    &[json!(self.store_id), json!(generation), json!(hash)], MAX_IMAGE,
                )?.ok_or(wire::UNAVAILABLE)?;
                validate_image(&image, hash)?;
                image
            }
        };
        Ok(Checkout {
            store: self,
            _slot_lock: lock,
            intent,
            request_id,
            request_hash,
            epoch,
            generation,
            image_hash,
            image,
        })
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

    /// 消费单次写租约。verify 通过独立只读连接查候选，最终发布前重新取得当代授权。
    pub fn publish(
        self,
        image: &[u8],
        image_hash: &str,
        verify: impl FnOnce(Candidate<'_>) -> Result<ImageVerification>,
    ) -> Result<Published> {
        drop(self.epoch.claim()?);
        if matches!(self.intent, Intent::Read) {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        validate_image(image, image_hash)?;
        let generation = self
            .generation
            .checked_add(1)
            .filter(|value| i64::try_from(*value).is_ok())
            .ok_or(wire::LIMIT)?;
        let verified = verify(Candidate {
            generation,
            image_hash,
            image,
            migrations_hash: &self.store.migrations_hash,
        })?;
        if verified.generation != generation
            || verified.image_hash != image_hash
            || verified.migrations_hash != self.store.migrations_hash
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        match (self.intent, &verified.create_receipt) {
            (Intent::Init, None) => {}
            (Intent::Create { local_session_id }, Some(receipt))
                if receipt.local_session_id == local_session_id
                    && receipt.original_request_hash == self.request_hash =>
            {
                super::check_upstream_id(&receipt.upstream_session_id, "ses")?;
            }
            _ => return Err(wire::CONFLICT.into()),
        }
        let receipt = verified.create_receipt;
        // 只在提交时持有代次锁，避免耗时验证挡住死亡通知。
        let _active = self.epoch.claim()?;
        self.store.db.transaction(|db| {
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
        Ok(Published {
            request_id: self.request_id.into(),
            generation,
            image_hash: image_hash.into(),
            create_receipt: receipt,
        })
    }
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
        assert_eq!(
            lease
                .publish(&image, &image_hash, |candidate| verified(candidate, None))
                .unwrap()
                .generation,
            1
        );
        drop(first);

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
                .publish(&image, &image_hash, |candidate| {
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
                .publish(&image, &image_hash, |_| Err("rejected candidate".into()))
                .unwrap_err(),
            "rejected candidate"
        );
        assert!(second.published(&request, &create_hash).unwrap().is_none());

        let lease = second
            .checkout(create, &request, &create_hash, &epoch)
            .unwrap();
        assert_eq!(
            lease
                .publish(&image, &image_hash, |candidate| verified(
                    candidate,
                    Some(receipt.clone())
                ))
                .unwrap()
                .generation,
            2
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
}
