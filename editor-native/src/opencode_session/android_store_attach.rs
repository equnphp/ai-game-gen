//! 一次 attach 在途只接受一笔真实反向 Binder 确认，成功且复核后才开放存储授权。

use super::{Operation, POLICY_HASH, Request, Result, wire};
use crate::opencode_session::android_image_store::ActiveEpoch;
use serde_json::{Value, json};
use std::{
    sync::{Mutex, MutexGuard, TryLockError},
    time::Instant,
};

/// 由已核安装行、五方法握手与宿主本地随机数共同形成，禁止采用远端回显填充。
pub struct AttachIdentity {
    pub request_id: String,
    pub epoch: String,
    pub handshake_id: String,
    pub binding_hash: String,
    pub challenge: String,
    pub closure_hash: String,
    pub migrations_hash: String,
}

/// 必须在清除 Binder 调用身份或转派后台前捕获，由宿主 JNI 注入。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackOrigin {
    pub uid: u32,
    pub android_user: u32,
}

enum Phase {
    Pending,
    Confirmed(CallbackOrigin),
    Attached(CallbackOrigin),
    Closed,
}

pub struct AttachAuthority {
    attach: Request,
    deadline: Mutex<Instant>,
    host: CallbackOrigin,
    epoch: ActiveEpoch,
    phase: Mutex<Phase>,
    grant: Mutex<()>,
}

impl AttachAuthority {
    pub fn new(
        identity: AttachIdentity,
        host: CallbackOrigin,
        deadline: Instant,
    ) -> Result<(Self, Vec<u8>)> {
        let bytes = Request::encode(
            Operation::Attach,
            &identity.request_id,
            &identity.epoch,
            &identity.binding_hash,
            json!({
                "handshakeId":identity.handshake_id,"challenge":identity.challenge,"policyHash":POLICY_HASH,
                "closureHash":identity.closure_hash,"migrationsHash":identity.migrations_hash,
            }),
        )?;
        Ok((
            Self {
                attach: Request::parse(Operation::Attach, &bytes)?,
                deadline: Mutex::new(deadline),
                host,
                epoch: ActiveEpoch::new(identity.epoch)?,
                phase: Mutex::new(Phase::Pending),
                grant: Mutex::new(()),
            },
            bytes,
        ))
    }

    /// 只能由交给本连接可信 Service 的反向回调对象进入。
    pub fn confirm(&self, origin: CallbackOrigin, raw: &[u8]) -> Result<Vec<u8>> {
        let result = self.accept_confirm(origin, raw);
        if result.is_err() {
            self.revoke();
        }
        result
    }

    fn accept_confirm(&self, origin: CallbackOrigin, raw: &[u8]) -> Result<Vec<u8>> {
        if origin.uid <= 1000
            || origin.uid == self.host.uid
            || origin.android_user != self.host.android_user
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let request = Request::parse(Operation::Confirm, raw)?;
        if request.request_id() != self.attach.request_id()
            || request.epoch() != self.attach.epoch()
            || request.binding_hash() != self.attach.binding_hash()
            || request.params() != self.attach.params()
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let mut phase = self.phase.lock().map_err(|_| wire::UNAVAILABLE)?;
        if !matches!(*phase, Phase::Pending) {
            return Err(wire::STALE_EPOCH.into());
        }
        self.check_deadline()?;
        let answer =
            request.reply(json!({"challenge":request.params()["challenge"],"accepted":true}))?;
        *phase = Phase::Confirmed(origin);
        Ok(answer)
    }

    pub fn finish_attach(&self, raw: &[u8]) -> Result<()> {
        let result = self.accept_attach(raw);
        if result.is_err() {
            self.revoke();
        }
        result
    }

    fn accept_attach(&self, raw: &[u8]) -> Result<()> {
        let mut data = self.attach.verify_reply(raw)?;
        if data
            .as_object_mut()
            .and_then(|data| data.remove("attached"))
            != Some(Value::Bool(true))
            || &data != self.attach.params()
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let mut phase = self.phase.lock().map_err(|_| wire::UNAVAILABLE)?;
        let Phase::Confirmed(origin) = *phase else {
            return Err(wire::STALE_EPOCH.into());
        };
        self.check_deadline()?;
        *phase = Phase::Attached(origin);
        Ok(())
    }

    /// 业务还需匹配一次性任务授权，持久发布使用同一 ActiveEpoch 进行最终检查。
    pub fn authorize(&self, origin: CallbackOrigin, request: &Request) -> Result<&ActiveEpoch> {
        if request.epoch() != self.attach.epoch() {
            return Err(wire::STALE_EPOCH.into());
        }
        if request.binding_hash() != self.attach.binding_hash() {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let phase = self.phase.lock().map_err(|_| wire::UNAVAILABLE)?;
        match *phase {
            Phase::Attached(expected) if origin == expected => {
                self.epoch.require_active()?;
                self.check_deadline()?;
                Ok(&self.epoch)
            }
            Phase::Attached(_) => Err(wire::IDENTITY_MISMATCH.into()),
            _ => Err(wire::STALE_EPOCH.into()),
        }
    }

    pub fn open_grant(&self) -> Result<MutexGuard<'_, ()>> {
        let grant = self.grant.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => wire::BUSY,
            TryLockError::Poisoned(_) => wire::UNAVAILABLE,
        })?;
        if !matches!(
            *self.phase.lock().map_err(|_| wire::UNAVAILABLE)?,
            Phase::Attached(_)
        ) {
            return Err(wire::STALE_EPOCH.into());
        }
        Ok(grant)
    }

    pub(super) fn store_identity(&self) -> (&str, &str, &str) {
        (
            self.attach.epoch(),
            self.attach.binding_hash(),
            self.attach.params()["migrationsHash"]
                .as_str()
                .expect("已校验迁移摘要"),
        )
    }

    /// 模型反向调用只能来自本次映像回调已确认的隔离 UID 和用户。
    pub(crate) fn attached_origin(&self) -> Result<CallbackOrigin> {
        self.still_attached()?;
        match *self.phase.lock().map_err(|_| wire::UNAVAILABLE)? {
            Phase::Attached(origin) => Ok(origin),
            _ => Err(wire::STALE_EPOCH.into()),
        }
    }

    pub fn still_attached(&self) -> Result<()> {
        if !matches!(
            *self.phase.lock().map_err(|_| wire::UNAVAILABLE)?,
            Phase::Attached(_)
        ) {
            return Err(wire::STALE_EPOCH.into());
        }
        self.epoch.require_active()?;
        self.check_deadline()
    }

    /// 先让新的持久提交失去资格，再关闭回调授权。远端 detach 只负责辅助清理。
    pub fn revoke(&self) {
        self.epoch.revoke();
        if let Ok(mut phase) = self.phase.lock() {
            *phase = Phase::Closed;
        }
        if let Ok(mut deadline) = self.deadline.lock() {
            *deadline = Instant::now();
        }
    }

    /// 每个外层操作重新登记自己的绝对截止；已关闭连接不能借此复活。
    pub fn set_deadline(&self, deadline: Instant) -> Result<()> {
        if deadline <= Instant::now() {
            return Err(wire::TIMEOUT.into());
        }
        let phase = self.phase.lock().map_err(|_| wire::UNAVAILABLE)?;
        if matches!(*phase, Phase::Closed) {
            return Err(wire::STALE_EPOCH.into());
        }
        let mut value = self.deadline.lock().map_err(|_| wire::UNAVAILABLE)?;
        *value = deadline;
        Ok(())
    }

    fn check_deadline(&self) -> Result<()> {
        if Instant::now() >= *self.deadline.lock().map_err(|_| wire::UNAVAILABLE)? {
            return Err(wire::TIMEOUT.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job_store::digest;
    use std::time::Duration;

    const REQUEST: &str = "a0000000-0000-4000-8000-000000000001";
    const HANDSHAKE: &str = "a0000000-0000-4000-8000-000000000002";
    const EPOCH: &str = "a0000000-0000-4000-8000-000000000003";
    const HOST: CallbackOrigin = CallbackOrigin {
        uid: 10123,
        android_user: 0,
    };
    const ISOLATED: CallbackOrigin = CallbackOrigin {
        uid: 99004,
        android_user: 0,
    };

    fn fixture() -> (AttachAuthority, Request, Vec<u8>, Request) {
        let hash = digest(b"binding");
        let identity = AttachIdentity {
            request_id: REQUEST.into(),
            epoch: EPOCH.into(),
            handshake_id: HANDSHAKE.into(),
            binding_hash: hash.clone(),
            challenge: "a1".repeat(32),
            closure_hash: digest(b"closure"),
            migrations_hash: digest(b"migrations"),
        };
        let (authority, request) =
            AttachAuthority::new(identity, HOST, Instant::now() + Duration::from_secs(2)).unwrap();
        let attach = Request::parse(Operation::Attach, &request).unwrap();
        let confirm = Request::encode(
            Operation::Confirm,
            REQUEST,
            EPOCH,
            &hash,
            attach.params().clone(),
        )
        .unwrap();
        let detach = Request::parse(
            Operation::Detach,
            &Request::encode(Operation::Detach, HANDSHAKE, EPOCH, &hash, json!({})).unwrap(),
        )
        .unwrap();
        (authority, attach, confirm, detach)
    }

    #[test]
    fn store_access_requires_both_directions_and_the_exact_uid() {
        let (authority, attach, confirm, detach) = fixture();
        assert_eq!(
            authority.authorize(ISOLATED, &detach).err().unwrap(),
            wire::STALE_EPOCH
        );
        let reply = authority.confirm(ISOLATED, &confirm).unwrap();
        let confirmed = Request::parse(Operation::Confirm, &confirm)
            .unwrap()
            .verify_reply(&reply)
            .unwrap();
        assert_eq!(confirmed["accepted"], true);
        assert!(authority.authorize(ISOLATED, &detach).is_err());
        let mut data = attach.params().clone();
        data["attached"] = json!(true);
        authority
            .finish_attach(&attach.reply(data).unwrap())
            .unwrap();
        assert!(authority.authorize(ISOLATED, &detach).is_ok());
        assert_eq!(
            authority.authorize(HOST, &detach).err().unwrap(),
            wire::IDENTITY_MISMATCH
        );
        authority.revoke();
        assert_eq!(
            authority.authorize(ISOLATED, &detach).err().unwrap(),
            wire::STALE_EPOCH
        );
    }

    #[test]
    fn duplicate_or_local_confirm_retires_handshake() {
        let (authority, _, confirm, _) = fixture();
        assert_eq!(
            authority.confirm(HOST, &confirm).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
        assert_eq!(
            authority.confirm(ISOLATED, &confirm).unwrap_err(),
            wire::STALE_EPOCH
        );
        let (authority, _, confirm, _) = fixture();
        authority.confirm(ISOLATED, &confirm).unwrap();
        assert_eq!(
            authority.confirm(ISOLATED, &confirm).unwrap_err(),
            wire::STALE_EPOCH
        );
    }
}
