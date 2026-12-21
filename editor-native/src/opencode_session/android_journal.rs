//! Android 编辑器的私有创建意图。组件 SQLite 保有权威回执，宿主只缓存已经验证的绑定。

use super::{Result, android_wire as wire};
use crate::{
    core_host::CoreHost,
    job_store::{
        journal::{directory_lease, node},
        sqlite::{Sqlite, SqliteApi},
        uuid_text,
    },
};
use serde_json::{Value, json};
use std::{fs::File, path::Path};

const DB_NAME: &str = "opencode-android-creates-v1.sqlite";
const ROLLBACK_NAME: &str = "opencode-android-creates-v1.sqlite-journal";
const APPLICATION_ID: i64 = 0x47474f41;
const SCHEMA: &str = "
CREATE TABLE android_store(
    store_id TEXT PRIMARY KEY NOT NULL,
    binding TEXT NOT NULL
) STRICT;
CREATE TABLE android_create(
    store_id TEXT NOT NULL REFERENCES android_store(store_id),
    request_id TEXT NOT NULL,
    local_id TEXT NOT NULL,
    upstream_id TEXT,
    PRIMARY KEY(store_id, request_id),
    UNIQUE(store_id, local_id),
    UNIQUE(store_id, upstream_id)
) STRICT;";

pub(super) enum Dispatch {
    First,
    Reconcile,
    Known(String),
}

pub struct AndroidCreateJournal {
    db: Sqlite,
    _directory: File,
    identity: String,
    store_id: String,
}

impl AndroidCreateJournal {
    /// 在登记新槽之前查原号和本地会话号。无槽只允许全新的请求，不能接管旧槽的意图。
    pub(crate) fn check_create_owner(
        core: &CoreHost,
        private_root: &Path,
        store_id: Option<&str>,
        original: &str,
        local: &str,
    ) -> Result<()> {
        if store_id.is_some_and(|id| !uuid_text(id)) || !uuid_text(original) || !uuid_text(local) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let Some((db, _directory)) = existing_database(core, private_root, true)? else {
            return Ok(());
        };
        existing_dispatch(&db, store_id, original, local).map(|_| ())
    }

    /// 恢复只能打开既有绑定。连接保留写权限供原请求确认使用，打开时不初始化库或插入槽。
    pub(crate) fn open_existing(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
    ) -> Result<Self> {
        let identity = identity(installed, scope)?;
        let (db, directory) =
            existing_database(core, private_root, false)?.ok_or(wire::NOT_FOUND)?;
        let rows = db.query(
            "SELECT binding FROM android_store WHERE store_id=? LIMIT 2",
            &[json!(scope.service_store_id)],
        )?;
        match rows.as_slice() {
            [] => return Err(wire::NOT_FOUND.into()),
            [row] if row.as_slice() == [json!(identity)] => {}
            _ => return Err(wire::SCOPE_MISMATCH.into()),
        }
        Ok(Self {
            db,
            _directory: directory,
            identity,
            store_id: scope.service_store_id.clone(),
        })
    }

    /// 未收到创建回执也可能已经提交，不能用空映像覆盖待对账的历史。
    pub(super) fn has_creates(&self) -> Result<bool> {
        let rows = self.db.query(
            "SELECT 1 FROM android_create WHERE store_id=? LIMIT 1",
            &[json!(self.store_id)],
        )?;
        Ok(!rows.is_empty())
    }

    /// private_root 是 GameGen 宿主拥有的私有目录。受管组件、工程和 SAF 均无需访问此目录。
    pub fn open(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
    ) -> Result<Self> {
        let identity = identity(installed, scope)?;
        let directory = directory_lease(private_root)?;
        for filename in [DB_NAME, ROLLBACK_NAME] {
            node(&private_root.join(filename), false)?;
        }
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &private_root.join(DB_NAME),
            true,
            false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            match (
                scalar(db, "PRAGMA application_id")?,
                scalar(db, "PRAGMA user_version")?,
            ) {
                (0, 0) if scalar(db, "SELECT COUNT(*) FROM sqlite_schema")? == 0 => {
                    db.exec(SCHEMA)?;
                    db.exec(&format!(
                        "PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=1;"
                    ))?;
                }
                (APPLICATION_ID, 1) => {}
                _ => return Err(wire::UNAVAILABLE.into()),
            }
            let id = json!(scope.service_store_id);
            let rows = db.query(
                "SELECT binding FROM android_store WHERE store_id=?",
                std::slice::from_ref(&id),
            )?;
            match rows.as_slice() {
                [] => db.run(
                    "INSERT INTO android_store(store_id,binding) VALUES(?,?)",
                    &[id, json!(identity)],
                ),
                [row] if row.as_slice() == [json!(identity)] => Ok(()),
                _ => Err(wire::SCOPE_MISMATCH.into()),
            }
        })?;
        Ok(Self {
            db,
            _directory: directory,
            identity,
            store_id: scope.service_store_id.clone(),
        })
    }

    pub(super) fn check_binding(&self, expected: &str) -> Result<()> {
        if self.identity != expected {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        Ok(())
    }

    /// 预查与执行之间可有其他连接插入，须在同一个 IMMEDIATE 写事务内再次跨槽查重。
    pub(super) fn begin(&mut self, request_id: &str, local_id: &str) -> Result<Dispatch> {
        if !uuid_text(request_id) || !uuid_text(local_id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.db.transaction(|db| {
            if let Some(dispatch) =
                existing_dispatch(db, Some(&self.store_id), request_id, local_id)?
            {
                return Ok(dispatch);
            }
            db.run(
                "INSERT INTO android_create(store_id,request_id,local_id) VALUES(?,?,?)",
                &[json!(self.store_id), json!(request_id), json!(local_id)],
            )?;
            Ok(Dispatch::First)
        })
    }

    pub(super) fn confirm(
        &mut self,
        request_id: &str,
        local_id: &str,
        upstream_id: &str,
    ) -> Result<()> {
        super::check_upstream_id(upstream_id, "ses")?;
        self.db.transaction(|db| {
            db.run(
                "UPDATE android_create SET upstream_id=? WHERE store_id=? AND request_id=?
                 AND local_id=? AND (upstream_id IS NULL OR upstream_id=?)",
                &[
                    json!(upstream_id),
                    json!(self.store_id),
                    json!(request_id),
                    json!(local_id),
                    json!(upstream_id),
                ],
            )?;
            if scalar(db, "SELECT changes()")? == 1 {
                Ok(())
            } else {
                Err(wire::CONFLICT.into())
            }
        })
    }

    pub(super) fn upstream(&self, local_id: &str) -> Result<String> {
        if !uuid_text(local_id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let rows = self.db.query(
            "SELECT upstream_id FROM android_create WHERE store_id=? AND local_id=?",
            &[json!(self.store_id), json!(local_id)],
        )?;
        match rows.as_slice() {
            [row] if row[0].is_string() => {
                let upstream = row[0].as_str().ok_or(wire::UNAVAILABLE)?;
                super::check_upstream_id(upstream, "ses")?;
                Ok(upstream.into())
            }
            _ => Err(wire::NOT_FOUND.into()),
        }
    }
}

/// 只接受已登记的 v1 两表结构。禁止 CREATE 标志，即使检查路径后库恰好消失也不能另建。
fn existing_database(
    core: &CoreHost,
    private_root: &Path,
    read_only: bool,
) -> Result<Option<(Sqlite, File)>> {
    let directory = directory_lease(private_root)?;
    let path = private_root.join(DB_NAME);
    let rollback = node(&private_root.join(ROLLBACK_NAME), false)?;
    if !node(&path, false)? {
        // 孤立回滚日志不等于从未建库。
        if rollback {
            return Err(wire::UNAVAILABLE.into());
        }
        return Ok(None);
    }
    let db = Sqlite::open(
        SqliteApi::from_provider(core.sqlite_provider()?)?,
        &path,
        false,
        read_only,
    )?;
    if read_only {
        db.exec("PRAGMA query_only=ON;")?;
    } else {
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    }
    if scalar(&db, "PRAGMA application_id")? != APPLICATION_ID
        || scalar(&db, "PRAGMA user_version")? != 1
        || scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table'
             AND name IN ('android_store','android_create')",
        )? != 2
    {
        return Err(wire::UNAVAILABLE.into());
    }
    Ok(Some((db, directory)))
}

/// v1 的唯一键均含 store_id，不能先按当前槽过滤。历史重复、两个 ID 分属不同行均拒绝。
fn existing_dispatch(
    db: &Sqlite,
    store_id: Option<&str>,
    original: &str,
    local: &str,
) -> Result<Option<Dispatch>> {
    let rows = db.query(
        "SELECT c.store_id,c.request_id,c.local_id,c.upstream_id,s.binding
         FROM android_create c LEFT JOIN android_store s ON s.store_id=c.store_id
         WHERE c.request_id=? OR c.local_id=? LIMIT 2",
        &[json!(original), json!(local)],
    )?;
    let row = match rows.as_slice() {
        [] => return Ok(None),
        [row] => row,
        _ => return Err(wire::CONFLICT.into()),
    };
    let owner = store_id.ok_or("OPENCODE_SCOPE_UNAVAILABLE")?;
    if row[0] != owner {
        return Err(wire::SCOPE_MISMATCH.into());
    }
    if row[1] != original || row[2] != local {
        return Err(wire::CONFLICT.into());
    }
    // LEFT JOIN 保留孤立意图并拒绝恢复，不能因槽行丢失就把历史当作首次创建。
    let binding = row[4].as_str().ok_or(wire::SCOPE_MISMATCH)?;
    let (installed, scope): (wire::InstalledBinding, wire::HandshakeScope) =
        serde_json::from_str(binding).map_err(|_| wire::SCOPE_MISMATCH)?;
    if scope.service_store_id != owner || identity(&installed, &scope)? != binding {
        return Err(wire::SCOPE_MISMATCH.into());
    }
    match &row[3] {
        Value::Null => Ok(Some(Dispatch::Reconcile)),
        Value::String(upstream) => {
            super::check_upstream_id(upstream, "ses")?;
            Ok(Some(Dispatch::Known(upstream.clone())))
        }
        _ => Err(wire::UNAVAILABLE.into()),
    }
}

pub(super) fn identity(
    installed: &wire::InstalledBinding,
    scope: &wire::HandshakeScope,
) -> Result<String> {
    wire::validate_installed_binding(installed)?;
    if ![
        &scope.local_principal_id,
        &scope.project_id,
        &scope.service_store_id,
    ]
    .into_iter()
    .all(|id| uuid_text(id))
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    // 固定形状只包含跨进程的登记身份及创建作用域，不持久保存连接凭据。
    serde_json::to_string(&(installed, scope)).map_err(|_| wire::UNAVAILABLE.into())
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
    fn android_intent_survives_reopen_without_redispatch() {
        // 真实编辑器 SQLite provider，独立数据库。未提供组件时由测试调用方明确跳过该目标。
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let uid = || Uuid::new_v4().to_string();
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("out")
            .join(format!("opencode-android-journal-{}", uid()));
        let projects = directory.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let core = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let digest = format!("sha256:{}", "1".repeat(64));
        let mut installation = wire::InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.OpenCodeService".into(),
            signer_sha256: digest.clone(),
            runtime_artifact_sha256: digest,
            binding: RuntimeBinding {
                component_id: "opencode-android".into(),
                generation: "g1".into(),
                runtime_build: "r1".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        };
        let scope = wire::HandshakeScope {
            local_principal_id: uid(),
            project_id: uid(),
            service_store_id: uid(),
        };
        let request_id = uid();
        let local_id = uid();
        let check = |owner: Option<&str>, request: &str, local: &str| {
            AndroidCreateJournal::check_create_owner(&core, &directory, owner, request, local)
        };
        check(None, &request_id, &local_id).unwrap();
        assert!(matches!(
            AndroidCreateJournal::open_existing(&core, &directory, &installation, &scope),
            Err(code) if code == wire::NOT_FOUND
        ));
        assert!(!directory.join(DB_NAME).exists());
        let mut other = scope.clone();
        other.service_store_id = uid();
        let mut journal =
            AndroidCreateJournal::open(&core, &directory, &installation, &scope).unwrap();
        assert!(!journal.has_creates().unwrap());
        assert!(matches!(
            AndroidCreateJournal::open_existing(&core, &directory, &installation, &other),
            Err(code) if code == wire::NOT_FOUND
        ));
        assert_eq!(
            scalar(&journal.db, "SELECT COUNT(*) FROM android_store").unwrap(),
            1
        );
        // 两边预查时均无记录。一个连接先提交后，另一个连接的 begin 必须重新查重。
        let mut second =
            AndroidCreateJournal::open(&core, &directory, &installation, &other).unwrap();
        check(Some(&other.service_store_id), &request_id, &local_id).unwrap();
        assert!(matches!(
            journal.begin(&request_id, &local_id),
            Ok(Dispatch::First)
        ));
        assert!(journal.has_creates().unwrap());
        assert!(matches!(
            second.begin(&request_id, &local_id),
            Err(code) if code == wire::SCOPE_MISMATCH
        ));
        assert!(!second.has_creates().unwrap());
        check(Some(&scope.service_store_id), &request_id, &local_id).unwrap();
        assert_eq!(
            check(None, &request_id, &local_id).unwrap_err(),
            "OPENCODE_SCOPE_UNAVAILABLE"
        );
        for (request, local) in [(request_id.clone(), uid()), (uid(), local_id.clone())] {
            assert_eq!(
                check(Some(&other.service_store_id), &request, &local).unwrap_err(),
                wire::SCOPE_MISMATCH
            );
            assert_eq!(
                check(Some(&scope.service_store_id), &request, &local).unwrap_err(),
                wire::CONFLICT
            );
        }
        assert_eq!(journal.upstream(&local_id).unwrap_err(), wire::NOT_FOUND);
        drop(journal);

        // 无创建权限的打开路径仍可把待确认意图更新为已核回执。
        let mut journal =
            AndroidCreateJournal::open_existing(&core, &directory, &installation, &scope).unwrap();
        assert!(matches!(
            journal.begin(&request_id, &local_id),
            Ok(Dispatch::Reconcile)
        ));
        assert!(matches!(journal.begin(&uid(), &local_id), Err(code) if code == wire::CONFLICT));
        assert!(matches!(journal.begin(&request_id, &uid()), Err(code) if code == wire::CONFLICT));
        let anchor = identity(&installation, &scope).unwrap();
        assert!(journal.check_binding(&anchor).is_ok());
        let upstream = "ses_0123456789";
        journal.confirm(&request_id, &local_id, upstream).unwrap();
        assert!(
            journal
                .confirm(&request_id, &local_id, "ses_223344")
                .is_err()
        );
        drop(journal);

        let mut journal =
            AndroidCreateJournal::open(&core, &directory, &installation, &scope).unwrap();
        assert!(
            matches!(journal.begin(&request_id, &local_id), Ok(Dispatch::Known(id)) if id == upstream)
        );
        assert_eq!(journal.upstream(&local_id).unwrap(), upstream);
        // 模拟旧版可写出的跨槽重复行。必须整体拒绝，不能优先取当前槽。
        second
            .db
            .run(
                "INSERT INTO android_create(store_id,request_id,local_id) VALUES(?,?,?)",
                &[json!(other.service_store_id), json!(request_id), json!(local_id)],
            )
            .unwrap();
        assert_eq!(
            check(Some(&scope.service_store_id), &request_id, &local_id).unwrap_err(),
            wire::CONFLICT
        );
        assert!(matches!(
            journal.begin(&request_id, &local_id),
            Err(code) if code == wire::CONFLICT
        ));
        installation.binding.generation = "g2".into();
        assert!(matches!(
            AndroidCreateJournal::open_existing(&core, &directory, &installation, &scope),
            Err(code) if code == wire::SCOPE_MISMATCH
        ));
        assert!(
            matches!(AndroidCreateJournal::open(&core, &directory, &installation, &scope), Err(code) if code == wire::SCOPE_MISMATCH)
        );
    }
}
