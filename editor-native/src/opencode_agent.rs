//! GameGen 对话入口与 OpenCode 受管后端之间的 LocalAgent1 适配层。
//! 当前默认宿主只做安装发现和不可用回执；真实服务必须另行注入已核实现。
use crate::agent_profile::{ModelProfile, ProfileStore};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc;
use uuid::Uuid;

#[cfg(target_os = "android")]
#[path = "opencode_agent/android.rs"]
pub mod android;

pub const PROTOCOL_VERSION: &str = "1.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submission {
    NotSubmitted,
    SubmittedUnknown,
    KnownFailure,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: String,
    pub outcome: Submission,
    pub retryable: bool,
}

impl Failure {
    pub fn not_submitted(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            outcome: Submission::NotSubmitted,
            retryable: false,
        }
    }

    pub fn message_key(&self) -> &'static str {
        match self.code.as_str() {
            "OPENCODE_COMPONENT_UNAVAILABLE" => "chat.error.component",
            "OPENCODE_ISOLATION_UNAVAILABLE" => "chat.error.isolation",
            "OPENCODE_MODEL_UNAVAILABLE" => "chat.error.model",
            "OPENCODE_IPC_UNAVAILABLE" => "chat.error.ipc",
            _ => "chat.offline.assistant.1",
        }
    }

    /// 严格使用 LocalAgent1 的失败包络，不伪造 data 或模型回执。
    pub fn envelope(&self, request_id: Uuid) -> Value {
        let outcome = match self.outcome {
            Submission::NotSubmitted => "not_submitted",
            Submission::SubmittedUnknown => "submitted_unknown",
            Submission::KnownFailure => "known_failure",
        };
        json!({
            "protocolVersion":PROTOCOL_VERSION,
            "requestId":request_id.to_string(),
            "ok":false,
            "error":{
                "code":self.code,
                "messageKey":self.message_key(),
                "outcome":outcome,
                "retryable":self.retryable
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub runtime_ready: bool,
    pub model_ready: bool,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Method {
    ReadProfiles,
    SaveProfile {
        profile: ModelProfile,
        expected_revision: u64,
    },
    CreateSession {
        local_session_id: Uuid,
    },
    PrepareTurn {
        plan: Value,
        authorization: Value,
        input: Vec<u8>,
    },
    SendMessage {
        local_session_id: Uuid,
        text: String,
    },
    #[cfg(target_os = "android")]
    AndroidRange {
        local_session_id: Uuid,
        text: String,
        branch: String,
        revision: String,
        snapshot: String,
        catalog: String,
    },
    /// 编辑器内部按原号对账。和发送方法分离，禁止因点击查询获得新的模型调用权。
    #[cfg(target_os = "android")]
    CheckOriginal {
        local_session_id: Uuid,
        original_request_id: Uuid,
        creating: bool,
    },
    /// 仅关闭已按原号查证仍无结果的本机任务，不重发也不判断供应商计费。
    #[cfg(target_os="android")]
    CloseOriginal { local_session_id:Uuid, original_request_id:Uuid },
    ReadSession {
        local_session_id: Uuid,
        limit: u16,
    },
    Stop {
        local_session_id: Uuid,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub request_id: Uuid,
    pub project_id: Uuid,
    pub method: Method,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Capabilities(Result<Capabilities, Failure>),
    Finished {
        request_id: Uuid,
        result: Result<Value, Failure>,
    },
}

/// 真实宿主在所有外部写入前自行完成身份、隔离、模型与授权检查。
pub trait AgentHost: Send {
    fn capabilities(&self) -> Result<Capabilities, Failure>;
    fn invoke(&mut self, request: &Request) -> Result<Value, Failure>;
}

struct DiscoveryHost {
    private_root: PathBuf,
}

impl AgentHost for DiscoveryHost {
    fn capabilities(&self) -> Result<Capabilities, Failure> {
        discover(&self.private_root)
    }

    fn invoke(&mut self, request: &Request) -> Result<Value, Failure> {
        match &request.method {
            Method::ReadProfiles => {
                let store = ProfileStore::open(&self.private_root)
                    .map_err(|error| Failure::not_submitted(error))?;
                let (revision, profiles) = store
                    .load()
                    .map_err(|error| Failure::not_submitted(error))?;
                Ok(
                    json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                    "ok":true,"data":{"revision":revision,"profiles":profiles}}),
                )
            }
            Method::SaveProfile {
                profile,
                expected_revision,
            } => {
                let store = ProfileStore::open(&self.private_root)
                    .map_err(|error| Failure::not_submitted(error))?;
                let receipt = store
                    .save(*expected_revision, profile.clone())
                    .map_err(|error| Failure::not_submitted(error))?;
                Ok(
                    json!({"protocolVersion":PROTOCOL_VERSION,"requestId":request.request_id.to_string(),
                    "ok":true,"data":{"revision":receipt.revision,"profileId":receipt.profile_id,
                        "profileHash":receipt.profile_hash}}),
                )
            }
            _ => {
                // 生成前置检查发生在创建/发送意图之前；默认宿主没有可提交的后端。
                Err(discover(&self.private_root)
                    .err()
                    .unwrap_or_else(|| Failure::not_submitted("OPENCODE_MODEL_UNAVAILABLE")))
            }
        }
    }
}

/// 默认发现只读取 GameGen 自己的组件登记，不读取全局 OpenCode 配置或进程。
pub fn discover(private_root: &std::path::Path) -> Result<Capabilities, Failure> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let store = crate::opencode_install::OpencodeStore::open(private_root)
            .map_err(|_| Failure::not_submitted("OPENCODE_COMPONENT_UNAVAILABLE"))?;
        let selected = store
            .selected()
            .map_err(|_| Failure::not_submitted("OPENCODE_COMPONENT_UNAVAILABLE"))?;
        if selected.is_none() {
            return Err(Failure::not_submitted("OPENCODE_COMPONENT_UNAVAILABLE"));
        }
        // 安装/选中不代表存在 AppContainer＋WFP launcher；缺少隔离证据时不得启动。
        return Err(Failure::not_submitted("OPENCODE_ISOLATION_UNAVAILABLE"));
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = private_root;
        Err(Failure::not_submitted("OPENCODE_IPC_UNAVAILABLE"))
    }
}

/// 每个打开工程独占一个调度器；请求和响应都不直接持有 Core 或窗口对象。
pub struct Controller {
    input: mpsc::Sender<Request>,
    output: mpsc::Receiver<Response>,
    disconnected: bool,
}

impl Controller {
    pub fn start(private_root: PathBuf, host: Option<Box<dyn AgentHost>>) -> Self {
        Self::start_with(move || Ok(host.unwrap_or_else(|| Box::new(DiscoveryHost { private_root }))))
    }

    #[cfg(target_os="android")]
    pub(crate) fn start_android(projects:PathBuf,project:Uuid) -> Self {
        let context=crate::android_entry::opencode_host();
        Self::start_with(move || {
            let host=android::AndroidAgentHost::for_project(context?,projects,project)?;
            Ok(Box::new(host))
        })
    }

    fn start_with(factory:impl FnOnce()->Result<Box<dyn AgentHost>,String>+Send+'static)->Self{
        let (input, commands) = mpsc::channel();
        let (results, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut host=match factory(){
                Ok(host)=>host,
                Err(code)=>{
                    let _=results.send(Response::Capabilities(Err(Failure::not_submitted(code))));
                    return;
                }
            };
            if results
                .send(Response::Capabilities(host.capabilities()))
                .is_err()
            {
                return;
            }
            for request in commands {
                let result = host.invoke(&request);
                if results
                    .send(Response::Finished {
                        request_id: request.request_id,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self { input, output, disconnected: false }
    }

    /// 只有确认没有入队时才返回 not_submitted；入队后的失联由调用方按原请求对账。
    pub fn submit(&self, request: Request) -> Result<(), Failure> {
        self.input
            .send(request)
            .map_err(|_| Failure::not_submitted("OPENCODE_HOST_UNAVAILABLE"))
    }

    pub fn poll(&mut self) -> Vec<Response> {
        let mut responses = Vec::new();
        loop {
            match self.output.try_recv() {
                Ok(response) => responses.push(response),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.disconnected = true;
                    break;
                }
            }
        }
        responses
    }

    pub fn disconnected(&self) -> bool {
        self.disconnected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_envelope_is_closed_and_not_submitted() {
        let id = Uuid::new_v4();
        let value = Failure::not_submitted("OPENCODE_ISOLATION_UNAVAILABLE").envelope(id);
        assert_eq!(value["requestId"], id.to_string());
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["outcome"], "not_submitted");
        assert_eq!(value["error"]["retryable"], false);
        assert_eq!(value["error"]["messageKey"], "chat.error.isolation");
        assert!(value.get("data").is_none());
    }

    #[test]
    fn android_ipc_failure_has_localized_key() {
        let failure = Failure::not_submitted("OPENCODE_IPC_UNAVAILABLE");
        assert_eq!(failure.message_key(), "chat.error.ipc");
        assert_eq!(
            failure.envelope(Uuid::new_v4())["error"]["outcome"],
            "not_submitted"
        );
    }
    #[test]
    fn default_host_returns_not_submitted_without_model_or_ipc() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("out")
            .join(format!("opencode-agent-discovery-{}", Uuid::new_v4()));
        let mut controller = Controller::start(root, None);
        let request = Request {
            request_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            method: Method::CreateSession {
                local_session_id: Uuid::new_v4(),
            },
        };
        controller.submit(request.clone()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut capabilities = None;
        let mut finished = None;
        while capabilities.is_none() || finished.is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "默认宿主未在期限内返回"
            );
            for response in controller.poll() {
                match response {
                    Response::Capabilities(value) => capabilities = Some(value),
                    Response::Finished { request_id, result }
                        if request_id == request.request_id =>
                    {
                        finished = Some(result)
                    }
                    Response::Finished { .. } => panic!("返回了未知请求"),
                }
            }
            if capabilities.is_none() || finished.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let failure = capabilities.unwrap().unwrap_err();
        assert_eq!(failure.outcome, Submission::NotSubmitted);
        let failure = finished.unwrap().unwrap_err();
        assert_eq!(failure.outcome, Submission::NotSubmitted);
        assert!(!failure.retryable);
    }

    fn model_profile() -> crate::agent_profile::ModelProfile {
        crate::agent_profile::ModelProfile {
            profile_id: Uuid::new_v4().to_string(),
            name: "本机模型".into(),
            provider_id: "fixture".into(),
            model_id: "fixture".into(),
            endpoint_profile_id: None,
            credential_ref: None,
            context_tokens: 8192,
            temperature: 0.0,
            capabilities: vec!["text".into()],
            capability_evidence: "declared".into(),
            egress: "local_only".into(),
            pricing_version: None,
        }
    }

    #[test]
    fn native_profile_executor_saves_without_secrets() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("out")
            .join(format!("opencode-agent-profile-{}", Uuid::new_v4()));
        let mut controller = Controller::start(root, None);
        let profile = model_profile();
        let request = Request {
            request_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            method: Method::SaveProfile {
                profile: profile.clone(),
                expected_revision: 0,
            },
        };
        controller.submit(request.clone()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut saved = None;
        while saved.is_none() {
            assert!(std::time::Instant::now() < deadline);
            for response in controller.poll() {
                if let Response::Finished { request_id, result } = response {
                    assert_eq!(request_id, request.request_id);
                    let value = result.unwrap();
                    assert_eq!(value["ok"], true);
                    assert_eq!(value["data"]["revision"], 1);
                    assert_eq!(value["data"]["profileId"], profile.profile_id);
                    saved = Some(value);
                }
            }
            if saved.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let request = Request {
            request_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            method: Method::ReadProfiles,
        };
        controller.submit(request.clone()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            assert!(std::time::Instant::now() < deadline);
            let mut done = false;
            for response in controller.poll() {
                if let Response::Finished { request_id, result } = response {
                    assert_eq!(request_id, request.request_id);
                    let value = result.unwrap();
                    assert_eq!(
                        value["data"]["profiles"][0]["profileId"],
                        profile.profile_id
                    );
                    assert!(value["data"]["profiles"][0].get("apiKey").is_none());
                    done = true;
                }
            }
            if done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
