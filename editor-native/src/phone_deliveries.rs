//! 已核验对话回执的只读方案投影；不授予采用权限。
use crate::project_dialogue::{Item, history, pair, reply};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PlanRow {
    pub(super) request: Uuid,
    pub(super) round: usize,
    pub(super) title: String,
    pub(super) summary: String,
    pub(super) current: bool,
}

pub(super) fn plans(item: &Item) -> Vec<PlanRow> {
    // 历史条目按时间升序，讨论也占轮次；总数不可信时宁可不展示，也不能编造轮次。
    if item.recent.len() > history::SIZE || item.project.is_nil() || item.conversation.is_nil() {
        return Vec::new();
    }
    let Some(base) = item.pair.completed_turns.checked_sub(item.recent.len()) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for (offset, record) in item.recent.iter().enumerate().rev() {
        if record.session != item.conversation || record.request.is_nil() {
            continue;
        }
        let Some(body) = record.delivery.as_ref() else {
            continue;
        };
        if body.get("kind").and_then(Value::as_str) != Some("plan") {
            continue;
        }
        // Store 已核授权与原回执；这里仍检验投影结构和公开正文，拒绝缺字段的伪方案。
        let Ok(parsed) = reply::parse(&body.to_string(), &[]) else {
            continue;
        };
        if parsed != *body || pair::visible(body) != record.answer {
            continue;
        }
        let Some(summary) = body.get("text").and_then(Value::as_str) else {
            continue;
        };
        let fallback = summary
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim();
        let title = body
            .get("stages")
            .and_then(Value::as_array)
            .and_then(|stages| stages.first())
            .and_then(|stage| stage.get("title"))
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(fallback);
        if title.is_empty() || summary.trim().is_empty() {
            continue;
        }
        let Some(round) = base.checked_add(offset).and_then(|n| n.checked_add(1)) else {
            continue;
        };
        rows.push(PlanRow {
            request: record.request,
            round,
            title: title.to_owned(),
            summary: summary.to_owned(),
            // 只能标识当前方案，不能推断采用、保存或执行状态。
            current: item.pair.pending.is_none()
                && item.pair.last_id == Some(record.request)
                && item.pair.last.as_ref() == Some(body),
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_dialogue::{Record, pair::State};
    use serde_json::json;

    fn body(kind: &str, n: usize) -> Value {
        if kind == "plan" {
            json!({"schema":"gg-project-dialogue-reply/1","kind":"plan",
                "text":format!("第{n}次摘要"),"stages":[{"key":"a","title":format!("阶段{n}"),
                "summary":"可执行的阶段","dependsOn":[]}]})
        } else {
            json!({"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"讨论"})
        }
    }

    fn record(session: Uuid, n: usize, kind: &str) -> Record {
        let value = body(kind, n);
        Record {
            request: Uuid::from_u128(n as u128 + 100),
            session,
            hash: String::new(),
            user: "用户输入".into(),
            answer: pair::visible(&value),
            delivery: Some(value),
            context: vec![],
            decision: false,
        }
    }

    fn item() -> Item {
        let mut pair = State::default();
        pair.completed_turns = 0;
        Item {
            project: Uuid::from_u128(1),
            conversation: Uuid::from_u128(2),
            name: "项目".into(),
            shell: false,
            version: 1,
            modified: 0,
            draft: String::new(),
            first: "首句".into(),
            queue: vec![],
            recent: vec![],
            pair,
        }
    }

    #[test]
    fn thirty_row_page_keeps_true_round_numbers_and_latest_first() {
        let mut i = item();
        i.pair.completed_turns = 45;
        i.recent = (0..30)
            .map(|n| {
                record(
                    i.conversation,
                    n,
                    if n % 2 == 0 { "plan" } else { "discussion" },
                )
            })
            .collect();
        let current = i.recent[28].clone();
        i.pair.last_id = Some(current.request);
        i.pair.last = current.delivery.clone();
        let rows = plans(&i);
        assert_eq!(rows.len(), 15);
        assert_eq!(
            (
                rows[0].round,
                rows[0].title.as_str(),
                rows[0].summary.as_str()
            ),
            (44, "阶段28", "第28次摘要")
        );
        assert!(rows[0].current);
        assert_eq!(rows.last().unwrap().round, 16);
        assert_eq!(rows.iter().filter(|row| row.current).count(), 1);
    }

    #[test]
    fn rejects_foreign_session_invalid_fields_and_unverified_answer() {
        let mut i = item();
        let mut wrong = record(Uuid::from_u128(99), 1, "plan");
        wrong.answer = "伪造".into();
        let mut malformed = record(i.conversation, 2, "plan");
        malformed.delivery.as_mut().unwrap()["stages"][0]["title"] = Value::Null;
        let mut mismatch = record(i.conversation, 3, "plan");
        mismatch.answer = "不匹配的正文".into();
        i.recent = vec![
            wrong,
            malformed,
            mismatch,
            record(i.conversation, 4, "discussion"),
        ];
        i.pair.completed_turns = 4;
        assert!(plans(&i).is_empty());
        i.recent.push(record(i.conversation, 5, "plan"));
        assert!(plans(&i).is_empty(), "轮次数不足时不得猜测");
    }

    #[test]
    fn current_requires_same_request_and_identical_current_plan() {
        let mut i = item();
        let row = record(i.conversation, 1, "plan");
        i.pair.completed_turns = 1;
        i.recent.push(row.clone());
        i.pair.last_id = Some(row.request);
        i.pair.last = Some(body("discussion", 1));
        assert!(!plans(&i)[0].current);
        i.pair.last = row.delivery.clone();
        assert!(plans(&i)[0].current);
        i.pair.last_id = Some(Uuid::from_u128(20));
        assert!(!plans(&i)[0].current);
        i.pair.last_id = Some(row.request);
        let offer = json!({"schema":"gg-project-dialogue-pair/1","offerId":Uuid::from_u128(3),
            "challenge":Uuid::from_u128(4),"peerId":Uuid::from_u128(5),"model":"m",
            "taskHash":"t","replySchemaHash":"r","expiresAtUnixMs":100});
        i.pair.pending = Some(
            serde_json::from_value(json!({"project":i.project,"conversation":i.conversation,
            "version":1,"offer":offer,"request":Uuid::from_u128(6),"call":Uuid::from_u128(7),
            "previous":null,"first":false,"answering":false,"included":false,"wire":null,
            "basis":null,"plan":null,"grant":Uuid::from_u128(8)}))
            .unwrap(),
        );
        assert!(!plans(&i)[0].current);
    }
}
