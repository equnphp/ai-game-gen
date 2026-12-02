use crate::text_map::Draft;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_BYTES: usize = 2 * 1024 * 1024;
const FORMAT: u32 = 1;

pub struct Store {
    root: PathBuf,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub project: String,
    pub branch: String,
    pub draft: String,
}

impl Scope {
    fn file_key(&self) -> Result<String, String> {
        validate_uuid(&self.project, "工程")?;
        validate_uuid(&self.branch, "分支")?;
        validate_uuid(&self.draft, "草稿")?;
        // 固定长度的规范 UUID 之间以连字符分隔，各段的位置唯一。
        Ok(format!("{}-{}-{}", self.project, self.branch, self.draft))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record<T> {
    format: u32,
    scope: Scope,
    generation: String,
    draft: T,
}

impl Store {
    pub fn for_projects(projects: &Path) -> Result<Self, String> {
        let projects = std::path::absolute(projects).map_err(|error| error.to_string())?;
        let parent = projects.parent().ok_or("无法定位工程的本机数据目录")?;
        let root = parent.join("map-drafts");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .recursive(true)
            .create(&root)
            .map_err(|error| format!("无法创建地图草稿目录（{error}）"))?;
        let directory = fs::symlink_metadata(&root)
            .map_err(|error| format!("无法读取地图草稿目录（{error}）"))?;
        if !directory.is_dir() || redirected(&directory) {
            return Err("地图草稿目录必须是本机普通目录".into());
        }
        #[cfg(unix)]
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("无法确认地图草稿目录持久化（{error}）"))?;
        Ok(Self { root })
    }

    pub fn list(&self, project: &str, branch: &str) -> Result<Vec<String>, String> {
        validate_uuid(project, "工程")?;
        validate_uuid(branch, "分支")?;
        let prefix = format!("{project}-{branch}-");
        let entries =
            fs::read_dir(&self.root).map_err(|error| format!("无法读取分支草稿列表（{error}）"))?;
        let mut drafts = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| format!("无法读取分支草稿条目（{error}）"))?;
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_prefix(&prefix))
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|id| canonical_uuid(id))
            else {
                continue;
            };
            // 列表只收集匹配分支的 ID 和时间，草稿内容留到显式打开时校验。
            let metadata = entry
                .metadata()
                .map_err(|error| format!("无法读取草稿文件属性（{error}）"))?;
            if !metadata.is_file() || redirected(&metadata) {
                return Err("分支草稿路径必须指向普通文件".into());
            }
            let modified = metadata
                .modified()
                .map_err(|error| format!("无法读取草稿修改时间（{error}）"))?;
            drafts.push((modified, id.to_owned()));
        }
        // 时间精度较低的文件系统可能出现并列，固定用 UUID 作第二排序键。
        drafts.sort_unstable_by(|left, right| {
            right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1))
        });
        Ok(drafts.into_iter().map(|(_, id)| id).collect())
    }

    pub fn load(&self, scope: &Scope) -> Result<Option<(Draft, String)>, String> {
        let key = scope.file_key()?;
        self.load_record(scope, &self.root.join(format!("{key}.json")))
    }

    pub fn save(
        &self,
        scope: &Scope,
        draft: &Draft,
        expected: Option<&str>,
    ) -> Result<String, String> {
        let key = scope.file_key()?;
        let lock_path = self.root.join(format!("{key}.lock"));
        let lock = open_options(true)
            .read(true)
            .write(true)
            .create(true)
            .open(lock_path)
            .and_then(regular_file)
            .map_err(|error| format!("无法打开地图草稿写锁（{error}）"))?;
        // 锁文件保留，操作系统随句柄关闭回收锁。比较与替换持有同一个写锁。
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err("草稿正在其他窗口保存，请稍后重试".into()),
            Err(TryLockError::Error(error)) => return Err(format!("无法锁定地图草稿（{error}）")),
        }
        let target = self.root.join(format!("{key}.json"));
        let current = self.load_record(scope, &target)?;
        if current.as_ref().map(|(_, token)| token.as_str()) != expected {
            return Err("草稿已被其他窗口更新，请重新读取后再保存".into());
        }

        // 即使保存同样的文本和草稿修订号，每次写入也有独立的磁盘版本。
        let generation = Uuid::new_v4().to_string();
        let temporary = self.root.join(format!(".{key}.{generation}.tmp"));
        let record = Record {
            format: FORMAT,
            scope: scope.clone(),
            generation,
            draft,
        };
        let mut encoded = CappedBytes(Vec::new());
        serde_json::to_writer(&mut encoded, &record).map_err(|error| {
            if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
                "地图草稿超过 2 MiB".to_owned()
            } else {
                format!("无法编码地图草稿（{error}）")
            }
        })?;
        let CappedBytes(bytes) = encoded;
        let mut file = open_options(false)
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| format!("无法创建地图草稿暂存文件（{error}）"))?;
        let written = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = written.and_then(|()| replace(&temporary, &target)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("无法保存地图草稿（{error}）"));
        }
        #[cfg(unix)]
        File::open(&self.root)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| {
                format!("地图草稿已替换，无法确认目录持久化，请重新读取磁盘版本（{error}）")
            })?;
        Ok(version(&bytes))
    }

    fn load_record(&self, scope: &Scope, path: &Path) -> Result<Option<(Draft, String)>, String> {
        let file = match open_options(false).read(true).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("无法打开地图草稿（{error}）")),
        };
        let file = regular_file(file).map_err(|error| format!("无法读取地图草稿（{error}）"))?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法读取地图草稿（{error}）"))?;
        if bytes.len() > MAX_BYTES {
            return Err("磁盘上的地图草稿超过 2 MiB".into());
        }
        let record: Record<Draft> =
            serde_json::from_slice(&bytes).map_err(|error| format!("地图草稿损坏（{error}）"))?;
        if record.format != FORMAT || record.scope != *scope || !canonical_uuid(&record.generation)
        {
            return Err("地图草稿的格式或工程、分支、草稿身份无效".into());
        }
        // 令牌基于此次实际读取的字节。读取期间另一个窗口发布新文件时，旧令牌会在写入时被拒绝。
        Ok(Some((record.draft, version(&bytes))))
    }
}

fn validate_uuid(value: &str, field: &str) -> Result<(), String> {
    if canonical_uuid(value) {
        Ok(())
    } else {
        Err(format!("地图草稿需要规范的 UUID v4 {field}标识"))
    }
}

fn canonical_uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|uuid| {
        uuid.get_version() == Some(uuid::Version::Random)
            && uuid.get_variant() == uuid::Variant::RFC4122
            && uuid.hyphenated().to_string() == value
    })
}

fn version(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

// Linux 对最终路径禁用跟随符号链接；Windows 打开重解析点本身并从句柄核对类型。
fn open_options(writer_lock: bool) -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .custom_flags(0x00200000)
            .share_mode(if writer_lock { 1 | 2 } else { 1 | 2 | 4 });
    }
    #[cfg(not(windows))]
    let _ = writer_lock;
    options
}

fn redirected(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn regular_file(file: File) -> io::Result<File> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || redirected(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "草稿路径必须指向普通文件",
        ));
    }
    Ok(file)
}

struct CappedBytes(Vec<u8>);

impl Write for CappedBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_BYTES - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let from: Vec<_> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<_> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // 暂存文件位于同一目录，允许覆盖且禁止退化为跨卷复制。
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1 | 8) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
