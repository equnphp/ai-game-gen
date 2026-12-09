//! Android 通过事件线程桥固定安装代次，后台任务只消费已核材料。
use super::{assembler::AssembleFn, installation_index::{parse_current, parse_installation, InstallationIndex},
    worker::{AssemblerModule, Installation, RuntimePairOwned, TouchMaterialsOwned}, png_cook};
use crate::{android_entry, core_host::{self, apk_bridge::CookedImage}};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{any::Any, collections::{BTreeMap, BTreeSet}, fs, io::{Read, Seek, SeekFrom}, path::{Path, PathBuf}, sync::{Arc, Mutex, OnceLock}};

const RULE: &str = "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046";
const PROFILE: &str = "gg-wasm32-apk-main-touch-dev-1";
const ASSEMBLER: &str = "lib/arm64-v8a/libgg_android_player_assembler.so";
type Result<T> = std::result::Result<T, String>;

fn digest(v: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(v)) }
fn fail() -> String { "APK_INSTALLATION_INVALID".into() }
fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str> { v.get(name).and_then(Value::as_str).ok_or_else(fail) }

// 查询只接受当前已存在且证书摘要完整的身份；pending 不构造凭据。
// Java 的 status 每次先排队计算、再返回上一次完成的结果，因此首次调用总是 pending：
// 这里等待同一查询完成（最多约五秒），不重复发起创建。
fn signing_status() -> Result<Value> {
    let mut value = json!({"status":"pending"});
    for _ in 0..50 {
        let raw = android_entry::signing_identity_status_blocking().map_err(|_| "ANDROID_SIGNING_UNAVAILABLE")?;
        value = serde_json::from_str(&raw).map_err(|_| "ANDROID_SIGNING_UNAVAILABLE")?;
        if value.get("status") != Some(&json!("pending")) { break; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let valid = value.get("certificateSha256").and_then(Value::as_str)
        .and_then(|s| s.strip_prefix("sha256:"))
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    if value.get("status") != Some(&json!("ready")) || !valid { return Err("ANDROID_SIGNING_UNAVAILABLE".into()); }
    Ok(value)
}

// 暂存目录可写，每次重开仍核对路径、文件长度及摘要，不能信任旧缓存。
fn read_checked(root: &Path, path: &str, length: u64, expected: &str) -> Result<Vec<u8>> {
    if !root.is_absolute() || length > 268_435_456 { return Err(fail()); }
    let mut at = root.to_owned();
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." { return Err(fail()); }
        at.push(part);
        if fs::symlink_metadata(&at).map_err(|_| "APK_INSTALLATION_MISSING")?.file_type().is_symlink() { return Err(fail()); }
    }
    // 使用受控逐级 openat 防链接替换，摘要始终来自绑定到同一文件的句柄。
    let file = core_host::open_selected_file(&at).map_err(|_| "APK_INSTALLATION_MISSING")?;
    if !file.metadata().map_err(|_| fail())?.is_file() || file.metadata().map_err(|_| fail())?.len() != length { return Err(fail()); }
    let mut bytes = Vec::new();
    file.take(length + 1).read_to_end(&mut bytes).map_err(|_| fail())?;
    if bytes.len() as u64 != length || digest(&bytes) != expected { return Err("APK_INSTALLATION_HASH_MISMATCH".into()); }
    Ok(bytes)
}

// base APK 的 DEX 来自系统安装文件而非可写暂存目录。仅支持有界、单卷 ZIP；
// 根据中央目录读取指定成员，校验本地头并限制解压长度，最后对原字节做 SHA-256。
fn read_editor_dex(apk: &Path, logical: &str, expected_len: u64, expected_hash: &str, expected_names: &BTreeSet<String>) -> Result<Vec<u8>> {
    let name = logical.strip_prefix("editor-code/").ok_or_else(fail)?;
    if !name.starts_with("classes") || !name.ends_with(".dex") || name.contains('/') || expected_len > 268_435_456 { return Err(fail()); }
    let mut file = core_host::open_selected_file(apk).map_err(|_| "APK_INSTALLATION_MISSING")?;
    let size = file.metadata().map_err(|_| fail())?.len();
    let tail_len = size.min(65_557) as usize;
    file.seek(SeekFrom::Start(size - tail_len as u64)).map_err(|_| fail())?;
    let mut tail = vec![0u8; tail_len]; file.read_exact(&mut tail).map_err(|_| fail())?;
    let le16 = |b: &[u8], n: usize| -> Result<u16> { Ok(u16::from_le_bytes(b.get(n..n+2).ok_or_else(fail)?.try_into().map_err(|_|fail())?)) };
    let le32 = |b: &[u8], n: usize| -> Result<u32> { Ok(u32::from_le_bytes(b.get(n..n+4).ok_or_else(fail)?.try_into().map_err(|_|fail())?)) };
    let pos = (0..tail.len().saturating_sub(21)).rev().find(|&i| tail.get(i..i+4)==Some(b"PK\x05\x06") &&
        le16(&tail,i+20).is_ok_and(|n| i+22+n as usize==tail.len())).ok_or_else(fail)?;
    if le16(&tail,pos+4)? != 0 || le16(&tail,pos+6)? != 0 || le16(&tail,pos+8)? != le16(&tail,pos+10)? { return Err(fail()); }
    let count = le16(&tail,pos+10)? as usize;
    let cd_size = le32(&tail,pos+12)? as usize;
    let cd_offset = le32(&tail,pos+16)? as u64;
    if count == 65_535 || cd_size == u32::MAX as usize || cd_offset == u32::MAX as u64 { return Err(fail()); }
    if cd_size > 33_554_432 || cd_offset.checked_add(cd_size as u64).is_none_or(|v|v > size - tail_len as u64 + pos as u64) { return Err(fail()); }
    file.seek(SeekFrom::Start(cd_offset)).map_err(|_| fail())?;
    let mut cd = vec![0u8; cd_size]; file.read_exact(&mut cd).map_err(|_| fail())?;
    let mut cursor=0usize; let mut found=None; let mut dex_names=BTreeSet::new();
    for _ in 0..count {
        if cd.get(cursor..cursor+4)!=Some(b"PK\x01\x02") { return Err(fail()); }
        let flags=le16(&cd,cursor+8)?; let method=le16(&cd,cursor+10)?;
        let compressed=le32(&cd,cursor+20)? as u64; let uncompressed=le32(&cd,cursor+24)? as u64;
        let n=le16(&cd,cursor+28)? as usize; let extra=le16(&cd,cursor+30)? as usize; let comment=le16(&cd,cursor+32)? as usize;
        if le16(&cd,cursor+34)? != 0 { return Err(fail()); }
        let local=le32(&cd,cursor+42)? as u64;
        let entry_name=cd.get(cursor+46..cursor+46+n).ok_or_else(fail)?;
        if let Ok(s)=std::str::from_utf8(entry_name) {
            if s == "classes.dex" || s.strip_prefix("classes").and_then(|s|s.strip_suffix(".dex"))
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|c|c.is_ascii_digit())) {
                if !dex_names.insert(s.to_owned()) { return Err(fail()); }
            }
        }
        if entry_name==name.as_bytes() {
            if found.is_some() || flags & 1 != 0 || ![0,8].contains(&method) || uncompressed!=expected_len || compressed>268_435_456 { return Err(fail()); }
            found=Some((flags,method,compressed,local));
        }
        cursor=cursor.checked_add(46+n+extra+comment).filter(|v|*v<=cd.len()).ok_or_else(fail)?;
    }
    if cursor!=cd.len() || &dex_names!=expected_names { return Err(fail()); }
    let (flags,method,compressed,local)=found.ok_or("APK_INSTALLATION_MISSING")?;
    file.seek(SeekFrom::Start(local)).map_err(|_| fail())?;
    let mut header=[0u8;30]; file.read_exact(&mut header).map_err(|_|fail())?;
    if &header[..4]!=b"PK\x03\x04" || le16(&header,6)?!=flags || le16(&header,8)?!=method { return Err(fail()); }
    let n=le16(&header,26)? as usize; let extra=le16(&header,28)? as u64;
    if n!=name.len() { return Err(fail()); }
    let mut local_name=vec![0;n]; file.read_exact(&mut local_name).map_err(|_|fail())?;
    if local_name!=name.as_bytes() { return Err(fail()); }
    let data_start=local.checked_add(30+n as u64+extra).ok_or_else(fail)?;
    if data_start.checked_add(compressed).is_none_or(|v|v>cd_offset) { return Err(fail()); }
    file.seek(SeekFrom::Start(data_start)).map_err(|_| fail())?;
    let compressed_file=file.take(compressed);
    let mut out=Vec::new();
    if method==0 { compressed_file.take(expected_len+1).read_to_end(&mut out).map_err(|_|fail())?; }
    else { flate2::read::DeflateDecoder::new(compressed_file).take(expected_len+1).read_to_end(&mut out).map_err(|_|fail())?; }
    if out.len() as u64!=expected_len || digest(&out)!=expected_hash { return Err("APK_INSTALLATION_HASH_MISMATCH".into()); }
    Ok(out)
}

// 暂定角色可引用文件路径或含路径的对象；不接受只声明角色而没有同代文件引用。
fn references(v: &Value, known: &BTreeMap<String, super::installation_index::FileRecord>, out: &mut BTreeSet<String>) {
    match v {
        Value::String(s) => { if known.contains_key(s) { out.insert(s.clone()); } },
        Value::Array(a) => for x in a { references(x, known, out); },
        Value::Object(o) => for x in o.values() { references(x, known, out); },
        _ => (),
    }
}
fn read_role_map(index: &InstallationIndex) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut result = BTreeMap::new();
    for (role, value) in &index.roles {
        let mut refs = BTreeSet::new();
        references(value, &index.files, &mut refs);
        if refs.is_empty() { return Err("APK_INSTALLATION_ROLE_MISSING".into()); }
        result.insert(role.clone(), refs);
    }
    Ok(result)
}

pub(crate) struct AndroidInstallation;
pub(crate) struct Staged {
    root: PathBuf, native: PathBuf, editor_apk: PathBuf, editor_dex_names: BTreeSet<String>, index: InstallationIndex, index_sha256: String,
    roles: BTreeMap<String, BTreeSet<String>>, credential: Option<Value>,
    module: Arc<dyn Any + Send + Sync>, entry: AssembleFn, assembler_hash: [u8; 32], assembler_build: String,
}
static SELECTED: OnceLock<Mutex<Option<Arc<Staged>>>> = OnceLock::new();

// 临时目录仅由本次调用持有；所有核验完成前不能成为正式代次。
struct StageDirectory { path: PathBuf, destination: PathBuf, temporary: bool }
impl StageDirectory {
    fn new(path: PathBuf, generation: &str) -> Result<Self> {
        let parent = path.parent().ok_or_else(fail)?;
        let name = path.file_name().and_then(|v| v.to_str()).ok_or_else(fail)?;
        let prefix = format!(".apk-stage-{generation}-");
        let temporary = name.strip_prefix(&prefix).is_some_and(|suffix| !suffix.is_empty());
        if !path.is_absolute() || parent.file_name().and_then(|v|v.to_str()) != Some("apk-export") ||
            (!temporary && name != generation) ||
            !fs::symlink_metadata(&path).is_ok_and(|m|m.is_dir() && !m.file_type().is_symlink()) {
            return Err(fail());
        }
        Ok(Self { destination: parent.join(generation), path, temporary })
    }
    fn publish(&mut self) -> Result<PathBuf> {
        if self.temporary {
            use std::os::unix::ffi::OsStrExt;
            let source = std::ffi::CString::new(self.path.as_os_str().as_bytes()).map_err(|_| fail())?;
            let dest = std::ffi::CString::new(self.destination.as_os_str().as_bytes()).map_err(|_| fail())?;
            // RENAME_NOREPLACE 保证并发时不覆盖其他已存在的代次；内核不支持时安全拒绝。
            let status = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, source.as_ptr(),
                libc::AT_FDCWD, dest.as_ptr(), 1u32) };
            if status != 0 { return Err("APK_INSTALLATION_PUBLISH_FAILED".into()); }
            self.temporary = false;
            self.path = self.destination.clone();
        }
        // 后续逐级安全读取不允许经过 /data/user/0 这类链接，返回规范路径。
        std::fs::canonicalize(&self.path).map_err(|_| "APK_INSTALLATION_PUBLISH_FAILED".into())
    }
}
impl Drop for StageDirectory {
    fn drop(&mut self) {
        if self.temporary {
            // 只清理由本次调用创建且名称已约束的临时目录，不触碰正式代次。
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

impl AndroidInstallation {
    /// 后台调用通过事件线程桥访问 Activity；不在持锁期间等待事件队列。
    pub(crate) fn stage() -> Result<Arc<Staged>> {
        let raw = android_entry::apk_export_index_blocking()?;
        let current = parse_current(raw.as_bytes())?;
        // 安装材料的核验不依赖签名身份：没有身份时仍可固定代次，导出前才要求身份可用。
        let credential = signing_status().ok();
        {
            let selected = SELECTED.get_or_init(|| Mutex::new(None)).lock().map_err(|_| fail())?;
            if let Some(existing) = selected.as_ref() {
                if existing.index.generation != current.generation || existing.index_sha256 != current.sha256 {
                    return Err("APK_INSTALLATION_GENERATION_CHANGED".into());
                }
                // 签名身份新建或变化后按同一代次重新固定，不沿用旧凭据。
                if existing.credential == credential {
                    return Ok(existing.clone());
                }
            }
        }
        // 以下进度行写入 logcat（RustStderrStdout），用于设备上定位固定失败在哪一步。
        eprintln!("apk-install: staging generation {}", current.generation);
        let mut directory = StageDirectory::new(PathBuf::from(android_entry::stage_apk_export_blocking(&current.generation)?), &current.generation)?;
        eprintln!("apk-install: staged directory ready");
        // Java 返回的是 /data/user/0/... 形式的路径，其中 /data/user/0 是指向 /data/data 的链接；
        // 逐级 openat 禁止经过链接，因此读取前先取规范路径（发布 rename 仍使用原路径）。
        let root = std::fs::canonicalize(&directory.path).map_err(|_| fail())?;
        let installation = read_checked(&root, "installation.json", current.bytes, &current.sha256)?;
        let index = parse_installation(&current, &installation)?;
        eprintln!("apk-install: installation verified");
        if index.value["targetRulesetHash"] != RULE || index.value["runtimeProfileId"] != PROFILE { return Err(fail()); }
        let roles = read_role_map(&index)?;
        eprintln!("apk-install: roles verified");
        let native = core_host::installed_directory()?;
        // sourceDir 由事件线程的 ApplicationInfo 提供，不能从安装清单或可写目录获取。
        eprintln!("apk-install: native directory ready");
        let editor_apk = PathBuf::from(android_entry::editor_apk_source_blocking()?);
        if !editor_apk.is_absolute() { return Err(fail()); }
        let editor_dex_names: BTreeSet<String> = index.files.values().filter(|row|row.storage=="editor_dex")
            .map(|row|row.path.strip_prefix("editor-code/").map(str::to_owned).ok_or_else(fail))
            .collect::<Result<_>>()?;
        if editor_dex_names.is_empty() { return Err(fail()); }
        let read = |path: &str| -> Result<Vec<u8>> {
            let row = index.files.get(path).ok_or_else(fail)?;
            match row.storage.as_str() {
                "native_library" => {
                    let name = path.strip_prefix("lib/arm64-v8a/").ok_or_else(fail)?;
                    if name.contains('/') { return Err(fail()); }
                    read_checked(&native, name, row.bytes, &row.sha256)
                },
                "apk_asset" => read_checked(&root.join("files"), path, row.bytes, &row.sha256),
                "editor_dex" => read_editor_dex(&editor_apk, path, row.bytes, &row.sha256, &editor_dex_names),
                _ => Err(fail()),
            }
        };
        index.verify_files(read)?;
        // 安装角色必须绑定当前 Core 的真实 bundle，而不是只比对可写清单文字。
        let bundle=core_host::parse_bound_json(android_entry::bundle_bytes().map_err(|_|fail())?, 1_048_576).map_err(|_|fail())?;
        if bundle["manifestVersion"]!="gg-native-runtime-bundle-2" || bundle["platform"]!="android-arm64-v8a" ||
            bundle["buildId"]!=index.roles["sourceReader"]["build"] { return Err(fail()); }
        for (id,path) in [("CORE","lib/arm64-v8a/libggcore.so"),("ARTIFACT","lib/arm64-v8a/libggartifact.so")] {
            let matches:Vec<_>=bundle["libraries"].as_array().ok_or_else(fail)?.iter().filter(|row|row["id"]==id).collect();
            let file=index.files.get(path).ok_or_else(fail)?;
            if matches.len()!=1 || matches[0]["sha256"]!=file.sha256 || matches[0]["bytes"].as_str()!=Some(file.bytes.to_string().as_str()) { return Err(fail()); }
        }
        // 签名与验签角色身份覆盖其实际 DEX 路径、长度和摘要，避免跨代复用。
        for name in ["signerAdapter", "verifier"] {
            let role = index.roles.get(name).ok_or_else(fail)?;
            let paths = role["dexFiles"].as_array().ok_or_else(fail)?;
            let mut rows=Vec::new(); let mut names=BTreeSet::new();
            for path in paths {
                let path=path.as_str().ok_or_else(fail)?;
                let row=index.files.get(path).ok_or_else(fail)?;
                if row.storage!="editor_dex" { return Err(fail()); }
                names.insert(path.strip_prefix("editor-code/").ok_or_else(fail)?.to_owned());
                rows.push(json!({"path":path,"bytes":row.bytes,"sha256":row.sha256}));
            }
            if names!=editor_dex_names { return Err(fail()); }
            let identity=json!({"abi":role["abi"],"entry":role["entry"],"dexFiles":rows});
            if role["build"]!=digest(&serde_json::to_vec(&identity).map_err(|_|fail())?) { return Err(fail()); }
        }
        if !roles.get("assembler").is_some_and(|r| r.contains(ASSEMBLER)) { return Err(fail()); }
        let row = index.files.get(ASSEMBLER).ok_or_else(fail)?;
        let bytes = read(ASSEMBLER)?;
        let assembler_hash: [u8; 32] = Sha256::digest(&bytes).into();
        let build = text(index.roles.get("assembler").ok_or_else(fail)?, "build")?.to_owned();
        if !build.strip_prefix("gg-apk-asm-1-").is_some_and(|s| s.len()==64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) { return Err(fail()); }
        // 组装器 build ID 来自实际封存预像，同时核 ABI 合同与头文件身份。
        let evidence = read("provenance/apk-assembler.build-inputs.json")?;
        let doc = core_host::parse_bound_json(&evidence,8_388_608).map_err(|_|fail())?;
        let assembler_role=index.roles.get("assembler").ok_or_else(fail)?;
        let header:Vec<_>=doc["sourceFiles"].as_array().ok_or_else(fail)?.iter().filter(|row|
            row["path"].as_str().is_some_and(|p|p=="native/artifact/android_player/package_c.h" || p=="artifact/android_player/package_c.h" || p=="src/native/artifact/android_player/package_c.h")).collect();
        if serde_json::to_vec(&doc).map_err(|_|fail())? != evidence || doc["schema"]!="gg-apk-assembler-build-inputs/1" ||
            doc["hostPlatform"]!="android-arm64" || doc["contractSha256"]!=assembler_role["contractSha256"] ||
            header.len()!=1 || header[0]["sha256"]!=assembler_role["headerSha256"] ||
            build != format!("gg-apk-asm-1-{}",digest(&evidence).strip_prefix("sha256:").ok_or_else(fail)?) ||
            !bytes.windows(build.len()).any(|w|w==build.as_bytes()) { return Err(fail()); }
        let path = native.join("libgg_android_player_assembler.so");
        let module = core_host::load_assembler(&path, row.sha256.strip_prefix("sha256:").ok_or_else(fail)?)?;
        // 加载器已在同一已核 FD 上验证导出锚点；这里只解析固定锚点。
        let symbol = unsafe { libc::dlsym(module.handle() as *mut libc::c_void, c"gg_android_player_private_assemble_v1".as_ptr()) };
        if symbol.is_null() { return Err("APK_ASSEMBLER_SYMBOL_MISSING".into()); }
        let entry: AssembleFn = unsafe { std::mem::transmute(symbol) };
        let mut staged = Staged { root, native, editor_apk, editor_dex_names, index, index_sha256: current.sha256, roles, credential,
            module: Arc::new(module), entry, assembler_hash, assembler_build: build };
        // 构建输入、身份和本进程实际映射必须属于同一代，失败不缓存、不开放加工。
        eprintln!("apk-install: editor code verified");
        staged.cooker_build()?;
        eprintln!("apk-install: cooker verified");
        staged.runtime_pair()?;
        eprintln!("apk-install: runtime pair verified");
        staged.config_binding()?;
        eprintln!("apk-install: config binding verified");
        staged.root = directory.publish()?;
        let staged = Arc::new(staged);
        let mut selected = SELECTED.get_or_init(|| Mutex::new(None)).lock().map_err(|_| fail())?;
        if let Some(existing) = selected.as_ref()
            && (existing.index.generation != staged.index.generation || existing.index_sha256 != staged.index_sha256)
        {
            return Err("APK_INSTALLATION_GENERATION_CHANGED".into());
        }
        *selected = Some(staged.clone());
        Ok(staged)
    }
}

impl Staged {
    /// 已固定的安装代次名；供发布页显示离线就绪状态。
    pub(crate) fn generation(&self) -> &str { &self.index.generation }

    fn read(&self, path: &str) -> Result<Vec<u8>> {
        let row = self.index.files.get(path).ok_or_else(fail)?;
        match row.storage.as_str() {
            "native_library" => {
                let name=path.strip_prefix("lib/arm64-v8a/").ok_or_else(fail)?;
                if name.contains('/') { return Err(fail()); }
                read_checked(&self.native, name, row.bytes, &row.sha256)
            },
            "apk_asset" => read_checked(&self.root.join("files"), path, row.bytes, &row.sha256),
            "editor_dex" => read_editor_dex(&self.editor_apk, path, row.bytes, &row.sha256, &self.editor_dex_names),
            _ => Err(fail()),
        }
    }
    fn role_path(&self, role: &str, path: &str) -> Result<Vec<u8>> {
        if !self.roles.get(role).is_some_and(|v| v.contains(path)) { return Err("APK_INSTALLATION_ROLE_MISSING".into()); }
        self.read(path)
    }
    fn cooker_build(&self) -> Result<String> {
        use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
        fn exact(v: &Value, keys: &[&str]) -> bool {
            v.as_object().is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
        }
        fn hash_shape(v: &Value) -> bool {
            v.as_str().and_then(|s|s.strip_prefix("sha256:")).is_some_and(|s|s.len()==64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
        }
        const BINDING: &str = "provenance/apk-png-cooker.binding.json";
        const INPUTS: &str = "provenance/apk-png-cooker.build-inputs.json";
        const PRODUCER: &str = "lib/arm64-v8a/libgamegen_editor_native.so";
        let binding_bytes = self.role_path("cooker", BINDING)?;
        let inputs_bytes = self.role_path("cooker", INPUTS)?;
        let binding = core_host::parse_bound_json(&binding_bytes, 8_388_608).map_err(|_|fail())?;
        let inputs = core_host::parse_bound_json(&inputs_bytes, 8_388_608).map_err(|_|fail())?;
        if serde_json::to_vec(&binding).map_err(|_|fail())? != binding_bytes ||
            serde_json::to_vec(&inputs).map_err(|_|fail())? != inputs_bytes ||
            !exact(&binding, &["schema","generation","cookerBuild","buildInputs","identity"]) ||
            binding["schema"] != "gg-apk-png-cooker-binding/1" || binding["generation"] != self.index.generation ||
            !exact(&binding["buildInputs"], &["path","bytes","sha256"]) ||
            binding["buildInputs"]["path"] != INPUTS || binding["buildInputs"]["bytes"] != inputs_bytes.len() ||
            binding["buildInputs"]["sha256"] != digest(&inputs_bytes) { return Err(fail()); }
        let identity = &binding["identity"];
        let producer = &identity["producer"];
        if !exact(identity, &["format","hostPlatform","mode","recipeId","variant","buildInputsSha256","producer"]) ||
            identity["format"] != "gg-apk-png-cooker-identity/1" || identity["hostPlatform"] != "android-arm64" ||
            identity["mode"] != "rust_static_in_editor" || identity["recipeId"] != "gg-image-rgba8-1" ||
            identity["variant"] != "png-rgba8-whole-noresize-1" || identity["buildInputsSha256"] != digest(&inputs_bytes) ||
            !exact(producer, &["path","bytes","sha256"]) || producer["path"] != PRODUCER { return Err(fail()); }
        let producer_bytes = self.read(PRODUCER)?;
        if producer["bytes"] != producer_bytes.len() || producer["sha256"] != digest(&producer_bytes) { return Err(fail()); }
        // 地址取自当前 Rust 宿主本身；用真实映射来源与安装文件的设备号和 inode 绑定。
        let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
        if unsafe { libc::dladdr(Self::cooker_build as *const () as *const libc::c_void, info.as_mut_ptr()) } == 0 { return Err(fail()); }
        let info = unsafe { info.assume_init() };
        if info.dli_fname.is_null() || info.dli_fbase.is_null() { return Err(fail()); }
        let mapped_bytes = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_bytes();
        let mapped = Path::new(std::ffi::OsStr::from_bytes(mapped_bytes));
        let expected_path = self.native.join("libgamegen_editor_native.so");
        if mapped != expected_path { return Err(fail()); }
        let a = fs::metadata(mapped).map_err(|_|fail())?;
        let b = fs::metadata(&expected_path).map_err(|_|fail())?;
        if a.dev() != b.dev() || a.ino() != b.ino() { return Err(fail()); }
        // dladdr 只给路径，路径替换后不能证明旧映射同源；再读取内核映射的设备号和 inode。
        let address = Self::cooker_build as *const () as usize;
        let maps = fs::read_to_string("/proc/self/maps").map_err(|_|fail())?;
        let dev = b.dev();
        let expected_major = ((dev >> 8) & 0xfff) | ((dev >> 32) & 0xfffff000);
        let expected_minor = (dev & 0xff) | ((dev >> 12) & 0xffffff00);
        let mut matched = false;
        for line in maps.lines() {
            let mut fields = line.split_whitespace();
            let Some(range) = fields.next() else { continue };
            let _permissions = fields.next(); let _offset = fields.next();
            let Some(device) = fields.next() else { continue };
            let Some(inode) = fields.next() else { continue };
            let Some((lo,hi)) = range.split_once('-') else { continue };
            let (Ok(lo),Ok(hi)) = (usize::from_str_radix(lo,16),usize::from_str_radix(hi,16)) else { continue };
            if !(lo <= address && address < hi) { continue; }
            let Some((major,minor)) = device.split_once(':') else { return Err(fail()) };
            let (Ok(major),Ok(minor),Ok(inode)) = (u64::from_str_radix(major,16),u64::from_str_radix(minor,16),inode.parse::<u64>()) else { return Err(fail()) };
            if major != expected_major || minor != expected_minor || inode != b.ino() || inode == 0 { return Err(fail()); }
            matched = true;
            break;
        }
        if !matched { return Err(fail()); }
        let inputs_keys = ["schema","target","crate","recipeId","variant","cargoManifest","cargoLock","sourceFiles","toolFiles","packages","rustcActions","linkActions"];
        if !exact(&inputs, &inputs_keys) || inputs["schema"] != "gg-apk-png-cooker-build-inputs/1" ||
            inputs["target"] != "aarch64-linux-android" || inputs["crate"] != "gg-image-cooker" ||
            inputs["recipeId"] != identity["recipeId"] || inputs["variant"] != identity["variant"] { return Err(fail()); }
        for (key,path) in [("cargoManifest","editor-native/Cargo.toml"),("cargoLock","editor-native/Cargo.lock")] {
            let v = &inputs[key];
            if !exact(v,&["path","bytes","sha256"]) || v["path"] != path || !v["bytes"].as_u64().is_some_and(|n|n>0) || !hash_shape(&v["sha256"]) { return Err(fail()); }
        }
        for key in ["sourceFiles","toolFiles","packages","rustcActions","linkActions"] {
            if !inputs[key].as_array().is_some_and(|a|!a.is_empty()) { return Err(fail()); }
        }
        let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
        let file_record = |v: &Value| exact(v,&["path","bytes","sha256"]) && nonempty(&v["path"]) &&
            v["bytes"].as_u64().is_some_and(|n|n>0) && hash_shape(&v["sha256"]);
        let ordered = |items: &Vec<Value>, key: &str| {
            let mut prior: Option<&str> = None;
            for row in items {
                let Some(current) = row[key].as_str().filter(|s|!s.is_empty()) else { return false };
                if prior.is_some_and(|p|p.as_bytes() >= current.as_bytes()) { return false; }
                prior = Some(current);
            }
            true
        };
        let sources = inputs["sourceFiles"].as_array().ok_or_else(fail)?;
        if !ordered(sources,"path") || sources.iter().any(|v|!file_record(v)) { return Err(fail()); }
        let tools = inputs["toolFiles"].as_array().ok_or_else(fail)?;
        if !ordered(tools,"role") || tools.iter().any(|v| !exact(v,&["role","version","file"]) ||
            !nonempty(&v["role"]) || !nonempty(&v["version"]) || !file_record(&v["file"])) { return Err(fail()); }
        if inputs["packages"].as_array().ok_or_else(fail)?.iter().any(|v| {
            !exact(v,&["name","version","source","checksum","features","sourceFilesHash"]) ||
            !nonempty(&v["name"]) || !nonempty(&v["version"]) || !nonempty(&v["source"]) ||
            !hash_shape(&v["checksum"]) || !hash_shape(&v["sourceFilesHash"]) ||
            !v["features"].as_array().is_some_and(|a|a.iter().all(nonempty))
        }) { return Err(fail()); }
        for key in ["rustcActions","linkActions"] {
            let actions = inputs[key].as_array().ok_or_else(fail)?;
            if !ordered(actions,"output") || actions.iter().any(|v| {
                !exact(v,&["output","tool","argv","inputClosureSha256"]) ||
                !nonempty(&v["output"]) || !nonempty(&v["tool"]) || !hash_shape(&v["inputClosureSha256"]) ||
                !v["argv"].as_array().is_some_and(|a|!a.is_empty() && a.iter().all(nonempty))
            }) { return Err(fail()); }
        }
        // 构建记录的各文件与命令闭包由签名安装生产链封存，本模块不伪造重新构建验证。
        let actual = digest(&serde_json::to_vec(identity).map_err(|_|fail())?);
        let role = self.index.roles.get("cooker").ok_or_else(fail)?;
        if binding["cookerBuild"] != actual || role["cookerBuild"] != actual { return Err(fail()); }
        Ok(actual)
    }
    fn pair_json(&self) -> Result<(Vec<u8>, Value)> {
        let raw = self.role_path("runtimePair", "provenance/apk-game-runtime.pair.json")?;
        if self.index.value["runtimePairHash"] != digest(&raw) { return Err(fail()); }
        let p: Value = serde_json::from_slice(&raw).map_err(|_| fail())?;
        if p["profileId"] != PROFILE || p["profileHash"] != self.index.value["runtimeProfileHash"] ||
            p["runtimeBuild"] != self.index.value["runtimeBuild"] { return Err(fail()); }
        let rows=p["files"].as_array().ok_or_else(fail)?;
        for (name,path) in [("game-runtime.js","assets/game/runtime/game-runtime.js"),("game-runtime.wasm","assets/game/runtime/game-runtime.wasm")] {
            let candidates:Vec<_>=rows.iter().filter(|row|row["name"]==name).collect();
            let file=self.index.files.get(path).ok_or_else(fail)?;
            if candidates.len()!=1 || candidates[0]["bytes"]!=file.bytes ||
                candidates[0]["sha256"].as_str()!=file.sha256.strip_prefix("sha256:") { return Err(fail()); }
        }
        Ok((raw, p))
    }
}

struct Module { _pin: Arc<dyn Any + Send + Sync>, entry: AssembleFn, hash: [u8;32], build: String }
impl AssemblerModule for Module {
    fn entry(&self) -> AssembleFn { self.entry }
    fn sha256(&self) -> [u8;32] { self.hash }
    fn build_id(&self) -> String { self.build.clone() }
}

impl Installation for Staged {
    fn certificate(&self) -> Result<String> {
        let status = signing_status()?;
        if Some(status.clone()) != self.credential { return Err("ANDROID_SIGNING_UNAVAILABLE".into()); }
        Ok(status["certificateSha256"].as_str().ok_or("ANDROID_SIGNING_UNAVAILABLE")?.to_owned())
    }
    fn artifact_module(&self) -> Result<(PathBuf, String)> {
        let path = "lib/arm64-v8a/libggartifact.so";
        self.role_path("gameCompiler", path)?;
        let hash = self.index.files.get(path).ok_or_else(fail)?.sha256.strip_prefix("sha256:").ok_or_else(fail)?;
        Ok((self.native.join("libggartifact.so"), hash.to_owned()))
    }
    fn options(&self, export: &str) -> Result<Value> {
        Ok(json!({"targetProfileId":"apk-webview-v1","targetRulesetHash":RULE,"exportConfigDocumentId":export,
            "buildType":"debug","includeSourceMaps":false,"signingCredentialRef":self.credential.as_ref().ok_or("ANDROID_SIGNING_UNAVAILABLE")?}))
    }
    fn bridge_binding(&self) -> Result<Value> {
        let (raw,pair) = self.pair_json()?;
        let cooker = self.cooker_build()?;
        let compiler = text(self.index.roles.get("gameCompiler").ok_or_else(fail)?, "build")?;
        Ok(json!({"routeId":"gg-apk-webview-main-touch.dev.1","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,
            "runtimeProfileHash":self.index.value["runtimeProfileHash"],"runtimeBuild":text(&pair,"runtimeBuild")?,
            "runtimePairHash":digest(&raw),"compilerBuild":compiler,"cookerBuild":cooker}))
    }
    fn config_binding(&self) -> Result<Value> {
        let (raw,pair)=self.pair_json()?;
        let b=self.role_path("touchHost","provenance/apk-touch-host.binding.json")?;
        let value:Value=serde_json::from_slice(&b).map_err(|_|fail())?;
        if value["generation"]!=self.index.generation || value["runtimePairHash"]!=digest(&raw) ||
            value["runtimeBuild"]!=pair["runtimeBuild"] || value["runtimeProfileId"]!=PROFILE ||
            value["runtimeProfileHash"]!=self.index.value["runtimeProfileHash"] || value["targetRulesetHash"]!=RULE ||
            value["bridgeId"]!="gg-game-touch/1" || value["bridgeVersion"]!=1 ||
            value["scriptOrder"]!=json!(["runtime/game-runtime.js","host/apk-touch-core.js","host/apk-touch-host.js","host/apk-player-bootstrap.js"]) { return Err(fail()); }
        for (key,path) in [("touchCore","assets/game/host/apk-touch-core.js"),("touchHost","assets/game/host/apk-touch-host.js"),
            ("bootstrapEntry","assets/game/index.html"),("bootstrapScript","assets/game/host/apk-player-bootstrap.js")] {
            let file=self.index.files.get(path).ok_or_else(fail)?;
            if value[key]["path"]!=path || value[key]["bytes"]!=file.bytes || value[key]["sha256"]!=file.sha256 { return Err(fail()); }
        }
        Ok(json!({"schema":"gg-apk-main-touch-config-binding/1","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,
            "runtimeProfileHash":self.index.value["runtimeProfileHash"],"runtimeBuild":text(&pair,"runtimeBuild")?,
            "runtimePairHash":digest(&raw),"bridgeId":"gg-game-touch/1","bridgeVersion":1,
            "generation":self.index.generation,"touchHostBindingSha256":digest(&b)}))
    }
    fn cook(&self,r:&[u8],p:&[u8],m:&[u8],s:&[u8])->Result<CookedImage> {
        let v=png_cook::cook(r,p,m,s)?; Ok(CookedImage{descriptor:v.descriptor,rgba:v.rgba,preimage:v.preimage})
    }
    fn runtime_pair(&self) -> Result<RuntimePairOwned> {
        let (pair_bytes,pair)=self.pair_json()?;
        Ok(RuntimePairOwned{javascript:self.role_path("runtimeJS","assets/game/runtime/game-runtime.js")?,
            wasm:self.role_path("runtimeWasm","assets/game/runtime/game-runtime.wasm")?,pair_bytes,
            profile_hash:text(&pair,"profileHash")?.into(),build:text(&pair,"runtimeBuild")?.into()})
    }
    fn touch_materials(&self) -> Result<TouchMaterialsOwned> {
        let index=self.role_path("bootstrap","assets/game/index.html")?;
        let config_template=self.role_path("bootstrap","templates/apk-main-touch-game-config.template.json")?;
        let core=self.role_path("touchHost","assets/game/host/apk-touch-core.js")?;
        let host=self.role_path("touchHost","assets/game/host/apk-touch-host.js")?;
        let bootstrap=self.role_path("bootstrap","assets/game/host/apk-player-bootstrap.js")?;
        let binding_bytes=self.role_path("touchHost","provenance/apk-touch-host.binding.json")?;
        let mut installed_files=Vec::new();
        for role in ["playerDex","resourceModel","licenses","targetRuleset","bootstrap","touchHost","runtimeJS","runtimeWasm","runtimePair"] {
            for path in self.roles.get(role).ok_or_else(fail)? {
                let row=self.index.files.get(path).ok_or_else(fail)?;
                // 将安装清单中其他角色成员留在私有暂存区，不误送游戏投影。
                let include = match role {
                    "playerDex" => path == "classes.dex",
                    "resourceModel" => matches!(path.as_str(), "res/drawable/player_icon_mark.xml" | "res/mipmap-anydpi-v26/player_icon.xml" | "res/mipmap-mdpi-v4/player_icon.png" | "res/mipmap-hdpi-v4/player_icon.png" | "res/mipmap-xhdpi-v4/player_icon.png" | "res/mipmap-xxhdpi-v4/player_icon.png" | "res/mipmap-xxxhdpi-v4/player_icon.png"),
                    "licenses" => path.starts_with("assets/licenses/"),
                    "targetRuleset" => row.sha256 == RULE,
                    "bootstrap" => matches!(path.as_str(), "assets/game/index.html" | "assets/game/host/apk-player-bootstrap.js" | "templates/apk-main-touch-game-config.template.json"),
                    "touchHost" => matches!(path.as_str(), "assets/game/host/apk-touch-core.js" | "assets/game/host/apk-touch-host.js" | "provenance/apk-touch-host.binding.json"),
                    "runtimeJS" => path == "assets/game/runtime/game-runtime.js",
                    "runtimeWasm" => path == "assets/game/runtime/game-runtime.wasm",
                    "runtimePair" => path == "provenance/apk-game-runtime.pair.json",
                    _ => false,
                };
                if !include { continue; }
                installed_files.push((path.clone(),self.read(path)?,row.sha256.clone(),role.to_owned()));
            }
        }
        Ok(TouchMaterialsOwned{index,config_template,core,host,bootstrap,binding_bytes,installed_files})
    }
    fn assembler(&self) -> Result<Box<dyn AssemblerModule>> {
        // 作业持有同一个已核模块的 Arc，直至组装同步调用结束。
        Ok(Box::new(Module{_pin:self.module.clone(),entry:self.entry,hash:self.assembler_hash,build:self.assembler_build.clone()}))
    }
}
