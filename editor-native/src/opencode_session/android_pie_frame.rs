//! Android OpenCode PIE worker 机器协议（gg-android-opencode-pie-worker/1）的二进制帧编解码。
//! 帧格式：u32 LE headerBytes、u32 LE payloadBytes、UTF-8 JSON 头、原字节载荷。
//! 本模块只负责帧边界与封闭 payload {kind,bytes,sha256} 校验；具体 $defs、回显、seq/epoch
//! 属于上层，此处不编造规则、不启用启动。多帧长流（stdin/stdout）不做 EOF 探测，
//! 截断与超限一律拒绝；所有长度先上限核对再分配。

use crate::{core_host::wire, job_store::digest};
use serde_json::Value;
use std::io::{Read, Write};

/// 机器协议名，供上层回显核对。
pub(super) const PROTOCOL: &str = "gg-android-opencode-pie-worker/1";
/// 合同上限包含端点。
const MAX_HEADER: usize = 32 * 1024;
const MAX_WORKER_BUNDLE: u64 = 32 * 1024 * 1024;
const MAX_SQLITE_IMAGE: u64 = super::super::android_image_store::MAX_IMAGE as u64;
const MAX_MESSAGE_PAGE: u64 = 2 * 1024 * 1024;

/// 一帧解码结果：头 JSON 与原字节载荷。
#[derive(Debug)]
pub struct Frame {
    pub header: Value,
    pub payload: Vec<u8>,
}

/// 从长流读取一帧：先核对再分配，头核完后、读载荷前核对形状与 bytes 一致。
pub(super) fn read_frame(input: &mut impl Read) -> Result<Frame, String> {
    let mut prefix = [0u8; 8];
    input
        .read_exact(&mut prefix)
        .map_err(|_| "帧前缀截断".to_string())?;
    let header_len = u64::from(u32::from_le_bytes(prefix[..4].try_into().unwrap()));
    let payload_len = u64::from(u32::from_le_bytes(prefix[4..].try_into().unwrap()));
    // 头长先上限核对，再分配头缓冲。
    if !(1..=MAX_HEADER as u64).contains(&header_len) {
        return Err(format!("头长 {header_len} 超出 1..32768"));
    }
    let mut raw_header = vec![0u8; header_len as usize];
    input
        .read_exact(&mut raw_header)
        .map_err(|_| "帧头截断".to_string())?;
    // 严格 JSON：拒绝重复键、BOM、尾随字节、超深、NUL。
    let header = wire::parse(&raw_header, MAX_HEADER).map_err(|fault| fault.0)?;
    // 读载荷之前：核对 payload 形状，且 bytes 与帧前缀相等。
    let (kind, bytes, sha256) = payload_shape(&header)?;
    if bytes != payload_len {
        return Err(format!("bytes {bytes} 与帧载荷长 {payload_len} 不一致"));
    }
    // kind 封闭界先核对，再分配载荷缓冲。
    kind_limit(kind, bytes)?;
    let mut payload = vec![0u8; bytes as usize];
    input
        .read_exact(&mut payload)
        .map_err(|_| "载荷截断".to_string())?;
    check_sha256(kind, sha256, &payload)?;
    Ok(Frame { header, payload })
}

/// 写出一帧。先核整个头和载荷，再分段写入，避免为大载荷分配第二份缓冲。
pub(super) fn write_frame(
    output: &mut impl Write,
    header: &Value,
    payload: &[u8],
) -> Result<(), String> {
    let (kind, bytes, sha256) = payload_shape(header)?;
    if bytes != payload.len() as u64 {
        return Err(format!(
            "bytes {bytes} 与实际载荷长 {} 不一致",
            payload.len()
        ));
    }
    kind_limit(kind, bytes)?;
    check_sha256(kind, sha256, payload)?;
    let raw_header = serde_json::to_vec(header).map_err(|error| error.to_string())?;
    if !(1..=MAX_HEADER).contains(&raw_header.len()) {
        return Err(format!("头长 {} 超出 1..32768", raw_header.len()));
    }
    wire::parse(&raw_header, MAX_HEADER).map_err(|fault| fault.0)?;
    let payload_len = u32::try_from(payload.len()).map_err(|_| "载荷长超出 u32".to_string())?;
    output
        .write_all(&(raw_header.len() as u32).to_le_bytes())
        .and_then(|_| output.write_all(&payload_len.to_le_bytes()))
        .and_then(|_| output.write_all(&raw_header))
        .and_then(|_| output.write_all(payload))
        .and_then(|_| output.flush())
        .map_err(|error| error.to_string())
}

/// 核对头部 payload 字段：封闭形状恰为 {kind,bytes,sha256}，kind 属封闭集合，
/// bytes 必须是实际无符号整数 token（字符串、浮点、负数一律拒绝）。
fn payload_shape(header: &Value) -> Result<(&str, u64, &Value), String> {
    let map = header
        .get("payload")
        .ok_or("缺少 payload 字段")?
        .as_object()
        .ok_or("payload 不是对象")?;
    if map.len() != 3
        || !map.contains_key("kind")
        || !map.contains_key("bytes")
        || !map.contains_key("sha256")
    {
        return Err("payload 形状越界".to_string());
    }
    let kind = map["kind"].as_str().ok_or("kind 不是字符串")?;
    if !matches!(
        kind,
        "none" | "worker_bundle" | "sqlite_image" | "message_page"
    ) {
        return Err("未知载荷类型".into());
    }
    let bytes = map["bytes"]
        .as_u64()
        .ok_or("bytes 必须是无符号整数 token")?;
    let sha256 = &map["sha256"];
    if kind == "none" {
        if !sha256.is_null() {
            return Err("空载荷摘要必须为 null".into());
        }
    } else if !sha256
        .as_str()
        .and_then(|value| value.strip_prefix("sha256:"))
        .is_some_and(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
    {
        return Err("无效的载荷 sha256".into());
    }
    Ok((kind, bytes, sha256))
}

/// kind 封闭字节界（none 必须 0，其余 1..上限），供分配前核对。
fn kind_limit(kind: &str, bytes: u64) -> Result<(), String> {
    let within = match kind {
        "none" => bytes == 0,
        "worker_bundle" => (1..=MAX_WORKER_BUNDLE).contains(&bytes),
        "sqlite_image" => (1..=MAX_SQLITE_IMAGE).contains(&bytes),
        "message_page" => (1..=MAX_MESSAGE_PAGE).contains(&bytes),
        _ => false,
    };
    if within {
        Ok(())
    } else {
        Err(format!("payload 长 {bytes} 越出 {kind} 界"))
    }
}

/// 非空载荷的 sha256 必须是 sha256: 前缀加 64 位小写十六进制且与原字节一致；
/// 与计算摘要直接比对即可同时保证格式；none 必须 null。
fn check_sha256(kind: &str, sha256: &Value, payload: &[u8]) -> Result<(), String> {
    if kind != "none" && sha256.as_str() != Some(digest(payload).as_str()) {
        return Err("sha256 与载荷原字节不一致".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    fn sha_of(payload: &[u8]) -> Value {
        json!(digest(payload))
    }

    fn header(kind: &str, bytes: u64, sha256: Value) -> Value {
        json!({"protocolVersion": PROTOCOL, "payload": {"kind": kind, "bytes": bytes, "sha256": sha256}})
    }

    fn encode(header: &Value, payload: &[u8]) -> Vec<u8> {
        let raw = serde_json::to_vec(header).unwrap();
        let mut frame = (raw.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&raw);
        frame.extend_from_slice(payload);
        frame
    }

    // 超限在消耗载荷前失败：worker_bundle 声明比上限多一字节，
    // 游标只应推进到头尾，载荷字节不被读取。
    #[test]
    fn over_limit_rejected_before_payload_read() {
        let payload = b"abc";
        assert!(kind_limit("worker_bundle", MAX_WORKER_BUNDLE).is_ok());
        let oversized = MAX_WORKER_BUNDLE + 1;
        let head = header("worker_bundle", oversized, sha_of(payload));
        let raw_head = serde_json::to_vec(&head).unwrap();
        let mut frame = (raw_head.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&(oversized as u32).to_le_bytes());
        frame.extend_from_slice(&raw_head);
        frame.extend_from_slice(payload);
        let mut input = Cursor::new(frame);
        assert!(read_frame(&mut input).unwrap_err().contains("越出"));
        assert_eq!(input.position() as usize, 8 + raw_head.len());
    }

    // 截断：载荷末字节缺失即拒绝。
    #[test]
    fn truncation_rejected() {
        let payload = b"hello";
        let mut frame = encode(
            &header("message_page", payload.len() as u64, sha_of(payload)),
            payload,
        );
        frame.pop();
        assert!(
            read_frame(&mut Cursor::new(frame))
                .unwrap_err()
                .contains("截断")
        );
    }

    // 串联帧：write_frame 拼接两帧后按序读回，不做 EOF 探测也能界定帧边界。
    #[test]
    fn concatenated_frames_roundtrip() {
        let first_payload = b"bundle";
        let second_payload = b"page";
        let mut stream = Vec::new();
        write_frame(
            &mut stream,
            &header(
                "worker_bundle",
                first_payload.len() as u64,
                sha_of(first_payload),
            ),
            first_payload,
        )
        .unwrap();
        write_frame(
            &mut stream,
            &header(
                "message_page",
                second_payload.len() as u64,
                sha_of(second_payload),
            ),
            second_payload,
        )
        .unwrap();
        let mut input = Cursor::new(stream);
        let first = read_frame(&mut input).unwrap();
        let second = read_frame(&mut input).unwrap();
        assert_eq!(first.payload, first_payload);
        assert_eq!(second.payload, second_payload);
    }

    // 哈希篡改：摘要末位改一字即与原字节不符，拒绝。
    #[test]
    fn tampered_sha256_rejected() {
        let payload = b"image";
        let mut text = digest(payload);
        text.replace_range(
            text.len() - 1..,
            if text.ends_with('a') { "b" } else { "a" },
        );
        let frame = encode(
            &header("sqlite_image", payload.len() as u64, json!(text)),
            payload,
        );
        assert!(
            read_frame(&mut Cursor::new(frame))
                .unwrap_err()
                .contains("sha256")
        );
    }

    // bytes 必须实际无符号整数 token：字符串形式在形状核对即拒绝。
    #[test]
    fn bytes_must_be_unsigned_integer_token() {
        let payload = b"x";
        let head =
            json!({"payload": {"kind": "message_page", "bytes": "1", "sha256": sha_of(payload)}});
        let mut frame = encode(&head, payload);
        // 修前缀里的 payloadBytes 为 1，确保失败发生在形状核对而非帧长核对。
        let raw_head = serde_json::to_vec(&head).unwrap();
        frame[..4].copy_from_slice(&(raw_head.len() as u32).to_le_bytes());
        assert!(
            read_frame(&mut Cursor::new(frame))
                .unwrap_err()
                .contains("无符号整数")
        );
    }
}
