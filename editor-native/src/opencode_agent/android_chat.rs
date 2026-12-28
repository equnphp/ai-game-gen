//! 编辑器宿主唯一外发入口。凭据只存在于本轮的一次性授权对象，绝不传给 worker 或写入计划库。
use super::{turns::turn_plan, *};
use crate::{
    job_store::{digest, now},
    opencode_session::{
        android_chat_endpoint::ChatEndpoint,
        android_host_plan::{HostLimit, HostPayer},
        android_plan_store::StoredPlan,
        android_store_binder::encode,
        android_store_client::resolve_session,
        android_turn::TurnPlan,
        android_turn_broker_wire::ModelPhase,
        android_turn_journal::{AndroidTurnJournal, TurnSummary},
        android_wire as wire,
    },
};
use std::fs::{File, OpenOptions};
use uuid::Uuid;

const DENIED: &str = "OPENCODE_MODEL_GRANT_INVALID";

// 历史单消息计划仍可恢复。双消息按原请求选择受控任务指令，不盲取末条。
fn user_text(input: &Value) -> Option<&str> {
    let user = match input["messages"].as_array()?.as_slice() {
        [message] => message,
        [system, message] if system["role"] == "system"
            && system["content"] == crate::opencode_session::system_task(message["content"].as_str()?) => message,
        _ => return None,
    };
    (user["role"] == "user").then(|| user["content"].as_str()).flatten()
}

pub(super) struct ApprovedCall {
    start: Uuid,
    local: String,
    plan_id: String,
    plan_hash: String,
    expires: i64,
    endpoint: ChatEndpoint,
}

fn submitted(code: String) -> Failure {
    Failure {
        code,
        outcome: Submission::SubmittedUnknown,
        retryable: false,
    }
}

pub(super) fn response(request: &Request, local: &str, turn: &TurnSummary) -> Value {
    json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),"ok":true,
        "data":{"localSessionId":local,"turnId":turn.turn_id,"startRequestId":turn.start_request_id,
        "planHash":turn.plan_hash,"phase":turn.phase,"lastEventSeq":turn.last_event_seq,
        "assistantMessageId":turn.assistant_message_id,"resultHash":turn.result_hash}})
}

/// 受管端点只允许从实际预算生成计划限额。价格版本绑定币种、精度及两类单价。
pub fn approved_limit(endpoint: &ChatEndpoint, fraction_digits: u32) -> Result<HostLimit, String> {
    let b = endpoint.budget()?;
    let price = if b.self_managed_free {
        None
    } else {
        Some(digest(&encode(
            &json!({"currency":b.currency,"fractionDigits":fraction_digits,
            "inputPricePerMillionTokens":b.input_price_per_million_tokens,
            "outputPricePerMillionTokens":b.output_price_per_million_tokens}),
        )?))
    };
    Ok(HostLimit {
        max_calls: b.max_calls,
        max_input_tokens: b.max_input_tokens,
        max_output_tokens: b.max_output_tokens,
        timeout_ms: b.timeout_ms,
        pricing_version: price,
        currency: (!b.self_managed_free).then_some(b.currency),
        max_minor_units: if b.self_managed_free {
            None
        } else {
            Some(endpoint.max_minor_units(fraction_digits)?)
        },
        payer: if b.self_managed_free {
            HostPayer::SelfManaged
        } else {
            HostPayer::ProviderAccount
        },
    })
}

impl AndroidAgentHost {
    /// 调用者必须是宿主的可信配置/授权入口，提供用户确认的原计划摘要及当前凭据代次。
    /// 普通 PrepareTurn、任意 Binder 报文及工程文件均不能创建本能力。
    pub fn bind_approved_model(
        &mut self,
        start: Uuid,
        plan_id: &str,
        approved_hash: &str,
        endpoint: ChatEndpoint,
        credential_version: Option<u64>,
        fraction_digits: u32,
    ) -> Result<(), String> {
        self.approved = None;
        self.host.check_turn_installation(&self.host.read_installation()?)?;
        let (journal, stored) = self.turn_state(plan_id)?;
        let plan = &stored.plan;
        let raw = crate::core_host::wire::parse(&stored.input, 65536).map_err(|_| DENIED)?;
        let text = user_text(&raw).ok_or(DENIED)?;
        if endpoint.input(text)? != stored.input
            || plan.prompt_hash != digest(text.as_bytes())
            || plan.plan_hash()? != approved_hash
            || plan.endpoint.endpoint_hash != endpoint.endpoint_hash()
            || plan.endpoint.model_id != endpoint.model
            || plan.input_hash != endpoint.input_hash()?
            || plan.endpoint.credential_version != credential_version.map(|n| n.to_string())
            || endpoint.api_key.is_empty() != credential_version.is_none()
            || plan.limit != approved_limit(&endpoint, fraction_digits)?
            || !matches!(journal.lookup_start(&start.to_string()),Err(ref e) if e==wire::NOT_FOUND)
        {
            return Err(DENIED.into());
        }
        let turn = turn_plan(&stored, &start.to_string(), text)?;
        if !matches!(journal.verify_existing(&turn),Err(ref e) if e==wire::NOT_FOUND) {
            return Err(wire::CONFLICT.into());
        }
        self.approved = Some(ApprovedCall {
            start,
            local: plan.local_session_id.clone(),
            plan_id: plan_id.into(),
            plan_hash: approved_hash.into(),
            expires: stored.authorization.expires_at_unix_ms,
            endpoint,
        });
        Ok(())
    }

    pub(super) fn has_current_approval(&self) -> bool {
        self.approved.as_ref().is_some_and(|a| a.expires > now())
    }

    // 网络期间不持 SQLite 事务。进程级互斥只用于区分仍在发送与已经失联的原号，停止不等这把锁。
    pub(super) fn sender_lock(&self) -> Result<File, String> {
        let path = self.private_root.join(format!(
            "opencode-send-{}.lock",
            self.scope()?.service_store_id
        ));
        crate::job_store::journal::node(&path, false)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| wire::UNAVAILABLE)?;
        file.try_lock().map_err(|_| wire::BUSY)?;
        Ok(file)
    }

    fn saved_turn(
        &self,
        local: &str,
        original: Option<&str>,
    ) -> Result<(AndroidTurnJournal, StoredPlan, TurnPlan), String> {
        let scope = self.scope()?;
        let core = CoreHost::open_installed(&self.projects_root)?;
        let upstream = resolve_session(&self.host, &core, &self.private_root, scope, local)?;
        let install = self.host.read_installation()?;
        let journal =
            AndroidTurnJournal::open_existing(&core, &self.private_root, &install.installed, scope)?;
        let (id, start) = match original {
            Some(start) => (journal.session_plan(&upstream, start)?, start.to_owned()),
            None => journal.session_start(&upstream)?,
        };
        let stored = AndroidPlanStore::open_existing(&core, &self.private_root)?.load_for_recovery(&id)?;
        if stored.plan.local_session_id != local
            || stored.plan.upstream_session_id != upstream
            || stored.plan.binding.project_id != scope.project_id
            || stored.plan.binding.local_principal_id != scope.local_principal_id
            || stored.plan.binding.service_store_id != scope.service_store_id
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let raw = crate::core_host::wire::parse(&stored.input, 65536)
            .map_err(|_| wire::INVALID_REQUEST)?;
        let text = user_text(&raw).ok_or(wire::INVALID_REQUEST)?;
        let plan = turn_plan(&stored, &start, text)?;
        journal.verify_existing(&plan)?;
        Ok((journal, stored, plan))
    }

    /// 进程重启后仅凭原启动号定位已经发布的结果。不接收本地会话号、提示或模型凭据，
    /// 不重放请求，不补写结果，调用方只得到当前工程内可展示的消息与原回执。
    pub fn read_published(
        &self, start: Uuid,
    ) -> Result<(TurnSummary, Vec<crate::opencode_session::ProjectedMessage>), String> {
        let original = start.to_string();
        let local = {
            let core = CoreHost::open_installed(&self.projects_root)?;
            let installation = self.host.read_installation()?;
            self.host.check_turn_installation(&installation)?;
            let journal = AndroidTurnJournal::open_existing(
                &core, &self.private_root, &installation.installed, self.scope()?,
            )?;
            let id = journal.original_plan_id(&original)?;
            let plans = AndroidPlanStore::open_existing(&core, &self.private_root)?;
            let stored = plans.load_for_recovery(&id)?;
            if stored.plan.plan_hash()? != journal.lookup_start(&original)?.plan_hash {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            stored.plan.local_session_id
        };
        let (journal, _, plan) = self.saved_turn(&local, Some(&original))?;
        let turn = journal.verify_existing(&plan)?;
        if turn.phase != "succeeded" || turn.start_request_id != original {
            return Err(wire::NOT_FOUND.into());
        }
        let mut session = self.open_session().map_err(|error| error.code)?;
        let messages = session.read_published_turn(
            &local, &plan.user_message_id,
            turn.assistant_message_id.as_deref().ok_or(wire::NOT_FOUND)?,
            &plan.user_text, turn.result_hash.as_deref().ok_or(wire::NOT_FOUND)?,
        )?;
        Ok((turn, messages))
    }

    /// 原号恢复绝不走 HTTP，包括已过期计划。结果落库后中断，只允许补写未发布的助手消息。
    fn recover(&self, request: &Request, local: &str, text: &str) -> Result<Value, String> {
        let (mut journal, stored, plan) =
            self.saved_turn(local, Some(&request.request_id.to_string()))?;
        if plan.start_request_id != request.request_id.to_string() || plan.user_text != text {
            return Err(wire::CONFLICT.into());
        }
        let turn = self.reconcile_turn(local, &mut journal, &stored, &plan)?;
        Ok(response(request, local, &turn))
    }

    /// 显式结束待核实任务仅释放本机槽位，保留实际模型状态、用量和历史摘要。
    pub(super) fn close_unknown(&self,request:&Request,local:&str,original:&str)->Result<Value,String>{
        let _lock=self.sender_lock()?;
        let (mut journal,_,plan)=self.saved_turn(local,Some(original))?;
        let key=plan.key();
        if plan.start_request_id!=original || journal.verify_existing(&plan)?.phase!="needs_confirmation"
            || journal.read_model(&key)?.0.phase!=ModelPhase::NeedsConfirmation || journal.result_published(&key)? {
            return Err(wire::CONFLICT.into())
        }
        journal.stop_turn(&key)?;
        let mut result=response(request,local,&journal.verify_existing(&plan)?);
        result["data"]["closedLocally"]=json!(journal.is_stopped(&key)?);
        Ok(result)
    }

    /// 查询和首轮发送持有同一把锁。只能补写已入账的结果，不能抢占正在外发的调用。
    pub(super) fn check_turn(
        &self, request: &Request, local: &str, original: &str,
    ) -> Result<Value, String> {
        let _lock = self.sender_lock()?;
        let (mut journal, stored, plan) = self.saved_turn(local, Some(original))?;
        if plan.start_request_id != original {
            return Err(wire::CONFLICT.into());
        }
        let turn = self.reconcile_turn(local, &mut journal, &stored, &plan)?;
        let mut value = response(request, local, &turn);
        if turn.phase=="needs_confirmation" && !journal.result_published(&plan.key())?{
            value["data"]["closedLocally"]=json!(journal.is_stopped(&plan.key())?);
        }
        if turn.phase == "succeeded" {
            let mut session = self.open_session().map_err(|e| e.code)?;
            let messages = session.read_published_turn(
                local, &plan.user_message_id,
                turn.assistant_message_id.as_deref().ok_or(wire::NOT_FOUND)?,
                &plan.user_text, turn.result_hash.as_deref().ok_or(wire::NOT_FOUND)?,
            )?;
            value["data"]["messages"] = super::message_page(messages);
            value["data"]["sourceSnapshot"]=json!(stored.plan.context.snapshot_hash);
            value["data"]["sourceBranch"]=json!(stored.plan.branch_id);
            value["data"]["proposalSchema"]=json!(stored.plan.context.proposal_schema_hash);
        }
        Ok(value)
    }

    fn reconcile_turn(
        &self, local: &str, journal: &mut AndroidTurnJournal, stored: &StoredPlan, plan: &TurnPlan,
    ) -> Result<TurnSummary, String> {
        let key = plan.key();
        let phase = journal.read_model(&key)?.0.phase;
        if phase == ModelPhase::InFlight {
            journal.mark_model_unknown(&key)?;
        }
        if phase == ModelPhase::Queued {
            journal.stop_turn(&key)?;
        }
        if phase != ModelPhase::Cancelled && phase != ModelPhase::Queued {
            let mut session = self.open_session().map_err(|e| e.code)?;
            session.inspect_turn(journal, plan, local, false)?;
        }
        if phase == ModelPhase::Succeeded
            && !journal.is_stopped(&key)?
            && !journal.result_published(&key)?
        {
            self.finish_stage(journal, stored, plan)?;
        }
        journal.verify_existing(plan)
    }

    /// 查询用宿主分配的持久事件号。不得把隔离端两条写入标记当成用户的计费或取消事件。
    pub fn read_turn(
        &self,
        local: &str,
        start: &str,
        after: u64,
        limit: u16,
    ) -> Result<crate::opencode_session::android_turn_journal::TurnPage, String> {
        let (journal, _, plan) = self.saved_turn(local, Some(start))?;
        journal.read_turn(&plan.key(), after, limit)
    }

    pub(super) fn stop_session(
        &mut self,
        request: &Request,
        local: &str,
    ) -> Result<Value, Failure> {
        if self.approved.as_ref().is_some_and(|a| a.local == local) {
            self.approved = None;
        }
        let (mut journal, _, plan) = self
            .saved_turn(local, None)
            .map_err(Failure::not_submitted)?;
        let turn = journal.stop_turn(&plan.key()).map_err(submitted)?;
        // 先撤销，后对账。没有发布用户消息时，隔离进程没有可供查询的标记。
        if turn.phase != "cancelled" {
            if let Ok(mut session) = self.open_session() {
                session
                    .inspect_turn(&mut journal, &plan, local, true)
                    .map_err(submitted)?;
            }
        }
        Ok(response(
            request,
            local,
            &journal.verify_existing(&plan).map_err(submitted)?,
        ))
    }

    pub(super) fn send_approved(
        &mut self,
        request: &Request,
        local: &str,
        text: &str,
    ) -> Result<Value, Failure> {
        let _guard = self.sender_lock().map_err(Failure::not_submitted)?;
        let Some(approval) = self
            .approved
            .as_ref()
            .filter(|a| a.start == request.request_id && a.local == local)
        else {
            return self.recover(request, local, text).map_err(|code| {
                if code == wire::NOT_FOUND {
                    Failure::not_submitted("OPENCODE_MODEL_UNAVAILABLE")
                } else {
                    submitted(code)
                }
            });
        };
        let (mut journal, stored) = self
            .turn_state(&approval.plan_id)
            .map_err(Failure::not_submitted)?;
        let plan = turn_plan(&stored, &request.request_id.to_string(), text)
            .map_err(Failure::not_submitted)?;
        if plan.plan_hash != approval.plan_hash
            || approval
                .endpoint
                .input(text)
                .map_err(Failure::not_submitted)?
                != stored.input
        {
            return Err(Failure::not_submitted(DENIED));
        }
        let grant = self
            .approved
            .take()
            .ok_or_else(|| Failure::not_submitted(DENIED))?;
        if !self
            .start_stage(&mut journal, &stored, &plan)
            .map_err(submitted)?
        {
            return self.recover(request, local, text).map_err(submitted);
        }
        let key = plan.key();
        let mut store_response = || -> Result<(), String> {
            if now() >= grant.expires || journal.is_stopped(&key)? {
                return Err(DENIED.into());
            }
            if stored.plan.endpoint.provider_id == super::mobile_range::PROVIDER {
                self.index_mobile_range(local,request.request_id)?;
            }
            let raw = self.host.post_model(&grant.endpoint, &stored.input)?;
            let answer = grant.endpoint.verify_response(&raw)?;
            let hash = digest(&encode(&json!({"proposalJson":answer.proposal_json}))?);
            let usage = json!({"inputTokens":answer.input_tokens.to_string(),"outputTokens":answer.output_tokens.to_string(),
                "currency":stored.plan.limit.currency,"actualMinorUnits":null,
                "billingState":if grant.endpoint.self_managed_free {"not_applicable"} else {"pending"},
                "providerReceiptRef":Uuid::new_v4().to_string()});
            journal.record_provider_response(
                &key,
                &answer.proposal_json,
                &hash,
                &usage,
                &answer.provider_id,
            )?;
            Ok(())
        };
        if let Err(code) = store_response() {
            journal.mark_model_unknown(&key).map_err(submitted)?;
            return Err(submitted(code));
        }
        if !journal.is_stopped(&key).map_err(submitted)? {
            self.finish_stage(&mut journal, &stored, &plan)
                .map_err(submitted)?;
        }
        Ok(response(
            request,
            local,
            &journal.verify_existing(&plan).map_err(submitted)?,
        ))
    }
}
