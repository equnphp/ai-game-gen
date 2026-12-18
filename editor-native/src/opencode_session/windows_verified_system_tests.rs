//! 真实 Windows 进程、Job 与回环 TCP 的系统用例；子进程只返回固定响应，不启动 OpenCode。
use super::*;
use crate::opencode_session::{ServiceStoreBinding, VerifiedService, WindowsVerifiedService};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::Duration;

const CHILD_KEY: &str = "GG_OPENCODE_ENDPOINT_TEST_PORT_FILE";
const CHILD_TEST: &str = "opencode_session::windows_verified::system_tests::managed_endpoint_child_server";

#[repr(C)]
#[derive(Default)]
struct StartupInfo {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32, y: u32, width: u32, height: u32,
    x_chars: u32, y_chars: u32, fill: u32, flags: u32,
    show: u16, reserved_size: u16, reserved_bytes: *mut u8,
    stdin: Handle, stdout: Handle, stderr: Handle,
}

#[repr(C)]
struct ProcessInfo {
    process: Handle, thread: Handle, pid: u32, _tid: u32,
}

#[repr(C)]
struct BasicLimit {
    process_time: i64, job_time: i64, limit_flags: u32,
    minimum_working: usize, maximum_working: usize, active_processes: u32,
    affinity: usize, priority: u32, scheduling: u32,
}

#[repr(C)]
struct IoCounters {
    read_ops: u64, write_ops: u64, other_ops: u64,
    read_transfer: u64, write_transfer: u64, other_transfer: u64,
}

#[repr(C)]
struct ExtendedLimit {
    basic: BasicLimit, io: IoCounters,
    process_memory: usize, job_memory: usize,
    peak_process_memory: usize, peak_job_memory: usize,
}

// 测试专用 Win32 ABI 与宿主私有类型分别声明，仅在本模块抑制重复链接名提示。
#[allow(clashing_extern_declarations)]
unsafe extern "system" {
    #[link_name = "CreateProcessW"]
    fn test_create_process(application: *const u16, command: *mut u16, process_attributes: *mut c_void,
                           thread_attributes: *mut c_void, inherit: i32, flags: u32, environment: *const u16,
                           directory: *const u16, startup: *mut StartupInfo, info: *mut ProcessInfo) -> i32;
    #[link_name = "CreateJobObjectW"]
    fn test_create_job(attributes: *mut c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, information_class: i32, information: *mut c_void, length: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn ResumeThread(thread: Handle) -> u32;
    fn TerminateJobObject(job: Handle, code: u32) -> i32;
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn environment(port_file: &PathBuf) -> Vec<u16> {
    let mut block = Vec::new();
    for (key, value) in std::env::vars_os().filter(|(key, _)| key != CHILD_KEY) {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.extend(std::ffi::OsStr::new(CHILD_KEY).encode_wide());
    block.push(b'=' as u16);
    block.extend(port_file.as_os_str().encode_wide());
    block.push(0);
    block.push(0);
    block
}

fn binding() -> ServiceStoreBinding {
    ServiceStoreBinding {
        local_principal_id: "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f".into(),
        local_project_id: "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f".into(),
        service_store_id: "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f".into(),
        component_version_hash: "sha256:1111111111111111111111111111111111111111111111111111111111111111".into(),
        executable_hash: "sha256:2222222222222222222222222222222222222222222222222222222222222222".into(),
        effective_config_hash: "sha256:3333333333333333333333333333333333333333333333333333333333333333".into(),
        network_policy_hash: "sha256:4444444444444444444444444444444444444444444444444444444444444444".into(),
        tool_policy_hash: "sha256:5555555555555555555555555555555555555555555555555555555555555555".into(),
    }
}

#[test]
fn managed_endpoint_child_server() {
    let Some(port_file) = std::env::var_os(CHILD_KEY) else { return };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let SocketAddr::V4(address) = listener.local_addr().unwrap() else { panic!("IPv4") };
    fs::write(PathBuf::from(port_file), address.port().to_string()).unwrap();
    for _ in 0..2 {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut request = [0u8; 4096];
        let mut length = 0;
        loop {
            let count = stream.read(&mut request[length..]).unwrap();
            assert!(count > 0 && length + count <= request.len());
            length += count;
            if request[..length].windows(4).any(|part| part == b"\r\n\r\n") { break }
        }
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK").unwrap();
    }
}

#[test]
fn real_process_job_and_tcp_owner_are_verified() {
    // 本用例的子进程只用于固定回环 HTTP；Job 终止始终回收测试进程。
    let port_file = std::env::temp_dir().join(format!("gg-opencode-endpoint-{}.port", std::process::id()));
    let _ = fs::remove_file(&port_file);
    let exe = std::env::current_exe().unwrap();
    let mut command = wide(format!("\"{}\" --exact {CHILD_TEST} --nocapture --test-threads=1", exe.display()).as_str());
    let env = environment(&port_file);
    let mut startup: StartupInfo = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<StartupInfo>() as u32;
    startup.flags = 0x100; // STARTF_USESHOWWINDOW
    startup.show = 0; // 隐藏启动，不占用用户桌面。
    let job = unsafe { test_create_job(null_mut(), null()) };
    assert!(!job.is_null());
    let job = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(job) };
    // 即使测试断言失败，Job 关闭也会终止测试子进程，避免留下占用的测试 EXE。
    let mut limits: ExtendedLimit = unsafe { std::mem::zeroed() };
    limits.basic.limit_flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    assert_ne!(unsafe {
        SetInformationJobObject(job.as_raw_handle(), 9, &mut limits as *mut ExtendedLimit as *mut c_void,
                                std::mem::size_of::<ExtendedLimit>() as u32)
    }, 0, "设置 Job 自动回收失败: {}", std::io::Error::last_os_error());
    let mut info: ProcessInfo = unsafe { std::mem::zeroed() };
    let created = unsafe {
        test_create_process(null(), command.as_mut_ptr(), null_mut(), null_mut(), 0,
                       0x4 | 0x08000000 | 0x400, env.as_ptr(), null(), &mut startup, &mut info)
    };
    assert_ne!(created, 0, "CreateProcessW: {}", std::io::Error::last_os_error());
    let process = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(info.process) };
    let thread = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(info.thread) };
    let other_job = unsafe { test_create_job(null_mut(), null()) };
    assert!(!other_job.is_null());
    let other_job = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(other_job) };
    let mut creation = FileTime::default();
    let mut exit = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    assert_ne!(unsafe {
        GetProcessTimes(process.as_raw_handle(), &mut creation, &mut exit, &mut kernel, &mut user)
    }, 0);
    let created_at = (u64::from(creation.high) << 32) | u64::from(creation.low);
    assert_ne!(unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) }, 0);
    assert_ne!(unsafe { ResumeThread(thread.as_raw_handle()) }, u32::MAX);

    let deadline = Instant::now() + Duration::from_secs(15);
    let port = loop {
        if let Ok(text) = fs::read_to_string(&port_file)
            && let Ok(port) = text.parse::<u16>() { break port }
        assert!(Instant::now() < deadline, "测试子进程未写出监听端口");
        std::thread::sleep(Duration::from_millis(20));
    };
    let endpoint = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);

    assert_eq!(unsafe {
        WindowsEndpoint::from_managed_host(process.as_handle(), other_job.as_handle(), info.pid, created_at, endpoint)
    }.map(|_| ()).unwrap_err(), "OPENCODE_ENDPOINT_UNVERIFIED");
    assert_eq!(unsafe {
        WindowsEndpoint::from_managed_host(process.as_handle(), job.as_handle(), info.pid, created_at + 1, endpoint)
    }.map(|_| ()).unwrap_err(), "OPENCODE_ENDPOINT_UNVERIFIED");

    binding().validate().unwrap();
    let service = || unsafe {
        WindowsVerifiedService::from_managed_host(binding(), process.as_handle(), job.as_handle(), info.pid,
            created_at, endpoint, "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f", "C:\\opencode-test", "dGVzdA==")
    };
    let service = service().unwrap();
    assert_eq!(service.address(), endpoint);
    assert_eq!(unsafe {
        WindowsVerifiedService::from_managed_host(binding(), process.as_handle(), job.as_handle(), info.pid,
            created_at, endpoint, "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a7f", "C:\\opencode-test", "")
    }.map(|_| ()).unwrap_err(), "OPENCODE_HTTP_BASIC_INVALID");

    let connect_deadline = Instant::now() + Duration::from_secs(15);
    let mut connected = 0;
    while connected < 2 {
        let deadline = Instant::now() + Duration::from_secs(5);
        match service.connect_verified(deadline) {
            Ok(mut stream) => {
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                stream.write_all(b"GET /global/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
                let mut response = Vec::new();
                stream.read_to_end(&mut response).unwrap();
                assert!(response.ends_with(b"OK"));
                connected += 1;
            }
            Err(error) if error == "OPENCODE_ENDPOINT_UNVERIFIED" && Instant::now() < connect_deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("受管连接失败: {error}"),
        }
    }
    assert_ne!(unsafe { TerminateJobObject(job.as_raw_handle(), 0) }, 0);
    let _ = fs::remove_file(&port_file);
}

