//! 失败回合不能替代最后一份可玩候选。历史只用于定位，候选必须重新核验原号、正文和工程快照。
use super::{Editor, Uuid};
use crate::gameplay::blueprint::{ReceiptSchema, requested};
use crate::project_dialogue::Record;
use crate::window::OpenCodePending;
use gamegen_editor_native::opencode_agent::{Method, PROTOCOL_VERSION, Request};
use serde_json::Value;

fn lookup(project: Uuid, closed: Uuid, record: &Record) -> Option<(Request, OpenCodePending)> {
    if record.request == closed
        || !requested(&record.user)
        || record.delivery.is_some()
        || record.request.is_nil()
        || record.session.is_nil()
    {
        return None;
    }
    let request_id = Uuid::new_v4();
    let local_session_id = record.session;
    let query = Request {
        project_id: project,
        request_id,
        method: Method::CheckOriginal {
            local_session_id,
            original_request_id: record.request,
            creating: false,
        },
    };
    let pending = OpenCodePending {
        request_id,
        local_session_id,
        original_request_id: Some(record.request),
        creating: false,
        text: None,
        restoring_play: true,
    };
    Some((query, pending))
}

fn verified<'a>(
    pending: &OpenCodePending,
    record: &Record,
    value: &'a Value,
) -> Option<(ReceiptSchema, &'a str)> {
    let data = &value["data"];
    let [user, assistant] = data["messages"].as_array()?.as_slice() else {
        return None;
    };
    if !pending.restoring_play
        || pending.creating
        || pending.original_request_id != Some(record.request)
        || pending.local_session_id != record.session
        || value["protocolVersion"] != PROTOCOL_VERSION
        || value["requestId"] != pending.request_id.to_string()
        || value["ok"] != true
        || data["localSessionId"] != record.session.to_string()
        || data["startRequestId"] != record.request.to_string()
        || data["phase"] != "succeeded"
        || !data["assistantMessageId"].as_str()?.starts_with("msg_")
        || !record.hash.starts_with("sha256:")
        || record.hash.len() != 71
        || data["resultHash"] != record.hash
        || user["speaker"] != "user"
        || user["text"] != record.user
        || !requested(&record.user)
        || assistant["speaker"] != "assistant"
    {
        return None;
    }
    Some((
        ReceiptSchema::identify(data["proposalSchema"].as_str()?)?,
        assistant["text"].as_str()?,
    ))
}

impl Editor {
    fn previous_play(&self) -> Option<&Record> {
        let id = self.opencode_project?;
        if self.active_pair_id() != Some(id) || self.phone.playroom.has_candidate() {
            return None;
        }
        let item = self.pair_item(id)?;
        // 不越过后续的其他制作类型、正在进行的对话或项目切换去复活更早的候选。
        if item.project != id || item.shell || item.pair.pending.is_some() {
            return None;
        }
        item.recent.last()
    }

    pub(in crate::window) fn recover_previous_play(&mut self, closed: Uuid) {
        if self.opencode_pending.is_some() || self.opencode_unconfirmed.is_some() {
            return;
        }
        let Some((query, pending)) = self
            .previous_play()
            .and_then(|r| lookup(self.opencode_project?, closed, r))
        else {
            return;
        };
        if self
            .opencode
            .as_ref()
            .is_some_and(|host| host.submit(query).is_ok())
        {
            self.opencode_pending = Some(pending);
        }
    }

    pub(in crate::window) fn finish_play_recovery(
        &mut self,
        pending: &OpenCodePending,
        value: &Value,
    ) {
        let Some(record) = self.previous_play() else {
            return;
        };
        let Some((revision, answer)) = verified(pending, record, value) else {
            return;
        };
        let request = record.request;
        let user = record.user.clone();
        let data = &value["data"];
        // 普通候选入口还会核当前项目、分支、快照、采用版本及所有玩法参数。
        // 失败不改变历史或关闭状态，不触发重发，也不把回读投影再写成新消息。
        let _ = self.receive_play(
            request,
            &user,
            answer,
            revision,
            data["sourceBranch"].as_str(),
            data["sourceSnapshot"].as_str(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn record() -> Record {
        Record {
            request: Uuid::from_u128(1),
            session: Uuid::from_u128(2),
            hash: format!("sha256:{}", "a".repeat(64)),
            user: "制作玩法：守桥".into(),
            answer: "守桥 · 试玩候选".into(),
            delivery: None,
            context: vec![],
            decision: false,
        }
    }
    #[test]
    fn only_queries_a_different_completed_play() {
        let mut r = record();
        let project = Uuid::from_u128(3);
        assert!(lookup(project, r.request, &r).is_none());
        let closed = Uuid::from_u128(4);
        let (query, pending) = lookup(project, closed, &r).unwrap();
        assert_eq!(query.project_id, project);
        assert_ne!(query.request_id, r.request);
        assert!(pending.restoring_play);
        assert_eq!(
            query.method,
            Method::CheckOriginal {
                local_session_id: r.session,
                original_request_id: r.request,
                creating: false
            }
        );
        r.user = "追加关卡：新关".into();
        assert!(lookup(project, closed, &r).is_some());
        r.user = "讨论一下".into();
        assert!(lookup(project, closed, &r).is_none());
    }
    #[test]
    fn recovery_rejects_foreign_changed_and_incomplete_messages() {
        let row = record();
        let (_, p) = lookup(Uuid::from_u128(4), Uuid::from_u128(3), &row).unwrap();
        let v = json!({"protocolVersion":PROTOCOL_VERSION,"ok":true,"requestId":p.request_id,
            "data":{"phase":"succeeded","localSessionId":row.session,"startRequestId":row.request,
            "assistantMessageId":"msg_42","resultHash":row.hash,"proposalSchema":crate::gameplay::blueprint::schema(),
            "messages":[{"speaker":"user","text":row.user},{"speaker":"assistant","text":"valid"}]}});
        assert_eq!(
            verified(&p, &row, &v),
            Some((ReceiptSchema::Current, "valid"))
        );
        for path in [
            "/requestId",
            "/ok",
            "/protocolVersion",
            "/data/startRequestId",
            "/data/localSessionId",
            "/data/phase",
            "/data/resultHash",
            "/data/proposalSchema",
            "/data/assistantMessageId",
            "/data/messages/0/text",
            "/data/messages/0/speaker",
            "/data/messages/1/speaker",
        ] {
            let mut bad = v.clone();
            *bad.pointer_mut(path).unwrap() = json!("changed");
            assert!(verified(&p, &row, &bad).is_none(), "{path}");
        }
        let mut bad = v.clone();
        bad["data"]["messages"].as_array_mut().unwrap().pop();
        assert!(verified(&p, &row, &bad).is_none());
    }
}
