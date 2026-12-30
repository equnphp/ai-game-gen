//! 手机原版 OpenCode 负责模型调用；隔离工作进程按原号保存并读回提案。
use super::*;
use crate::{
    job_store::{digest, now},
    opencode_session::{
        RANGE_TASK, android_store_binder::encode, android_store_client::resolve_session,
        android_wire as wire,
    },
};
use std::{fs, io::Read, path::Path};
use uuid::Uuid;

const UNAVAILABLE: &str = "OPENCODE_MODEL_UNAVAILABLE";
const DENIED: &str = "OPENCODE_MODEL_GRANT_INVALID";
const PROFILE: &str = crate::project_dialogue::pair::MODEL;
pub(super) const SCHEMA: &str =
    "sha256:a4d6111fb7c696fe4135f5562975da43ec935a9a5fcdfad1d1f99d42610144bd";

fn read(path: &Path, fields: &[&str]) -> Result<Value, String> {
    if !fs::symlink_metadata(path)
        .map_err(|_| UNAVAILABLE)?
        .is_file()
    {
        return Err(DENIED.into());
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .map_err(|_| UNAVAILABLE)?
        .take(16385)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    let v = crate::core_host::wire::parse(&bytes, 16384).map_err(|_| DENIED)?;
    crate::core_host::wire::shape(&v, fields).map_err(|_| DENIED)?;
    Ok(v)
}

// 任务在授权前由用户明确指定。不能根据模型返回的内容切换校验器。
fn instructions(text: &str) -> &'static str {
    if crate::project_dialogue::production::requested(text) {
        crate::project_dialogue::production::instructions(text)
    } else if crate::motion_snapshot::recipe::requested(text) {
        crate::motion_snapshot::recipe::TASK
    } else if crate::asset3d::requested(text) {
        crate::asset3d::TASK
    } else if crate::opencode_session::ops_requested(text) {
        crate::opencode_session::OPS_TASK
    } else {
        RANGE_TASK
    }
}

fn prompt(text: &str) -> String {
    format!("{text}。{}", instructions(text))
}

pub(crate) fn check_prompt(text: &str) -> Result<(), String> {
    let actual = prompt(text);
    let limit = if crate::project_dialogue::production::requested(text) {
        4096
    } else {
        1024
    };
    if !crate::gameplay::blueprint::structure_edit::check(text)
        || !crate::gameplay::blueprint::ui_edit::check(text)
        || !crate::gameplay::blueprint::resident_edit::check(text)
        || !crate::gameplay::blueprint::guide_edit::check(text)
        || !crate::gameplay::blueprint::encounter_edit::check(text)
        || !crate::gameplay::blueprint::chain_edit::check(text)
        || !crate::gameplay::blueprint::append::check(text)
        || text.trim().is_empty()
        || actual.len() > limit
        || text.contains(['@', '\\', '\0'])
        || text.contains("://")
    {
        return Err(DENIED.into());
    }
    Ok(())
}

/// 仅保存原号索引。恢复后仍须由同一主体的账本核对会话、轮次以及消息摘要。
pub(crate) fn last_range(projects: &Path, project: Uuid) -> Option<(Uuid, Uuid)> {
    let v = read(
        &projects.parent()?.join(format!("last-range-{project}")),
        &["local", "start"],
    )
    .ok()?;
    Some((
        Uuid::parse_str(v["local"].as_str()?).ok()?,
        Uuid::parse_str(v["start"].as_str()?).ok()?,
    ))
}

impl AndroidAgentHost {
    pub(super) fn embedded_range(
        &self,
        request: &Request,
        local: Uuid,
        text: &str,
        branch: &str,
        revision: &str,
        snapshot: &str,
        catalog: &str,
    ) -> Result<Value, Failure> {
        let denied = Failure::not_submitted;
        check_prompt(text).map_err(denied)?;
        let (task, expires) = (Uuid::new_v4(), now() + 120000);
        let dir = self
            .private_root
            .join(format!("android-range-{}", request.request_id));
        // 认领同一任务必须原子排他。重启后只有原号对账，不复用旧授权。
        fs::create_dir(&dir).map_err(|_| Failure::not_submitted(DENIED))?;
        let _sender = self.sender_lock().map_err(denied)?;
        let scope = self.scope().map_err(denied)?;
        let core = CoreHost::open_installed(&self.projects_root).map_err(denied)?;
        let upstream = resolve_session(
            &self.host,
            &core,
            &self.private_root,
            scope,
            &local.to_string(),
        )
        .map_err(denied)?;
        let installation = self.host.read_installation().map_err(denied)?;
        self.host
            .check_turn_installation(&installation)
            .map_err(denied)?;
        let binding = &installation.installed.binding;
        let schema = if crate::gameplay::resident_chat::requested(text) {
            crate::gameplay::resident_chat::schema()
        } else if let Some(m) = crate::gameplay::blueprint::structure_edit::mode(text) {
            crate::gameplay::blueprint::structure_edit::schema(m)
        } else if let Some(m) = crate::gameplay::blueprint::ui_edit::mode(text) {
        crate::gameplay::blueprint::ui_edit::schema(m)
    } else if let Some(m) = crate::gameplay::blueprint::resident_edit::mode(text) {
        crate::gameplay::blueprint::resident_edit::schema(m)
    } else if let Some(m) = crate::gameplay::blueprint::guide_edit::mode(text) {
            crate::gameplay::blueprint::guide_edit::schema(m)
        } else if let Some(m) = crate::gameplay::blueprint::encounter_edit::mode(text) {
            crate::gameplay::blueprint::encounter_edit::schema(m)
        } else if let Some(m) = crate::gameplay::blueprint::chain_edit::mode(text) {
            crate::gameplay::blueprint::chain_edit::schema(m)
        } else if let Some(q) = crate::gameplay::blueprint::append::mode(text) {
            crate::gameplay::blueprint::append::schema(q)
        } else if crate::gameplay::blueprint::requested(text) {
            crate::gameplay::blueprint::schema()
        } else if text.starts_with(crate::project_dialogue::actor::PREFIX) {
            crate::project_dialogue::actor::schema()
        } else if crate::project_dialogue::production::tuning(text) { crate::project_dialogue::production::tune_schema() } else if crate::motion_snapshot::recipe::requested(text) {
            crate::motion_snapshot::recipe::schema_hash()
        } else if crate::asset3d::requested(text) {
            crate::asset3d::schema_hash()
        } else if crate::opencode_session::ops_requested(text) {
            crate::opencode_session::OPS_SCHEMA.to_owned()
        } else if crate::project_dialogue::production::requested(text) {
            crate::project_dialogue::production::schema()
        } else {
            SCHEMA.to_owned()
        };
        let input = encode(
            &json!({"messages":[{"role":"user","content":text}],"instructions":instructions(text),
            "model":PROFILE,"stream":false,"max_tokens":512}),
        )
        .map_err(denied)?;
        let limit = json!({"maxCalls":1,"maxInputTokens":32768,"maxOutputTokens":512,"timeoutMs":95000,
            "pricingVersion":null,"currency":null,"maxMinorUnits":null,"payer":"self_managed"});
        let egress = digest(prompt(text).as_bytes());
        let plan_id = Uuid::new_v4().to_string();
        let (provider, model) = PROFILE.split_once('/').ok_or_else(|| denied(DENIED.into()))?;
        let plan = json!({
            "schema":"gg-android-opencode-turn-plan/1","planId":plan_id,
            "binding":{"localPrincipalId":scope.local_principal_id,"projectId":scope.project_id,
                "serviceStoreId":scope.service_store_id,"componentId":binding.component_id,
                "generation":binding.generation,"runtimeBuild":binding.runtime_build},
            "branchId":branch,"localSessionId":local.to_string(),"upstreamSessionId":upstream,
            "profileRevision":1,"modelProfileId":turns::stable_id("android-cli",PROFILE,&schema),
            "modelProfileHash":digest(PROFILE.as_bytes()),
            "endpoint":{"endpointProfileId":turns::stable_id("provider",PROFILE,"1"),
                "endpointRevision":"1","endpointHash":digest(b"android/opencode-cli/1.17.13/zhipuai-coding-plan"),
                "providerId":provider,"modelId":model,
                "protocol":"chat_completions","egress":"external","credentialVersion":null},
            "context":{"snapshotHash":snapshot,"contextHash":digest(format!("{branch}/{revision}/{snapshot}").as_bytes()),
                "schemaCatalogHash":catalog,"skillVersions":[],"egressScopeHash":egress,"proposalSchemaHash":schema},
            "promptHash":digest(text.as_bytes()),"inputHash":digest(&input),"allowedTools":[],
            "limit":limit,"expiresAtUnixMs":expires
        });
        let hash = HostPlan::from_value(plan.clone())
            .and_then(|p| p.plan_hash())
            .map_err(denied)?;
        let auth = json!({"schema":"gg-android-opencode-turn-authorization/1","authorizationReceiptId":task.to_string(),
            "planId":plan_id,"planHash":hash,"localPrincipalId":scope.local_principal_id,
            "egressScopeHash":egress,"limit":limit,"expiresAtUnixMs":expires});
        self.prepare_turn(request, plan, auth, &input)?;
        let (mut journal, stored) = self.turn_state(&plan_id).map_err(denied)?;
        let turn =
            turns::turn_plan(&stored, &request.request_id.to_string(), text).map_err(denied)?;
        let submitted = |code: String| Failure {
            code,
            outcome: Submission::SubmittedUnknown,
            retryable: false,
        };
        let key = turn.key();
        if self
            .start_stage(&mut journal, &stored, &turn)
            .map_err(submitted)?
        {
            let pending = dir.join("index.pending");
            fs::write(
                &pending,
                encode(&json!({"local":local.to_string(),"start":request.request_id.to_string()}))
                    .map_err(submitted)?,
            )
            .and_then(|_| {
                fs::rename(
                    pending,
                    self.private_root
                        .join(format!("last-range-{}", self.project_id)),
                )
            })
            .map_err(|_| submitted(wire::UNAVAILABLE.into()))?;
            let reply = super::mobile_cli::run(request.request_id, &prompt(text), || false, |_| {})
                .map_err(|e| {
                    let _ = journal.mark_model_unknown(&key);
                    submitted(e)
                })?;
            let raw = reply["proposalJson"]
                .as_str()
                .ok_or_else(|| submitted(DENIED.into()))?;
            let result = digest(&encode(&json!({"proposalJson":raw})).map_err(submitted)?);
            let usage = json!({"inputTokens":reply["inputTokens"].to_string(),"outputTokens":reply["outputTokens"].to_string(),
                "currency":null,"actualMinorUnits":null,"billingState":"not_applicable","providerReceiptRef":null});
            journal
                .record_model_response(&key, raw, &result, &usage)
                .map_err(submitted)?;
            self.finish_stage(&mut journal, &stored, &turn)
                .map_err(submitted)?;
        }
        let summary = journal.verify_existing(&turn).map_err(submitted)?;
        Ok(chat::response(request, &local.to_string(), &summary))
    }
}
