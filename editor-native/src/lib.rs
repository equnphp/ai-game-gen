//! 桌面编辑器和独立原生示例共用同一工程根、ABI 会话和请求回执。
pub mod core_host;
pub mod opencode_archive;

use core_host::CoreHost;
use serde_json::{Value, json};
use std::{env, path::PathBuf};
use uuid::Uuid;

pub fn locations() -> Result<(PathBuf, PathBuf), String> {
    let executable = env::current_exe().map_err(|e| e.to_string())?;
    let directory = executable.parent().ok_or("无法定位程序目录")?;
    let resources = directory.join("native").join(core_host::TARGET);
    #[cfg(windows)]
    let data = env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    #[cfg(target_os = "linux")]
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    // 沿用已有桌面用户的工程根目录，切换窗口工具包时直接读取原工程。
    let projects = data
        .ok_or("无法定位用户数据目录")?
        .join("com.aimeta.gamegen.editor")
        .join("projects");
    std::fs::create_dir_all(&projects).map_err(|e| e.to_string())?;
    Ok((resources, projects))
}

pub fn request(
    host: &mut CoreHost,
    op: &str,
    project: Option<&str>,
    revision: Option<&str>,
    params: Value,
) -> Result<Value, String> {
    request_with_id(host, Uuid::new_v4(), op, project, revision, params)
}

// 对持久操作，调用方保留受理身份；断线后可用同一身份查回原回执。
pub fn request_with_id(
    host: &mut CoreHost,
    id: Uuid,
    op: &str,
    project: Option<&str>,
    revision: Option<&str>,
    params: Value,
) -> Result<Value, String> {
    let mut message =
        json!({"protocolVersion":"1.1","requestId":id.to_string(),"op":op,"params":params});
    if let Some(id) = project {
        message["projectId"] = json!(id);
    }
    if let Some(head) = revision {
        message["expectedRevision"] = json!(head);
    }
    // 慢任务只续等原字节和原请求号，避免重复提交编辑。
    let reply = loop {
        match host.request(&message) {
            Err(error) if error.starts_with("CORE_RESULT_PENDING (") => continue,
            other => break other?,
        }
    };
    if reply["ok"] != true {
        return Err(reply["error"]["code"]
            .as_str()
            .unwrap_or("CORE_ERROR")
            .to_owned());
    }
    Ok(reply["data"].clone())
}
