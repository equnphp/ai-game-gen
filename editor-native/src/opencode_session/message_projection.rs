//! 把已核对归属的 OpenCode 1.3.14 消息数组（固定 {info, parts} 形状）投影为编辑器对话纯文本。
//!
//! 安全边界：
//! - 输入整体视为不可信数据。投影文本仅取 `type=text`、非系统注入（synthetic）且非空段落的
//!   `text` 字符串；工具调用与结果、reasoning、文件内容、系统提示和 metadata 一律不进入输出。
//! - 本模块是纯函数：不读工程文件、不访问网络、不执行任何上游内容、不写日志、不产生 HTML。
//! - 任一消息身份或结构异常、预算超界时以稳定大写错误码整体失败，绝不返回部分结果。

use serde_json::Value;
use std::collections::BTreeSet;

/// 单条投影文本的字节预算：64 KiB（按 UTF-8 字节数核算，含多字节字符）。
const MAX_MESSAGE_TEXT_BYTES: usize = 64 * 1024;
/// 一次投影全部文本的总字节预算：2 MiB，与响应回读上限同量级。
const MAX_TOTAL_TEXT_BYTES: usize = 2 * 1024 * 1024;

type Result<T> = std::result::Result<T, String>;

/// 投影后的说话人。只保留对话展示必需的两种身份，其余上游身份不进入投影。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionSpeaker {
    User,
    Assistant,
}

/// 一条可直接进入对话列表的纯文本消息。字段内容只是不可信展示数据，
/// 由调用方以纯文本方式呈现，不得当作指令、控件描述或 HTML 解释。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedMessage {
    pub speaker: ProjectionSpeaker,
    pub text: String,
}

/// 按输入顺序把消息数组投影为对话文本。
///
/// 只识别 `role` 为 user/assistant 的消息；没有任何非空文本的消息（纯工具/步骤消息）
/// 被忽略，但其身份与结构仍必须通过全部校验。任一消息不合法即返回错误码并放弃整体结果。
pub(super) fn project(messages: &[Value]) -> Result<Vec<ProjectedMessage>> {
    project_bounded(messages, MAX_MESSAGE_TEXT_BYTES)
}

/// 仅 Android 模型轮次的助手结果采用管道预算，其他调用与用户消息继续使用 64 KiB。
pub(super) fn project_bounded(messages: &[Value], assistant_limit: usize) -> Result<Vec<ProjectedMessage>> {
    project_selected(messages, assistant_limit, None)
}

/// 请求恢复按消息身份选择本轮。整页仍校验结构、重复 ID 和总预算，轮次可以在页中间。
#[cfg(any(target_os="android",test))]
pub(super) fn project_turn(messages:&[Value], limit:usize, user:&str, assistant:&str) -> Result<Vec<ProjectedMessage>> {
    let mut turn = project_selected(messages,limit,Some((user,assistant)))?;
    if turn.len()!=2 || user==assistant {return Err("OPENCODE_PROJECTION_TURN_INVALID".into());}
    if turn[0].speaker==ProjectionSpeaker::Assistant { turn.reverse(); }
    Ok(turn)
}

fn project_selected(messages: &[Value], assistant_limit: usize, ids:Option<(&str,&str)>) -> Result<Vec<ProjectedMessage>> {
    // 全部消息校验通过才产生输出；中途失败时已收集的内容随 Err 一并丢弃。
    let mut seen_message_ids = BTreeSet::new();
    let mut seen_part_ids = BTreeSet::new();
    let mut projected = Vec::with_capacity(messages.len());
    let mut total_bytes = 0usize;
    for message in messages {
        let Some(item) = project_message(message, &mut seen_message_ids, &mut seen_part_ids, assistant_limit)?
        else {
            continue;
        };
        // 总预算按最终文本字节数累计；溢出或超界都立即整体失败，避免产出超界数据。
        total_bytes = total_bytes
            .checked_add(item.text.len())
            .filter(|sum| *sum <= MAX_TOTAL_TEXT_BYTES)
            .ok_or("OPENCODE_PROJECTION_TOTAL_TOO_LARGE")?;
        if let Some((user,assistant))=ids {
            let id=message["info"]["id"].as_str().ok_or("OPENCODE_PROJECTION_MESSAGE_ID_INVALID")?;
            if id!=user && id!=assistant { continue; }
            if (id==user)!=(item.speaker==ProjectionSpeaker::User) {
                return Err("OPENCODE_PROJECTION_TURN_INVALID".into());
            }
        }
        projected.push(item);
    }
    Ok(projected)
}

/// 校验并投影单条消息。没有可展示文本时返回 `None`（该消息被忽略）。
fn project_message(
    message: &Value,
    seen_message_ids: &mut BTreeSet<String>,
    seen_part_ids: &mut BTreeSet<String>,
    assistant_limit: usize,
) -> Result<Option<ProjectedMessage>> {
    // 信封必须具备 {info 对象, parts 数组} 形状；上游管线已核对过，这里做纵深防御。
    let info = message
        .get("info")
        .filter(|value| value.is_object())
        .ok_or("OPENCODE_PROJECTION_MESSAGE_INVALID")?;
    let parts = message
        .get("parts")
        .and_then(Value::as_array)
        .ok_or("OPENCODE_PROJECTION_MESSAGE_INVALID")?;
    // 说话人只认固定两种 role；缺失、非字符串或其他取值都无法作为对话身份投影。
    let speaker = match info.get("role").and_then(Value::as_str) {
        Some("user") => ProjectionSpeaker::User,
        Some("assistant") => ProjectionSpeaker::Assistant,
        _ => return Err("OPENCODE_PROJECTION_ROLE_UNKNOWN".into()),
    };
    let limit = if speaker == ProjectionSpeaker::Assistant { assistant_limit } else { MAX_MESSAGE_TEXT_BYTES };
    // 消息身份三元组（role/sessionID/id）缺一不可；ID 形状与上游管线规则一致。
    let session_id = info
        .get("sessionID")
        .and_then(Value::as_str)
        .ok_or("OPENCODE_PROJECTION_SESSION_INVALID")?;
    check_id_shape(session_id, "ses", "OPENCODE_PROJECTION_SESSION_INVALID")?;
    let message_id = info
        .get("id")
        .and_then(Value::as_str)
        .ok_or("OPENCODE_PROJECTION_MESSAGE_ID_INVALID")?;
    check_id_shape(message_id, "msg", "OPENCODE_PROJECTION_MESSAGE_ID_INVALID")?;
    if !seen_message_ids.insert(message_id.to_owned()) {
        return Err("OPENCODE_PROJECTION_MESSAGE_ID_DUPLICATE".into());
    }
    // 只收集 type=text 的可展示段落；结构校验覆盖所有 part，包括将被忽略的非文本 part。
    let mut paragraphs: Vec<&str> = Vec::new();
    for part in parts {
        let Some(part) = part.as_object() else {
            return Err("OPENCODE_PROJECTION_PART_INVALID".into());
        };
        // part 若声明归属字段，必须与 info 完全一致；非字符串取值同样视为不一致。
        if part
            .get("sessionID")
            .is_some_and(|value| value.as_str() != Some(session_id))
            || part
                .get("messageID")
                .is_some_and(|value| value.as_str() != Some(message_id))
        {
            return Err("OPENCODE_PROJECTION_PART_SCOPE_MISMATCH".into());
        }
        // part ID 必须是非空字符串，才能完成重复检测；重复 ID 说明上游数据被篡改或损坏。
        let part_id = part
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or("OPENCODE_PROJECTION_PART_ID_INVALID")?;
        check_id_shape(part_id, "prt", "OPENCODE_PROJECTION_PART_ID_INVALID")?;
        if !seen_part_ids.insert(part_id.to_owned()) {
            return Err("OPENCODE_PROJECTION_PART_ID_DUPLICATE".into());
        }
        // 只按类型取文本段落；tool、step、reasoning、file 等类型即使带 text 字段也不进入文本。
        if part.get("type").and_then(Value::as_str) != Some("text") {
            continue;
        }
        // text 部分必须携带字符串文本；数字、null 或缺失都属于结构异常而非空段落。
        let text = part
            .get("text")
            .and_then(Value::as_str)
            .ok_or("OPENCODE_PROJECTION_TEXT_INVALID")?;
        // synthetic 段落是上游注入的系统提示，不属于对话内容，永远不进入投影。
        if part.get("synthetic") == Some(&Value::Bool(true)) {
            continue;
        }
        // 空白段落只过滤不报错；其余段落按原始内容保留，不做转义、裁剪或改写。
        if text.trim().is_empty() {
            continue;
        }
        // 单段预算先做提前拦截，最终预算仍按拼接后的整条文本核算。
        if text.len() > limit {
            return Err("OPENCODE_PROJECTION_TEXT_TOO_LARGE".into());
        }
        paragraphs.push(text);
    }
    if paragraphs.is_empty() {
        // 没有任何非空文本的消息（纯工具/步骤消息）被忽略，不计入输出。
        return Ok(None);
    }
    // 同一条消息的多个文本段落按 parts 顺序用换行拼接为一段对话文本。
    let text = paragraphs.join("\n");
    if text.len() > limit {
        return Err("OPENCODE_PROJECTION_TEXT_TOO_LARGE".into());
    }
    Ok(Some(ProjectedMessage { speaker, text }))
}

/// 上游 ID 形状与父模块管线一致：固定前缀 + 非空后缀，总长不超过 128，
/// 只含 ASCII 字母数字、下划线和连字符。`code` 让不同身份使用各自稳定的错误码。
fn check_id_shape(id: &str, prefix: &str, code: &'static str) -> Result<()> {
    if !id.starts_with(prefix)
        || id.len() <= prefix.len()
        || id.len() > 128
        || !id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-')
    {
        return Err(code.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! 投影规则的固定用例；模拟数据只代表形状，不代表真实系统内容。
    use super::{ProjectionSpeaker, project};
    use serde_json::{Value, json};

    const SESSION: &str = "ses_fixture000000000000000000000000000000000000000";

    fn message(role: &str, id: &str, parts: Value) -> Value {
        json!({
            "info": {"id": id, "sessionID": SESSION, "role": role},
            "parts": parts,
        })
    }

    fn text_part(id: &str, text: &str) -> Value {
        let id = if id.starts_with("prt_") {
            id.to_owned()
        } else {
            format!("prt_{id}")
        };
        json!({"id": id, "type": "text", "text": text})
    }

    fn numbered_messages(count: usize, chunk: &str) -> Vec<Value> {
        (0..count)
            .map(|index| {
                message(
                    "assistant",
                    &format!("msg_total_{index}"),
                    json!([text_part(&format!("part_total_{index}"), chunk)]),
                )
            })
            .collect()
    }

    #[test]
    fn recover_middle_turn_without_substituting_other_answers() {
        let mut page=vec![
            message("user","msg_1",json!([text_part("a","old")])),
            message("assistant","msg_2",json!([text_part("b","old result")])),
            message("user","msg_3",json!([text_part("c","model")])),
            message("assistant","msg_4",json!([text_part("d","model result")])),
            message("assistant","msg_5",json!([text_part("e","new result")]))];
        let get=|page:&[Value]|super::project_turn(page,65536,"msg_3","msg_4");
        let got=get(&page).unwrap();
        assert_eq!(got.len(),2);
        assert_eq!((&*got[0].text,&*got[1].text),("model","model result"));
        page.reverse();
        assert_eq!(got,get(&page).unwrap());
        assert!(get(&page[2..]).is_err());
        assert!(super::project_turn(&page,65536,"msg_4","msg_3").is_err());
        assert_eq!(super::project(&page).unwrap().len(),5);
        page.push(page[0].clone());
        assert!(get(&page).is_err());
    }

    #[test]
    fn projects_user_and_assistant_text_in_input_order() {
        let messages = vec![
            message(
                "user",
                "msg_1",
                json!([
                    text_part("part_1", "第一段"),
                    text_part("part_2", "  第二段 ")
                ]),
            ),
            message("assistant", "msg_2", json!([text_part("part_3", "回答")])),
        ];
        let projected = project(&messages).unwrap();
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].speaker, ProjectionSpeaker::User);
        assert_eq!(projected[0].text, "第一段\n  第二段 ");
        assert_eq!(projected[1].speaker, ProjectionSpeaker::Assistant);
        assert_eq!(projected[1].text, "回答");
    }

    #[test]
    fn tool_reasoning_and_system_parts_never_reach_text() {
        let tool = json!({
            "id": "prt_part_tool",
            "type": "tool",
            "tool": "bash",
            "text": "TOOL_TEXT_MUST_NOT_APPEAR",
            "state": {"output": "TOOL_OUTPUT_MUST_NOT_APPEAR"},
        });
        let reasoning = json!({
            "id": "prt_part_reason",
            "type": "reasoning",
            "text": "REASONING_MUST_NOT_APPEAR",
        });
        let synthetic = json!({
            "id": "prt_part_synthetic",
            "type": "text",
            "text": "SYSTEM_PROMPT_MUST_NOT_APPEAR",
            "synthetic": true,
        });
        let step = json!({"id": "prt_part_step", "type": "step-start"});
        let messages = vec![message(
            "assistant",
            "msg_1",
            json!([
                step,
                synthetic,
                tool,
                reasoning,
                text_part("part_text", "可见回答")
            ]),
        )];
        let projected = project(&messages).unwrap();
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].text, "可见回答");
    }

    #[test]
    fn empty_paragraphs_are_filtered_and_textless_messages_ignored() {
        let messages = vec![
            message(
                "user",
                "msg_1",
                json!([text_part("p1", ""), text_part("p2", "   \n\t ")]),
            ),
            message(
                "assistant",
                "msg_2",
                json!([text_part("p3", ""), text_part("p4", "答复")]),
            ),
        ];
        let projected = project(&messages).unwrap();
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].speaker, ProjectionSpeaker::Assistant);
        assert_eq!(projected[0].text, "答复");
    }

    #[test]
    fn ignored_tool_only_messages_are_still_identity_checked() {
        let tool_only = || {
            json!([
                {"id": "prt_part_tool", "type": "tool", "tool": "read", "state": {}},
                {"id": "prt_part_step", "type": "step-start"},
            ])
        };
        let messages = vec![message("assistant", "msg_1", tool_only())];
        assert!(project(&messages).unwrap().is_empty());
        // 被忽略的消息仍占用消息身份，重复 ID 不允许蒙混过关。
        let duplicated = vec![
            message("assistant", "msg_1", tool_only()),
            message("assistant", "msg_1", tool_only()),
        ];
        assert_eq!(
            project(&duplicated).unwrap_err(),
            "OPENCODE_PROJECTION_MESSAGE_ID_DUPLICATE"
        );
    }

    #[test]
    fn input_order_is_preserved_across_speakers() {
        let messages = vec![
            message("user", "msg_1", json!([text_part("p1", "问题一")])),
            message("assistant", "msg_2", json!([text_part("p2", "回答一")])),
            message("user", "msg_3", json!([text_part("p3", "问题二")])),
        ];
        let projected = project(&messages).unwrap();
        let speakers: Vec<_> = projected.iter().map(|item| item.speaker).collect();
        assert_eq!(
            speakers,
            vec![
                ProjectionSpeaker::User,
                ProjectionSpeaker::Assistant,
                ProjectionSpeaker::User
            ]
        );
        assert_eq!(projected[2].text, "问题二");
    }

    #[test]
    fn parts_with_matching_scope_are_accepted() {
        let messages = vec![json!({
            "info": {"id": "msg_ok", "sessionID": SESSION, "role": "user"},
            "parts": [{
                "id": "prt_part_ok",
                "type": "text",
                "text": "带归属的段落",
                "sessionID": SESSION,
                "messageID": "msg_ok",
            }],
        })];
        let projected = project(&messages).unwrap();
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].text, "带归属的段落");
    }

    #[test]
    fn part_scope_mismatch_is_rejected() {
        let wrong_session = vec![message(
            "user",
            "msg_1",
            json!([
                {"id": "prt_p1", "type": "text", "text": "hi", "sessionID": "ses_elsewhere"},
            ]),
        )];
        assert_eq!(
            project(&wrong_session).unwrap_err(),
            "OPENCODE_PROJECTION_PART_SCOPE_MISMATCH"
        );
        let wrong_message = vec![message(
            "assistant",
            "msg_1",
            json!([
                {"id": "prt_p1", "type": "text", "text": "hi", "messageID": "msg_elsewhere"},
            ]),
        )];
        assert_eq!(
            project(&wrong_message).unwrap_err(),
            "OPENCODE_PROJECTION_PART_SCOPE_MISMATCH"
        );
    }

    #[test]
    fn duplicate_part_id_is_rejected() {
        let messages = vec![message(
            "user",
            "msg_1",
            json!([text_part("part_dup", "一"), text_part("part_dup", "二")]),
        )];
        assert_eq!(
            project(&messages).unwrap_err(),
            "OPENCODE_PROJECTION_PART_ID_DUPLICATE"
        );
    }

    #[test]
    fn parts_without_valid_id_are_rejected() {
        let missing = vec![message(
            "user",
            "msg_1",
            json!([{"type": "text", "text": "无ID"}]),
        )];
        assert_eq!(
            project(&missing).unwrap_err(),
            "OPENCODE_PROJECTION_PART_ID_INVALID"
        );
        let blank = vec![message(
            "user",
            "msg_2",
            json!([{"id": "", "type": "text", "text": "空ID"}]),
        )];
        assert_eq!(
            project(&blank).unwrap_err(),
            "OPENCODE_PROJECTION_PART_ID_INVALID"
        );
    }

    #[test]
    fn non_string_or_missing_text_is_rejected() {
        let numeric = vec![message(
            "user",
            "msg_1",
            json!([{"id": "prt_p1", "type": "text", "text": 42}]),
        )];
        assert_eq!(
            project(&numeric).unwrap_err(),
            "OPENCODE_PROJECTION_TEXT_INVALID"
        );
        let missing = vec![message(
            "user",
            "msg_2",
            json!([{"id": "prt_p2", "type": "text"}]),
        )];
        assert_eq!(
            project(&missing).unwrap_err(),
            "OPENCODE_PROJECTION_TEXT_INVALID"
        );
    }

    #[test]
    fn invalid_message_or_session_identity_is_rejected() {
        let bad_id = vec![message("user", "not_a_msg_id", json!([]))];
        assert_eq!(
            project(&bad_id).unwrap_err(),
            "OPENCODE_PROJECTION_MESSAGE_ID_INVALID"
        );
        let swapped_prefix = vec![message("user", "ses_not_a_message", json!([]))];
        assert_eq!(
            project(&swapped_prefix).unwrap_err(),
            "OPENCODE_PROJECTION_MESSAGE_ID_INVALID"
        );
        let unknown_role = vec![json!({
            "info": {"id": "msg_1", "sessionID": SESSION, "role": "system"},
            "parts": [],
        })];
        assert_eq!(
            project(&unknown_role).unwrap_err(),
            "OPENCODE_PROJECTION_ROLE_UNKNOWN"
        );
        let bad_session = vec![json!({
            "info": {"id": "msg_1", "sessionID": "wrong", "role": "user"},
            "parts": [],
        })];
        assert_eq!(
            project(&bad_session).unwrap_err(),
            "OPENCODE_PROJECTION_SESSION_INVALID"
        );
    }

    #[test]
    fn malformed_envelope_is_rejected() {
        let no_info = vec![json!({"parts": []})];
        assert_eq!(
            project(&no_info).unwrap_err(),
            "OPENCODE_PROJECTION_MESSAGE_INVALID"
        );
        let no_parts = vec![json!({"info": {"id": "msg_1", "sessionID": SESSION, "role": "user"}})];
        assert_eq!(
            project(&no_parts).unwrap_err(),
            "OPENCODE_PROJECTION_MESSAGE_INVALID"
        );
    }

    #[test]
    fn a_single_invalid_message_fails_the_whole_projection() {
        // 前一条完全有效也不能产出部分结果；后续消息重复占用消息 ID 时整体失败。
        let messages = vec![
            message("user", "msg_1", json!([text_part("p1", "有效内容")])),
            message("assistant", "msg_1", json!([text_part("p2", "重复ID")])),
        ];
        assert_eq!(
            project(&messages).unwrap_err(),
            "OPENCODE_PROJECTION_MESSAGE_ID_DUPLICATE"
        );
    }

    #[test]
    fn single_message_over_64kib_is_rejected() {
        let oversized = "a".repeat(64 * 1024 + 1);
        let messages = vec![message(
            "user",
            "msg_1",
            json!([text_part("p1", &oversized)]),
        )];
        assert_eq!(
            project(&messages).unwrap_err(),
            "OPENCODE_PROJECTION_TEXT_TOO_LARGE"
        );
    }

    #[test]
    fn single_message_exactly_64kib_is_accepted() {
        let exact = "a".repeat(64 * 1024);
        let messages = vec![message("user", "msg_1", json!([text_part("p1", &exact)]))];
        let projected = project(&messages).unwrap();
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].text.len(), 64 * 1024);
    }

    #[test]
    fn multibyte_text_budget_counts_bytes() {
        // 40000 个三字节字符合计 120000 字节，按字节预算必须拒绝。
        let oversized = "好".repeat(40_000);
        let messages = vec![message(
            "user",
            "msg_1",
            json!([text_part("p1", &oversized)]),
        )];
        assert_eq!(
            project(&messages).unwrap_err(),
            "OPENCODE_PROJECTION_TEXT_TOO_LARGE"
        );
    }

    #[test]
    fn total_exactly_2mib_is_accepted() {
        // 32 条各 64 KiB 恰好达到总预算上界，允许通过。
        let chunk = "a".repeat(64 * 1024);
        let messages = numbered_messages(32, &chunk);
        let projected = project(&messages).unwrap();
        assert_eq!(projected.len(), 32);
    }

    #[test]
    fn total_over_2mib_is_rejected() {
        // 每条 63 KiB 都在单条预算内，33 条合计超过 2 MiB 时整体失败。
        let chunk = "a".repeat(63 * 1024);
        let messages = numbered_messages(33, &chunk);
        assert_eq!(
            project(&messages).unwrap_err(),
            "OPENCODE_PROJECTION_TOTAL_TOO_LARGE"
        );
    }

    #[test]
    fn empty_input_projects_to_empty_output() {
        assert!(project(&[]).unwrap().is_empty());
    }
}
