// 动态库装载只读文件；Linux 与 Android 通过 dirfd 固定访问链。
use super::wire::*;
#[cfg(windows)]
use std::fs::OpenOptions;
use std::{
    fs::{self, File},
    path::Path,
};
pub(crate) fn safe_metadata(path: &Path) -> std::io::Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
    }
    if m.file_type().is_symlink() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(m)
}
pub(crate) fn safe_ancestors(path: &Path) -> bool {
    path.ancestors().all(|p| safe_metadata(p).is_ok())
}
// 从根目录逐级 openat，禁止符号链接，后继查找始终相对于已打开的父句柄。
#[cfg(any(
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "android", target_arch = "aarch64")
))]
fn unix_open(path: &Path) -> Result<File> {
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        },
        path::Component,
    };
    need(path.is_absolute(), "PATH_UNSAFE")?;
    #[cfg(target_os = "android")]
    let mut file = {
        // 系统根目录也只需穿越，避免要求应用列举根目录。
        let fd = unsafe {
            libc::open(
                c"/".as_ptr(),
                libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        need(fd >= 0, "FILE_UNAVAILABLE")?;
        unsafe { File::from_raw_fd(fd) }
    };
    #[cfg(not(target_os = "android"))]
    let mut file = File::open("/").map_err(|_| Fault::new("FILE_UNAVAILABLE"))?;
    let mut parts = path.components().peekable();
    need(parts.next() == Some(Component::RootDir), "PATH_UNSAFE")?;
    while let Some(component) = parts.next() {
        let Component::Normal(name) = component else {
            return Err(Fault::new("PATH_UNSAFE"));
        };
        let name = CString::new(name.as_bytes()).map_err(|_| Fault::new("PATH_UNSAFE"))?;
        // Android 的安装路径由系统管理，常见祖先仅允许穿越而不允许读目录。
        let access = if parts.peek().is_some() {
            let directory_mode = if cfg!(target_os = "android") {
                libc::O_PATH
            } else {
                libc::O_RDONLY
            };
            libc::O_DIRECTORY | directory_mode
        } else {
            libc::O_RDONLY
        };
        let flags = access | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        need(fd >= 0, "FILE_UNAVAILABLE")?;
        file = unsafe { File::from_raw_fd(fd) };
    }
    need(file.metadata().is_ok_and(|m| m.is_file()), "PATH_UNSAFE")?;
    Ok(file)
}

// 受控组件与不可变产物共用只读文件租约；Linux 句柄固定 inode，文件内容校验由读取方完成。
#[cfg(any(
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "android", target_arch = "aarch64")
))]
pub(crate) fn open_read_bound(path: &Path) -> Result<File> {
    unix_open(path)
}
#[cfg(not(any(
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "android", target_arch = "aarch64")
)))]
pub(crate) fn open_read_bound(path: &Path) -> Result<File> {
    need(
        safe_ancestors(path) && safe_metadata(path).is_ok_and(|m| m.is_file()),
        "PATH_UNSAFE",
    )?;
    #[cfg(windows)]
    {
        let mut options = OpenOptions::new();
        options.read(true);
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000);
        let file = options
            .open(path)
            .map_err(|_| Fault::new("FILE_UNAVAILABLE"))?;
        need(file.metadata().is_ok_and(|m| m.is_file()), "PATH_UNSAFE")?;
        Ok(file)
    }
    #[cfg(not(windows))]
    {
        return Err(Fault::new("FILE_UNAVAILABLE"));
    }
}
