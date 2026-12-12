//! 通过已接收的服务代次回读健康和已绑定会话。所有上游调用均为固定 GET。

use super::{
    KnownSession, MAX_REPLY, Method, Request, Result, ServiceStoreBinding, SessionJournal,
    SessionState, health_request, messages_request, read_health, read_messages, read_session, wire,
};
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    time::{Duration, Instant},
};

const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HEADERS: usize = 16 * 1024;
const DEFAULT_MESSAGE_LIMIT: u16 = 100;

/// 受管宿主提供同一槽、同一代的不可变身份和凭据。每次连接必须在返回前核对
/// 监听者及已连接 TCP 四元组对应的服务端 PID、创建时间和受持有的进程身份。
pub trait VerifiedService {
    fn binding(&self) -> &ServiceStoreBinding;
    fn run_epoch(&self) -> &str;
    fn address(&self) -> SocketAddrV4;
    fn upstream_directory(&self) -> &str;
    /// 返回已核连接，失败仅返回脱敏错误码。
    fn connect_verified(&self, deadline: Instant) -> Result<TcpStream>;

    /// 当前代次 Basic 凭据的 Base64 部分，由宿主从固定用户名和随机密码生成。
    fn basic_token(&self) -> &str;
}

/// 本地生命周期状态与远端回读分开，待确认的原请求不会触发远端查找。
pub enum SessionLookup {
    Unrecorded,
    Prepared,
    NeedsConfirmation,
    Ready {
        session: KnownSession,
        messages: Vec<Value>,
    },
}

pub struct ReadOnlySessionClient<'a, S> {
    journal: &'a SessionJournal,
    service: &'a S,
}

impl<'a, S: VerifiedService> ReadOnlySessionClient<'a, S> {
    pub fn new(journal: &'a SessionJournal, service: &'a S) -> Self {
        Self { journal, service }
    }

    /// 只校验锁定版健康协议。进程、隔离、配置和模型就绪由宿主分别核验。
    pub fn probe(&self) -> Result<()> {
        let body = self.get(&health_request(), HEALTH_TIMEOUT)?;
        read_health(200, &body)
    }

    /// 交互式恢复默认只读取最近 100 条，不追随分页链接。
    pub fn restore_existing_default(&self, local_session_id: &str) -> Result<SessionLookup> {
        self.restore_existing(local_session_id, DEFAULT_MESSAGE_LIMIT)
    }

    /// 按本地会话键回读同一 store 中已持久绑定的远端会话。
    /// 允许会话由同一 store 的旧代次创建，实际请求只发送给当前代次。
    pub fn restore_existing(&self, local_session_id: &str, limit: u16) -> Result<SessionLookup> {
        // 非法页长在读取 journal 或发起任何请求前拒绝，不能以 0 退化为完整历史。
        if !(1..=256).contains(&limit) {
            return Err("OPENCODE_MSG_LIMIT_INVALID".into());
        }
        self.check_binding()?;
        let Some(stored) = self.journal.session_status(local_session_id)? else {
            return Ok(SessionLookup::Unrecorded);
        };
        let (intent, session) = match stored.state {
            SessionState::Prepared(_) => return Ok(SessionLookup::Prepared),
            SessionState::NeedsConfirmation(_) => return Ok(SessionLookup::NeedsConfirmation),
            SessionState::Known { intent, session } => (intent, session),
        };
        let messages = messages_request(&session, limit)?;
        let directory = self.service.upstream_directory();
        if directory.is_empty() {
            return Err("OPENCODE_SESSION_DIRECTORY_REQUIRED".into());
        }
        self.probe()?;
        let path = Request {
            method: Method::Get,
            relative_path: format!("/session/{}", session.upstream_id),
            body: None,
        };
        let metadata = self.get(&path, QUERY_TIMEOUT)?;
        if read_session(&intent, directory, 200, &metadata)? != session {
            return Err("OPENCODE_EXISTING_SESSION_MISMATCH".into());
        }
        let body = self.get(&messages, QUERY_TIMEOUT)?;
        let messages = read_messages(&session, 200, &body)?;
        if messages.len() > usize::from(limit) {
            return Err("OPENCODE_MSG_LIMIT_EXCEEDED".into());
        }
        Ok(SessionLookup::Ready { session, messages })
    }

    fn check_binding(&self) -> Result<()> {
        if self.service.binding() != self.journal.binding() {
            return Err("OPENCODE_STORE_BINDING_MISMATCH".into());
        }
        Ok(())
    }

    fn check_epoch(&self) -> Result<()> {
        self.check_binding()?;
        let epoch = self.service.run_epoch();
        if !wire::uuid(epoch) || self.journal.recorded_epoch()?.as_deref() != Some(epoch) {
            return Err("OPENCODE_RUN_EPOCH_STALE".into());
        }
        Ok(())
    }

    /// 生命周期 POST 与 GET 使用同一端点、代次和凭据核验，响应仍须是 JSON。
    pub(super) fn post(&self, request: &Request, timeout: Duration) -> Result<Vec<u8>> {
        self.post_request(request, timeout, false)
    }

    /// prompt_async 只返回 204；该方法不读取或伪造 JSON 模型结果。
    pub(super) fn post_no_content(&self, request: &Request, timeout: Duration) -> Result<()> {
        self.post_request(request, timeout, true).map(|_| ())
    }

    fn post_request(
        &self,
        request: &Request,
        timeout: Duration,
        allow_204: bool,
    ) -> Result<Vec<u8>> {
        self.check_epoch()?;
        let addr = self.service.address();
        if addr.ip() != &Ipv4Addr::LOCALHOST || addr.port() == 0 {
            return Err("OPENCODE_HTTP_ENDPOINT_INVALID".into());
        }
        let body = request.body().ok_or("OPENCODE_HTTP_ROUTE_DENIED")?;
        if request.method() != Method::Post || body.is_empty() || body.len() > 65_536 {
            return Err("OPENCODE_HTTP_ROUTE_DENIED".into());
        }
        let deadline = Instant::now() + timeout;
        let stream = self.service.connect_verified(deadline)?;
        let io_error = |_| "OPENCODE_HTTP_ENDPOINT_INVALID";
        if stream.peer_addr().map_err(io_error)? != SocketAddr::V4(addr)
            || !matches!(stream.local_addr().map_err(io_error)?, SocketAddr::V4(local)
                if local.ip() == &Ipv4Addr::LOCALHOST)
        {
            return Err("OPENCODE_HTTP_ENDPOINT_INVALID".into());
        }
        self.check_epoch()?;
        stream.set_nonblocking(false).map_err(http_io)?;
        let token = self.service.basic_token();
        if token.is_empty()
            || token.len() > 1024
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
        {
            return Err("OPENCODE_HTTP_BASIC_INVALID".into());
        }
        let mut socket = DeadlineSocket { stream, deadline };
        write!(socket,
            "POST {} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Basic {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
            request.relative_path(), body.len()).map_err(http_io)?;
        socket.write_all(body).map_err(http_io)?;
        let body = read_response(&mut BufReader::new(socket), allow_204)?;
        self.check_epoch()?;
        Ok(body)
    }
    pub(super) fn get(&self, request: &Request, timeout: Duration) -> Result<Vec<u8>> {
        self.check_epoch()?;
        let addr = self.service.address();
        if addr.ip() != &Ipv4Addr::LOCALHOST || addr.port() == 0 {
            return Err("OPENCODE_HTTP_ENDPOINT_INVALID".into());
        }
        if request.method() != Method::Get || request.body().is_some() {
            return Err("OPENCODE_HTTP_ROUTE_DENIED".into());
        }
        let deadline = Instant::now() + timeout;
        // 每个 GET 独占一次连接，先核对实际端点，再写入 Basic 请求。
        let stream = self.service.connect_verified(deadline)?;
        let io_error = |_| "OPENCODE_HTTP_ENDPOINT_INVALID";
        if stream.peer_addr().map_err(io_error)? != SocketAddr::V4(addr)
            || !matches!(stream.local_addr().map_err(io_error)?, SocketAddr::V4(local)
                if local.ip() == &Ipv4Addr::LOCALHOST)
        {
            return Err("OPENCODE_HTTP_ENDPOINT_INVALID".into());
        }
        self.check_epoch()?;
        stream.set_nonblocking(false).map_err(http_io)?;
        let token = self.service.basic_token();
        if token.is_empty()
            || token.len() > 1024
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            return Err("OPENCODE_HTTP_BASIC_INVALID".into());
        }
        let mut socket = DeadlineSocket { stream, deadline };
        write!(
            socket,
            "GET {} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Basic {token}\r\nAccept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
            request.relative_path(),
        )
        .map_err(http_io)?;
        let body = read_response(&mut BufReader::new(socket), false)?;
        self.check_epoch()?;
        Ok(body)
    }
}

// 内核读写超时随剩余预算缩小，响应持续缓慢到达也不能延长一次请求。
struct DeadlineSocket {
    stream: TcpStream,
    deadline: Instant,
}

impl DeadlineSocket {
    fn remaining(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| io::ErrorKind::TimedOut.into())
    }
}

impl Read for DeadlineSocket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.remaining()?))?;
        self.stream.read(buffer)
    }
}

impl Write for DeadlineSocket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn http_io(error: io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "OPENCODE_HTTP_TIMEOUT",
        io::ErrorKind::UnexpectedEof => "OPENCODE_HTTP_INVALID_RESPONSE",
        _ => "OPENCODE_HTTP_IO",
    }
}

// 只接收 JSON 响应。分别限定首部、分块元数据和去帧后的字节数。
fn read_response(input: &mut impl BufRead, allow_204: bool) -> Result<Vec<u8>> {
    let mut budget = MAX_HEADERS;
    let status = read_line(input, &mut budget)?;
    let mut words = status.splitn(3, ' ');
    if !matches!(words.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
        return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
    }
    let code = words
        .next()
        .filter(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|code| code.parse::<u16>().ok());
    match code {
        Some(200) => {}
        Some(204) if allow_204 => {}
        Some(300..=399) => return Err("OPENCODE_HTTP_REDIRECT".into()),
        Some(401 | 403) => return Err("OPENCODE_HTTP_AUTH_REJECTED".into()),
        Some(404) => return Err("OPENCODE_HTTP_NOT_FOUND".into()),
        Some(_) => return Err("OPENCODE_RESPONSE_NOT_CONFIRMED".into()),
        None => return Err("OPENCODE_HTTP_INVALID_RESPONSE".into()),
    }
    let mut length = None;
    let mut chunked = false;
    let mut json = false;
    loop {
        let line = read_line(input, &mut budget)?;
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or("OPENCODE_HTTP_INVALID_RESPONSE")?;
        if name.is_empty() || name.starts_with([' ', '\t']) || name.ends_with([' ', '\t']) {
            return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
        }
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
            }
            length = Some(
                value
                    .parse::<usize>()
                    .map_err(|_| "OPENCODE_HTTP_INVALID_RESPONSE")?,
            );
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            if chunked || !value.eq_ignore_ascii_case("chunked") {
                return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
            }
            chunked = true;
        } else if name.eq_ignore_ascii_case("content-encoding") {
            if !value.eq_ignore_ascii_case("identity") {
                return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
            }
        } else if name.eq_ignore_ascii_case("content-type") {
            let media_type = value.split(';').next().unwrap_or("").trim();
            if json || !media_type.eq_ignore_ascii_case("application/json") {
                return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
            }
            json = true;
        }
    }
    if (!json && code != Some(204)) || (chunked && length.is_some()) {
        return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
    }
    if code == Some(204) {
        // 204 必须无消息体；任何非零长度、分块或尾随内容都不是已受理回执。
        if chunked || length.is_some_and(|value| value != 0) {
            return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
        }
        return Ok(Vec::new());
    }
    if chunked {
        return read_chunks(input);
    }
    if let Some(length) = length {
        if length > MAX_REPLY {
            return Err("OPENCODE_HTTP_RESPONSE_TOO_LARGE".into());
        }
        let mut body = vec![0; length];
        input.read_exact(&mut body).map_err(http_io)?;
        return Ok(body);
    }
    let mut body = Vec::new();
    input
        .take((MAX_REPLY + 1) as u64)
        .read_to_end(&mut body)
        .map_err(http_io)?;
    if body.len() > MAX_REPLY {
        return Err("OPENCODE_HTTP_RESPONSE_TOO_LARGE".into());
    }
    Ok(body)
}

fn read_line(input: &mut impl BufRead, remaining: &mut usize) -> Result<String> {
    let mut bytes = Vec::new();
    let count = input
        .take((*remaining + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(http_io)?;
    if count > *remaining {
        return Err("OPENCODE_HTTP_HEADERS_TOO_LARGE".into());
    }
    *remaining -= count;
    if !bytes.ends_with(b"\r\n") {
        return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
    }
    bytes.truncate(count - 2);
    String::from_utf8(bytes).map_err(|_| "OPENCODE_HTTP_INVALID_RESPONSE".into())
}

fn read_chunks(input: &mut impl BufRead) -> Result<Vec<u8>> {
    let mut budget = MAX_HEADERS;
    let mut body = Vec::new();
    loop {
        let line = read_line(input, &mut budget)?;
        let size = line.split(';').next().unwrap_or("");
        if !size.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
        }
        let size = usize::from_str_radix(size, 16).map_err(|_| "OPENCODE_HTTP_INVALID_RESPONSE")?;
        if size == 0 {
            while !read_line(input, &mut budget)?.is_empty() {}
            return Ok(body);
        }
        let start = body.len();
        if size > MAX_REPLY - start {
            return Err("OPENCODE_HTTP_RESPONSE_TOO_LARGE".into());
        }
        body.resize(start + size, 0);
        input.read_exact(&mut body[start..]).map_err(http_io)?;
        let mut ending = [0; 2];
        input.read_exact(&mut ending).map_err(http_io)?;
        if &ending != b"\r\n" {
            return Err("OPENCODE_HTTP_INVALID_RESPONSE".into());
        }
    }
}
