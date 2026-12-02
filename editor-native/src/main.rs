mod asset_catalog;
mod asset_library;
mod asset_panel;
mod author_transaction;
mod export_panel;
mod graph_catalog;
mod graph_panel;
mod map_adoption;
mod map_copy;
mod map_draft_store;
mod map_preview;
mod map_workspace;
mod project;
mod text_map;
mod window;

use gamegen_editor_native::{core_host, locations, request};
use std::env;

fn run() -> Result<(), String> {
    let (bundle, projects) = locations()?;
    let args: Vec<_> = env::args_os().skip(1).collect();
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
