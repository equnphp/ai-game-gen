// 装载前核对同一发行的锚点、清单与实际文件，保留库文件和安装目录的只读租约。
#![cfg(windows)]
// 当前先实现文件预校验，后续由装载器复核 Windows 模块的实际来源。
#![allow(dead_code)]

mod pe;

use crate::{
    contracts::{self, Contract},
    store_io::{directory_lease, open_read_bound},
    wire::{need, parse, Fault, Result},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Seek},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, Prefix},
};

const TARGET: &str = "x86_64-pc-windows-msvc";
const MAX_MANIFEST: usize = 256 * 1024;
const MAX_BUILD_INPUTS: usize = 16 * 1024 * 1024;
const MAX_LIBRARY: u64 = 64 * 1024 * 1024;
const HEADER: &[u8] = include_bytes!("../../../plugin-verifier/include/gg_plugin_verifier.h");
const POLICY: &[u8] = include_bytes!("plugin/contracts/system-import-policy.json");
const UNAVAILABLE: &str = "PLATFORM_UNAVAILABLE";
const EXPORTS: [&str; 4] = [
    "ggpv_abi_version", "ggpv_build_id_v1", "ggpv_canonicalize_v1", "ggpv_verify_stream_v1",
];

pub(crate) struct HostVerifierBinding {
    pin: &'static [u8],
    distribution_id: &'static str,
    channel: &'static str,
    target_triple: &'static str,
    import_policy_sha256: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/ggpv_host_binding.rs"));

impl HostVerifierBinding {
    pub(crate) fn compiled() -> Option<Self> {
        COMPILED
    }
}

// 预校验结果没有可执行函数地址。后续必须在同一租约上完成导入和运行时身份检查。
pub(crate) struct ComponentFiles {
    pub(crate) binary: File,
    pub(crate) metadata: Value,
    _directories: Vec<File>,
}

impl ComponentFiles {
    pub(crate) fn verify(resource_dir: &Path) -> Result<Self> {
        let binding = HostVerifierBinding::compiled().ok_or_else(unavailable)?;
        let pin = checked_json(Contract::PluginVerifierPin, binding.pin, 16 * 1024)?;
        let header_hash = sha256(HEADER);
        need(
            binding.target_triple == TARGET
                && pin["targetTriple"] == TARGET
                && pin["abiHeaderSha256"] == header_hash
                && pin["distributionId"] == binding.distribution_id
                && pin["channel"] == binding.channel
                && sha256(POLICY) == binding.import_policy_sha256,
            UNAVAILABLE,
        )?;

        require_local_root(resource_dir)?;
        let native = resource_dir.join("native");
        let platform = native.join("windows-x86_64");
        let root = platform.join("plugin-verifier");
        // 从安装根向下保留所有目录。验证下一级时父目录已持防替换引用。
        let directories = root.ancestors().filter(|dir| dir.parent().is_some())
            .collect::<Vec<_>>().into_iter().rev().map(bind_directory)
            .collect::<Result<Vec<_>>>()?;
        let manifest = read_matching(
            &root.join("plugin-verifier-component.json"),
            &pin["manifestSizeBytes"],
            &pin["manifestSha256"],
            MAX_MANIFEST,
        )?;
        let metadata = checked_json(Contract::PluginVerifierComponent, &manifest, MAX_MANIFEST)?;
        check_metadata(&pin, &metadata, &header_hash)?;

        let data = read_matching(
            &root.join("plugin-verifier-build-inputs.json"),
            &metadata["buildInputs"]["sizeBytes"],
            &metadata["buildInputs"]["sha256"],
            MAX_BUILD_INPUTS,
        )?;
        let inputs = checked_json(Contract::PluginVerifierInputs, &data, MAX_BUILD_INPUTS)?;
        need(
            inputs["targetTriple"] == TARGET
                && inputs["cargoProfile"] == metadata["cargoProfile"]
                && inputs["abiHeaderSha256"] == header_hash,
            UNAVAILABLE,
        )?;

        let binary = checked_binary(open_bound(&root.join("gg_plugin_verifier.dll"))?, &metadata)?;
        Ok(Self { binary, metadata, _directories: directories })
    }
}

fn check_metadata(pin: &Value, manifest: &Value, header_hash: &str) -> Result<()> {
    for field in ["targetTriple", "channel", "distributionId", "abiHeaderSha256"] {
        need(pin[field] == manifest[field], UNAVAILABLE)?;
    }
    need(
        manifest["platform"] == "windows-x86_64"
            && manifest["abiHeaderSha256"] == header_hash
            && (manifest["channel"] != "editor-release" || manifest["cargoProfile"] == "release"),
        UNAVAILABLE,
    )?;
    let input_hash = manifest["buildInputsHash"].as_str().ok_or_else(unavailable)?;
    let hex = input_hash.strip_prefix("sha256:").ok_or_else(unavailable)?;
    need(
        manifest["buildInputs"]["sha256"] == input_hash
            && manifest["buildId"] == format!("ggpv-build-1-{hex}"),
        UNAVAILABLE,
    )
}

fn checked_binary(mut file: File, metadata: &Value) -> Result<File> {
    let descriptor = &metadata["binary"];
    let size = io_result(file.metadata())?.len();
    need(size <= MAX_LIBRARY && descriptor["sizeBytes"].as_u64() == Some(size), UNAVAILABLE)?;
    let mut digest = Sha256::new();
    let mut remaining = size;
    let mut buffer = [0u8; 65536];
    while remaining != 0 {
        let take = remaining.min(buffer.len() as u64) as usize;
        io_result(file.read_exact(&mut buffer[..take]))?;
        digest.update(&buffer[..take]);
        remaining -= take as u64;
    }
    need(io_result(file.read(&mut buffer[..1]))? == 0, UNAVAILABLE)?;
    need(descriptor["sha256"] == format!("sha256:{:x}", digest.finalize()), UNAVAILABLE)?;
    let imports = pe::verify(&mut file, size, &EXPORTS)?;
    let policy = parse(POLICY, 16 * 1024).map_err(|_| unavailable())?;
    let target_policy = &policy["targets"][TARGET];
    let direct = names(&target_policy["direct"])?;
    let delay = names(&target_policy["delay"])?;
    need(imports.direct.is_subset(&direct) && imports.delay.is_subset(&delay), UNAVAILABLE)?;
    let observed: BTreeSet<_> = imports.direct.union(&imports.delay).cloned().collect();
    let declared = names(&metadata["systemImports"])?;
    need(declared == observed, UNAVAILABLE)?;
    io_result(file.rewind())?;
    Ok(file)
}

fn names(value: &Value) -> Result<BTreeSet<String>> {
    let listed = value.as_array().ok_or_else(unavailable)?;
    let declared = listed.iter()
        .map(|name| name.as_str().map(str::to_ascii_lowercase).ok_or_else(unavailable))
        .collect::<Result<BTreeSet<_>>>()?;
    // 清单只报告实际依赖。大小写归一后有重复项同样拒绝。
    need(declared.len() == listed.len(), UNAVAILABLE)?;
    Ok(declared)
}

fn read_matching(path: &Path, length: &Value, expected_hash: &Value, max: usize) -> Result<Vec<u8>> {
    let file = open_bound(path)?;
    let size = io_result(file.metadata())?.len();
    need(size <= max as u64 && length.as_u64() == Some(size), UNAVAILABLE)?;
    let mut bytes = Vec::with_capacity(size as usize);
    io_result(file.take(size + 1).read_to_end(&mut bytes))?;
    need(bytes.len() as u64 == size && *expected_hash == sha256(&bytes), UNAVAILABLE)?;
    Ok(bytes)
}

fn checked_json(kind: Contract, bytes: &[u8], max: usize) -> Result<Value> {
    let value = parse(bytes, max).map_err(|_| unavailable())?;
    contracts::check(kind, &value).map_err(|_| unavailable())?;
    Ok(value)
}

fn bind_directory(path: &Path) -> Result<File> {
    directory_lease(path).map_err(|_| unavailable())
}

fn require_local_root(path: &Path) -> Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }

    let mut components = path.components();
    let drive = match components.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return Err(unavailable()),
        },
        _ => return Err(unavailable()),
    };
    need(components.next() == Some(Component::RootDir), UNAVAILABLE)?;
    need(components.all(|part| matches!(part, Component::Normal(_))), UNAVAILABLE)?;
    let root = format!("{}:\\", char::from(drive));
    let wide: Vec<u16> = std::ffi::OsStr::new(&root).encode_wide().chain(Some(0)).collect();
    // 与原生组件现有路径合同一致，已启动发行资源使用本地固定卷。
    need(unsafe { GetDriveTypeW(wide.as_ptr()) } == 3, UNAVAILABLE)
}

fn open_bound(path: &Path) -> Result<File> {
    let file = open_read_bound(path).map_err(|_| unavailable())?;
    // 打开后从同一文件句柄确认不是重解析对象。
    need(io_result(file.metadata())?.file_attributes() & 0x400 == 0, UNAVAILABLE)?;
    Ok(file)
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn unavailable() -> Fault {
    Fault::new(UNAVAILABLE)
}

fn io_result<T>(value: std::io::Result<T>) -> Result<T> {
    value.map_err(|_| unavailable())
}
