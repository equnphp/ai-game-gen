// 动态库进程驻留；每个输出由原组件释放，Rust 从不接管 C++ 分配器。
use super::{
    native_module as native,
    wire::{Fault, Result, need, parse},
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::Arc};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    pub data: *const u8,
    pub len: u64,
}
#[repr(C)]
pub struct Buffer {
    pub data: *const u8,
    pub len: u64,
    pub token: u64,
}
impl Default for Buffer {
    fn default() -> Self {
        Self {
            data: std::ptr::null(),
            len: 0,
            token: 0,
        }
    }
}
#[repr(C)]
pub struct Config {
    pub size: u32,
    pub abi: u32,
    pub root: Bytes,
    pub flags: u32,
    pub reserved: u32,
}
const _: () = {
    assert!(std::mem::size_of::<Bytes>() == 16 && std::mem::align_of::<Bytes>() == 8);
    assert!(std::mem::size_of::<Buffer>() == 24 && std::mem::offset_of!(Buffer, token) == 16);
    assert!(std::mem::size_of::<Config>() == 32 && std::mem::offset_of!(Config, root) == 8);
};
pub fn bytes(s: &[u8]) -> Bytes {
    Bytes {
        data: s.as_ptr(),
        len: s.len() as u64,
    }
}
pub struct Api {
    pub version: unsafe extern "C" fn() -> u32,
    pub create: unsafe extern "C" fn(*const Config, *mut u64, *mut Buffer) -> i32,
    pub submit: unsafe extern "C" fn(u64, Bytes, *mut u64, *mut Buffer) -> i32,
    // 上传块由原生 ABI 在入队前复制，和 JSON 请求共用任务与租约接口。
    pub upload_write: unsafe extern "C" fn(u64, Bytes, u64, Bytes, *mut u64, *mut Buffer) -> i32,
    #[cfg(target_os="android")]
    pub blob_read: unsafe extern "C" fn(u64, Bytes, u64, u32, *mut u64, *mut Buffer) -> i32,
    pub poll: unsafe extern "C" fn(u64, u64, *mut Buffer, *mut Buffer) -> i32,
    pub result: unsafe extern "C" fn(u64, u64, *mut Buffer, *mut Buffer, *mut Buffer) -> i32,
    pub cancel: unsafe extern "C" fn(u64, u64, *mut Buffer) -> i32,
    pub release: unsafe extern "C" fn(u64, u64, *mut Buffer) -> i32,
    pub destroy: unsafe extern "C" fn(u64, *mut Buffer) -> i32,
    pub free: unsafe extern "C" fn(*mut Buffer) -> i32,
    pub build_id: String,
    pub protocols: Vec<&'static str>,
    // 作业库必须与 Core 共用本次已经校验并初始化的 SQLite 实例。
    pub(super) sqlite_module: Option<usize>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) h5_library: Option<(std::path::PathBuf, String)>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) validated_bundle: Option<serde_json::Value>,
    #[cfg(any(
        all(target_os = "linux", target_env = "gnu"),
        all(target_os = "android", target_arch = "aarch64")
    ))]
    _libraries: native::LoadSession,
    #[cfg(any(target_os = "android", all(test, target_os = "linux")))]
    pub(super) apk_artifact: Option<(usize, String)>,
}
struct Lease<'a> {
    api: &'a Api,
    buffer: Buffer,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.api.free)(&mut self.buffer);
        }
    }
}
impl Api {
    pub fn take(&self, buffer: Buffer, limit: usize) -> Result<Vec<u8>> {
        let lease = Lease { api: self, buffer };
        need(
            lease.buffer.len <= limit as u64
                && (lease.buffer.len == 0 || !lease.buffer.data.is_null()),
            "CORE_CONTRACT_VIOLATION",
        )?;
        if lease.buffer.len == 0 {
            return Ok(Vec::new());
        }
        Ok(
            unsafe { std::slice::from_raw_parts(lease.buffer.data, lease.buffer.len as usize) }
                .to_vec(),
        )
    }
    pub fn checked(&self, status: i32, error: Buffer) -> Result<()> {
        let data = self.take(error, 2097152)?;
        if status == 0 {
            return Ok(());
        }
        let fallback = match status {
            1 => "INVALID_ARGUMENT",
            2 => "VERSION_MISMATCH",
            3 => "INVALID_HANDLE",
            4 => "QUEUE_FULL",
            5 => "NOT_READY",
            6 => "BUSY",
            7 => "LIMIT_EXCEEDED",
            _ => "CORE_ABI",
        };
        let parsed = parse(&data, 2097152).ok();
        let detail = parsed
            .as_ref()
            .and_then(|value| value["code"].as_str())
            .unwrap_or(fallback);
        Err(Fault::new(detail))
    }
    #[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
    pub fn load(directory: &Path) -> Result<Arc<Self>> {
        Self::load_platform(directory)
    }

    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    pub fn load_installed() -> Result<Arc<Self>> {
        // APK 进程只有一个已验证的组件代次。序列化初始化，之后的工程会话复用 SQLite。
        static INSTALLED: std::sync::Mutex<Option<Arc<Api>>> = std::sync::Mutex::new(None);
        let mut installed = INSTALLED
            .lock()
            .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
        if let Some(api) = installed.as_ref() {
            return Ok(api.clone());
        }
        let api = Self::load_platform(&native::installed_directory()?)?;
        *installed = Some(api.clone());
        Ok(api)
    }

    #[cfg(any(
        windows,
        all(target_os = "linux", target_env = "gnu"),
        all(target_os = "android", target_arch = "aarch64")
    ))]
    fn load_platform(directory: &Path) -> Result<Arc<Self>> {
        use super::native_module::{CORE, LINK_SUFFIX, Library, PLATFORM, SQLITE, TARGET};
        use std::collections::HashMap;
        #[cfg(not(target_os = "android"))]
        use std::io::Read;
        need(
            TARGET != "unsupported" && directory.is_dir(),
            "LIBRARY_NOT_FOUND",
        )?;
        #[cfg(not(target_os = "android"))]
        need(
            directory.is_absolute() && super::store_io::safe_ancestors(&directory),
            "LIBRARY_INVALID",
        )?;
        #[cfg(windows)]
        let directory = fs::canonicalize(directory).map_err(|_| Fault::new("LIBRARY_NOT_FOUND"))?;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let directory = directory.to_owned();
        #[cfg(not(target_os = "android"))]
        let read_manifest = |name: &str| -> Result<serde_json::Value> {
            let file = super::store_io::open_read_bound(&directory.join(name))?;
            let mut data = Vec::new();
            file.take(65537)
                .read_to_end(&mut data)
                .map_err(|_| Fault::new("LIBRARY_INVALID"))?;
            parse(&data, 65536)
        };
        #[cfg(not(target_os = "android"))]
        let manifest = read_manifest("core-artifact.json")?;
        #[cfg(target_os = "android")]
        let (bundle, manifest) = {
            let bundle = parse(crate::android_entry::bundle_bytes()?, 65536)?;
            let descriptor = android_descriptor(&bundle)?;
            (Some(bundle), descriptor)
        };
        need(
            manifest["abi"] == "1.0" && manifest["target"] == TARGET,
            "LIBRARY_INVALID",
        )?;
        let list = manifest["files"]
            .as_array()
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        need(!list.is_empty() && list.len() <= 32, "LIBRARY_INVALID")?;
        let normalize = |name: &str| {
            if cfg!(windows) {
                name.to_ascii_lowercase()
            } else {
                name.to_owned()
            }
        };
        let mut listed = HashMap::new();
        #[cfg(windows)]
        let mut windows_leases = Vec::new();
        for item in list {
            let name = item["name"]
                .as_str()
                .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
            let digest = item["sha256"]
                .as_str()
                .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
            need(
                name.ends_with(LINK_SUFFIX)
                    && !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-+".contains(&b))
                    && listed.insert(normalize(name), digest).is_none(),
                "LIBRARY_INVALID",
            )?;
            let library = Library::verify(&directory.join(name), digest)?;
            // Windows 依赖按组件目录搜索，校验后的整个 DLL 集合保持只读租约直至完成装载。
            #[cfg(windows)]
            windows_leases.push(library);
            #[cfg(any(target_os = "linux", target_os = "android"))]
            drop(library);
        }
        let entry = manifest["entryLibrary"].as_str().unwrap_or(CORE);
        need(
            (if TARGET == "windows-x86_64" {
                entry.starts_with("ggcore")
            } else {
                entry == CORE
            }) && listed.contains_key(&normalize(entry)),
            "LIBRARY_INVALID",
        )?;
        #[cfg(not(target_os = "android"))]
        for entry in fs::read_dir(&directory).map_err(|_| Fault::new("LIBRARY_INVALID"))? {
            let name = normalize(
                &entry
                    .map_err(|_| Fault::new("LIBRARY_INVALID"))?
                    .file_name()
                    .to_string_lossy(),
            );
            if name.ends_with(LINK_SUFFIX) {
                need(listed.contains_key(&name), "LIBRARY_INVALID")?;
            }
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let mut candidate = native::LoadSession::new();
        #[cfg(target_os = "android")]
        {
            // r27d arm64 的 C++ 运行库由同一签名安装包交付。先核对精确内容和映射对象，再装入依赖它的三库。
            let path = directory.join("libc++_shared.so");
            let library = Library::verify(
                &path,
                "d523468d62d9b603cb3354294d70d4b2feabf2c3f1e43b0c96c9aabf32813708",
            )?;
            candidate.load(&path, &library)?;
        }
        #[allow(unused_mut)]
        let mut load = |name: &str| -> Result<usize> {
            let digest = listed
                .get(&normalize(name))
                .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
            let path = directory.join(name);
            let library = Library::verify(&path, digest)?;
            #[cfg(windows)]
            return native::load(&path, &library);
            #[cfg(target_os = "linux")]
            return candidate.load(&library);
            #[cfg(target_os = "android")]
            return candidate.load(&path, &library);
        };
        let build_id = manifest["buildId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?
            .to_owned();
        #[cfg(not(target_os = "android"))]
        let bundle = match fs::symlink_metadata(directory.join("native-runtime-bundle.json")) {
            Ok(_) => Some(read_manifest("native-runtime-bundle.json")?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(Fault::new("LIBRARY_INVALID")),
        };
        // 新桌面目标只接受当前原生组件合同，旧直装入口仅由 Windows x64 保留。
        need(
            TARGET == "windows-x86_64" || bundle.is_some(),
            "LIBRARY_INVALID",
        )?;
        let mut protocols = vec!["1.0"];
        if let Some(bundle) = &bundle {
            super::wire::shape(
                bundle,
                &[
                    "manifestVersion",
                    "buildId",
                    "platform",
                    "libraries",
                    "sqlite",
                    "coreProtocolManifest",
                ],
            )?;
            need(
                bundle["manifestVersion"] == "gg-native-runtime-bundle-2"
                    && bundle["buildId"] == build_id
                    && bundle["platform"] == PLATFORM,
                "LIBRARY_INVALID",
            )?;
            let libraries = bundle["libraries"]
                .as_array()
                .filter(|a| a.len() == 3)
                .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
            let mut ids = std::collections::HashSet::new();
            for library in libraries {
                super::wire::shape(
                    library,
                    &["id", "relativeFile", "sha256", "bytes", "dependencies"],
                )?;
                let id = library["id"]
                    .as_str()
                    .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
                need(
                    ["CORE", "ARTIFACT", "SQLITE"].contains(&id) && ids.insert(id),
                    "LIBRARY_INVALID",
                )?;
                let name = library["relativeFile"]
                    .as_str()
                    .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
                let item = list
                    .iter()
                    .find(|i| i["name"] == name)
                    .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
                need(
                    library["sha256"]
                        == format!("sha256:{}", item["sha256"].as_str().unwrap_or(""))
                        && super::wire::u64_string(&library["bytes"])?
                            == fs::metadata(directory.join(name))
                                .map_err(|_| Fault::new("LIBRARY_INVALID"))?
                                .len(),
                    "LIBRARY_INVALID",
                )?;
                need(
                    library["dependencies"]
                        == if id == "SQLITE" {
                            serde_json::json!([])
                        } else {
                            serde_json::json!(["SQLITE"])
                        },
                    "LIBRARY_INVALID",
                )?;
                if id == "CORE" {
                    need(name == entry, "LIBRARY_INVALID")?;
                }
                if id == "ARTIFACT" {
                    let valid_name = if TARGET == "windows-x86_64" {
                        true
                    } else if cfg!(windows) {
                        name == "ggartifact.dll"
                    } else {
                        name == "libggartifact.so"
                    };
                    need(
                        manifest["artifactLibrary"] == name && valid_name,
                        "LIBRARY_INVALID",
                    )?;
                }
                if id == "SQLITE" {
                    need(name == SQLITE, "SQLITE_RUNTIME_INVALID")?;
                }
            }
            let declaration = &bundle["coreProtocolManifest"];
            super::wire::shape(
                declaration,
                &[
                    "manifestVersion",
                    "coreAbi",
                    "coreLibrarySha256",
                    "sourceRevision",
                    "declarationKind",
                    "coreProtocols",
                    "requestContracts",
                ],
            )?;
            let core = libraries.iter().find(|l| l["id"] == "CORE").unwrap();
            need(
                declaration["manifestVersion"] == 1
                    && declaration["coreAbi"] == "1.0"
                    && declaration["declarationKind"] == "build_declaration"
                    && declaration["coreLibrarySha256"] == core["sha256"]
                    && declaration["sourceRevision"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 256),
                "LIBRARY_INVALID",
            )?;
            need(
                declaration["coreProtocols"] == serde_json::json!(["1.0"])
                    || declaration["coreProtocols"] == serde_json::json!(["1.0", "1.1"]),
                "LIBRARY_INVALID",
            )?;
            let contracts = declaration["requestContracts"]
                .as_array()
                .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
            let expected = [
                (
                    "1.0",
                    include_bytes!("../../../native/core/schema/messages.schema.json").as_slice(),
                ),
                (
                    "1.1",
                    include_bytes!("../../../native/core/schema/messages_v1_1.schema.json")
                        .as_slice(),
                ),
            ];
            need(
                contracts.len() == declaration["coreProtocols"].as_array().unwrap().len(),
                "LIBRARY_INVALID",
            )?;
            for (index, contract) in contracts.iter().enumerate() {
                super::wire::shape(contract, &["protocolVersion", "requestSchemaSha256"])?;
                need(
                    contract["protocolVersion"] == expected[index].0
                        && contract["requestSchemaSha256"]
                            == format!("sha256:{:x}", Sha256::digest(expected[index].1)),
                    "LIBRARY_INVALID",
                )?;
            }
            protocols = if contracts.len() == 2 {
                vec!["1.0", "1.1"]
            } else {
                vec!["1.0"]
            };
        }
        let sqlite_module = if !manifest["sqliteRuntime"].is_null() {
            let sqlite = &manifest["sqliteRuntime"];
            need(
                sqlite["name"] == SQLITE
                    && sqlite["version"] == "3.54.1"
                    && listed.contains_key(SQLITE),
                "SQLITE_RUNTIME_INVALID",
            )?;
            #[cfg(windows)]
            let initialize_provider =
                native::already_loaded(SQLITE, &directory.join(SQLITE))?.is_none();
            #[cfg(any(target_os = "linux", target_os = "android"))]
            let initialize_provider = true;
            let module = load(SQLITE)?;
            let version = unsafe { native::symbol(module, b"sqlite3_libversion_number\0") };
            let option = unsafe { native::symbol(module, b"sqlite3_compileoption_used\0") };
            need(
                !version.is_null() && !option.is_null(),
                "SQLITE_RUNTIME_INVALID",
            )?;
            let version: unsafe extern "C" fn() -> i32 = unsafe { std::mem::transmute(version) };
            let option: unsafe extern "C" fn(*const std::ffi::c_char) -> i32 =
                unsafe { std::mem::transmute(option) };
            need(unsafe { version() } == 3054001, "SQLITE_RUNTIME_INVALID")?;
            for flag in [
                b"THREADSAFE=1\0".as_slice(),
                b"OMIT_LOAD_EXTENSION\0".as_slice(),
                b"DQS=0\0".as_slice(),
            ] {
                need(
                    unsafe { option(flag.as_ptr().cast()) } != 0,
                    "SQLITE_RUNTIME_INVALID",
                )?;
            }
            if let Some(bundle) = &bundle {
                let sqlite = &bundle["sqlite"];
                super::wire::shape(
                    sqlite,
                    &[
                        "version",
                        "sourceId",
                        "compileOptionsHash",
                        "providerTarget",
                        "providerInstancePolicy",
                        "wasmLinked",
                    ],
                )?;
                let source = unsafe { native::symbol(module, b"sqlite3_sourceid\0") };
                need(!source.is_null(), "SQLITE_RUNTIME_INVALID")?;
                let source: unsafe extern "C" fn() -> *const std::ffi::c_char =
                    unsafe { std::mem::transmute(source) };
                let source = unsafe { source() };
                need(!source.is_null(), "SQLITE_RUNTIME_INVALID")?;
                let source = unsafe { std::ffi::CStr::from_ptr(source) }
                    .to_str()
                    .map_err(|_| Fault::new("SQLITE_RUNTIME_INVALID"))?;
                need(
                    sqlite["version"] == "3.54.1"
                        && sqlite["sourceId"] == source
                        && sqlite["providerTarget"] == "gg_sqlite"
                        && sqlite["providerInstancePolicy"] == "one_per_process_linker_namespace"
                        && sqlite["wasmLinked"] == false
                        && sqlite["compileOptionsHash"]
                            == format!(
                                "sha256:{:x}",
                                Sha256::digest(
                                    b"[\"DQS=0\",\"OMIT_LOAD_EXTENSION\",\"THREADSAFE=1\"]"
                                )
                            ),
                    "SQLITE_RUNTIME_INVALID",
                )?;
            }
            if initialize_provider {
                let configure = unsafe { native::symbol(module, b"sqlite3_config\0") };
                let initialize = unsafe { native::symbol(module, b"sqlite3_initialize\0") };
                need(
                    !configure.is_null() && !initialize.is_null(),
                    "SQLITE_RUNTIME_INVALID",
                )?;
                let configure: unsafe extern "C" fn(i32, ...) -> i32 =
                    unsafe { std::mem::transmute(configure) };
                let initialize: unsafe extern "C" fn() -> i32 =
                    unsafe { std::mem::transmute(initialize) };
                // 在任何Core/Artifact连接打开前配置一次；模块终生驻留且不调用shutdown。
                need(
                    unsafe { configure(3) } == 0 && unsafe { initialize() } == 0,
                    "SQLITE_RUNTIME_INVALID",
                )?;
            }
            Some(module)
        } else {
            None
        };
        need(
            bundle.is_none() || sqlite_module.is_some(),
            "SQLITE_RUNTIME_INVALID",
        )?;
        let module = load(entry)?;
        #[cfg(any(target_os = "android", all(test, target_os = "linux")))]
        let mut artifact_handle: Option<(usize, String)> = None;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let sqlite = sqlite_module.ok_or_else(|| Fault::new("SQLITE_RUNTIME_INVALID"))?;
            native::verify_sqlite_binding(module, sqlite, b"gg_sqlite_provider_identity\0")?;
            // 提前绑定同一运行包的 Artifact；桥重用此句柄而不会每次请求都创建映像。
            let artifact = load("libggartifact.so")?;
            native::verify_sqlite_binding(artifact, sqlite, b"gga_sqlite_provider_identity\0")?;
            #[cfg(any(target_os = "android", all(test, target_os = "linux")))]
            {
                let digest = listed.get(&normalize("libggartifact.so")).ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
                artifact_handle = Some((artifact, (*digest).to_owned()));
            }
        }
        macro_rules! symbol {
            ($name:literal,$ty:ty) => {{
                let address = unsafe { native::symbol(module, concat!($name, "\0").as_bytes()) };
                need(!address.is_null(), "LIBRARY_INVALID")?;
                unsafe { std::mem::transmute::<*mut std::ffi::c_void, $ty>(address) }
            }};
        }
        let api = Self {
            version: symbol!("gg_abi_version", unsafe extern "C" fn() -> u32),
            create: symbol!(
                "gg_core_create",
                unsafe extern "C" fn(*const Config, *mut u64, *mut Buffer) -> i32
            ),
            submit: symbol!(
                "gg_submit",
                unsafe extern "C" fn(u64, Bytes, *mut u64, *mut Buffer) -> i32
            ),
            upload_write: symbol!(
                "gg_upload_write",
                unsafe extern "C" fn(u64, Bytes, u64, Bytes, *mut u64, *mut Buffer) -> i32
            ),
            #[cfg(target_os="android")]
            blob_read: symbol!(
                "gg_blob_read",
                unsafe extern "C" fn(u64, Bytes, u64, u32, *mut u64, *mut Buffer) -> i32
            ),
            poll: symbol!(
                "gg_task_poll",
                unsafe extern "C" fn(u64, u64, *mut Buffer, *mut Buffer) -> i32
            ),
            result: symbol!(
                "gg_task_take_result",
                unsafe extern "C" fn(u64, u64, *mut Buffer, *mut Buffer, *mut Buffer) -> i32
            ),
            cancel: symbol!(
                "gg_task_cancel",
                unsafe extern "C" fn(u64, u64, *mut Buffer) -> i32
            ),
            release: symbol!(
                "gg_task_release",
                unsafe extern "C" fn(u64, u64, *mut Buffer) -> i32
            ),
            destroy: symbol!(
                "gg_core_destroy",
                unsafe extern "C" fn(u64, *mut Buffer) -> i32
            ),
            free: symbol!(
                "gg_buffer_release",
                unsafe extern "C" fn(*mut Buffer) -> i32
            ),
            build_id,
            protocols,
            sqlite_module,
            #[cfg(all(windows, target_arch = "x86_64"))]
            h5_library: listed
                .get("ggartifact.dll")
                .map(|hash| (directory.join("ggartifact.dll"), (*hash).to_owned())),
            #[cfg(all(windows, target_arch = "x86_64"))]
            validated_bundle: bundle,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            _libraries: candidate,
            #[cfg(any(target_os = "android", all(test, target_os = "linux")))]
            // APK 私有桥复用同一进程内已装载的 Artifact 模块句柄及其安装摘要。
            apk_artifact: artifact_handle.clone(),
        };
        need(unsafe { (api.version)() } == 0x10000, "VERSION_MISMATCH")?;
        Ok(Arc::new(api))
    }
    #[cfg(not(any(
        windows,
        all(target_os = "linux", target_env = "gnu"),
        all(target_os = "android", target_arch = "aarch64")
    )))]
    pub fn load(_: &Path) -> Result<Arc<Self>> {
        Err(Fault::new("UNSUPPORTED"))
    }
}

#[cfg(all(target_os = "android", target_arch = "aarch64"))]
fn android_descriptor(bundle: &serde_json::Value) -> Result<serde_json::Value> {
    use super::native_module::{CORE, PLATFORM, SQLITE, TARGET};
    use serde_json::{Value, json};

    // Android 仅接收签名 APK 资产内的 CMake 清单。投影是进程内的数据适配，复用共同校验及 ABI。
    need(
        bundle["manifestVersion"] == "gg-native-runtime-bundle-2" && bundle["platform"] == PLATFORM,
        "LIBRARY_INVALID",
    )?;
    let build = bundle["buildId"]
        .as_str()
        .and_then(|id| id.strip_prefix("gg-native-"))
        .filter(|id| {
            id.len() == 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
    let libraries = bundle["libraries"]
        .as_array()
        .filter(|libraries| libraries.len() == 3)
        .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
    let mut files = Vec::<Value>::with_capacity(3);
    for (id, name) in [
        ("CORE", CORE),
        ("ARTIFACT", "libggartifact.so"),
        ("SQLITE", SQLITE),
    ] {
        let item = libraries
            .iter()
            .find(|item| item["id"] == id && item["relativeFile"] == name)
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        let hash = item["sha256"]
            .as_str()
            .and_then(|hash| hash.strip_prefix("sha256:"))
            .ok_or_else(|| Fault::new("LIBRARY_INVALID"))?;
        files.push(json!({"name": name, "sha256": hash}));
    }
    Ok(json!({
        "abi": "1.0",
        "target": TARGET,
        "buildId": format!("gg-native-{build}"),
        "entryLibrary": CORE,
        "artifactLibrary": "libggartifact.so",
        "files": files,
        "sqliteRuntime": {"name": SQLITE, "version": bundle["sqlite"]["version"]},
    }))
}
