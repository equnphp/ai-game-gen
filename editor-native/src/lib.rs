//! 桌面和 Android 共用原生编辑器、工程会话和请求回执。
extern crate self as gamegen_editor_native;

#[cfg(target_os = "android")]
mod android_entry;
#[cfg(target_os = "android")]
mod android_fonts;
#[cfg(any(target_os = "android", all(test, target_os = "linux")))]
mod project_dialogue;
#[cfg(target_os = "android")]
mod android_signing_panel;
mod design;
mod editor_text;
mod evidence_panel;
mod icons;
// 造型编译器与配对入口共用同一份纯数据协议，不依赖手机视口。
pub mod asset3d;
mod asset_catalog;
mod asset_library;
mod asset_panel;
mod author_transaction;
mod apk_panel;
mod chat_panel;
mod component_panel;
mod export_panel;
mod graph_catalog;
mod graph_panel;
mod imports_panel;
mod map_adoption;
mod map_copy;
mod map_draft_store;
mod map_preview;
// 普通地图按角色体型计算通行；已发布的 RPG、独立探索仍保留各自的路线规则。
pub mod motion;
// 跨视角的玩法规则独立于界面；只执行固定版本的类型化输入。
pub mod gameplay;
pub mod motion_snapshot;
mod sky_cycle;
mod weather;
#[cfg(target_os="android")]
mod weather_output;
#[cfg(target_os="android")]
mod weather_synth;
#[cfg(target_os="android")]
mod weather_acoustics;
#[cfg(target_os="android")]
mod weather_sound;
#[cfg(any(target_os="android",test))]
mod weather_profile;
#[cfg(target_os="android")]
mod weather_panel;
#[cfg(any(target_os="android",test))]
mod weather_paint;
#[cfg(any(target_os="android",test))]
mod weather_copy;
#[cfg(any(target_os="android",test))]
mod light_field;
pub mod navigation;
mod map_workspace;
mod png;
mod project;
mod scene_panel;
mod shell;
mod state_panel;
mod templates_panel;
mod text_map;
mod tuning_panel;
mod versions;
mod viewport;
mod viewport_protocol;
#[cfg(target_os="android")]
mod adventure_copy;
#[cfg(target_os="android")]
mod adventure_editor;
mod window;
mod workflow_panel;
mod capture_panel;
mod clip_panel;
mod publish_panel;
#[cfg(not(target_os = "android"))]
pub use window::run as run_window;
pub mod core_host;
// APK 游戏包的进程内组装绑定；模块文件核验与装载由集成方经 core_host::native_module 完成。
mod apk_export;
// 作业库存储层：SQLite 包装与 journal，路线中立且各平台编译。
mod job_store;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_export;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_install;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_output;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_panel;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_process;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_receipt;
#[cfg(all(windows, target_arch = "x86_64"))]
mod h5_save;
pub mod agent_profile;
pub mod opencode_agent;
pub mod opencode_archive;
#[cfg(all(windows, target_arch = "x86_64"))]
pub mod opencode_install;
pub mod opencode_session;
#[cfg(target_os="android")]
mod range_objects;
#[cfg(target_os="android")]
mod range_adoption;
#[cfg(all(target_os="android",gg_android_fps))]
mod actor_sources;
#[cfg(all(test,gg_android_fps,target_os="android"))]
mod actor_adoption_tests;

use core_host::CoreHost;
use serde_json::{Value, json};
use std::path::PathBuf;
use uuid::Uuid;

#[cfg(target_os = "android")]
pub use android_entry::locations;

#[cfg(not(target_os = "android"))]
pub fn locations() -> Result<(PathBuf, PathBuf), String> {
    use std::env;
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
