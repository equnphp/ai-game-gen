//! APK 主视口首片只使用当前 Core 宿主绑定的 Artifact 库：私有绑定 `ggapk_bind_v2` 与提交 `ggapk_submit_v1`
//! 保留自己的请求空间，不与 H5 私有方法或旧 compile ABI 混用。模块文件核验与装载沿用 native_module。
use super::{CoreHost, ffi::Api, native_module, wire};
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    path::Path,
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

type Context = *mut c_void;
type Open = unsafe extern "C" fn(*const c_void, u32, *mut Context) -> i32;
type Submit = unsafe extern "C" fn(Context, *const c_void, u32) -> i32;
type Size = unsafe extern "C" fn(Context) -> u32;
type CopyResult = unsafe extern "C" fn(Context, *mut c_void, u32) -> i32;
type Release = unsafe extern "C" fn(Context);
type Cancel = unsafe extern "C" fn(Context) -> i32;

/// 私有 ABI 的字节视图：只在同步回调期间借用，调用方持有原生 context 及其字节。
#[derive(Clone, Copy)]
#[repr(C)]
struct Bytes {
    data: *const u8,
    size: u32,
}
impl Bytes {
    fn view(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            size: bytes.len() as u32,
        }
    }
    unsafe fn checked(&self, limit: usize) -> Option<&[u8]> {
        let size = self.size as usize;
        if self.data.is_null() || !(1..=limit).contains(&size) {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(self.data, size) })
    }
}

type Accept = unsafe extern "C" fn(*mut c_void, Bytes, Bytes, Bytes) -> i32;
// v2：request、png、metadata、settings 四份字节按序同步交给宿主，settings 是同一保留快照的 Settings2 原字节。
type Cook = unsafe extern "C" fn(*mut c_void, Bytes, Bytes, Bytes, Bytes, Accept, *mut c_void) -> i32;
type Bind = unsafe extern "C" fn(Context, *const c_void, u32, *const Broker) -> i32;

/// 与 C 头 `GgapkPngBrokerV2` 相同的 24 字节布局：size 必须等于 sizeof、version 为 2。
#[repr(C)]
struct Broker {
    size: u32,
    version: u32,
    user: *mut c_void,
    cook: Cook,
}
const _: () = assert!(std::mem::size_of::<Broker>() == 24);

/// 一次 PNG 加工的结果：规范描述符原字节、RGBA 像素与加工键预像。
pub struct CookedImage {
    pub descriptor: Vec<u8>,
    pub rgba: Vec<u8>,
    pub preimage: Vec<u8>,
}

type CookHandler = dyn FnMut(&[u8], &[u8], &[u8], &[u8]) -> Result<CookedImage, String>;
struct CookState(Box<CookHandler>, Arc<AtomicBool>);

const MIB: usize = 1024 * 1024;

// C++ 只在编译期间同步调用一次；Rust 失败和 panic 都作为加工失败返回，不跨越结果槽。
unsafe extern "C" fn image_cook(
    user: *mut c_void,
    request: Bytes,
    png: Bytes,
    metadata: Bytes,
    settings: Bytes,
    accept: Accept,
    sink: *mut c_void,
) -> i32 {
    if user.is_null() || sink.is_null() {
        return -1;
    }
    let (Some(request), Some(png), Some(metadata), Some(settings)) = (
        unsafe { request.checked(16 * 1024) },
        unsafe { png.checked(64 * MIB) },
        unsafe { metadata.checked(2 * MIB) },
        unsafe { settings.checked(2 * MIB) },
    ) else {
        return -1;
    };
    // 宿主在解码前后检查取消；解码中途没有额外中断承诺。
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let state = unsafe { &mut *user.cast::<CookState>() };
        if state.1.load(Ordering::Acquire) {
            return Err(());
        }
        let image = (state.0)(request, png, metadata, settings).map_err(|_| ())?;
        if !(1..=4 * MIB).contains(&image.descriptor.len())
            || !(1..=256 * MIB).contains(&image.rgba.len())
            || !(1..=MIB).contains(&image.preimage.len())
        {
            return Err(());
        }
        Ok(unsafe {
            accept(
                sink,
                Bytes::view(&image.descriptor),
                Bytes::view(&image.rgba),
                Bytes::view(&image.preimage),
            )
        })
    }));
    match result {
        Ok(Ok(status)) => status,
        _ => -3,
    }
}

struct Functions {
    _provider: Arc<Api>,
    open: Open,
    submit: Submit,
    size: Size,
    copy: CopyResult,
    release: Release,
    cancel: Cancel,
    close: Release,
    apk_bind: Bind,
}

impl Functions {
    fn load(host: &CoreHost, expected_module: &str) -> Result<Self, String> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        let module = {
            let (file, hash) = host
                .api
                .h5_library
                .as_ref()
                .ok_or("PROFILE_UNAVAILABLE")?;
            if expected_module.strip_prefix("sha256:") != Some(hash.as_str()) {
                return Err("PLAN_STALE".into());
            }
            let lease = native_module::Library::verify(file, hash).map_err(|e| e.0)?;
            match native_module::already_loaded("ggartifact.dll", file).map_err(|e| e.0)? {
                Some(m) => m,
                None => native_module::load(file, &lease).map_err(|e| e.0)?,
            }
        };
        #[cfg(target_os = "linux")]
        let module = {
            let (handle, hash) = host.api.apk_artifact.as_ref().ok_or("PROFILE_UNAVAILABLE")?;
            if expected_module.strip_prefix("sha256:") != Some(hash.as_str()) {
                return Err("PLAN_STALE".into());
            }
            *handle
        };
        #[cfg(all(target_os = "android", target_arch = "aarch64"))]
        let module = {
            // 复用宿主启动时按已核 FD 装载的同一 Artifact 模块；摘要必须与安装清单一致。
            let (handle, hash) = host.api.apk_artifact.as_ref().ok_or("PROFILE_UNAVAILABLE")?;
            if expected_module.strip_prefix("sha256:") != Some(hash.as_str()) {
                return Err("PLAN_STALE".into());
            }
            *handle
        };
        macro_rules! symbol {
            ($name:literal,$ty:ty) => {{
                let p = unsafe { native_module::symbol(module, concat!($name, "\0").as_bytes()) };
                if p.is_null() {
                    return Err("APK_ROUTE_UNAVAILABLE".into());
                }
                unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
            }};
        }
        let version = symbol!("gga_abi_version", unsafe extern "C" fn() -> u32);
        if unsafe { version() } != 0x10000 {
            return Err("PROFILE_UNAVAILABLE".into());
        }
        Ok(Self {
            _provider: host.api.clone(),
            open: symbol!("gga_open", Open),
            submit: symbol!("ggapk_submit_v1", Submit),
            size: symbol!("gga_result_size", Size),
            copy: symbol!("gga_result_copy", CopyResult),
            release: symbol!("gga_result_release", Release),
            cancel: symbol!("gga_cancel", Cancel),
            close: symbol!("gga_close", Release),
            apk_bind: symbol!("ggapk_bind_v2", Bind),
        })
    }
}

#[derive(Clone)]
pub struct Cancellation(Arc<Mutex<Option<(usize, Cancel)>>>, Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.1.store(true, Ordering::Release);
        // 与 Drop 使用同一把锁，跨线程取消绝不访问已关闭的 C++ 上下文。
        let live = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((handle, cancel)) = *live {
            unsafe {
                cancel(handle as Context);
            }
        }
    }
}

pub struct Reply {
    pub bytes: Vec<u8>,
    pub value: Value,
}

/// 一个绑定到固定快照上下文的 APK 私有桥；首次提交前必须先绑定同代安装身份与加工回调。
pub struct ApkBridge {
    functions: Functions,
    context: NonNull<c_void>,
    cancellation: Cancellation,
    cook_handler: Option<Box<CookState>>,
}

impl ApkBridge {
    /// 能力查询只核对同代 DLL 与真实符号，不打开编译上下文。
    pub(crate) fn check_route(host: &CoreHost, expected_module: &str) -> Result<(), String> {
        Functions::load(host, expected_module).map(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        host: &CoreHost,
        expected_module: &str,
        project: &Path,
        private_artifacts: &Path,
        snapshot: &Value,
        consumer: Uuid,
    ) -> Result<Self, String> {
        if !project.is_absolute() || !private_artifacts.is_absolute() {
            return Err("GRANT_INVALID".into());
        }
        let functions = Functions::load(host, expected_module)?;
        let config = json!({"bridgeVersion":"1.0","projectRootUtf8":project.to_str().ok_or("PATH_ENCODING")?,
            "privateArtifactRootUtf8":private_artifacts.to_str().ok_or("PATH_ENCODING")?, "snapshot":snapshot,"consumerId":consumer.to_string()});
        let bytes = serde_json::to_vec(&config).map_err(|e| e.to_string())?;
        if bytes.len() > 2 * MIB {
            return Err("LIMIT_EXCEEDED".into());
        }
        let mut handle = std::ptr::null_mut();
        let status =
            unsafe { (functions.open)(bytes.as_ptr().cast(), bytes.len() as u32, &mut handle) };
        if status != 0 {
            return Err(match status {
                -1 => "INVALID_MESSAGE",
                -4 => "LIMIT_EXCEEDED",
                -5 => "PROFILE_UNAVAILABLE",
                _ => "SNAPSHOT_VALIDATION_FAILED",
            }
            .into());
        }
        let context = NonNull::new(handle).ok_or("ARTIFACT_CONTRACT_VIOLATION")?;
        let cancellation = Cancellation(
            Arc::new(Mutex::new(Some((handle as usize, functions.cancel)))),
            Arc::new(AtomicBool::new(false)),
        );
        Ok(Self {
            functions,
            context,
            cancellation,
            cook_handler: None,
        })
    }

    /// 绑定同代安装身份（八个字段的 JSON 原字节由调用方按合同生成）与 PNG 加工回调；同一上下文只允许一次。
    /// 回调依次收到 request、PNG、metadata 与同一保留快照的 Settings2 原字节；宿主不补造 Settings2。
    pub(crate) fn bind(
        &mut self,
        binding: &Value,
        mut handler: impl FnMut(&[u8], &[u8], &[u8], &[u8], &AtomicBool) -> Result<CookedImage, String>
        + 'static,
    ) -> Result<(), String> {
        if self.cook_handler.is_some() {
            return Err("APK_ROUTE_ALREADY_BOUND".into());
        }
        let payload = serde_json::to_vec(binding).map_err(|_| "INVALID_MESSAGE")?;
        if !(1..=65536).contains(&payload.len()) {
            return Err("LIMIT_EXCEEDED".into());
        }
        let cancelled = self.cancellation.1.clone();
        let flag = cancelled.clone();
        let mut state = Box::new(CookState(
            Box::new(move |request, png, metadata, settings| {
                handler(request, png, metadata, settings, &cancelled)
            }),
            flag,
        ));
        let broker = Broker {
            size: std::mem::size_of::<Broker>() as u32,
            version: 2,
            user: std::ptr::from_mut(state.as_mut()).cast(),
            cook: image_cook,
        };
        let status = unsafe {
            (self.functions.apk_bind)(
                self.context.as_ptr(),
                payload.as_ptr().cast(),
                payload.len() as u32,
                &broker,
            )
        };
        if status != 0 {
            return Err(match status {
                -1 => "INVALID_MESSAGE",
                -4 => "LIMIT_EXCEEDED",
                -7 => "APK_ROUTE_ALREADY_BOUND",
                _ => "APK_ROUTE_BINDING_REJECTED",
            }
            .into());
        }
        // C++ 复制函数表，状态仍由 Rust 持有，直到 ApkBridge::drop 先关闭 context。
        self.cook_handler = Some(state);
        Ok(())
    }

    pub fn cancellation(&self) -> Cancellation {
        self.cancellation.clone()
    }
    /// 阻断项以 error 级诊断随 Plan 返回；调用方据 diagnostics 决定是否允许 execute。
    pub fn prepare(&mut self, id: Uuid, options: &Value) -> Result<Reply, String> {
        self.submit(id, "prepare", options)
    }
    pub fn execute(&mut self, id: Uuid, plan_id: &str, plan_hash: &str) -> Result<Reply, String> {
        self.submit(
            id,
            "execute",
            &json!({"planId":plan_id,"planHash":plan_hash}),
        )
    }
    fn submit(&mut self, id: Uuid, method: &str, params: &Value) -> Result<Reply, String> {
        let message = json!({"protocolVersion":"1.0","method":method,"requestId":id.to_string(),"params":params});
        let input = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
        if input.len() > 2 * MIB {
            return Err("LIMIT_EXCEEDED".into());
        }
        let handle = self.context.as_ptr();
        let status =
            unsafe { (self.functions.submit)(handle, input.as_ptr().cast(), input.len() as u32) };
        if status != 0 {
            return Err(format!("ARTIFACT_SUBMIT_{status}"));
        }
        struct Slot(Context, Release);
        impl Drop for Slot {
            fn drop(&mut self) {
                unsafe { (self.1)(self.0) }
            }
        }
        let _release = Slot(handle, self.functions.release);
        let n = unsafe { (self.functions.size)(handle) };
        if !(1..=8 * MIB).contains(&(n as usize)) {
            return Err("ARTIFACT_CONTRACT_VIOLATION".into());
        }
        let mut bytes = vec![0u8; n as usize];
        if unsafe { (self.functions.copy)(handle, bytes.as_mut_ptr().cast(), n) } != n as i32 {
            return Err("ARTIFACT_CONTRACT_VIOLATION".into());
        }
        let value = wire::parse(&bytes, 8 * MIB).map_err(|e| e.0)?;
        if value["requestId"] != message["requestId"]
            || value["protocolVersion"] != "1.0"
            || !value["ok"].is_boolean()
        {
            return Err("ARTIFACT_CONTRACT_VIOLATION".into());
        }
        // 诊断和原始回复一并交给持久作业；成功时哈希采用实际回复字节。
        Ok(Reply { bytes, value })
    }
}
impl Drop for ApkBridge {
    fn drop(&mut self) {
        let mut live = self
            .cancellation
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *live = None;
        unsafe { (self.functions.close)(self.context.as_ptr()) }
    }
}