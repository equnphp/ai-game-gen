//! turn.prepare/turn.start 的上游 prompt_async 适配。正文不进入宿主日志。
use super::{
    KnownSession, Method, Request, Result, SessionJournal, TurnIntent, VerifiedService,
    check_upstream_id,
};
use serde_json::json;
use sha2::{Digest, Sha256};

pub struct PromptPlan {
    pub intent: TurnIntent,
    request: Request,
}

pub fn prepare_prompt(
    journal: &mut SessionJournal,
    session: &KnownSession,
    request_id: &str,
    text: &str,
    model_profile_id: &str,
    model_profile_hash: &str,
    context_hash: &str,
) -> Result<PromptPlan> {
    check_upstream_id(&session.upstream_id, "ses")?;
    let characters = text.chars().count();
    if text.trim().is_empty() || characters > 4096 || text.contains('\0') {
        return Err("OPENCODE_PROMPT_INVALID".into());
    }
    let prompt_hash = digest(text.as_bytes());
    let message_id = format!("msg_{}", uuid::Uuid::new_v4().simple());
    let request = Request {
        method: Method::Post,
        relative_path: format!("/session/{}/prompt_async", session.upstream_id),
        body: Some(
            serde_json::to_vec(&json!({
                "messageID":message_id,
                "parts":[{"type":"text","text":text}]
            }))
            .map_err(|_| "OPENCODE_PROMPT_INVALID")?,
        ),
    };
    let intent = TurnIntent {
        request_id: request_id.into(),
        local_session_id: session.scope.local_session_id.clone(),
        message_id,
        model_profile_id: model_profile_id.into(),
        model_profile_hash: model_profile_hash.into(),
        prompt_hash,
        context_hash: context_hash.into(),
        plan_hash: String::new(),
    };
    let mut plan = PromptPlan { intent, request };
    plan.intent.plan_hash = plan.rehash()?;
    journal.prepare_turn(session, &plan.intent)?;
    Ok(plan)
}

impl PromptPlan {
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// 发送前再次绑定正文、会话、模型配置和原请求，拒绝调用方改写任一字段。
    pub fn verify(&self) -> Result<()> {
        if self.rehash()? != self.intent.plan_hash {
            return Err("OPENCODE_TURN_PLAN_MISMATCH".into());
        }
        Ok(())
    }

    fn rehash(&self) -> Result<String> {
        let body = self.request.body().ok_or("OPENCODE_PROMPT_INVALID")?;
        let value = super::read_json(200, body).map_err(|_| "OPENCODE_PROMPT_INVALID")?;
        let text = value["parts"][0]["text"]
            .as_str()
            .ok_or("OPENCODE_PROMPT_INVALID")?;
        if self.request.method() != Method::Post
            || self.request.relative_path()
                != format!("/session/{}/prompt_async", upstream_session(self)?)
            || value["messageID"] != self.intent.message_id
            || value["parts"]
                .as_array()
                .is_none_or(|parts| parts.len() != 1)
            || value["parts"][0]["type"] != "text"
            || digest(text.as_bytes()) != self.intent.prompt_hash
        {
            return Err("OPENCODE_TURN_PLAN_MISMATCH".into());
        }
        let preimage = serde_json::to_vec(&json!({
            "contextHash":self.intent.context_hash,
            "messageId":self.intent.message_id,
            "modelProfileHash":self.intent.model_profile_hash,
            "modelProfileId":self.intent.model_profile_id,
            "promptHash":self.intent.prompt_hash,
            "requestId":self.intent.request_id,
            "sessionId":upstream_session(self)?
        }))
        .map_err(|_| "OPENCODE_PROMPT_INVALID")?;
        Ok(digest(&preimage))
    }
}

fn upstream_session(plan: &PromptPlan) -> Result<&str> {
    let path = plan
        .request
        .relative_path()
        .strip_prefix("/session/")
        .and_then(|value| value.strip_suffix("/prompt_async"))
        .ok_or("OPENCODE_PROMPT_INVALID")?;
    check_upstream_id(path, "ses")?;
    Ok(path)
}

/// 只有原 Prepared 意图可进入此入口。204 仅表示上游受理，不代表模型完成。
pub fn start_prompt(
    plan: &PromptPlan,
    journal: &mut SessionJournal,
    service: &impl VerifiedService,
) -> Result<()> {
    plan.verify()?;
    let Some(stored) = journal.turn_status(&plan.intent.request_id)? else {
        return Err("OPENCODE_TURN_NOT_FOUND".into());
    };
    if stored.state != super::TurnState::Prepared(plan.intent.clone()) {
        return Err("OPENCODE_TURN_ALREADY_SUBMITTED".into());
    }
    let reader = super::ReadOnlySessionClient::new(journal, service);
    match reader.post_no_content(plan.request(), super::read_only::QUERY_TIMEOUT) {
        Ok(()) => journal.turn_accepted(&plan.intent.request_id),
        Err(error) => {
            // 无法判断上游是否已接收时不重发；保留原 messageID 供回读对账。
            journal.turn_unknown(&plan.intent.request_id)?;
            Err(error)
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
