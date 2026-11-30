// 只有受控打包作业能向编译期提供发行计划，运行时没有覆盖入口。
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

const ENV: [&str; 3] = ["GG_EDITOR_PV_PLAN_FILE", "GG_EDITOR_PV_PLAN_SHA256", "GG_EDITOR_PV_PIN_FILE"];
const HEADER: &str = "../../plugin-verifier/include/gg_plugin_verifier.h";
const POLICY: &str = "src/plugin/contracts/system-import-policy.json";
const LIMIT: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    format: String,
    distribution_id: String,
    channel: String,
    target_triple: String,
    host_profile: String,
    pin_sha256: String,
    abi_header_sha256: String,
    import_policy_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pin {
    format: String,
    distribution_id: String,
    channel: String,
    target_triple: String,
    manifest_sha256: String,
    manifest_size_bytes: u32,
    abi_header_sha256: String,
}

pub(crate) fn generate() {
    for key in ENV {
        println!("cargo:rerun-if-env-changed={key}");
    }
    for file in [HEADER, POLICY] {
        println!("cargo:rerun-if-changed={file}");
    }

    let binding = match ENV.map(env::var_os) {
        [None, None, None] => "None".to_string(),
        [Some(plan), Some(digest), Some(pin)] => {
            let plan = PathBuf::from(plan);
            let pin = PathBuf::from(pin);
            let digest = digest.to_str().expect("发行计划摘要必须是 UTF-8");
            generate_bound(&plan, digest, &pin)
        }
        _ => panic!("插件核验器发行计划、摘要和 pin 必须同时提供"),
    };
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("缺少 Cargo OUT_DIR"));
    fs::write(
        output.join("ggpv_host_binding.rs"),
        format!("const COMPILED: Option<HostVerifierBinding> = {binding};\n"),
    ).expect("无法生成宿主插件核验器绑定");
}

fn generate_bound(plan_path: &Path, digest: &str, pin_path: &Path) -> String {
    ensure_same_stage(plan_path, pin_path);
    let plan_bytes = read_plan_file(plan_path);
    assert!(sha256(&plan_bytes) == digest, "插件核验器发行计划摘要不符");
    let plan: Plan = serde_json::from_slice(&plan_bytes).expect("插件核验器发行计划格式无效");
    let pin_bytes = read_plan_file(pin_path);
    assert!(sha256(&pin_bytes) == plan.pin_sha256, "插件核验器 pin 摘要不符");
    let pin: Pin = serde_json::from_slice(&pin_bytes).expect("插件核验器 pin 格式无效");
    verify(&plan, &pin);
    // 生成文件只包含独立校核后的常量和字节数组，不引用外部文件的 Rust 文本。
    format!(
        "Some(HostVerifierBinding {{ pin: &{:?}, distribution_id: {:?}, channel: {:?}, \
         target_triple: {:?}, import_policy_sha256: {:?} }})",
        pin_bytes, plan.distribution_id, plan.channel, plan.target_triple, plan.import_policy_sha256
    )
}

fn ensure_same_stage(plan: &Path, pin: &Path) {
    assert!(
        plan.is_absolute() && pin.is_absolute()
            && plan.file_name().and_then(|name| name.to_str()) == Some("editor-verifier-package-plan.json")
            && pin.file_name().and_then(|name| name.to_str()) == Some("plugin-verifier-install-pin.json")
            && plan.parent() == pin.parent(),
        "插件核验器构建输入必须使用同一作业目录和约定文件名"
    );
}

fn read_plan_file(path: &Path) -> Vec<u8> {
    let name = path.to_str().filter(|name| !name.contains(['\r', '\n']))
        .expect("插件核验器作业路径无效");
    println!("cargo:rerun-if-changed={name}");
    let entry = fs::symlink_metadata(path).expect("无法查验插件核验器作业输入");
    assert!(entry.is_file(), "作业输入不得使用链接或非普通文件");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert!(entry.file_attributes() & 0x400 == 0, "作业输入不得使用重解析点");
    }
    let input = fs::File::open(path).expect("无法读取插件核验器作业输入");
    assert!(input.metadata().is_ok_and(|m| m.is_file()), "作业输入必须为普通文件");
    let mut bytes = Vec::new();
    input.take((LIMIT + 1) as u64).read_to_end(&mut bytes).expect("无法读取插件核验器作业数据");
    assert!((1..=LIMIT).contains(&bytes.len()), "插件核验器作业数据超过大小限制");
    bytes
}

fn verify(plan: &Plan, pin: &Pin) {
    let target = env::var("TARGET").expect("缺少 Cargo TARGET");
    let cargo_profile = env::var("PROFILE").expect("缺少 Cargo PROFILE");
    let profile = match cargo_profile.as_str() {
        "debug" => "dev",
        "release" => "release",
        _ => panic!("当前 Cargo profile 不支持绑定插件核验器"),
    };
    let header = sha256(include_bytes!("../../../plugin-verifier/include/gg_plugin_verifier.h"));
    let policy = sha256(include_bytes!("../src/plugin/contracts/system-import-policy.json"));
    assert!(
        plan.format == "gamegen-editor-verifier-package-plan/1"
            && pin.format == "gamegen-plugin-verifier-install-pin/1"
            && is_identifier(&plan.distribution_id)
            && pin.distribution_id == plan.distribution_id
            && matches!(plan.channel.as_str(), "development" | "editor-release")
            && pin.channel == plan.channel
            && matches!(target.as_str(), "x86_64-pc-windows-msvc" | "aarch64-linux-android")
            && plan.target_triple == target
            && pin.target_triple == target
            && plan.host_profile == profile
            && (plan.channel != "editor-release" || profile == "release")
            && pin.abi_header_sha256 == header
            && plan.abi_header_sha256 == header
            && plan.import_policy_sha256 == policy
            && is_sha256(&pin.manifest_sha256)
            && (1..=262144).contains(&pin.manifest_size_bytes),
        "插件核验器发行计划、pin 与当前宿主输入不一致"
    );
}

fn is_identifier(value: &str) -> bool {
    value.len() <= 96
        && value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn is_sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
