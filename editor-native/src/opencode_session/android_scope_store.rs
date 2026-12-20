//! Android OpenCode 的生产作用域登记。只在宿主唯一槽线程打开，不把测试 UUID 当生产身份。

use super::{
    Result,
    android_wire::{self as wire, HandshakeScope, InstalledBinding},
};
use crate::{
    core_host::CoreHost,
    job_store::{
        journal::{directory_lease, node},
        sqlite::{Sqlite, SqliteApi},
        uuid_text,
    },
};
use serde_json::json;
use std::{fs, path::Path};

const DB_NAME: &str = "scopes-v1.sqlite";
const APPLICATION_ID: i64 = 0x47475343;
const SCOPE_UNAVAILABLE: &str = "OPENCODE_SCOPE_UNAVAILABLE";
const SCHEMA: &str = "
CREATE TABLE principal(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 local_principal_id TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE scope_slot(
 local_principal_id TEXT NOT NULL,
 project_id TEXT NOT NULL,
 component_id TEXT NOT NULL,
 generation TEXT NOT NULL,
 runtime_build TEXT NOT NULL,
 service_store_id TEXT NOT NULL UNIQUE,
 stable_binding_hash TEXT NOT NULL,
 PRIMARY KEY(local_principal_id,project_id,component_id,generation,runtime_build),
 FOREIGN KEY(local_principal_id) REFERENCES principal(local_principal_id)
) STRICT;";

#[derive(Clone, Debug, PartialEq)]
pub struct ScopeSlot {
    pub scope: HandshakeScope,
    pub stable_binding_hash: String,
}

pub struct AndroidScopeStore {
    db: Sqlite,
    _directory: fs::File,
}

impl AndroidScopeStore {
    /// 首次显式启用时创建数据库；同键重开只复用已提交行。
    pub fn open(core: &CoreHost, scope_root: &Path) -> Result<Self> {
        Self::open_inner(core, scope_root, true)
    }

    /// 能力查询和恢复查缺时使用，不创建目录、数据库、主体或槽。
    pub fn open_existing(core: &CoreHost, scope_root: &Path) -> Result<Option<Self>> {
        let directory = scope_root.join("opencode");
        match node(&directory, true) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(_) => return Err(SCOPE_UNAVAILABLE.into()),
        }
        match node(&directory.join(DB_NAME), false) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(_) => return Err(SCOPE_UNAVAILABLE.into()),
        }
        Self::open_inner(core, scope_root, false).map(Some)
    }

    fn open_inner(core: &CoreHost, scope_root: &Path, create: bool) -> Result<Self> {
        let directory = scope_root.join("opencode");
        if create {
            fs::create_dir_all(&directory).map_err(|_| SCOPE_UNAVAILABLE)?;
        }
        let lease = directory_lease(&directory).map_err(|_| SCOPE_UNAVAILABLE)?;
        for filename in [DB_NAME, "scopes-v1.sqlite-journal"] {
            node(&directory.join(filename), false).map_err(|_| SCOPE_UNAVAILABLE)?;
        }
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider().map_err(|_| SCOPE_UNAVAILABLE)?)?,
            &directory.join(DB_NAME), create, !create,
        ).map_err(|_| SCOPE_UNAVAILABLE)?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA query_only=ON;")
            .map_err(|_| SCOPE_UNAVAILABLE)?;
        if create {
            db.exec("PRAGMA query_only=OFF; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")
                .map_err(|_| SCOPE_UNAVAILABLE)?;
            db.transaction(|db| {
                match (scalar(db, "PRAGMA application_id")?, scalar(db, "PRAGMA user_version")?) {
                    (0, 0) if scalar(db, "SELECT COUNT(*) FROM sqlite_schema")? == 0 => {
                        db.exec(SCHEMA).map_err(|_| SCOPE_UNAVAILABLE)?;
                        db.exec(&format!("PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=1;"))
                            .map_err(|_| SCOPE_UNAVAILABLE)?;
                    }
                    (APPLICATION_ID, 1) => {}
                    _ => return Err(SCOPE_UNAVAILABLE.into()),
                }
                Ok(())
            }).map_err(|_| SCOPE_UNAVAILABLE)?;
        } else {
            match (scalar(&db, "PRAGMA application_id")?, scalar(&db, "PRAGMA user_version")?) {
                (APPLICATION_ID, 1) => {}
                _ => return Err(SCOPE_UNAVAILABLE.into()),
            }
        }
        Ok(Self { db, _directory: lease })
    }

    /// 以完整安装键原子 get-or-create。任何既有行损坏都停止写入，不自动重置。
    pub fn get_or_create(
        &mut self,
        installed: &InstalledBinding,
        project_id: &str,
    ) -> Result<ScopeSlot> {
        self.slot(installed, project_id, true)?.ok_or_else(|| SCOPE_UNAVAILABLE.into())
    }

    pub fn lookup(&self, installed: &InstalledBinding, project_id: &str) -> Result<Option<ScopeSlot>> {
        self.slot(installed, project_id, false)
    }

    fn slot(&self, installed: &InstalledBinding, project_id: &str, create: bool) -> Result<Option<ScopeSlot>> {
        wire::validate_installed_binding(installed)?;
        let key = SlotKey::new(installed, project_id)?;
        let body = |db: &Sqlite| {
            let principal = db.query(
                "SELECT local_principal_id FROM principal WHERE singleton=1", &[],
            ).map_err(|_| SCOPE_UNAVAILABLE)?;
            let principal = match principal.as_slice() {
                [] if create => {
                    let principal = uuid::Uuid::new_v4().to_string();
                    db.run("INSERT INTO principal(singleton,local_principal_id) VALUES(1,?)", &[json!(principal)])
                        .map_err(|_| SCOPE_UNAVAILABLE)?;
                    principal
                }
                [row] if row.len() == 1 => row[0].as_str().filter(|value| uuid_text(value))
                    .ok_or(SCOPE_UNAVAILABLE)?.to_owned(),
                _ => return Err(SCOPE_UNAVAILABLE.into()),
            };
            let rows = db.query(
                "SELECT service_store_id,stable_binding_hash FROM scope_slot
                 WHERE local_principal_id=? AND project_id=? AND component_id=? AND generation=? AND runtime_build=?",
                &[json!(principal), json!(key.project_id), json!(key.component_id),
                    json!(key.generation), json!(key.runtime_build)],
            ).map_err(|_| SCOPE_UNAVAILABLE)?;
            let existing = match rows.as_slice() {
                [] => None,
                [row] if row.len() == 2 => {
                    let service_store_id = &row[0];
                    let stable_binding_hash = &row[1];
                    let service_store_id = service_store_id.as_str().filter(|value| uuid_text(value))
                        .ok_or(SCOPE_UNAVAILABLE)?;
                    let scope = HandshakeScope {
                        local_principal_id: principal.clone(),
                        project_id: key.project_id.clone(),
                        service_store_id: service_store_id.to_owned(),
                    };
                    let hash = compute_stable_binding_hash(&scope, &key);
                    if stable_binding_hash.as_str() != Some(hash.as_str()) {
                        return Err(SCOPE_UNAVAILABLE.into());
                    }
                    Some(ScopeSlot { scope, stable_binding_hash: hash })
                }
                _ => return Err(SCOPE_UNAVAILABLE.into()),
            };
            if existing.is_some() || !create {
                return Ok(existing);
            }
            let scope = HandshakeScope {
                local_principal_id: principal,
                project_id: key.project_id.clone(),
                service_store_id: uuid::Uuid::new_v4().to_string(),
            };
            let hash = compute_stable_binding_hash(&scope, &key);
            db.run(
                "INSERT INTO scope_slot(local_principal_id,project_id,component_id,generation,runtime_build,
                    service_store_id,stable_binding_hash) VALUES(?,?,?,?,?,?,?)",
                &[json!(scope.local_principal_id), json!(scope.project_id), json!(key.component_id),
                    json!(key.generation), json!(key.runtime_build), json!(scope.service_store_id), json!(hash)],
            ).map_err(|_| SCOPE_UNAVAILABLE)?;
            Ok(Some(ScopeSlot { scope, stable_binding_hash: hash }))
        };
        if create {
            self.db.transaction(body).map_err(|_| SCOPE_UNAVAILABLE.into())
        } else {
            body(&self.db)
        }
    }
}

struct SlotKey {
    project_id: String,
    component_id: String,
    generation: String,
    runtime_build: String,
}

impl SlotKey {
    fn new(installed: &InstalledBinding, project_id: &str) -> Result<Self> {
        if !uuid_text(project_id)
            || installed.binding.component_id.is_empty()
            || installed.binding.component_id.len() > 128
            || installed.binding.generation.is_empty()
            || installed.binding.generation.len() > 248
            || installed.binding.runtime_build.is_empty()
            || installed.binding.runtime_build.len() > 128
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(Self {
            project_id: project_id.to_owned(),
            component_id: installed.binding.component_id.clone(),
            generation: installed.binding.generation.clone(),
            runtime_build: installed.binding.runtime_build.clone(),
        })
    }
}

fn compute_stable_binding_hash(scope: &HandshakeScope, key: &SlotKey) -> String {
    let bytes = super::android_store_binder::encode(&json!([
        "gg-opencode-android-store/1", scope.local_principal_id, scope.project_id,
        scope.service_store_id, key.component_id, key.generation, key.runtime_build,
    ])).expect("fixed scope values encode");
    crate::job_store::digest(&bytes)
}

fn scalar(db: &Sqlite, sql: &str) -> Result<i64> {
    db.query(sql, &[]).map_err(|_| SCOPE_UNAVAILABLE)?.first()
        .and_then(|row| row.first()).and_then(serde_json::Value::as_i64)
        .ok_or_else(|| SCOPE_UNAVAILABLE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opencode_session::{AIDL_SHA256, Deployment, OPENAPI_SHA256, RuntimeBinding};


    fn installed(generation: &str) -> InstalledBinding {
        InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.opencode.OfflineSessionService".into(),
            signer_sha256: format!("sha256:{}", "1".repeat(64)),
            runtime_artifact_sha256: format!("sha256:{}", "2".repeat(64)),
            binding: RuntimeBinding {
                component_id: "opencode".into(),
                generation: generation.into(),
                runtime_build: "test-build".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        }
    }

    #[test]
    fn principal_and_slots_persist_across_reopen_and_scope_keys() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let root = std::env::temp_dir().join("out").join(format!("opencode-scope-{}", uuid::Uuid::new_v4()));
        let scope_root = root.join("no-backup");
        fs::create_dir_all(&scope_root).unwrap();
        fs::create_dir_all(root.join("projects")).unwrap();
        let core = CoreHost::open(Path::new(&bundle), &root.join("projects")).unwrap();
        assert!(AndroidScopeStore::open_existing(&core, &scope_root).unwrap().is_none());
        assert!(!scope_root.join("opencode").exists(), "只读查缺不得创建登记");

        let installation = installed("generation-a");
        let project = uuid::Uuid::new_v4().to_string();
        let mut store = AndroidScopeStore::open(&core, &scope_root).unwrap();
        let first = store.get_or_create(&installation, &project).unwrap();
        assert_eq!(store.get_or_create(&installation, &project).unwrap(), first);
        drop(store);

        let existing = AndroidScopeStore::open_existing(&core, &scope_root).unwrap().unwrap();
        assert_eq!(existing.lookup(&installation, &project).unwrap(), Some(first.clone()));
        let other_project = uuid::Uuid::new_v4().to_string();
        assert!(existing.lookup(&installation, &other_project).unwrap().is_none());

        let mut store = AndroidScopeStore::open(&core, &scope_root).unwrap();
        let other = store.get_or_create(&installation, &other_project).unwrap();
        assert_eq!(other.scope.local_principal_id, first.scope.local_principal_id);
        assert_ne!(other.scope.service_store_id, first.scope.service_store_id);
        let next = store.get_or_create(&installed("generation-b"), &project).unwrap();
        assert_eq!(next.scope.local_principal_id, first.scope.local_principal_id);
        assert_eq!(next.scope.project_id, project);
        assert_ne!(next.scope.service_store_id, first.scope.service_store_id);
        assert_ne!(next.stable_binding_hash, first.stable_binding_hash);
        assert_eq!(store.get_or_create(&installed("generation-b"), &project).unwrap(), next);

        // 直接破坏既有绑定摘要后必须停止使用该槽，不能自动重建。
        let db = Sqlite::open(SqliteApi::from_provider(core.sqlite_provider().unwrap()).unwrap(),
            &scope_root.join("opencode").join(DB_NAME), false, false).unwrap();
        db.run("UPDATE scope_slot SET stable_binding_hash=? WHERE service_store_id=?",
            &[json!(format!("sha256:{}", "0".repeat(64))), json!(first.scope.service_store_id)]).unwrap();
        drop(db);
        drop(store);
        let corrupt = AndroidScopeStore::open_existing(&core, &scope_root).unwrap().unwrap();
        assert_eq!(corrupt.lookup(&installation, &project).unwrap_err(), SCOPE_UNAVAILABLE);
    }
}