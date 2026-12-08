// 假模块只模拟同步 ABI 调用，不冒充已安装组件或完整 APK 验证。
use super::assembler::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};

const ABI: u32 = 0x0001_0000;
const OUTPUT: &[u8] = b"test-unsigned";
static OUTSIDE_READ: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

struct Source {
    files: BTreeMap<String, Vec<u8>>,
    panic_on_open: bool,
    short_read: bool,
    zero_read: bool,
}

struct Input {
    bytes: Vec<u8>,
    short_read: bool,
    zero_read: bool,
}

impl InputFile for Input {
    fn len(&mut self) -> io::Result<u64> { Ok(self.bytes.len() as u64) }
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let pos = offset as usize;
        if pos > self.bytes.len() { return Err(io::ErrorKind::InvalidInput.into()); }
        let count = (self.bytes.len() - pos).min(buf.len()).min(if self.short_read { 2 } else { usize::MAX });
        if self.zero_read { return Ok(0); }
        buf[..count].copy_from_slice(&self.bytes[pos..pos + count]);
        Ok(count)
    }
}

impl InputSource for Source {
    fn open(&mut self, name: &str) -> io::Result<Option<Box<dyn InputFile>>> {
        assert!(!self.panic_on_open, "模拟输入源 panic");
        Ok(self.files.get(name).map(|bytes| Box::new(Input {
            bytes: bytes.clone(), short_read: self.short_read, zero_read: self.zero_read,
        }) as Box<dyn InputFile>))
    }
}

#[derive(Default)]
struct Slot {
    bytes: Vec<u8>,
    created: bool,
    closed: bool,
    short_write: bool,
    fail_after_prefix: bool,
    panic_write: bool,
    corrupt_readback: bool,
}

impl OutputSlot for Slot {
    fn create_new(&mut self) -> io::Result<()> {
        if self.created { return Err(io::ErrorKind::AlreadyExists.into()); }
        self.created = true;
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> WriteOutcome {
        assert!(!self.panic_write, "模拟输出槽 panic");
        let count = if self.fail_after_prefix { bytes.len().min(2) }
            else if self.short_write { bytes.len().min(3) } else { bytes.len() };
        self.bytes.extend_from_slice(&bytes[..count]);
        WriteOutcome { accepted: count, failed: self.fail_after_prefix }
    }
    fn close(&mut self) -> io::Result<()> { self.closed = true; Ok(()) }
    fn readback(&mut self) -> io::Result<Box<dyn Read>> {
        if !self.closed { return Err(io::ErrorKind::Other.into()); }
        let mut data = self.bytes.clone();
        if self.corrupt_readback { data.push(0); }
        Ok(Box::new(Cursor::new(data)))
    }
}

struct Cancel(bool);
impl CancelSource for Cancel { fn cancelled(&self) -> bool { self.0 } }

fn digest(bytes: &[u8]) -> [u8; 32] { Sha256::digest(bytes).into() }
fn hex(bytes: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(bytes)) }

fn model() -> Vec<u8> {
    // 覆盖封闭模型白名单；假模块仅访问 assets/game/test.bin。
    let resources = ["res/drawable/player_icon_mark.xml", "res/mipmap-anydpi-v26/player_icon.xml",
        "res/mipmap-mdpi-v4/player_icon.png", "res/mipmap-hdpi-v4/player_icon.png",
        "res/mipmap-xhdpi-v4/player_icon.png", "res/mipmap-xxhdpi-v4/player_icon.png",
        "res/mipmap-xxxhdpi-v4/player_icon.png"];
    let descriptor = |path: &str, data: &[u8]| serde_json::json!({"path":path,"bytes":data.len(),"sha256":hex(data)});
    serde_json::to_vec(&serde_json::json!({
        "schema":"gg-android-player-assembly-input/1",
        "manifest":{"applicationId":"org.gamegen.test","versionCode":1,"versionName":"1",
                    "label":"测试","orientation":"auto","debuggable":true},
        "dex":descriptor("classes.dex", &[0;112]),
        "resources":resources.iter().map(|name|descriptor(name,b"")).collect::<Vec<_>>(),
        "assets":[descriptor("assets/game/test.bin", b"abcdef")]
    })).unwrap()
}

fn fixture() -> (Source, Slot, Cancel, Vec<u8>) {
    (Source { files: BTreeMap::from([("assets/game/test.bin".into(), b"abcdef".to_vec())]),
        panic_on_open: false, short_read: false, zero_read: false }, Slot::default(), Cancel(false), model())
}

#[test]
fn abi_layout_is_64_bit_v1() {
    assert_eq!(ABI, 65536);
    assert_eq!(std::mem::size_of::<Callbacks>(), 40);
    assert_eq!(std::mem::size_of::<Request>(), 80);
    assert_eq!(std::mem::size_of::<AssemblyResult>(), 72);
    assert_eq!(std::mem::offset_of!(Request, model_sha256), 24);
    assert_eq!(std::mem::offset_of!(Request, callbacks), 72);
    assert_eq!(std::mem::offset_of!(AssemblyResult, output_sha256), 32);
}

unsafe extern "C" fn fake_assemble(request: *const Request, result: *mut AssemblyResult) -> i32 {
    // 假模块采用真实结构和回调，模拟短读与短写的逐步推进。
    let request = unsafe { &*request };
    let result = unsafe { &mut *result };
    let cb = unsafe { &*request.callbacks };
    result.status = 0;
    result.stage = 2;
    if unsafe { (cb.cancelled.unwrap())(cb.context) } != 0 {
        result.status = 11;
        return 11;
    }
    let name = b"assets/game/test.bin";
    let mut offset = 0u64;
    let mut input = [0u8; 6];
    while offset < input.len() as u64 {
        let mut count = 0usize;
        let mut size = 0u64;
        let status = unsafe { (cb.read.unwrap())(cb.context, name.as_ptr().cast(), name.len(), offset,
            input[offset as usize..].as_mut_ptr(), input.len() - offset as usize, &mut count, &mut size) };
        if status != 0 {
            result.status = if status == 1 { 5 } else { 6 };
            return result.status;
        }
        if count == 0 || size != 6 { result.status = 6; return 6; }
        offset += count as u64;
    }
    if request.input_budget < offset { result.status = 8; return 8; }
    result.stage = 4;
    if request.output_budget < OUTPUT.len() as u64 { result.status = 9; return 9; }
    let mut written = 0usize;
    while written < OUTPUT.len() {
        let mut accepted = 0usize;
        result.output_may_exist = 1;
        let status = unsafe { (cb.write.unwrap())(cb.context, OUTPUT[written..].as_ptr(), OUTPUT.len() - written, &mut accepted) };
        written += accepted;
        result.bytes_written = written as u64;
        if status != 0 || accepted == 0 { result.status = 10; return 10; }
    }
    result.stage = 5;
    result.files_written = 12;
    result.output_sha256 = digest(OUTPUT);
    0
}

fn run_with(entry: AssembleFn, source: &mut Source, slot: &mut Slot, cancel: &Cancel, input_budget: u64, output_budget: u64)
    -> Result<serde_json::Value, AssemblyFailure> {
    let model = model();
    let assembler = Assembler::new(entry, [0xabu8;32], format!("gg-apk-asm-1-{}", "c".repeat(64))).unwrap();
    let mut job = AssemblyJob { model_sha256: digest(&model), model, input: source, output: slot,
        cancellation: cancel, input_budget, output_budget };
    assembler.assemble(&mut job).map(|receipt| serde_json::to_value(receipt).unwrap())
}

fn run(source: &mut Source, slot: &mut Slot, cancel: &Cancel, input_budget: u64, output_budget: u64)
    -> Result<serde_json::Value, AssemblyFailure> {
    run_with(fake_assemble, source, slot, cancel, input_budget, output_budget)
}

unsafe extern "C" fn fail_status<const STATUS: i32>(_: *const Request, result: *mut AssemblyResult) -> i32 {
    let result = unsafe { &mut *result };
    result.status = STATUS;
    result.stage = 1;
    STATUS
}

unsafe extern "C" fn outside_whitelist(request: *const Request, result: *mut AssemblyResult) -> i32 {
    let cb = unsafe { &*(*request).callbacks };
    let name = b"outside/private";
    let mut data = [0u8; 1];
    let (mut count, mut size) = (0usize, 0u64);
    let status = unsafe { (cb.read.unwrap())(cb.context, name.as_ptr().cast(), name.len(), 0,
        data.as_mut_ptr(), 1, &mut count, &mut size) };
    OUTSIDE_READ.store(status, std::sync::atomic::Ordering::SeqCst);
    unsafe { (*result).status = 5; (*result).stage = 2; }
    5
}

#[test]
fn every_module_failure_status_and_outside_whitelist() {
    let entries: [AssembleFn; 14] = [fail_status::<1>, fail_status::<2>, fail_status::<3>,
        fail_status::<4>, fail_status::<5>, fail_status::<6>, fail_status::<7>, fail_status::<8>,
        fail_status::<9>, fail_status::<10>, fail_status::<11>, fail_status::<12>,
        fail_status::<13>, fail_status::<14>];
    for (index, entry) in entries.into_iter().enumerate() {
        let (mut source, mut slot, cancel, _) = fixture();
        let error = run_with(entry, &mut source, &mut slot, &cancel, 256, 256).unwrap_err();
        assert_eq!(error.status, index as i32 + 1);
        assert_eq!(error.stage, 1);
        assert_eq!(error.bytes_written, 0);
        assert_eq!(error.files_written, 0);
        assert!(!error.output_may_exist);
        assert!(error.host_error.is_none());
    }
    let (mut source, mut slot, cancel, _) = fixture();
    assert!(run_with(outside_whitelist, &mut source, &mut slot, &cancel, 256, 256).is_err());
    assert_eq!(OUTSIDE_READ.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn success_receipt_and_short_io() {
    let (mut source, mut slot, cancel, _) = fixture();
    source.short_read = true;
    slot.short_write = true;
    let receipt = run(&mut source, &mut slot, &cancel, 256, 256).unwrap();
    assert_eq!(slot.bytes, OUTPUT);
    assert!(slot.closed);
    assert_eq!(receipt["schema"], "gg-android-player-assembly-receipt/1");
    assert_eq!(receipt["abi"], "gg_android_player_private/1");
    assert_eq!(receipt["unsignedApkBytes"], OUTPUT.len());
    assert_eq!(receipt["unsignedApkSha256"], hex(OUTPUT));
    assert_eq!(receipt["inputModelSha256"], hex(&model()));
    assert_eq!(receipt["zipEntryCount"], 12);
    assert_eq!(receipt["assemblerModuleSha256"], format!("sha256:{}", "ab".repeat(32)));
    assert_eq!(receipt["assemblerBuild"], format!("gg-apk-asm-1-{}", "c".repeat(64)));
    assert_eq!(receipt.as_object().unwrap().len(), 8);
}

#[test]
fn failed_read_and_panic_do_not_escape_ffi() {
    let (mut source, mut slot, cancel, _) = fixture();
    source.zero_read = true;
    assert!(run(&mut source, &mut slot, &cancel, 256, 256).is_err());
    let (mut source, mut slot, cancel, _) = fixture();
    source.panic_on_open = true;
    assert!(run(&mut source, &mut slot, &cancel, 256, 256).is_err());
    let (mut source, mut slot, cancel, _) = fixture();
    slot.panic_write = true;
    assert!(run(&mut source, &mut slot, &cancel, 256, 256).is_err());
}

#[test]
fn missing_budget_cancellation_partial_write_and_readback() {
    let (mut source, mut slot, cancel, _) = fixture();
    source.files.clear();
    assert!(run(&mut source, &mut slot, &cancel, 256, 256).is_err());
    let (mut source, mut slot, cancel, _) = fixture();
    assert!(run(&mut source, &mut slot, &cancel, 2, 256).is_err());
    let (mut source, mut slot, cancel, _) = fixture();
    assert!(run(&mut source, &mut slot, &cancel, 256, 2).is_err());
    let (mut source, mut slot, _, _) = fixture();
    assert!(run(&mut source, &mut slot, &Cancel(true), 256, 256).is_err());
    let (mut source, mut slot, cancel, _) = fixture();
    slot.fail_after_prefix = true;
    let error = run(&mut source, &mut slot, &cancel, 256, 256).unwrap_err();
    assert_eq!(error.status, 10);
    assert_eq!(error.bytes_written, 2);
    assert!(error.output_may_exist);
    assert_eq!(slot.bytes.len(), 2);
    let (mut source, mut slot, cancel, _) = fixture();
    slot.corrupt_readback = true;
    assert!(run(&mut source, &mut slot, &cancel, 256, 256).is_err());
}

#[cfg(windows)]
#[test]
fn real_module_development_smoke() {
    use std::os::windows::ffi::OsStrExt;
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }
    let Some(path) = std::env::var_os("GG_APK_ASSEMBLER_DLL") else {
        eprintln!("skipped: GG_APK_ASSEMBLER_DLL 未设置，真实模块开发冒烟未运行");
        return;
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(&path).encode_wide().chain(Some(0)).collect();
    let handle = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800) };
    assert!(!handle.is_null(), "开发冒烟无法加载指定 DLL");
    let symbol = unsafe { GetProcAddress(handle, c"gg_android_player_private_assemble_v1".as_ptr().cast()) };
    assert!(!symbol.is_null(), "开发冒烟未找到指定符号");
    let function: AssembleFn = unsafe { std::mem::transmute(symbol) };
    let status = unsafe { function(std::ptr::null(), std::ptr::null_mut()) };
    assert_eq!(status, 1, "无效 result 头必须被拒绝");
    assert_ne!(unsafe { FreeLibrary(handle) }, 0);
    eprintln!("开发冒烟：真实 DLL 已加载，空请求被拒绝；未验证安装身份");
}
