//! Android APK 导出入口与只读预检。Core 线程只负责固定快照；
//! 登记作业、固定安装代次与七个阶段都在独立线程执行，窗口线程按事件显示进度。
//! 阶段事实以作业库为准；进程退出后未完成的阶段须由调用方按原请求重新排队。
use super::{
    host_android::AndroidHostPort,
    installation_android::AndroidInstallation,
    jobs::{ApkJobs, PROFILE, STAGES, SourceBinding},
    worker::{ExportDocument, HostPort, Worker},
};
use crate::{android_entry, core_host::CoreHost};
use gamegen_editor_native::request_with_id;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, mpsc::Sender},
};
use uuid::Uuid;

use super::view::{Event, Facts, Signing};

type Result<T> = std::result::Result<T, String>;

const LABEL: &str = "GameGen Android APK export";
static HOST_INSTANCE: OnceLock<Uuid> = OnceLock::new();
static SESSION: OnceLock<Uuid> = OnceLock::new();
static CORE_INSTANCE: OnceLock<Uuid> = OnceLock::new();

/// 进程内稳定的主机、会话与 Core 实例标识；重启后生成新的标识。
fn instance(cell: &'static OnceLock<Uuid>) -> String {
    cell.get_or_init(Uuid::new_v4).to_string()
}

fn signing() -> Signing {
    // Java 在独立执行器查询身份；pending 时短暂等待同一查询，不重复发起创建。
    for _ in 0..50 {
        let Ok(raw) = android_entry::signing_identity_status_blocking() else {
            return Signing::Error("ANDROID_SIGNING_UNAVAILABLE".into());
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return Signing::Error("ANDROID_SIGNING_UNAVAILABLE".into());
        };
        match value["status"].as_str() {
            Some("absent") => return Signing::Absent,
            Some("pending") => std::thread::sleep(std::time::Duration::from_millis(100)),
            Some("ready") => {
                return match value["certificateSha256"].as_str() {
                    Some(fingerprint) => Signing::Ready(fingerprint.to_owned()),
                    None => Signing::Error("ANDROID_SIGNING_UNAVAILABLE".into()),
                };
            }
            Some("error") => {
                return Signing::Error(
                    value["code"].as_str().unwrap_or("ANDROID_SIGNING_UNAVAILABLE").to_owned(),
                );
            }
            _ => return Signing::Error("ANDROID_SIGNING_UNAVAILABLE".into()),
        }
    }
    Signing::Pending
}

/// 发布页只读预检：读取 APK 目标文档、签名身份，并尝试固定安装代次。失败只给出错误码。
pub(crate) fn collect_facts(host: &mut CoreHost, project: &str, documents: &[Value]) -> Facts {
    let mut facts = Facts::default();
    for row in documents.iter().filter(|row| row["kind"] == "project.export") {
        let Some(id) = row["id"].as_str() else { continue };
        let Ok(doc) = request_with_id(
            host,
            Uuid::new_v4(),
            "document.read",
            Some(project),
            None,
            json!({"documentId": id}),
        ) else {
            continue;
        };
        if doc["body"]["target"] == "apk" {
            if let (Some(id), Some(version)) = (doc["documentId"].as_str(), doc["versionId"].as_str()) {
                facts.target = Some((id.to_owned(), version.to_owned(), doc["body"].clone()));
            }
            break;
        }
    }
    facts.signing = signing();
    facts.installation = Some(AndroidInstallation::stage().map(|staged| staged.generation().to_owned()));
    facts
}

/// 签名适配只接受 no_backup 或缓存目录下的私有路径；作业槽放 no_backup，避免系统清理缓存时丢失对账实物。
fn slot_root(projects_root: &Path) -> Result<PathBuf> {
    let data = projects_root
        .parent()
        .and_then(Path::parent)
        .ok_or("APK_SLOT_UNAVAILABLE")?;
    let root = data.join("no_backup").join("apk-slots");
    std::fs::create_dir_all(&root).map_err(|_| "APK_SLOT_UNAVAILABLE".to_owned())?;
    std::fs::canonicalize(&root).map_err(|_| "APK_SLOT_UNAVAILABLE".to_owned())
}

/// 在 Core 线程调用：以当前修订固定 game_export 快照后立即返回，后台线程完成登记与全部阶段。
/// 调用方须保证工程可写、编辑已保存，且 export 来自同一修订的 document.read。
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    host: &mut CoreHost,
    projects_root: &Path,
    project: &str,
    branch: &str,
    directory: &str,
    head: &str,
    export: ExportDocument,
    events: Sender<Event>,
) -> Result<()> {
    let root = std::path::absolute(projects_root).map_err(|_| "PROJECT_ROOT_INVALID")?;
    let project_root = std::fs::canonicalize(root.join(directory))
        .map_err(|_| "PROJECT_ROOT_INVALID".to_owned())?;
    let slots = slot_root(&root)?;
    // 固定快照的请求号同时是作业的保留请求号：重启后按它查回原回执，不重复固定。
    let capture = Uuid::new_v4();
    let reply = request_with_id(
        host,
        capture,
        "snapshot.capture",
        Some(project),
        Some(head),
        json!({"purpose":"game_export","label":LABEL}),
    )?;
    let field = |key: &str| {
        reply[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| "SNAPSHOT_VALIDATION_FAILED".to_owned())
    };
    let snapshot = json!({
        "projectId": field("projectId")?, "branchId": field("branchId")?,
        "snapshotId": field("snapshotId")?, "headRevision": field("headRevision")?,
        "manifestHash": field("manifestHash")?, "schemaCatalogHash": field("schemaCatalogHash")?,
    });
    if snapshot["projectId"] != project || snapshot["branchId"] != branch || snapshot["headRevision"] != head {
        return Err("EXPORT_VIEW_STALE".into());
    }
    let consumer = field("consumerId")?;
    // 快照租约已建立：此后任何一步失败都要释放它，不留下无人持有的 consumer。
    let started = (|| -> Result<()> {
    let sibling = host.sibling(&root)?;
    let source = SourceBinding {
        project_id: project.into(),
        branch_id: branch.into(),
        directory: directory.into(),
        host_instance_id: instance(&HOST_INSTANCE),
        session_id: instance(&SESSION),
        core_instance_id: instance(&CORE_INSTANCE),
    };
    let claim = Uuid::new_v4();
    // 线程持有自己的一份 consumer；启动失败时原值仍可用于释放。
    let owned = consumer.clone();
    std::thread::Builder::new()
        .name("apk-export".into())
        .spawn(move || {
            run(sibling, root, source, snapshot, owned, capture, claim, export, slots, project_root, events)
        })
        .map_err(|_| "APK_EXPORT_THREAD_UNAVAILABLE".to_owned())?;
    Ok(())
    })();
    if let Err(code) = started {
        let release = Uuid::new_v4();
        let _ = request_with_id(host, release, "snapshot.release", Some(project), None, json!({"consumerId": consumer}));
        return Err(code);
    }
    Ok(())
}

/// 后台线程主体：固定安装代次、登记作业，然后逐阶段推进；任何失败都如实回传。
#[allow(clippy::too_many_arguments)]
fn run(
    host: CoreHost,
    root: PathBuf,
    source: SourceBinding,
    snapshot: Value,
    consumer: String,
    capture: Uuid,
    claim: Uuid,
    export: ExportDocument,
    slots: PathBuf,
    project_root: PathBuf,
    events: Sender<Event>,
) {
    let mut job = None;
    let registered = (|| -> Result<(String, Arc<dyn super::worker::Installation>, ApkJobs)> {
        let staged = AndroidInstallation::stage()?;
        let installation: Arc<dyn super::worker::Installation> = staged;
        let options = installation.options(&export.id)?;
        // 输出范围绑定本作业的私有槽；系统选择器给出的目的地另记在 publish 回执。
        let command = json!({
            "method":"artifact.prepare","snapshot":snapshot,"profileId":PROFILE,"options":options,
            "inputGrants":[],"outputScopeHash":super::worker::digest(slots.to_string_lossy().as_bytes()),
        });
        let mut jobs = ApkJobs::open(&host, &root)?;
        let (id, retain) = jobs.claim_with_retain(claim, capture, &source, &snapshot, &options, &command)?;
        jobs.retained(&id, &retain, &consumer)?;
        Ok((id, installation, jobs))
    })();
    let (id, installation, mut jobs) = match registered {
        Ok(registered) => registered,
        Err(code) => {
            // 作业未登记：快照租约没有持有者，交回窗口线程请 Core 释放。
            let _ = events.send(Event::Release { consumer });
            let _ = events.send(Event::Finished { job: String::new(), result: Err(code) });
            return;
        }
    };
    let _ = events.send(Event::Started {
        job: id.clone(),
        revision: snapshot["headRevision"].as_str().unwrap_or_default().to_owned(),
    });
    job = Some(id.clone());
    let result = (|| -> Result<Value> {
        let mut worker = Worker::new(&host, &mut jobs, installation.clone(), slots, project_root)?;
        worker.host_port = Some(Arc::new(AndroidHostPort) as Arc<dyn HostPort>);
        let sender = events.clone();
        let observed = id.clone();
        worker.observer = Some(Box::new(move |progress| {
            let _ = sender.send(Event::Stage {
                job: observed.clone(),
                stage: progress.stage,
                state: progress.state,
            });
        }));
        let outcome = worker.advance(&id, &export);
        let stages = STAGES
            .iter()
            .map(|(stage, _)| {
                jobs.stage(&id, stage).map(|row| {
                    let mut receipt = row.receipt;
                    let mut diagnostics = row.diagnostics;
                    if *stage == "publish" {
                        // 旧成功回执只在宿主私有桥登记真实 URI，公开投影不得携带它。
                        if row.state == "SUCCEEDED" {
                            if let Some(value) = receipt.as_ref() {
                                if let (Some(uri), Some(sha), Some(bytes)) = (value["grantLocator"].as_str(), value["readbackSha256"].as_str(), value["readbackBytes"].as_u64()) {
                                    let _ = crate::android_entry::apk_export_register_legacy(&id, uri, sha, bytes);
                                }
                            }
                            let status = crate::android_entry::apk_export_destination_status(&id)
                                .unwrap_or_else(|_| "unavailable".to_owned());
                            if let Some(object) = receipt.as_mut().and_then(Value::as_object_mut) {
                                object.remove("grantLocator");
                                if let Some(identity) = object.get_mut("documentIdentity").and_then(Value::as_object_mut) {
                                    identity.remove("uri");
                                }
                                object.insert("destinationState".into(), json!(status));
                            }
                        }
                        if let Some(items) = diagnostics.as_array_mut() {
                            for item in items {
                                if let Some(object) = item.as_object_mut() { object.remove("grantLocator"); object.remove("uri"); }
                            }
                        }
                    }
                    // 历史回执的嵌套信息和诊断也可能携带真实 URI。
                    redact_private(&mut diagnostics);
                    if let Some(value) = receipt.as_mut() { redact_private(value); }
                    json!({"stage": stage, "state": row.state, "diagnostics": diagnostics, "receipt": receipt})
                })
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(json!({
            "jobId": id,
            "outcome": outcome.as_ref().ok(),
            "error": outcome.as_ref().err(),
            "recovery": jobs.job(&id)?.recovery,
            "stages": stages,
        }))
    })();
    let _ = events.send(Event::Finished { job: job.unwrap_or_default(), result });
}

fn redact_private(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("grantLocator"); object.remove("uri");
            for child in object.values_mut() { redact_private(child); }
        }
        Value::Array(items) => for child in items { redact_private(child); },
        Value::String(text) if text.contains("content://") => *text = "[private]".into(),
        _ => {}
    }
}

/// 私有恢复入口：调用方须传当前活动工程和分支，后台轮询原 effect；不新建文档。
pub(crate) fn reconcile_publish(host: &CoreHost, projects_root: &Path, project: &str, branch: &str, job: &str) -> Result<Value> {
    let mut jobs = ApkJobs::open(host, projects_root)?;
    super::worker::reconcile_publish(&mut jobs, job, project, branch, &AndroidHostPort)
}

#[cfg(test)]
mod private_projection_tests {
    use super::*;

    #[test]
    fn historical_stage_removes_nested_uri_without_losing_status() {
        let mut value = json!({"grantLocator":"content://private/item", "documentIdentity":{"uri":"content://private/item", "name":"content://private/item"}, "destinationState":"historical", "diagnostics":[{"message":"content://private/item"}]});
        redact_private(&mut value);
        assert!(!value.to_string().contains("content://private/item"));
        assert_eq!(value["destinationState"], "historical");
    }
}
