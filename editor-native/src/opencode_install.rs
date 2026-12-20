//! 本机 OpenCode 安装及版本选择。启动、运行就绪和模型授权由独立宿主负责。

#![cfg(all(windows, target_arch = "x86_64"))]

#[path = "opencode_install/archive.rs"]
mod archive;
#[path = "opencode_install/notices.rs"]
mod notices;

use crate::{
    core_host::open_selected_file,
    opencode_archive::{self, ArchiveReceipt},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::path::{Component, Path, PathBuf, Prefix};
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;

const COMPONENT: &str = "opencode";
const PLATFORM: &str = "windows-x86_64";
const ENTRY: &str = "bin/opencode.exe";
const INSTALLATION: &str = "installation.json";
const SELECTION: &str = "component-selection.json";
const RELEASE_REVISION: &str = "cc50b778eb1dfb909b667af0d08d26ba88e8e529";
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const READ_ATTRIBUTES: u32 = 0x80;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const RECORD_LIMIT: u64 = 65_536;
const ARCHIVE_BYTES: u64 = 54_548_579;
const ARCHIVE_SHA256: &str =
    "sha256:67c540063777870dcb778b04618f2940c7be35eb4f9b581f490643ba5553c72b";

/// 由宿主专用数据目录定义作用域。调用者须把文件选择和人类确认绑定到本次计划。
pub struct OpencodeStore {
    root: PathBuf,
    scope: String,
    _directory: File,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    pub plan_id: String,
    pub plan_hash: String,
    pub archive: ArchiveReceipt,
    #[serde(skip)]
    scope: String,
    #[serde(skip)]
    archive_path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstalledComponent {
    pub version_hash: String,
    pub component_id: String,
    pub version: String,
    pub platform: String,
    pub source: String,
    pub source_hash: String,
    pub archive_bytes: u64,
    pub release_revision: String,
    pub entry: String,
    pub entry_sha256: String,
    pub entry_bytes: u64,
    pub embedded_runtime_version: String,
    pub dependency_notices_verified: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "action", content = "versionHash")]
pub enum SelectionAction {
    Activate(String),
    Rollback(String),
    Disable,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionPlan {
    pub plan_id: String,
    pub plan_hash: String,
    pub action: SelectionAction,
    pub previous_version_hash: Option<String>,
    #[serde(skip)]
    scope: String,
    #[serde(skip)]
    current_revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectionReceipt {
    pub receipt_id: String,
    pub generation: u64,
    pub selected_version_hash: Option<String>,
    pub previous_version_hash: Option<String>,
    pub runtime_ready: bool,
}

/// 候选路径附带只读租约，供未来受管进程核对。选择状态不承诺可用的后端或 API。
pub struct VerifiedCandidate {
    pub installation: InstalledComponent,
    pub entry_path: PathBuf,
    pub notices: Option<notices::NoticeSummary>,
    _components: File,
    _directory: File,
    _bin: File,
    _file: File,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    schema: String,
    receipt: SelectionReceipt,
}

impl OpencodeStore {
    pub fn open(private_root: &Path) -> Result<Self> {
        check_local_absolute(private_root)?;
        for path in private_root.ancestors() {
            validate_folder(path)?;
        }
        let private_root =
            fs::canonicalize(private_root).map_err(|_| "OPENCODE_STORE_UNAVAILABLE")?;
        let root = private_root.join(COMPONENT);
        ensure_folder(&root)?;
        let directory = directory_lease(&root)?;
        ensure_folder(&root.join("components"))?;
        let scope = path_hash(&root);
        Ok(Self {
            root,
            scope,
            _directory: directory,
        })
    }

    pub fn plan_install(&self, archive: &Path) -> Result<InstallPlan> {
        check_local_absolute(archive)?;
        let identity = opencode_archive::preflight(archive)?;
        if identity.platform != PLATFORM {
            return Err("OPENCODE_INSTALL_PLATFORM_UNSUPPORTED".into());
        }
        let mut plan = InstallPlan {
            plan_id: Uuid::new_v4().to_string(),
            plan_hash: String::new(),
            archive: identity,
            scope: self.scope.clone(),
            archive_path: archive.to_owned(),
        };
        plan.plan_hash = install_hash(&plan)?;
        Ok(plan)
    }

    /// 只签发本机安装回执。批准摘要从可信宿主交接，归档自身及项目内容不得生成授权。
    pub fn install(
        &self,
        archive_path: &Path,
        plan: &InstallPlan,
        approved_plan_hash: &str,
    ) -> Result<InstalledComponent> {
        if plan.scope != self.scope
            || archive_path != plan.archive_path
            || approved_plan_hash != plan.plan_hash
            || install_hash(plan)? != plan.plan_hash
            || plan.archive.bytes != ARCHIVE_BYTES
            || plan.archive.sha256 != ARCHIVE_SHA256
        {
            return Err("OPENCODE_INSTALL_PLAN_NOT_AUTHORIZED".into());
        }
        let _lock = self.lock()?;
        let components = self.root.join("components");
        let _components = directory_lease(&components)?;
        let mut expected = installed(&plan.archive);
        let mut raw = encode(&expected)?;
        // 版本身份基于来源以及完整入口的记录，不纳入摘要自身。
        expected.version_hash = digest(&raw);
        raw = encode(&expected)?;
        let target = components.join(hex_hash(&expected.version_hash)?);
        if path_exists(&target)? {
            let existing = self.verify_version_locked(&expected.version_hash)?;
            if existing.installation != expected {
                return Err("OPENCODE_EXISTING_INSTALL_MISMATCH".into());
            }
            return Ok(expected);
        }
        let staging = components.join(format!(".staging-{}", Uuid::new_v4()));
        fs::create_dir(&staging).map_err(|_| "OPENCODE_STAGING_UNAVAILABLE")?;
        let mut staged = Stage {
            root: staging,
            published: false,
        };
        fs::create_dir(staged.root.join("bin")).map_err(|_| "OPENCODE_STAGING_UNAVAILABLE")?;
        archive::extract(archive_path, &plan.archive, &staged.root.join(ENTRY))?;
        write_record(&staged.root.join(INSTALLATION), &raw)?;
        if read_record(&staged.root.join(INSTALLATION))? != raw {
            return Err("OPENCODE_INSTALLATION_READBACK_MISMATCH".into());
        }
        move_path(&staged.root, &target, false)?;
        staged.published = true;
        let verified = self.verify_version_locked(&expected.version_hash)?;
        if verified.installation != expected {
            return Err("OPENCODE_INSTALLATION_READBACK_MISMATCH".into());
        }
        Ok(verified.installation)
    }

    pub fn plan_selection(&self, action: SelectionAction) -> Result<SelectionPlan> {
        let _lock = self.lock()?;
        let selected = self.selection_locked()?;
        self.validate_action(&action, selected.as_ref())?;
        let mut plan = SelectionPlan {
            plan_id: Uuid::new_v4().to_string(),
            plan_hash: String::new(),
            action,
            scope: self.scope.clone(),
            previous_version_hash: selected
                .as_ref()
                .and_then(|state| state.selected_version_hash.clone()),
            current_revision: selected.as_ref().map_or(0, |state| state.generation),
        };
        plan.plan_hash = selection_hash(&plan)?;
        Ok(plan)
    }

    /// 切换只影响后续会话。宿主须在锁外先处理在途作业，并在自身调度锁内提交本次已批准的动作。
    pub fn apply_selection(
        &self,
        plan: &SelectionPlan,
        approved_plan_hash: &str,
        runtime_quiescent: bool,
    ) -> Result<SelectionReceipt> {
        if plan.scope != self.scope
            || approved_plan_hash != plan.plan_hash
            || selection_hash(plan)? != plan.plan_hash
        {
            return Err("OPENCODE_SELECTION_NOT_AUTHORIZED".into());
        }
        if !runtime_quiescent {
            return Err("OPENCODE_SELECTION_BUSY".into());
        }
        let _lock = self.lock()?;
        let current = self.selection_locked()?;
        let old = current
            .as_ref()
            .and_then(|value| value.selected_version_hash.clone());
        if current.as_ref().map_or(0, |value| value.generation) != plan.current_revision
            || old != plan.previous_version_hash
        {
            return Err("OPENCODE_SELECTION_PLAN_STALE".into());
        }
        let target = self.validate_action(&plan.action, current.as_ref())?;
        let receipt = SelectionReceipt {
            receipt_id: Uuid::new_v4().to_string(),
            generation: plan
                .current_revision
                .checked_add(1)
                .ok_or("OPENCODE_GENERATION_EXHAUSTED")?,
            selected_version_hash: target
                .as_ref()
                .map(|candidate| candidate.installation.version_hash.clone()),
            previous_version_hash: old,
            runtime_ready: false,
        };
        let raw = encode(&Selection {
            schema: "gg-opencode-local-selection-1".into(),
            receipt: receipt.clone(),
        })?;
        let pending = self.root.join(format!(".selection-{}", Uuid::new_v4()));
        write_record(&pending, &raw)?;
        let result = (|| {
            if read_record(&pending)? != raw {
                return Err("OPENCODE_SELECTION_READBACK_MISMATCH".into());
            }
            move_path(&pending, &self.root.join(SELECTION), true)?;
            if self.selection_locked()?.as_ref() != Some(&receipt) {
                return Err("OPENCODE_SELECTION_RESULT_UNKNOWN".into());
            }
            Ok(receipt)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&pending);
        }
        result
    }

    pub fn selection(&self) -> Result<Option<SelectionReceipt>> {
        let _lock = self.lock()?;
        self.selection_locked()
    }

    /// 只返回通过了完整字节回读的持久版本，独立于是否已选中和运行是否已验证。
    pub fn list_installed(&self) -> Result<Vec<InstalledComponent>> {
        let _lock = self.lock()?;
        let components = self.root.join("components");
        let _components = directory_lease(&components)?;
        let mut versions = Vec::new();
        for entry in fs::read_dir(&components).map_err(|_| "OPENCODE_STORE_UNAVAILABLE")? {
            let entry = entry.map_err(|_| "OPENCODE_STORE_UNAVAILABLE")?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "OPENCODE_STORE_PATH_UNSAFE")?;
            if name
                .strip_prefix(".staging-")
                .is_some_and(|id| Uuid::parse_str(id).is_ok())
            {
                continue;
            }
            versions.push(
                self.verify_version_locked(&format!("sha256:{name}"))?
                    .installation,
            );
        }
        versions.sort_by(|left, right| left.version_hash.cmp(&right.version_hash));
        Ok(versions)
    }

    pub fn selected(&self) -> Result<Option<VerifiedCandidate>> {
        let _lock = self.lock()?;
        self.selection_locked()?
            .and_then(|receipt| receipt.selected_version_hash)
            .map(|version| self.verify_version_locked(&version))
            .transpose()
    }

    /// 旧会话按固定版本回读，可独立于当前选择状态使用历史安装目录。
    pub fn verify_version(&self, version_hash: &str) -> Result<VerifiedCandidate> {
        let _lock = self.lock()?;
        self.verify_version_locked(version_hash)
    }

    fn lock(&self) -> Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(self.root.join("component.lock"))
            .map_err(|_| "OPENCODE_STORE_BUSY")?;
        if !safe_file(&file) {
            return Err("OPENCODE_STORE_PATH_UNSAFE".into());
        }
        Ok(file)
    }

    fn verify_version_locked(&self, version_hash: &str) -> Result<VerifiedCandidate> {
        let components = self.root.join("components");
        let components_lease = directory_lease(&components)?;
        let root = components.join(hex_hash(version_hash)?);
        let lease = directory_lease(&root)?;
        let bin = directory_lease(&root.join("bin"))?;
        verify_names(&root, &["bin", INSTALLATION])?;
        verify_names(&root.join("bin"), &["opencode.exe"])?;
        let raw = read_record(&root.join(INSTALLATION))?;
        let installation: InstalledComponent =
            serde_json::from_slice(&raw).map_err(|_| "OPENCODE_INSTALLATION_INVALID")?;
        if encode(&installation)? != raw
            || installation.version_hash != version_hash
            || installation.component_id != COMPONENT
            || installation.version != "1.3.14"
            || installation.platform != PLATFORM
            || installation.source
                != "https://github.com/anomalyco/opencode/releases/download/v1.3.14/opencode-windows-x64.zip"
            || installation.source_hash != ARCHIVE_SHA256
            || installation.archive_bytes != ARCHIVE_BYTES
            || installation.release_revision != RELEASE_REVISION
            || installation.entry != ENTRY
            || installation.entry_sha256 != archive::ENTRY_SHA256
            || installation.entry_bytes != archive::ENTRY_BYTES
            || installation.embedded_runtime_version != "Bun 1.3.11"
            || installation.dependency_notices_verified
        {
            return Err("OPENCODE_INSTALLATION_IDENTITY_MISMATCH".into());
        }
        let mut preimage = installation.clone();
        preimage.version_hash.clear();
        if digest(&encode(&preimage)?) != version_hash {
            return Err("OPENCODE_INSTALLATION_IDENTITY_MISMATCH".into());
        }
        let path = root.join(ENTRY);
        let mut file = open_selected_file(&path)?;
        if !safe_file(&file) {
            return Err("OPENCODE_STORE_PATH_UNSAFE".into());
        }
        archive::verify_entry(&mut file)?;
        let notices = notices::read(&root, &installation)?;
        Ok(VerifiedCandidate {
            installation,
            entry_path: path,
            notices,
            _components: components_lease,
            _directory: lease,
            _bin: bin,
            _file: file,
        })
    }

    fn selection_locked(&self) -> Result<Option<SelectionReceipt>> {
        let path = self.root.join(SELECTION);
        if !path_exists(&path)? {
            return Ok(None);
        }
        let raw = read_record(&path)?;
        let selection: Selection =
            serde_json::from_slice(&raw).map_err(|_| "OPENCODE_SELECTION_INVALID")?;
        if selection.schema != "gg-opencode-local-selection-1"
            || encode(&selection)? != raw
            || selection.receipt.generation == 0
            || selection.receipt.runtime_ready
            || Uuid::parse_str(&selection.receipt.receipt_id).is_err()
        {
            return Err("OPENCODE_SELECTION_INVALID".into());
        }
        for version in [
            selection.receipt.selected_version_hash.as_deref(),
            selection.receipt.previous_version_hash.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            hex_hash(version)?;
        }
        Ok(Some(selection.receipt))
    }

    fn validate_action(
        &self,
        action: &SelectionAction,
        selected: Option<&SelectionReceipt>,
    ) -> Result<Option<VerifiedCandidate>> {
        let target = match action {
            SelectionAction::Activate(version) => Some(version),
            SelectionAction::Rollback(version) => {
                if selected.and_then(|previous| previous.previous_version_hash.as_ref())
                    != Some(version)
                {
                    return Err("OPENCODE_ROLLBACK_TARGET_UNAVAILABLE".into());
                }
                Some(version)
            }
            SelectionAction::Disable => None,
        };
        if target == selected.and_then(|state| state.selected_version_hash.as_ref()) {
            return Err("OPENCODE_SELECTION_ALREADY_CURRENT".into());
        }
        target
            .map(|version| self.verify_version_locked(version))
            .transpose()
    }
}

fn installed(archive: &ArchiveReceipt) -> InstalledComponent {
    InstalledComponent {
        version_hash: String::new(),
        component_id: COMPONENT.into(),
        version: archive.version.into(),
        platform: archive.platform.into(),
        source: archive.source.clone(),
        source_hash: archive.sha256.into(),
        archive_bytes: archive.bytes,
        release_revision: RELEASE_REVISION.into(),
        entry: ENTRY.into(),
        entry_sha256: archive::ENTRY_SHA256.into(),
        entry_bytes: archive::ENTRY_BYTES,
        embedded_runtime_version: "Bun 1.3.11".into(),
        dependency_notices_verified: false,
    }
}

fn install_hash(plan: &InstallPlan) -> Result<String> {
    hash_json(
        &json!({"action":"install","format":"gg-opencode-local-plan-1","planId":plan.plan_id,"scope":plan.scope,
        "packagePathHash":path_hash(&plan.archive_path),"archive":plan.archive}),
    )
}
fn selection_hash(plan: &SelectionPlan) -> Result<String> {
    hash_json(
        &json!({"format":"gg-opencode-local-plan-1","planId":plan.plan_id,"scope":plan.scope,
        "action":plan.action,"generation":plan.current_revision,"previousVersionHash":plan.previous_version_hash}),
    )
}
fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| "OPENCODE_RECORD_FORMAT".into())
}
fn hash_json(value: &impl Serialize) -> Result<String> {
    Ok(digest(&encode(value)?))
}
fn digest(raw: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(raw))
}
fn path_hash(path: &Path) -> String {
    digest(
        &path
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
}
fn hex_hash(hash: &str) -> Result<&str> {
    hash.strip_prefix("sha256:")
        .filter(|text| {
            text.len() == 64
                && text
                    .bytes()
                    .all(|byte| matches!(byte,b'0'..=b'9'|b'a'..=b'f'))
        })
        .ok_or_else(|| "OPENCODE_VERSION_HASH_INVALID".into())
}

fn check_local_absolute(path: &Path) -> Result<()> {
    if path.is_absolute() && matches!(path.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        && path.components().all(|part|!matches!(part,Component::ParentDir|Component::CurDir)
            && !matches!(part,Component::Normal(name) if name.encode_wide().any(|unit|unit==0||unit==58))) { Ok(()) }
    else { Err("OPENCODE_STORE_PATH_UNSAFE".into()) }
}
fn validate_folder(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path)
        .is_ok_and(|info| info.is_dir() && info.file_attributes() & 0x400 == 0)
    {
        Ok(())
    } else {
        Err("OPENCODE_STORE_PATH_UNSAFE".into())
    }
}
fn ensure_folder(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err("OPENCODE_STORE_UNAVAILABLE".into()),
    }
    validate_folder(path)
}
fn directory_lease(path: &Path) -> Result<File> {
    validate_folder(path)?;
    let file = OpenOptions::new()
        .access_mode(READ_ATTRIBUTES)
        .share_mode(3)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)
        .map_err(|_| "OPENCODE_STORE_UNAVAILABLE")?;
    if !file
        .metadata()
        .is_ok_and(|info| info.is_dir() && info.file_attributes() & 0x400 == 0)
    {
        return Err("OPENCODE_STORE_PATH_UNSAFE".into());
    }
    Ok(file)
}
fn safe_file(file: &File) -> bool {
    let mut info: FileInformation = unsafe { std::mem::zeroed() };
    (unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0)
        && info.attributes & 0x410 == 0
        && info.links == 1
}
fn path_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("OPENCODE_STORE_UNAVAILABLE".into()),
    }
}
fn verify_names(path: &Path, names: &[&str]) -> Result<()> {
    let mut actual = fs::read_dir(path)
        .map_err(|_| "OPENCODE_STORE_UNAVAILABLE")?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|_| "OPENCODE_STORE_UNAVAILABLE")?;
    actual.sort();
    if actual == names {
        Ok(())
    } else {
        Err("OPENCODE_INSTALLATION_FILE_SET_MISMATCH".into())
    }
}
fn read_record(path: &Path) -> Result<Vec<u8>> {
    let file = open_selected_file(path)?;
    if !safe_file(&file) {
        return Err("OPENCODE_STORE_PATH_UNSAFE".into());
    }
    let mut raw = Vec::new();
    file.take(RECORD_LIMIT + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "OPENCODE_RECORD_READ_FAILED")?;
    if raw.is_empty() || raw.len() as u64 > RECORD_LIMIT {
        return Err("OPENCODE_RECORD_SIZE".into());
    }
    Ok(raw)
}
fn write_record(path: &Path, raw: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)
        .map_err(|_| "OPENCODE_RECORD_CREATE_FAILED")?;
    let written = file.write_all(raw).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
        return Err("OPENCODE_RECORD_WRITE_FAILED".into());
    }
    Ok(())
}
fn move_path(source: &Path, destination: &Path, replace: bool) -> Result<()> {
    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    // 同卷置换控制记录，安装目录原子移入时不覆盖已有版本。
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            8 | u32::from(replace),
        )
    } == 0
    {
        Err("OPENCODE_STORE_COMMIT_FAILED".into())
    } else {
        Ok(())
    }
}

struct Stage {
    root: PathBuf,
    published: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(self.root.join(ENTRY));
            let _ = fs::remove_file(self.root.join(INSTALLATION));
            let _ = fs::remove_dir(self.root.join("bin"));
            let _ = fs::remove_dir(&self.root);
        }
    }
}

#[repr(C)]
struct FileInformation {
    attributes: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut FileInformation) -> i32;
}
