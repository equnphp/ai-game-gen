use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void};
use std::io::{self, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};

const ABI: u32 = 0x10000;
const MAX: u64 = 268_435_456;
const CHUNK: usize = 65_536;
pub(crate) type AssembleFn = unsafe extern "C" fn(*const Request, *mut AssemblyResult) -> i32;
type ReadFn = unsafe extern "C" fn(*mut c_void, *const c_char, usize, u64, *mut u8, usize, *mut usize, *mut u64) -> i32;
type WriteFn = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut usize) -> i32;
type CancelFn = unsafe extern "C" fn(*mut c_void) -> i32;

#[repr(C)]
pub(crate) struct Callbacks {
    pub abi_version: u32, pub struct_size: u32, pub context: *mut c_void,
    pub read: Option<ReadFn>, pub write: Option<WriteFn>, pub cancelled: Option<CancelFn>,
}
#[repr(C)]
pub(crate) struct Request {
    pub abi_version: u32, pub struct_size: u32, pub model_bytes: *const u8,
    pub model_length: u64, pub model_sha256: [u8; 32], pub input_budget: u64,
    pub output_budget: u64, pub callbacks: *const Callbacks,
}
#[repr(C)]
pub(crate) struct AssemblyResult {
    pub abi_version: u32, pub struct_size: u32, pub status: i32, pub stage: u32,
    pub bytes_written: u64, pub files_written: u64, pub output_sha256: [u8; 32],
    pub output_may_exist: u32, pub reserved: u32,
}

// 文件只能由已授权的来源映射到句柄，绝不把回调逻辑名作为路径打开。
pub(crate) trait InputFile {
    fn len(&mut self) -> io::Result<u64>;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}
pub(crate) trait InputSource { fn open(&mut self, name: &str) -> io::Result<Option<Box<dyn InputFile>>>; }
pub(crate) struct WriteOutcome { pub accepted: usize, pub failed: bool }
pub(crate) trait OutputSlot {
    fn create_new(&mut self) -> io::Result<()>;
    fn write(&mut self, buf: &[u8]) -> WriteOutcome;
    fn close(&mut self) -> io::Result<()>;
    fn readback(&mut self) -> io::Result<Box<dyn Read>>;
}
pub(crate) trait CancelSource { fn cancelled(&self) -> bool; }

pub(crate) struct AssemblyJob<'a> {
    pub model: Vec<u8>, pub model_sha256: [u8; 32], pub input: &'a mut dyn InputSource,
    pub output: &'a mut dyn OutputSlot, pub cancellation: &'a dyn CancelSource,
    pub input_budget: u64, pub output_budget: u64,
}
#[derive(Debug)]
pub(crate) struct AssemblyError(pub &'static str);
#[derive(Debug)]
pub(crate) struct AssemblyFailure {
    pub status: i32, pub stage: u32, pub bytes_written: u64, pub files_written: u64,
    pub output_may_exist: bool, pub host_error: Option<&'static str>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AssemblyReceipt {
    pub schema: &'static str, pub abi: &'static str, pub assembler_build: String,
    pub assembler_module_sha256: String, pub input_model_sha256: String,
    pub unsigned_apk_sha256: String, pub unsigned_apk_bytes: u64, pub zip_entry_count: u64,
}
pub(crate) struct Assembler { entry: AssembleFn, module_sha256: [u8; 32], build_id: String }
struct Context<'a, 'b> {
    job: &'a mut AssemblyJob<'b>, whitelist: BTreeMap<String, u64>,
    opened: BTreeMap<String, Box<dyn InputFile>>, accepted: u64, wrote: bool, stopped: bool,
}

fn hash_text(bytes: &[u8; 32]) -> String {
    use std::fmt::Write;
    let mut s = String::from("sha256:");
    for b in bytes { let _ = write!(s, "{b:02x}"); }
    s
}

// 模型仅用于建立逻辑名白名单；模块仍独立验证模型和文件摘要。
fn descriptors(model: &[u8], budget: u64) -> Result<BTreeMap<String, u64>, AssemblyError> {
    let value: serde_json::Value = serde_json::from_slice(model).map_err(|_| AssemblyError("MODEL_INVALID"))?;
    let mut rows = vec![value.get("dex").ok_or(AssemblyError("MODEL_INVALID"))?];
    for key in ["resources", "assets"] {
        rows.extend(value.get(key).and_then(|v| v.as_array()).ok_or(AssemblyError("MODEL_INVALID"))?);
    }
    let mut result = BTreeMap::new();
    let mut total = 0u64;
    for row in rows {
        let name = row.get("path").and_then(|v| v.as_str()).ok_or(AssemblyError("MODEL_INVALID"))?;
        let size = row.get("bytes").and_then(|v| v.as_u64()).ok_or(AssemblyError("MODEL_INVALID"))?;
        if name.is_empty() || name.len() > 512 || !name.is_ascii() || result.insert(name.to_owned(), size).is_some() {
            return Err(AssemblyError("MODEL_INVALID"));
        }
        total = total.checked_add(size).ok_or(AssemblyError("INPUT_BUDGET"))?;
        if total > budget { return Err(AssemblyError("INPUT_BUDGET")); }
    }
    Ok(result)
}

unsafe extern "C" fn read_callback(context: *mut c_void, name: *const c_char, name_len: usize,
    offset: u64, buffer: *mut u8, capacity: usize, read_bytes: *mut usize, file_size: *mut u64) -> i32 {
    if context.is_null() || name.is_null() || read_bytes.is_null() || file_size.is_null() ||
        name_len == 0 || name_len > 512 || capacity > CHUNK || (capacity != 0 && buffer.is_null()) { return 2; }
    unsafe { *read_bytes = 0; *file_size = 0; }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let ctx = unsafe { &mut *(context as *mut Context<'_, '_>) };
        if ctx.stopped || ctx.job.cancellation.cancelled() { ctx.stopped = true; return 2; }
        let name = match std::str::from_utf8(unsafe { std::slice::from_raw_parts(name.cast::<u8>(), name_len) }) {
            Ok(v) if v.is_ascii() => v, _ => return 2,
        };
        let Some(&expected) = ctx.whitelist.get(name) else { return 1; };
        if offset > expected || capacity as u64 > expected - offset { return 2; }
        if !ctx.opened.contains_key(name) {
            match ctx.job.input.open(name) {
                Ok(Some(file)) => { ctx.opened.insert(name.to_owned(), file); },
                Ok(None) => return 1, Err(_) => return 2,
            }
        }
        let file = ctx.opened.get_mut(name).expect("文件句柄已登记");
        let Ok(actual) = file.len() else { return 2; };
        if actual != expected { return 2; }
        unsafe { *file_size = actual; }
        // capacity 为零时可接收空指针，不能由它构造 Rust 切片。
        let buf = if capacity == 0 { &mut [][..] } else { unsafe { std::slice::from_raw_parts_mut(buffer, capacity) } };
        let Ok(n) = file.read_at(offset, buf) else { return 2; };
        if n > capacity || (capacity != 0 && n == 0) { return 2; }
        // 最后一块也需复核长度，避免读期间文件缩放而没有下一次回调。
        if !matches!(file.len(), Ok(size) if size == expected) { return 2; }
        unsafe { *read_bytes = n; }
        0
    }));
    outcome.unwrap_or(2)
}

unsafe extern "C" fn write_callback(context: *mut c_void, bytes: *const u8, length: usize, accepted: *mut usize) -> i32 {
    if context.is_null() || accepted.is_null() || length > CHUNK || (length != 0 && bytes.is_null()) { return 1; }
    unsafe { *accepted = 0; }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let ctx = unsafe { &mut *(context as *mut Context<'_, '_>) };
        ctx.wrote = true;
        if ctx.stopped || ctx.job.cancellation.cancelled() { ctx.stopped = true; return 1; }
        if length as u64 > ctx.job.output_budget.saturating_sub(ctx.accepted) { ctx.stopped = true; return 1; }
        let data = if length == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(bytes, length) } };
        let result = ctx.job.output.write(data);
        if result.accepted > length { ctx.stopped = true; return 1; }
        ctx.accepted += result.accepted as u64;
        unsafe { *accepted = result.accepted; }
        if result.failed || (length != 0 && result.accepted == 0) { ctx.stopped = true; 1 } else { 0 }
    }));
    outcome.unwrap_or(1)
}
unsafe extern "C" fn cancel_callback(context: *mut c_void) -> i32 {
    if context.is_null() { return 1; }
    catch_unwind(AssertUnwindSafe(|| {
        let ctx = unsafe { &mut *(context as *mut Context<'_, '_>) };
        if ctx.stopped || ctx.job.cancellation.cancelled() { ctx.stopped = true; 1 } else { 0 }
    })).unwrap_or(1)
}

fn failure(status: i32, stage: u32, bytes_written: u64, output_may_exist: bool, host_error: Option<&'static str>) -> AssemblyFailure {
    AssemblyFailure { status, stage, bytes_written, files_written: 0, output_may_exist, host_error }
}
impl Assembler {
    // 调用方必须确保入口来自已核实的模块，且在本对象的每次调用结束前不卸载。
    pub(crate) fn new(entry: AssembleFn, module_sha256: [u8; 32], build_id: String) -> Result<Self, AssemblyError> {
        let suffix = build_id.strip_prefix("gg-apk-asm-1-").ok_or(AssemblyError("BUILD_ID_INVALID"))?;
        if suffix.len() != 64 || !suffix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(AssemblyError("BUILD_ID_INVALID"));
        }
        Ok(Self { entry, module_sha256, build_id })
    }
    pub(crate) fn assemble(&self, job: &mut AssemblyJob<'_>) -> Result<AssemblyReceipt, AssemblyFailure> {
        if job.model.is_empty() || job.model.len() > 67_108_864 || job.input_budget > MAX ||
            job.output_budget == 0 || job.output_budget > MAX {
            return Err(failure(2, 0, 0, false, Some("ARGUMENT_INVALID")));
        }
        if Sha256::digest(&job.model).as_slice() != job.model_sha256 {
            return Err(failure(3, 1, 0, false, Some("MODEL_HASH_MISMATCH")));
        }
        let whitelist = descriptors(&job.model, job.input_budget).map_err(|e| {
            failure(if e.0 == "INPUT_BUDGET" { 8 } else { 4 }, 1, 0, false, Some(e.0))
        })?;
        job.output.create_new().map_err(|_| failure(10, 4, 0, false, Some("SLOT_CREATE_FAILED")))?;
        let mut ctx = Context { job, whitelist, opened: BTreeMap::new(), accepted: 0, wrote: false, stopped: false };
        let callbacks = Callbacks { abi_version: ABI, struct_size: std::mem::size_of::<Callbacks>() as u32,
            context: (&mut ctx as *mut Context<'_, '_>).cast(), read: Some(read_callback),
            write: Some(write_callback), cancelled: Some(cancel_callback) };
        let request = Request { abi_version: ABI, struct_size: std::mem::size_of::<Request>() as u32,
            model_bytes: ctx.job.model.as_ptr(), model_length: ctx.job.model.len() as u64,
            model_sha256: ctx.job.model_sha256, input_budget: ctx.job.input_budget,
            output_budget: ctx.job.output_budget, callbacks: &callbacks };
        let mut result = AssemblyResult { abi_version: ABI, struct_size: std::mem::size_of::<AssemblyResult>() as u32,
            status: 0, stage: 0, bytes_written: 0, files_written: 0, output_sha256: [0; 32], output_may_exist: 0, reserved: 0 };
        // 模块及模型在同步调用期间必须保持有效且不得并发更改。
        let status = unsafe { (self.entry)(&request, &mut result) };
        let accepted = ctx.accepted;
        let wrote = ctx.wrote || result.output_may_exist != 0;
        let closed = ctx.job.output.close();
        if status != result.status || result.bytes_written != accepted || result.reserved != 0 || result.output_may_exist > 1 {
            return Err(failure(14, result.stage, accepted, wrote, Some("MODULE_RESULT_INVALID")));
        }
        if status != 0 { return Err(failure(status, result.stage, accepted, wrote, None)); }
        if closed.is_err() { return Err(failure(14, 4, accepted, wrote, Some("SLOT_CLOSE_FAILED"))); }
        if result.stage != 5 || !(12..=65_535).contains(&result.files_written) || accepted == 0 ||
            accepted > ctx.job.output_budget || !wrote {
            return Err(failure(14, result.stage, accepted, wrote, Some("MODULE_RESULT_INVALID")));
        }
        let mut reader = ctx.job.output.readback().map_err(|_| failure(14, 5, accepted, wrote, Some("READBACK_OPEN_FAILED")))?;
        let mut hash = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0u8; CHUNK];
        loop {
            let n = reader.read(&mut buffer).map_err(|_| failure(14, 5, accepted, wrote, Some("READBACK_FAILED")))?;
            if n == 0 { break; }
            total = total.checked_add(n as u64).ok_or_else(|| failure(14, 5, accepted, wrote, Some("READBACK_MISMATCH")))?;
            if total > accepted { return Err(failure(14, 5, accepted, wrote, Some("READBACK_MISMATCH"))); }
            hash.update(&buffer[..n]);
        }
        if total != accepted || hash.finalize().as_slice() != result.output_sha256 {
            return Err(failure(14, 5, accepted, wrote, Some("READBACK_MISMATCH")));
        }
        Ok(AssemblyReceipt { schema: "gg-android-player-assembly-receipt/1", abi: "gg_android_player_private/1",
            assembler_build: self.build_id.clone(), assembler_module_sha256: hash_text(&self.module_sha256),
            input_model_sha256: hash_text(&ctx.job.model_sha256), unsigned_apk_sha256: hash_text(&result.output_sha256),
            unsigned_apk_bytes: total, zip_entry_count: result.files_written })
    }
}
