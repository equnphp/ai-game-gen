// 资源目录使用 Cargo 架构，安装清单继续使用已约定的组件平台名称。
pub(crate) const TARGET: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    "windows-x86_64"
} else if cfg!(all(windows, target_arch = "aarch64")) {
    "windows-arm64"
} else if cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    target_arch = "x86_64"
)) {
    "linux-x86_64"
} else if cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    target_arch = "aarch64"
)) {
    "linux-arm64"
} else if cfg!(all(target_os = "android", target_arch = "aarch64")) {
    "android-arm64-v8a"
} else {
    "unsupported"
};
pub(crate) const PLATFORM: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    "windows-x64"
} else if cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    target_arch = "x86_64"
)) {
    "linux-x64"
} else {
    TARGET
};

#[cfg(any(
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "android", target_arch = "aarch64")
))]
#[path = "native_module/desktop/elf.rs"]
mod elf;

#[cfg(all(target_os = "android", target_arch = "aarch64"))]
#[path = "native_module/android.rs"]
mod android;
#[cfg(all(target_os = "android", target_arch = "aarch64"))]
pub(crate) use android::{ExtraModule, LoadSession, installed_directory, symbol};

#[cfg(any(
    windows,
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "android", target_arch = "aarch64")
))]
mod desktop {
    use crate::core_host::{
        store_io::open_read_bound,
        wire::{Fault, Result, need},
    };
    use sha2::{Digest, Sha256};
    #[cfg(not(target_os = "android"))]
    use std::{ffi::c_void, fs};
    use std::{fs::File, io::Read, path::Path};

    pub(crate) const LINK_SUFFIX: &str = if cfg!(windows) { ".dll" } else { ".so" };
    pub(crate) const CORE: &str = if cfg!(windows) {
        "ggcore.dll"
    } else {
        "libggcore.so"
    };
    pub(crate) const SQLITE: &str = if cfg!(windows) {
        "gg_sqlite3.dll"
    } else {
        "libgg_sqlite3.so"
    };
    const MAX_LIBRARY: u64 = 134217728;

    pub(crate) struct Library {
        #[cfg(any(windows, target_os = "android"))]
        pub(super) file: File,
        #[cfg(target_os = "linux")]
        bytes: Vec<u8>,
    }
    impl Library {
        pub(crate) fn verify(path: &Path, expected: &str) -> Result<Self> {
            let mut file = open_read_bound(path).map_err(|_| Fault::new("LIBRARY_INVALID"))?;
            let length = file
                .metadata()
                .map_err(|_| Fault::new("LIBRARY_INVALID"))?
                .len();
            need(length <= MAX_LIBRARY, "LIBRARY_INVALID")?;
            let mut bytes = Vec::new();
            (&mut file)
                .take(MAX_LIBRARY + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
            need(
                length == bytes.len() as u64 && expected == format!("{:x}", Sha256::digest(&bytes)),
                "LIBRARY_INVALID",
            )?;
            check_image(path, &bytes)?;
            Ok(Self {
                #[cfg(any(windows, target_os = "android"))]
                file,
                #[cfg(target_os = "linux")]
                bytes,
            })
        }
    }

    #[cfg(windows)]
    fn check_image(_: &Path, bytes: &[u8]) -> Result<()> {
        need(bytes.starts_with(b"MZ"), "LIBRARY_INVALID")?;
        let offset = bytes
            .get(0x3c..0x40)
            .map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let header = bytes
            .get(offset..offset + 26)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let machine = if cfg!(target_arch = "aarch64") {
            0xaa64
        } else {
            0x8664
        };
        need(
            &header[..4] == b"PE\0\0"
                && u16::from_le_bytes([header[4], header[5]]) == machine
                && u16::from_le_bytes([header[22], header[23]]) & 0x2000 != 0
                && header[24..26] == [0x0b, 0x02],
            "LIBRARY_INVALID",
        )?;
        if cfg!(target_arch = "aarch64") {
            // ARM64X 也可声明 0xaa64；以 PE32+ 加载配置中的 CHPE 元数据区别混合映像。
            check_arm64_load_config(bytes, offset)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    fn check_arm64_load_config(bytes: &[u8], pe: usize) -> Result<()> {
        let u16_at =
            |s: &[u8], i: usize| u16::from_le_bytes(s[i..i + 2].try_into().unwrap()) as usize;
        let u32_at =
            |s: &[u8], i: usize| u32::from_le_bytes(s[i..i + 4].try_into().unwrap()) as usize;
        let optional_size = u16_at(bytes, pe + 20);
        let optional_start = pe + 24;
        let optional = bytes
            .get(optional_start..optional_start + optional_size)
            .filter(|s| s.len() >= 112)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        if u32_at(optional, 108) <= 10 {
            return Ok(());
        }
        let descriptor = optional
            .get(192..200)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let (rva, length) = (u32_at(descriptor, 0), u32_at(descriptor, 4));
        if rva == 0 && length == 0 {
            return Ok(());
        }
        need(rva != 0 && length >= 4, "LIBRARY_INVALID")?;
        let sections_start = optional_start + optional_size;
        let count = u16_at(bytes, pe + 6);
        need((1..=96).contains(&count), "LIBRARY_INVALID")?;
        let sections = bytes
            .get(sections_start..sections_start + count * 40)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let mut configs = sections.chunks_exact(40).filter_map(|section| {
            let within = rva.checked_sub(u32_at(section, 12))?;
            let data_size = u32_at(section, 16);
            if within + length > data_size {
                return None;
            }
            let at = u32_at(section, 20) + within;
            bytes.get(at..at + length)
        });
        let config = configs
            .next()
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let declared = u32_at(config, 0);
        need(
            configs.next().is_none() && (4..=length).contains(&declared),
            "LIBRARY_INVALID",
        )?;
        if declared > 200 {
            need(
                declared >= 208 && config[200..208] == [0; 8],
                "LIBRARY_INVALID",
            )?;
        }
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn check_image(path: &Path, bytes: &[u8]) -> Result<()> {
        let header = bytes
            .get(..64)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let machine = if cfg!(target_arch = "aarch64") {
            183
        } else {
            62
        };
        need(
            header.starts_with(b"\x7fELF\x02\x01\x01")
                && header[16..18] == [3, 0]
                && u16::from_le_bytes([header[18], header[19]]) == machine,
            "LIBRARY_INVALID",
        )?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        super::elf::check_dynamic(bytes, name)
    }

    #[cfg(windows)]
    mod linker {
        use super::*;
        use std::{
            ffi::OsString,
            os::windows::ffi::{OsStrExt, OsStringExt},
        };

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleHandleExW(
                flags: u32,
                address: *const c_void,
                module: *mut *mut c_void,
            ) -> i32;
            fn GetModuleFileNameW(module: *mut c_void, buffer: *mut u16, length: u32) -> u32;
        }
        fn check_path(module: *mut c_void, expected: &Path, code: &str) -> Result<()> {
            let mut path = vec![0u16; 32768];
            let size = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) }
                as usize;
            need(size > 0 && size < path.len(), code)?;
            let loaded = fs::canonicalize(OsString::from_wide(&path[..size]))
                .map_err(|_| Fault::new(code))?;
            need(
                loaded == fs::canonicalize(expected).map_err(|_| Fault::new(code))?,
                code,
            )
        }
        pub(crate) fn already_loaded(name: &str, expected: &Path) -> Result<Option<usize>> {
            let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(name.as_ptr()) };
            if module.is_null() {
                return Ok(None);
            }
            check_path(module, expected, "SQLITE_RUNTIME_CONFLICT")?;
            Ok(Some(module as usize))
        }
        pub(crate) fn load(path: &Path, library: &Library) -> Result<usize> {
            // Windows 租约禁止校验期间替换 DLL，装载范围仍为组件目录及 System32。
            let _file = &library.file;
            let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let module =
                unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800) };
            need(!module.is_null(), "LIBRARY_INVALID")?;
            check_path(module, path, "LIBRARY_INVALID")?;
            Ok(module as usize)
        }
        pub(crate) unsafe fn symbol(module: usize, name: &[u8]) -> *mut c_void {
            let address = unsafe { GetProcAddress(module as *mut c_void, name.as_ptr()) };
            if address.is_null() {
                return address;
            }
            // ARM64 原生 ABI 入口只能由所核 DLL 定义，禁止转发至其他已装载映像。
            if cfg!(target_arch = "aarch64") {
                let mut owner = std::ptr::null_mut();
                let ok = unsafe { GetModuleHandleExW(0x4 | 0x2, address, &mut owner) };
                if ok == 0 || owner as usize != module {
                    return std::ptr::null_mut();
                }
            }
            address
        }
    }

    #[cfg(target_os = "linux")]
    mod linker {
        use super::*;
        use std::{
            ffi::{CStr, CString, OsStr},
            io::Write,
            os::{
                fd::{AsRawFd, FromRawFd},
                unix::{ffi::OsStrExt, fs::MetadataExt},
            },
        };

        struct Loaded {
            module: usize,
            image: File,
        }
        impl Drop for Loaded {
            fn drop(&mut self) {
                unsafe {
                    libc::dlclose(self.module as *mut c_void);
                }
            }
        }
        // 同代候选独占 linker namespace；失败按依赖的逆序释放句柄和封存映像。
        pub(crate) struct LoadSession {
            namespace: libc::Lmid_t,
            modules: Vec<Loaded>,
        }
        impl LoadSession {
            pub(crate) fn new() -> Self {
                Self {
                    namespace: libc::LM_ID_NEWLM,
                    modules: Vec::with_capacity(3),
                }
            }
            pub(crate) fn load(&mut self, library: &Library) -> Result<usize> {
                let loaded = load_isolated(self.namespace, library)?;
                let module = loaded.module as *mut c_void;
                let mut actual: libc::Lmid_t = libc::LM_ID_BASE;
                let status = unsafe {
                    libc::dlinfo(
                        module,
                        libc::RTLD_DI_LMID,
                        (&mut actual as *mut libc::Lmid_t).cast(),
                    )
                };
                need(
                    status == 0
                        && actual != libc::LM_ID_BASE
                        && (self.namespace == libc::LM_ID_NEWLM || actual == self.namespace),
                    "LIBRARY_INVALID",
                )?;
                self.namespace = actual;
                self.modules.push(loaded);
                Ok(module as usize)
            }
        }

        impl Drop for LoadSession {
            fn drop(&mut self) {
                while self.modules.pop().is_some() {}
            }
        }

        #[repr(C)]
        struct LinkMap {
            base: usize,
            name: *const libc::c_char,
        }
        unsafe extern "C" {
            fn dladdr1(
                address: *const c_void,
                info: *mut libc::Dl_info,
                extra: *mut *mut c_void,
                flags: libc::c_int,
            ) -> libc::c_int;
        }
        fn link_map(module: usize) -> *mut LinkMap {
            let mut map = std::ptr::null_mut();
            let status = unsafe {
                libc::dlinfo(
                    module as *mut c_void,
                    libc::RTLD_DI_LINKMAP,
                    (&mut map as *mut *mut LinkMap).cast(),
                )
            };
            if status == 0 {
                map
            } else {
                std::ptr::null_mut()
            }
        }
        fn load_isolated(namespace: libc::Lmid_t, library: &Library) -> Result<Loaded> {
            // 封存已校验的字节；即使原文件可原地写入，动态链接器也只会映射这份快照。
            let fd = unsafe {
                libc::memfd_create(
                    c"gamegen-native".as_ptr(),
                    libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
                )
            };
            need(fd >= 0, "LIBRARY_INVALID")?;
            let mut image = unsafe { File::from_raw_fd(fd) };
            image
                .write_all(&library.bytes)
                .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
            let seals =
                libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
            need(
                unsafe { libc::fcntl(image.as_raw_fd(), libc::F_ADD_SEALS, seals) } == 0,
                "LIBRARY_INVALID",
            )?;
            let path = CString::new(format!("/proc/self/fd/{}", image.as_raw_fd())).unwrap();
            // WebKitGTK 的系统 SQLite 位于基础 namespace，无法抢占私有对象的符号。
            let module = unsafe {
                libc::dlmopen(namespace, path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL)
            };
            need(!module.is_null(), "LIBRARY_INVALID")?;
            let loaded = Loaded {
                module: module as usize,
                image,
            };
            let map = link_map(module as usize);
            need(
                !map.is_null() && unsafe { !(*map).name.is_null() },
                "LIBRARY_INVALID",
            )?;
            let reported = unsafe { CStr::from_ptr((*map).name) };
            need(reported == path.as_c_str(), "LIBRARY_INVALID")?;
            let mapped = fs::metadata(OsStr::from_bytes(reported.to_bytes()))
                .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
            let sealed = loaded
                .image
                .metadata()
                .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
            need(
                mapped.dev() == sealed.dev() && mapped.ino() == sealed.ino(),
                "LIBRARY_INVALID",
            )?;
            Ok(loaded)
        }
        pub(crate) unsafe fn symbol(module: usize, name: &[u8]) -> *mut c_void {
            let address = unsafe { libc::dlsym(module as *mut c_void, name.as_ptr().cast()) };
            if address.is_null() {
                return address;
            }
            // dlsym 可从依赖返回同名符号，必须核对地址所归属的 ELF 链接记录。
            let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
            let mut owner: *mut c_void = std::ptr::null_mut();
            let found = unsafe { dladdr1(address, info.as_mut_ptr(), &mut owner, 2) }; // RTLD_DL_LINKMAP
            if found != 0 && !owner.is_null() && owner == link_map(module).cast() {
                address
            } else {
                std::ptr::null_mut()
            }
        }
    }
    #[cfg(target_os = "linux")]
    pub(crate) use linker::LoadSession;
    #[cfg(not(target_os = "android"))]
    pub(crate) use linker::symbol;
    #[cfg(windows)]
    pub(crate) use linker::{already_loaded, load};

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) fn verify_sqlite_binding(module: usize, sqlite: usize, name: &[u8]) -> Result<()> {
        #[cfg(target_os = "android")]
        use super::android::symbol;
        let actual = unsafe { symbol(module, name) };
        let expected = unsafe { symbol(sqlite, b"sqlite3_libversion_number\0") };
        need(
            !actual.is_null() && !expected.is_null(),
            "SQLITE_RUNTIME_CONFLICT",
        )?;
        let identity: unsafe extern "C" fn() -> usize = unsafe { std::mem::transmute(actual) };
        need(
            unsafe { identity() } == expected as usize,
            "SQLITE_RUNTIME_CONFLICT",
        )
    }
}

#[cfg(any(
    windows,
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "android", target_arch = "aarch64")
))]
pub(crate) use desktop::*;
