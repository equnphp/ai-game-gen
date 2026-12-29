//! 助手模型配置的原生持久化，只保存 ModelProfileWithoutSecrets。
//! 单写者锁与原子替换保证修订和回执；供应商密钥由独立凭据宿主管理。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_STATE: usize = 1024 * 1024;
const STATE: &str = "profiles-v1.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelProfile {
    pub profile_id: String,
    pub name: String,
    pub provider_id: String,
    pub model_id: String,
    pub endpoint_profile_id: Option<String>,
    pub credential_ref: Option<String>,
    pub context_tokens: u32,
    pub temperature: f64,
    pub capabilities: Vec<String>,
    pub capability_evidence: String,
    pub egress: String,
    pub pricing_version: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredState {
    revision: u64,
    profiles: Vec<ModelProfile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileReceipt {
    pub revision: u64,
    pub profile_id: String,
    pub profile_hash: String,
}

pub struct ProfileStore {
    directory: PathBuf,
}

impl ProfileStore {
    pub fn open(private_root: &Path) -> Result<Self, String> {
        if !private_root.is_absolute()
            || private_root.components().any(|part| {
                matches!(
                    part,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )
            })
        {
            return Err("PROFILE_PATH_UNSAFE".into());
        }
        // 创建前先核已有祖先，避免沿重解析点在目标外建立目录。
        for ancestor in private_root.ancestors() {
            if let Ok(metadata) = fs::symlink_metadata(ancestor) {
                if metadata.file_type().is_symlink() || cfg!(windows) && reparse(&metadata) {
                    return Err("PROFILE_PATH_UNSAFE".into());
                }
            }
        }
        fs::create_dir_all(private_root).map_err(|_| "PROFILE_STORE_UNAVAILABLE")?;
        for ancestor in private_root.ancestors() {
            let metadata = fs::symlink_metadata(ancestor).map_err(|_| "PROFILE_PATH_UNSAFE")?;
            if metadata.file_type().is_symlink() || cfg!(windows) && reparse(&metadata) {
                return Err("PROFILE_PATH_UNSAFE".into());
            }
        }
        Ok(Self {
            directory: private_root.to_owned(),
        })
    }

    pub fn load(&self) -> Result<(u64, Vec<ModelProfile>), String> {
        let _lock = Lock::acquire(&self.directory)?;
        let state = load_state(&self.directory)?;
        Ok((state.revision, state.profiles))
    }

    pub fn save(
        &self,
        expected_revision: u64,
        profile: ModelProfile,
    ) -> Result<ProfileReceipt, String> {
        validate(&profile)?;
        let _lock = Lock::acquire(&self.directory)?;
        let mut state = load_state(&self.directory)?;
        if state.revision != expected_revision {
            return Err("PROFILE_REVISION_CONFLICT".into());
        }
        let profile_id = profile.profile_id.clone();
        let profile_hash = profile_digest(&profile)?;
        if let Some(current) = state
            .profiles
            .iter_mut()
            .find(|value| value.profile_id == profile_id)
        {
            *current = profile;
        } else {
            if state.profiles.len() >= 100 {
                return Err("PROFILE_LIMIT".into());
            }
            state.profiles.push(profile);
        }
        state.revision = state
            .revision
            .checked_add(1)
            .ok_or("PROFILE_REVISION_EXHAUSTED")?;
        let bytes = serde_json::to_vec(&state).map_err(|_| "PROFILE_ENCODE_INVALID")?;
        write_atomic(&self.directory.join(STATE), &bytes)?;
        Ok(ProfileReceipt {
            revision: state.revision,
            profile_id,
            profile_hash,
        })
    }
}

fn load_state(directory: &Path) -> Result<StoredState, String> {
    let path = directory.join(STATE);
    let bytes = match fs::read(&path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(StoredState {
                revision: 0,
                profiles: Vec::new(),
            });
        }
        Err(_) => return Err("PROFILE_STORE_UNAVAILABLE".into()),
    };
    if bytes.len() > MAX_STATE {
        return Err("PROFILE_LIMIT".into());
    }
    let value =
        crate::core_host::wire::parse(&bytes, MAX_STATE).map_err(|_| "PROFILE_FORMAT_INVALID")?;
    let state: StoredState = serde_json::from_value(value).map_err(|_| "PROFILE_FORMAT_INVALID")?;
    if state.profiles.len() > 100
        || state.profiles.iter().enumerate().any(|(index, profile)| {
            state.profiles[index + 1..]
                .iter()
                .any(|other| other.profile_id == profile.profile_id)
        })
    {
        return Err("PROFILE_FORMAT_INVALID".into());
    }
    for profile in &state.profiles {
        validate(profile)?;
    }
    Ok(state)
}

fn validate(profile: &ModelProfile) -> Result<(), String> {
    let hash = |value: &Option<String>| {
        value.as_ref().map_or(true, |id| {
            Uuid::parse_str(id).is_ok_and(|id| id.get_version_num() == 4)
        })
    };
    let name_chars = profile.name.chars().count();
    if Uuid::parse_str(&profile.profile_id).is_err()
        || !hash(&profile.endpoint_profile_id)
        || name_chars == 0
        || name_chars > 80
        || profile.provider_id.is_empty()
        || profile.provider_id.len() > 512
        || profile.model_id.is_empty()
        || profile.model_id.len() > 512
        || profile
            .credential_ref
            .as_ref()
            .is_some_and(|value| value.is_empty() || value.len() > 1024)
        || !(1..=10_000_000).contains(&profile.context_tokens)
        || !profile.temperature.is_finite()
        || !(0.0..=2.0).contains(&profile.temperature)
        || profile.capabilities.len() > 9
        || !matches!(
            profile.capability_evidence.as_str(),
            "declared" | "probed" | "unknown"
        )
        || !matches!(
            profile.egress.as_str(),
            "local_only" | "user_configured_remote"
        )
        || profile
            .pricing_version
            .as_ref()
            .is_some_and(|value| value.is_empty() || value.len() > 512)
    {
        return Err("PROFILE_INVALID".into());
    }
    let mut capabilities = profile.capabilities.clone();
    capabilities.sort();
    capabilities.dedup();
    if capabilities.len() != profile.capabilities.len()
        || profile.capabilities.iter().any(|value| {
            !matches!(
                value.as_str(),
                "text"
                    | "image_input"
                    | "image_output"
                    | "audio_input"
                    | "audio_output"
                    | "tools"
                    | "structured_output"
                    | "streaming"
                    | "local_offline"
            )
        })
    {
        return Err("PROFILE_INVALID".into());
    }
    Ok(())
}

fn profile_digest(profile: &ModelProfile) -> Result<String, String> {
    let bytes = serde_json::to_vec(profile).map_err(|_| "PROFILE_ENCODE_INVALID")?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let pending = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&pending)
            .map_err(|_| "PROFILE_STORE_UNAVAILABLE")?;
        file.write_all(bytes)
            .map_err(|_| "PROFILE_STORE_UNAVAILABLE")?;
        file.sync_all().map_err(|_| "PROFILE_STORE_UNAVAILABLE")?;
        let mut readback = Vec::new();
        file.seek(std::io::SeekFrom::Start(0))
            .map_err(|_| "PROFILE_STORE_UNAVAILABLE")?;
        file.read_to_end(&mut readback)
            .map_err(|_| "PROFILE_STORE_UNAVAILABLE")?;
        if readback != bytes {
            return Err("PROFILE_READBACK_MISMATCH".to_owned());
        }
        drop(file);
        replace(&pending, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    }
    result
}

fn replace(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
        // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH，保持同一卷原子替换。
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1 | 8) } == 0 {
            return Err("PROFILE_STORE_UNAVAILABLE".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to).map_err(|_| "PROFILE_STORE_UNAVAILABLE".into())
    }
}

struct Lock(PathBuf);
impl Lock {
    fn acquire(directory: &Path) -> Result<Self, String> {
        let path = directory.join(".profile.lock");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| "PROFILE_STORE_BUSY")?;
        file.sync_all().map_err(|_| "PROFILE_STORE_BUSY")?;
        Ok(Self(path))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

// 交叉编译时 CARGO_MANIFEST_DIR 指向构建机。夹具必须在运行设备上独占创建并在退出时清理。
#[cfg(test)]
pub(crate) struct ProfileTestRoot(pub(crate) PathBuf);

#[cfg(test)]
impl ProfileTestRoot {
    pub(crate) fn new() -> Self {
        let root = std::env::temp_dir().join(format!("gg-profile-{}", Uuid::new_v4()));
        fs::create_dir(&root).expect("独占创建配置测试目录");
        Self(root)
    }
}

#[cfg(test)]
impl Drop for ProfileTestRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> ModelProfile {
        ModelProfile {
            profile_id: Uuid::new_v4().to_string(),
            name: "本机测试模型".into(),
            provider_id: "fixture".into(),
            model_id: "fixture-model".into(),
            endpoint_profile_id: None,
            credential_ref: None,
            context_tokens: 8192,
            temperature: 0.2,
            capabilities: vec!["text".into()],
            capability_evidence: "declared".into(),
            egress: "local_only".into(),
            pricing_version: None,
        }
    }

    #[test]
    fn profile_save_is_revisioned_and_rejects_secret_fields() {
        let root = ProfileTestRoot::new();
        let store = ProfileStore::open(&root.0).unwrap();
        assert_eq!(store.load().unwrap(), (0, Vec::new()));
        let mut value = profile();
        value.profile_id = Uuid::new_v4().to_string();
        let receipt = store.save(0, value.clone()).unwrap();
        assert_eq!(receipt.revision, 1);
        assert_eq!(store.load().unwrap(), (1, vec![value.clone()]));
        assert_eq!(
            store.save(0, value.clone()).unwrap_err(),
            "PROFILE_REVISION_CONFLICT"
        );
        value.name = "更新".into();
        store.save(1, value).unwrap();
        assert_eq!(store.load().unwrap().0, 2);
        let raw = br#"{"revision":0,"profiles":[],"apiKey":"secret"}"#;
        assert!(serde_json::from_slice::<StoredState>(raw).is_err());
    }
}
