//! 仅核验受管进程与 IPv4 TCP 端点；隔离和服务代次由可信宿主负责。
use std::ffi::c_void;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use std::time::{Duration, Instant};

#[cfg(all(test, target_arch = "x86_64"))]
#[path = "windows_verified_system_tests.rs"]
mod system_tests;

#[cfg(test)]
#[path = "windows_verified_tests.rs"]
mod tests;

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, String>;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const AF_INET: u32 = 2;
const TCP_TABLE_OWNER_PID_ALL: i32 = 5;
const LISTEN: u32 = 2;
const ESTABLISHED: u32 = 5;
const WAIT_TIMEOUT: u32 = 258;
const MAX_TABLE_BYTES: usize = 32 * 1024 * 1024;
const TABLE_ATTEMPTS: usize = 5;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TcpRow {
    pub(super) state: u32,
    pub(super) local_addr: u32,
    pub(super) local_port: u32,
    pub(super) remote_addr: u32,
    pub(super) remote_port: u32,
    pub(super) owner_pid: u32,
}

#[repr(C)]
#[derive(Default)]
struct FileTime { low: u32, high: u32 }

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetProcessId(process: Handle) -> u32;
    fn GetProcessTimes(process: Handle, creation: *mut FileTime, exit: *mut FileTime,
                       kernel: *mut FileTime, user: *mut FileTime) -> i32;
    fn IsProcessInJob(process: Handle, job: Handle, result: *mut i32) -> i32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
}

#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetExtendedTcpTable(table: *mut c_void, size: *mut u32, sorted: i32,
                           family: u32, class: i32, reserved: u32) -> u32;
}

fn invalid() -> String { "OPENCODE_ENDPOINT_UNVERIFIED".into() }
fn remaining(deadline: Instant) -> Result<Duration> {
    deadline.checked_duration_since(Instant::now())
        .filter(|value| !value.is_zero()).ok_or_else(|| "OPENCODE_HTTP_TIMEOUT".into())
}
fn address(value: u32) -> Ipv4Addr { Ipv4Addr::from(value.to_ne_bytes()) }
fn port(value: u32) -> u16 { u16::from_be(value as u16) }

// 句柄读取失败、PID 复用、创建时间不符及退出中的进程都不产生连接授权。
fn process_matches(valid: bool, in_job: bool, pid: u32, actual_pid: u32, created: u64, actual_created: u64) -> bool {
    valid && in_job && pid != 0 && created != 0 && pid == actual_pid && created == actual_created
}

/// 只认唯一、精确回环监听；同端口通配监听或歧义均拒绝。
pub(super) fn listener_matches(rows: &[TcpRow], endpoint: SocketAddrV4, pid: u32) -> bool {
    if *endpoint.ip() != Ipv4Addr::LOCALHOST || endpoint.port() == 0 || pid == 0 { return false; }
    let mut matches = 0;
    for row in rows.iter().filter(|row| row.state == LISTEN && port(row.local_port) == endpoint.port()) {
        if address(row.local_addr) != *endpoint.ip() || row.owner_pid != pid { return false; }
        matches += 1;
    }
    matches == 1
}

/// 用服务端方向的反向四元组核对已经连接的 socket。
pub(super) fn connection_matches(rows: &[TcpRow], endpoint: SocketAddrV4, client: SocketAddrV4, pid: u32) -> bool {
    if *endpoint.ip() != Ipv4Addr::LOCALHOST || *client.ip() != Ipv4Addr::LOCALHOST
        || endpoint.port() == 0 || client.port() == 0 || pid == 0 { return false; }
    let mut matches = 0;
    for row in rows.iter().filter(|row| row.state == ESTABLISHED
        && address(row.local_addr) == *endpoint.ip() && port(row.local_port) == endpoint.port()
        && address(row.remote_addr) == *client.ip() && port(row.remote_port) == client.port()) {
        if row.owner_pid != pid { return false; }
        matches += 1;
    }
    matches == 1
}

fn tcp_rows(deadline: Instant) -> Result<Vec<TcpRow>> {
    let mut size = 0u32;
    remaining(deadline)?;
    let status = unsafe { GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) };
    if status != ERROR_INSUFFICIENT_BUFFER { return Err(invalid()); }
    for _ in 0..TABLE_ATTEMPTS {
        remaining(deadline)?;
        let bytes = size as usize;
        if !(4..=MAX_TABLE_BYTES).contains(&bytes) { return Err(invalid()); }
        // 用 u32 存储获得 Windows TCP 行所需的对齐，返回长度仍按字节验证。
        let mut storage = vec![0u32; bytes.div_ceil(4)];
        let mut available = bytes as u32;
        let status = unsafe { GetExtendedTcpTable(storage.as_mut_ptr().cast(), &mut available, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) };
        if status == ERROR_INSUFFICIENT_BUFFER { size = available; continue; }
        if status != 0 || available as usize > bytes || available < 4 { return Err(invalid()); }
        let count = storage[0] as usize;
        let required = count.checked_mul(std::mem::size_of::<TcpRow>())
            .and_then(|n| n.checked_add(4)).ok_or_else(invalid)?;
        if required > available as usize { return Err(invalid()); }
        let mut result = Vec::with_capacity(count);
        for index in 0..count {
            let offset = 4 + index * std::mem::size_of::<TcpRow>();
            // 表头偏移遵循 MIB_TCPTABLE_OWNER_PID；不依赖行指针对齐。
            result.push(unsafe { (storage.as_ptr().cast::<u8>().add(offset).cast::<TcpRow>()).read_unaligned() });
        }
        remaining(deadline)?;
        return Ok(result);
    }
    Err(invalid())
}

/// 借用宿主保持打开的进程和 Job 句柄，不管理其生命周期。
pub struct WindowsEndpoint<'a> {
    process: BorrowedHandle<'a>,
    job: BorrowedHandle<'a>,
    pid: u32,
    creation_time: u64,
    endpoint: SocketAddrV4,
}

impl<'a> WindowsEndpoint<'a> {
    /// # 安全约束
    /// 仅受信宿主可调用：它须从已核安装启动并持有同一进程和 Job，完成
    /// AppContainer、句柄继承、Job 限制、WFP 及代次/凭据绑定，且在本对象
    /// 存续期保持这些条件。IPv6 与其他端口监听、本机网络隔离亦须由宿主核验；
    /// 此模块只核当前 IPv4 端口。不得传入从 PID、普通全局服务取得的身份。
    /// 本函数不验证以上隔离条件，也不提供 VerifiedService 实现。
    pub unsafe fn from_managed_host(process: BorrowedHandle<'a>, job: BorrowedHandle<'a>,
        pid: u32, creation_time: u64, endpoint: SocketAddrV4) -> Result<Self> {
        if pid == 0 || creation_time == 0 || *endpoint.ip() != Ipv4Addr::LOCALHOST || endpoint.port() == 0 {
            return Err(invalid());
        }
        let value = Self { process, job, pid, creation_time, endpoint };
        value.check_process()?;
        Ok(value)
    }

    fn check_process(&self) -> Result<()> {
        let process = self.process.as_raw_handle();
        let job = self.job.as_raw_handle();
        let mut creation = FileTime::default();
        let mut exit = FileTime::default();
        let mut kernel = FileTime::default();
        let mut user = FileTime::default();
        let mut in_job = 0;
        let actual_pid = unsafe { GetProcessId(process) };
        let valid = unsafe {
            WaitForSingleObject(process, 0) == WAIT_TIMEOUT
                && GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) != 0
                && IsProcessInJob(process, job, &mut in_job) != 0
        };
        let timestamp = (u64::from(creation.high) << 32) | u64::from(creation.low);
        if !process_matches(valid, in_job != 0, self.pid, actual_pid, self.creation_time, timestamp) {
            return Err(invalid());
        }
        Ok(())
    }

    /// 受管服务从同一已核端点构造 HTTP 请求，不重新解析或改变地址。
    pub fn address(&self) -> SocketAddrV4 {
        self.endpoint
    }

    /// 建连前后核验；此方法不发送请求、Basic 凭据或其他字节。
    pub fn connect_verified(&self, deadline: Instant) -> Result<TcpStream> {
        remaining(deadline)?;
        self.check_process()?;
        if !listener_matches(&tcp_rows(deadline)?, self.endpoint, self.pid) { return Err(invalid()); }
        self.check_process()?;
        let stream = TcpStream::connect_timeout(&SocketAddr::V4(self.endpoint), remaining(deadline)?)
            .map_err(|_| invalid())?;
        let peer = stream.peer_addr().map_err(|_| invalid())?;
        let local = stream.local_addr().map_err(|_| invalid())?;
        let SocketAddr::V4(client) = local else { return Err(invalid()); };
        if peer != SocketAddr::V4(self.endpoint) || !connection_matches(&tcp_rows(deadline)?, self.endpoint, client, self.pid) {
            return Err(invalid());
        }
        self.check_process()?;
        remaining(deadline)?;
        Ok(stream)
    }
}
