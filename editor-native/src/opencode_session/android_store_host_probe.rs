//! 仅供目标 APK instrumentation 调用的生产宿主探针；不替代 UI、模型或发行验收。

use super::{
    android_client::AndroidBinderHost,
    android_store_client::connect_store,
    android_wire::{HandshakeScope, self as wire},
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

fn run(
    vm: jni::JavaVM,
    context: Global<JObject<'static>>,
    manifest: Vec<u8>,
    private_root: String,
    principal: String,
    project: String,
    store: String,
) -> std::result::Result<String, String> {
    let private_root = std::path::PathBuf::from(private_root);
    let projects = private_root.join("projects");
    std::fs::create_dir_all(&projects).map_err(|error| error.to_string())?;
    crate::android_entry::initialize_for_instrumentation(manifest, projects.clone())?;
    let host = AndroidBinderHost::from_context(vm, context)?;
    let core = CoreHost::open_installed(&projects)?;
    let project_uuid = uuid::Uuid::parse_str(&project).map_err(|error| error.to_string())?;
    let scope = HandshakeScope {
        local_principal_id: principal,
        project_id: project,
        service_store_id: store,
    };
    let mut session = connect_store(&host, &core, &private_root, &scope)?;
    let head = session.head()?.ok_or("OPENCODE_STORE_HEAD_MISSING")?;
    if head.generation == 0 {
        return Err("OPENCODE_STORE_HEAD_EMPTY".into());
    }
    let original = uuid::Uuid::new_v4().to_string();
    let local = uuid::Uuid::new_v4().to_string();
    match session.create_or_recover(&original, &local).map_err(|error| format!("create:{error}"))? {
        wire::CreateStatusOutcome::Known { .. } => {}
        wire::CreateStatusOutcome::NeedsConfirmation => return Err("OPENCODE_CREATE_NEEDS_CONFIRMATION".into()),
    }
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
    if head.generation != 2 {
        return Err("OPENCODE_CREATE_GENERATION_MISMATCH".into());
    }
    let identity_hash = crate::job_store::digest(session.identity().as_bytes());
    drop(session);
    drop(core);

    let mut agent = AndroidAgentHost::new(host, projects, private_root, scope)?;
    let capabilities = agent.capabilities().map_err(|error| error.code)?;
    if !capabilities.runtime_ready {
        return Err("OPENCODE_AGENT_RUNTIME_UNAVAILABLE".into());
    }
    if capabilities.model_ready {
        return Err("OPENCODE_AGENT_MODEL_UNEXPECTEDLY_READY".into());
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
    if result["ok"] != true || result["data"]["messages"].as_array().is_some_and(|items| !items.is_empty()) {
        return Err("OPENCODE_AGENT_READ_INVALID".into());
    }
    Ok(json!({
        "status":"OPENCODE_STORE_HOST_PROBE_OK",
        "generation":head.generation,
        "imageHash":head.image_hash,
        "identityHash":identity_hash,
        "readMessages":messages.len(),
        "recovered":true,
        "agentCreate":true,
        "agentRead":true,
    }).to_string())
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_OfflineStoreHostProbeInstrumentation_runProbe<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    context: JObject<'caller>,
    manifest: JByteArray<'caller>,
    private_root: JString<'caller>,
    principal: JString<'caller>,
    project: JString<'caller>,
    store: JString<'caller>,
) -> JString<'caller> {
    unowned.with_env(|env| -> jni::errors::Result<_> {
        let vm = env.get_java_vm()?;
        let context = env.new_global_ref(&context)?;
        let manifest = env.convert_byte_array(&manifest)?;
        let private_root = private_root.try_to_string(env)?;
        let principal = principal.try_to_string(env)?;
        let project = project.try_to_string(env)?;
        let store = store.try_to_string(env)?;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            run(vm, context, manifest, private_root, principal, project, store)
        }));
        let text = match outcome {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => format!("OPENCODE_STORE_HOST_PROBE_FAILED: {error}"),
            Err(_) => "OPENCODE_STORE_HOST_PROBE_FAILED: native panic".into(),
        };
        env.new_string(text)
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}