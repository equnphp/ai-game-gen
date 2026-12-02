mod output;

use std::env;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use gg_image_cooker::{CookRequest, MAX_METADATA_BYTES, MAX_SOURCE_BYTES, cook_snapshot_png};
use serde_json::json;
use sha2::{Digest, Sha256};

const MAX_BINDING_BYTES: usize = 16 * 1024;

fn invalid_input(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, detail)
}

fn read_local(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    // 参数只指调用方已绑定的本地暂存文件。拒绝系统设备、管道及 Windows UNC。
    #[cfg(windows)]
    if path.as_os_str().to_string_lossy().starts_with(['\\', '/']) {
        return Err(invalid_input(
            "requires a local drive path or relative path",
        ));
    }
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(invalid_input(
            "requires a regular file within the input budget",
        ));
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.len() != metadata.len() {
        return Err(invalid_input("input changed before opening"));
    }
    let mut data = Vec::new();
    data.try_reserve_exact(opened.len() as usize + 1)
        .map_err(|_| invalid_input("input allocation exceeds budget"))?;
    file.take(opened.len() + 1).read_to_end(&mut data)?;
    if data.len() as u64 != opened.len() {
        return Err(invalid_input("input changed while reading"));
    }
    Ok(data)
}

fn executable_hash() -> io::Result<String> {
    let mut executable = File::open(env::current_exe()?)?;
    let mut digest = Sha256::new();
    io::copy(&mut executable, &mut digest)?;
    Ok(format!("sha256:{:x}", digest.finalize()))
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [request_path, source_path, metadata_path, settings_path, out] = arguments.as_slice()
    else {
        return Err(invalid_input(
            "usage: gg-image-cooker REQUEST.json SOURCE.png METADATA.json SETTINGS.json NEW_OUTPUT_DIRECTORY",
        )
        .into());
    };
    let request: CookRequest =
        serde_json::from_slice(&read_local(request_path, MAX_BINDING_BYTES)?)?;
    if executable_hash()? != request.cooker_build {
        return Err(invalid_input("COOKER_BUILD_MISMATCH: running executable").into());
    }
    let source = read_local(source_path, MAX_SOURCE_BYTES)?;
    let metadata = read_local(metadata_path, MAX_METADATA_BYTES)?;
    let settings = read_local(settings_path, MAX_METADATA_BYTES)?;
    let cooked = cook_snapshot_png(&request, &source, &metadata, &settings)?;
    let receipt = serde_json::to_string(&json!({
        "block": cooked.image.block(), "sourceSize": cooked.image.size,
        "cookKey": cooked.cook_key, "textureKey": cooked.texture_key,
        "diagnostics": cooked.image.diagnostics,
    }))?;
    output::publish(out, &cooked)?;
    // 目录已提交，调用方关闭 stdout 不改变发布成功的结果。
    let _ = writeln!(io::stdout().lock(), "{receipt}");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
