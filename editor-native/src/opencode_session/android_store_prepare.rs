//! 正代存储的首次只读准备。每笔授权和映像都栓在同一个在途准备请求上。

use super::{
    AttachAuthority, CallbackOrigin, Operation, Request, Result, wire, worker_request_hash,
};
use crate::opencode_session::android_image_store::{
    AndroidImageStore, Checkout, CommittedHead, Intent,
};
use serde_json::{Value, json};
use std::{sync::MutexGuard, time::Instant};
use uuid::Uuid;

pub struct ReadSnapshot {
    pub envelope: Vec<u8>,
    pub image: Vec<u8>,
}

struct Released {
    params: Value,
    read_complete: bool,
    envelope: Vec<u8>,
}

/// 应在单槽线程持有；传给 Java 的只有原字节与不透明票据。
pub struct ReadPreparation<'a> {
    authority: &'a AttachAuthority,
    store: &'a AndroidImageStore,
    _grant: MutexGuard<'a, ()>,
    deadline: Instant,
    prepare: Request,
    request_hash: String,
    expected_head: CommittedHead,
    checkout: Option<Checkout<'a>>,
    ticket: Value,
    released: Option<Released>,
}

impl<'a> ReadPreparation<'a> {
    pub fn start(
        authority: &'a AttachAuthority,
        store: &'a AndroidImageStore,
        request_id: &str,
        deadline: Instant,
    ) -> Result<(Self, Vec<u8>)> {
        check_deadline(deadline)?;
        let grant = authority.open_grant()?;
        let (epoch, binding_hash, migrations_hash) = authority.store_identity();
        if binding_hash != store.binding_hash() || migrations_hash != store.migrations_hash() {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let expected_head = store.committed_head()?.ok_or(wire::UNAVAILABLE)?;
        let request_hash = worker_request_hash(
            "verifyStore",
            binding_hash,
            &json!({"dbBinding":store.db_binding()?,"migrationsHash":migrations_hash}),
        )?;
        let bytes = Request::encode(
            Operation::PrepareStore,
            request_id,
            epoch,
            binding_hash,
            json!({"task":"verifyStore","requestHash":request_hash}),
        )?;
        let prepare = Request::parse(Operation::PrepareStore, &bytes)?;
        let ticket = json!({"leaseId":Uuid::new_v4().to_string(),"requestHash":request_hash});
        Ok((
            Self {
                authority,
                store,
                _grant: grant,
                deadline,
                prepare,
                request_hash,
                expected_head,
                checkout: None,
                ticket,
                released: None,
            },
            bytes,
        ))
    }

    pub fn checkout(&mut self, origin: CallbackOrigin, bytes: &[u8]) -> Result<ReadSnapshot> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Checkout, bytes)?;
        let epoch = self.authority.authorize(origin, &request)?;
        if request.request_id() != self.prepare.request_id()
            || request.params()
                != &json!({"task":"verifyStore","mode":"read","requestHash":self.request_hash})
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        if self.checkout.is_some() || self.released.is_some() {
            return Err(wire::CONFLICT.into());
        }
        let checkout = self.store.checkout(
            Intent::Read,
            self.prepare.request_id(),
            &self.request_hash,
            epoch,
        )?;
        if checkout.generation() != self.expected_head.generation
            || checkout.image_hash() != Some(self.expected_head.image_hash.as_str())
            || checkout.image().len() != self.expected_head.bytes
        {
            return Err(wire::CONFLICT.into());
        }
        let envelope = request.reply(json!({
            "ticket":self.ticket,"generation":checkout.generation().to_string(),"sha256":checkout.image_hash(),
            "bytes":checkout.image().len(),"migrationsHash":self.store.migrations_hash(),
            "workerRequestHash":self.request_hash,"upstreamSessionId":null,
        }))?;
        let image = checkout.image().to_vec();
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        self.checkout = Some(checkout);
        Ok(ReadSnapshot { envelope, image })
    }

    pub fn release(&mut self, origin: CallbackOrigin, bytes: &[u8]) -> Result<Vec<u8>> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Release, bytes)?;
        self.authority.authorize(origin, &request)?;
        let params = request.params();
        if request.request_id() != self.prepare.request_id() || params["ticket"] != self.ticket {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        if let Some(previous) = &self.released {
            return if &previous.params == params {
                Ok(previous.envelope.clone())
            } else {
                Err(wire::CONFLICT.into())
            };
        }
        let reason = params["reason"].as_str();
        if self.checkout.is_none()
            || !matches!(reason, Some("read_complete" | "abandon"))
            || !params["observation"].is_null()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        let envelope = request.reply(json!({"ticket":self.ticket,"released":true,"state":null}))?;
        self.released = Some(Released {
            params: params.clone(),
            read_complete: reason == Some("read_complete"),
            envelope: envelope.clone(),
        });
        // 保留槽锁直到原准备响应核验结束，避免核验期间被其它宿主切换映像。
        Ok(envelope)
    }

    pub fn finish(self, response: &[u8]) -> Result<CommittedHead> {
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        if !self
            .released
            .as_ref()
            .is_some_and(|release| release.read_complete)
        {
            return Err(wire::UNAVAILABLE.into());
        }
        let data = self.prepare.verify_reply(response)?;
        let expected = json!({
            "task":"verifyStore","migrationsHash":self.store.migrations_hash(),
            "head":{"generation":self.expected_head.generation.to_string(),
                "imageHash":self.expected_head.image_hash},
        });
        if data != expected {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        Ok(self.expected_head)
    }
}

fn check_deadline(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline {
        return Err(wire::TIMEOUT.into());
    }
    Ok(())
}
