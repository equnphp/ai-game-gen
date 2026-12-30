//! GameActivity 只传入系统目录、签名安装包资源和 Android 事件循环。
use crate::core_host::{
    self,
    wire::{Fault, Result as CoreResult},
};
use std::cell::RefCell;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use winit::platform::android::activity::AndroidApp;
// Android 可能在下一次 Rust 帧之前就已经恢复焦点。用代次保留生命周期边沿，不依赖时间阈值。
static PAUSE_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_GameGenActivity_gamePaused(
    _: *mut jni::sys::JNIEnv, _: jni::sys::jclass,
) {
    PAUSE_EPOCH.fetch_add(1, Ordering::Release);
}

pub(crate) fn pause_epoch() -> u64 {
    PAUSE_EPOCH.load(Ordering::Acquire)
}

static BACK: AtomicBool = AtomicBool::new(false);
static WINDOW: Mutex<Option<egui::Context>> = Mutex::new(None);

pub(crate) fn attach_window(ctx: &egui::Context) {
    crate::editor_text::android::attach(ctx);
    if let Ok(mut window) = WINDOW.lock() {
        *window = Some(ctx.clone());
    }
}
/// 在事件线程捕获 ApplicationContext，组件校验、SQLite 和 Binder 留在工作线程。
pub(crate) fn opencode_host() -> Result<crate::opencode_session::android_client::AndroidBinderHost,String> {
    ACTIVE.with_borrow(|active| {
        let app=active.as_ref().ok_or("OPENCODE_IPC_UNAVAILABLE")?;
        crate::opencode_session::android_client::AndroidBinderHost::from_activity(app)
    })
}

pub(crate) fn take_back() -> bool {
    BACK.swap(false, Ordering::AcqRel)
}

// AndroidX 在 Java 主线程通知返回；视图状态只能在 egui 线程更新。
#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_GameGenActivity_editorBack(
    _: *mut jni::sys::JNIEnv,
    _: jni::sys::jclass,
) {
    BACK.store(true, Ordering::Release);
    wake_window();
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_GameGenActivity_editorTextChanged(
    _: *mut jni::sys::JNIEnv,
    _: jni::sys::jclass,
) {
    wake_window();
}

fn wake_window() {
    if let Ok(window) = WINDOW.lock()
        && let Some(ctx) = window.as_ref()
    {
        ctx.request_repaint();
    }
}

// 后台线程不得直接触碰 Activity：需要 Java 宿主的调用排队到事件线程，由每帧的 run_pending 执行。
type EventTask = Box<dyn FnOnce() + Send>;
static EVENT_TASKS: Mutex<Vec<EventTask>> = Mutex::new(Vec::new());

/// 把一次性任务排队到事件线程；任务里可以使用 thread_local 的 Activity。
pub(crate) fn on_event_thread(task: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let mut tasks = EVENT_TASKS.lock().map_err(|_| "ANDROID_EVENT_LOOP_UNAVAILABLE".to_string())?;
    if tasks.len() >= 256 {
        return Err("ANDROID_EVENT_QUEUE_FULL".into());
    }
    tasks.push(Box::new(task));
    drop(tasks);
    wake_window();
    Ok(())
}

/// 每帧由窗口循环调用：按入队顺序执行，单个任务的 panic 不影响后续任务。
pub(crate) fn run_pending() {
    let Ok(mut tasks) = EVENT_TASKS.lock() else { return };
    let batch: Vec<EventTask> = std::mem::take(&mut *tasks);
    drop(tasks);
    for task in batch {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
    }
}

/// 从任意线程同步调用 Activity 方法：实际 JNI 调用在事件线程执行，调用方最多等待指定时长。
pub(crate) fn activity_call_blocking(
    call: ActivityMethod,
    argument: &str,
    timeout: std::time::Duration,
) -> Result<String, String> {
    let argument = argument.to_owned();
    let (send, receive) = std::sync::mpsc::channel();
    // 等待超时后，仍排在事件队列里的调用不得再执行：迟到的签名或选择器会被当作没有发生。
    let abandoned = std::sync::Arc::new(AtomicBool::new(false));
    let observed = abandoned.clone();
    on_event_thread(move || {
        if observed.load(Ordering::Acquire) {
            return;
        }
        let _ = send.send(activity_call(call, &argument));
    })?;
    match receive.recv_timeout(timeout) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(())) => Err("ANDROID_HOST_CALL_FAILED".into()),
        Err(_) => {
            abandoned.store(true, Ordering::Release);
            match receive.try_recv() {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(())) => Err("ANDROID_HOST_CALL_FAILED".into()),
                Err(_) => Err("ANDROID_HOST_CALL_TIMEOUT".into()),
            }
        }
    }
}


thread_local! {
    // 随原生窗口事件循环生灭，不在后台线程或下一个 Activity 使用旧对象。
    static ACTIVE: RefCell<Option<AndroidApp>> = const { RefCell::new(None) };
}

// 网络线程只持有类引用。事件线程不等待 HTTPS，也不把 Activity、模型凭据或工程发给社交服务。
pub(crate) fn player_post(endpoint:String,token:String,body:String)->Option<std::sync::mpsc::Receiver<String>> {
    use jni::{JValue,jni_sig,jni_str,objects::{JClass,JObject,JString},refs::Global};
    ACTIVE.with_borrow(|active|{
        let app=active.as_ref()?;
        let vm=unsafe{jni::JavaVM::from_raw(app.vm_as_ptr().cast())};
        let class=vm.attach_current_thread(|env|->jni::errors::Result<_>{
            let raw=app.activity_as_ptr().cast();
            let activity=unsafe{env.as_cast_raw::<Global<JObject>>(&raw)?};
            let loader=env.call_method(activity.as_ref(),jni_str!("getClassLoader"),jni_sig!("()Ljava/lang/ClassLoader;"),&[])?.l()?;
            let name=env.new_string("com.aimeta.gamegen.PlayerSocialTransport")?;
            let class=env.call_method(&loader,jni_str!("loadClass"),jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),&[JValue::Object(&name)])?.l()?;
            env.new_global_ref(&env.cast_local::<JClass>(class)?)
        }).ok()?;
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        let epoch=pause_epoch();
        std::thread::Builder::new().name("player-social".into()).spawn(move||{
            if epoch!=pause_epoch(){return}
            let reply=vm.attach_current_thread(|env|->jni::errors::Result<String>{
                let url=env.new_string(endpoint)?;
                let credential=env.new_string(token)?;
                let msg=env.new_string(body)?;
                let raw=env.call_static_method(&class,jni_str!("post"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&url),JValue::Object(&credential),JValue::Object(&msg)])?.l()?;
                env.cast_local::<JString>(raw)?.try_to_string(env)
            });
            if let Ok(value)=reply && epoch==pause_epoch(){let _=tx.send(value);}
        }).ok()?;
        Some(rx)
    })
}

pub(crate) enum PickerCall {
    Begin,
    Poll,
    Release,
}

pub(crate) fn documents(call: PickerCall, id: uuid::Uuid) -> Result<String, String> {
    activity_call(ActivityMethod::Documents(call), &id.to_string())
        .map_err(|_| "ANDROID_DOCUMENT_PICKER_UNAVAILABLE".into())
}

pub(crate) fn signing_identity(create: bool) -> Result<String, String> {
    activity_call(
        ActivityMethod::Signing,
        if create { "create" } else { "status" },
    )
    .map_err(|_| "ANDROID_SIGNING_UNAVAILABLE".into())
}

enum ActivityMethod {
    #[cfg(gg_android_fps)]
    Orientation,
    #[cfg(gg_android_fps)]
    FpsExport,
    Documents(PickerCall),
    Signing,
    MobileCode,
    Text,
    ApkExportIndex,
    StageApkExport,
    EditorApkSource,
    ApkExportHost(String),
    ApkExportHostPoll,
    ApkExportOpen,
    ApkExportRegisterLegacy,
    ApkExportDestinationStatus,
    ApkExportReconcile,
}

// 后台 worker 经事件线程提交工单，Java 方法只入队不执行耗时操作。
pub(crate) fn apk_export_host_submit(method: &str, request: &str) -> Result<String, String> {
    apk_activity_call(ActivityMethod::ApkExportHost(method.to_owned()), request)
}

pub(crate) fn apk_export_host_poll(ticket: &str) -> Result<String, String> {
    apk_activity_call(ActivityMethod::ApkExportHostPoll, ticket)
}

/// 结果页“打开”：仅传作业 ID，目标 URI 在宿主私有日志中解析。
pub(crate) fn apk_export_open(locator: &str) -> Result<String, String> {
    if uuid::Uuid::parse_str(locator).is_err() {
        return Err("SAF_LOCATOR_INVALID".into());
    }
    match activity_call(ActivityMethod::ApkExportOpen, locator) {
        Ok(reply) => {
            let value: serde_json::Value = serde_json::from_str(&reply).map_err(|_| "APK_OPEN_UNAVAILABLE")?;
            let ticket = value["ticket"].as_str().ok_or("APK_OPEN_UNAVAILABLE")?;
            uuid::Uuid::parse_str(ticket).map_err(|_| "APK_OPEN_UNAVAILABLE")?;
            Ok(ticket.to_owned())
        },
        Err(()) => Err("ANDROID_HOST_CALL_FAILED".into()),
    }
}

/// 打开是异步的：调用方必须保留工单并轮询，不能把受理当成已打开。
pub(crate) fn apk_export_open_poll(ticket: &str) -> Result<Option<()>, String> {
    if uuid::Uuid::parse_str(ticket).is_err() { return Err("HOST_TICKET_INVALID".into()); }
    let raw = apk_export_host_poll(ticket)?;
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|_| "HOST_RESPONSE_INVALID")?;
    match value["status"].as_str() {
        Some("pending") => Ok(None),
        Some("done") if value["reply"]["ok"] == true => Ok(Some(())),
        Some("failed") => Err(value["code"].as_str().unwrap_or("APK_OPEN_UNAVAILABLE").to_owned()),
        _ => Err("HOST_RESPONSE_INVALID".into()),
    }
}

/// 仅后台作业读取端可提交旧回执，UI 和公开结果不能持有真实 URI。
pub(crate) fn apk_export_register_legacy(job: &str, uri: &str, sha: &str, bytes: u64) -> Result<String, String> {
    if uuid::Uuid::parse_str(job).is_err() || !uri.starts_with("content://") || uri.len() > 8192 {
        return Err("SAF_HISTORICAL_UNAVAILABLE".into());
    }
    let payload = serde_json::json!({"jobId":job,"uri":uri,"sha256":sha,"bytes":bytes}).to_string();
    apk_activity_call(ActivityMethod::ApkExportRegisterLegacy, &payload)
}

pub(crate) fn apk_export_destination_status(job: &str) -> Result<String, String> {
    if uuid::Uuid::parse_str(job).is_err() { return Err("SAF_LOCATOR_INVALID".into()); }
    apk_activity_call(ActivityMethod::ApkExportDestinationStatus, job)
}

/// 仅传原作业、effect、attempt 和签后证据；工单结果经宿主私有轮询读取。
pub(crate) fn apk_export_reconcile(request: &serde_json::Value) -> Result<String, String> {
    let payload = serde_json::to_string(request).map_err(|_| "HOST_REQUEST_INVALID")?;
    let raw = apk_activity_call(ActivityMethod::ApkExportReconcile, &payload)?;
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|_| "HOST_RESPONSE_INVALID")?;
    let ticket = value["ticket"].as_str().ok_or("HOST_RESPONSE_INVALID")?;
    uuid::Uuid::parse_str(ticket).map_err(|_| "HOST_RESPONSE_INVALID")?;
    Ok(ticket.to_owned())
}

// 只在事件线程取签名 APK 内的索引；后台作业使用随后固定的代次。
pub(crate) fn apk_export_index() -> Result<String, String> {
    activity_call(ActivityMethod::ApkExportIndex, "")
        .map_err(|_| "ANDROID_APK_EXPORT_UNAVAILABLE".into())
}

pub(crate) fn stage_apk_export(generation: &str) -> Result<String, String> {
    activity_call(ActivityMethod::StageApkExport, generation)
        .map_err(|_| "ANDROID_APK_EXPORT_UNAVAILABLE".into())
}

// 事件线程直接执行；后台线程投递到事件线程，避免同步等待自身而死锁。
fn apk_activity_call(call: ActivityMethod, argument: &str) -> Result<String, String> {
    let on_event = ACTIVE.with(|active| active.borrow().is_some());
    if on_event {
        activity_call(call, argument).map_err(|_| "ANDROID_HOST_CALL_FAILED".into())
    } else {
        // 轮询工单可能要等用户在系统选择器里完成操作：期间窗口暂停出帧，任务会在恢复后的第一帧执行。
        // 等待上限覆盖 worker 的十五分钟对账期限，避免用户仍在选择时被提前判为超时。
        let timeout = if matches!(call, ActivityMethod::ApkExportHostPoll) {
            std::time::Duration::from_secs(1860)
        } else {
            std::time::Duration::from_secs(60)
        };
        activity_call_blocking(call, argument, timeout)
    }
}

pub(crate) fn apk_export_index_blocking() -> Result<String, String> {
    // Java 在安装包缺少 APK 导出材料时返回空；统一报“安装材料缺失”，供发布页按缺组件处理。
    apk_activity_call(ActivityMethod::ApkExportIndex, "")
        .map_err(|_| "APK_INSTALLATION_MISSING".to_owned())
}

pub(crate) fn stage_apk_export_blocking(generation: &str) -> Result<String, String> {
    if ACTIVE.with(|active| active.borrow().is_some()) {
        return activity_call(ActivityMethod::StageApkExport, generation)
            .map_err(|_| "ANDROID_HOST_CALL_FAILED".into());
    }
    let generation = generation.to_owned();
    let (send, receive) = std::sync::mpsc::channel();
    let expired = std::sync::Arc::new(std::sync::Mutex::new(false));
    let task_expired = expired.clone();
    on_event_thread(move || {
        let result = activity_call(ActivityMethod::StageApkExport, &generation);
        // 超时和投递共用锁，避免超时瞬间投递成功但接收方已经放弃临时目录。
        let abandoned = match task_expired.lock() {
            Ok(flag) if !*flag => send.send(result).err().map(|e|e.0),
            _ => Some(result),
        };
        if let Some(Ok(path)) = abandoned {
                let path = std::path::PathBuf::from(path);
                let prefix = format!(".apk-stage-{generation}-");
                if path.is_absolute() && path.parent().and_then(|p|p.file_name()).and_then(|s|s.to_str()) == Some("apk-export") &&
                    path.file_name().and_then(|s|s.to_str()).and_then(|s|s.strip_prefix(&prefix)).is_some_and(|s|!s.is_empty()) {
                    let _ = std::fs::remove_dir_all(path);
                }
        }
    })?;
    match receive.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(())) => Err("ANDROID_HOST_CALL_FAILED".into()),
        Err(_) => {
            let mut flag = expired.lock().map_err(|_| "ANDROID_HOST_CALL_FAILED")?;
            match receive.try_recv() {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(())) => Err("ANDROID_HOST_CALL_FAILED".into()),
                Err(_) => { *flag = true; Err("ANDROID_HOST_CALL_TIMEOUT".into()) }
            }
        }
    }
}

pub(crate) fn signing_identity_status_blocking() -> Result<String, String> {
    apk_activity_call(ActivityMethod::Signing, "status")
        .map_err(|_| "ANDROID_SIGNING_UNAVAILABLE".into())
}

// 只取 PackageManager 已安装 base APK 的来源路径，供只读校验 DEX 成员。
pub(crate) fn editor_apk_source_blocking() -> Result<String, String> {
    apk_activity_call(ActivityMethod::EditorApkSource, "")
}

pub(crate) fn edit_text(message: &str) -> Result<String, ()> {
    activity_call(ActivityMethod::Text, message)
}

// 原生线程只投递任务或读取进度，进程和网络均由手机工作线程管理。
pub(crate) fn open_mobile_settings() {
    let _=activity_call(ActivityMethod::MobileCode,"settings");
}
pub(crate) fn mobile_code(request:&str)->Result<String,String>{
    activity_call_blocking(ActivityMethod::MobileCode,request,std::time::Duration::from_secs(5))
}

fn activity_call(call: ActivityMethod, argument: &str) -> Result<String, ()> {
    use jni::{
        JValue, jni_sig, jni_str,
        objects::{JObject, JString},
        refs::Global,
    };
    ACTIVE.with_borrow(|current| {
        let app = current.as_ref().ok_or(())?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<String> {
            // GameActivity 拥有该全局引用；借用期不能超过事件循环。
            let raw = app.activity_as_ptr().cast();
            let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
            let arg = env.new_string(argument)?;
            let args = [JValue::Object(&arg)];
            let method = match call {
                ActivityMethod::ApkExportHost(name) => {
                    let operation = env.new_string(name.as_str())?;
                    let values = [JValue::Object(&operation), JValue::Object(&arg)];
                    let value = env.call_method(
                        activity.as_ref(),
                        jni_str!("apkExportHost"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                        &values,
                    )?.l()?;
                    return env.cast_local::<JString>(value)?.try_to_string(env);
                }
                ActivityMethod::ApkExportHostPoll => jni_str!("apkExportHostPoll"),
                ActivityMethod::ApkExportOpen => jni_str!("apkExportOpen"),
                ActivityMethod::ApkExportRegisterLegacy => jni_str!("apkExportRegisterLegacy"),
                ActivityMethod::ApkExportDestinationStatus => jni_str!("apkExportDestinationStatus"),
                ActivityMethod::ApkExportReconcile => jni_str!("apkExportReconcile"),
                #[cfg(gg_android_fps)]
                ActivityMethod::Orientation => jni_str!("previewOrientation"),
                #[cfg(gg_android_fps)]
                ActivityMethod::FpsExport => jni_str!("fpsExport"),
                ActivityMethod::MobileCode => jni_str!("mobileCode"),
                ActivityMethod::Text => jni_str!("editText"),
                ActivityMethod::Signing => jni_str!("signingIdentity"),
                ActivityMethod::StageApkExport => jni_str!("stageApkExport"),
                ActivityMethod::ApkExportIndex => {
                    let value = env.call_method(
                        activity.as_ref(),
                        jni_str!("apkExportIndex"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?.l()?;
                    return env.cast_local::<JString>(value)?.try_to_string(env);
                }
                ActivityMethod::EditorApkSource => {
                    let value = env.call_method(
                        activity.as_ref(),
                        jni_str!("editorApkSource"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?.l()?;
                    return env.cast_local::<JString>(value)?.try_to_string(env);
                }
                ActivityMethod::Documents(PickerCall::Begin) => jni_str!("beginSelection"),
                ActivityMethod::Documents(PickerCall::Poll) => jni_str!("pollSelection"),
                ActivityMethod::Documents(PickerCall::Release) => {
                    env.call_method(
                        activity.as_ref(),
                        jni_str!("releaseSelection"),
                        jni_sig!("(Ljava/lang/String;)V"),
                        &args,
                    )?;
                    return Ok(String::new());
                }
            };
            let value = env
                .call_method(
                    activity.as_ref(),
                    method,
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &args,
                )?
                .l()?;
            env.cast_local::<JString>(value)?.try_to_string(env)
        })
        .map_err(|_| ())
    })
}

struct Installation {
    manifest: Vec<u8>,
    projects: PathBuf,
}
static INSTALLATION: OnceLock<Installation> = OnceLock::new();

pub(crate) fn bundle_bytes() -> CoreResult<&'static [u8]> {
    INSTALLATION
        .get()
        .map(|i| i.manifest.as_slice())
        .ok_or_else(|| Fault::new("LIBRARY_NOT_FOUND"))
}

/// instrumentation 与 GameActivity 共用同一安装清单；已有相同登记时不覆盖。
pub(crate) fn initialize_for_instrumentation(
    manifest: Vec<u8>,
    projects: PathBuf,
) -> Result<(), String> {
    if manifest.is_empty() || manifest.len() > 65536 {
        return Err("ANDROID_NATIVE_BUNDLE_INVALID".into());
    }
    let pinned = INSTALLATION.get_or_init(|| Installation {
        manifest: manifest.clone(),
        projects: projects.clone(),
    });
    if pinned.manifest != manifest || pinned.projects != projects {
        return Err("ANDROID_INSTALLATION_CHANGED".into());
    }
    Ok(())
}
pub fn locations() -> Result<(PathBuf, PathBuf), String> {
    let projects = &INSTALLATION
        .get()
        .ok_or("ANDROID_CONTEXT_UNAVAILABLE")?
        .projects;
    std::fs::create_dir_all(projects).map_err(|e| e.to_string())?;
    // Android 的 /data/user/0 与 /data/data 都能指向本应用，Core 的授权根只接收规范路径。
    let canonical = std::fs::canonicalize(projects).map_err(|e| e.to_string())?;
    Ok((core_host::installed_directory()?, canonical))
}

fn android_graphics()->eframe::WgpuConfiguration{
    let mut wgpu_options = eframe::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        let default_descriptor = Arc::clone(&setup.device_descriptor);
        // Android 适配器可能低于 WebGPU 默认上限，设备请求必须落在实际能力内。
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut descriptor = default_descriptor(adapter);
            descriptor.required_limits = descriptor
                .required_limits
                .or_worse_values_from(&adapter.limits());
            descriptor
        });
    }
    wgpu_options
}

fn start(app: AndroidApp) -> Result<(), String> {
    // 独立游戏只消费应用内固定快照。在查找编辑器清单、初始化 Core 或拉起服务前分流。
    #[cfg(gg_android_fps)]
    if let Some(mut asset)=app.asset_manager().open(c"gamegen/world/world.json"){
        if !(1..=4096).contains(&asset.length()) || app.asset_manager().open(c"fps-level.json").is_some() {
            return Err("WORLD_PACKAGE_INVALID".into());
        }
        let bytes=asset.buffer().map_err(|_|"WORLD_PACKAGE_READ")?.to_vec();
        ACTIVE.set(Some(app.clone()));
        let result=crate::viewport::world::standalone(bytes,eframe::NativeOptions{
            android_app:Some(app.clone()),renderer:eframe::Renderer::Wgpu,wgpu_options:android_graphics(),..Default::default()
        });
        ACTIVE.set(None);
        BACK.store(false,Ordering::Release);
        if let Ok(mut window)=WINDOW.lock(){*window=None;}
        return result;
    }
    #[cfg(gg_android_fps)]
    if let Some(mut asset)=app.asset_manager().open(c"fps-level.json"){
        if !(1..=1_048_576).contains(&asset.length()){return Err("FPS_PACKAGE_LIMIT".into())}
        let bytes=asset.buffer().map_err(|_|"FPS_PACKAGE_READ")?.to_vec();
        ACTIVE.set(Some(app.clone()));
        let result=crate::viewport::fps::standalone(bytes,eframe::NativeOptions{
           android_app:Some(app.clone()),renderer:eframe::Renderer::Wgpu,wgpu_options:android_graphics(),..Default::default()
        });
        ACTIVE.set(None);
        BACK.store(false,Ordering::Release);
        if let Ok(mut window)=WINDOW.lock(){*window=None;}
        return result;
    }
    // 新 Activity 可以在同一进程重建。仅保留不可变资源与私有工程根，绝不缓存 Activity。
    let root = app
        .internal_data_path()
        .filter(|p| p.is_absolute())
        .ok_or("ANDROID_PRIVATE_STORAGE_UNAVAILABLE")?;
    let mut asset = app
        .asset_manager()
        .open(c"native-runtime-bundle.json")
        .ok_or("ANDROID_NATIVE_BUNDLE_MISSING")?;
    if !(1..=65536).contains(&asset.length()) {
        return Err("ANDROID_NATIVE_BUNDLE_INVALID".into());
    }
    let manifest = asset
        .buffer()
        .map_err(|_| "ANDROID_NATIVE_BUNDLE_UNREADABLE")?;
    let projects = root.join("projects");
    let pinned = INSTALLATION.get_or_init(|| Installation {
        manifest: manifest.to_vec(),
        projects: projects.clone(),
    });
    if pinned.manifest != manifest || pinned.projects != projects {
        return Err("ANDROID_INSTALLATION_CHANGED".into());
    }
    let (bundle, projects) = locations()?;
    let wgpu_options=android_graphics();
    ACTIVE.set(Some(app.clone()));
    let outcome = crate::window::open(
        bundle,
        projects,
        eframe::NativeOptions {
            android_app: Some(app),
            renderer: eframe::Renderer::Wgpu,
            wgpu_options,
            ..Default::default()
        },
    );
    ACTIVE.set(None);
    if let Ok(mut window) = WINDOW.lock() {
        *window = None;
    }
    BACK.store(false, Ordering::Release);
    outcome
}

// android-activity 的 GameActivity glue 通过此 Rust ABI 符号接收重建后的窗口。
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Err(error) = start(app) {
        eprintln!("GameGen: {error}");
    }
}

#[cfg(gg_android_fps)]
pub(crate) fn preview_orientation(active:bool)->bool {
    activity_call(ActivityMethod::Orientation,if active {"landscape"} else {"release"}).as_deref()==Ok("queued")
}

#[cfg(gg_android_fps)]
pub(crate) fn fps_export(operation:&str)->String {
    activity_call(ActivityMethod::FpsExport,operation).unwrap_or_else(|_|"error:FPS_EXPORT_UNAVAILABLE".into())
}

#[cfg(gg_android_fps)]
pub(crate) fn world_slot(export:bool)->Result<PathBuf,&'static str>{
    // 玩家只访问自身私有目录，不需要编辑器安装信息和项目数据库。
    let root=ACTIVE.with_borrow(|a| a.as_ref().and_then(|app|app.internal_data_path())).ok_or("WORLD_STORAGE")?;
    let dir=root.join(if export{"world-export"}else{"explore-v1"});
    if !root.is_absolute() || dir.is_symlink(){return Err("WORLD_STORAGE")}
    std::fs::create_dir_all(&dir).map_err(|_|"WORLD_STORAGE")?;
    Ok(dir)
}

#[cfg(gg_android_fps)]
pub(crate) fn fps_slot()->Result<PathBuf,String>{
    let files=INSTALLATION.get().and_then(|v|v.projects.parent()).ok_or("FPS_STORAGE")?;
    let dir=files.join("fps-export");
    std::fs::create_dir_all(&dir).map_err(|_|"FPS_STORAGE")?;
    if dir.is_symlink(){return Err("FPS_STORAGE".into())}
    Ok(dir)
}
