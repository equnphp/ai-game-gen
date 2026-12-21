//! TURN-WORKER 的宿主传输。每次 start 只处理一个持久写阶段，模型完成后按同号恢复消费。
use super::*;
use crate::job_store::digest;
use crate::opencode_session::{
    android_image_store::{TURN_RESULT_TASK, TURN_START_TASK},
    android_model_callback::{ModelBroker, ModelCallback, ModelCaller, ModelInvocation},
    android_store_binder::{encode, worker_request_hash},
    android_store_operations::TurnOperation,
    android_turn::TurnPlan,
    android_turn_broker_wire::{ModelPage, ModelSummary, PROTOCOL_VERSION},
    android_turn_journal::{AndroidTurnJournal, ClaimOutcome},
};
use serde_json::Value;
use std::{cell::RefCell, sync::OnceLock};
const INSPECT: &str = "inspectTurn";

/// 只向隔离进程提供这个阶段已持久化的只读快照。认领通过有界队列回到原槽线程。
struct StageBroker {
    model: (ModelSummary, ModelPage),
    bytes: Option<Vec<u8>>,
    submit: mpsc::SyncSender<(ModelInvocation, mpsc::SyncSender<Result<ModelSummary>>)>,
}
impl ModelBroker for StageBroker {
    fn claim_model(&self, call: &ModelInvocation) -> Result<ModelSummary> {
        call.require_active()?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.submit
            .try_send((call.clone(), tx))
            .map_err(|_| wire::BUSY)?;
        rx.recv_timeout(call.deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| wire::TIMEOUT)?
    }
    fn read_model(&self, call: &ModelInvocation) -> Result<(ModelSummary, ModelPage)> {
        call.require_active()?;
        Ok(self.model.clone())
    }
    fn read_pipe(&self, call: &ModelInvocation, _: &ModelSummary) -> Result<Vec<u8>> {
        call.require_active()?;
        self.bytes.clone().ok_or_else(|| wire::NOT_FOUND.into())
    }
}

fn validate(value: &Value) -> Result<()> {
    static SCHEMA: OnceLock<Result<jsonschema::Validator>> = OnceLock::new();
    let validator = SCHEMA.get_or_init(|| {
        let schema: Value = serde_json::from_slice(include_bytes!(
            "../../../native/contracts/opencode/android-opencode-model-turn.1/android-turn.schema.json"
        )).map_err(|_| wire::UNAVAILABLE)?;
        jsonschema::draft202012::options().with_retriever(wire::DenyRetriever)
            .build(&schema).map_err(|_| wire::UNAVAILABLE.into())
    }).as_ref().map_err(Clone::clone)?;
    if !validator.is_valid(value) {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(())
}

fn reply_data(raw: &[u8], request: &Value) -> Result<Value> {
    let value = crate::core_host::wire::parse(raw, wire::MAX_ENVELOPE)
        .map_err(|_| wire::INVALID_REQUEST)?;
    validate(&value).map_err(|e| format!("reply-schema:{e}"))?;
    if value["ok"] != true {
        return Err(format!(
            "turn-service:{}",
            value["error"]["code"].as_str().unwrap_or(wire::UNAVAILABLE)
        ));
    }
    for name in ["method", "protocolVersion", "requestId", "runEpoch"] {
        if value[name] != request[name] {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
    }
    let data = &value["data"];
    let turn = if request["method"] == "readTurn" {
        &data["turn"]
    } else {
        data
    };
    for name in ["turnId", "startRequestId", "planHash"] {
        if turn[name] != request["params"][name] {
            return Err(wire::SCOPE_MISMATCH.into());
        }
    }
    Ok(turn.clone())
}

fn store_callback(
    op: &mut TurnOperation<'_>,
    transport: &Arc<BinderTransport>,
    call: &mut CallbackInvocation,
) -> Result<CallbackReply> {
    match call.operation() {
        CallbackOperation::Checkout => {
            let (envelope, image) = op
                .checkout(call.origin(), call.request())
                .map_err(|e| format!("checkout:{e}"))?;
            CallbackReply::new(envelope, Some(image))
        }
        CallbackOperation::Publish => {
            let request = Request::parse(Operation::Publish, call.request())?;
            let count = request.params()["candidateBytes"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (512..=MAX_IMAGE).contains(n))
                .ok_or(wire::INVALID_REQUEST)?;
            let fd = call.take_candidate().ok_or(wire::INVALID_REQUEST)?;
            let image = read_callback_pipe(fd, count, call.deadline())?;
            let envelope = op
                .publish(
                    call.origin(),
                    call.request(),
                    &image,
                    |request, image, deadline| {
                        verify_on_thread(transport, request, image, deadline)
                    },
                )
                .map_err(|e| format!("publish:{e}"))?;
            CallbackReply::new(envelope, None)
        }
        CallbackOperation::Release => CallbackReply::new(
            op.release(call.origin(), call.request())
                .map_err(|e| format!("release:{e}"))?,
            None,
        ),
        _ => Err(wire::INVALID_REQUEST.into()),
    }
}

impl AndroidStoreSession {
    fn turn_params(
        &self,
        plan: &TurnPlan,
        local: &str,
        task: &str,
        result: Option<&[u8]>,
    ) -> Result<Value> {
        let mut params = json!({"turnId":plan.turn_id,"startRequestId":plan.start_request_id,
            "planHash":plan.plan_hash});
        match task {
            TURN_START_TASK => {
                params = plan.start_params();
                params
                    .as_object_mut()
                    .ok_or(wire::INVALID_REQUEST)?
                    .remove("planId");
                params["startParamsHash"] = json!(plan.request_hash()?);
                params["localSessionId"] = json!(local);
            }
            TURN_RESULT_TASK => {
                let raw = result.ok_or(wire::NOT_FOUND)?;
                params["resultHash"] = json!(digest(raw));
                params["resultBytes"] = json!(raw.len());
            }
            INSPECT => {}
            _ => return Err(wire::INVALID_REQUEST.into()),
        }
        params["dbBinding"] = self.store.db_binding()?;
        Ok(params)
    }

    /// 首次才发 submit。第二次注册只允许读回同一个真实 broker 结果，取得新票写助手消息。
    pub(crate) fn write_turn(
        &mut self,
        host: &AndroidBinderHost,
        journal: &mut AndroidTurnJournal,
        plan: &TurnPlan,
        local: &str,
        first: bool,
        expires: i64,
    ) -> Result<()> {
        plan.validate().map_err(|e| format!("turn-plan:{e}"))?;
        self.turn_installation.clone()?;
        journal.check_binding(&self.identity)?;
        if self.journal.upstream(local)? != plan.upstream_session_id {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        self.read_messages(local, 1)
            .map_err(|e| format!("turn-session-read:{e}"))?;
        let key = plan.key();
        let task = if first {
            TURN_START_TASK
        } else {
            TURN_RESULT_TASK
        };
        let bytes = if first {
            None
        } else {
            Some(journal.read_model_bytes(&key)?)
        };
        let params = self.turn_params(plan, local, task, bytes.as_deref())?;
        let hash = worker_request_hash(task, self.store.binding_hash(), &params)?;
        if self
            .store
            .turn_publication(&plan.start_request_id, task, &hash)?
            .is_some()
        {
            return Err(wire::CONFLICT.into());
        }
        let request = json!({"protocolVersion":PROTOCOL_VERSION,"method":"startTurn",
            "requestId":plan.start_request_id,"runEpoch":self.epoch.run_epoch,"params":plan.start_params()});
        validate(&request).map_err(|e| format!("request-schema:{e}"))?;
        let encoded = encode(&request)?;
        if encoded.len() > wire::MAX_ENVELOPE {
            return Err(wire::LIMIT.into());
        }
        let deadline = Instant::now() + CALL_TIME;
        self.authority.set_deadline(deadline)?;
        let origin = self.authority.attached_origin()?;
        let caller = ModelCaller {
            uid: origin.uid,
            android_user: origin.android_user,
            pid: host.confirmed_pid(&self._callback)?,
        };
        let (submit, rx) = mpsc::sync_channel(1);
        let broker = Arc::new(StageBroker {
            model: journal
                .read_model(&key)
                .map_err(|e| format!("model-read:{e}"))?,
            bytes,
            submit,
        });
        let token =
            ModelCallback::register(caller, &self.epoch.run_epoch, key.clone(), first, broker)
                .map_err(|e| format!("callback-register:{e}"))?;
        let callback = host.model_callback(token.id())?;
        let op = RefCell::new(TurnOperation::start(
            &self.authority,
            &self.store,
            &plan.start_request_id,
            plan,
            task,
            &params,
            deadline,
        )?);
        let mut claimed = false;
        self.queue.arm(deadline)?;
        let reply = exchange_with_pump(
            &self.transport,
            &self.queue,
            deadline,
            |transport| transport.turn_call("startTurn", &encoded, Some(&callback), deadline),
            |call| store_callback(&mut op.borrow_mut(), &self.transport, call),
            || {
                if let Ok((call, response)) = rx.try_recv() {
                    let result = (|| {
                        call.require_active()?;
                        if !first || claimed || crate::job_store::now() >= expires {
                            return Err("OPENCODE_MODEL_GRANT_INVALID".into());
                        }
                        self.transport.check_current(deadline)?;
                        self.authority.still_attached()?;
                        let operation = op.borrow();
                        let published = operation.released_publication().ok_or(wire::CONFLICT)?;
                        let head = self.head()?.ok_or(wire::UNAVAILABLE)?;
                        if head.generation != published.generation
                            || head.image_hash != published.image_hash
                        {
                            return Err(wire::CONFLICT.into());
                        }
                        journal
                            .confirm_publication(&key, published)
                            .map_err(|e| format!("confirm-publication:{e}"))?;
                        call.require_active()?;
                        if !matches!(
                            journal
                                .claim_model(&key)
                                .map_err(|e| format!("claim:{e}"))?,
                            ClaimOutcome::Claimed(_)
                        ) {
                            return Err(wire::CONFLICT.into());
                        }
                        claimed = true;
                        Ok(journal
                            .read_model(&key)
                            .map_err(|e| format!("model-read:{e}"))?
                            .0)
                    })();
                    let _ = response.send(result.clone());
                    result?;
                }
                Ok(())
            },
        );
        host.close_model_callback(&callback);
        token.revoke();
        let turn = reply_data(&reply.map_err(|e| format!("exchange:{e}"))?, &request)
            .map_err(|e| format!("reply-check:{e}"))?;
        let published = op
            .into_inner()
            .finish()
            .map_err(|e| format!("finish:{e}"))?
            .ok_or(wire::UNAVAILABLE)?;
        let receipt = published.turn_receipt.as_ref().ok_or(wire::UNAVAILABLE)?;
        if (first && (!claimed || turn["phase"] != "queued"))
            || (!first && turn["phase"] != "succeeded")
            || turn["assistantMessageId"] != json!(receipt.assistant_message_id)
            || turn["resultHash"] != json!(receipt.result_hash)
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        journal
            .confirm_publication(&key, &published)
            .map_err(|e| format!("journal-publish:{e}"))?;
        Ok(())
    }

    /// 私有只读票仅核实真实映像。对用户的分页与停止状态始终以宿主持久事件账本为准。
    pub(crate) fn inspect_turn(
        &mut self,
        journal: &mut AndroidTurnJournal,
        plan: &TurnPlan,
        local: &str,
        stop: bool,
    ) -> Result<()> {
        self.turn_installation.clone()?;
        journal.check_binding(&self.identity)?;
        if self.journal.upstream(local)? != plan.upstream_session_id {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let key = plan.key();
        self.read_messages(local, 1)
            .map_err(|e| format!("turn-session-read:{e}"))?;
        let method = if stop { "stopTurn" } else { "readTurn" };
        let id = request_id();
        let mut fields = json!({"turnId":plan.turn_id,"startRequestId":plan.start_request_id,"planHash":plan.plan_hash});
        if !stop {
            fields["afterSeq"] = json!("0");
            fields["limit"] = json!(64);
        }
        let request = json!({"protocolVersion":PROTOCOL_VERSION,"method":method,
            "requestId":id,"runEpoch":self.epoch.run_epoch,"params":fields});
        validate(&request).map_err(|e| format!("request-schema:{e}"))?;
        let encoded = encode(&request)?;
        let params = self.turn_params(plan, local, INSPECT, None)?;
        let deadline = Instant::now() + CALL_TIME;
        self.authority.set_deadline(deadline)?;
        let mut op = TurnOperation::start(
            &self.authority,
            &self.store,
            &id,
            plan,
            INSPECT,
            &params,
            deadline,
        )?;
        self.queue.arm(deadline)?;
        let raw = exchange(
            &self.transport,
            &self.queue,
            deadline,
            |transport| transport.turn_call(method, &encoded, None, deadline),
            |call| store_callback(&mut op, &self.transport, call),
        )?;
        let turn = reply_data(&raw, &request)?;
        op.finish()?;
        let start = self.turn_params(plan, local, TURN_START_TASK, None)?;
        let start_hash = worker_request_hash(TURN_START_TASK, self.store.binding_hash(), &start)?;
        let published = self
            .store
            .turn_publication(&plan.start_request_id, TURN_START_TASK, &start_hash)?
            .ok_or(wire::NOT_FOUND)?;
        journal.confirm_publication(&key, &published)?;
        if turn["phase"] == "succeeded" {
            let bytes = journal.read_model_bytes(&key)?;
            let result = self.turn_params(plan, local, TURN_RESULT_TASK, Some(&bytes))?;
            let result_hash =
                worker_request_hash(TURN_RESULT_TASK, self.store.binding_hash(), &result)?;
            let published = self
                .store
                .turn_publication(&plan.start_request_id, TURN_RESULT_TASK, &result_hash)?
                .ok_or(wire::NOT_FOUND)?;
            let receipt = published.turn_receipt.as_ref().ok_or(wire::UNAVAILABLE)?;
            if turn["assistantMessageId"] != json!(receipt.assistant_message_id)
                || turn["resultHash"] != json!(receipt.result_hash)
            {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            journal.confirm_publication(&key, &published)?;
        } else if journal.result_published(&key)? {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        Ok(())
    }
}
