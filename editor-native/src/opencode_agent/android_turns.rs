//! 已登记模型轮次的宿主编排。写入用户消息、网络认领、持久结果和助手消息四步分开确认。
use super::*;
use crate::{
    job_store::{digest, now},
    opencode_session::{
        android_plan_store::StoredPlan,
        android_store_binder::encode,
        android_turn::{Grant, TurnPlan},
        android_turn_broker_wire::ModelPhase,
        android_turn_journal::{AndroidTurnJournal, StartOutcome},
        android_wire as wire,
    },
};
use uuid::Uuid;

fn id() -> String {
    Uuid::new_v4().to_string()
}

// 同一份原请求在重开时复用全部标识，禁止按重连时间或 epoch 派生新轮次。
pub(super) fn stable_id(label: &str, start: &str, plan: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(format!("gg-turn-v1/{label}/{start}/{plan}").as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

pub(super) fn turn_plan(stored: &StoredPlan, start: &str, text: &str) -> Result<TurnPlan, String> {
    let plan = &stored.plan;
    let plan_hash = plan.plan_hash()?;
    let model_call_id = stable_id("model", start, &plan_hash);
    let grant = Grant {
        model_profile_id: plan.model_profile_id.clone(),
        profile_revision: plan.profile_revision as u64,
        endpoint_profile_id: plan.endpoint.endpoint_profile_id.clone(),
        authorization_receipt_id: stored.authorization.authorization_receipt_id.clone(),
        max_calls: plan.limit.max_calls,
    };
    let grant_hash = grant.hash(&plan.plan_id, &plan_hash, &model_call_id, &plan.input_hash)?;
    let value = TurnPlan {
        turn_id: stable_id("turn", start, &plan_hash),
        start_request_id: start.to_owned(),
        plan_id: plan.plan_id.clone(),
        plan_hash: plan_hash.clone(),
        upstream_session_id: plan.upstream_session_id.clone(),
        user_message_id: format!(
            "msg_{}",
            stable_id("user", start, &plan_hash).replace('-', "")
        ),
        user_text: text.to_owned(),
        model_call_id,
        input_hash: plan.input_hash.clone(),
        grant,
        grant_hash,
    };
    value.validate()?;
    if digest(text.as_bytes()) != plan.prompt_hash {
        return Err(wire::SCOPE_MISMATCH.into());
    }
    Ok(value)
}

impl AndroidAgentHost {
    pub(super) fn turn_state(
        &self,
        plan_id: &str,
    ) -> Result<(AndroidTurnJournal, StoredPlan), String> {
        let scope = self.scope()?;
        let core = CoreHost::open_installed(&self.projects_root)?;
        let installation = self.host.read_installation()?;
        let journal = AndroidTurnJournal::open(
            &core,
            &self.private_root,
            &installation.installed,
            scope,
        )?;
        let plans = AndroidPlanStore::open(&core, &self.private_root)?;
        let stored = plans.load(plan_id, now())?;
        if stored.plan.binding.local_principal_id != scope.local_principal_id
            || stored.plan.binding.project_id != scope.project_id
            || stored.plan.binding.service_store_id != scope.service_store_id
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        Ok((journal, stored))
    }

    pub(super) fn start_stage(
        &self,
        journal: &mut AndroidTurnJournal,
        stored: &StoredPlan,
        plan: &TurnPlan,
    ) -> Result<bool, String> {
        let mut session = self.open_session().map_err(|e| e.code)?;
        let local = &stored.plan.local_session_id;
        let outcome = journal
            .start_authorized_turn(plan, stored, now())
            .map_err(|e| format!("authorize:{e}"))?;
        let key = plan.key();
        if let StartOutcome::Existing(_) = outcome {
            // 丢失响应时仅对账，不得重新派发。助手结果已存在时也不能再次写消息。
            session.inspect_turn(journal, plan, local, false)?;
            return Ok(false);
        }
        if let Err(error) = session.write_turn(
            &self.host,
            journal,
            plan,
            local,
            true,
            stored.authorization.expires_at_unix_ms,
        ) {
            if journal.read_model(&key)?.0.phase == ModelPhase::InFlight {
                journal.mark_model_unknown(&key)?;
            } else {
                journal.stop_turn(&key)?;
            }
            return Err(error);
        }
        if journal.read_model(&key)?.0.phase != ModelPhase::InFlight {
            return Err(wire::CONFLICT.into());
        }
        Ok(true)
    }

    pub(super) fn finish_stage(
        &self,
        journal: &mut AndroidTurnJournal,
        stored: &StoredPlan,
        plan: &TurnPlan,
    ) -> Result<(), String> {
        let mut session = self.open_session().map_err(|e| e.code)?;
        session.write_turn(
            &self.host,
            journal,
            plan,
            &stored.plan.local_session_id,
            false,
            0,
        )
    }

    /// 设备探针使用固定夹具或用户委派给桌面编程工具的单次结果。两者均不提供宿主外发授权。
    pub(crate) fn probe_turn(
        &self,
        plan_id: &str,
        user_text: &str,
        coding_task: Option<Uuid>,
    ) -> Result<Value, String> {
        let (mut journal, stored) = self.turn_state(plan_id)?;
        let plan = turn_plan(
            &stored,
            &coding_task.map(|v| v.to_string()).unwrap_or_else(id),
            user_text,
        )?;
        let key = plan.key();
        let local = &stored.plan.local_session_id;
        if !self
            .start_stage(&mut journal, &stored, &plan)
            .map_err(|e| format!("start:{e}"))?
        {
            return Err(wire::CONFLICT.into());
        }
        let first = journal.read_turn(&key, 0, 1)?;
        if first.turn.phase != "running" || first.events.len() != 1 || !first.has_more {
            return Err("TURN_EVENT_ORDER".into());
        }
        // 在 16K 码点和 32 KiB 信封上限之外验证模型管道及消息回读。
        let long = format!(r#"{{"target":"box","probe":"{}"}}"#, "靶".repeat(24000));
        let external = match coding_task {
            None => None,
            Some(task) => match self.coding_fixture(task, user_text) {
                Ok(value) => Some(value),
                Err(code) => {
                    journal.mark_model_unknown(&key)?;
                    journal.stop_turn(&key)?;
                    return Err(code);
                }
            },
        };
        let proposal = external
            .as_ref()
            .and_then(|v| v["proposalJson"].as_str())
            .unwrap_or(&long);
        let hash = digest(&encode(&json!({"proposalJson":proposal}))?);
        if let Some(value) = &external {
            // 开发工具用量不等于供应商账单；不生成供应商任务号或结算凭证。
            let usage = json!({"inputTokens":value["inputTokens"].to_string(),
                "outputTokens":value["outputTokens"].to_string(),"currency":null,"actualMinorUnits":null,
                "billingState":"not_applicable","providerReceiptRef":null});
            journal.record_model_response(&key, proposal, &hash, &usage)?;
        } else {
            journal.record_model_result(&key, proposal, &hash)?;
        }
        if journal.read_turn(&key, 0, 64)?.turn.phase == "succeeded" {
            return Err("TURN_EARLY_SUCCESS".into());
        }
        // 在两次发布之间关闭旧账本。重开必须只消费已有结果，不可重新认领网络。
        drop(journal);
        let (mut journal, reloaded) = self.turn_state(plan_id)?;
        if journal.result_published(&key)?
            || journal.read_model(&key)?.0.phase != ModelPhase::Succeeded
            || journal.verify_existing(&plan)?.phase != "running"
        {
            return Err("TURN_RESULT_RECOVERY_INVALID".into());
        }
        self.finish_stage(&mut journal, &reloaded, &plan)
            .map_err(|e| format!("result:{e}"))?;
        drop(journal);
        let (mut journal, stored) = self.turn_state(plan_id)?;
        if self
            .start_stage(&mut journal, &stored, &plan)
            .map_err(|e| format!("replay:{e}"))?
        {
            return Err("TURN_REPLAY_DISPATCH".into());
        }
        let mut session = self.open_session().map_err(|e| e.code)?;
        let head = session.head()?.ok_or(wire::NOT_FOUND)?;
        let terminal = journal.stop_turn(&key)?;
        session
            .inspect_turn(&mut journal, &plan, local, true)
            .map_err(|e| format!("stop:{e}"))?;
        let page = journal.read_turn(&key, 1, 64)?;
        if terminal != page.turn
            || terminal.phase != "succeeded"
            || terminal.result_hash.as_ref() != Some(&hash)
            || terminal.assistant_message_id.is_none()
            || page.has_more
            || page.events.len() != 2
            || session.head()?.ok_or(wire::NOT_FOUND)?.generation != head.generation
        {
            return Err("TURN_RECOVERY_INVALID".into());
        }
        let messages = session
            .read_messages(local, 100)
            .map_err(|e| format!("messages:{e}"))?;
        if messages.len() != 2 || messages[0].text != user_text || messages[1].text != proposal {
            return Err("TURN_MESSAGES_INVALID".into());
        }
        Ok(
            json!({"status":"OPENCODE_TURN_BINDER_PROBE_OK","model":if external.is_some(){"desktop_opencode_result"}else{"offline_fixture"},
            "usage":journal.broker_receipt(&key)?["usage"],"phoneNetworkCalls":0,"proposalBytes":proposal.len(),"messages":messages.len(),"turnId":plan.turn_id,"startRequestId":plan.start_request_id,
            "assistantMessageId":terminal.assistant_message_id,"resultHash":hash,"generation":head.generation,
            "recovered":true,"reopenedBetweenWrites":true,"stopAfterCompletion":true,"events":terminal.last_event_seq}),
        )
    }
}

// 仅调试 APK 的 instrumentation 被显式指定任务号时使用。只交换编程题和原文，
// 不开放套接字、通用命令、路径参数、密钥或工程采用动作。正式发送入口从不读取此目录。
impl AndroidAgentHost {
    fn coding_fixture(&self, task: Uuid, text: &str) -> Result<Value, String> {
        use std::{
            fs,
            io::Read,
            time::{Duration, Instant},
        };
        let dir = self.private_root.join(format!("coding-probe-{task}"));
        fs::create_dir(&dir).map_err(|_| wire::CONFLICT)?;
        let pending = dir.join("request.pending");
        fs::write(
            &pending,
            encode(&json!({"taskId":task.to_string(),"userText":text}))?,
        )
        .and_then(|_| fs::rename(pending, dir.join("request.json")))
        .map_err(|_| wire::UNAVAILABLE)?;
        let reply = dir.join("reply.json");
        let deadline = Instant::now() + Duration::from_secs(180);
        while !reply.exists() {
            if dir.join("abort").exists() {
                return Err(wire::UNAVAILABLE.into());
            }
            if Instant::now() >= deadline {
                return Err(wire::TIMEOUT.into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let mut bytes = Vec::new();
        if !reply
            .symlink_metadata()
            .map_err(|_| wire::UNAVAILABLE)?
            .file_type()
            .is_file()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        fs::File::open(&reply)
            .map_err(|_| wire::UNAVAILABLE)?
            .take(16385)
            .read_to_end(&mut bytes)
            .map_err(|_| wire::UNAVAILABLE)?;
        let data =
            crate::core_host::wire::parse(&bytes, 16384).map_err(|_| wire::INVALID_REQUEST)?;
        crate::core_host::wire::shape(
            &data,
            &[
                "taskId",
                "providerId",
                "inputTokens",
                "outputTokens",
                "proposalJson",
            ],
        )
        .map_err(|_| wire::INVALID_REQUEST)?;
        if data["taskId"] != task.to_string()
            || !data["providerId"]
                .as_str()
                .is_some_and(|id| id.starts_with("msg_") && id.len() <= 256)
            || !data["inputTokens"]
                .as_u64()
                .is_some_and(|n| (1..=32768).contains(&n))
            || !data["outputTokens"]
                .as_u64()
                .is_some_and(|n| (1..=512).contains(&n))
            || !data["proposalJson"].as_str().is_some_and(|text| {
                !text.trim().is_empty() && text.len() <= 8192 && !text.contains('\0')
            })
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        // 由预先登记的题目选择校验器。绝不根据外部回复猜测类型或回退到较宽的结构。
        if text == crate::opencode_session::RANGE_TASK || text == crate::opencode_session::OPS_TASK {
            let raw = data["proposalJson"].as_str().ok_or(wire::INVALID_REQUEST)?;
            let value=crate::opencode_session::android_fps::validate(raw)?;
            if (text == crate::opencode_session::OPS_TASK) != (value["goal"]=="defuse"){
                return Err(wire::INVALID_REQUEST.into())
            }
            return Ok(data);
        }
        // 单靶题仍只接受原有四字段。
        let target = crate::core_host::wire::parse(
            data["proposalJson"].as_str().ok_or(wire::INVALID_REQUEST)?.as_bytes(), 8192,
        ).map_err(|_| wire::INVALID_REQUEST)?;
        crate::core_host::wire::shape(&target, &["name", "position", "speed", "score"])
            .map_err(|_| wire::INVALID_REQUEST)?;
        if !target["name"].as_str().is_some_and(|name|
            !name.trim().is_empty() && name.chars().count() <= 24 && !name.chars().any(char::is_control))
            || !target["position"].as_array().is_some_and(|xyz|
                xyz.len() == 3 && xyz.iter().all(|n| n.as_i64().is_some_and(|i| i32::try_from(i).is_ok())))
            || !target["speed"].as_u64().is_some_and(|n| (1..=5).contains(&n))
            || !target["score"].as_u64().is_some_and(|n| (1..=1_000_000).contains(&n))
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(data)
    }
}
