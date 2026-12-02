//! GameActivity 只传入系统目录、签名安装包资源和 Android 事件循环。
use crate::core_host::{
    self,
    wire::{Fault, Result as CoreResult},
};
use std::cell::RefCell;
use std::{path::PathBuf, sync::OnceLock};
use winit::platform::android::activity::AndroidApp;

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
    use jni::{
        JValue, jni_sig, jni_str,
        objects::{JObject, JString},
        refs::Global,
    };
    ACTIVE.with_borrow(|current| {
        let app = current.as_ref().ok_or("ANDROID_CONTEXT_UNAVAILABLE")?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<String> {
            // GameActivity 拥有该全局引用；借用期不能超过事件循环。
            let raw = app.activity_as_ptr().cast();
            let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
            let arg = env.new_string(id.to_string())?;
            let args = [JValue::Object(&arg)];
            let method = match call {
                PickerCall::Begin => jni_str!("beginSelection"),
                PickerCall::Poll => jni_str!("pollSelection"),
                PickerCall::Release => {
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
        .map_err(|_| "ANDROID_DOCUMENT_PICKER_UNAVAILABLE".into())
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
    Ok((core_host::installed_directory()?, projects.clone()))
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
    ACTIVE.set(Some(app.clone()));
    let outcome = crate::window::open(
        bundle,
        projects,
        eframe::NativeOptions {
            android_app: Some(app),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        },
    );
    ACTIVE.set(None);
    outcome
}

// android-activity 的 GameActivity glue 通过此 Rust ABI 符号接收重建后的窗口。
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Err(error) = start(app) {
        eprintln!("GameGen: {error}");
    }
}
