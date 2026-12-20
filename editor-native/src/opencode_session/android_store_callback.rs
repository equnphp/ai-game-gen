//! 生产宿主反向 Binder 回调的有界通道。Java/JNI 只投递身份、原字节和独占 FD，不接触 SQLite。

use super::{Result, android_store_binder::CallbackOrigin, android_wire as wire};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    time::Instant,
};
use uuid::Uuid;

#[cfg(unix)]
pub type CallbackCandidate = std::os::fd::OwnedFd;
// Windows 主机仅编译和测试队列协议；真实 Android FD 只走 unix 分支。
#[cfg(windows)]
pub type CallbackCandidate = std::fs::File;

const QUEUE_CAPACITY: usize = 1;
const MAX_IMAGE: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallbackOperation {
    Confirm,
    Checkout,
    Publish,
    Release,
}

#[derive(Debug)]
pub struct CallbackReply {
    pub envelope: Vec<u8>,
    /// 仅 checkout 可携带已提交映像；JNI 在当前 Binder 栈转换为只读管道。
    pub image: Option<Vec<u8>>,
    deadline: Option<Instant>,
}

impl CallbackReply {
    pub fn deadline(&self) -> Instant {
        self.deadline.unwrap_or_else(Instant::now)
    }
    pub fn new(envelope: Vec<u8>, image: Option<Vec<u8>>) -> Result<Self> {
        if envelope.is_empty() || envelope.len() > wire::MAX_ENVELOPE
            || image.as_ref().is_some_and(|bytes| bytes.len() > MAX_IMAGE)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(Self { envelope, image, deadline: None })
    }
}

#[derive(Debug)]
pub struct CallbackInvocation {
    operation: CallbackOperation,
    origin: CallbackOrigin,
    request: Vec<u8>,
    candidate: Option<CallbackCandidate>,
    deadline: Instant,
    in_flight: Arc<AtomicBool>,
    reply: SyncSender<std::result::Result<CallbackReply, String>>,
}

impl Drop for CallbackInvocation {
    fn drop(&mut self) {
        self.in_flight.store(false, Ordering::Release);
    }
}

impl CallbackInvocation {
    pub fn operation(&self) -> CallbackOperation { self.operation }
    pub fn origin(&self) -> CallbackOrigin { self.origin }
    pub fn request(&self) -> &[u8] { &self.request }
    pub fn deadline(&self) -> Instant { self.deadline }

    /// FD 只交出一次；槽线程必须在本次操作截止前读完并关闭。
    pub fn take_candidate(&mut self) -> Option<CallbackCandidate> { self.candidate.take() }

    pub fn reply(self, result: Result<CallbackReply>) {
        // 接收端已超时或撤权时丢弃回复，不让迟到结果恢复连接。
        let _ = self.reply.send(result);
    }
}

struct Channel {
    sender: SyncSender<CallbackInvocation>,
    revoked: Arc<AtomicBool>,
    deadline: Arc<Mutex<Option<Instant>>>,
    in_flight: Arc<AtomicBool>,
}

/// 由唯一存储槽线程持有并析构。JNI 端只保留弱化为 UUID 的查表键和发送端。
pub struct CallbackQueue {
    id: Uuid,
    receiver: Receiver<CallbackInvocation>,
    revoked: Arc<AtomicBool>,
    deadline: Arc<Mutex<Option<Instant>>>,
}

static CHANNELS: OnceLock<Mutex<HashMap<Uuid, Channel>>> = OnceLock::new();

fn channels() -> &'static Mutex<HashMap<Uuid, Channel>> {
    CHANNELS.get_or_init(|| Mutex::new(HashMap::new()))
}

impl CallbackQueue {
    pub fn register() -> Result<Self> {
        let revoked = Arc::new(AtomicBool::new(false));
        let deadline = Arc::new(Mutex::new(None));
        let in_flight = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = sync_channel(QUEUE_CAPACITY);
        let id = Uuid::new_v4();
        let mut channels = channels().lock().map_err(|_| wire::UNAVAILABLE)?;
        if channels.contains_key(&id) {
            return Err(wire::UNAVAILABLE.into());
        }
        channels.insert(id, Channel {
            sender,
            revoked: Arc::clone(&revoked),
            deadline: Arc::clone(&deadline),
            in_flight: Arc::clone(&in_flight),
        });
        Ok(Self { id, receiver, revoked, deadline })
    }

    pub fn id(&self) -> Uuid { self.id }
    pub fn revoked(&self) -> bool { self.revoked.load(Ordering::Acquire) }

    /// 外层 Service 调用前登记同一绝对截止，禁止每笔回调重新获得完整超时。
    pub fn arm(&self, deadline: Instant) -> Result<()> {
        if self.revoked() || deadline <= Instant::now() {
            return Err(wire::TIMEOUT.into());
        }
        let mut value = self.deadline.lock().map_err(|_| wire::UNAVAILABLE)?;
        *value = Some(deadline);
        Ok(())
    }

    pub fn disarm(&self) {
        if let Ok(mut value) = self.deadline.lock() {
            *value = None;
        }
    }

    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        self.disarm();
    }

    pub fn recv_timeout(&self, deadline: Instant) -> Result<CallbackInvocation> {
        if self.revoked() {
            return Err(wire::STALE_EPOCH.into());
        }
        let wait = deadline.checked_duration_since(Instant::now())
            .filter(|value| !value.is_zero())
            .ok_or_else(|| wire::TIMEOUT.to_owned())?;
        let invocation = self.receiver.recv_timeout(wait).map_err(|error| match error {
            std::sync::mpsc::RecvTimeoutError::Timeout => wire::TIMEOUT,
            std::sync::mpsc::RecvTimeoutError::Disconnected => wire::STALE_EPOCH,
        })?;
        if self.revoked() || Instant::now() >= invocation.deadline() {
            self.revoke();
            return Err(wire::STALE_EPOCH.into());
        }
        Ok(invocation)
    }
}

impl Drop for CallbackQueue {
    fn drop(&mut self) {
        self.revoke();
        if let Ok(mut channels) = channels().lock() {
            channels.remove(&self.id);
        }
    }
}

/// JNI 的唯一投递入口。请求上限、操作/FD 关系和调用者 user 均在跨线程前核对。
pub fn invoke(
    id: &Uuid,
    calling_uid: i32,
    calling_user: i32,
    operation: CallbackOperation,
    request: Vec<u8>,
    candidate: Option<CallbackCandidate>,
) -> Result<CallbackReply> {
    let origin = CallbackOrigin {
        uid: u32::try_from(calling_uid).map_err(|_| wire::IDENTITY_MISMATCH)?,
        android_user: u32::try_from(calling_user).map_err(|_| wire::IDENTITY_MISMATCH)?,
    };
    if origin.uid <= 1000 || origin.android_user != origin.uid / 100_000 {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    if request.is_empty() || request.len() > wire::MAX_ENVELOPE
        || candidate.is_some() != (operation == CallbackOperation::Publish)
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    let deadline = {
        let channels = channels().lock().map_err(|_| wire::UNAVAILABLE)?;
        let channel = channels.get(id).ok_or(wire::STALE_EPOCH)?;
        if channel.revoked.load(Ordering::Acquire) {
            return Err(wire::STALE_EPOCH.into());
        }
        channel.deadline.lock().map_err(|_| wire::UNAVAILABLE)?
            .ok_or_else(|| wire::UNAVAILABLE.to_owned())?
    };
    if Instant::now() >= deadline {
        revoke(id);
        return Err(wire::TIMEOUT.into());
    }
    let (reply, receive) = sync_channel(1);
    {
        let channels = channels().lock().map_err(|_| wire::UNAVAILABLE)?;
        let channel = channels.get(id).ok_or(wire::STALE_EPOCH)?;
        if channel.in_flight.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return Err(wire::BUSY.into());
        }
        channel.sender.try_send(CallbackInvocation {
            operation,
            origin,
            request,
            candidate,
            deadline,
            in_flight: Arc::clone(&channel.in_flight),
            reply,
        }).map_err(|error| match error {
            TrySendError::Full(_) => wire::BUSY,
            TrySendError::Disconnected(_) => wire::STALE_EPOCH,
        })?;
    }
    let wait = deadline.checked_duration_since(Instant::now())
        .filter(|value| !value.is_zero())
        .ok_or_else(|| wire::TIMEOUT.to_owned())?;
    match receive.recv_timeout(wait) {
        Ok(Ok(mut reply)) => {
            reply.deadline = Some(deadline);
            Ok(reply)
        },
        Ok(Err(error)) => Err(error),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            revoke(id);
            Err(wire::TIMEOUT.into())
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(wire::STALE_EPOCH.into()),
    }
}

fn revoke(id: &Uuid) {
    if let Ok(channels) = channels().lock()
        && let Some(channel) = channels.get(id)
    {
        channel.revoked.store(true, Ordering::Release);
        if let Ok(mut deadline) = channel.deadline.lock() {
            *deadline = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn armed() -> (CallbackQueue, Instant) {
        let queue = CallbackQueue::register().unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        queue.arm(deadline).unwrap();
        (queue, deadline)
    }

    fn request() -> Vec<u8> { vec![b'{', b'}'] }

    #[test]
    fn callback_round_trip_and_checkout_image() {
        let (queue, deadline) = armed();
        let id = queue.id();
        let worker = std::thread::spawn(move || invoke(&id, 99004, 0, CallbackOperation::Checkout, request(), None));
        let mut call = queue.recv_timeout(deadline).unwrap();
        assert_eq!(call.operation(), CallbackOperation::Checkout);
        assert_eq!(call.origin(), CallbackOrigin { uid: 99004, android_user: 0 });
        assert!(call.take_candidate().is_none());
        call.reply(Ok(CallbackReply::new(vec![1, 2, 3], Some(vec![4, 5])).unwrap()));
        let reply = worker.join().unwrap().unwrap();
        assert_eq!(reply.envelope, vec![1, 2, 3]);
        assert_eq!(reply.image, Some(vec![4, 5]));
    }

    #[test]
    fn queue_capacity_and_late_reply_do_not_reauthorize() {
        let (queue, deadline) = armed();
        let id = queue.id();
        let first = std::thread::spawn(move || invoke(&id, 99004, 0, CallbackOperation::Confirm, request(), None));
        let call = queue.recv_timeout(deadline).unwrap();
        let second = std::thread::spawn(move || invoke(&id, 99004, 0, CallbackOperation::Release, request(), None));
        assert_eq!(second.join().unwrap().unwrap_err(), wire::BUSY);
        call.reply(Ok(CallbackReply::new(vec![1], None).unwrap()));
        assert_eq!(first.join().unwrap().unwrap().envelope, vec![1]);
    }

    #[test]
    fn timeout_revokes_connection() {
        let queue = CallbackQueue::register().unwrap();
        let deadline = Instant::now() + std::time::Duration::from_millis(20);
        queue.arm(deadline).unwrap();
        let id = queue.id();
        assert_eq!(
            invoke(&id, 99004, 0, CallbackOperation::Confirm, request(), None).unwrap_err(),
            wire::TIMEOUT
        );
        assert!(queue.revoked());
        assert_eq!(queue.recv_timeout(deadline).unwrap_err(), wire::STALE_EPOCH);
    }

    #[test]
    fn origin_operation_and_fd_mismatch_rejected() {
        let (queue, deadline) = armed();
        let id = queue.id();
        assert_eq!(invoke(&id, 1000, 0, CallbackOperation::Confirm, request(), None).unwrap_err(), wire::IDENTITY_MISMATCH);
        assert_eq!(invoke(&id, 99004, 1, CallbackOperation::Confirm, request(), None).unwrap_err(), wire::IDENTITY_MISMATCH);
        assert_eq!(invoke(&id, 99004, 0, CallbackOperation::Publish, request(), None).unwrap_err(), wire::INVALID_REQUEST);
        assert!(queue.recv_timeout(deadline).is_err());
        drop(queue);
        assert_eq!(invoke(&id, 99004, 0, CallbackOperation::Confirm, request(), None).unwrap_err(), wire::STALE_EPOCH);
    }
}