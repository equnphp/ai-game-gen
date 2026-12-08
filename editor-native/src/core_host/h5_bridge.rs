//! 只使用当前 Core 宿主绑定的 Artifact 库，H5 私有方法和旧 compile ABI 各自保留自己的请求空间。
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

#[derive(Clone, Copy)]
#[repr(C)]
struct AudioBytes {
    data: *const u8,
    size: u32,
}

impl AudioBytes {
    fn view(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            size: bytes.len() as u32,
        }
    }

    // 私有 ABI 的输入只在同步回调期间借用。调用方持有原生 context 及其字节。
    unsafe fn checked(&self, limit: usize) -> Option<&[u8]> {
        let size = self.size as usize;
        if self.data.is_null() || !(1..=limit).contains(&size) {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(self.data, size) })
    }
}

type AudioAccept = unsafe extern "C" fn(*mut c_void, AudioBytes, AudioBytes, AudioBytes) -> i32;
type AudioCook = unsafe extern "C" fn(
    *mut c_void,
    AudioBytes,
    AudioBytes,
    AudioBytes,
    AudioAccept,
    *mut c_void,
) -> i32;
type AudioBind = unsafe extern "C" fn(Context, *const c_void, u32, *const AudioBroker) -> i32;

#[repr(C)]
struct AudioBroker {
    size: u32,
    version: u32,
    user: *mut c_void,
    cook: AudioCook,
}
const _: () = assert!(std::mem::size_of::<AudioBroker>() == 24);

pub(crate) struct CookedAudio {
    pub descriptor: Vec<u8>,
    pub pcm: Vec<u8>,
    pub preimage: Vec<u8>,
}

type CookHandler = dyn FnMut(&[u8], &[u8], &[u8]) -> Result<CookedAudio, String>;
struct CookState(Box<CookHandler>);

unsafe extern "C" fn audio_cook(
    user: *mut c_void,
    request: AudioBytes,
    wav: AudioBytes,
    metadata: AudioBytes,
    accept: AudioAccept,
    sink: *mut c_void,
) -> i32 {
    if user.is_null() || sink.is_null() {
        return -1;
    }
    const MIB: usize = 1024 * 1024;
    let (Some(request), Some(wav), Some(metadata)) = (
        unsafe { request.checked(16 * 1024) },
        unsafe { wav.checked(64 * MIB) },
        unsafe { metadata.checked(2 * MIB) },
    ) else {
        return -1;
    };
    // Rust 失败和 panic 都作为同步加工失败返回，不能跨越 C++ 结果槽。
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let state = unsafe { &mut *user.cast::<CookState>() };
        let audio = (state.0)(request, wav, metadata).map_err(|_| ())?;
        if !(1..=4 * MIB).contains(&audio.descriptor.len())
            || !(1..=64 * MIB).contains(&audio.pcm.len())
            || !(1..=MIB).contains(&audio.preimage.len())
        {
            return Err(());
        }
        Ok(unsafe {
            accept(
                sink,
                AudioBytes::view(&audio.descriptor),
                AudioBytes::view(&audio.pcm),
                AudioBytes::view(&audio.preimage),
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
    audio_bind: Option<AudioBind>,
}

impl Functions {
    fn load(host: &CoreHost, expected_module: &str) -> Result<Self, String> {
        let (file, hash) = host.api.h5_library.as_ref().ok_or("PROFILE_UNAVAILABLE")?;
        if expected_module.strip_prefix("sha256:") != Some(hash.as_str()) {
            return Err("PLAN_STALE".into());
        }
        let lease = native_module::Library::verify(file, hash).map_err(|e| e.0)?;
        let module = match native_module::already_loaded("ggartifact.dll", file).map_err(|e| e.0)? {
            Some(m) => m,
            None => native_module::load(file, &lease).map_err(|e| e.0)?,
        };
        macro_rules! symbol {
            ($name:literal,$ty:ty) => {{
                let p = unsafe { native_module::symbol(module, concat!($name, "\0").as_bytes()) };
                if p.is_null() {
                    return Err("PROFILE_UNAVAILABLE".into());
                }
                unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
            }};
        }
        let version = symbol!("gga_abi_version", unsafe extern "C" fn() -> u32);
        if unsafe { version() } != 0x10000 {
            return Err("PROFILE_UNAVAILABLE".into());
        }
        let audio_symbol = unsafe { native_module::symbol(module, b"ggh5_webaudio_bind_v1\0") };
        // 旧安装可以没有私有符号，仍由自己的 H5 路线正常使用。
        let audio_bind = NonNull::new(audio_symbol).map(|symbol| unsafe {
            std::mem::transmute::<*mut c_void, AudioBind>(symbol.as_ptr())
        });
        Ok(Self {
            _provider: host.api.clone(),
            open: symbol!("gga_open", Open),
            submit: symbol!("ggh5_submit_v1", Submit),
            size: symbol!("gga_result_size", Size),
            copy: symbol!("gga_result_copy", CopyResult),
            release: symbol!("gga_result_release", Release),
            cancel: symbol!("gga_cancel", Cancel),
            close: symbol!("gga_close", Release),
            audio_bind,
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

pub struct Bridge {
    functions: Functions,
    context: NonNull<c_void>,
    cancellation: Cancellation,
    audio_handler: Option<Box<CookState>>,
}
pub struct Reply {
    pub bytes: Vec<u8>,
    pub value: Value,
}
impl Bridge {
    pub(crate) fn check_route(
        host: &CoreHost,
        expected_module: &str,
        audio: bool,
    ) -> Result<(), String> {
        // 能力查询核对同代 DLL 和真实符号，不打开编译上下文。
        let functions = Functions::load(host, expected_module)?;
        if audio && functions.audio_bind.is_none() {
            return Err("H5_ROUTE_UNAVAILABLE".into());
        }
        Ok(())
    }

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
        if bytes.len() > 2 * 1024 * 1024 {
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
            audio_handler: None,
        })
    }
    pub(crate) fn bind_webaudio(
        &mut self,
        binding: &Value,
        mut handler: impl FnMut(&[u8], &[u8], &[u8], &AtomicBool) -> Result<CookedAudio, String>
        + 'static,
    ) -> Result<(), String> {
        let bind = self.functions.audio_bind.ok_or("PROFILE_UNAVAILABLE")?;
        if self.audio_handler.is_some() {
            return Err("H5_WEBAUDIO_ALREADY_BOUND".into());
        }
        let payload = serde_json::to_vec(binding).map_err(|_| "INVALID_MESSAGE")?;
        if !(1..=65536).contains(&payload.len()) {
            return Err("LIMIT_EXCEEDED".into());
        }
        let cancelled = self.cancellation.1.clone();
        let mut state = Box::new(CookState(Box::new(move |request, wav, metadata| {
            handler(request, wav, metadata, &cancelled)
        })));
        let broker = AudioBroker {
            size: std::mem::size_of::<AudioBroker>() as u32,
            version: 1,
            user: std::ptr::from_mut(state.as_mut()).cast(),
            cook: audio_cook,
        };
        let status = unsafe {
            bind(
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
                -7 => "H5_WEBAUDIO_ALREADY_BOUND",
                _ => "H5_WEBAUDIO_BINDING_REJECTED",
            }
            .into());
        }
        // C++ 复制函数表，状态仍由 Rust 持有，直到 Bridge::drop 先关闭 context。
        self.audio_handler = Some(state);
        Ok(())
    }
    pub fn cancellation(&self) -> Cancellation {
        self.cancellation.clone()
    }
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
        if input.len() > 2 * 1024 * 1024 {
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
        if !(1..=8 * 1024 * 1024).contains(&n) {
            return Err("ARTIFACT_CONTRACT_VIOLATION".into());
        }
        let mut bytes = vec![0u8; n as usize];
        if unsafe { (self.functions.copy)(handle, bytes.as_mut_ptr().cast(), n) } != n as i32 {
            return Err("ARTIFACT_CONTRACT_VIOLATION".into());
        }
        let value = wire::parse(&bytes, 8 * 1024 * 1024).map_err(|e| e.0)?;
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
impl Drop for Bridge {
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
