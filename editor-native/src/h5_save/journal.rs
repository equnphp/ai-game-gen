use super::sqlite::{Sqlite, SqliteApi};
use super::{Result, digest, need, now, uuid_text};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

const BASE: &str = include_str!("../../../editor/hosts/tauri/src/artifact/contracts/jobs-v1.sql");
const SAVE: &str =
    include_str!("../../../editor/hosts/tauri/src/save/contracts/store-extension-v1.sql");
const LEGACY: &str =
    include_str!("../../../editor/hosts/tauri/src/save/contracts/legacy-extension-v1.sql");
const RECOVERY: &str =
    include_str!("../../../editor/hosts/tauri/src/artifact/contracts/recovery-extension-v1.sql");
const SCHEMA: &str = "SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY type,name";

pub(crate) struct Journal {
    pub db: Sqlite,
    pub path: PathBuf,
    pub store_id: Value,
    _directory: File,
    _artifacts: File,
    _lock: File,
}

pub(crate) fn only(db: &Sqlite, sql: &str, params: &[Value]) -> Result<Value> {
    let rows = db.query(sql, params)?;
    need(rows.len() == 1 && rows[0].len() == 1, "JOB_STORE_CORRUPT")?;
    Ok(rows[0][0].clone())
}

fn count(db: &Sqlite, sql: &str) -> Result<i64> {
    only(db, sql, &[])?
        .as_i64()
        .filter(|v| *v >= 0)
        .ok_or_else(|| "JOB_STORE_CORRUPT".into())
}

fn meta_valid(db: &Sqlite, table: &str, ddl: &str) -> Result<()> {
    let row = db.query(
        &format!("SELECT extension_version,extension_ddl_sha256 FROM {table} WHERE singleton=1"),
        &[],
    )?;
    need(
        row == vec![vec![json!(1), json!(digest(ddl.as_bytes()))]],
        "JOB_STORE_NEEDS_MIGRATION",
    )
}

fn schema_matches(db: &Sqlite, schemas: &[(u8, Vec<Vec<Value>>)]) -> Result<u8> {
    need(
        only(db, "PRAGMA application_id", &[])? == 1195854410
            && only(db, "PRAGMA user_version", &[])? == 1,
        "JOB_STORE_NEEDS_MIGRATION",
    )?;
    let actual = db.query(SCHEMA, &[])?;
    let bits = schemas
        .iter()
        .find(|(_, schema)| *schema == actual)
        .map(|(bits, _)| *bits)
        .ok_or("JOB_STORE_NEEDS_MIGRATION")?;
    let meta = db.query(
        "SELECT store_id,schema_version,next_job_ordinal FROM service_meta WHERE singleton=1",
        &[],
    )?;
    need(
        meta.len() == 1
            && meta[0][0].as_str().is_some_and(uuid_text)
            && meta[0][1] == 1
            && meta[0][2].as_i64().is_some_and(|n| n >= 0),
        "JOB_STORE_CORRUPT",
    )?;
    if bits & 1 != 0 {
        meta_valid(db, "save_service_meta", SAVE)?;
    }
    if bits & 2 != 0 {
        meta_valid(db, "save_legacy_service_meta", LEGACY)?;
    }
    if bits & 4 != 0 {
        meta_valid(db, "artifact_recovery_meta", RECOVERY)?;
    }
    Ok(bits)
}

fn extend(db: &Sqlite, bits: u8) -> Result<()> {
    if bits & 1 == 0 {
        db.exec(SAVE)?;
        db.run(
            "INSERT INTO save_service_meta VALUES(1,1,?,0)",
            &[json!(digest(SAVE.as_bytes()))],
        )?;
    }
    if bits & 2 == 0 {
        db.exec(LEGACY)?;
        db.run(
            "INSERT INTO save_legacy_service_meta VALUES(1,1,?,?)",
            &[json!(digest(LEGACY.as_bytes())), json!(now())],
        )?;
    }
    if bits & 4 == 0 {
        db.exec(RECOVERY)?;
        db.run(
            "INSERT INTO artifact_recovery_meta VALUES(1,1,?)",
            &[json!(digest(RECOVERY.as_bytes()))],
        )?;
    }
    // 与旧保存服务共用排序高水位。已有 handoff 的所有者和来源原样保留。
    let high = count(
        db,
        "SELECT MAX(next_handoff_ordinal,(SELECT COALESCE(MAX(handoff_ordinal),0) FROM save_capture_intents),(SELECT COALESCE(MAX(handoff_ordinal),0) FROM save_legacy_ordinals)) FROM save_service_meta WHERE singleton=1",
    )?;
    let missing = count(
        db,
        "SELECT COUNT(*) FROM save_handoffs h WHERE NOT EXISTS(SELECT 1 FROM save_capture_intents i WHERE i.handoff_id=h.handoff_id) AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=h.handoff_id)",
    )?;
    let last = high.checked_add(missing).ok_or("LIMIT_EXCEEDED")?;
    db.run("INSERT INTO save_legacy_ordinals SELECT handoff_id,principal_scope_id,handoff_ordinal,? FROM save_capture_intents i WHERE origin_kind='legacy_internal' AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=i.handoff_id)", &[json!(now())])?;
    db.run("INSERT INTO save_legacy_ordinals SELECT h.handoff_id,h.principal_scope_id,?+ROW_NUMBER() OVER(ORDER BY h.handoff_id COLLATE BINARY),? FROM save_handoffs h WHERE NOT EXISTS(SELECT 1 FROM save_capture_intents i WHERE i.handoff_id=h.handoff_id) AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=h.handoff_id)", &[json!(high),json!(now())])?;
    db.run(
        "UPDATE save_service_meta SET next_handoff_ordinal=? WHERE singleton=1",
        &[json!(last)],
    )?;
    need(
        db.query("PRAGMA foreign_key_check", &[])?.is_empty(),
        "JOB_STORE_CORRUPT",
    )?;
    need(
        count(
            db,
            "SELECT COUNT(*) FROM save_legacy_ordinals l JOIN save_capture_intents i ON i.handoff_ordinal=l.handoff_ordinal OR i.handoff_id=l.handoff_id WHERE i.handoff_id<>l.handoff_id OR i.handoff_ordinal<>l.handoff_ordinal OR i.principal_scope_id<>l.principal_scope_id OR i.origin_kind<>'legacy_internal'",
        )? == 0,
        "JOB_STORE_CORRUPT",
    )
}

pub(crate) fn node(path: &Path, directory: bool) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("JOB_STORE_ERROR".into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        need(meta.file_attributes() & 0x400 == 0, "PATH_UNSAFE")?;
    }
    need(
        !meta.file_type().is_symlink()
            && if directory {
                meta.is_dir()
            } else {
                meta.is_file()
            },
        "PATH_UNSAFE",
    )?;
    Ok(true)
}

pub(crate) fn directory_lease(path: &Path) -> Result<File> {
    need(
        path.is_absolute()
            && !path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
        "PATH_UNSAFE",
    )?;
    #[cfg(windows)]
    need(
        matches!(path.components().next(),Some(std::path::Component::Prefix(p))
        if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_))),
        "PATH_UNSAFE",
    )?;
    for part in path.ancestors() {
        need(node(part, true)?, "PATH_UNSAFE")?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = OpenOptions::new()
            .access_mode(0x80)
            .share_mode(3)
            .custom_flags(0x02200000)
            .open(path)
            .map_err(|_| "JOB_STORE_ERROR")?;
        need(
            file.metadata().is_ok_and(|m| {
                use std::os::windows::fs::MetadataExt;
                m.is_dir() && m.file_attributes() & 0x400 == 0
            }),
            "PATH_UNSAFE",
        )?;
        Ok(file)
    }
    #[cfg(not(windows))]
    File::open(path).map_err(|_| "JOB_STORE_ERROR".into())
}

/// 把已初始化的临时库发布为正式库：目标已存在时失败，不覆盖其它宿主已发布的库。
/// Windows 用硬链接实现“不覆盖”；Android 与 Linux glibc 用 renameat2(RENAME_NOREPLACE)，
/// 应用的 SELinux 策略不允许对应用数据文件建立硬链接。
fn publish_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(
        target_os = "android",
        all(target_os = "linux", target_env = "gnu")
    ))]
    {
        use std::os::unix::ffi::OsStrExt;
        let source = std::ffi::CString::new(from.as_os_str().as_bytes())?;
        let destination = std::ffi::CString::new(to.as_os_str().as_bytes())?;
        const RENAME_NOREPLACE: u32 = 1;
        // SAFETY: 两个路径都以 NUL 结尾，长度受路径编码约束；系统调用只按路径执行重命名。
        let status = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                destination.as_ptr(),
                RENAME_NOREPLACE,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(any(
        target_os = "android",
        all(target_os = "linux", target_env = "gnu")
    )))]
    {
        fs::hard_link(from, to)
    }
}

fn init(api: Arc<SqliteApi>, path: &Path, schemas: &[(u8, Vec<Vec<Value>>)]) -> Result<()> {
    let partial = path.with_file_name(format!(".jobs-{}.partial.sqlite", Uuid::new_v4()));
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .map_err(|_| "JOB_STORE_ERROR")?;
    let initialized = (|| -> Result<()> {
        created.sync_all().map_err(|_| "JOB_STORE_ERROR")?;
        drop(created);
        let db = Sqlite::open(api, &partial, false, false)?;
        db.exec(BASE)?;
        db.transaction(|db| {
            db.run(
                "INSERT INTO service_meta VALUES(1,?,1,0)",
                &[json!(Uuid::new_v4().to_string())],
            )?;
            extend(db, 0)
        })?;
        need(
            schema_matches(&db, schemas)? == 7,
            "JOB_STORE_NEEDS_MIGRATION",
        )?;
        let checkpoint = db.query("PRAGMA wal_checkpoint(TRUNCATE)", &[])?;
        need(
            checkpoint
                .first()
                .and_then(|r| r.first())
                .and_then(Value::as_i64)
                == Some(0),
            "JOB_STORE_BUSY",
        )?;
        drop(db);
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&partial)
            .and_then(|f| f.sync_all())
            .map_err(|_| "JOB_STORE_ERROR")?;
        // 同目录发布不覆盖已出现的库。原 DB 可由任何旧宿主按冻结结构读取。
        publish_no_replace(&partial, path).map_err(|_| "JOB_STORE_PUBLISH_UNKNOWN")?;
        #[cfg(unix)]
        // 目录同步只为掉电持久化；Android 不保证允许对目录 fsync，失败时记录而不阻断发布。
        if let Err(error) = File::open(path.parent().ok_or("PATH_UNSAFE")?).and_then(|file| file.sync_all()) {
            eprintln!("job-store: directory sync skipped: {error}");
        }
        Ok(())
    })();
    for suffix in ["", "-wal", "-shm"] {
        let file = PathBuf::from(format!("{}{suffix}", partial.display()));
        if node(&file, false).unwrap_or(false) {
            let _ = fs::remove_file(file);
        }
    }
    initialized
}

impl Journal {
    pub fn open(api: Arc<SqliteApi>, projects: &Path) -> Result<Self> {
        let _project_root = directory_lease(projects)?;
        let directory = projects.parent().ok_or("PATH_UNSAFE")?.join("local-jobs");
        if !node(&directory, true)? {
            match fs::create_dir(&directory) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err("JOB_STORE_ERROR".into()),
            }
        }
        let lease = directory_lease(&directory)?;
        let lock_path = directory.join(".jobs.lock");
        node(&lock_path, false)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(3).custom_flags(0x00200000);
        }
        let lock = options.open(&lock_path).map_err(|_| "JOB_STORE_ERROR")?;
        need(node(&lock_path, false)?, "PATH_UNSAFE")?;
        lock.try_lock().map_err(|_| "JOB_STORE_BUSY")?;
        let path = directory.join("jobs-v1.sqlite");
        let mut schemas = Vec::new();
        for bits in [0, 1, 3, 4, 5, 7] {
            let db = Sqlite::memory(api.clone())?;
            db.exec(BASE)?;
            for (flag, ddl) in [(1, SAVE), (2, LEGACY), (4, RECOVERY)] {
                if bits & flag != 0 {
                    db.exec(ddl)?;
                }
            }
            schemas.push((bits, db.query(SCHEMA, &[])?));
        }
        if !node(&path, false)? {
            init(api.clone(), &path, &schemas)?;
        }
        for suffix in ["-wal", "-shm"] {
            node(&PathBuf::from(format!("{}{suffix}", path.display())), false)?;
        }
        // 不向未知数据库写入 PRAGMA 或迁移，先从只读连接核对冻结的全部建表语句。
        let read = Sqlite::open(api.clone(), &path, false, true)?;
        let bits = schema_matches(&read, &schemas)?;
        drop(read);
        let db = Sqlite::open(api, &path, false, false)?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL")?;
        db.transaction(|db| extend(db, bits))?;
        need(
            schema_matches(&db, &schemas)? == 7,
            "JOB_STORE_NEEDS_MIGRATION",
        )?;
        let store_id = only(
            &db,
            "SELECT store_id FROM service_meta WHERE singleton=1",
            &[],
        )?;
        let artifacts = directory.join("artifacts");
        if !node(&artifacts, true)? {
            fs::create_dir(&artifacts).map_err(|_| "JOB_STORE_ERROR")?;
        }
        let artifacts_lease = directory_lease(&artifacts)?;
        Ok(Self {
            db,
            path,
            store_id,
            _directory: lease,
            _artifacts: artifacts_lease,
            _lock: lock,
        })
    }
}
