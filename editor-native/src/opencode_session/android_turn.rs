//! Android OpenCode turn.prepare 的纯数据合同。只构造和校验计划，不发送模型请求。

use super::{Result, android_wire as wire, check_upstream_id};
use crate::job_store::digest;
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub model_profile_id: String,
    pub profile_revision: u64,
    pub endpoint_profile_id: String,
    pub authorization_receipt_id: String,
    pub max_calls: u32,
}

impl Grant {
    pub fn hash(&self, plan_id: &str, plan_hash: &str, model_call_id: &str, input_hash: &str) -> Result<String> {
        if self.max_calls != 1 || !uuid(plan_id) || !uuid(&self.model_profile_id)
            || !uuid(&self.endpoint_profile_id) || !uuid(&self.authorization_receipt_id)
            || !sha(plan_hash) || !uuid(model_call_id) || !sha(input_hash)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        let bytes = crate::opencode_session::android_store_binder::encode(&json!({
            "planId":plan_id,"planHash":plan_hash,"modelCallId":model_call_id,"inputHash":input_hash,
            "modelProfileId":self.model_profile_id,"profileRevision":self.profile_revision,
            "endpointProfileId":self.endpoint_profile_id,"authorizationReceiptId":self.authorization_receipt_id,
            "maxCalls":self.max_calls,
        }))?;
        Ok(digest(&bytes))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnPlan {
    pub turn_id: String,
    pub start_request_id: String,
    pub plan_id: String,
    pub plan_hash: String,
    pub upstream_session_id: String,
    pub user_message_id: String,
    pub user_text: String,
    pub model_call_id: String,
    pub input_hash: String,
    pub grant: Grant,
    pub grant_hash: String,
}

impl TurnPlan {
    pub fn validate(&self) -> Result<()> {
        if !uuid(&self.turn_id) || !uuid(&self.start_request_id) || !uuid(&self.plan_id)
            || !sha(&self.plan_hash) || !sha(&self.input_hash) || !sha(&self.grant_hash)
            || !uuid(&self.model_call_id) || self.user_text.is_empty()
            || self.user_text.len() > 8192 || self.user_text.contains('\0')
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        check_upstream_id(&self.upstream_session_id, "ses")?;
        check_upstream_id(&self.user_message_id, "msg")?;
        let expected = self.grant.hash(&self.plan_id, &self.plan_hash, &self.model_call_id, &self.input_hash)?;
        if expected != self.grant_hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        Ok(())
    }

    /// 持久原请求摘要覆盖 startTurn.params；grantHash 仍由独立预像计算。
    pub fn request_hash(&self) -> Result<String> {
        self.validate()?;
        let bytes = crate::opencode_session::android_store_binder::encode(&self.start_params())?;
        Ok(digest(&bytes))
    }

    pub fn key(&self) -> ModelKey {
        ModelKey { turn_id:self.turn_id.clone(), start_request_id:self.start_request_id.clone(),
            plan_hash:self.plan_hash.clone(), model_call_id:self.model_call_id.clone(), input_hash:self.input_hash.clone() }
    }

    pub(crate) fn start_params(&self) -> serde_json::Value {
        json!({
            "turnId":self.turn_id,"startRequestId":self.start_request_id,"planHash":self.plan_hash,
            "planId":self.plan_id,"upstreamSessionId":self.upstream_session_id,
            "userMessageId":self.user_message_id,"userText":self.user_text,
            "modelCallId":self.model_call_id,"inputHash":self.input_hash,"grantHash":self.grant_hash,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelKey {
    pub turn_id: String,
    pub start_request_id: String,
    pub plan_hash: String,
    pub model_call_id: String,
    pub input_hash: String,
}

impl ModelKey {
    pub fn validate(&self) -> Result<()> {
        if !uuid(&self.turn_id) || !uuid(&self.start_request_id) || !sha(&self.plan_hash)
            || !uuid(&self.model_call_id) || !sha(&self.input_hash)
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        Ok(())
    }

    pub fn matches(&self, plan: &TurnPlan) -> bool {
        self.turn_id == plan.turn_id && self.start_request_id == plan.start_request_id
            && self.plan_hash == plan.plan_hash && self.model_call_id == plan.model_call_id
            && self.input_hash == plan.input_hash
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelResult {
    pub assistant_message_id: String,
    pub result_hash: String,
    pub proposal_json: String,
}

impl ModelResult {
    pub fn validate(&self) -> Result<()> {
        check_upstream_id(&self.assistant_message_id, "msg")?;
        if !sha(&self.result_hash) || self.proposal_json.is_empty() || self.proposal_json.contains('\0') {
            return Err(wire::INVALID_REQUEST.into());
        }
        // resultHash 固定的是规范 {proposalJson} 对象，不是助手消息或任意模型文本。
        let bytes = crate::opencode_session::android_store_binder::encode(&json!({
            "proposalJson": self.proposal_json,
        }))?;
        if bytes.len() > super::android_turn_broker_wire::MAX_PIPE_BYTES { return Err(wire::LIMIT.into()); }
        if digest(&bytes) != self.result_hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        Ok(())
    }
}

fn uuid(value: &str) -> bool { crate::job_store::uuid_text(value) }
fn sha(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64
        && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> TurnPlan {
        let grant = Grant {
            model_profile_id: "11111111-1111-4111-8111-111111111111".into(),
            profile_revision: 1,
            endpoint_profile_id: "22222222-2222-4222-8222-222222222222".into(),
            authorization_receipt_id: "33333333-3333-4333-8333-333333333333".into(),
            max_calls: 1,
        };
        let plan_hash = format!("sha256:{}", "a".repeat(64));
        let input_hash = format!("sha256:{}", "b".repeat(64));
        let grant_hash = grant.hash("44444444-4444-4444-8444-444444444444", &plan_hash,
            "55555555-5555-4555-8555-555555555555", &input_hash).unwrap();
        TurnPlan {
            turn_id: "66666666-6666-4666-8666-666666666666".into(),
            start_request_id: "77777777-7777-4777-8777-777777777777".into(),
            plan_id: "44444444-4444-4444-8444-444444444444".into(),
            plan_hash,
            upstream_session_id: "ses_test".into(),
            user_message_id: "msg_test".into(),
            user_text: "生成基础体靶场".into(),
            model_call_id: "55555555-5555-4555-8555-555555555555".into(),
            input_hash,
            grant,
            grant_hash,
        }
    }

    #[test]
    fn valid_plan_and_request_hash_are_stable() {
        let value = plan();
        value.validate().unwrap();
        let first = value.request_hash().unwrap();
        let second = value.request_hash().unwrap();
        assert_eq!(first, second);
        let key = ModelKey {
            turn_id:value.turn_id.clone(), start_request_id:value.start_request_id.clone(),
            plan_hash:value.plan_hash.clone(), model_call_id:value.model_call_id.clone(), input_hash:value.input_hash.clone(),
        };
        assert!(key.matches(&value));
        key.validate().unwrap();
    }

    #[test]
    fn grant_tamper_and_extra_call_are_rejected() {
        let mut value = plan();
        value.grant.max_calls = 2;
        assert!(value.validate().is_err());
        let mut value = plan();
        value.grant.authorization_receipt_id = "not-a-uuid".into();
        assert!(value.validate().is_err());
        let mut value = plan();
        value.user_text = "a".repeat(8193);
        assert!(value.validate().is_err());
        let mut value = plan();
        value.grant_hash = format!("sha256:{}", "0".repeat(64));
        assert!(value.validate().is_err());
    }

    #[test]
    fn model_result_requires_message_identity_and_hash() {
        let proposal = "{\"target\":\"box\"}";
        let result_hash = digest(&crate::opencode_session::android_store_binder::encode(&json!({"proposalJson":proposal})).unwrap());
        ModelResult { assistant_message_id:"msg_result".into(), result_hash, proposal_json:proposal.into() }.validate().unwrap();
        assert!(ModelResult { assistant_message_id:"msg_result".into(), result_hash:"bad".into(), proposal_json:proposal.into() }.validate().is_err());
        assert!(ModelResult { assistant_message_id:"msg_result".into(), result_hash:format!("sha256:{}", "c".repeat(64)), proposal_json:proposal.into() }.validate().is_err());
    }
}