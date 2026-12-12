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
    /// private_root 是 GameGen 宿主拥有的私有目录。受管组件、工程和 SAF 均无需访问此目录。
    pub fn open(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
    ) -> Result<Self> {
        let identity = identity(installed, scope)?;
        let directory = directory_lease(private_root)?;
        for filename in [DB_NAME, "opencode-android-creates-v1.sqlite-journal"] {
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

    /// IMMEDIATE 串行化同一存储槽的并发插入。只对首次持久插入返回 First。
    pub(super) fn begin(&mut self, request_id: &str, local_id: &str) -> Result<Dispatch> {
        if !uuid_text(request_id) || !uuid_text(local_id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.db.transaction(|db| {
            let rows = db.query(
                "SELECT request_id,local_id,upstream_id FROM android_create
                 WHERE store_id=? AND (request_id=? OR local_id=?)",
                &[json!(self.store_id), json!(request_id), json!(local_id)],
            )?;
            match rows.as_slice() {
                [] => {
                    db.run(
                        "INSERT INTO android_create(store_id,request_id,local_id) VALUES(?,?,?)",
                        &[json!(self.store_id), json!(request_id), json!(local_id)],
                    )?;
                    Ok(Dispatch::First)
                }
                [row] if row[0] == request_id && row[1] == local_id => match &row[2] {
                    Value::Null => Ok(Dispatch::Reconcile),
                    Value::String(upstream) => {
                        super::check_upstream_id(upstream, "ses")?;
                        Ok(Dispatch::Known(upstream.clone()))
                    }
                    _ => Err(wire::UNAVAILABLE.into()),
                },
                _ => Err(wire::CONFLICT.into()),
            }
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
        let mut journal =
            AndroidCreateJournal::open(&core, &directory, &installation, &scope).unwrap();
        assert!(matches!(
            journal.begin(&request_id, &local_id),
            Ok(Dispatch::First)
        ));
        assert_eq!(journal.upstream(&local_id).unwrap_err(), wire::NOT_FOUND);
        drop(journal);

        let mut journal =
            AndroidCreateJournal::open(&core, &directory, &installation, &scope).unwrap();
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
        installation.binding.generation = "g2".into();
        assert!(
            matches!(AndroidCreateJournal::open(&core, &directory, &installation, &scope), Err(code) if code == wire::SCOPE_MISMATCH)
        );
    }
}
