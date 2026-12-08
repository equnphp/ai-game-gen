//! 受控开发包自带的投影由构建作业按原字节固定，普通安装不能从项目或样例包取得执行权限。
use crate::core_host::{CoreHost, open_selected_file, parse_bound_json};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const PROJECTION: &str = "h5-native-export-installation.json";
pub const RULESET: &str = "sha256:3fa6272466d4624013a8f24cb57f9ebd815a5ecddd379bd8a624e1c6282f81f5";
pub(crate) const WEBAUDIO_RULESET: &str =
    "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
mod webaudio;
pub const PUBLIC_E: &str =
    "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
pub fn hash(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Projection {
    schema: String,
    channel: String,
    host_platform: String,
    native_selection_sha256: String,
    native_installation_sha256: String,
    launch_policy: String,
    action: String,
    files: Vec<Entry>,
    pub build_binding: String,
    pub packager_build_inputs: String,
    pub native_selection_root: String,
    pub tool_root: String,
    pub runtime: String,
    pub licenses: String,
    pub ruleset: String,
    pub route_registration: String,
    pub registry_preimage: String,
    pub interpreter: Option<String>,
    pub entry: String,
    pub cooker_entry: Option<String>,
    pub compile_profile_registry: Option<String>,
}
pub(crate) struct Installation {
    pub root: PathBuf,
    pub projection: Projection,
    pub binding: Value,
    pub binding_bytes: Vec<u8>,
    files: BTreeMap<String, File>,
    _dirs: Vec<File>,
    _projection: File,
    projection_bytes: Vec<u8>,
    projection_hash: String,
    pub(crate) audio_compile_row: Option<Value>,
}

fn invalid() -> String {
    "H5_INSTALLATION_INVALID".into()
}
fn checked(ok: bool) -> Result<(), String> {
    if ok { Ok(()) } else { Err(invalid()) }
}

fn relative(path: &str) -> Result<(), String> {
    checked(
        !path.is_empty()
            && path.len() <= 768
            && path.split('/').all(|part| {
                let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
                !part.is_empty()
                    && !part.ends_with('.')
                    && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                    && !(stem.len() == 4
                        && (stem.starts_with("COM") || stem.starts_with("LPT"))
                        && stem.as_bytes()[3].is_ascii_digit())
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
            }),
    )
}
pub(crate) fn lock_dir(path: &Path) -> Result<File, String> {
    let f = OpenOptions::new()
        .read(true)
        .share_mode(3)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)
        .map_err(|_| invalid())?;
    let m = f.metadata().map_err(|_| invalid())?;
    checked(m.is_dir() && m.file_attributes() & 0x400 == 0)?;
    Ok(f)
}
fn bound_read(file: &File, limit: u64) -> Result<Vec<u8>, String> {
    let mut f = file;
    f.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
    let size = f.metadata().map_err(|_| invalid())?.len();
    checked(size <= limit)?;
    let mut data = Vec::with_capacity(size as usize);
    f.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|_| invalid())?;
    checked(data.len() as u64 == size)?;
    Ok(data)
}
fn tree(
    root: &Path,
    dir: &Path,
    expected: &BTreeSet<&str>,
    files: &mut BTreeMap<String, File>,
    dirs: &mut Vec<File>,
) -> Result<(), String> {
    dirs.push(lock_dir(dir)?);
    for entry in fs::read_dir(dir).map_err(|_| invalid())? {
        let path = entry.map_err(|_| invalid())?.path();
        let name = path
            .strip_prefix(root)
            .map_err(|_| invalid())?
            .to_str()
            .ok_or_else(invalid)?
            .replace('\\', "/");
        relative(&name)?;
        let m = fs::symlink_metadata(&path).map_err(|_| invalid())?;
        checked(m.file_attributes() & 0x400 == 0)?;
        if m.is_dir() {
            let prefix = format!("{name}/");
            checked(
                expected
                    .range(prefix.as_str()..)
                    .next()
                    .is_some_and(|s| s.starts_with(&prefix)),
            )?;
            tree(root, &path, expected, files, dirs)?;
        } else if name != PROJECTION {
            checked(m.is_file() && expected.contains(name.as_str()))?;
            checked(files.insert(name, open_selected_file(&path)?).is_none())?;
        }
    }
    Ok(())
}
impl Installation {
    pub fn projection_hash(&self) -> &str {
        &self.projection_hash
    }
    pub fn launch_policy(&self) -> &str {
        &self.projection.launch_policy
    }
    pub(crate) fn read_wav_cooker(&self) -> Result<Vec<u8>, String> {
        let entry = self
            .projection
            .cooker_entry
            .as_deref()
            .ok_or_else(invalid)?;
        let file = self.files.get(entry).ok_or_else(invalid)?;
        let bytes = bound_read(file, 64 * 1024 * 1024)?;
        checked(self.binding["cookerModule"]["sha256"] == hash(&bytes))?;
        Ok(bytes)
    }
    pub(crate) fn read_file(&self, name: &str, limit: u64) -> Result<Vec<u8>, String> {
        let row = self
            .projection
            .files
            .iter()
            .find(|row| row.path == name)
            .ok_or_else(invalid)?;
        checked(row.bytes <= limit)?;
        let bytes = bound_read(self.files.get(name).ok_or_else(invalid)?, row.bytes)?;
        checked(bytes.len() as u64 == row.bytes && hash(&bytes) == row.sha256)?;
        Ok(bytes)
    }
    pub fn load(host: &CoreHost) -> Result<Self, String> {
        Self::load_pinned(host, false)
    }
    pub(crate) fn load_webaudio(host: &CoreHost) -> Result<Self, String> {
        Self::load_pinned(host, true)
    }
    fn load_pinned(host: &CoreHost, audio: bool) -> Result<Self, String> {
        let (pin, length, folder, max_installation) = if audio {
            (
                option_env!("GG_EDITOR_H5_WEBAUDIO_PROJECTION_SHA256"),
                option_env!("GG_EDITOR_H5_WEBAUDIO_PROJECTION_BYTES"),
                "h5-webaudio-export-component",
                2 * 1024 * 1024,
            )
        } else {
            (
                option_env!("GG_EDITOR_H5_PROJECTION_SHA256"),
                option_env!("GG_EDITOR_H5_PROJECTION_BYTES"),
                "h5-export-component",
                4 * 1024 * 1024,
            )
        };
        let (expected, size) = match (pin, length) {
            (None, None) => return Err("H5_COMPONENT_REQUIRED".into()),
            (Some(pin), Some(length)) => (pin, length.parse::<u64>().map_err(|_| invalid())?),
            _ => return Err(invalid()),
        };
        checked(
            size > 0
                && size <= max_installation
                && expected.len() == 64
                && expected
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
        )?;
        let exe = std::env::current_exe().map_err(|_| invalid())?;
        let root = exe.parent().ok_or_else(invalid)?.join(folder);
        let projection = root.join(PROJECTION);
        match fs::symlink_metadata(&projection) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err("H5_COMPONENT_REQUIRED".into());
            }
            Ok(meta) if meta.is_file() && meta.file_attributes() & 0x400 == 0 => {}
            _ => return Err(invalid()),
        }
        let file = open_selected_file(&projection).map_err(|_| invalid())?;
        let data = bound_read(&file, size)?;
        checked(data.len() as u64 == size && hash(&data) == format!("sha256:{expected}"))?;
        let raw = parse_bound_json(&data, 4 * 1024 * 1024)?;
        let interpreter_present = raw.get("interpreter").is_some();
        if audio {
            webaudio::projection(&raw, &data)?;
        } else {
            checked(
                raw.get("cookerEntry").is_none() && raw.get("compileProfileRegistry").is_none(),
            )?;
        }
        let p: Projection = serde_json::from_value(raw).map_err(|_| invalid())?;
        checked(
            p.channel == "development" && p.host_platform == "windows-x64" && !p.files.is_empty(),
        )?;
        match p.schema.as_str() {
            "gg-h5-native-export-installation/1" if !audio => {
                checked(
                    p.launch_policy == "windows-private-cpython-isolated-v1"
                        && p.action == "bound-prepare-execute"
                        && p.entry == format!("{}/tools/h5/package.py", p.tool_root),
                )?;
                relative(p.interpreter.as_deref().ok_or_else(invalid)?)?;
            }
            "gg-h5-native-export-installation/3" if !audio => {
                // v3 从固定 EXE 启动；即使 interpreter 是 null 也不属于本代合同。
                checked(
                    !interpreter_present
                        && p.launch_policy == "windows-native-lpac-zero-v1"
                        && p.action == "native-bound-prepare-execute-v1"
                        && p.entry == "bin/gg-h5-packager.exe",
                )?;
            }
            "gg-h5-native-export-installation/5" if audio => {}
            _ => return Err(invalid()),
        }
        let mut keys = BTreeSet::new();
        for entry in &p.files {
            relative(&entry.path)?;
            checked(keys.insert(entry.path.to_ascii_lowercase()) && entry.path != PROJECTION)?;
        }
        for path in [
            &p.build_binding,
            &p.packager_build_inputs,
            &p.native_selection_root,
            &p.tool_root,
            &p.runtime,
            &p.licenses,
            &p.registry_preimage,
            &p.ruleset,
            &p.route_registration,
            &p.entry,
        ] {
            relative(path)?;
        }
        let expected = p
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<BTreeSet<_>>();
        let mut files = BTreeMap::new();
        let mut dirs = Vec::new();
        tree(&root, &root, &expected, &mut files, &mut dirs)?;
        checked(files.len() == expected.len())?;
        let file_limit = if audio { 64 * 1024 * 1024 } else { 268435456 };
        for entry in &p.files {
            let f = files.get(&entry.path).ok_or_else(invalid)?;
            checked(
                entry.bytes <= file_limit
                    && f.metadata().map_err(|_| invalid())?.len() == entry.bytes
                    && hash(&bound_read(f, entry.bytes)?) == entry.sha256,
            )?;
        }
        let read = |name: &str, limit| bound_read(files.get(name).ok_or_else(invalid)?, limit);
        let binding_bytes = read(&p.build_binding, 1024 * 1024)?;
        let binding = parse_bound_json(&binding_bytes, 1024 * 1024)?;
        let selection = read(
            &format!("{}/active-component.json", p.native_selection_root),
            65536,
        )?;
        checked(hash(&selection) == p.native_selection_sha256)?;
        let active = parse_bound_json(&selection, 65536)?;
        let location = active["relativeRoot"].as_str().ok_or_else(invalid)?;
        relative(location)?;
        if audio {
            webaudio::generation_path(location)?;
        }
        let generation = format!("{}/{location}", p.native_selection_root);
        let installation = read(
            &format!("{generation}/component-installation.json"),
            1024 * 1024,
        )?;
        checked(
            active["schema"] == "gg-native-component-selection-1"
                && active["installation"]["relativeFile"] == "component-installation.json"
                && active["installation"]["sha256"] == p.native_installation_sha256
                && hash(&installation) == p.native_installation_sha256
                && active["installation"]["bytes"] == installation.len().to_string(),
        )?;
        let native = parse_bound_json(&installation, 1024 * 1024)?;
        checked(native["schema"] == "gg-local-component-installation-1")?;
        for f in native["files"].as_array().ok_or_else(invalid)? {
            let name = f["relativeFile"].as_str().ok_or_else(invalid)?;
            relative(name)?;
            let key = format!("{generation}/{name}");
            let row = p.files.iter().find(|f| f.path == key).ok_or_else(invalid)?;
            checked(f["sha256"] == row.sha256 && f["bytes"] == row.bytes.to_string())?;
        }
        let bundle = parse_bound_json(
            &read(&format!("{generation}/native-runtime-bundle.json"), 65536)?,
            65536,
        )?;
        checked(host.native_bundle() == Some(&bundle))?;
        let audio_compile_row = if audio {
            Some(webaudio::binding(
                &binding,
                &binding_bytes,
                &p,
                &generation,
                &read,
            )?)
        } else {
            checked(
                binding["schema"] == "gg-h5-build-binding/1"
                    && binding["hostPlatform"] == "windows-x64"
                    && binding["channel"] == "development"
                    && binding["targetRulesetHash"] == RULESET
                    && binding["packagerBuildHash"]
                        == hash(&read(&p.packager_build_inputs, 1024 * 1024)?)
                    && p.files.iter().any(|row| {
                        row.path == p.entry
                            && binding["packagerModule"]["sha256"] == row.sha256
                            && binding["packagerModule"]["bytes"].as_u64() == Some(row.bytes)
                    })
                    && binding["acceptedSnapshotRegistries"] == serde_json::json!([PUBLIC_E]),
            )?;
            if p.interpreter.is_none() {
                let input =
                    parse_bound_json(&read(&p.packager_build_inputs, 1024 * 1024)?, 1024 * 1024)?;
                checked(
                    input["format"] == "gg-h5-native-packager-inputs/1"
                        && input["routeRegistrationHash"] == binding["routeRegistrationHash"],
                )?;
            }
            None
        };
        Ok(Self {
            root,
            projection: p,
            binding,
            binding_bytes,
            files,
            _dirs: dirs,
            _projection: file,
            projection_hash: hash(&data),
            projection_bytes: data,
            audio_compile_row,
        })
    }
    pub fn copy_into(&self, target: &Path) -> Result<(), String> {
        // 隔离进程只接触作业专用副本。逐个从校验过的文件句柄复制并核对数量和摘要。
        fs::create_dir(target).map_err(|_| invalid())?;
        if self.projection.interpreter.is_none() {
            let mut file = File::create_new(target.join(PROJECTION)).map_err(|_| invalid())?;
            std::io::Write::write_all(&mut file, &self.projection_bytes).map_err(|_| invalid())?;
        }
        for row in &self.projection.files {
            let path = target.join(&row.path);
            fs::create_dir_all(path.parent().ok_or_else(invalid)?).map_err(|_| invalid())?;
            let bytes = bound_read(self.files.get(&row.path).ok_or_else(invalid)?, row.bytes)?;
            checked(hash(&bytes) == row.sha256)?;
            let mut out = File::create_new(path).map_err(|_| invalid())?;
            std::io::Write::write_all(&mut out, &bytes).map_err(|_| invalid())?;
        }
        Ok(())
    }
}
