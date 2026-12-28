//! 开发机配对只接收当前工程、单条已确认提示。私有目录没有网络监听，也不保存套餐密钥。
use super::*;
use crate::{
    job_store::{digest, now},
    opencode_session::{
        RANGE_TASK, android_store_binder::encode, android_store_client::resolve_session,
        android_wire as wire,
    },
};
use std::{
    fs,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;

const UNAVAILABLE: &str = "OPENCODE_MODEL_UNAVAILABLE";
const DENIED: &str = "OPENCODE_MODEL_GRANT_INVALID";
const PROFILE: &str = "zhipuai-coding-plan/glm-5.3-flash";
pub(super) const SCHEMA: &str = "sha256:a4d6111fb7c696fe4135f5562975da43ec935a9a5fcdfad1d1f99d42610144bd";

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

// 任务在配对前由用户明确指定。不能根据模型返回的内容切换校验器。
fn instructions(text:&str)->&'static str {
    if crate::project_dialogue::production::requested(text){crate::project_dialogue::production::instructions(text)}
    else if crate::motion_snapshot::recipe::requested(text){crate::motion_snapshot::recipe::TASK}
    else if crate::asset3d::requested(text){crate::asset3d::TASK}else if crate::opencode_session::ops_requested(text){crate::opencode_session::OPS_TASK}else{RANGE_TASK}
}

fn prompt(text: &str) -> String {
    format!("{text}。{}",instructions(text))
}

fn grant(root: &Path, project: &str, text: &str) -> Result<(Uuid, i64), String> {
    // 模型与靶场分域。换指令、换 Schema 或更换外发文字都需要重新配对。
    let actual=prompt(text);
    // 连续对话的制作要求可包含已确认的多轮决定，旧任务保留原预算。
    let limit=if crate::project_dialogue::production::requested(text){4096}else{1024};
    if actual.len()>limit{return Err(DENIED.into())}
    let prompt_hash=if crate::motion_snapshot::recipe::requested(text) {
        crate::motion_snapshot::recipe::grant_hash(&actual)
    }else if crate::asset3d::requested(text) {
        crate::asset3d::grant_hash(&actual)
    }else if crate::opencode_session::ops_requested(text) {
        digest(format!("{}\n{}",crate::opencode_session::OPS_SCHEMA,digest(actual.as_bytes())).as_bytes())
    }else if crate::project_dialogue::production::requested(text){
        digest(format!("{}\n{}",crate::project_dialogue::production::schema(),digest(actual.as_bytes())).as_bytes())
    }else{digest(actual.as_bytes())};
    let value = read(
        &root.join(format!("range-{project}.offer")),
        &["id", "project", "expires", "promptHash", "model"],
    )?;
    let id = Uuid::parse_str(value["id"].as_str().ok_or(DENIED)?).map_err(|_| DENIED)?;
    let expires = value["expires"].as_i64().ok_or(DENIED)?;
    if id.get_version_num() != 4
        || value["project"] != project
        || value["model"] != PROFILE
        || value["promptHash"] != prompt_hash
        || expires - now() < 100_000
        || expires > now() + 600_000
        || root.join(format!("range-{id}")).exists()
    {
        return Err(DENIED.into());
    }
    Ok((id, expires))
}

// 只读预览不创建任务目录。没有电脑请求和请求已失效必须分开显示。
pub(crate) fn desktop_offer(projects:&Path,project:Uuid,text:&str)->Result<bool,String>{
    let root=projects.parent().ok_or(UNAVAILABLE)?;
    if super::mobile_range::needs_mobile(root,&project.to_string())? {return Ok(false);}
    grant(root,&project.to_string(),text).map(|_|true)
}

// 仅显式发送时检查。打开面板、刷新能力和查询旧任务都不占用本次配对。
pub(crate) fn paired(projects: &Path, project: Uuid, text: &str) -> Result<(), String> {
    // 没有电脑委派时只允许进入手机确认步骤，绝不提前批准费用或外发。
    let root=projects.parent().ok_or(UNAVAILABLE)?;
    if super::mobile_range::needs_mobile(root,&project.to_string())? {
        return if crate::asset3d::requested(text){Err(DENIED.into())}else{Ok(())};
    }
    grant(
        root,
        &project.to_string(),
        text,
    )
    .map(|_| ())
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

fn exchange(
    dir: &Path,
    task: Uuid,
    project: &str,
    start: Uuid,
    text: &str,
    hash: &str,
) -> Result<Value, String> {
    let request = encode(&json!({"taskId":task.to_string(),"project":project,
        "start":start.to_string(),"planHash":hash,"userText":prompt(text)}))?;
    let pending = dir.join("request.pending");
    fs::write(&pending, &request)
        .and_then(|_| fs::rename(pending, dir.join("request.json")))
        .map_err(|_| wire::UNAVAILABLE)?;
    let reply = dir.join("reply.json");
    let deadline = Instant::now() + Duration::from_secs(95);
    while !reply.exists() {
        if dir.join("abort").exists() {
            return Err(wire::UNAVAILABLE.into());
        }
        if Instant::now() >= deadline {
            return Err(wire::TIMEOUT.into());
        }
        std::thread::sleep(Duration::from_millis(180));
    }
    let value = read(
        &reply,
        &[
            "taskId",
            "requestHash",
            "providerId",
            "inputTokens",
            "outputTokens",
            "proposalJson",
        ],
    )?;
    if value["taskId"] != task.to_string()
        || value["requestHash"] != digest(&request)
        || !value["providerId"]
            .as_str()
            .is_some_and(|s| s.starts_with("msg_") && s.len() <= 256)
        || !value["inputTokens"]
            .as_u64()
            .is_some_and(|n| (1..=32768).contains(&n))
        || !value["outputTokens"]
            .as_u64()
            .is_some_and(|n| (1..=512).contains(&n))
        || !value["proposalJson"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 12288)
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(value)
}

impl AndroidAgentHost {
    pub(super) fn desktop_range(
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
        let (task, expires) = grant(&self.private_root, &self.project_id, text).map_err(denied)?;
        let dir = self.private_root.join(format!("range-{task}"));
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
        let schema=if crate::motion_snapshot::recipe::requested(text){crate::motion_snapshot::recipe::schema_hash()}
        else if crate::asset3d::requested(text){crate::asset3d::schema_hash()}else if crate::opencode_session::ops_requested(text){crate::opencode_session::OPS_SCHEMA.to_owned()}else if crate::project_dialogue::production::requested(text){crate::project_dialogue::production::schema()}else{SCHEMA.to_owned()};
        let input = encode(
            &json!({"messages":[{"role":"user","content":text}],"instructions":instructions(text),
            "model":PROFILE,"stream":false,"max_tokens":512}),
        )
        .map_err(denied)?;
        let limit = json!({"maxCalls":1,"maxInputTokens":32768,"maxOutputTokens":512,"timeoutMs":95000,
            "pricingVersion":null,"currency":null,"maxMinorUnits":null,"payer":"self_managed"});
        let egress = digest(prompt(text).as_bytes());
        let plan_id = Uuid::new_v4().to_string();
        let plan = json!({
            "schema":"gg-android-opencode-turn-plan/1","planId":plan_id,
            "binding":{"localPrincipalId":scope.local_principal_id,"projectId":scope.project_id,
                "serviceStoreId":scope.service_store_id,"componentId":binding.component_id,
                "generation":binding.generation,"runtimeBuild":binding.runtime_build},
            "branchId":branch,"localSessionId":local.to_string(),"upstreamSessionId":upstream,
            "profileRevision":1,"modelProfileId":turns::stable_id("desktop",PROFILE,&schema),
            "modelProfileHash":digest(PROFILE.as_bytes()),
            "endpoint":{"endpointProfileId":turns::stable_id("provider",PROFILE,"1"),
                "endpointRevision":"1","endpointHash":digest(b"opencode-cli/1.17.13/zhipuai-coding-plan"),
                "providerId":"zhipuai-coding-plan","modelId":"glm-5.3-flash",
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
            let reply = exchange(
                &dir,
                task,
                &self.project_id,
                request.request_id,
                text,
                &hash,
            )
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
