//! 独立世界的不可变历史；每次编辑必须基于该世界的最新修订。
use super::data::{BAD, Result, STORAGE, Spec, read};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const DIR: &str = "world-catalog-v1";
const MAX_WORLDS: usize = 1024;
const MAX_RECORDS: usize = 4096;
const MAX_BYTES: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Record {
    #[serde(with = "uuid_text")]
    pub world_id: Uuid,
    pub revision: u64,
    pub base_revision: Option<u64>,
    pub format: String,
    pub mode: String,
    pub world: Spec,
    pub snapshot: String,
}

// UUID 以规范字符串保存，不要求工程为 uuid 开启额外的 serde feature。
mod uuid_text {
    use serde::{Deserialize, Deserializer, Serializer};
    use uuid::Uuid;
    pub fn serialize<S: Serializer>(
        id: &Uuid,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&id.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Uuid, D::Error> {
        let s = String::deserialize(deserializer)?;
        let id = Uuid::parse_str(&s).map_err(serde::de::Error::custom)?;
        if id.to_string() != s {
            return Err(serde::de::Error::custom("noncanonical UUID"));
        }
        Ok(id)
    }
}

// 宿主私有根先固定到规范路径；库内每一级都单独拒绝符号链接。
fn checked_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|_| STORAGE)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(STORAGE);
    }
    Ok(())
}

fn catalog(root: &Path, create: bool) -> Result<Option<PathBuf>> {
    checked_directory(root)?;
    // Android 的系统路径前缀本身可能是符号链接，不把它当作库内链接。
    let path = fs::canonicalize(root).map_err(|_| STORAGE)?.join(DIR);
    if create {
        match fs::create_dir(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(STORAGE),
        }
    }
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            checked_directory(&path)?;
            Ok(Some(path))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(STORAGE),
    }
}

struct Lock {
    _file: fs::File,
}
impl Lock {
    fn acquire(dir: &Path) -> Result<Self> {
        let path = dir.join(".write-lock");
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(STORAGE);
            }
        }
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options.open(path).map_err(|_| STORAGE)?;
        // 内核文件锁随进程退出释放；保留锁文件，避免删除重建导致锁分裂。
        file.try_lock().map_err(|_| STORAGE)?;
        Ok(Self { _file: file })
    }
}

fn validate(r: &Record) -> Result<()> {
    r.world.check()?;
    if r.world_id.is_nil()
        || r.revision == 0
        || r.base_revision != r.revision.checked_sub(1).filter(|v| *v != 0)
        || r.format != r.world.format()
        || r.mode != "explore"
        || r.snapshot != r.world.hash()
    {
        return Err(BAD);
    }
    Ok(())
}

fn load_at(dir: &Path, id: Uuid, revision: u64) -> Result<Record> {
    if id.is_nil() || revision == 0 {
        return Err(BAD);
    }
    let world_dir = dir.join(id.to_string());
    checked_directory(&world_dir)?;
    let bytes = read(&world_dir.join(format!("{revision}.json")))?.ok_or(STORAGE)?;
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    validate(&record)?;
    if record.world_id != id || record.revision != revision {
        return Err(BAD);
    }
    Ok(record)
}

/// 读取指定的历史版本，并重新核对记录内容与摘要。
pub(crate) fn load(root: &Path, world_id: Uuid, revision: u64) -> Result<Record> {
    let dir = catalog(root, false)?.ok_or(STORAGE)?;
    load_at(&dir, world_id, revision)
}

fn list_at(dir: &Path) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    let mut worlds = 0usize;
    for item in fs::read_dir(dir).map_err(|_| STORAGE)? {
        let item = item.map_err(|_| STORAGE)?;
        let name = item.file_name().into_string().map_err(|_| STORAGE)?;
        if name == ".write-lock" {
            continue;
        }
        worlds += 1;
        if worlds > MAX_WORLDS {
            return Err(STORAGE);
        }
        let id = Uuid::parse_str(&name).map_err(|_| BAD)?;
        if id.is_nil() || id.to_string() != name {
            return Err(BAD);
        }
        let path = item.path();
        checked_directory(&path)?;
        let mut seen = 0usize;
        for entry in fs::read_dir(&path).map_err(|_| STORAGE)? {
            let entry = entry.map_err(|_| STORAGE)?;
            seen += 1;
            if seen > MAX_RECORDS + 1 {
                return Err(STORAGE);
            }
            let name = entry.file_name().into_string().map_err(|_| STORAGE)?;
            if name.starts_with(".pending-") && name.ends_with(".tmp") {
                continue;
            }
            let stem = name.strip_suffix(".json").ok_or(BAD)?;
            let revision: u64 = stem.parse().map_err(|_| BAD)?;
            if revision == 0 || revision.to_string() != stem {
                return Err(BAD);
            }
            if records.len() >= MAX_RECORDS {
                return Err(STORAGE);
            }
            records.push(load_at(dir, id, revision)?);
        }
    }
    // 修订号只在同一世界内有时间含义；同号按 ID 排序保证可重复。
    records.sort_by(|a, b| {
        b.revision
            .cmp(&a.revision)
            .then_with(|| a.world_id.cmp(&b.world_id))
    });
    Ok(records)
}

/// 列出全部历史版本；修订降序，同修订按世界 ID 排序。
pub(crate) fn list(root: &Path) -> Result<Vec<Record>> {
    match catalog(root, false)? {
        Some(dir) => list_at(&dir),
        None => Ok(Vec::new()),
    }
}

fn publish(dir: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err(BAD);
    }
    let pending = dir.join(format!(".pending-{}.tmp", Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        publish_noreplace(&pending, target)?;
        #[cfg(target_os = "android")]
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    let _ = fs::remove_file(&pending);
    result.map_err(|_| STORAGE)
}

#[cfg(target_os = "android")]
fn publish_noreplace(pending: &Path, target: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(pending.as_os_str().as_bytes())
        .map_err(|_| std::io::ErrorKind::InvalidInput)?;
    let dest = CString::new(target.as_os_str().as_bytes())
        .map_err(|_| std::io::ErrorKind::InvalidInput)?;
    // Android 内部目录可不支持硬链接；内核原子禁止覆盖，不支持则明确失败。
    let code = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            dest.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if code == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "android"))]
fn publish_noreplace(pending: &Path, target: &Path) -> std::io::Result<()> {
    // 硬链接创建目标是原子的且不会覆盖；文件系统不支持时明确失败。
    fs::hard_link(pending, target)
}

/// 新建或从最新基版创建不可覆盖的新版本。
pub(crate) fn save(root: &Path, base: Option<&Record>, world: &Spec) -> Result<Record> {
    world.check()?;
    let dir = catalog(root, true)?.ok_or(STORAGE)?;
    let _lock = Lock::acquire(&dir)?;
    let all = list_at(&dir)?;
    if all.len() >= MAX_RECORDS {
        return Err(STORAGE);
    }
    let (world_id, revision, base_revision) = if let Some(base) = base {
        validate(base)?;
        let latest = all
            .iter()
            .find(|r| r.world_id == base.world_id)
            .ok_or(BAD)?;
        if latest != base {
            return Err(BAD);
        }
        (
            base.world_id,
            base.revision.checked_add(1).ok_or(BAD)?,
            Some(base.revision),
        )
    } else {
        let mut worlds = 0usize;
        for entry in fs::read_dir(&dir).map_err(|_| STORAGE)? {
            if entry.map_err(|_| STORAGE)?.file_name() != ".write-lock" {
                worlds += 1;
            }
        }
        if worlds >= MAX_WORLDS {
            return Err(STORAGE);
        }
        let id = Uuid::new_v4();
        let path = dir.join(id.to_string());
        fs::create_dir(&path).map_err(|_| STORAGE)?;
        #[cfg(target_os = "android")]
        fs::File::open(&dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| STORAGE)?;
        (id, 1, None)
    };
    let world_dir = dir.join(world_id.to_string());
    checked_directory(&world_dir)?;
    let record = Record {
        world_id,
        revision,
        base_revision,
        format: world.format().into(),
        mode: "explore".into(),
        world: world.clone(),
        snapshot: world.hash(),
    };
    validate(&record)?;
    let bytes = serde_json::to_vec(&record).map_err(|_| BAD)?;
    publish(
        &world_dir,
        &world_dir.join(format!("{revision}.json")),
        &bytes,
    )?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::super::data::View;
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("gg-world-test-{}", Uuid::new_v4()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn spec() -> Spec {
        Spec {
            name: "世界".into(),
            seed: 7,
            radius: 32,
            goal: 2,
            view: View::Third,
            weather: None,
        }
    }

    #[test]
    fn weather_revision_reopens_without_rewriting_legacy() {
        let tmp=Temp::new();
        let first=save(&tmp.0,None,&spec()).unwrap();
        let mut rainy=spec();
        rainy.weather=Some(crate::weather::Settings{mode:3,..Default::default()});
        let second=save(&tmp.0,Some(&first),&rainy).unwrap();
        assert_eq!(load(&tmp.0,first.world_id,1).unwrap(),first);
        assert_eq!(load(&tmp.0,first.world_id,2).unwrap(),second);
        assert_eq!(first.format,"gg-world-player/1");
        assert_eq!(second.format,"gg-world-player/2");
        assert_ne!(first.snapshot,second.snapshot);
    }
    #[test]
    fn save_reload_history_and_reject_stale_base() {
        let tmp = Temp::new();
        assert!(list(&tmp.0).unwrap().is_empty());
        let first = save(&tmp.0, None, &spec()).unwrap();
        let mut changed = spec();
        changed.seed += 1;
        let second = save(&tmp.0, Some(&first), &changed).unwrap();
        assert_eq!(second.revision, 2);
        assert_eq!(second.base_revision, Some(1));
        assert_eq!(load(&tmp.0, first.world_id, 1).unwrap(), first);
        assert_eq!(list(&tmp.0).unwrap(), vec![second, first.clone()]);
        assert_eq!(save(&tmp.0, Some(&first), &spec()).unwrap_err(), BAD);
        assert_eq!(load(&tmp.0, first.world_id, 1).unwrap(), first);
    }

    #[test]
    fn tampered_record_and_forged_base_are_rejected() {
        let tmp = Temp::new();
        let first = save(&tmp.0, None, &spec()).unwrap();
        let mut forged = first.clone();
        forged.snapshot = "wrong".into();
        assert!(save(&tmp.0, Some(&forged), &spec()).is_err());
        let file = tmp
            .0
            .join(DIR)
            .join(first.world_id.to_string())
            .join("1.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        value["snapshot"] = "sha256:forged".into();
        fs::write(file, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(load(&tmp.0, first.world_id, 1).is_err());
        assert!(list(&tmp.0).is_err());
    }

    #[test]
    fn lock_rejects_concurrent_writer_without_replacing() {
        let tmp = Temp::new();
        let first = save(&tmp.0, None, &spec()).unwrap();
        let dir = tmp.0.join(DIR);
        let _lock = Lock::acquire(&dir).unwrap();
        assert!(save(&tmp.0, Some(&first), &spec()).is_err());
        assert_eq!(load(&tmp.0, first.world_id, 1).unwrap(), first);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_world_root_is_rejected() {
        use std::os::unix::fs::symlink;
        let tmp = Temp::new();
        let target = Temp::new();
        symlink(&target.0, tmp.0.join(DIR)).unwrap();
        assert!(list(&tmp.0).is_err());
        assert!(save(&tmp.0, None, &spec()).is_err());
    }
}
