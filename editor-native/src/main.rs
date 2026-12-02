#[cfg(not(target_os = "android"))]
use gamegen_editor_native::{core_host, locations, request};
#[cfg(not(target_os = "android"))]
use std::env;

#[cfg(not(target_os = "android"))]
fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 2 && args[0] == "--check-opencode-archive" {
        let receipt =
            gamegen_editor_native::opencode_archive::preflight(std::path::Path::new(&args[1]))?;
        println!(
            "{}",
            serde_json::to_string(&receipt).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let (bundle, projects) = locations()?;
    if args.len() == 1 && args[0] == "--core-info" {
        let mut host = core_host::CoreHost::open(&bundle, &projects)?;
        let reply = request(
            &mut host,
            "core.capabilities",
            None,
            None,
            serde_json::json!({"includeNodeCatalogs":true}),
        )?;
        println!(
            "{}",
            serde_json::json!({
                "platform": core_host::TARGET, "buildId": host.build_id(), "capabilities": reply
            })
        );
        host.shutdown()?;
        return Ok(());
    }
    if !args.is_empty() {
        return Err(
            "用法：GameGen [--core-info | --check-opencode-archive <本地归档绝对路径>]".into(),
        );
    }
    gamegen_editor_native::run_window(bundle, projects)
}

#[cfg(not(target_os = "android"))]
fn main() {
    if let Err(error) = run() {
        eprintln!("GameGen: {error}");
        std::process::exit(1);
    }
}

// 手机上的可启动制品是 APK；GameActivity 从共享库进入 android_main。
#[cfg(target_os = "android")]
fn main() {}
