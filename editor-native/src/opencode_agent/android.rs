//! Android 编辑器的 LocalAgent1 适配。每次调用在唯一槽线程建立、使用并销毁存储连接。

use super::{AgentHost, Capabilities, Failure, Method, PROTOCOL_VERSION, Request, Submission};
use crate::{
    agent_profile::ProfileStore,
    core_host::CoreHost,
    opencode_session::{
        ProjectionSpeaker,
        android_client::AndroidBinderHost,
        android_store_client::{AndroidStoreSession, connect_store},
        CreateStatusOutcome, HandshakeScope,
    },
};
use serde_json::{Value, json};
use std::path::PathBuf;

/// scope 必须由宿主按已核安装和工程身份构造，禁止使用测试 UUID 或每次随机生成。
pub struct AndroidAgentHost {
    host: AndroidBinderHost,
    projects_root: PathBuf,
    private_root: PathBuf,
    scope: HandshakeScope,
}

impl AndroidAgentHost {
    pub fn new(
        host: AndroidBinderHost,
        projects_root: PathBuf,
        private_root: PathBuf,
        scope: HandshakeScope,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&projects_root).map_err(|error| error.to_string())?;
        let projects_root = std::fs::canonicalize(projects_root).map_err(|error| error.to_string())?;
        let private_root = std::fs::canonicalize(private_root).map_err(|error| error.to_string())?;
        Ok(Self { host, projects_root, private_root, scope })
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
}

impl AgentHost for AndroidAgentHost {
    fn capabilities(&self) -> Result<Capabilities, Failure> {
        match self.open_session() {
            Ok(mut session) => match session.health() {
                Ok(()) => Ok(Capabilities {
                    runtime_ready: true,
                    model_ready: false,
                    failure: Some(Failure::not_submitted("OPENCODE_MODEL_UNAVAILABLE")),
                }),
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
            Method::SendMessage { .. } | Method::Stop { .. } => {
                Err(Failure::not_submitted("OPENCODE_MODEL_UNAVAILABLE"))
            }
        }
    }
}