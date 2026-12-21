//! Android 编辑器的 LocalAgent1 适配。每次调用在唯一槽线程建立、使用并销毁存储连接。

use super::{AgentHost, Capabilities, Failure, Method, PROTOCOL_VERSION, Request, Submission};
use crate::{
    agent_profile::ProfileStore,
    core_host::CoreHost,
    opencode_session::{
        ProjectionSpeaker,
        android_client::AndroidBinderHost,
        android_host_plan::{HostAuthorization, HostPlan},
        android_plan_store::{AndroidPlanStore, SavePlanOutcome},
        android_store_client::{AndroidStoreSession, connect_store},
        CreateStatusOutcome, HandshakeScope,
    },
};
use serde_json::{Value, json};
#[path = "android_turns.rs"]
mod turns;
#[path = "android_chat.rs"]
mod chat;
pub use chat::approved_limit;
use std::path::PathBuf;

/// scope 必须由宿主按已核安装和工程身份构造，禁止使用测试 UUID 或每次随机生成。
pub struct AndroidAgentHost {
    host: AndroidBinderHost,
    projects_root: PathBuf,
    private_root: PathBuf,
    scope: HandshakeScope,
    approved: Option<chat::ApprovedCall>,
}

impl AndroidAgentHost {
    pub(crate) fn for_project(host: AndroidBinderHost, projects_root: PathBuf, project: uuid::Uuid)
        -> Result<Self,String> {
        let core=CoreHost::open_installed(&projects_root)?;
        let installed=host.read_installation()?;
        let private_root=projects_root.parent().ok_or("OPENCODE_IPC_UNAVAILABLE")?.to_path_buf();
        let mut scopes=crate::opencode_session::android_scope_store::AndroidScopeStore::open(&core,&host.scope_root()?)?;
        let slot=scopes.get_or_create(&installed.installed,&project.to_string())?;
        Self::new(host,projects_root,private_root,slot.scope)
    }

    pub fn new(
        host: AndroidBinderHost,
        projects_root: PathBuf,
        private_root: PathBuf,
        scope: HandshakeScope,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&projects_root).map_err(|error| error.to_string())?;
        let projects_root = std::fs::canonicalize(projects_root).map_err(|error| error.to_string())?;
        let private_root = std::fs::canonicalize(private_root).map_err(|error| error.to_string())?;
        Ok(Self { host, projects_root, private_root, scope, approved: None })
    }

    fn open_session(&self) -> Result<AndroidStoreSession, Failure> {
        let core = CoreHost::open_installed(&self.projects_root)
            .map_err(|error| Failure::not_submitted(error))?;
        connect_store(&self.host, &core, &self.private_root, &self.scope)
            .map_err(|error| Failure::not_submitted(error))
    }

    fn profiles(&self) -> Result<ProfileStore, Failure> {
        ProfileStore::open(&self.private_root).map_err(|error| Failure::not_submitted(error))
    }

    fn prepare_turn(
        &self,
        request: &Request,
        plan_value: Value,
        authorization_value: Value,
        input: &[u8],
    ) -> Result<Value, Failure> {
        let plan = HostPlan::from_value(plan_value).map_err(Failure::not_submitted)?;
        let authorization = HostAuthorization::from_value(authorization_value)
            .map_err(Failure::not_submitted)?;
        // 计划必须属于当前 AgentHost 的工程、主体、槽和实际安装代次。
        if plan.binding.project_id != request.project_id.to_string()
            || plan.binding.local_principal_id != self.scope.local_principal_id
            || plan.binding.service_store_id != self.scope.service_store_id
        { return Err(Failure::not_submitted("OPENCODE_IPC_SCOPE_MISMATCH")); }
        let installation = self.host.read_installation().map_err(Failure::not_submitted)?;
        if plan.binding.component_id != installation.installed.binding.component_id
            || plan.binding.generation != installation.installed.binding.generation
            || plan.binding.runtime_build != installation.installed.binding.runtime_build
        { return Err(Failure::not_submitted("OPENCODE_IPC_SCOPE_MISMATCH")); }
        let core = CoreHost::open_installed(&self.projects_root)
            .map_err(|error| Failure::not_submitted(error))?;
        let mut store = AndroidPlanStore::open(&core, &self.private_root)
            .map_err(Failure::not_submitted)?;
        let outcome = store.save(&plan, &authorization, input, crate::job_store::now())
            .map_err(Failure::not_submitted)?;
        let created = matches!(outcome, SavePlanOutcome::Created(_));
        let stored = match outcome {
            SavePlanOutcome::Created(value) | SavePlanOutcome::Existing(value) => value,
        };
        Ok(json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
            "ok":true,"data":{"planId":stored.plan.plan_id,"planHash":stored.plan.plan_hash()
                .map_err(Failure::not_submitted)?,"inputHash":stored.plan.input_hash,
                "expiresAtUnixMs":stored.plan.expires_at_unix_ms,"state":"prepared","created":created}}))
    }
}

impl AgentHost for AndroidAgentHost {
    fn capabilities(&self) -> Result<Capabilities, Failure> {
        match self.open_session() {
            Ok(mut session) => match session.health() {
                Ok(()) => {
                    let ready = self.has_current_approval();
                    Ok(Capabilities {
                        runtime_ready: true,
                        model_ready: ready,
                        failure: (!ready).then(|| Failure::not_submitted("OPENCODE_MODEL_UNAVAILABLE")),
                    })
                }
                Err(error) => Ok(Capabilities {
                    runtime_ready: false,
                    model_ready: false,
                    failure: Some(Failure::not_submitted(error)),
                }),
            },
            Err(failure) => Ok(Capabilities {
                runtime_ready: false,
                model_ready: false,
                failure: Some(failure),
            }),
        }
    }

    fn invoke(&mut self, request: &Request) -> Result<Value, Failure> {
        // 请求必须属于已登记的同一工程，禁止把旧主体或槽用于其他工程。
        if request.project_id.to_string() != self.scope.project_id {
            return Err(Failure::not_submitted("OPENCODE_IPC_SCOPE_MISMATCH"));
        }
        match &request.method {
            Method::ReadProfiles => {
                let store = self.profiles()?;
                let (revision, profiles) = store.load().map_err(|error| Failure::not_submitted(error))?;
                Ok(json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                    "ok":true,"data":{"revision":revision,"profiles":profiles}}))
            }
            Method::SaveProfile { profile, expected_revision } => {
                let store = self.profiles()?;
                let receipt = store.save(*expected_revision, profile.clone())
                    .map_err(|error| Failure::not_submitted(error))?;
                Ok(json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                    "ok":true,"data":{"revision":receipt.revision,"profileId":receipt.profile_id,
                        "profileHash":receipt.profile_hash}}))
            }
            Method::CreateSession { local_session_id } => {
                let mut session = self.open_session()?;
                match session.create_or_recover(&request.request_id.to_string(), &local_session_id.to_string()) {
                    Ok(CreateStatusOutcome::Known { upstream_session_id }) => Ok(json!({
                        "protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                        "ok":true,"data":{"localSessionId":local_session_id.to_string(),
                            "upstreamSessionId":upstream_session_id,"state":"known"}
                    })),
                    Ok(CreateStatusOutcome::NeedsConfirmation) => Err(Failure {
                        code:"OPENCODE_CREATE_NEEDS_CONFIRMATION".into(), outcome:Submission::SubmittedUnknown, retryable:false,
                    }),
                    Err(error) => Err(Failure {
                        code:error, outcome:Submission::SubmittedUnknown, retryable:false,
                    }),
                }
            }
            Method::ReadSession { local_session_id, limit } => {
                let mut session = self.open_session()?;
                let messages = session.read_messages(&local_session_id.to_string(), *limit)
                    .map_err(|error| Failure::not_submitted(error))?;
                let messages: Vec<Value> = messages.into_iter().map(|message| json!({
                    "speaker":match message.speaker {
                        ProjectionSpeaker::User => "user",
                        ProjectionSpeaker::Assistant => "assistant",
                    },
                    "text":message.text,
                })).collect();
                Ok(json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                    "ok":true,"data":{"localSessionId":local_session_id.to_string(),"messages":messages}}))
            }
            Method::PrepareTurn { plan, authorization, input } => {
                self.prepare_turn(request, plan.clone(), authorization.clone(), input)
            }
            Method::SendMessage { local_session_id, text } => {
                self.send_approved(request, &local_session_id.to_string(), text)
            }
            Method::Stop { local_session_id } => {
                self.stop_session(request, &local_session_id.to_string())
            }
        }
    }
}