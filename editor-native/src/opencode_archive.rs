// 本机预检只核对用户选择的原始归档；通过也不代表组件已安装或可用。
use crate::core_host::open_selected_file;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

const VERSION: &str = "1.3.14";
const DOWNLOAD_ROOT: &str = "https://github.com/anomalyco/opencode/releases/download/v1.3.14/";
// Darwin 锁项只有上游 SHA-256，最大读界用于限制本机预检开销。
const DARWIN_READ_LIMIT: u64 = 128 * 1024 * 1024;

struct PinnedArchive {
    platform: &'static str,
    name: &'static str,
    bytes: Option<u64>,
    sha256: &'static str,
}

const ARCHIVES: [PinnedArchive; 6] = [
    PinnedArchive {
        platform: "windows-x86_64",
        name: "opencode-windows-x64.zip",
        bytes: Some(54_548_579),
        sha256: "sha256:67c540063777870dcb778b04618f2940c7be35eb4f9b581f490643ba5553c72b",
    },
    PinnedArchive {
        platform: "windows-arm64",
        name: "opencode-windows-arm64.zip",
        bytes: Some(52_776_294),
        sha256: "sha256:c65e760c57f43f54e7700a64b0769be95e2644565f30c5deaf9ce959f683e030",
    },
    PinnedArchive {
        platform: "linux-x86_64",
        name: "opencode-linux-x64.tar.gz",
        bytes: Some(52_358_024),
        sha256: "sha256:50c2c5200035d1b2095987bef2edb85e6a98c67e8b14ca3f2c34cd98755c0016",
    },
    PinnedArchive {
        platform: "linux-arm64",
        name: "opencode-linux-arm64.tar.gz",
        bytes: Some(52_281_355),
        sha256: "sha256:b23a6c1b6616c48d8e69f9bd080cc4447e8c77d59a747a5207b10098f0e1fb8c",
    },
    PinnedArchive {
        platform: "macos-x86_64",
        name: "opencode-darwin-x64.zip",
        bytes: None,
        sha256: "sha256:6ea907172247fb70c2afb1306d98357652b94839d58bfe51e8264ef091df5f5f",
    },
    PinnedArchive {
        platform: "macos-arm64",
        name: "opencode-darwin-arm64.zip",
        bytes: None,
        sha256: "sha256:534158a8b80ef1492b7d77c34eb917c0dcf29b1906bdc747342a15155161e629",
    },
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveReceipt {
    pub platform: &'static str,
    pub source: String,
    pub version: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub archive_name: &'static str,
}

/// 正常界面入口由运行中编辑器的编译目标决定可接受的归档。
pub fn preflight(path: &Path) -> Result<ArchiveReceipt, String> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-arm64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "macos-x86_64",
        ("macos", "aarch64") => "macos-arm64",
        _ => return Err("OPENCODE_ARCHIVE_PLATFORM_UNSUPPORTED".into()),
    };
    preflight_for_platform(path, platform)
}

/// 只读预检指定的冻结目标，供受控构建和归档验收使用。
pub fn preflight_for_platform(path: &Path, platform: &str) -> Result<ArchiveReceipt, String> {
    let pinned = ARCHIVES
        .iter()
        .find(|archive| archive.platform == platform)
        .ok_or("OPENCODE_ARCHIVE_PLATFORM_UNSUPPORTED")?;
    let mut file = open_selected_file(path)?;
    let before = file.metadata().map_err(|_| "FILE_UNAVAILABLE")?;
    if !before.is_file() {
        return Err("PATH_UNSAFE".into());
    }
    let limit = pinned.bytes.unwrap_or(DARWIN_READ_LIMIT);
    let length = before.len();
    if length == 0 || length > limit || pinned.bytes.is_some_and(|expected| length != expected) {
        return Err("OPENCODE_ARCHIVE_SIZE_MISMATCH".into());
    }

    // 从同一句柄读取长度和原始内容。限读额外一字节即可发现读取时文件增长。
    let mut reader = file.by_ref().take(limit + 1);
    let mut checksum = Sha256::new();
    let mut bytes = 0_u64;
    let mut block = [0_u8; 64 * 1024];
    loop {
        let count = reader.read(&mut block).map_err(|_| "FILE_UNAVAILABLE")?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        checksum.update(&block[..count]);
    }
    let after = file.metadata().map_err(|_| "FILE_UNAVAILABLE")?;
    if bytes != length || after.len() != length || before.modified().ok() != after.modified().ok() {
        return Err("OPENCODE_ARCHIVE_CHANGED".into());
    }
    if format!("sha256:{:x}", checksum.finalize()) != pinned.sha256 {
        return Err("OPENCODE_ARCHIVE_HASH_MISMATCH".into());
    }
    Ok(ArchiveReceipt {
        platform: pinned.platform,
        source: format!("{DOWNLOAD_ROOT}{}", pinned.name),
        version: VERSION,
        bytes,
        sha256: pinned.sha256,
        archive_name: pinned.name,
    })
}
