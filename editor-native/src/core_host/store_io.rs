// 动态库装载只读文件；Linux 通过 dirfd 固定访问链。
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
// Linux 从根目录逐级 openat，禁止符号链接，后继查找始终相对于已打开的父句柄。
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn linux_open(path: &Path, directory: bool) -> Result<File> {
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        },
        path::Component,
    };
    need(path.is_absolute(), "PATH_UNSAFE")?;
    let mut file = File::open("/").map_err(|_| Fault::new("FILE_UNAVAILABLE"))?;
    let mut parts = path.components().peekable();
    need(parts.next() == Some(Component::RootDir), "PATH_UNSAFE")?;
    while let Some(component) = parts.next() {
        let Component::Normal(name) = component else {
            return Err(Fault::new("PATH_UNSAFE"));
        };
        let name = CString::new(name.as_bytes()).map_err(|_| Fault::new("PATH_UNSAFE"))?;
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | if directory || parts.peek().is_some() {
                libc::O_DIRECTORY
            } else {
                0
            };
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        need(fd >= 0, "FILE_UNAVAILABLE")?;
        file = unsafe { File::from_raw_fd(fd) };
    }
    need(
        file.metadata()
            .is_ok_and(|m| if directory { m.is_dir() } else { m.is_file() }),
        "PATH_UNSAFE",
    )?;
    Ok(file)
}

// 受控组件与不可变产物共用只读文件租约；Linux 句柄固定 inode，文件内容校验由读取方完成。
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn open_read_bound(path: &Path) -> Result<File> {
    linux_open(path, false)
}
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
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
