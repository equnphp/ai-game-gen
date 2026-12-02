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
static BACK: AtomicBool = AtomicBool::new(false);
static WINDOW: Mutex<Option<egui::Context>> = Mutex::new(None);

pub(crate) fn attach_window(ctx: &egui::Context) {
    crate::editor_text::android::attach(ctx);
    if let Ok(mut window) = WINDOW.lock() {
        *window = Some(ctx.clone());
    }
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

thread_local! {
    // 随原生窗口事件循环生灭，不在后台线程或下一个 Activity 使用旧对象。
    static ACTIVE: RefCell<Option<AndroidApp>> = const { RefCell::new(None) };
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
    Documents(PickerCall),
    Signing,
    Text,
}

pub(crate) fn edit_text(message: &str) -> Result<String, ()> {
    activity_call(ActivityMethod::Text, message)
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
                ActivityMethod::Text => jni_str!("editText"),
                ActivityMethod::Signing => jni_str!("signingIdentity"),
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

fn start(app: AndroidApp) -> Result<(), String> {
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
