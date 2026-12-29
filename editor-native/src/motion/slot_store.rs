//! 玩家存档的双槽文件层；业务封印、代次和选槽由调用方负责。
use std::path::Path;

const STORAGE: &str = "MOVE_SAVE_STORAGE";
pub(super) const LIMIT: usize = 4 * 1024 * 1024;

// 只在已有 libc 依赖的平台启用持久实现；其它平台明确拒绝，避免误报持久性。
#[cfg(any(target_os = "linux", target_os = "android"))]
mod platform {
    use super::{LIMIT, Path, STORAGE};
    use std::{
        ffi::{CStr, CString},
        fs::File,
        io::{self, Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd, RawFd},
            unix::{ffi::OsStrExt, fs::MetadataExt},
        },
        sync::Mutex,
    };

    pub(in super::super) struct SlotStore {
        dir: File,
        key: String,
        // 锁文件始终保留，避免删除重建后两个写者各自持有不同 inode。
        lock: File,
        owner: u32,
        serial: Mutex<()>,
    }

    fn c_name(name: &str) -> CString {
        CString::new(name).expect("固定文件名不含 NUL")
    }

    fn open_at(dir: RawFd, name: &CStr, flags: i32, mode: libc::mode_t) -> io::Result<File> {
        // 所有成员均相对已打开的目录句柄，且拒绝末级符号链接。
        let fd = unsafe {
            libc::openat(
                dir,
                name.as_ptr(),
                flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                mode,
            )
        };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }

    fn regular(file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        // 文件硬链接也不允许，否则写锁和私有存档可能别名到其它位置。
        if meta.is_file() && meta.nlink() == 1 {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::InvalidData))
        }
    }

    fn inspect(dir: RawFd, name: &CStr) -> io::Result<Option<File>> {
        match open_at(dir, name, libc::O_RDONLY | libc::O_NONBLOCK, 0) {
            Ok(file) => {
                regular(&file)?;
                Ok(Some(file))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn unlink(dir: RawFd, name: &CStr) -> io::Result<()> {
        if unsafe { libc::unlinkat(dir, name.as_ptr(), 0) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn slot(key: &str, parity: usize) -> Result<CString, &'static str> {
        match parity {
            0 | 1 => Ok(c_name(&format!("{key}-{parity}.json"))),
            _ => Err(STORAGE),
        }
    }

    impl Drop for SlotStore {
        fn drop(&mut self) {
            // 子进程从 fork 到 exec 之间可能仍持有同一打开文件的副本。
            // 在原写者结束时主动解锁，避免立即重开误报占用。继承者不能替写者解锁。
            if self.owner == std::process::id() {
                let _ = self.lock.unlock();
            }
        }
    }

    impl SlotStore {
        #[cfg(test)]
        pub(super) fn inherited_handle(&self) -> File {
            self.lock.try_clone().unwrap()
        }

        pub(in super::super) fn open(root: &Path, key: &str) -> Result<Self, &'static str> {
            if key.len() != 64
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(STORAGE);
            }
            let root = root.components().collect::<std::path::PathBuf>();
            let path = CString::new(root.as_os_str().as_bytes()).map_err(|_| STORAGE)?;
            let fd = unsafe {
                libc::open(
                    path.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            if fd < 0 {
                return Err(STORAGE);
            }
            let parent = unsafe { File::from_raw_fd(fd) };
            let name = CString::new(key).map_err(|_| STORAGE)?;
            if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } == 0 {
                ()
            } else {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(STORAGE);
                }
            }
            let dir = open_at(
                parent.as_raw_fd(),
                &name,
                libc::O_RDONLY | libc::O_DIRECTORY,
                0,
            )
            .map_err(|_| STORAGE)?;
            // 每次打开都同步父目录，也覆盖前次 mkdir 后同步失败的重试。
            parent.sync_all().map_err(|_| STORAGE)?;
            let lock = open_at(
                dir.as_raw_fd(),
                &c_name(".lock"),
                libc::O_RDWR | libc::O_CREAT | libc::O_NONBLOCK,
                0o600,
            )
            .map_err(|_| STORAGE)?;
            regular(&lock).map_err(|_| STORAGE)?;
            lock.try_lock().map_err(|_| STORAGE)?;
            Ok(Self {
                dir,
                key: key.to_owned(),
                lock,
                owner: std::process::id(),
                serial: Mutex::new(()),
            })
        }

        pub(in super::super) fn read(
            &self,
            parity: usize,
        ) -> Result<Option<Vec<u8>>, &'static str> {
            let name = slot(&self.key, parity)?;
            let _guard = self.serial.lock().map_err(|_| STORAGE)?;
            let Some(file) = inspect(self.dir.as_raw_fd(), &name).map_err(|_| STORAGE)? else {
                return Ok(None);
            };
            if file.metadata().map_err(|_| STORAGE)?.len() > LIMIT as u64 {
                return Ok(Some(Vec::new()));
            }
            let mut data = Vec::new();
            // 即使文件在读取期间变长，内存与读取量也严格有界。
            file.take((LIMIT + 1) as u64)
                .read_to_end(&mut data)
                .map_err(|_| STORAGE)?;
            if data.len() > LIMIT {
                data.clear();
            }
            Ok(Some(data))
        }

        // 重试确认已落盘但回执未知的一代，不再次改名覆盖任何文件。
        pub(in super::super) fn sync_directory(&self) -> Result<(), &'static str> {
            self.dir.sync_all().map_err(|_| STORAGE)
        }

        pub(in super::super) fn replace(
            &self,
            parity: usize,
            data: &[u8],
        ) -> Result<(), &'static str> {
            let dest = slot(&self.key, parity)?;
            if data.len() > LIMIT {
                return Err(STORAGE);
            }
            let _guard = self.serial.lock().map_err(|_| STORAGE)?;
            let dir = self.dir.as_raw_fd();
            let temp = c_name(".pending.tmp");
            // 上次进程中断遗留的普通临时文件可清除；链接或特殊文件一律拒绝。
            if inspect(dir, &temp).map_err(|_| STORAGE)?.is_some() {
                unlink(dir, &temp).map_err(|_| STORAGE)?;
            }
            // 在修改前核目标类型，禁止以替换操作掩盖链接或特殊文件。
            inspect(dir, &dest).map_err(|_| STORAGE)?;
            let mut file = open_at(
                dir,
                &temp,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                0o600,
            )
            .map_err(|_| STORAGE)?;
            let staged = file.write_all(data).and_then(|_| file.sync_all());
            drop(file);
            if staged.is_err() {
                let _ = unlink(dir, &temp);
                return Err(STORAGE);
            }
            if unsafe { libc::renameat(dir, temp.as_ptr(), dir, dest.as_ptr()) } != 0 {
                let _ = unlink(dir, &temp);
                return Err(STORAGE);
            }
            // rename 后若同步失败，结果未知；另一槽保留，不能报告成功。
            self.dir.sync_all().map_err(|_| STORAGE)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) use platform::SlotStore;

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(super) struct SlotStore;

#[cfg(not(any(target_os = "linux", target_os = "android")))]
impl SlotStore {
    pub(super) fn open(_: &Path, _: &str) -> Result<Self, &'static str> {
        Err(STORAGE)
    }
    pub(super) fn read(&self, _: usize) -> Result<Option<Vec<u8>>, &'static str> {
        Err(STORAGE)
    }
    pub(super) fn sync_directory(&self) -> Result<(), &'static str> {
        Err(STORAGE)
    }
    pub(super) fn replace(&self, _: usize, _: &[u8]) -> Result<(), &'static str> {
        Err(STORAGE)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct TestRoot(PathBuf);
    impl TestRoot {
        fn new() -> Self {
            // 只使用本次样本同级目录；create_dir 独占创建并只清理本测试持有的目录。
            let sample = std::env::var_os("GG_MOTION_SAMPLES").expect("需要本次样本路径");
            let parent = Path::new(&sample).parent().expect("样本需要父目录");
            let path = parent.join(format!("motion-slot-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).expect("独占创建测试目录");
            Self(path)
        }
    }
    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    #[ignore = "需要 GG_MOTION_SAMPLES 指向当次样本"]
    fn reopen_and_single_writer() {
        let root = TestRoot::new();
        let store = SlotStore::open(&root.0, KEY).unwrap();
        assert!(SlotStore::open(&root.0, KEY).is_err());
        assert_eq!(store.read(0).unwrap(), None);
        store.replace(0, b"first").unwrap();
        store.replace(1, b"second").unwrap();
        drop(store);
        let reopened = SlotStore::open(&root.0, KEY).unwrap();
        assert_eq!(reopened.read(0).unwrap(), Some(b"first".to_vec()));
        assert_eq!(reopened.read(1).unwrap(), Some(b"second".to_vec()));
    }

    #[test]
    #[ignore = "需要 GG_MOTION_SAMPLES 指向当次样本"]
    fn inherited_descriptor_does_not_extend_the_writer_lifetime() {
        let root = TestRoot::new();
        let store = SlotStore::open(&root.0, KEY).unwrap();
        // 同一个打开文件的第二份描述符模拟并发命令启动，排除调度时机干扰。
        let inherited = store.inherited_handle();
        assert!(SlotStore::open(&root.0, KEY).is_err());
        store.replace(0, b"saved").unwrap();
        drop(store);
        let next = SlotStore::open(&root.0, KEY).unwrap();
        drop(inherited);
        assert_eq!(next.read(0).unwrap(), Some(b"saved".to_vec()));
        assert!(SlotStore::open(&root.0, KEY).is_err());
    }

    #[test]
    #[ignore = "需要 GG_MOTION_SAMPLES 指向当次样本"]
    fn limits_and_stale_temp_preserve_slots() {
        let root = TestRoot::new();
        let store = SlotStore::open(&root.0, KEY).unwrap();
        store.replace(0, b"safe").unwrap();
        assert!(store.replace(0, &vec![1; LIMIT + 1]).is_err());
        assert_eq!(store.read(0).unwrap(), Some(b"safe".to_vec()));
        let dir = root.0.join(KEY);
        fs::write(dir.join(".pending.tmp"), b"interrupted").unwrap();
        store.replace(1, b"new").unwrap();
        assert_eq!(store.read(0).unwrap(), Some(b"safe".to_vec()));
        fs::write(dir.join(format!("{KEY}-1.json")), vec![1; LIMIT + 1]).unwrap();
        assert_eq!(store.read(1).unwrap(), Some(Vec::new()));
        fs::write(dir.join(format!("{KEY}-1.json")), []).unwrap();
        assert_eq!(store.read(1).unwrap(), Some(Vec::new()));
    }

    #[test]
    #[ignore = "需要 GG_MOTION_SAMPLES 指向当次样本"]
    fn bad_temp_and_symlinks_are_rejected() {
        use std::os::unix::fs::symlink;
        let root = TestRoot::new();
        let store = SlotStore::open(&root.0, KEY).unwrap();
        store.replace(0, b"safe").unwrap();
        let dir = root.0.join(KEY);
        symlink(format!("{KEY}-0.json"), dir.join(".pending.tmp")).unwrap();
        assert!(store.replace(0, b"bad").is_err());
        assert_eq!(store.read(0).unwrap(), Some(b"safe".to_vec()));
        assert!(SlotStore::open(&root.0, "../bad").is_err());
        assert!(store.read(2).is_err());
    }
}
