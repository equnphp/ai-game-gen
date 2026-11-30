// 原生窗口与命令行能力查询共用同一个库目录和 Core 实例工厂。
mod core_host;
mod project;
mod window;

use std::{env, path::PathBuf};

fn locations() -> Result<(PathBuf, PathBuf), String> {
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

fn run() -> Result<(), String> {
    let (bundle, projects) = locations()?;
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--core-info" {
        let mut host = core_host::CoreHost::open(&bundle, &projects)?;
        let reply = project::request(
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
        return Err("用法：GameGen [--core-info]".into());
    }
    window::run(bundle, projects)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("GameGen: {error}");
        std::process::exit(1);
    }
}
