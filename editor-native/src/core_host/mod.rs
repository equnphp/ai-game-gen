mod ffi;
#[cfg(all(windows, target_arch = "x86_64"))]
pub mod h5_bridge;
// APK 主视口首片的私有绑定与提交：Windows x64 与 Android arm64 共用，各自取宿主已装载的 Artifact 模块。
#[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "android", target_arch = "aarch64"), all(test, target_os = "linux")))]
pub mod apk_bridge;
mod native_module;
mod store_io;
pub(crate) mod wire;

use ffi::{Api, Buffer, Config, bytes};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const ABI_V1: u32 = 0x10000;
const REQUEST_LIMIT: usize = 2 * 1024 * 1024;
const RESULT_LIMIT: usize = 8 * 1024 * 1024;
const UPLOAD_BLOCK_LIMIT: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub const TARGET: &str = native_module::TARGET;

/// 只读打开经调用方选择的绝对本机文件，返回绑定到该对象的句柄。
pub fn open_selected_file(path: &Path) -> Result<std::fs::File, String> {
    use std::path::Component;
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err("PATH_UNSAFE".into());
    }
    #[cfg(windows)]
    {
        use std::{os::windows::ffi::OsStrExt, path::Prefix};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let letter = match path.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
                _ => return Err("PATH_UNSAFE".into()),
            },
            _ => return Err("PATH_UNSAFE".into()),
        };
        let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // 排除 UNC、映射网络驱动器、设备路径以及 NTFS 命名数据流。
        if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 5 | 6)
            || path.components().skip(2).any(|part| match part {
                Component::Normal(name) => name
                    .encode_wide()
                    .any(|unit| unit == 0 || unit == b':' as u16),
                _ => true,
            })
        {
            return Err("PATH_UNSAFE".into());
        }
    }
    let file = store_io::open_read_bound(path).map_err(|fault| fault.0)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // 从实际文件句柄复核，避免把校验路径与已打开的重解析点混用。
        let metadata = file.metadata().map_err(|_| "FILE_UNAVAILABLE")?;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("PATH_UNSAFE".into());
        }
    }
    Ok(file)
}

struct Pending {
    handle: u64,
    input: PendingInput,
}

enum PendingInput {
    #[cfg(target_os="android")]
    Blob { hash: String, offset: u64, length: u32, eof: bool },
    Message {
        protocol: &'static str,
        request_id: String,
        op: String,
        bytes: Vec<u8>,
    },
    Upload {
        upload_id: String,
        offset: u64,
        bytes: Vec<u8>,
    },
}

impl Pending {
    fn wait_error(&self) -> String {
        match &self.input {
            #[cfg(target_os="android")]
            PendingInput::Blob { offset,.. } => format!("CORE_RESULT_PENDING (blob@{offset})"),
            PendingInput::Message { request_id, .. } => {
                format!("CORE_RESULT_PENDING ({request_id})")
            }
            PendingInput::Upload {
                upload_id, offset, ..
            } => {
                format!("CORE_RESULT_PENDING ({upload_id}@{offset})")
            }
        }
    }
}

/// 单一调用方持有本机 Core 会话。JSON 请求沿用冻结的 Core wire；原生错误回执原样返回。
pub struct CoreHost {
    api: Arc<Api>,
    handle: u64,
    pending: Option<Pending>,
    project_id: Option<String>,
    project_protocol: &'static str,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl CoreHost {
    pub fn native_bundle(&self) -> Option<&Value> {
        self.api.validated_bundle.as_ref()
    }
}

/// 安装清单和固定作业回执与 Core 消息使用相同的重复键和字节上限检查。
pub(crate) fn parse_bound_json(data: &[u8], limit: usize) -> Result<Value, String> {
    wire::parse(data, limit).map_err(|fault| fault.0)
}

#[derive(Clone)]
pub(crate) struct SqliteProvider(Arc<Api>);

impl SqliteProvider {
    // 仅向设备作业库提供已绑定实例内的 SQLite 符号，不进行动态路径或名称搜索。
    pub(crate) fn symbol(&self, name: &'static [u8]) -> Result<*mut std::ffi::c_void, String> {
        if std::ffi::CStr::from_bytes_with_nul(name).is_err() || !name.starts_with(b"sqlite3_") {
            return Err("SQLITE_RUNTIME_INVALID".into());
        }
        #[cfg(any(
            windows,
            all(target_os = "linux", target_env = "gnu"),
            all(target_os = "android", target_arch = "aarch64")
        ))]
        {
            let module = self.0.sqlite_module.ok_or("SQLITE_RUNTIME_INVALID")?;
            let address = unsafe { native_module::symbol(module, name) };
            if !address.is_null() {
                return Ok(address);
            }
        }
        Err("SQLITE_RUNTIME_INVALID".into())
    }
}

/// 装载随编辑器安装的私有组装器模块：先核文件原字节摘要，再按平台装载器映射并核对 ABI 锚点。
/// 返回的对象存活期间模块保持加载；调用方不得在它析构后继续使用入口。
#[cfg(all(target_os = "android", target_arch = "aarch64"))]
pub(crate) fn load_assembler(path: &Path, sha256_hex: &str) -> Result<native_module::ExtraModule, String> {
    eprintln!("native-module: load assembler {} sha256={}", path.display(), sha256_hex);
    let library = native_module::Library::verify(path, sha256_hex).map_err(|e| {
        eprintln!("native-module: assembler verify failed: {}", e.0);
        e.0
    })?;
    native_module::ExtraModule::load(path, &library).map_err(|e| {
        eprintln!("native-module: assembler load failed: {}", e.0);
        e.0
    })
}

impl CoreHost {
    pub(crate) fn sqlite_provider(&self) -> Result<SqliteProvider, String> {
        self.api.sqlite_module.ok_or("SQLITE_RUNTIME_INVALID")?;
        Ok(SqliteProvider(self.api.clone()))
    }
}

impl CoreHost {
    pub fn open(bundle_dir: &Path, projects_root: &Path) -> Result<Self, String> {
        #[cfg(all(target_os = "android", target_arch = "aarch64"))]
        {
            let _ = bundle_dir;
            Self::open_installed(projects_root)
        }
        #[cfg(not(all(target_os = "android", target_arch = "aarch64")))]
        {
            let bundle = std::path::absolute(bundle_dir).map_err(|error| error.to_string())?;
            let api = Api::load(&bundle).map_err(|fault| fault.0)?;
            Self::create(api, projects_root)
        }
    }

    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    pub fn open_installed(projects_root: &Path) -> Result<Self, String> {
        let api = Api::load_installed().map_err(|fault| fault.0)?;
        Self::create(api, projects_root)
    }

    /// 复用已装载的组件，创建独立 Core 句柄。调用方可在该句柄打开只读工程并及时关闭。
    pub fn sibling(&self, projects_root: &Path) -> Result<CoreHost, String> {
        Self::create(self.api.clone(), projects_root)
    }

    fn create(api: Arc<Api>, projects_root: &Path) -> Result<Self, String> {
        let root = std::path::absolute(projects_root).map_err(|error| error.to_string())?;
        let root = root.to_str().ok_or("PROJECT_ROOT_INVALID")?;
        let config = Config {
            size: std::mem::size_of::<Config>() as u32,
            abi: ABI_V1,
            root: bytes(root.as_bytes()),
            flags: 0,
            reserved: 0,
        };
        let mut handle = 0;
        let mut error = Buffer::default();
        let status = unsafe { (api.create)(&config, &mut handle, &mut error) };
        api.checked(status, error).map_err(|fault| fault.0)?;
        if handle == 0 {
            return Err("CORE_CONTRACT_VIOLATION".into());
        }
        let mut host = Self {
            api,
            handle,
            pending: None,
            project_id: None,
            project_protocol: "1.0",
        };
        let capabilities = host.call("core.capabilities", json!({}))?;
        if capabilities["ok"] != true || capabilities["data"]["capabilities"]["localCore"] != true {
            return Err("CORE_CAPABILITIES_UNAVAILABLE".into());
        }
        Ok(host)
    }

    pub fn build_id(&self) -> &str {
        &self.api.build_id
    }

    pub fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        let mut request =
            json!({"protocolVersion":"1.0","requestId":wire::id(),"op":op,"params":params});
        if let Some(project) = self
            .project_id
            .as_ref()
            .filter(|_| !matches!(op, "core.capabilities" | "project.create" | "project.open"))
        {
            request["projectId"] = json!(project);
        }
        self.request(&request)
    }

    pub fn request(&mut self, request: &Value) -> Result<Value, String> {
        let op = request["op"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("INVALID_MESSAGE")?;
        let request_id = request["requestId"]
            .as_str()
            .filter(|s| wire::uuid(s))
            .ok_or("INVALID_MESSAGE")?;
        let protocol = request["protocolVersion"]
            .as_str()
            .ok_or("INVALID_MESSAGE")?;
        let protocol = self
            .api
            .protocols
            .iter()
            .copied()
            .find(|value| *value == protocol)
            .ok_or("UNSUPPORTED_PROTOCOL")?;
        let encoded = serde_json::to_vec(request).map_err(|_| "INVALID_MESSAGE")?;
        wire::parse(&encoded, REQUEST_LIMIT).map_err(|fault| fault.0)?;
        if let Some(pending) = &self.pending {
            // 同一请求超时后继续观察原任务；任何其他请求都不能绕过未确认的结果。
            match &pending.input {
                PendingInput::Message { bytes, .. } if *bytes == encoded => {}
                PendingInput::Message { .. } => return Err("CORE_OTHER_TASK_PENDING".into()),
                _ => return Err("CORE_OTHER_TASK_PENDING".into()),
            }
        } else {
            let mut task = 0;
            let mut error = Buffer::default();
            let status =
                unsafe { (self.api.submit)(self.handle, bytes(&encoded), &mut task, &mut error) };
            self.api.checked(status, error).map_err(|fault| fault.0)?;
            if task == 0 {
                return Err("CORE_CONTRACT_VIOLATION".into());
            }
            self.pending = Some(Pending {
                handle: task,
                input: PendingInput::Message {
                    protocol,
                    request_id: request_id.into(),
                    op: op.into(),
                    bytes: encoded,
                },
            });
        }
        self.finish_pending(Instant::now() + REQUEST_TIMEOUT)
    }

    /// 写入一个暂存上传块，成功返回原生 `data` 对象中的十进制字符串 `nextOffset`。
    /// 结果待确认时使用相同上传 ID、偏移和字节重查该任务。
    pub fn upload_write(
        &mut self,
        upload_id: &str,
        offset: u64,
        block: &[u8],
    ) -> Result<Value, String> {
        if !wire::uuid(upload_id) {
            return Err("INVALID_MESSAGE".into());
        }
        if block.len() > UPLOAD_BLOCK_LIMIT {
            return Err("LIMIT_EXCEEDED".into());
        }
        if block.is_empty() {
            return Err("RANGE_ERROR".into());
        }
        let next = offset
            .checked_add(block.len() as u64)
            .ok_or("RANGE_ERROR")?
            .to_string();
        if let Some(pending) = &self.pending {
            match &pending.input {
                PendingInput::Upload {
                    upload_id: id,
                    offset: at,
                    bytes,
                } if id.as_str() == upload_id && *at == offset && bytes.as_slice() == block => {}
                _ => return Err("CORE_OTHER_TASK_PENDING".into()),
            }
        } else {
            let input = PendingInput::Upload {
                upload_id: upload_id.to_owned(),
                offset,
                bytes: block.to_vec(),
            };
            let mut task = 0;
            let mut error = Buffer::default();
            let status = unsafe {
                (self.api.upload_write)(
                    self.handle,
                    bytes(upload_id.as_bytes()),
                    offset,
                    bytes(block),
                    &mut task,
                    &mut error,
                )
            };
            self.api.checked(status, error).map_err(|fault| fault.0)?;
            if task == 0 {
                return Err("CORE_CONTRACT_VIOLATION".into());
            }
            self.pending = Some(Pending {
                handle: task,
                input,
            });
        }
        let reply = self.finish_pending(Instant::now() + REQUEST_TIMEOUT)?;
        if reply["ok"] == false {
            return Err(reply["error"]["code"]
                .as_str()
                .ok_or("CORE_CONTRACT_VIOLATION")?
                .to_owned());
        }
        let data = &reply["data"];
        if !data.as_object().is_some_and(|fields| fields.len() == 1)
            || data["nextOffset"].as_str() != Some(next.as_str())
        {
            return Err("CORE_CONTRACT_VIOLATION".into());
        }
        Ok(data.clone())
    }

    /// 读块仅接收已由工程资源版本核定的哈希与精确长度，不允许用模型回复拼路径。
    #[cfg(target_os = "android")]
    pub(crate) fn model_blob(&mut self, hash: &str, size: usize) -> Result<Vec<u8>, String> {
        let output=self.blob_chunks(hash,size,4*UPLOAD_BLOCK_LIMIT)?;
        if crate::job_store::digest(&output)!=hash{return Err("HASH_MISMATCH".into())}
        Ok(output)
    }

    /// 角色原件有独立的格式预算。调用方在解码前核对完整原件哈希，避免重复摘要大文件。
    #[cfg(all(target_os = "android", gg_android_fps))]
    pub(crate) fn actor_blob_chunks(&mut self, hash: &str, size: usize, max: usize) -> Result<Vec<u8>, String> {
        if max != 16*UPLOAD_BLOCK_LIMIT && max != 32*UPLOAD_BLOCK_LIMIT {
            return Err("LIMIT_EXCEEDED".into());
        }
        self.blob_chunks(hash,size,max)
    }

    #[cfg(target_os = "android")]
    fn blob_chunks(&mut self, hash: &str, size: usize, max: usize) -> Result<Vec<u8>, String> {
        if !(1..=max).contains(&size) || !hash.strip_prefix("sha256:").is_some_and(|s|
            s.len()==64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) {
            return Err("MODEL_BLOB_IDENTITY".into());
        }
        if self.pending.is_some(){return Err("CORE_OTHER_TASK_PENDING".into())}
        let mut output=Vec::with_capacity(size);
        while output.len()<size {
            let offset=output.len() as u64;
            let length=(size-output.len()).min(UPLOAD_BLOCK_LIMIT) as u32;
            let mut task=0;
            let mut error=Buffer::default();
            // 和上传一样，Core 在入队时复制哈希。任务超时后只轮询原句柄。
            let status=unsafe{(self.api.blob_read)(self.handle,bytes(hash.as_bytes()),offset,length,&mut task,&mut error)};
            self.api.checked(status,error).map_err(|e|e.0)?;
            if task==0{return Err("CORE_CONTRACT_VIOLATION".into())}
            self.pending=Some(Pending{handle:task,input:PendingInput::Blob{
                hash:hash.into(),offset,length,eof:output.len()+length as usize==size
            }});
            let (reply,block)=loop {
                match self.finish_payload(Instant::now()+REQUEST_TIMEOUT) {
                    Err(e) if e.starts_with("CORE_RESULT_PENDING (")=>continue,
                    result=>break result?,
                }
            };
            if reply["ok"]!=true{return Err(reply["error"]["code"].as_str().unwrap_or("MODEL_READ_FAILED").into())}
            output.extend_from_slice(&block);
        }
        Ok(output)
    }

    fn finish_pending(&mut self, deadline: Instant) -> Result<Value, String> {
        self.finish_payload(deadline).map(|(json,_)|json)
    }

    fn finish_payload(&mut self, deadline: Instant) -> Result<(Value,Vec<u8>), String> {
        let pending = self.pending.as_ref().ok_or("INVALID_HANDLE")?;
        let task = pending.handle;
        loop {
            let (mut state, mut error) = (Buffer::default(), Buffer::default());
            let status = unsafe { (self.api.poll)(self.handle, task, &mut state, &mut error) };
            let state = self.api.take(state, REQUEST_LIMIT);
            self.api.checked(status, error).map_err(|fault| fault.0)?;
            let state = wire::parse(&state.map_err(|fault| fault.0)?, REQUEST_LIMIT)
                .map_err(|fault| fault.0)?;
            if matches!(
                state["state"].as_str(),
                Some("SUCCEEDED" | "FAILED" | "CANCELLED")
            ) {
                break;
            }
            if !matches!(
                state["state"].as_str(),
                Some("QUEUED" | "RUNNING" | "COMMITTING")
            ) {
                return Err("CORE_CONTRACT_VIOLATION".into());
            }
            if Instant::now() >= deadline {
                return Err(pending.wait_error());
            }
            thread::sleep(Duration::from_millis(2));
        }
        let (mut output, mut binary, mut error) =
            (Buffer::default(), Buffer::default(), Buffer::default());
        let status =
            unsafe { (self.api.result)(self.handle, task, &mut output, &mut binary, &mut error) };
        let output = self.api.take(output, RESULT_LIMIT);
        // 仅 blob 读任务允许接收非空二进制，每个原生租约恰好归还一次。
        let limit=match &pending.input {
            #[cfg(target_os="android")]
            PendingInput::Blob{length,..}=>*length as usize,
            _=>0,
        };
        let binary = self.api.take(binary, limit);
        let checked = self.api.checked(status, error);
        let mut error = Buffer::default();
        let status = unsafe { (self.api.release)(self.handle, task, &mut error) };
        self.api.checked(status, error).map_err(|fault| fault.0)?;
        let pending = self.pending.take().ok_or("INVALID_HANDLE")?;
        checked.map_err(|fault| fault.0)?;
        let binary=binary.map_err(|fault| fault.0)?;
        let result = wire::parse(&output.map_err(|fault| fault.0)?, RESULT_LIMIT)
            .map_err(|fault| fault.0)?;
        let success = result["ok"].as_bool().ok_or("CORE_CONTRACT_VIOLATION")?;
        match pending.input {
            #[cfg(target_os="android")]
            PendingInput::Blob{hash,offset,length,eof}=>{
                let data=&result["data"];
                if result["requestId"]!="" || (success && (result["op"]!="asset.blob_read"
                    || data["offset"]!=offset.to_string() || data["byteLength"]!=length.to_string()
                    || data["contentHash"]!=hash || data["eof"]!=eof || binary.len()!=length as usize))
                    || (!success && (!binary.is_empty() || result["op"]!="")) {
                    return Err("CORE_CONTRACT_VIOLATION".into());
                }
            }
            PendingInput::Message {
                request_id,
                op,
                protocol,
                ..
            } => {
                if result["requestId"] != request_id || result["op"] != op {
                    return Err("CORE_CONTRACT_VIOLATION".into());
                }
                if success {
                    match op.as_str() {
                        "project.create" | "project.open" => {
                            let id = result["data"]["projectId"]
                                .as_str()
                                .filter(|s| wire::uuid(s))
                                .ok_or("CORE_CONTRACT_VIOLATION")?;
                            self.project_id = Some(id.into());
                            self.project_protocol = protocol;
                        }
                        "project.close" => self.project_id = None,
                        _ => {}
                    }
                }
            }
            PendingInput::Upload { .. } => {
                // 写块以任务句柄关联；SDK 只为成功回执填写操作名，两个分支的请求号均为空。
                let expected_op = if success { "asset.upload_write" } else { "" };
                if result["requestId"] != "" || result["op"] != expected_op {
                    return Err("CORE_CONTRACT_VIOLATION".into());
                }
            }
        }
        Ok((result,binary))
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        if self.handle == 0 {
            return Ok(());
        }
        if self.pending.is_some() {
            self.finish_pending(Instant::now() + Duration::from_millis(500))?;
        }
        if let Some(project) = &self.project_id {
            // 关闭沿用打开工程的协议，格式 2 的读视图不能用旧 1.0 请求释放。
            let close = json!({"protocolVersion":self.project_protocol,"op":"project.close","requestId":wire::id(),"projectId":project,"params":{}});
            let result = self.request(&close)?;
            if result["ok"] != true {
                return Err(result["error"]["code"]
                    .as_str()
                    .unwrap_or("PROJECT_CLOSE_FAILED")
                    .into());
            }
        }
        let mut error = Buffer::default();
        let status = unsafe { (self.api.destroy)(self.handle, &mut error) };
        self.api.checked(status, error).map_err(|fault| fault.0)?;
        self.handle = 0;
        Ok(())
    }
}

#[cfg(all(target_os = "android", target_arch = "aarch64"))]
pub fn installed_directory() -> Result<std::path::PathBuf, String> {
    native_module::installed_directory().map_err(|fault| fault.0)
}

impl Drop for CoreHost {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending {
            let mut error = Buffer::default();
            let status = unsafe { (self.api.cancel)(self.handle, pending.handle, &mut error) };
            let _ = self.api.checked(status, error);
        }
        if self.shutdown().is_err() {
            // Core 销毁失败时工作线程可能仍在运行；映像须留到进程退出。
            std::mem::forget(self.api.clone());
        }
    }
}
