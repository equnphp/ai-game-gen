use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use gg_image_cooker::CookedTexture;

fn existing_target() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "COOK_OUTPUT_EXISTS: destination already exists",
    )
}

pub fn publish(out: &Path, cooked: &CookedTexture) -> io::Result<()> {
    let leaf = out.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "output needs a new directory name",
        )
    })?;
    let parent = out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent)?;
    let destination = parent.join(leaf);
    match fs::symlink_metadata(&destination) {
        Ok(_) => return Err(existing_target()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    // 暂存目录与目标同父目录。写入、flush、关闭全部完成后才一次性改名发布。
    let staging = tempfile::Builder::new()
        .prefix(".gg-image-cook-")
        .tempdir_in(&parent)?;
    let result = (|| {
        write_new(&staging.path().join("pixels.rgba"), &cooked.image.pixels)?;
        write_new(
            &staging.path().join("cook-key-preimage.json"),
            &cooked.cook_key_preimage,
        )?;
        write_new(&staging.path().join("texture.json"), &cooked.descriptor)?;
        #[cfg(unix)]
        File::open(staging.path())?.sync_all()?;

        match move_no_replace(staging.path(), &destination) {
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists
                    || fs::symlink_metadata(&destination).is_ok() =>
            {
                Err(existing_target())
            }
            result => result,
        }
    })();

    match result {
        Ok(()) => {
            // 已发布后放弃临时目录的删除责任，防止碰到原暂存名下的后续目录。
            let _ = staging.keep();
            Ok(())
        }
        Err(error) => {
            // 文件句柄都已离开写入函数。Windows 在关闭句柄后才尝试删除暂存目录。
            if let Err(cleanup) = staging.close() {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{error}; COOK_STAGING_CLEANUP_FAILED: {cleanup}"),
                ));
            }
            Err(error)
        }
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(windows)]
fn move_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let source = wide(source);
    let destination = wide(destination);
    const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
    // 不使用 REPLACE_EXISTING 或 COPY_ALLOWED，发布只能是同卷的无覆盖改名。
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn move_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple"
)))]
fn move_no_replace(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace directory publish unavailable",
    ))
}
