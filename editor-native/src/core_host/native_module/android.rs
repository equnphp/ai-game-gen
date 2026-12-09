use std::ffi::{CStr, CString, OsStr, c_void};
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Component, Path, PathBuf};

use super::{CORE, Library, SQLITE};

/// APK 导出随编辑器 APK 安装的私有组装器（系统安装目录，非应用可写）。
pub(crate) const ASSEMBLER: &str = "libgg_android_player_assembler.so";
/// 额外装载的原生模块句柄；Drop 时关闭。调用期间必须保持存活。
pub(crate) struct ExtraModule(usize);

impl ExtraModule {
    /// 以已核对的同一文件描述符映射，并按合同锚点确认映射对象就是该安装文件。
    pub(crate) fn load(path: &Path, library: &Library) -> Result<Self> {
        let mut session = LoadSession::new();
        session.load(path, library)?;
        let handle = session.0[0].0;
        std::mem::forget(session);
        Ok(Self(handle))
    }
    pub(crate) fn handle(&self) -> usize {
        self.0
    }
}

impl Drop for ExtraModule {
    fn drop(&mut self) {
        unsafe {
            libc::dlclose(self.0 as *mut c_void);
        }
    }
}
use crate::core_host::wire::{Fault, Result, need};

#[repr(C)]
struct DlopenExt {
    flags: u64,
    reserved_addr: *mut c_void,
    reserved_size: usize,
    relro_fd: i32,
    library_fd: i32,
    library_fd_offset: i64,
    library_namespace: *mut c_void,
}

const _: () = assert!(
    std::mem::size_of::<DlopenExt>() == 48
        && std::mem::offset_of!(DlopenExt, library_fd_offset) == 32
);

#[link(name = "dl")]
unsafe extern "C" {
    fn android_dlopen_ext(
        filename: *const libc::c_char,
        flags: i32,
        info: *const DlopenExt,
    ) -> *mut c_void;
}

fn origin(address: *const c_void) -> Result<(PathBuf, usize)> {
    need(!address.is_null(), "LIBRARY_INVALID")?;
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
    need(
        unsafe { libc::dladdr(address, info.as_mut_ptr()) } != 0,
        "LIBRARY_INVALID",
    )?;
    let info = unsafe { info.assume_init() };
    need(
        !info.dli_fname.is_null() && !info.dli_fbase.is_null(),
        "LIBRARY_INVALID",
    )?;
    let path = unsafe { CStr::from_ptr(info.dli_fname) }.to_bytes();
    let path = Path::new(OsStr::from_bytes(path));
    let mut parts = path.components();
    need(
        parts.next() == Some(Component::RootDir)
            && parts.all(|part| matches!(part, Component::Normal(_)))
            && path.extension() == Some(OsStr::new("so"))
            && !path.as_os_str().as_bytes().contains(&b'!'),
        "LIBRARY_INVALID",
    )?;
    Ok((path.to_owned(), info.dli_fbase as usize))
}

fn os_name(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| Fault::new("LIBRARY_INVALID"))
}

fn require_installed(path: &Path) -> Result<()> {
    // APK 必须使用 PackageManager 提取的原生目录。宿主不接受应用可写目录或 ZIP 伪路径。
    let name = os_name(path)?;
    let access = unsafe { libc::access(name.as_ptr(), libc::W_OK) };
    let denied = std::io::Error::last_os_error();
    // 以下进度行写入 logcat，用于设备上区分装载失败的具体检查。
    if access == 0 || !matches!(denied.raw_os_error(), Some(libc::EACCES | libc::EROFS | libc::EPERM)) {
        eprintln!("native-module: not read-only installed path {}: access={} error={}", path.display(), access, denied);
    }
    need(
        access != 0
            && matches!(denied.raw_os_error(), Some(libc::EACCES | libc::EROFS | libc::EPERM)),
        "LIBRARY_INVALID",
    )
}

fn require_system_owner(metadata: &fs::Metadata) -> Result<()> {
    // 去掉自己写位的应用私有对象仍归应用所有，不能充当系统安装对象。
    if metadata.uid() == unsafe { libc::geteuid() } || metadata.mode() & 0o022 != 0 {
        eprintln!(
            "native-module: not system owned: uid={} mode={:o} euid={}",
            metadata.uid(),
            metadata.mode(),
            unsafe { libc::geteuid() }
        );
    }
    need(
        metadata.uid() != unsafe { libc::geteuid() } && metadata.mode() & 0o022 == 0,
        "LIBRARY_INVALID",
    )
}

pub(crate) fn installed_directory() -> Result<PathBuf> {
    // 地址来自此 Rust cdylib 本体，外部路径或工作目录无法改变装载源。
    let (library, _) = origin(installed_directory as *const c_void)?;
    let directory = library
        .parent()
        .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
    let metadata = fs::symlink_metadata(directory).map_err(|_| Fault::new("LIBRARY_INVALID"))?;
    need(metadata.is_dir(), "LIBRARY_INVALID")?;
    require_system_owner(&metadata)?;
    require_installed(directory)?;
    Ok(directory.to_owned())
}

struct Loaded(usize);

impl Drop for Loaded {
    fn drop(&mut self) {
        unsafe {
            libc::dlclose(self.0 as *mut c_void);
        }
    }
}

pub(crate) struct LoadSession(Vec<Loaded>);

impl LoadSession {
    pub(crate) fn new() -> Self {
        Self(Vec::with_capacity(3))
    }

    pub(crate) fn load(&mut self, path: &Path, library: &Library) -> Result<usize> {
        require_installed(path)?;
        let source = library
            .file
            .metadata()
            .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
        require_system_owner(&source)?;
        let name = os_name(path)?;
        // 以已核对的同一文件描述符映射，不用重要组件的名称搜索，也不强制创建第二个 SO 实例。
        let ext = DlopenExt {
            flags: 0x10, // ANDROID_DLEXT_USE_LIBRARY_FD
            reserved_addr: std::ptr::null_mut(),
            reserved_size: 0,
            relro_fd: -1,
            library_fd: library.file.as_raw_fd(),
            library_fd_offset: 0,
            library_namespace: std::ptr::null_mut(),
        };
        let module =
            unsafe { android_dlopen_ext(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL, &ext) };
        if module.is_null() {
            let error = unsafe { libc::dlerror() };
            let text = if error.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(error) }.to_string_lossy().into_owned() };
            eprintln!("native-module: dlopen failed for {}: {}", path.display(), text);
        }
        need(!module.is_null(), "LIBRARY_INVALID")?;
        let loaded = Loaded(module as usize);
        let anchor: &[u8] = match path.file_name().and_then(OsStr::to_str) {
            Some("libc++_shared.so") => b"__cxa_throw\0",
            Some(CORE) => b"gg_abi_version\0",
            Some("libggartifact.so") => b"gga_abi_version\0",
            Some(SQLITE) => b"sqlite3_libversion_number\0",
            // APK 导出的进程内组装器：合同只允许一个导出符号，用它作 ABI 锚点。
            Some(ASSEMBLER) => b"gg_android_player_private_assemble_v1\0",
            _ => return Err(Fault::new("LIBRARY_INVALID")),
        };
        let anchor_address = unsafe { libc::dlsym(module, anchor.as_ptr().cast()) };
        if anchor_address.is_null() {
            eprintln!("native-module: anchor missing in {}", path.display());
        }
        let (mapped, mapped_base) = origin(anchor_address)?;
        let actual = fs::metadata(&mapped).map_err(|_| Fault::new("LIBRARY_INVALID"))?;
        if !(mapped == path && actual.dev() == source.dev() && actual.ino() == source.ino()) {
            eprintln!(
                "native-module: origin mismatch: mapped={} path={} dev={}:{} ino={}:{} base={:x}",
                mapped.display(), path.display(), actual.dev(), source.dev(), actual.ino(), source.ino(), mapped_base
            );
        }
        need(
            mapped == path && actual.dev() == source.dev() && actual.ino() == source.ino(),
            "LIBRARY_INVALID",
        )?;
        self.0.push(loaded);
        Ok(module as usize)
    }
}

impl Drop for LoadSession {
    fn drop(&mut self) {
        while self.0.pop().is_some() {}
    }
}

pub(crate) unsafe fn symbol(module: usize, name: &[u8]) -> *mut c_void {
    let module = module as *mut c_void;
    let address = unsafe { libc::dlsym(module, name.as_ptr().cast()) };
    let Ok((_, actual)) = origin(address) else {
        return std::ptr::null_mut();
    };
    // 已核对的三个对象中，每个 ABI 锚点都是该对象定义；按顺序区分业务库与 SQLite 依赖。
    for anchor in [
        b"gg_abi_version\0".as_slice(),
        b"gga_abi_version\0",
        b"sqlite3_libversion_number\0",
        b"gg_android_player_private_assemble_v1\0",
    ] {
        let expected = unsafe { libc::dlsym(module, anchor.as_ptr().cast()) };
        if let Ok((_, base)) = origin(expected) {
            return if actual == base {
                address
            } else {
                std::ptr::null_mut()
            };
        }
    }
    std::ptr::null_mut()
}
