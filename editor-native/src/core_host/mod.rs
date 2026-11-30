mod ffi;
mod native_module;
mod store_io;
mod wire;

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
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub const TARGET: &str = native_module::TARGET;

struct Pending {
    handle: u64,
    request_id: String,
    op: String,
    bytes: Vec<u8>,
}

/// 单一调用方持有本机 Core 会话。JSON 请求沿用冻结的 Core wire；原生错误回执原样返回。
pub struct CoreHost {
    api: Arc<Api>,
    handle: u64,
    pending: Option<Pending>,
    project_id: Option<String>,
}

impl CoreHost {
    pub fn open(bundle_dir: &Path, projects_root: &Path) -> Result<Self, String> {
        let bundle = std::path::absolute(bundle_dir).map_err(|error| error.to_string())?;
        let root = std::path::absolute(projects_root).map_err(|error| error.to_string())?;
        let root = root.to_str().ok_or("PROJECT_ROOT_INVALID")?;
        let api = Api::load(&bundle).map_err(|fault| fault.0)?;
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
        if !self.api.protocols.contains(&protocol) {
            return Err("UNSUPPORTED_PROTOCOL".into());
        }
        let encoded = serde_json::to_vec(request).map_err(|_| "INVALID_MESSAGE")?;
        wire::parse(&encoded, REQUEST_LIMIT).map_err(|fault| fault.0)?;
        if let Some(pending) = &self.pending {
            // 同一请求超时后继续观察原任务；任何其他请求都不能绕过未确认的结果。
            if pending.bytes != encoded {
                return Err(format!("CORE_RESULT_PENDING ({})", pending.request_id));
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
                request_id: request_id.into(),
                op: op.into(),
                bytes: encoded,
            });
        }
        self.finish_pending(Instant::now() + REQUEST_TIMEOUT)
    }

    fn finish_pending(&mut self, deadline: Instant) -> Result<Value, String> {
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
                return Err(format!("CORE_RESULT_PENDING ({})", pending.request_id));
            }
            thread::sleep(Duration::from_millis(2));
        }
        let (mut output, mut binary, mut error) =
            (Buffer::default(), Buffer::default(), Buffer::default());
        let status =
            unsafe { (self.api.result)(self.handle, task, &mut output, &mut binary, &mut error) };
        let output = self.api.take(output, RESULT_LIMIT);
        // 当前请求接口只消费 Core JSON；也必须把分离的原生二进制租约还给原模块。
        let binary = self.api.take(binary, 0);
        let checked = self.api.checked(status, error);
        let mut error = Buffer::default();
        let status = unsafe { (self.api.release)(self.handle, task, &mut error) };
        self.api.checked(status, error).map_err(|fault| fault.0)?;
        let pending = self.pending.take().ok_or("INVALID_HANDLE")?;
        checked.map_err(|fault| fault.0)?;
        binary.map_err(|fault| fault.0)?;
        let result = wire::parse(&output.map_err(|fault| fault.0)?, RESULT_LIMIT)
            .map_err(|fault| fault.0)?;
        if result["requestId"] != pending.request_id
            || result["op"] != pending.op
            || !result["ok"].is_boolean()
        {
            return Err("CORE_CONTRACT_VIOLATION".into());
        }
        if result["ok"] == true {
            match pending.op.as_str() {
                "project.create" | "project.open" => {
                    let id = result["data"]["projectId"]
                        .as_str()
                        .filter(|s| wire::uuid(s))
                        .ok_or("CORE_CONTRACT_VIOLATION")?;
                    self.project_id = Some(id.into());
                }
                "project.close" => self.project_id = None,
                _ => {}
            }
        }
        Ok(result)
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        if self.handle == 0 {
            return Ok(());
        }
        if self.pending.is_some() {
            self.finish_pending(Instant::now() + Duration::from_millis(500))?;
        }
        if self.project_id.is_some() {
            let result = self.call("project.close", json!({}))?;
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
