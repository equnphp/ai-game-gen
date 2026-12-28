//! 锁定的 OpenCode 本机生命周期适配。只构造请求及核对回执，服务连接和启动由受管宿主提供。

use crate::core_host::wire;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

#[cfg(windows)]
#[path = "opencode_session/journal.rs"]
mod durable;
#[cfg(windows)]
pub use durable::{ServiceStoreBinding, SessionJournal, StoredSession};

#[cfg(windows)]
#[path = "opencode_session/turn.rs"]
mod turn;
#[cfg(windows)]
pub use turn::{StoredTurn, TurnIntent, TurnState};
#[path = "opencode_session/android_wire.rs"]
pub(crate) mod android_wire;
pub use android_wire::*;
#[cfg(target_os = "android")]
#[path = "opencode_session/android_client.rs"]
pub mod android_client;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_journal.rs"]
mod android_journal;
#[cfg(target_os = "android")]
pub use android_journal::AndroidCreateJournal;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_image_store.rs"]
pub mod android_image_store;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_pie_wire.rs"]
pub mod android_pie_wire;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_store_binder.rs"]
pub mod android_store_binder;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_turn_broker_wire.rs"]
pub mod android_turn_broker_wire;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_host_plan.rs"]
pub mod android_host_plan;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_plan_store.rs"]
pub mod android_plan_store;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_scope_store.rs"]
pub mod android_scope_store;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_turn.rs"]
pub mod android_turn;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_turn_journal.rs"]
pub mod android_turn_journal;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_model_callback.rs"]
pub mod android_model_callback;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_chat_endpoint.rs"]
pub mod android_chat_endpoint;
#[cfg(any(target_os = "android", test))]
#[path = "opencode_session/android_store_callback.rs"]
pub mod android_store_callback;
#[cfg(target_os = "android")]
#[path = "opencode_session/android_store_jni.rs"]
mod android_store_jni;
#[cfg(target_os = "android")]
#[path = "opencode_session/android_store_client.rs"]
pub mod android_store_client;
#[cfg(any(target_os = "android", test))]
pub(crate) mod android_fps;
#[cfg(any(target_os = "android", test))]
// 手机和开发机配对共用同一份约束；按实发字节绑定，更新后不能复用旧授权。
pub(crate) fn system_task(text:&str)->&'static str{
    if crate::motion_snapshot::recipe::requested(text){crate::motion_snapshot::recipe::TASK}else if ops_requested(text){OPS_TASK}else{RANGE_TASK}
}
// 单独绑定拆弹规则，只有明确请求此玩法才允许接收对应的模型结果。
pub(crate) const OPS_TASK: &str = include_str!("opencode_session/ops_task.txt");
pub(crate) const OPS_SCHEMA: &str = "sha256:27e2a6d2816f2fe34469c9c24babbd7f43152efa14382175a6973de1bf7bbba9";
pub(crate) fn ops_requested(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.starts_with("ops:") || lower.contains("defuse") || ["拆弹","拆炸弹","拆彈","拆炸彈"].iter().any(|tag| lower.contains(tag))
}
pub(crate) const RANGE_TASK: &str = include_str!("opencode_session/range_task.txt");
#[cfg(target_os = "android")]
#[path = "opencode_session/android_store_host_probe.rs"]
mod android_store_host_probe;
#[cfg(target_os = "android")]
#[path = "opencode_session/android_store_operations.rs"]
mod android_store_operations;

#[path = "opencode_session/message_projection.rs"]
mod message_projection;
pub use message_projection::{ProjectedMessage, ProjectionSpeaker};

/// 将已通过会话归属校验的消息页投影为纯文本，不执行任何工具或富文本。
pub fn project_messages(messages: &[Value]) -> Result<Vec<ProjectedMessage>> {
    message_projection::project(messages)
}

#[cfg(windows)]
#[path = "opencode_session/lifecycle.rs"]
mod lifecycle;
#[cfg(windows)]
pub use lifecycle::{CreateOutcome, create_or_recover};
#[cfg(windows)]
#[path = "opencode_session/prompt.rs"]
mod prompt;
#[cfg(windows)]
pub use prompt::{PromptPlan, prepare_prompt, start_prompt};
#[cfg(windows)]
#[path = "opencode_session/read_only.rs"]
mod read_only;
#[cfg(windows)]
pub use read_only::{ReadOnlySessionClient, SessionLookup, VerifiedService};
// Windows 端点核验只确认受管进程与 IPv4 TCP 四元组；隔离、安装代次和凭据由可信宿主负责。
#[cfg(windows)]
#[path = "opencode_session/windows_verified.rs"]
mod windows_verified;
#[cfg(windows)]
pub use windows_verified::WindowsEndpoint;
#[cfg(windows)]
#[path = "opencode_session/windows_service.rs"]
mod windows_service;
#[cfg(windows)]
pub use windows_service::WindowsVerifiedService;

pub const OPENAPI_SHA256: &str =
    "sha256:05be7298de072704de1b1d1b7140dab4c42c51cc96be5493b97f576de82c677e";
const VERSION: &str = "1.3.14";
const MAX_REPLY: usize = 2 * 1024 * 1024;

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// 相对请求说明不含主机、目录参数、环境变量、令牌或模型调用。
#[derive(Debug)]
pub struct Request {
    method: Method,
    relative_path: String,
    body: Option<Vec<u8>>,
}

impl Request {
    pub fn method(&self) -> Method {
        self.method
    }
    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }
    pub fn body(&self) -> Option<&[u8]> {
        self.body.as_deref()
    }
}

pub fn health_request() -> Request {
    Request {
        method: Method::Get,
        relative_path: "/global/health".into(),
        body: None,
    }
}

/// 只确认该响应的上游版本，端点所有权、OS 隔离及工具边界仍由宿主独立核验。
pub fn read_health(status: u16, body: &[u8]) -> Result<()> {
    let value = read_json(status, body)?;
    if value["healthy"] == true && value["version"] == VERSION {
        Ok(())
    } else {
        Err("OPENCODE_HEALTH_IDENTITY_MISMATCH".into())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionScope {
    pub local_project_id: String,
    pub local_session_id: String,
    pub service_store_id: String,
    pub component_version_hash: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnownSession {
    pub scope: SessionScope,
    pub upstream_id: String,
    pub upstream_parent_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Intent {
    pub request_id: String,
    pub scope: SessionScope,
    pub fork_from: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    rename_all = "camelCase",
    tag = "phase",
    content = "value",
    deny_unknown_fields
)]
pub enum SessionState {
    Prepared(Intent),
    Known {
        intent: Intent,
        session: KnownSession,
    },
    NeedsConfirmation(Intent),
}

/// 实现者是设备私有持久表。insert 必须对本地会话键做排它插入，resolve 必须匹配原意图。
pub trait Journal {
    fn insert_prepared(&mut self, intent: &Intent) -> Result<()>;
    fn resolve_prepared(&mut self, intent: &Intent, result: &SessionState) -> Result<()>;
    fn read(&self, scope: &SessionScope) -> Result<Option<SessionState>>;
}

/// 只有首次持久插入后才交给宿主一个待发送动作。重开恢复不生成可再次提交的动作。
pub struct PreparedDispatch {
    intent: Intent,
    request: Request,
}

impl PreparedDispatch {
    pub fn intent(&self) -> &Intent {
        &self.intent
    }
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// 宿主先核同一服务端点与该次请求。此处再把有界响应与固定目录和原意图对照。
    pub fn confirm(
        self,
        journal: &mut impl Journal,
        upstream_directory: &str,
        status: u16,
        body: &[u8],
    ) -> Result<KnownSession> {
        match read_session(&self.intent, upstream_directory, status, body) {
            Ok(session) => {
                journal.resolve_prepared(
                    &self.intent,
                    &SessionState::Known {
                        intent: self.intent.clone(),
                        session: session.clone(),
                    },
                )?;
                Ok(session)
            }
            Err(error) => {
                journal.resolve_prepared(
                    &self.intent,
                    &SessionState::NeedsConfirmation(self.intent.clone()),
                )?;
                Err(error)
            }
        }
    }

    pub fn mark_unknown(self, journal: &mut impl Journal) -> Result<()> {
        journal.resolve_prepared(
            &self.intent,
            &SessionState::NeedsConfirmation(self.intent.clone()),
        )
    }
}

pub fn prepare_create(journal: &mut impl Journal, scope: SessionScope) -> Result<PreparedDispatch> {
    prepare_create_with_request_id(journal, scope, &Uuid::new_v4().to_string())
}

/// 宿主重试入口必须继续传入同一个 LocalAgent1 requestId。
pub fn prepare_create_with_request_id(
    journal: &mut impl Journal,
    scope: SessionScope,
    request_id: &str,
) -> Result<PreparedDispatch> {
    // 单会话拒绝规则只作附加约束。上游 fork 不继承此字段，宿主仍必须实施整个服务槽的隔离。
    let payload = json!({"permission":[{"permission":"*","pattern":"*","action":"deny"}]});
    prepare(journal, scope, request_id, None, "/session".into(), payload)
}

pub fn prepare_fork(
    journal: &mut impl Journal,
    scope: SessionScope,
    parent: &KnownSession,
) -> Result<PreparedDispatch> {
    prepare_fork_with_request_id(journal, scope, parent, &Uuid::new_v4().to_string())
}

pub fn prepare_fork_with_request_id(
    journal: &mut impl Journal,
    scope: SessionScope,
    parent: &KnownSession,
    request_id: &str,
) -> Result<PreparedDispatch> {
    validate_scope(&parent.scope)?;
    check_upstream_id(&parent.upstream_id, "ses")?;
    if scope.local_project_id != parent.scope.local_project_id
        || scope.local_session_id == parent.scope.local_session_id
        || scope.service_store_id != parent.scope.service_store_id
        || scope.component_version_hash != parent.scope.component_version_hash
    {
        return Err("OPENCODE_FORK_SCOPE_MISMATCH".into());
    }
    let persisted = journal.read(&parent.scope)?;
    if !matches!(persisted, Some(SessionState::Known{session,..}) if session == *parent) {
        return Err("OPENCODE_FORK_PARENT_NOT_BOUND".into());
    }
    prepare(
        journal,
        scope,
        request_id,
        Some(parent.upstream_id.clone()),
        format!("/session/{}/fork", parent.upstream_id),
        json!({}),
    )
}

fn prepare(
    journal: &mut impl Journal,
    scope: SessionScope,
    request_id: &str,
    fork_from: Option<String>,
    path: String,
    payload: Value,
) -> Result<PreparedDispatch> {
    validate_scope(&scope)?;
    let intent = Intent {
        request_id: request_id.into(),
        scope,
        fork_from,
    };
    check_intent_scope(&intent, &intent.scope)?;
    let body = serde_json::to_vec(&payload).map_err(|_| "OPENCODE_BAD_LIFECYCLE_REQUEST")?;
    journal.insert_prepared(&intent)?;
    Ok(PreparedDispatch {
        intent,
        request: Request {
            method: Method::Post,
            relative_path: path,
            body: Some(body),
        },
    })
}

/// 在途意图失联或重启后归为待确认。已锁路由不能唯一认领未回执的 create/fork。
pub fn recover(journal: &mut impl Journal, scope: &SessionScope) -> Result<Option<SessionState>> {
    validate_scope(scope)?;
    let state = journal.read(scope)?;
    match state {
        Some(SessionState::Prepared(intent)) => {
            check_intent_scope(&intent, scope)?;
            let unknown = SessionState::NeedsConfirmation(intent.clone());
            journal.resolve_prepared(&intent, &unknown)?;
            Ok(Some(unknown))
        }
        Some(SessionState::NeedsConfirmation(intent)) => {
            check_intent_scope(&intent, scope)?;
            Ok(Some(SessionState::NeedsConfirmation(intent)))
        }
        Some(SessionState::Known { intent, session }) => {
            check_intent_scope(&intent, scope)?;
            check_upstream_id(&session.upstream_id, "ses")?;
            if session.scope != *scope || session.upstream_parent_id != intent.fork_from {
                return Err("OPENCODE_JOURNAL_SCOPE_MISMATCH".into());
            }
            Ok(Some(SessionState::Known { intent, session }))
        }
        None => Ok(None),
    }
}

pub fn messages_request(session: &KnownSession, limit: u16) -> Result<Request> {
    validate_scope(&session.scope)?;
    check_upstream_id(&session.upstream_id, "ses")?;
    // 固定查询只读一页。0 或超出界限不得让上游返回完整消息历史。
    if !(1..=256).contains(&limit) {
        return Err("OPENCODE_MSG_LIMIT_INVALID".into());
    }
    Ok(Request {
        method: Method::Get,
        relative_path: format!("/session/{}/message?limit={limit}", session.upstream_id),
        body: None,
    })
}

/// 回读原始有界消息数组。识别会话归属和重复 ID，任何工具文本均仅作响应数据。
pub fn read_messages(session: &KnownSession, status: u16, body: &[u8]) -> Result<Vec<Value>> {
    validate_scope(&session.scope)?;
    check_upstream_id(&session.upstream_id, "ses")?;
    let value = read_json(status, body)?;
    let Value::Array(messages) = value else {
        return Err("OPENCODE_MSG_FORMAT".into());
    };
    let mut seen = BTreeSet::new();
    for message in &messages {
        let info = &message["info"];
        let id = info["id"].as_str().ok_or("OPENCODE_MSG_ID")?;
        check_upstream_id(id, "msg")?;
        if info["sessionID"] != session.upstream_id
            || !seen.insert(id)
            || !message["parts"].is_array()
        {
            return Err("OPENCODE_MSG_SCOPE_MISMATCH".into());
        }
    }
    Ok(messages)
}

fn read_session(
    intent: &Intent,
    expected_directory: &str,
    status: u16,
    body: &[u8],
) -> Result<KnownSession> {
    let value = read_json(status, body)?;
    let id = value["id"].as_str().ok_or("OPENCODE_SESSION_ID")?;
    check_upstream_id(id, "ses")?;
    let reported_parent = value
        .get("parentID")
        .map(|parent| parent.as_str().ok_or("OPENCODE_SESSION_PARENT"))
        .transpose()?;
    // v1.3.14 的 fork 并不一定返回 parentID，原父关系来自宿主持久意图，不代表上游曾记录该关系。
    if expected_directory.is_empty()
        || value["directory"] != expected_directory
        || value["version"] != VERSION
        || !["slug", "projectID", "title"]
            .iter()
            .all(|key| value[*key].is_string())
        || !value["time"]["created"].is_number()
        || !value["time"]["updated"].is_number()
        || reported_parent.is_some_and(|parent| Some(parent) != intent.fork_from.as_deref())
        || intent.fork_from.as_deref() == Some(id)
    {
        return Err("OPENCODE_SESSION_RESPONSE_MISMATCH".into());
    }
    Ok(KnownSession {
        scope: intent.scope.clone(),
        upstream_id: id.into(),
        upstream_parent_id: intent.fork_from.clone(),
    })
}

fn read_json(status: u16, data: &[u8]) -> Result<Value> {
    if status != 200 {
        return Err("OPENCODE_RESPONSE_NOT_CONFIRMED".into());
    }
    wire::parse(data, MAX_REPLY).map_err(|_| "OPENCODE_RESPONSE_INVALID".into())
}

fn validate_scope(scope: &SessionScope) -> Result<()> {
    if ![
        &scope.local_project_id,
        &scope.local_session_id,
        &scope.service_store_id,
    ]
    .into_iter()
    .all(|id| wire::uuid(id))
        || !scope
            .component_version_hash
            .strip_prefix("sha256:")
            .is_some_and(|hex| {
                hex.len() == 64 && hex.bytes().all(|ch| matches!(ch,b'0'..=b'9'|b'a'..=b'f'))
            })
    {
        return Err("OPENCODE_SESSION_SCOPE_INVALID".into());
    }
    Ok(())
}

fn check_intent_scope(intent: &Intent, scope: &SessionScope) -> Result<()> {
    if intent.scope != *scope || !wire::uuid(&intent.request_id) {
        return Err("OPENCODE_JOURNAL_SCOPE_MISMATCH".into());
    }
    if let Some(parent) = &intent.fork_from {
        check_upstream_id(parent, "ses")?;
    }
    Ok(())
}

fn check_upstream_id(id: &str, prefix: &str) -> Result<()> {
    if !id.starts_with(prefix)
        || id.len() <= prefix.len()
        || id.len() > 128
        || !id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-')
    {
        return Err("OPENCODE_UPSTREAM_ID_INVALID".into());
    }
    Ok(())
}


#[cfg(test)]
mod ops_task_tests {
    use super::*;
    #[test]
    fn paired_ops_identity_and_budget() {
        assert_eq!(OPS_SCHEMA,crate::job_store::digest(format!("ops/1\n{OPS_TASK}").as_bytes()));
        assert!(OPS_TASK.len()+350+3<=1024 && RANGE_TASK.len()+220+3<=1024);
        assert!(ops_requested("制作一个拆弹关卡"));
        assert!(ops_requested("Defuse mission"));
        assert!(!ops_requested("训练靶场"));
    }
}
