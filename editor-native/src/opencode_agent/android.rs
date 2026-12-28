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
        android_store_client::{AndroidStoreSession, connect_store, connect_existing},
        android_scope_store::{AndroidScopeStore, ScopeSlot},
        AndroidCreateJournal,
        CreateStatusOutcome, HandshakeScope,
    },
};
use serde_json::{Value, json};
#[path = "android_turns.rs"]
mod turns;
#[path = "mobile_cli.rs"]
pub(crate) mod mobile_cli;
#[path = "embedded_range.rs"]
mod embedded_range;
#[path = "mobile_range.rs"]
mod mobile_range;
pub(crate) use embedded_range::{check_prompt,last_range};
#[path = "android_chat.rs"]
mod chat;
pub use chat::approved_limit;
use std::path::PathBuf;

/// scope 必须由宿主按已核安装和工程身份构造，禁止使用测试 UUID 或每次随机生成。
pub struct AndroidAgentHost {
    host: AndroidBinderHost,
    projects_root: PathBuf,
    private_root: PathBuf,
    project_id: String,
    slot: Option<ScopeSlot>,
    approved: Option<chat::ApprovedCall>,
}

impl AndroidAgentHost {
    /// 打开聊天页只探测已登记槽。没有槽时仍可读取配置，不能因查询能力而分配新主体。
    pub(crate) fn for_project(
        host: AndroidBinderHost,
        projects_root: PathBuf,
        project: uuid::Uuid,
    ) -> Result<Self, String> {
        let core = CoreHost::open_installed(&projects_root)?;
        let installation = host.read_installation()?;
        let project_id = project.to_string();
        let private_root = projects_root.parent().ok_or("OPENCODE_IPC_UNAVAILABLE")?.to_path_buf();
        let scopes = AndroidScopeStore::open_existing(
            &core, &host.scope_root()?,
        )?;
        let slot = match scopes {
            Some(scopes) => scopes.lookup(&installation.installed, &project_id)?,
            None => None,
        };
        Ok(Self { host, projects_root, private_root, project_id, slot, approved: None })
    }

    fn scope(&self) -> Result<&HandshakeScope, String> {
        let slot = self.slot.as_ref().ok_or("OPENCODE_SCOPE_UNAVAILABLE")?;
        // 按当前签名安装重新登记核对，不能凭进程里缓存的三个 UUID 恢复已丢失的槽。
        let core = CoreHost::open_installed(&self.projects_root)?;
        let installation = self.host.read_installation()?;
        let scopes = AndroidScopeStore::open_existing(&core, &self.host.scope_root()?)?
            .ok_or("OPENCODE_SCOPE_UNAVAILABLE")?;
        if scopes.lookup(&installation.installed, &self.project_id)?.as_ref() != Some(slot) {
            return Err("OPENCODE_IPC_SCOPE_MISMATCH".into());
        }
        Ok(&slot.scope)
    }

    /// 仅用户明确创建会话才允许登记。原号属于另一代时，不能在新槽再次创建。
    fn enable_session(&mut self, original: &str, local: &str) -> Result<AndroidStoreSession, String> {
        let core = CoreHost::open_installed(&self.projects_root)?;
        let installation = self.host.read_installation()?;
        let owner = self.slot.as_ref().map(|slot| slot.scope.service_store_id.as_str());
        AndroidCreateJournal::check_create_owner(&core, &self.private_root, owner, original, local)?;
        if self.slot.is_none() {
            let mut scopes = AndroidScopeStore::open(&core, &self.host.scope_root()?)?;
            self.slot = Some(scopes.get_or_create(&installation.installed, &self.project_id)?);
        }
        connect_store(&self.host, &core, &self.private_root, self.scope()?)
    }

    pub fn new(
        host: AndroidBinderHost,
        projects_root: PathBuf,
        private_root: PathBuf,
        scope: HandshakeScope,
    ) -> Result<Self, String> {
        let project = uuid::Uuid::parse_str(&scope.project_id).map_err(|_| "OPENCODE_IPC_SCOPE_MISMATCH")?;
        let host = Self::for_project(host, projects_root, project)?;
        if host.private_root != private_root || host.scope()? != &scope {
            return Err("OPENCODE_IPC_SCOPE_MISMATCH".into());
        }
        Ok(host)
    }

    fn open_session(&self) -> Result<AndroidStoreSession, Failure> {
        let scope = self.scope().map_err(Failure::not_submitted)?;
        let core = CoreHost::open_installed(&self.projects_root).map_err(Failure::not_submitted)?;
        connect_existing(&self.host, &core, &self.private_root, scope).map_err(Failure::not_submitted)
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
        let scope = self.scope().map_err(Failure::not_submitted)?;
        if plan.binding.project_id != request.project_id.to_string()
            || plan.binding.local_principal_id != scope.local_principal_id
            || plan.binding.service_store_id != scope.service_store_id
        { return Err(Failure::not_submitted("OPENCODE_IPC_SCOPE_MISMATCH")); }
        let installation = self.host.read_installation().map_err(Failure::not_submitted)?;
        self.host.check_turn_installation(&installation).map_err(Failure::not_submitted)?;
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
        if self.slot.is_none() {
            return Ok(Capabilities {runtime_ready:false,model_ready:false,
                failure:Some(Failure::not_submitted("OPENCODE_MODEL_UNAVAILABLE"))});
        }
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
        if request.project_id.to_string() != self.project_id {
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
            Method::AndroidRange { local_session_id, text, branch, revision, snapshot, catalog } =>
                self.embedded_range(request,*local_session_id,text,branch,revision,snapshot,catalog),
            Method::CreateSession { local_session_id } => {
                let mut session = self.enable_session(&request.request_id.to_string(), &local_session_id.to_string())
                    .map_err(Failure::not_submitted)?;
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
            Method::CloseOriginal{local_session_id,original_request_id} =>
                self.close_unknown(request,&local_session_id.to_string(),&original_request_id.to_string()).map_err(Failure::not_submitted),
            Method::CheckOriginal { local_session_id, original_request_id, creating } => {
                let original = original_request_id.to_string();
                let local = local_session_id.to_string();
                if !creating {
                    return self.check_turn(request, &local, &original).map_err(Failure::not_submitted);
                }
                // 只走 getCreateStatus。没有创建记录时，不能补发 createSession 或发送草稿。
                let mut session = self.open_session()?;
                let status = session.reconcile_create(&original, &local).map_err(Failure::not_submitted)?;
                let CreateStatusOutcome::Known { upstream_session_id } = status else {
                    return Err(Failure {
                        code: "OPENCODE_CREATE_NEEDS_CONFIRMATION".into(),
                        outcome: Submission::SubmittedUnknown, retryable: false,
                    });
                };
                Ok(json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                    "ok":true,"data":{"localSessionId":local,"originalRequestId":original,
                        "upstreamSessionId":upstream_session_id,"state":"known"}}))
            }
            Method::ReadSession { local_session_id, limit } => {
                let mut session = self.open_session()?;
                let messages = session.read_messages(&local_session_id.to_string(), *limit)
                    .map_err(|error| Failure::not_submitted(error))?;
                let messages = message_page(messages);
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
fn message_page(messages: Vec<crate::opencode_session::ProjectedMessage>) -> Value {
    Value::Array(messages.into_iter().map(|message| json!({
        "speaker":match message.speaker {
            ProjectionSpeaker::User => "user",
            ProjectionSpeaker::Assistant => "assistant",
        },
        "text":message.text,
    })).collect())
}
