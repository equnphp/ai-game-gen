//! Android 签名与验签工单桥；Java 只排队，后台线程轮询最终回执。
use super::worker::HostPort;
use serde_json::Value;

pub(crate) struct AndroidHostPort;

impl HostPort for AndroidHostPort {
    fn submit(&self, method: &str, request: &Value) -> Result<String, String> {
        let payload = serde_json::to_string(request).map_err(|_| "HOST_REQUEST_INVALID")?;
        let raw = crate::android_entry::apk_export_host_submit(method, &payload)?;
        let reply: Value = serde_json::from_str(&raw).map_err(|_| "HOST_RESPONSE_INVALID")?;
        if let Some(error) = reply.get("error").and_then(Value::as_str) {
            return Err(error.to_owned());
        }
        let ticket = reply.get("ticket").and_then(Value::as_str).ok_or("HOST_RESPONSE_INVALID")?;
        uuid::Uuid::parse_str(ticket).map_err(|_| "HOST_RESPONSE_INVALID")?;
        Ok(ticket.to_owned())
    }

    fn poll(&self, ticket: &str) -> Result<Option<Value>, String> {
        uuid::Uuid::parse_str(ticket).map_err(|_| "HOST_TICKET_INVALID")?;
        let raw = crate::android_entry::apk_export_host_poll(ticket)?;
        let reply: Value = serde_json::from_str(&raw).map_err(|_| "HOST_RESPONSE_INVALID")?;
        match reply.get("status").and_then(Value::as_str) {
            Some("pending") => Ok(None),
            Some("done") => reply.get("reply").filter(|value| value.is_object())
                .cloned().map(Some).ok_or_else(|| "HOST_RESPONSE_INVALID".to_owned()),
            // 保留结构化失败供 worker 区分取消和未知效果；禁止直接写入公开回执。
            Some("failed") => {
                let mut result = reply;
                let object = result.as_object_mut().ok_or("HOST_RESPONSE_INVALID")?;
                object.insert("ok".into(), Value::Bool(false));
                Ok(Some(result))
            },
            _ => Err("HOST_RESPONSE_INVALID".to_owned()),
        }
    }
}
