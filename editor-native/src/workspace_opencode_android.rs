//! Android 聊天页的回执与原号查询。只展示宿主按消息 ID、父链和摘要核对过的纯文本。
use super::{ChatMessage, Editor, OpenCodePending, Speaker, Uuid, chat_panel::ChatPhase};
use gamegen_editor_native::opencode_agent::{Failure, Method, PROTOCOL_VERSION, Request, Submission};
use serde_json::Value;

impl Editor {
    pub(super) fn keep_original(&mut self, mut pending: OpenCodePending, code: String) {
        if let Some(original) = pending.original_request_id.take() {
            pending.request_id = original;
        }
        self.opencode_unconfirmed = Some(pending);
        self.show_opencode_failure(&Failure {
            code, outcome: Submission::SubmittedUnknown, retryable: false,
        });
    }

    pub(super) fn check_original(&mut self) {
        if self.opencode_pending.is_some() {
            return;
        }
        let Some(mut query) = self.opencode_unconfirmed.clone() else { return };
        let Some(project_id) = self.opencode_project else { return };
        let original = query.request_id;
        query.original_request_id = Some(original);
        query.request_id = Uuid::new_v4();
        let request = Request {
            project_id, request_id: query.request_id,
            method: Method::CheckOriginal {
                local_session_id: query.local_session_id,
                original_request_id: original,
                creating: query.creating,
            },
        };
        match self.opencode.as_ref().map(|controller| controller.submit(request)) {
            Some(Ok(())) => self.opencode_pending = Some(query),
            _ => {
                self.opencode = None;
                self.opencode_capabilities = None;
                self.keep_original(query, "OPENCODE_HOST_UNAVAILABLE".into());
            }
        }
    }

    pub(super) fn finish_android_chat(
        &mut self,
        pending: OpenCodePending,
        reply: Result<Value, Failure>,
    ) {
        let value = match reply {
            Ok(value) if value["protocolVersion"] == PROTOCOL_VERSION
                && value["requestId"] == pending.request_id.to_string()
                && value["ok"] == true
                && value["data"]["localSessionId"] == pending.local_session_id.to_string() => value,
            Ok(_) => return self.keep_original(pending, "OPENCODE_REPLY_INVALID".into()),
            Err(error) if pending.original_request_id.is_none() && error.outcome == Submission::NotSubmitted => {
                if let Some(text) = pending.text {
                    self.chat.set_input(text);
                }
                return self.show_opencode_failure(&error);
            }
            Err(error) => return self.keep_original(pending, error.code),
        };
        let data = &value["data"];
        if pending.creating {
            if data["state"] != "known" || !data["upstreamSessionId"].as_str().is_some_and(|s| s.starts_with("ses_"))
                || pending.original_request_id.is_some_and(|id| data["originalRequestId"] != id.to_string())
            {
                return self.keep_original(pending, "OPENCODE_CREATE_NEEDS_CONFIRMATION".into());
            }
            self.opencode_local_session = Some(pending.local_session_id);
            self.opencode_unconfirmed = None;
            if pending.original_request_id.is_some() {
                // 查询创建结果只恢复本地会话与草稿，绝不隐式启动模型。
                self.chat.set_input(pending.text.unwrap_or_default());
                self.chat.set_phase(ChatPhase::Consult);
                self.opencode_notice = None;
            } else {
                self.submit_opencode(pending.local_session_id, pending.text, false);
            }
            return;
        }

        let original = pending.original_request_id.unwrap_or(pending.request_id);
        if data["startRequestId"] != original.to_string() {
            return self.keep_original(pending, "OPENCODE_REPLY_INVALID".into());
        }
        match data["phase"].as_str() {
            Some("succeeded") if data["assistantMessageId"].as_str().is_some_and(|id| id.starts_with("msg_"))
                && data["resultHash"].as_str().is_some_and(|hash| hash.starts_with("sha256:") && hash.len() == 71) => {}
            Some("cancelled" | "failed") => {
                self.opencode_unconfirmed = None;
                self.opencode_capabilities = None;
                self.chat.set_phase(ChatPhase::Offline);
                let code = if data["phase"] == "cancelled" { "OPENCODE_CANCELLED" } else { "OPENCODE_MODEL_GENERATION_FAILED" };
                self.opencode_notice = Some((code.into(), self.map_copy.t("chat.error.model").into()));
                return;
            }
            _ => return self.keep_original(pending, "OPENCODE_TURN_NEEDS_CONFIRMATION".into()),
        }
        if pending.original_request_id.is_none() {
            // 发送回执只有状态。再按原号回读一次，缺失时由用户决定何时继续查询。
            self.opencode_unconfirmed = Some(pending);
            self.opencode_capabilities = None;
            self.check_original();
            return;
        }
        let Some(page) = projected_page(&data["messages"]) else {
            return self.keep_original(pending, "OPENCODE_REPLY_INVALID".into());
        };
        self.opencode_local_session = Some(pending.local_session_id);
        self.chat_messages = page;
        self.opencode_unconfirmed = None;
        self.opencode_notice = None;
        self.chat.set_phase(ChatPhase::Consult);
    }
}

fn projected_page(value: &Value) -> Option<Vec<ChatMessage>> {
    let messages = value.as_array()?;
    if !(2..=100).contains(&messages.len()) {
        return None;
    }
    messages.iter().map(|item| {
        let speaker = match item["speaker"].as_str()? {
            "user" => Speaker::User,
            "assistant" => Speaker::Assistant,
            _ => return None,
        };
        Some(ChatMessage { speaker, text: item["text"].as_str()?.to_owned() })
    }).collect()
}
