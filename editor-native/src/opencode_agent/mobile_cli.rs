//! 手机中的官方 OpenCode 进程。只交接单次任务和公开正文，密钥始终留在 Android 宿主。
use crate::job_store::{Result, need};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

const FAILED: &str = "OPENCODE_MODEL_UNAVAILABLE";
const UNKNOWN: &str = "OPENCODE_TURN_NEEDS_CONFIRMATION";
pub(crate) const STOPPED: &str = "OPENCODE_STOPPED";

fn call(request: Value) -> Result<Value> {
    let raw = crate::android_entry::mobile_code(&request.to_string())?;
    crate::core_host::wire::parse(raw.as_bytes(), 131072).map_err(|_| UNKNOWN.into())
}

/// 只有内置对话协议的首个可见字段能进入预览。未闭合转义、其他字段、工具和推理均不投影。
fn preview(raw: &str) -> Option<String> {
    let text = raw
        .trim_start()
        .strip_prefix("```json")
        .unwrap_or(raw)
        .trim_start();
    let mut prefix = text.strip_prefix('{')?.trim_start();
    for (name, expected) in [("schema", "gg-project-dialogue-reply/1"), ("kind", "")] {
        prefix = prefix
            .strip_prefix(&format!("\"{name}\""))?
            .trim_start()
            .strip_prefix(':')?
            .trim_start()
            .strip_prefix('"')?;
        let (v, next) = prefix.split_once('"')?;
        if if expected.is_empty() {
            !matches!(v, "plan" | "discussion" | "clarification")
        } else {
            v != expected
        } {
            return None;
        }
        prefix = next.trim_start().strip_prefix(',')?.trim_start();
    }
    let value = prefix
        .strip_prefix("\"text\"")?
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let mut slash = false;
    let mut end = value.len();
    for (pos, c) in value.char_indices() {
        if slash {
            slash = false;
            continue;
        }
        if c == '\\' {
            slash = true;
            continue;
        }
        if c == '"' {
            end = pos;
            break;
        }
    }
    let decoded: String = serde_json::from_str(&format!("\"{}\"", &value[..end])).ok()?;
    crate::project_dialogue::pair::safe(&decoded).ok()?;
    (decoded.chars().count() <= 2048).then_some(decoded)
}

pub(crate) fn run(
    id: Uuid,
    prompt: &str,
    stop: impl Fn() -> bool,
    mut show: impl FnMut(&str),
) -> Result<Value> {
    need(
        !prompt.is_empty() && prompt.len() <= 28000 && !prompt.contains('\0'),
        FAILED,
    )?;
    if stop() {
        return Err(STOPPED.into());
    }
    let deadline = Instant::now() + Duration::from_secs(91);
    // 只有此处可以请求启动；轮询、取消、读回都不得重新提交。
    let start =
        call(json!({"op":"start","id":id,"prompt":prompt})).map_err(|_| UNKNOWN.to_string())?;
    need(
        start["state"] == "accepted" && start["id"] == json!(id),
        FAILED,
    )?;
    let mut sent = String::new();
    while Instant::now() < deadline {
        let stopping = stop();
        let r = call(json!({"op":if stopping{"stop"}else{"read"},"id":id}))
            .map_err(|_| UNKNOWN.to_string())?;
        need(r["id"] == json!(id), UNKNOWN)?;
        match r["state"].as_str() {
            Some("running") => {}
            Some("streaming") => {
                if let Some(body) = r["text"].as_str().and_then(preview)
                    && body.len() > sent.len()
                    && body.starts_with(&sent)
                {
                    show(&body);
                    sent = body;
                }
            }
            Some("succeeded") => {
                need(
                    r["providerId"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("msg_") && s.len() <= 256)
                        && r["inputTokens"]
                            .as_u64()
                            .is_some_and(|n| (1..=32768).contains(&n))
                        && r["outputTokens"]
                            .as_u64()
                            .is_some_and(|n| (1..=512).contains(&n))
                        && r["proposalJson"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty() && s.len() <= 16384),
                    UNKNOWN,
                )?;
                return Ok(r);
            }
            Some("stopped") if stopping => return Err(STOPPED.into()),
            Some("failed") => return Err(FAILED.into()),
            _ => return Err(UNKNOWN.into()),
        }
        std::thread::sleep(Duration::from_millis(115));
    }
    let _ = call(json!({"op":"stop","id":id}));
    Err(UNKNOWN.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn provisional_body_excludes_private_fields() {
        let s = r#"{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"静步"#;
        assert_eq!(super::preview(s).as_deref(), Some("静步"));
        assert_eq!(
            super::preview(&format!(r#"{s}","other":"omit""#)).as_deref(),
            Some("静步")
        );
        assert!(super::preview(&format!(r"{s}\u12")).is_none());
        assert!(super::preview(r#"{"reasoning":"omit"}"#).is_none());
    }
}
