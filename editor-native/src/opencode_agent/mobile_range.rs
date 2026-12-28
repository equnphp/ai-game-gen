//! Android 模型授权必须由此设备上的用户明确确认。桌面配对和随包 worker 模型轮次互斥。
use super::*;
use crate::{
    agent_profile::ModelProfile,
    job_store::{digest, now},
    opencode_session::{
        android_chat_endpoint::ChatEndpoint, android_store_binder::encode,
        android_store_client::resolve_session, android_wire as wire,
    },
};
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

const DENIED: &str = "OPENCODE_MODEL_GRANT_INVALID";
pub(super) const PROVIDER: &str = "gamegen-android-chat-completions";

/// 仅桌面配对凭据确实不存在时，才能由手机准备全新授权。损坏的凭据不触发自动降级。
pub(super) fn needs_mobile(root: &Path, project: &str) -> Result<bool, String> {
    match fs::symlink_metadata(root.join(format!("range-{project}.offer"))) {
        Ok(meta) if meta.is_file() => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        _ => Err(DENIED.into()),
    }
}

impl AndroidAgentHost {
    pub(super) fn range_request(
        &mut self,
        request: &Request,
        local: Uuid,
        text: &str,
        branch: &str,
        revision: &str,
        snapshot: &str,
        catalog: &str,
    ) -> Result<Value, Failure> {
        let fail = Failure::not_submitted;
        if !needs_mobile(&self.private_root, &self.project_id).map_err(fail)? {
            return self.desktop_range(request, local, text, branch, revision, snapshot, catalog);
        }
        // 独立模型任务尚未有手机直连的授权界面，配对过期不得回退为靶场请求。
        if crate::asset3d::requested(text)||crate::project_dialogue::production::requested(text){return Err(fail(DENIED.into()))}
        let scope = self.scope().map_err(fail)?;
        let installation = self.host.read_installation().map_err(fail)?;
        self.host
            .check_turn_installation(&installation)
            .map_err(fail)?;
        let binding = &installation.installed.binding;
        let upstream = {
            let core = CoreHost::open_installed(&self.projects_root).map_err(fail)?;
            resolve_session(
                &self.host,
                &core,
                &self.private_root,
                scope,
                &local.to_string(),
            )
            .map_err(fail)?
        };
        // 端点仅由 Android 原生凭据框取得，绝不从工程、历史配对、模型建议或环境变量读取。
        let mut config = self
            .host
            .range_consent(&json!({"step":"configure"}))
            .map_err(fail)?;
        let parsed = ChatEndpoint::parse_range(&config);
        config.fill(0);
        let endpoint = parsed.map_err(fail)?;
        let input = endpoint.input(text).map_err(fail)?;
        let limit = approved_limit(&endpoint, 2).map_err(fail)?;
        let eid = turns::stable_id("endpoint", &endpoint.endpoint_hash(), PROVIDER);
        let profile_id = turns::stable_id("profile", &eid, &endpoint.model);
        let profile = ModelProfile {
            profile_id: profile_id.clone(),
            name: "OpenCode Android".into(),
            provider_id: PROVIDER.into(),
            model_id: endpoint.model.clone(),
            endpoint_profile_id: Some(eid.clone()),
            credential_ref: None,
            context_tokens: limit.max_input_tokens + limit.max_output_tokens,
            temperature: 0.,
            capabilities: vec!["text".into()],
            capability_evidence: "declared".into(),
            egress: "user_configured_remote".into(),
            pricing_version: limit.pricing_version.clone(),
        };
        let profiles = self.profiles()?;
        let (before, _) = profiles.load().map_err(fail)?;
        let next = before
            .checked_add(1)
            .ok_or_else(|| Failure::not_submitted(DENIED))?;
        let profile_hash =
            digest(&serde_json::to_vec(&profile).map_err(|_| Failure::not_submitted(DENIED))?);
        let version = (!endpoint.api_key.is_empty()).then_some(next);
        let plan_id = Uuid::new_v4().to_string();
        let expires = now() + 240_000;
        let hash = endpoint.input_hash().map_err(fail)?;
        let egress = digest(
            &encode(&json!([hash, endpoint.endpoint_hash(), endpoint.model])).map_err(fail)?,
        );
        let proposal_schema=if crate::motion_snapshot::recipe::requested(text){
            crate::motion_snapshot::recipe::schema_hash()
        }else if crate::opencode_session::ops_requested(text){crate::opencode_session::OPS_SCHEMA.to_owned()}else{desktop_range::SCHEMA.to_owned()};
        let plan = json!({
            "schema":"gg-android-opencode-turn-plan/1","planId":plan_id,
            "binding":{"localPrincipalId":scope.local_principal_id,"projectId":scope.project_id,
                "serviceStoreId":scope.service_store_id,"componentId":binding.component_id,
                "generation":binding.generation,"runtimeBuild":binding.runtime_build},
            "branchId":branch,"localSessionId":local.to_string(),"upstreamSessionId":upstream,
            "profileRevision":next,"modelProfileId":profile_id,"modelProfileHash":profile_hash,
            "endpoint":{"endpointProfileId":eid,"endpointRevision":next.to_string(),
                "endpointHash":endpoint.endpoint_hash(),"providerId":PROVIDER,"modelId":endpoint.model,
                "protocol":"chat_completions","egress":"external","credentialVersion":version.map(|v| v.to_string())},
            "context":{"snapshotHash":snapshot,"contextHash":hash,"schemaCatalogHash":catalog,
                "skillVersions":[],"egressScopeHash":egress,"proposalSchemaHash":proposal_schema},
            "promptHash":digest(text.as_bytes()),"inputHash":hash,"allowedTools":[],
            "limit":limit,"expiresAtUnixMs":expires
        });
        let plan_hash = HostPlan::from_value(plan.clone())
            .and_then(|p| p.plan_hash())
            .map_err(fail)?;
        let budget = endpoint.budget().map_err(fail)?;
        // 第二次确认时没有任何数据库事务。只有此请求的回执才可附到同一份计划。
        let answer=self.host.range_consent(&json!({"step":"confirm","planHash":plan_hash,
            "project":self.project_id,"revision":revision,"prompt":text,"endpoint":endpoint.endpoint,
            "model":endpoint.model,"maxInputTokens":budget.max_input_tokens,
            "maxOutputTokens":budget.max_output_tokens,"selfManagedFree":budget.self_managed_free})).map_err(fail)?;
        if answer != plan_hash.as_bytes() || now() + 30_000 >= expires {
            return Err(Failure::not_submitted(DENIED));
        }
        let auth = json!({"schema":"gg-android-opencode-turn-authorization/1",
            "authorizationReceiptId":Uuid::new_v4().to_string(),"planId":plan_id,"planHash":plan_hash,
            "localPrincipalId":scope.local_principal_id,"egressScopeHash":egress,"limit":limit,
            "expiresAtUnixMs":expires});
        let saved = profiles.save(before, profile.clone()).map_err(fail)?;
        if saved.revision != next
            || saved.profile_id != profile_id
            || saved.profile_hash != profile_hash
        {
            return Err(Failure::not_submitted(DENIED));
        }
        self.prepare_turn(request, plan, auth, &input)?;
        let (current, rows) = profiles.load().map_err(fail)?;
        if current != next || !rows.contains(&profile) {
            return Err(Failure::not_submitted(DENIED));
        }
        self.bind_approved_model(
            request.request_id,
            &plan_id,
            &plan_hash,
            endpoint,
            version,
            2,
        )
        .map_err(fail)?;
        let result = self.send_approved(request, &local.to_string(), text);
        self.approved = None;
        result
    }

    /// 网络前持久化恢复索引。授权与端点凭据绝不能进入这个文件。
    pub(super) fn index_mobile_range(&self, local: &str, start: Uuid) -> Result<(), String> {
        let file = self
            .private_root
            .join(format!("last-range-{}", self.project_id));
        let pending = self.private_root.join(format!(".range-{start}.pending"));
        let bytes = encode(&json!({"local":local,"start":start.to_string()}))?;
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&pending)
            .map_err(|_| wire::UNAVAILABLE)?;
        let result = f
            .write_all(&bytes)
            .and_then(|_| f.sync_all())
            .and_then(|_| fs::rename(&pending, file));
        if result.is_err() {
            let _ = fs::remove_file(&pending);
            return Err(wire::UNAVAILABLE.into());
        }
        Ok(())
    }
}
