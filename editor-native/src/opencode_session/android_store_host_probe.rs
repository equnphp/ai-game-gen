//! 仅供目标 APK instrumentation 调用的生产宿主探针；不替代 UI、模型或发行验收。

use super::{
    android_client::AndroidBinderHost,
    android_scope_store::AndroidScopeStore,
    android_host_plan::HostPlan,
    android_store_client::connect_store,
    android_wire::self as wire,
};
use crate::{
    core_host::CoreHost,
    opencode_agent::{AgentHost, Method, Request, android::AndroidAgentHost},
};
use jni::{
    EnvUnowned,
    objects::{JByteArray, JClass, JObject, JString},
    refs::Global,
};
use serde_json::json;
use std::panic::{AssertUnwindSafe, catch_unwind};

// 调试参数只能选择两种固定编程题。前缀不进任务号、文件名或 Binder。
#[derive(Clone, Copy)]
enum CodingProbe {
    Target(uuid::Uuid),
    Range(uuid::Uuid),
}

impl CodingProbe {
    fn id(self) -> uuid::Uuid {
        match self { Self::Target(id) | Self::Range(id) => id }
    }

    fn parse(raw: &str) -> Result<Option<Self>, String> {
        if raw.is_empty() { return Ok(None); }
        let (id, range) = raw.strip_prefix("range:").map_or((raw, false), |s| (s, true));
        if !crate::job_store::uuid_text(id) { return Err(wire::INVALID_REQUEST.into()); }
        let id = uuid::Uuid::parse_str(id).map_err(|_|wire::INVALID_REQUEST)?;
        Ok(Some(if range { Self::Range(id) } else { Self::Target(id) }))
    }
}

fn run(
    vm: jni::JavaVM,
    context: Global<JObject<'static>>,
    manifest: Vec<u8>,
    private_root: String,
    scope_root: String,
    project: String,
    coding_task: Option<CodingProbe>,
    original_task: Option<uuid::Uuid>,
) -> std::result::Result<String, String> {
    let private_root = std::path::PathBuf::from(private_root);
    let projects = private_root.join("projects");
    std::fs::create_dir_all(&projects).map_err(|error| error.to_string())?;
    crate::android_entry::initialize_for_instrumentation(manifest, projects.clone())?;
    let host = AndroidBinderHost::from_context(vm, context)?;
    let core = CoreHost::open_installed(&projects)?;
    let project_uuid = uuid::Uuid::parse_str(&project).map_err(|error| error.to_string())?;
    // 生产主体与槽来自持久登记；设备探针不再注入测试 UUID。
    if host.scope_root()? != std::path::Path::new(&scope_root) {return Err(wire::SCOPE_MISMATCH.into());}
    let installation = host.read_installation()?;
    // 不改动设备安装。用同一基础行追加空白模拟字节代次变化，另验缺项和额外字段。
    let base = host.installation_asset(false)?;
    let extension = host.installation_asset(true)?;
    let verify = super::android_client::validate_turn_installation;
    verify(&base, &extension)?;
    let mut different = base.clone();
    different.push(b' ');
    let mut extra: serde_json::Value = serde_json::from_slice(&extension).map_err(|_| wire::INVALID_REQUEST)?;
    extra["unregistered"] = json!(true);
    if verify(&different, &extension).is_ok() || verify(&base, b"{}").is_ok()
        || verify(&base, &super::android_store_binder::encode(&extra)?).is_ok()
    {
        return Err("OPENCODE_TURN_INSTALLATION_GUARD_FAILED".into());
    }
    if let Some(start) = original_task {
        // 独立进程验收只进入已发布结果读取，不经过创建、模拟结果或外部任务文件通道。
        if coding_task.is_some() { return Err(wire::INVALID_REQUEST.into()); }
        drop(core);
        let agent = AndroidAgentHost::for_project(host, projects, project_uuid)?;
        let (turn, messages) = agent.read_published(start)?;
        if messages.len() != 2 || messages[0].speaker != super::ProjectionSpeaker::User
            || messages[1].speaker != super::ProjectionSpeaker::Assistant
        { return Err(wire::IDENTITY_MISMATCH.into()); }
        return Ok(json!({
            "status":"OPENCODE_PUBLISHED_REOPEN_OK","startRequestId":start.to_string(),
            "turnId":turn.turn_id,"assistantMessageId":turn.assistant_message_id,
            "resultHash":turn.result_hash,"events":turn.last_event_seq,
            "messages":messages.len(),"proposalBytes":messages[1].text.len(),
            "proposalHash":crate::job_store::digest(messages[1].text.as_bytes()),
        }).to_string());
    }
    let mut scopes = AndroidScopeStore::open(&core, std::path::Path::new(&scope_root))?;
    let slot = scopes.get_or_create(&installation.installed, &project)?;
    let scope = slot.scope.clone();
    drop(scopes);
    let scopes = AndroidScopeStore::open_existing(&core, std::path::Path::new(&scope_root))?
        .ok_or("OPENCODE_SCOPE_UNAVAILABLE")?;
    if scopes.lookup(&installation.installed, &project)?.as_ref() != Some(&slot) {
        return Err("OPENCODE_SCOPE_RECOVERY_MISMATCH".into());
    }
    let mut session = connect_store(&host, &core, &private_root, &scope)?;
    let head = session.head()?.ok_or("OPENCODE_STORE_HEAD_MISSING")?;
    // 已有映像可跨进程重复探针；只核本次新建会话带来的实际增量，不写死绝对代次。
    let connected_generation = head.generation;
    let original = uuid::Uuid::new_v4().to_string();
    let local = uuid::Uuid::new_v4().to_string();
    let upstream = match session.create_or_recover(&original, &local).map_err(|error| format!("create:{error}"))? {
        wire::CreateStatusOutcome::Known { upstream_session_id } => upstream_session_id,
        wire::CreateStatusOutcome::NeedsConfirmation => return Err("OPENCODE_CREATE_NEEDS_CONFIRMATION".into()),
    };
    // 校验槽登记丢失和错槽时的原请求归属；不能靠新建空会话推进原任务。
    for owner in [None, Some("00000000-0000-4000-8000-000000000001")] {
        if super::AndroidCreateJournal::check_create_owner(&core, &private_root, owner, &original, &local).is_ok() {
            return Err("OPENCODE_CREATE_OWNER_GUARD_FAILED".into());
        }
    }
    super::AndroidCreateJournal::check_create_owner(&core, &private_root, Some(&scope.service_store_id), &original, &local)?;
    let messages = session.read_messages(&local, 100).map_err(|error| format!("read:{error}"))?;
    if !messages.is_empty() {
        return Err("OPENCODE_NEW_SESSION_NOT_EMPTY".into());
    }
    match session.create_status(&original, &local).map_err(|error| format!("status:{error}"))? {
        wire::CreateStatusOutcome::Known { .. } => {}
        wire::CreateStatusOutcome::NeedsConfirmation => return Err("OPENCODE_STATUS_NEEDS_CONFIRMATION".into()),
    }
    match session.create_or_recover(&original, &local).map_err(|error| format!("recover:{error}"))? {
        wire::CreateStatusOutcome::Known { .. } => {}
        wire::CreateStatusOutcome::NeedsConfirmation => return Err("OPENCODE_RECOVERY_NEEDS_CONFIRMATION".into()),
    }
    session.health()?;
    let head = session.head()?.ok_or("OPENCODE_STORE_HEAD_MISSING")?;
    if head.generation != connected_generation.saturating_add(1) {
        return Err("OPENCODE_CREATE_GENERATION_MISMATCH".into());
    }
    let identity_hash = crate::job_store::digest(session.identity().as_bytes());
    drop(session);
    drop(core);

    let mut agent = AndroidAgentHost::for_project(host, projects, project_uuid)?;
    let capabilities = agent.capabilities().map_err(|error| error.code)?;
    if !capabilities.runtime_ready {
        return Err("OPENCODE_AGENT_RUNTIME_UNAVAILABLE".into());
    }
    if capabilities.model_ready {
        return Err("OPENCODE_AGENT_MODEL_UNEXPECTEDLY_READY".into());
    }
    let wrong_project = Request {
        request_id: uuid::Uuid::new_v4(),
        project_id: uuid::Uuid::new_v4(),
        method: Method::ReadSession { local_session_id: uuid::Uuid::new_v4(), limit: 1 },
    };
    if agent.invoke(&wrong_project).err().map(|error| error.code).as_deref()
        != Some("OPENCODE_IPC_SCOPE_MISMATCH")
    {
        return Err("OPENCODE_SCOPE_PROJECT_GUARD_FAILED".into());
    }
    // 仅验证本地计划登记与原号恢复；合成授权不触发模型或费用。
    let range = matches!(coding_task, Some(CodingProbe::Range(_)));
    let user_text = if range {
        super::RANGE_TASK
    } else if coding_task.is_some() {
        "为横屏3D FPS训练场编写一个移动靶的JSON关卡配置。仅输出一行合法JSON，字段严格为name(中文短名)、position(米，三个整数)、speed(1至5整数)、score(正整数)。不使用工具，不输出解释或代码围栏。"
    } else { "为横屏练习场生成一个方形目标" };
    let model = if coding_task.is_some() { "external-code-result" } else { "model" };
    // 调试验收只核外部工具结果，生产 HTTPS 的预算仍从实际授权读取。
    let (max_input, max_output) = if coding_task.is_some() { (32768, 512) } else { (1024, 1024) };
    let input = &super::android_store_binder::encode(&json!({
        "messages":[{"role":"user","content":user_text}],"stream":false,"max_tokens":max_output,"model":model
    }))?;
    let limit = json!({"maxCalls":1,"maxInputTokens":max_input,"maxOutputTokens":max_output,
        "timeoutMs":60000,"pricingVersion":null,"currency":null,"maxMinorUnits":null,"payer":"self_managed"});
    let expires = crate::job_store::now() + 600_000;
    let plan_id = uuid::Uuid::new_v4().to_string();
    // 仅整关探针绑定已核对的 fps-proposal.schema.json 原始内容。旧探针格式不变。
    let proposal_hash = if range {
        "sha256:a4d6111fb7c696fe4135f5562975da43ec935a9a5fcdfad1d1f99d42610144bd".to_owned()
    } else { crate::job_store::digest(b"proposal") };
    let plan_value = json!({
        "schema":"gg-android-opencode-turn-plan/1","planId":plan_id,
        "binding":{"localPrincipalId":slot.scope.local_principal_id,"projectId":slot.scope.project_id,
            "serviceStoreId":slot.scope.service_store_id,"componentId":installation.installed.binding.component_id,
            "generation":installation.installed.binding.generation,"runtimeBuild":installation.installed.binding.runtime_build},
        "branchId":uuid::Uuid::new_v4().to_string(),"localSessionId":local,
        "upstreamSessionId":upstream,"profileRevision":1,
        "modelProfileId":uuid::Uuid::new_v4().to_string(),"modelProfileHash":crate::job_store::digest(b"profile"),
        "endpoint":{"endpointProfileId":uuid::Uuid::new_v4().to_string(),"endpointRevision":"1",
            "endpointHash":crate::job_store::digest(b"endpoint"),"providerId":"local","modelId":model,
            "protocol":"chat_completions","egress":"owned_local","credentialVersion":null},
        "context":{"snapshotHash":crate::job_store::digest(b"snapshot"),"contextHash":crate::job_store::digest(b"context"),
            "schemaCatalogHash":crate::job_store::digest(b"schema"),"skillVersions":[],
            "egressScopeHash":crate::job_store::digest(b"egress"),"proposalSchemaHash":proposal_hash},
        "promptHash":crate::job_store::digest(user_text.as_bytes()),"inputHash":crate::job_store::digest(input),
        "allowedTools":[],"limit":limit,"expiresAtUnixMs":expires,
    });
    let plan_hash = HostPlan::from_value(plan_value.clone()).map_err(|error| format!("plan:{error}"))?
        .plan_hash().map_err(|error| format!("plan-hash:{error}"))?;
    let auth_value = json!({"schema":"gg-android-opencode-turn-authorization/1",
        "authorizationReceiptId":uuid::Uuid::new_v4().to_string(),"planId":plan_id,"planHash":plan_hash,
        "localPrincipalId":slot.scope.local_principal_id,"egressScopeHash":crate::job_store::digest(b"egress"),
        "limit":limit,"expiresAtUnixMs":expires});
    let prepare = Request {
        request_id: uuid::Uuid::new_v4(), project_id: project_uuid,
        method: Method::PrepareTurn { plan: plan_value.clone(), authorization: auth_value.clone(), input: input.to_vec() },
    };
    let prepared = agent.invoke(&prepare).map_err(|error| format!("turn-prepare:{}", error.code))?;
    if prepared["ok"] != true || prepared["data"]["created"] != true
        || prepared["data"]["planHash"] != plan_hash
    { return Err("OPENCODE_TURN_PREPARE_INVALID".into()); }
    let prepare_again = Request {
        request_id: uuid::Uuid::new_v4(), project_id: project_uuid,
        method: Method::PrepareTurn { plan: plan_value, authorization: auth_value, input: input.to_vec() },
    };
    let prepared_again = agent.invoke(&prepare_again)
        .map_err(|error| format!("turn-prepare-again:{}", error.code))?;
    if prepared_again["ok"] != true || prepared_again["data"]["created"] != false
        || prepared_again["data"]["planHash"] != plan_hash
    { return Err("OPENCODE_TURN_PREPARE_RECOVERY_INVALID".into()); }

    // 专用夹具仅提供已知内容，不连接模型。其余步骤必须经过正式 Binder、两阶段发布及宿主账本。
    let turn = agent.probe_turn(&plan_id, user_text, coding_task.map(CodingProbe::id)).map_err(|code| format!("turn-binder:{code}"))?;
    // 用户侧同号重发、正文冲突和结束后停止，必须全部走受管适配器，禁止重新外发。
    let initial=uuid::Uuid::parse_str(turn["startRequestId"].as_str().ok_or(wire::NOT_FOUND)?)
        .map_err(|_|wire::INVALID_REQUEST)?;
    let session_id=uuid::Uuid::parse_str(&local).map_err(|_|wire::INVALID_REQUEST)?;
    let retry = |value:&str| Request {request_id:initial,project_id:project_uuid,
        method:Method::SendMessage{local_session_id:session_id,text:value.to_owned()}};
    let replay=agent.invoke(&retry(user_text)).map_err(|err|format!("agent-replay:{}",err.code))?;
    if replay["data"]["resultHash"]!=turn["resultHash"] || replay["data"]["phase"]!="succeeded"
        || agent.invoke(&retry("different")).err().map(|err|err.code).as_deref()!=Some(wire::CONFLICT)
    {return Err("OPENCODE_REPLAY_MISMATCH".into());}
    // 真实聊天页通过只读查询获得整页消息，不能拿最后一条文本猜测归属。
    let check = |creating, original_request_id| Request {
        request_id: uuid::Uuid::new_v4(), project_id: project_uuid,
        method: Method::CheckOriginal { local_session_id: session_id, original_request_id, creating },
    };
    let checked = agent.invoke(&check(false, initial)).map_err(|e| format!("check-turn:{}",e.code))?;
    let data = &checked["data"];
    if data["phase"] != "succeeded" || data["startRequestId"] != initial.to_string()
        || data["assistantMessageId"] != turn["assistantMessageId"] || data["resultHash"] != turn["resultHash"]
        || !data["messages"].as_array().is_some_and(|messages| messages.len() == 2)
        || data["messages"][0]["speaker"] != "user" || data["messages"][0]["text"] != user_text
        || data["messages"][1]["speaker"] != "assistant"
        || !data["messages"][1]["text"].as_str().is_some_and(|text| text.len() as u64 == turn["proposalBytes"])
    { return Err("OPENCODE_AGENT_PAGE_MISMATCH".into()); }
    let creation = uuid::Uuid::parse_str(&original).map_err(|_|wire::INVALID_REQUEST)?;
    let checked = agent.invoke(&check(true, creation)).map_err(|e| format!("check-create:{}",e.code))?;
    if checked["data"]["upstreamSessionId"] != upstream || checked["data"]["originalRequestId"] != original
        || agent.invoke(&check(false, uuid::Uuid::new_v4())).is_ok() {
        return Err("OPENCODE_AGENT_ORIGINAL_MISMATCH".into());
    }
    let stop=agent.invoke(&Request {request_id:uuid::Uuid::new_v4(),project_id:project_uuid,
        method:Method::Stop{local_session_id:session_id}}).map_err(|err|format!("agent-stop:{}",err.code))?;
    if stop["data"]["assistantMessageId"]!=turn["assistantMessageId"] || stop["data"]["lastEventSeq"]!=turn["events"] {
        return Err("OPENCODE_STOP_MISMATCH".into());
    }
    let first=agent.read_turn(&local,&initial.to_string(),0,1)?;
    let rest=agent.read_turn(&local,&initial.to_string(),1,64)?;
    if !first.has_more || first.events.len()!=1 || first.events[0].phase!="queued"
        || rest.has_more || rest.events.len()!=2 || rest.events[0].phase!="running" || rest.events[1].phase!="succeeded"
        || agent.read_turn(&local,&initial.to_string(),4,1).is_ok() {
        return Err("OPENCODE_EVENT_CURSOR_INVALID".into());
    }
    let agent_local = uuid::Uuid::new_v4();
    let create = Request {
        request_id: uuid::Uuid::new_v4(),
        project_id: project_uuid,
        method: Method::CreateSession { local_session_id: agent_local },
    };
    let created = agent.invoke(&create).map_err(|error| format!("agent-create:{}", error.code))?;
    if created["ok"] != true || created["data"]["localSessionId"] != agent_local.to_string() {
        return Err("OPENCODE_AGENT_CREATE_INVALID".into());
    }
    let read = Request {
        request_id: uuid::Uuid::new_v4(),
        project_id: project_uuid,
        method: Method::ReadSession { local_session_id: agent_local, limit: 100 },
    };
    let result = agent.invoke(&read).map_err(|error| format!("agent-read:{}", error.code))?;
    if result["ok"] != true || !result["data"]["messages"].as_array().is_some_and(|items| items.is_empty()) {
        return Err("OPENCODE_AGENT_READ_INVALID".into());
    }
    Ok(json!({
        "status":"OPENCODE_STORE_HOST_PROBE_OK",
        "generation":head.generation,
        "connectedGeneration":connected_generation,
        "imageHash":head.image_hash,
        "identityHash":identity_hash,
        "readMessages":messages.len(),
        "recovered":true,
        "agentCreate":true,"agentOriginalCheck":true,"agentVerifiedPage":true,"turnInstallationGuard":true,"createOwnerGuard":true,
        "agentRead":true,"agentPagination":true,"agentReplay":true,"agentConflict":true,"agentStop":true,
        "scopeRegistered":true,
        "scopeRecovered":true,
        "scopeProjectGuard":true,
        "turnPrepareCreated":true,
        "turnPrepareRecovered":true,
        "turnBinder":turn,
    }).to_string())
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_OfflineStoreHostProbeInstrumentation_runProbe<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    context: JObject<'caller>,
    manifest: JByteArray<'caller>,
    private_root: JString<'caller>,
    scope_root: JString<'caller>,
    project: JString<'caller>,
    coding_task: JString<'caller>,
    original_task: JString<'caller>,
) -> JString<'caller> {
    unowned.with_env(|env| -> jni::errors::Result<_> {
        let vm = env.get_java_vm()?;
        let context = env.new_global_ref(&context)?;
        let manifest = env.convert_byte_array(&manifest)?;
        let private_root = private_root.try_to_string(env)?;
        let scope_root = scope_root.try_to_string(env)?;
        let project = project.try_to_string(env)?;

        let task_id = coding_task.try_to_string(env)?;
        let original_id = original_task.try_to_string(env)?;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let task = CodingProbe::parse(&task_id)?;
            let original = if original_id.is_empty() { None } else {
                if !crate::job_store::uuid_text(&original_id) { return Err(wire::INVALID_REQUEST.into()); }
                Some(uuid::Uuid::parse_str(&original_id).map_err(|_|wire::INVALID_REQUEST)?)
            };
            run(vm, context, manifest, private_root, scope_root, project, task, original)
        }));
        let text = match outcome {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => format!("OPENCODE_STORE_HOST_PROBE_FAILED: {error}"),
            Err(_) => "OPENCODE_STORE_HOST_PROBE_FAILED: native panic".into(),
        };
        env.new_string(text)
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}