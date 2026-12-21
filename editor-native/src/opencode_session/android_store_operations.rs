//! 五方法业务事务的逐操作状态。初始化状态机不复用于创建、回读、原号查询或 turn 发布。

use super::{
    Result,
    android_image_store::{
        Checkout, Intent, Publication, Published, TurnReceipt, TURN_RESULT_TASK, TURN_START_TASK,
    },
    android_store_binder::{AttachAuthority, Operation, Request, publish_image, worker_request_hash},
    android_wire as wire,
};
use serde_json::{Value, json};
use std::{sync::MutexGuard, time::Instant};
use uuid::Uuid;

fn check_deadline(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline { return Err(wire::TIMEOUT.into()); }
    Ok(())
}

pub(super) struct CreateOperation<'a> {
    authority: &'a AttachAuthority,
    store: &'a super::android_image_store::AndroidImageStore,
    _grant: MutexGuard<'a, ()>,
    request_id: String,
    local_session_id: String,
    request_hash: String,
    ticket: Value,
    checkout: Option<Checkout<'a>>,
    published: Option<Publication>,
    released: bool,
    deadline: Instant,
}

impl<'a> CreateOperation<'a> {
    pub(super) fn start(
        authority: &'a AttachAuthority,
        store: &'a super::android_image_store::AndroidImageStore,
        request_id: &str,
        local_session_id: &str,
        deadline: Instant,
    ) -> Result<Self> {
        check_deadline(deadline)?;
        let grant = authority.open_grant()?;
        let request_hash = store.create_request_hash(request_id, local_session_id)?;
        if store.published(request_id, &request_hash)?.is_some() {
            return Err(wire::CONFLICT.into());
        }
        Ok(Self {
            authority,
            store,
            _grant: grant,
            request_id: request_id.into(),
            local_session_id: local_session_id.into(),
            request_hash: request_hash.clone(),
            ticket: json!({"leaseId":Uuid::new_v4().to_string(),"requestHash":request_hash.clone()}),
            checkout: None,
            published: None,
            released: false,
            deadline,
        })
    }

    pub(super) fn checkout(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Checkout, bytes)?;
        let epoch = self.authority.authorize(origin, &request)?;
        if request.request_id() != self.request_id
            || request.params() != &json!({"task":"createSession","mode":"write",
                "requestHash":self.request_hash,"localSessionId":self.local_session_id})
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        if self.checkout.is_some() || self.released {
            return Err(wire::CONFLICT.into());
        }
        let lease = self.store.checkout(
            Intent::Create { local_session_id: &self.local_session_id },
            &self.request_id,
            &self.request_hash,
            epoch,
        ).map_err(|error| format!("create-store-checkout:{error}"))?;
        let envelope = request.reply(json!({
            "ticket":self.ticket,"generation":lease.generation().to_string(),
            "sha256":lease.image_hash(),"bytes":lease.image().len(),
            "migrationsHash":self.store.migrations_hash(),
            "workerRequestHash":self.request_hash,"upstreamSessionId":null,
        }))?;
        let image = lease.image().to_vec();
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        self.checkout = Some(lease);
        Ok((envelope, image))
    }

    pub(super) fn publish(
        &mut self,
        origin: super::android_store_binder::CallbackOrigin,
        bytes: &[u8],
        image: &[u8],
        verify: impl FnMut(&[u8], &[u8], Instant) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Publish, bytes)?;
        self.authority.authorize(origin, &request)?;
        if request.request_id() != self.request_id
            || request.params()["ticket"] != self.ticket
            || !request.params()["createReceipt"].is_object()
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let lease = self.checkout.take().ok_or(wire::CONFLICT)?;
        let (envelope, published) = publish_image(
            lease,
            &self.ticket,
            &request,
            image,
            self.deadline,
            verify,
        ).map_err(|error| format!("create-store-publish:{error}"))?;
        self.published = Some(published);
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        Ok(envelope)
    }

    pub(super) fn release(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<Vec<u8>> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Release, bytes)?;
        self.authority.authorize(origin, &request)?;
        let params = request.params();
        if request.request_id() != self.request_id || params["ticket"] != self.ticket
            || params["reason"] != "finish" || !params["observation"].is_null()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        if self.published.is_none() {
            return Err(wire::UNAVAILABLE.into());
        }
        let envelope = request.reply(json!({"ticket":self.ticket,"released":true,"state":null}))
            .map_err(|error| format!("create-store-release:{error}"))?;
        self.released = true;
        Ok(envelope)
    }

    pub(super) fn finish(self) -> Result<Published> {
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        if !self.released {
            return Err(wire::UNAVAILABLE.into());
        }
        self.published.map(|value| value.committed).ok_or_else(|| wire::UNAVAILABLE.into())
    }
}

/// persistTurnStart|persistTurnResult 的逐操作状态，与 CreateOperation 同构。
/// 说明：wire 载荷的 checkout.params.turnId 与 publish/verify 的 turnReceipt 字段
/// 须由 binder_turn 协调的合同 schema 放行；当前 store-binder.1 schema 会在 parse
/// 阶段按 additionalProperties=false 拒绝这些载荷，属已登记的跨端协调项。
pub(super) struct TurnOperation<'a> {
    authority: &'a AttachAuthority,
    store: &'a super::android_image_store::AndroidImageStore,
    _grant: MutexGuard<'a, ()>,
    request_id: String,
    receipt: TurnReceipt,
    request_hash: String,
    ticket: Value,
    checkout: Option<Checkout<'a>>,
    published: Option<Publication>,
    released: bool,
    deadline: Instant,
}

impl<'a> TurnOperation<'a> {
    pub(super) fn start(
        authority: &'a AttachAuthority,
        store: &'a super::android_image_store::AndroidImageStore,
        request_id: &str,
        receipt: TurnReceipt,
        deadline: Instant,
    ) -> Result<Self> {
        check_deadline(deadline)?;
        let grant = authority.open_grant()?;
        let request_hash = store.turn_request_hash(request_id, &receipt)?;
        if store.published(request_id, &request_hash)?.is_some() {
            return Err(wire::CONFLICT.into());
        }
        Ok(Self {
            authority,
            store,
            _grant: grant,
            request_id: request_id.into(),
            receipt,
            request_hash: request_hash.clone(),
            ticket: json!({"leaseId":Uuid::new_v4().to_string(),"requestHash":request_hash.clone()}),
            checkout: None,
            published: None,
            released: false,
            deadline,
        })
    }

    pub(super) fn checkout(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Checkout, bytes)?;
        let epoch = self.authority.authorize(origin, &request)?;
        if request.request_id() != self.request_id
            || request.params() != &json!({"task":self.receipt.task,"mode":"write",
                "requestHash":self.request_hash,"turnId":self.receipt.turn_id})
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        if self.checkout.is_some() || self.released {
            return Err(wire::CONFLICT.into());
        }
        let intent = match self.receipt.task {
            TURN_START_TASK => Intent::TurnStart { receipt: &self.receipt },
            _ => Intent::TurnResult { receipt: &self.receipt },
        };
        let lease = self.store.checkout(intent, &self.request_id, &self.request_hash, epoch)
            .map_err(|error| format!("turn-store-checkout:{error}"))?;
        let envelope = request.reply(json!({
            "ticket":self.ticket,"generation":lease.generation().to_string(),
            "sha256":lease.image_hash(),"bytes":lease.image().len(),
            "migrationsHash":self.store.migrations_hash(),
            "workerRequestHash":self.request_hash,"upstreamSessionId":null,
            "turnReceipt":self.receipt.to_json(),
        }))?;
        let image = lease.image().to_vec();
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        self.checkout = Some(lease);
        Ok((envelope, image))
    }

    pub(super) fn publish(
        &mut self,
        origin: super::android_store_binder::CallbackOrigin,
        bytes: &[u8],
        image: &[u8],
        verify: impl FnMut(&[u8], &[u8], Instant) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Publish, bytes)?;
        self.authority.authorize(origin, &request)?;
        let params = request.params();
        if request.request_id() != self.request_id
            || params["ticket"] != self.ticket
            || !params["createReceipt"].is_null()
            || params["turnReceipt"] != self.receipt.to_json()
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let lease = self.checkout.take().ok_or(wire::CONFLICT)?;
        let (envelope, published) = publish_image(
            lease,
            &self.ticket,
            &request,
            image,
            self.deadline,
            verify,
        ).map_err(|error| format!("turn-store-publish:{error}"))?;
        self.published = Some(published);
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        Ok(envelope)
    }

    pub(super) fn release(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<Vec<u8>> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Release, bytes)?;
        self.authority.authorize(origin, &request)?;
        let params = request.params();
        if request.request_id() != self.request_id || params["ticket"] != self.ticket
            || params["reason"] != "finish" || !params["observation"].is_null()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        if self.published.is_none() {
            return Err(wire::UNAVAILABLE.into());
        }
        let envelope = request.reply(json!({"ticket":self.ticket,"released":true,"state":null}))
            .map_err(|error| format!("turn-store-release:{error}"))?;
        self.released = true;
        Ok(envelope)
    }

    pub(super) fn finish(self) -> Result<Published> {
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        if !self.released {
            return Err(wire::UNAVAILABLE.into());
        }
        self.published.map(|value| value.committed).ok_or_else(|| wire::UNAVAILABLE.into())
    }
}

pub(super) enum ReadTask {
    Messages { local_session_id: String, upstream_session_id: String, limit: u16 },
    Status { local_session_id: String, target_request_id: String },
}

pub(super) struct ReadResult {
    pub observation: Option<Value>,
}

pub(super) struct ReadOperation<'a> {
    authority: &'a AttachAuthority,
    store: &'a super::android_image_store::AndroidImageStore,
    _grant: MutexGuard<'a, ()>,
    request_id: String,
    request_hash: String,
    worker_hash: String,
    task: &'static str,
    local_session_id: String,
    upstream_session_id: Option<String>,
    limit: Option<u16>,
    target_request_id: Option<String>,
    ticket: Value,
    checkout: Option<Checkout<'a>>,
    observation: Option<Value>,
    released: bool,
    deadline: Instant,
}

impl<'a> ReadOperation<'a> {
    pub(super) fn start(
        authority: &'a AttachAuthority,
        store: &'a super::android_image_store::AndroidImageStore,
        request_id: &str,
        task: ReadTask,
        deadline: Instant,
    ) -> Result<Self> {
        check_deadline(deadline)?;
        let grant = authority.open_grant()?;
        let (name, mut params, local, upstream, limit, target) = match task {
            ReadTask::Messages { local_session_id, upstream_session_id, limit } => {
                let params = json!({"dbBinding":store.db_binding()?,"localSessionId":local_session_id,"limit":limit});
                ("readSession", params, local_session_id, Some(upstream_session_id), Some(limit), None)
            }
            ReadTask::Status { local_session_id, target_request_id } => {
                let params = json!({"dbBinding":store.db_binding()?,"localSessionId":local_session_id,
                    "targetRequestId":target_request_id});
                ("getCreateStatus", params, local_session_id, None, None, Some(target_request_id))
            }
        };
        let request_hash = worker_request_hash(name, store.binding_hash(), &params)?;
        let worker_hash = match &upstream {
            Some(upstream) => {
                // readSession 的 worker 预像使用上游 ID 作为键名，不能只替换本地 ID 的值。
                params.as_object_mut().expect("参数对象").remove("localSessionId");
                params["upstreamSessionId"] = json!(upstream);
                worker_request_hash("readSession", store.binding_hash(), &params)?
            }
            None => request_hash.clone(),
        };
        Ok(Self {
            authority,
            store,
            _grant: grant,
            request_id: request_id.into(),
            request_hash: request_hash.clone(),
            worker_hash,
            task: name,
            local_session_id: local,
            upstream_session_id: upstream,
            limit,
            target_request_id: target,
            ticket: json!({"leaseId":Uuid::new_v4().to_string(),"requestHash":request_hash.clone()}),
            checkout: None,
            observation: None,
            released: false,
            deadline,
        })
    }

    pub(super) fn checkout(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Checkout, bytes)?;
        let epoch = self.authority.authorize(origin, &request)?;
        let mut expected = json!({
            "task":self.task,"mode":"read","requestHash":self.request_hash,
            "localSessionId":self.local_session_id,
        });
        if let Some(limit) = self.limit { expected["limit"] = json!(limit); }
        if let Some(target) = &self.target_request_id { expected["targetRequestId"] = json!(target); }
        if request.request_id() != self.request_id || request.params() != &expected {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        if self.checkout.is_some() || self.released {
            return Err(wire::CONFLICT.into());
        }
        let lease = self.store.checkout(Intent::Read, &self.request_id, &self.request_hash, epoch)?;
        let envelope = request.reply(json!({
            "ticket":self.ticket,"generation":lease.generation().to_string(),
            "sha256":lease.image_hash(),"bytes":lease.image().len(),
            "migrationsHash":self.store.migrations_hash(),"workerRequestHash":self.worker_hash,
            "upstreamSessionId":self.upstream_session_id,
        }))?;
        let image = lease.image().to_vec();
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        self.checkout = Some(lease);
        Ok((envelope, image))
    }

    pub(super) fn release(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<Vec<u8>> {
        check_deadline(self.deadline)?;
        let request = Request::parse(Operation::Release, bytes)?;
        self.authority.authorize(origin, &request)?;
        let params = request.params();
        if request.request_id() != self.request_id || params["ticket"] != self.ticket
            || params["reason"] != "read_complete"
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        if self.checkout.is_none() {
            return Err(wire::UNAVAILABLE.into());
        }
        let state = if self.task == "getCreateStatus" {
            let observation = params["observation"].as_object().ok_or(wire::INVALID_REQUEST)?;
            let status = observation.get("status").and_then(Value::as_str)
                .filter(|value| *value == "known" || *value == "needs_confirmation")
                .ok_or(wire::INVALID_REQUEST)?;
            self.observation = Some(params["observation"].clone());
            json!(status)
        } else {
            if !params["observation"].is_null() { return Err(wire::INVALID_REQUEST.into()); }
            Value::Null
        };
        let envelope = request.reply(json!({"ticket":self.ticket,"released":true,"state":state}))?;
        self.released = true;
        Ok(envelope)
    }

    pub(super) fn finish(self) -> Result<ReadResult> {
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        if !self.released { return Err(wire::UNAVAILABLE.into()); }
        Ok(ReadResult { observation: self.observation })
    }
}
