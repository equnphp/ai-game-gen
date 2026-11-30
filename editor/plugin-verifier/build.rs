// 开发者构建合同：绑定模式核验冻结的构建输入并派生 77 字节构建 ID；其余路径只放行开发配置。
// 最终组件打包与宿主加载由外部各自负责；本脚本不声明审计“计划动作 vs 实际执行”，
// 只核验输入记录本身与本地锚点文件。计划环境中的自指身份条目只允许合同固定占位。
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{env, fs, io::Read, path::PathBuf};

// 按路径复用运行时的严格 JSON 访问器（重复键/NUL/BOM/超深结构），实现保持原样不改动。
#[path = "src/strict.rs"]
mod strict;

/// 绑定输入文件的读取上限：16 MiB。
const MAX_INPUTS: usize = 16 * 1024 * 1024;
/// 合同摘要格式：sha256: 前缀 + 64 位小写十六进制。
const DIGEST_PREFIX: &str = "sha256:";
/// 构建 ID 前缀 13 字节 + 小写十六进制摘要 64 字节 = 77 字节。
const BUILD_ID_PREFIX: &[u8] = b"ggpv-build-1-";
/// 合同支持的目标三元组；不受支持或自定义目标一律拒绝。
const SUPPORTED_TARGETS: [&str; 2] = ["x86_64-pc-windows-msvc", "aarch64-linux-android"];
/// 参与哈希核验并需要追踪变化的本地锚点文件。
const LOCAL_FILES: [&str; 3] = ["Cargo.toml", "Cargo.lock", "include/gg_plugin_verifier.h"];
/// 计划环境自指身份条目只允许的合同固定值，禁止任何自由 ID 覆盖。
const SELF_REFERENTIAL_ENV: [(&str, &str); 3] = [
    ("GG_PV_IDENTITY_MODE", "bound"),
    ("GG_PV_BUILD_INPUTS_FILE", "@ggpv-build-inputs"),
    ("GG_PV_BUILD_INPUTS_SHA256", "@ggpv-build-inputs-sha256"),
];

struct NoExternal;

impl jsonschema::Retrieve for NoExternal {
    fn retrieve(
        &self,
        _uri: &jsonschema::Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        // 冻结 Schema 不允许任何外部引用解析（无网络、无文件抓取）。
        Err("external schema disabled".into())
    }
}

fn main() {
    // 追踪三个身份环境变量与全部参与核验的本地文件。
    println!("cargo:rerun-if-env-changed=GG_PV_IDENTITY_MODE");
    println!("cargo:rerun-if-env-changed=GG_PV_BUILD_INPUTS_FILE");
    println!("cargo:rerun-if-env-changed=GG_PV_BUILD_INPUTS_SHA256");
    println!("cargo:rerun-if-changed=contracts/build-inputs.schema.json");
    println!("cargo:rerun-if-changed=src/strict.rs");
    for local in LOCAL_FILES {
        println!("cargo:rerun-if-changed={local}");
    }

    if let Err(message) = run() {
        // 构建脚本以非零退出终止编译；错误信息用中文说明拒绝原因。
        panic!("插件核验器构建身份被拒绝：{message}");
    }
}

fn run() -> Result<(), String> {
    // 三个身份变量按 OS 字符串读取：非 Unicode 显式拒绝，绝不静默当作未设置。
    let mode = var_unicode("GG_PV_IDENTITY_MODE")?;
    let inputs_file = var_unicode("GG_PV_BUILD_INPUTS_FILE")?;
    let inputs_sha256 = var_unicode("GG_PV_BUILD_INPUTS_SHA256")?;
    // 路径会写入 Cargo directive，明确拒绝非 UTF-8 与 CR/LF 注入。
    if let Some(path) = &inputs_file {
        if path.contains('\r') || path.contains('\n') {
            return Err("GG_PV_BUILD_INPUTS_FILE 不允许包含 CR/LF".to_owned());
        }
    }
    let has_inputs = inputs_file.is_some() || inputs_sha256.is_some();
    let profile = env::var("PROFILE").map_err(|_| "缺少 Cargo 提供的 PROFILE".to_owned())?;
    let target = env::var("TARGET").map_err(|_| "缺少 Cargo 提供的 TARGET".to_owned())?;
    let host = env::var("HOST").map_err(|_| "缺少 Cargo 提供的 HOST".to_owned())?;

    // PROFILE 只作族别互查，实际 dev/release 由受控构建入口按最终 Cargo 参数校核。
    let declared_profile = match profile.as_str() {
        "debug" => "dev",
        "release" => "release",
        other => return Err(format!("不支持的构建档 {other}")),
    };
    // 只支持合同列出的目标三元组。
    if !SUPPORTED_TARGETS.contains(&target.as_str()) {
        return Err(format!("不支持的目标三元组 {target}"));
    }

    match mode.as_deref() {
        // 未声明模式且未提供任何输入：仅开发档默认进入无身份开发构建。
        None if !has_inputs => {
            if declared_profile != "dev" {
                return Err("无身份的开发产物禁止构建发布配置".to_owned());
            }
            write_identity(None)
        }
        // 未声明模式但出现任一输入：必须显式声明 bound，拒绝静默绑定。
        None => Err("检测到构建输入但未显式声明 GG_PV_IDENTITY_MODE=bound".to_owned()),
        // 无身份开发模式：只允许开发档，且不得携带任何输入。
        Some("unbound-dev") => {
            if has_inputs {
                return Err("unbound-dev 模式不允许携带构建输入".to_owned());
            }
            if declared_profile != "dev" {
                return Err("unbound-dev 仅允许开发档".to_owned());
            }
            write_identity(None)
        }
        // 绑定模式：输入文件与期望摘要必须成对提供，缺失或只有其一都拒绝。
        Some("bound") => {
            let (Some(file), Some(expected)) = (&inputs_file, &inputs_sha256) else {
                return Err(
                    "bound 模式需要同时提供 GG_PV_BUILD_INPUTS_FILE 与 GG_PV_BUILD_INPUTS_SHA256"
                        .to_owned(),
                );
            };
            // 复用核验函数返回的已验证十六进制派生 ID，避免重复计算同一摘要。
            let hex = verify_inputs(file, expected, &target, &host, declared_profile)?;
            // 构建 ID 只能由已核验的小写十六进制摘要派生，没有任何自由覆盖入口。
            let mut build_id = [0u8; 77];
            build_id[..BUILD_ID_PREFIX.len()].copy_from_slice(BUILD_ID_PREFIX);
            build_id[BUILD_ID_PREFIX.len()..].copy_from_slice(hex.as_bytes());
            write_identity(Some(build_id))
        }
        Some(other) => Err(format!("未知的 GG_PV_IDENTITY_MODE：{other}")),
    }
}

/// 读取环境变量：未设置返回 None；存在但非 Unicode 显式拒绝，避免静默降级为未设置。
fn var_unicode(key: &str) -> Result<Option<String>, String> {
    match env::var_os(key) {
        None => Ok(None),
        Some(value) => value
            .into_string()
            .map(Some)
            .map_err(|_| format!("环境变量 {key} 不是有效 Unicode")),
    }
}

/// 读取并核验绑定输入：16 MiB 有界读取、严格解析、RFC 8785 精确规范字节、
/// 摘要按 sha256: 前缀格式与变量精确匹配；返回已核验的 64 位小写十六进制。
fn verify_inputs(
    file: &str,
    expected_digest: &str,
    target: &str,
    host: &str,
    declared_profile: &str,
) -> Result<String, String> {
    println!("cargo:rerun-if-changed={file}");
    // 有界读取：常规文件检查加 take(MAX_INPUTS + 1)，绝不先无界分配再限额。
    let mut handle =
        fs::File::open(file).map_err(|error| format!("无法读取构建输入文件 {file}：{error}"))?;
    let metadata = handle
        .metadata()
        .map_err(|error| format!("无法读取构建输入 {file} 的元数据：{error}"))?;
    if !metadata.is_file() {
        return Err(format!("构建输入 {file} 不是常规文件"));
    }
    let mut raw = Vec::new();
    (&mut handle)
        .take((MAX_INPUTS + 1) as u64)
        .read_to_end(&mut raw)
        .map_err(|error| format!("无法读取构建输入文件 {file}：{error}"))?;
    if raw.len() > MAX_INPUTS {
        return Err(format!("构建输入超过 {MAX_INPUTS} 字节上限"));
    }
    // 先经严格解析器拒绝重复键/NUL/BOM/超深结构，再要求 JCS 规范化结果与原始字节完全一致。
    let value =
        strict::parse(&raw, MAX_INPUTS).map_err(|_| "构建输入未通过严格 JSON 解析".to_owned())?;
    let canonical = serde_json_canonicalizer::to_vec(&value)
        .map_err(|_| "构建输入无法完成 RFC 8785 规范化".to_owned())?;
    if canonical != raw {
        return Err("构建输入不是 RFC 8785 精确规范字节".to_owned());
    }
    // 摘要与解析使用同一份字节；按合同 sha256: 前缀 + 64 位小写十六进制精确匹配。
    let verified = format!("{DIGEST_PREFIX}{:x}", Sha256::digest(&raw));
    if verified.as_str() != expected_digest {
        return Err(format!(
            "构建输入摘要与 GG_PV_BUILD_INPUTS_SHA256 不匹配，该变量必须为 {DIGEST_PREFIX} 加 64 位小写十六进制"
        ));
    }
    verify_record(&value, target, host, declared_profile)?;
    // 返回去掉前缀后的已核验十六进制，供构建 ID 派生复用，避免二次计算摘要。
    Ok(verified[DIGEST_PREFIX.len()..].to_owned())
}

/// 核验冻结 Schema、真实目标/宿主/构建档、本地锚点哈希与记录内排序唯一约束。
fn verify_record(
    value: &Value,
    target: &str,
    host: &str,
    declared_profile: &str,
) -> Result<(), String> {
    // 只编译这一份冻结 Schema，禁用一切外部引用。
    let schema: Value = serde_json::from_str(include_str!("contracts/build-inputs.schema.json"))
        .map_err(|error| format!("冻结 Schema 无法解析：{error}"))?;
    let validator = jsonschema::draft202012::options()
        .with_retriever(NoExternal)
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|error| format!("冻结 Schema 无法编译：{error}"))?;
    if !validator.is_valid(value) {
        return Err("构建输入不符合冻结 Schema".to_owned());
    }

    let text = |key: &str| {
        value[key]
            .as_str()
            .ok_or_else(|| format!("记录缺少字符串字段 {key}"))
    };
    // 声明的目标、宿主与构建档必须与本次真实构建完全一致。
    let record_target = text("targetTriple")?;
    if record_target != target {
        return Err(format!("记录目标 {record_target} 与实际 {target} 不一致"));
    }
    let record_host = text("toolchainHostTriple")?;
    if record_host != host {
        return Err(format!("记录宿主 {record_host} 与实际 {host} 不一致"));
    }
    let record_profile = text("cargoProfile")?;
    if record_profile != declared_profile {
        return Err(format!("记录构建档 {record_profile} 与实际 {declared_profile} 不一致"));
    }

    // 本地锚点文件哈希逐一比对。
    let anchored = [
        ("Cargo.toml", "cargoManifestSha256"),
        ("Cargo.lock", "cargoLockSha256"),
        ("include/gg_plugin_verifier.h", "abiHeaderSha256"),
    ];
    for (path, field) in anchored {
        let bytes =
            fs::read(path).map_err(|error| format!("无法读取本地文件 {path}：{error}"))?;
        let actual = format!("sha256:{:x}", Sha256::digest(&bytes));
        if text(field)? != actual {
            return Err(format!("记录字段 {field} 与 {path} 实际哈希不一致"));
        }
    }

    // 记录内部排序与唯一约束（严格升序即唯一）。
    ordered(&value["sourceFiles"], &["logicalPath"], "sourceFiles")?;
    ordered(&value["contractFiles"], &["logicalPath"], "contractFiles")?;
    ordered(
        &value["resolvedUnits"],
        &["packageId", "targetTriple", "unit"],
        "resolvedUnits",
    )?;
    for unit in value["resolvedUnits"]
        .as_array()
        .ok_or_else(|| "resolvedUnits 必须是数组".to_owned())?
    {
        ascending_strings(&unit["features"], "resolvedUnits.features")?;
    }
    ordered(&value["tools"], &["id"], "tools")?;
    ordered(&value["actions"], &["actionId"], "actions")?;
    for action in value["actions"]
        .as_array()
        .ok_or_else(|| "actions 必须是数组".to_owned())?
    {
        ordered(&action["environment"], &["name"], "actions.environment")?;
        ordered(&action["responseFiles"], &["logicalPath"], "actions.responseFiles")?;
        // 计划环境含自指身份条目时，只接受合同固定占位与 bound 模式，禁用自由 ID 覆盖。
        for entry in action["environment"]
            .as_array()
            .ok_or_else(|| "actions.environment 必须是数组".to_owned())?
        {
            let name = entry["name"]
                .as_str()
                .ok_or_else(|| "actions.environment 缺少字符串 name".to_owned())?;
            if name.eq_ignore_ascii_case("GG_PV_BUILD_ID") {
                return Err("计划不允许覆盖由真实构建输入派生的构建 ID".into());
            }
            if let Some((_, required)) = SELF_REFERENTIAL_ENV.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)) {
                if entry["value"].as_str() != Some(*required) {
                    return Err(format!("计划环境条目 {name} 只允许合同固定值 {required}"));
                }
            }
        }
    }
    Ok(())
}

/// 按 ASCII（字节序）严格升序校验对象数组的多键排序。
fn ordered(items: &Value, keys: &[&str], description: &str) -> Result<(), String> {
    let items = items
        .as_array()
        .ok_or_else(|| format!("{description} 必须是数组"))?;
    let mut previous: Option<Vec<&str>> = None;
    for item in items {
        let mut current = Vec::with_capacity(keys.len());
        for key in keys {
            let field = item
                .get(*key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{description} 缺少字符串字段 {key}"))?;
            current.push(field);
        }
        if let Some(prev) = &previous {
            if prev.as_slice() >= current.as_slice() {
                return Err(format!("{description} 未按升序去重排列"));
            }
        }
        previous = Some(current);
    }
    Ok(())
}

/// 按 ASCII（字节序）严格升序校验字符串数组。
fn ascending_strings(items: &Value, description: &str) -> Result<(), String> {
    let items = items
        .as_array()
        .ok_or_else(|| format!("{description} 必须是数组"))?;
    let mut previous: Option<&str> = None;
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| format!("{description} 必须是字符串"))?;
        if previous.is_some_and(|prev| prev >= text) {
            return Err(format!("{description} 未按 ASCII 升序去重排列"));
        }
        previous = Some(text);
    }
    Ok(())
}

/// 每次全新生成 OUT_DIR/ggpv_build_identity.rs：Some 为 77 字节常量，None 表示无身份。
fn write_identity(build_id: Option<[u8; 77]>) -> Result<(), String> {
    let line = match build_id {
        // 77 字节全部为 ASCII，用字节串字面量固化；不内嵌任何原始源文件内容。
        Some(id) => {
            let text = std::str::from_utf8(&id).map_err(|_| "构建 ID 必须是 ASCII".to_owned())?;
            format!("// 由 build.rs 每次全新生成，构建 ID 只能由已核验输入摘要派生。\npub(crate) const BUILD_ID: Option<[u8; 77]> = Some(*b\"{text}\");\n")
        }
        None => {
            "// 由 build.rs 每次全新生成，开发构建没有身份锚点。\npub(crate) const BUILD_ID: Option<[u8; 77]> = None;\n"
                .to_owned()
        }
    };
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").ok_or("缺少 Cargo 提供的 OUT_DIR")?);
    let generated = out_dir.join("ggpv_build_identity.rs");
    // 每次全新生成：fs::write 截断覆盖即可，无需先删除旧文件。
    fs::write(&generated, line).map_err(|error| format!("无法写入 {generated:?}：{error}"))
}
