//! 五方法业务事务的逐操作状态。初始化状态机不复用于创建、回读、原号查询或 turn 发布。

use super::{
    Result,
    android_image_store::{
        Checkout, Intent, Publication, Published,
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

/// 一次短 RPC 只授权一个操作。预像由宿主独立构建，不从服务传来的回执推断。
pub(super) struct TurnOperation<'a> {
    authority: &'a AttachAuthority,
    store: &'a super::android_image_store::AndroidImageStore,
    _grant: MutexGuard<'a, ()>,
    request_id: String,
    plan: &'a super::android_turn::TurnPlan,
    task: &'static str,
    result_hash: Option<String>,
    request_hash: String,
    ticket: Value,
    checkout: Option<Checkout<'a>>,
    published: Option<Published>,
    abandoned: bool,
    released: bool,
    deadline: Instant,
}

impl<'a> TurnOperation<'a> {
    pub(super) fn start(
        authority: &'a AttachAuthority, store: &'a super::android_image_store::AndroidImageStore,
        request_id: &str, plan: &'a super::android_turn::TurnPlan, task: &'static str,
        params: &Value, deadline: Instant,
    ) -> Result<Self> {
        check_deadline(deadline)?;
        let grant = authority.open_grant()?;
        let request_hash = worker_request_hash(task, store.binding_hash(), params)?;
        if task != "inspectTurn" && (request_id != plan.start_request_id
            || store.turn_publication(request_id, task, &request_hash)?.is_some())
        { return Err(wire::CONFLICT.into()); }
        Ok(Self {
            authority, store, _grant: grant, request_id: request_id.into(), plan, task,
            result_hash: params["resultHash"].as_str().map(str::to_owned),
            ticket: json!({"leaseId":Uuid::new_v4().to_string(),"requestHash":request_hash}),
            request_hash, checkout: None, published: None, abandoned: false, released: false, deadline,
        })
    }

    fn authorize(&self, origin: super::android_store_binder::CallbackOrigin,
        bytes: &[u8], op: Operation) -> Result<Request> {
        check_deadline(self.deadline)?;
        let request = Request::parse(op, bytes)?;
        self.authority.authorize(origin, &request)?;
        if (self.abandoned && op != Operation::Release) || !request.is_turn() || request.request_id() != self.request_id
            || (op != Operation::Checkout && request.params()["ticket"] != self.ticket)
        { return Err(wire::SCOPE_MISMATCH.into()); }
        Ok(request)
    }

    pub(super) fn checkout(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let request = self.authorize(origin, bytes, Operation::Checkout)?;
        let mode = if self.task == "inspectTurn" { "read" } else { "write" };
        if request.params() != &json!({"task":self.task,"mode":mode,"requestHash":self.request_hash,
            "turnId":self.plan.turn_id,"startRequestId":self.plan.start_request_id,"planHash":self.plan.plan_hash})
        { return Err(wire::SCOPE_MISMATCH.into()); }
        if self.checkout.is_some() || self.released || self.published.is_some() { return Err(wire::CONFLICT.into()); }
        // 在 worker 分配助手 ID 前只借出原始映像，拿到闭合的写回执后才将同一张票绑定到写意图。
        let epoch = self.authority.authorize(origin, &request)?;
        let lease = self.store.checkout(Intent::Read, &self.request_id, &self.request_hash, epoch)?;
        let envelope = request.reply(json!({
            "ticket":self.ticket,"generation":lease.generation().to_string(),
            "sha256":lease.image_hash(),"bytes":lease.image().len(),
            "migrationsHash":self.store.migrations_hash(),"workerRequestHash":self.request_hash,
        }))?;
        let image = lease.image().to_vec();
        self.authority.still_attached()?;
        self.checkout = Some(lease);
        Ok((envelope, image))
    }

    pub(super) fn publish(
        &mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8], image: &[u8],
        verify: impl FnMut(&[u8], &[u8], Instant) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let request = self.authorize(origin, bytes, Operation::Publish)?;
        let params = request.params();
        let stage = &params["turnReceipt"];
        let receipt = super::android_store_binder::stage_receipt(stage).map_err(|e|format!("receipt:{e}"))?;
        if self.released || params["task"] != self.task || receipt.task != self.task
            || receipt.turn_id != self.plan.turn_id || receipt.start_request_id != self.plan.start_request_id
            || receipt.plan_hash != self.plan.plan_hash || receipt.user_message_id != self.plan.user_message_id
            || receipt.result_hash != self.result_hash || stage["modelCallId"] != self.plan.model_call_id
            || stage["inputHash"] != self.plan.input_hash || stage["requestHash"] != self.request_hash
            || stage["upstreamSessionId"] != self.plan.upstream_session_id
        { return Err(wire::SCOPE_MISMATCH.into()); }
        let mut lease = self.checkout.take().ok_or(wire::CONFLICT)?;
        lease.bind_stage(receipt).map_err(|e|format!("bind:{e}"))?;
        let (envelope, publication) = publish_image(lease, &self.ticket, &request, image, self.deadline, verify)?;
        self.published = Some(publication.committed);
        self.authority.still_attached()?;
        Ok(envelope)
    }

    pub(super) fn release(&mut self, origin: super::android_store_binder::CallbackOrigin, bytes: &[u8]) -> Result<Vec<u8>> {
        let request = self.authorize(origin, bytes, Operation::Release)?;
        let read = self.task == "inspectTurn";
        // 放弃只释放这张已签出的票。既不撤回已提交事实，也不授予后续模型认领权。
        if request.params()["reason"] == "abandon" && !self.released {
            self.abandoned = true;
            self.checkout.take();
            return request.reply(json!({"ticket":self.ticket,"released":true}));
        }
        if self.abandoned || request.params()["reason"] != if read { "read_complete" } else { "finish" }
            || (!self.released && self.checkout.is_none() && self.published.is_none())
        { return Err(wire::CONFLICT.into()); }
        if !read && self.published.is_none() { return Err(wire::UNAVAILABLE.into()); }
        self.checkout.take();
        self.released = true;
        request.reply(json!({"ticket":self.ticket,"released":true}))
    }

    pub(super) fn released_publication(&self) -> Option<&Published> {
        if self.released { self.published.as_ref() } else { None }
    }

    pub(super) fn finish(self) -> Result<Option<Published>> {
        check_deadline(self.deadline)?;
        self.authority.still_attached()?;
        if !self.released { return Err(wire::UNAVAILABLE.into()); }
        Ok(self.published)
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
