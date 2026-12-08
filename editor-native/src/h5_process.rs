//! Windows H5 打包子进程。宿主负责准备本次作业独占的目录及受信安装副本。

#![cfg(all(windows, target_arch = "x86_64"))]

use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

type Handle = *mut c_void;
type Sid = *mut c_void;
const MAX_DIAGNOSTICS: usize = 65536;
const REPARSE_POINT: u32 = 0x400;
const FILE_READ_EXECUTE: u32 = 0x1200a9;
const FILE_WRITE_TREE: u32 = 0x1301bf;

pub(crate) struct WorkerOutput {
    pub(crate) exit_code: u32,
    pub(crate) diagnostics: Vec<u8>,
}

pub(crate) fn run(
    slot: &Path,
    installation: &Path,
    interpreter: &Path,
    argv: &[OsString],
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<WorkerOutput, String> {
    run_scoped(
        slot,
        installation,
        interpreter,
        argv,
        timeout,
        cancelled,
        Launch::Python,
    )
}

pub(crate) fn run_native(
    slot: &Path,
    installation: &Path,
    entry: &Path,
    argv: &[OsString],
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<WorkerOutput, String> {
    run_scoped(
        slot,
        installation,
        entry,
        argv,
        timeout,
        cancelled,
        Launch::Native,
    )
}

pub(crate) fn run_wav_cooker(
    slot: &Path,
    installation: &Path,
    entry: &Path,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<WorkerOutput, String> {
    run_scoped(
        slot,
        installation,
        entry,
        &[],
        timeout,
        cancelled,
        Launch::Wav,
    )
}

enum Launch {
    Python,
    Native,
    Wav,
}

fn run_scoped(
    slot: &Path,
    installation: &Path,
    interpreter: &Path,
    argv: &[OsString],
    timeout: Duration,
    cancelled: &AtomicBool,
    launch: Launch,
) -> Result<WorkerOutput, String> {
    if timeout.is_zero() || timeout > Duration::from_secs(300) {
        return Err("H5_WORKER_INVALID_TIMEOUT".into());
    }
    if cancelled.load(Ordering::Acquire) {
        return Err("H5_WORKER_CANCELLED".into());
    }
    let slot = path(slot, true)?;
    let inputs = path(&slot.join("inputs"), true)?;
    let tmp = slot.join("tmp");
    let out = slot.join("out");
    let installation = path(installation, true)?;
    let interpreter = path(interpreter, false)?;
    check_input_tree(&inputs)?;

    // SID 每次作业单独建立。只在作业私有副本授予文件权限，输出目录用低完整性标签。
    let profile = Profile::create()?;
    grant(&slot, profile.sid, FILE_READ_EXECUTE, false)?;
    grant(&inputs, profile.sid, FILE_READ_EXECUTE, true)?;
    for writable in [&tmp, &out] {
        create_writable(writable)?;
        grant(writable, profile.sid, FILE_WRITE_TREE, true)?;
    }
    let mut command = match launch {
        Launch::Python => command_line(&inputs, &out, &installation, &interpreter, argv)?,
        Launch::Native => native_command_line(&inputs, &out, &installation, &interpreter, argv)?,
        Launch::Wav => wav_command_line(&inputs, &out, &installation, &interpreter)?,
    };
    let mut environment = environment(&slot, &tmp)?;
    let job = job()?;
    let (diagnostic_read, diagnostic_write) = pipe()?;
    let (stdin_read, stdin_write) = pipe()?;
    inherit(diagnostic_read.0, false)?;
    inherit(stdin_read.0, true)?;
    drop(stdin_write);
    let handles = [stdin_read.0, diagnostic_write.0];
    let capabilities = SecurityCapabilities {
        sid: profile.sid,
        capabilities: null_mut(),
        count: 0,
        reserved: 0,
    };
    let opt_out = 1_u32;
    let block_children = 1_u32;
    let image_policy = (1_u64 << 60)
        | (1_u64 << 52)
        | match launch {
            Launch::Python => 0,
            Launch::Native | Launch::Wav => 1_u64 << 28, // 禁止 Win32k 系统调用，worker 无图形交互。
        };
    let mut attrs = Attributes::new(5)?;
    attrs.update(0x20009, &capabilities)?; // SECURITY_CAPABILITIES
    attrs.update(0x2000f, &opt_out)?; // ALL_APPLICATION_PACKAGES_POLICY
    attrs.update(0x2000e, &block_children)?; // CHILD_PROCESS_POLICY
    attrs.update(0x20002, &handles)?; // HANDLE_LIST
    attrs.update(0x20007, &image_policy)?; // MITIGATION_POLICY：优先系统 DLL，禁止远程镜像。
    let mut startup: StartupEx = unsafe { zeroed() };
    startup.info.size = size_of::<StartupEx>() as u32;
    startup.info.flags = 0x100; // STARTF_USESTDHANDLES
    startup.info.stdin = stdin_read.0;
    startup.info.stdout = diagnostic_write.0;
    startup.info.stderr = diagnostic_write.0;
    startup.attributes = attrs.pointer();
    let mut info: ProcessInfo = unsafe { zeroed() };
    let executable = wide(interpreter.as_os_str())?;
    let cwd = wide(slot.as_os_str())?;
    // 挂起创建，先加入 JobObject 并核实实际 token，失败路径不会恢复线程。
    win(
        unsafe {
            CreateProcessW(
                executable.as_ptr(),
                command.as_mut_ptr(),
                null_mut(),
                null_mut(),
                1,
                0x0008_040c, // EXTENDED_STARTUPINFO_PRESENT | UNICODE_ENVIRONMENT | DETACHED_PROCESS | SUSPENDED
                environment.as_mut_ptr().cast(),
                cwd.as_ptr(),
                &mut startup.info,
                &mut info,
            )
        },
        "H5_WORKER_CREATE_PROCESS",
    )?;
    let process = OwnedHandle(info.process);
    let thread = OwnedHandle(info.thread);
    drop(diagnostic_write);
    drop(stdin_read);
    if let Err(error) = win(
        unsafe { AssignProcessToJobObject(job.0, process.0) },
        "H5_WORKER_ASSIGN_JOB",
    ) {
        unsafe { TerminateProcess(process.0, 1) };
        return if unsafe { WaitForSingleObject(process.0, 5000) } == 0 {
            Err(error)
        } else {
            Err("H5_WORKER_STOP_UNCONFIRMED".into())
        };
    }
    if let Err(error) = verify_token(process.0, profile.sid) {
        return stop(&job, &process, error);
    }
    if cancelled.load(Ordering::Acquire) {
        return stop(&job, &process, "H5_WORKER_CANCELLED".into());
    }
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        return stop(&job, &process, last_error("H5_WORKER_RESUME"));
    }
    wait(&job, &process, &diagnostic_read, timeout, cancelled)
}

fn path(value: &Path, directory: bool) -> Result<PathBuf, String> {
    if !value.is_absolute()
        || value.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err("H5_WORKER_INVALID_PATH".into());
    }
    for item in value.ancestors() {
        let metadata = fs::symlink_metadata(item).map_err(error_text)?;
        if metadata.file_attributes() & REPARSE_POINT != 0
            || (item == value && metadata.is_dir() != directory)
        {
            return Err("H5_WORKER_REDIRECTED_OR_INVALID_PATH".into());
        }
    }
    fs::canonicalize(value).map_err(error_text)
}

fn check_input_tree(inputs: &Path) -> Result<(), String> {
    // ACL 继承只遍历宿主复制到作业槽的普通目录和文件。
    let mut pending = vec![inputs.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).map_err(error_text)? {
            let entry = entry.map_err(error_text)?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(error_text)?;
            if metadata.file_attributes() & REPARSE_POINT != 0 {
                return Err("H5_WORKER_REDIRECTED_INPUT".into());
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if !metadata.is_file() {
                return Err("H5_WORKER_INVALID_INPUT_TYPE".into());
            }
        }
    }
    Ok(())
}

fn command_line(
    inputs: &Path,
    out: &Path,
    installation: &Path,
    interpreter: &Path,
    argv: &[OsString],
) -> Result<Vec<u16>, String> {
    let flags = [
        "--tool-root",
        "--runtime",
        "--artifact",
        "--licenses",
        "--ruleset",
        "--route-registration",
        "--output",
        "--component-root",
        "--registry-preimage",
        "--compile-proof",
        "--prepare-reply",
        "--execute-reply",
    ];
    if installation == inputs
        || !installation.starts_with(inputs)
        || !interpreter.starts_with(installation)
        || argv.len() != 1 + 2 * flags.len()
    {
        return Err("H5_WORKER_INVALID_ACTION".into());
    }
    let entry = path(Path::new(&argv[0]), false)?;
    if !entry.starts_with(installation) || !entry.ends_with("tools/h5/package.py") {
        return Err("H5_WORKER_INVALID_ENTRY".into());
    }
    let mut arguments = vec![
        interpreter.as_os_str().to_owned(),
        "-I".into(),
        "-S".into(),
        "-B".into(),
        entry.into_os_string(),
    ];
    for (index, flag) in flags.iter().enumerate() {
        let variable = Path::new(&argv[index * 2 + 2]);
        if argv[index * 2 + 1] != *flag {
            return Err("H5_WORKER_INVALID_ACTION".into());
        }
        let allowed = match *flag {
            "--output" => {
                let leaf = out.join("site");
                if variable.file_name() != Some(OsStr::new("site"))
                    || path(variable.parent().ok_or("H5_WORKER_INVALID_OUTPUT")?, true)? != out
                    || fs::symlink_metadata(&leaf)
                        .err()
                        .is_none_or(|error| error.kind() != io::ErrorKind::NotFound)
                {
                    return Err("H5_WORKER_INVALID_OUTPUT".into());
                }
                leaf
            }
            "--artifact" => below(variable, inputs, true)?,
            "--compile-proof" | "--prepare-reply" | "--execute-reply" => {
                below(variable, inputs, false)?
            }
            "--tool-root" | "--runtime" | "--licenses" | "--component-root" => {
                below(variable, installation, true)?
            }
            _ => below(variable, installation, false)?,
        };
        arguments.push((*flag).into());
        arguments.push(allowed.into_os_string());
    }
    encode_arguments(&arguments)
}

fn native_command_line(
    inputs: &Path,
    out: &Path,
    installation: &Path,
    entry: &Path,
    argv: &[OsString],
) -> Result<Vec<u16>, String> {
    let flags = [
        "--installation",
        "--artifact",
        "--compile-proof",
        "--prepare-reply",
        "--execute-reply",
        "--output",
    ];
    if installation != inputs.join("installation")
        || entry != installation.join("bin/gg-h5-packager.exe")
        || argv.len() != 1 + 2 * flags.len()
        || (argv[0] != "--pack-h5-v1" && argv[0] != "--pack-h5-webaudio-v1")
    {
        return Err("H5_WORKER_INVALID_NATIVE_ACTION".into());
    }
    let mut arguments = vec![entry.as_os_str().to_owned(), argv[0].clone()];
    for (index, flag) in flags.iter().enumerate() {
        if argv[1 + index * 2] != *flag {
            return Err("H5_WORKER_INVALID_NATIVE_ACTION".into());
        }
        let variable = Path::new(&argv[2 + index * 2]);
        let allowed = match *flag {
            "--installation" if path(variable, true)? == installation => installation.to_owned(),
            "--installation" => return Err("H5_WORKER_INSTALLATION_MISMATCH".into()),
            "--output" => output_leaf(variable, out)?,
            _ => {
                let evidence = below(variable, inputs, *flag == "--artifact")?;
                if evidence == inputs || evidence.starts_with(installation) {
                    return Err("H5_WORKER_PATH_OUTSIDE_ALLOWLIST".into());
                }
                evidence
            }
        };
        arguments.extend([(*flag).into(), allowed.into_os_string()]);
    }
    encode_arguments(&arguments)
}

fn wav_command_line(
    inputs: &Path,
    out: &Path,
    installation: &Path,
    entry: &Path,
) -> Result<Vec<u16>, String> {
    if installation != inputs.join("installation")
        || entry != installation.join("tools/wav-cooker.exe")
    {
        return Err("H5_WORKER_INVALID_NATIVE_ACTION".into());
    }
    // 输入和输出均由这次回调的私有工作槽生成，调用方不传路径或附加开关。
    let cooked = out.join("cooked");
    if fs::symlink_metadata(&cooked)
        .err()
        .is_none_or(|error| error.kind() != io::ErrorKind::NotFound)
    {
        return Err("H5_WORKER_INVALID_OUTPUT".into());
    }
    encode_arguments(&[
        entry.as_os_str().to_owned(),
        "--cook-whole-wav-v1".into(),
        "--request".into(),
        below(&inputs.join("request.json"), inputs, false)?.into_os_string(),
        "--source".into(),
        below(&inputs.join("source.wav"), inputs, false)?.into_os_string(),
        "--metadata".into(),
        below(&inputs.join("metadata.json"), inputs, false)?.into_os_string(),
        "--output".into(),
        cooked.into_os_string(),
    ])
}

fn output_leaf(variable: &Path, out: &Path) -> Result<PathBuf, String> {
    let leaf = out.join("site");
    if variable.file_name() != Some(OsStr::new("site"))
        || path(variable.parent().ok_or("H5_WORKER_INVALID_OUTPUT")?, true)? != out
        || fs::symlink_metadata(&leaf)
            .err()
            .is_none_or(|error| error.kind() != io::ErrorKind::NotFound)
    {
        return Err("H5_WORKER_INVALID_OUTPUT".into());
    }
    Ok(leaf)
}

fn encode_arguments(arguments: &[OsString]) -> Result<Vec<u16>, String> {
    let mut command = Vec::new();
    for argument in arguments {
        if !command.is_empty() {
            command.push(32);
        }
        quote(argument, &mut command)?;
    }
    if command.len() >= 32767 {
        return Err("H5_WORKER_COMMAND_TOO_LONG".into());
    }
    command.push(0);
    Ok(command)
}

fn below(value: &Path, root: &Path, directory: bool) -> Result<PathBuf, String> {
    let verified = path(value, directory)?;
    if !verified.starts_with(root) {
        return Err("H5_WORKER_PATH_OUTSIDE_ALLOWLIST".into());
    }
    Ok(verified)
}

fn quote(argument: &OsStr, command: &mut Vec<u16>) -> Result<(), String> {
    // 按 Windows CRT 规则转义 UTF-16 参数。绝对路径作为单个参数传递，且无 shell。
    command.push(34);
    let mut slashes = 0;
    for unit in argument.encode_wide() {
        match unit {
            0 => return Err("H5_WORKER_INVALID_ARGUMENT".into()),
            92 => slashes += 1,
            _ => {
                command.extend(std::iter::repeat_n(
                    92,
                    if unit == 34 { slashes * 2 + 1 } else { slashes },
                ));
                slashes = 0;
                command.push(unit);
            }
        }
    }
    command.extend(std::iter::repeat_n(92, slashes * 2));
    command.push(34);
    Ok(())
}

fn wide(value: &OsStr) -> Result<Vec<u16>, String> {
    let mut words: Vec<_> = value.encode_wide().collect();
    if words.contains(&0) {
        return Err("H5_WORKER_INVALID_ARGUMENT".into());
    }
    words.push(0);
    Ok(words)
}

fn environment(slot: &Path, tmp: &Path) -> Result<Vec<u16>, String> {
    let mut windows = vec![0; 32768];
    let count =
        unsafe { GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) } as usize;
    if count == 0 || count >= windows.len() {
        return Err(last_error("H5_WORKER_SYSTEM_DIRECTORY"));
    }
    windows.truncate(count);
    let mut block = Vec::new();
    // LPAC 只接收可信系统目录和本作业的临时位置。用户环境、代理和凭据不进入子进程。
    for (key, value) in [
        ("GG_H5_PRIVATE_WORKER_SLOT", Some(slot)),
        ("LOCALAPPDATA", None),
        ("PATH", None),
        ("SystemRoot", None),
        ("TEMP", Some(tmp)),
        ("TMP", Some(tmp)),
        ("USERPROFILE", Some(tmp)),
        ("WINDIR", None),
    ] {
        block.extend(key.encode_utf16());
        block.push(61);
        if let Some(path) = value {
            block.extend(path.as_os_str().encode_wide());
        } else if key == "LOCALAPPDATA" {
            block.extend(tmp.as_os_str().encode_wide());
        } else {
            block.extend_from_slice(&windows);
            if key == "PATH" {
                block.extend("\\System32".encode_utf16());
            }
        }
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn wait(
    job: &OwnedHandle,
    process: &OwnedHandle,
    pipe: &OwnedHandle,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<WorkerOutput, String> {
    let started = Instant::now();
    let mut diagnostics = Vec::new();
    loop {
        if let Err(error) = drain(pipe, &mut diagnostics) {
            return stop(job, process, error);
        }
        if cancelled.load(Ordering::Acquire) {
            return stop(job, process, "H5_WORKER_CANCELLED".into());
        }
        if started.elapsed() >= timeout {
            return stop(job, process, "H5_WORKER_TIMED_OUT".into());
        }
        match unsafe { WaitForSingleObject(process.0, 20) } {
            0 => break,
            258 => (),
            _ => return stop(job, process, last_error("H5_WORKER_WAIT")),
        }
    }
    drain(pipe, &mut diagnostics)?;
    let mut exit_code = 0;
    win(
        unsafe { GetExitCodeProcess(process.0, &mut exit_code) },
        "H5_WORKER_EXIT_CODE",
    )?;
    Ok(WorkerOutput {
        exit_code,
        diagnostics,
    })
}

fn stop(job: &OwnedHandle, process: &OwnedHandle, reason: String) -> Result<WorkerOutput, String> {
    unsafe { TerminateJobObject(job.0, 1) };
    if unsafe { WaitForSingleObject(process.0, 5000) } == 0 {
        Err(reason)
    } else {
        Err("H5_WORKER_STOP_UNCONFIRMED".into())
    }
}

fn drain(pipe: &OwnedHandle, diagnostics: &mut Vec<u8>) -> Result<(), String> {
    let mut buffer = [0; 4096];
    loop {
        let mut available = 0;
        if unsafe {
            PeekNamedPipe(
                pipe.0,
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        } == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(109) {
                return Ok(());
            } // ERROR_BROKEN_PIPE
            return Err(format!("H5_WORKER_DIAGNOSTICS: {error}"));
        }
        if available == 0 {
            return Ok(());
        }
        if diagnostics.len() + available as usize > MAX_DIAGNOSTICS {
            return Err("H5_WORKER_DIAGNOSTICS_LIMIT".into());
        }
        let mut count = 0;
        let read = available.min(buffer.len() as u32);
        win(
            unsafe {
                ReadFile(
                    pipe.0,
                    buffer.as_mut_ptr().cast(),
                    read,
                    &mut count,
                    null_mut(),
                )
            },
            "H5_WORKER_DIAGNOSTICS",
        )?;
        if count == 0 {
            return Ok(());
        }
        diagnostics.extend_from_slice(&buffer[..count as usize]);
    }
}

fn verify_token(process: Handle, sid: Sid) -> Result<(), String> {
    let mut token: Handle = null_mut();
    win(
        unsafe { OpenProcessToken(process, 8, &mut token) },
        "H5_WORKER_OPEN_TOKEN",
    )?;
    let token = OwnedHandle(token);
    let mut length = 0;
    let mut app_container = 0_u32;
    win(
        unsafe {
            GetTokenInformation(
                token.0,
                29,
                (&mut app_container as *mut u32).cast(),
                4,
                &mut length,
            )
        },
        "H5_WORKER_TOKEN_CONTAINER",
    )?;
    let mut actual_sid = [0_usize; 12];
    win(
        unsafe {
            GetTokenInformation(
                token.0,
                31,
                actual_sid.as_mut_ptr().cast(),
                size_of_val(&actual_sid) as u32,
                &mut length,
            )
        },
        "H5_WORKER_TOKEN_SID",
    )?;
    let mut capability = [0_usize; 32];
    win(
        unsafe {
            GetTokenInformation(
                token.0,
                30,
                capability.as_mut_ptr().cast(),
                size_of_val(&capability) as u32,
                &mut length,
            )
        },
        "H5_WORKER_TOKEN_CAPABILITIES",
    )?;
    if app_container != 1
        || capability[0] as u32 != 0
        || actual_sid[0] == 0
        || unsafe { EqualSid(actual_sid[0] as Sid, sid) } == 0
    {
        return Err("H5_WORKER_BAD_TOKEN".into());
    }
    Ok(())
}

fn pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    let mut read = null_mut();
    let mut write = null_mut();
    let mut security = SecurityAttributes {
        size: size_of::<SecurityAttributes>() as u32,
        descriptor: null_mut(),
        inherit: 1,
    };
    win(
        unsafe { CreatePipe(&mut read, &mut write, &mut security, 8192) },
        "H5_WORKER_PIPE",
    )?;
    Ok((OwnedHandle(read), OwnedHandle(write)))
}

fn inherit(handle: Handle, allowed: bool) -> Result<(), String> {
    win(
        unsafe { SetHandleInformation(handle, 1, u32::from(allowed)) },
        "H5_WORKER_PIPE_INHERITANCE",
    )
}

fn job() -> Result<OwnedHandle, String> {
    let raw = unsafe { CreateJobObjectW(null_mut(), null()) };
    if raw.is_null() {
        return Err(last_error("H5_WORKER_JOB"));
    }
    let job = OwnedHandle(raw);
    let mut limits: ExtendedLimits = unsafe { zeroed() };
    limits.basic.flags = 0x2108; // KILL_ON_JOB_CLOSE | PROCESS_MEMORY | ACTIVE_PROCESS
    limits.basic.active_processes = 1;
    limits.process_memory = 512 * 1024 * 1024;
    win(
        unsafe {
            SetInformationJobObject(
                raw,
                9,
                (&mut limits as *mut ExtendedLimits).cast(),
                size_of::<ExtendedLimits>() as u32,
            )
        },
        "H5_WORKER_JOB_LIMITS",
    )?;
    Ok(job)
}

fn grant(path: &Path, sid: Sid, access: u32, descendants: bool) -> Result<(), String> {
    let mut name = wide(path.as_os_str())?;
    let mut acl = null_mut();
    let mut security = null_mut();
    code(
        unsafe {
            GetNamedSecurityInfoW(
                name.as_mut_ptr(),
                1,
                4,
                null_mut(),
                null_mut(),
                &mut acl,
                null_mut(),
                &mut security,
            )
        },
        "H5_WORKER_READ_ACL",
    )?;
    let _security = Local(security);
    let mut entry = ExplicitAccess {
        access,
        mode: 1,
        inheritance: if descendants { 3 } else { 0 },
        trustee: Trustee {
            multiple: null_mut(),
            operation: 0,
            form: 0,
            kind: 0,
            name: sid.cast(),
        },
    };
    let mut updated = null_mut();
    code(
        unsafe { SetEntriesInAclW(1, &mut entry, acl, &mut updated) },
        "H5_WORKER_BUILD_ACL",
    )?;
    let updated = Local(updated);
    code(
        unsafe {
            SetNamedSecurityInfoW(
                name.as_mut_ptr(),
                1,
                4,
                null_mut(),
                null_mut(),
                updated.0,
                null_mut(),
            )
        },
        "H5_WORKER_WRITE_ACL",
    )
}

fn create_writable(path: &Path) -> Result<(), String> {
    let name = wide(path.as_os_str())?;
    let label = wide(OsStr::new("S:(ML;OICI;NW;;;LW)"))?;
    let mut descriptor = null_mut();
    win(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                label.as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            )
        },
        "H5_WORKER_LOW_LABEL",
    )?;
    let descriptor = Local(descriptor);
    let mut security = SecurityAttributes {
        size: size_of::<SecurityAttributes>() as u32,
        descriptor: descriptor.0,
        inherit: 0,
    };
    win(
        unsafe { CreateDirectoryW(name.as_ptr(), &mut security) },
        "H5_WORKER_CREATE_WRITABLE",
    )
}

struct Profile {
    name: Vec<u16>,
    sid: Sid,
}
impl Profile {
    fn create() -> Result<Self, String> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = wide(OsStr::new(&format!("GameGen.H5.{id}")))?;
        let mut sid = null_mut();
        let status = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null_mut(),
                0,
                &mut sid,
            )
        };
        if status < 0 || sid.is_null() {
            return Err(format!("H5_WORKER_CREATE_PROFILE: {status:#x}"));
        }
        Ok(Self { name, sid })
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        unsafe {
            FreeSid(self.sid);
            DeleteAppContainerProfile(self.name.as_ptr());
        }
    }
}

struct OwnedHandle(Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

struct Attributes(Vec<usize>);
impl Attributes {
    fn new(count: u32) -> Result<Self, String> {
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(last_error("H5_WORKER_ATTRIBUTE_SIZE"));
        }
        let mut storage = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
        win(
            unsafe {
                InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
            },
            "H5_WORKER_ATTRIBUTES",
        )?;
        Ok(Self(storage))
    }
    fn pointer(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }
    fn update<T>(&mut self, id: usize, value: &T) -> Result<(), String> {
        win(
            unsafe {
                UpdateProcThreadAttribute(
                    self.pointer(),
                    0,
                    id,
                    (value as *const T).cast(),
                    size_of::<T>(),
                    null_mut(),
                    null_mut(),
                )
            },
            "H5_WORKER_ATTRIBUTE",
        )
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.pointer());
        }
    }
}

fn error_text(error: io::Error) -> String {
    format!("H5_WORKER_PATH: {error}")
}
fn last_error(action: &str) -> String {
    format!("{action}: {}", io::Error::last_os_error())
}
fn win(result: i32, action: &str) -> Result<(), String> {
    if result == 0 {
        Err(last_error(action))
    } else {
        Ok(())
    }
}
fn code(result: u32, action: &str) -> Result<(), String> {
    if result == 0 {
        Ok(())
    } else {
        Err(format!(
            "{action}: {}",
            io::Error::from_raw_os_error(result as i32)
        ))
    }
}

#[repr(C)]
struct SecurityAttributes {
    size: u32,
    descriptor: *mut c_void,
    inherit: i32,
}
#[repr(C)]
struct SecurityCapabilities {
    sid: Sid,
    capabilities: *mut c_void,
    count: u32,
    reserved: u32,
}
#[repr(C)]
struct Startup {
    size: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    x_chars: u32,
    y_chars: u32,
    fill: u32,
    flags: u32,
    show: u16,
    reserved_len: u16,
    reserved_data: *mut u8,
    stdin: Handle,
    stdout: Handle,
    stderr: Handle,
}
#[repr(C)]
struct StartupEx {
    info: Startup,
    attributes: *mut c_void,
}
#[repr(C)]
struct ProcessInfo {
    process: Handle,
    thread: Handle,
    pid: u32,
    tid: u32,
}
#[repr(C)]
struct BasicLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    min_ws: usize,
    max_ws: usize,
    active_processes: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
}
#[repr(C)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process: usize,
    peak_job: usize,
}
#[repr(C)]
struct Trustee {
    multiple: *mut Trustee,
    operation: i32,
    form: i32,
    kind: i32,
    name: *mut u16,
}
#[repr(C)]
struct ExplicitAccess {
    access: u32,
    mode: i32,
    inheritance: u32,
    trustee: Trustee,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CloseHandle(handle: Handle) -> i32;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
    fn CreatePipe(
        read: *mut Handle,
        write: *mut Handle,
        attributes: *mut SecurityAttributes,
        size: u32,
    ) -> i32;
    fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
    fn PeekNamedPipe(
        handle: Handle,
        buffer: *mut c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        remaining: *mut u32,
    ) -> i32;
    fn ReadFile(
        handle: Handle,
        buffer: *mut c_void,
        size: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn GetWindowsDirectoryW(directory: *mut u16, count: u32) -> u32;
    fn CreateDirectoryW(path: *const u16, attributes: *mut SecurityAttributes) -> i32;
    fn CreateJobObjectW(attributes: *mut SecurityAttributes, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: i32, data: *mut c_void, length: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn TerminateJobObject(job: Handle, code: u32) -> i32;
    fn InitializeProcThreadAttributeList(
        attributes: *mut c_void,
        count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        attributes: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        returned: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(attributes: *mut c_void);
    fn CreateProcessW(
        application: *const u16,
        command: *mut u16,
        process_security: *mut c_void,
        thread_security: *mut c_void,
        inherit: i32,
        flags: u32,
        environment: *mut c_void,
        cwd: *const u16,
        startup: *mut Startup,
        info: *mut ProcessInfo,
    ) -> i32;
    fn ResumeThread(thread: Handle) -> u32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn TerminateProcess(process: Handle, code: u32) -> i32;
    fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn GetNamedSecurityInfoW(
        name: *mut u16,
        object: i32,
        info: u32,
        owner: *mut Sid,
        group: *mut Sid,
        dacl: *mut *mut c_void,
        sacl: *mut *mut c_void,
        descriptor: *mut *mut c_void,
    ) -> u32;
    fn SetNamedSecurityInfoW(
        name: *mut u16,
        object: i32,
        info: u32,
        owner: Sid,
        group: Sid,
        dacl: *mut c_void,
        sacl: *mut c_void,
    ) -> u32;
    fn SetEntriesInAclW(
        count: u32,
        entries: *mut ExplicitAccess,
        old_acl: *mut c_void,
        acl: *mut *mut c_void,
    ) -> u32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        version: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: i32,
        data: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    fn EqualSid(left: Sid, right: Sid) -> i32;
    fn FreeSid(sid: Sid) -> *mut c_void;
}

#[link(name = "userenv")]
unsafe extern "system" {
    fn CreateAppContainerProfile(
        name: *const u16,
        display: *const u16,
        description: *const u16,
        capabilities: *mut c_void,
        count: u32,
        sid: *mut Sid,
    ) -> i32;
    fn DeleteAppContainerProfile(name: *const u16) -> i32;
}
