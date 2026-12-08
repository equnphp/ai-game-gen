//! Windows x64 的 H5 目的目录授权与发布。写权限保持在 Rust 宿主进程内。

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod manifest;
mod package;
mod picker;
mod win;

const AUTHORIZATION_AGE: Duration = Duration::from_secs(600);
static DEVICE_COMMIT: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub(crate) enum OutputError {
    InvalidGrant,
    InvalidLeaf,
    UnsafePath,
    Conflict,
    InvalidPackage,
    Cancelled,
    EffectUnknown,
    Picker(i32),
    Io(io::Error),
    Journal,
}

impl OutputError {
    // 外层 ArtifactPort 只接受既有枚举。原因细节仍由私有错误类型区分。
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::InvalidGrant | Self::InvalidLeaf | Self::UnsafePath => "GRANT_INVALID",
            Self::Conflict | Self::InvalidPackage => "BRIDGE_FAILURE",
            Self::Cancelled => "NOT_READY",
            Self::EffectUnknown => "RESULT_UNKNOWN",
            Self::Picker(_) | Self::Io(_) => "INTERNAL_ERROR",
            Self::Journal => "JOURNAL_UNAVAILABLE",
        }
    }
}

impl fmt::Display for OutputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{} ({err})", self.code()),
            Self::Picker(err) => write!(f, "{} (HRESULT {err:#010x})", self.code()),
            Self::Conflict => f.write_str("OUTPUT_CONFLICT"),
            Self::InvalidPackage => f.write_str("INTEGRITY_CHECK_FAILED"),
            Self::Cancelled => f.write_str("CANCELLED"),
            _ => f.write_str(self.code()),
        }
    }
}

impl std::error::Error for OutputError {}
impl From<io::Error> for OutputError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DirectoryId {
    pub(crate) volume_serial: String,
    pub(crate) directory_file_id: String,
}

impl DirectoryId {
    fn from_parts(volume_serial: u64, directory_file_id: [u8; 16]) -> Self {
        Self {
            volume_serial: format!("{volume_serial:016x}"),
            directory_file_id: hex(&directory_file_id),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EffectTarget {
    pub(crate) project_id: String,
    pub(crate) branch_id: String,
    pub(crate) leaf: String,
    pub(crate) purpose: String,
    pub(crate) scope_hash: String,
    pub(crate) volume_serial: String,
    pub(crate) directory_file_id: String,
}

impl EffectTarget {
    pub(crate) fn projection(&self) -> Value {
        json!(self)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct GrantScope<'a> {
    pub(crate) generation: &'a str,
    pub(crate) project_id: &'a str,
    pub(crate) branch_id: &'a str,
}

pub(crate) struct GrantSelection {
    pub(crate) output_grant: String,
    pub(crate) scope_hash: String,
    pub(crate) display_path: PathBuf,
    pub(crate) target: EffectTarget,
}

impl GrantSelection {
    // 界面与日志分别读取。供持久化的目标投影不含 bearer、句柄或显示路径。
    pub(crate) fn target_projection(&self) -> Value {
        self.target.projection()
    }

    pub(crate) fn display_projection(&self) -> Value {
        json!({"displayPath": self.display_path.to_string_lossy(), "scopeHash": self.scope_hash})
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutputReceipt {
    pub(crate) target: EffectTarget,
    pub(crate) directory_id: DirectoryId,
    pub(crate) manifest_hash: String,
}

impl OutputReceipt {
    pub(crate) fn projection(&self) -> Value {
        json!(self)
    }
}

pub(crate) enum CommitEvent<'a> {
    Planned {
        target: &'a EffectTarget,
        manifest_hash: &'a str,
    },
    Submitting {
        target: &'a EffectTarget,
        staged_id: &'a DirectoryId,
        manifest_hash: &'a str,
    },
    Known(&'a OutputReceipt),
}

struct Binding {
    plan_id: String,
    at: Instant,
    started: bool,
}

struct Life {
    revoked: bool,
    claim: Option<Binding>,
}

struct Grant {
    owner: isize,
    generation: String,
    at: Instant,
    parent: win::BoundPath,
    protected: Vec<win::BoundPath>,
    target: EffectTarget,
    life: Mutex<Life>,
}

impl Grant {
    fn matches(&self, scope: GrantScope<'_>, owner: isize) -> bool {
        self.owner == owner
            && self.generation == scope.generation
            && self.target.project_id == scope.project_id
            && self.target.branch_id == scope.branch_id
    }

    fn require_owner(&self) -> Result<(), OutputError> {
        if win::window_owner(self.owner, false) {
            Ok(())
        } else {
            Err(OutputError::InvalidGrant)
        }
    }

    fn recheck(&self) -> Result<(), OutputError> {
        self.require_owner()?;
        self.parent.recheck()?;
        if self
            .protected
            .iter()
            .any(|protected| overlap(&self.parent, protected))
        {
            return Err(OutputError::UnsafePath);
        }
        for protected in &self.protected {
            protected.recheck()?;
        }
        let target = effect_target(
            &self.target.project_id,
            &self.target.branch_id,
            self.parent.id(),
            &self.target.leaf,
        );
        if self.target != target {
            return Err(OutputError::InvalidGrant);
        }
        Ok(())
    }
}

pub(crate) struct ClaimedGrant {
    grant: Arc<Grant>,
    token: String,
    plan_id: String,
}

impl ClaimedGrant {
    pub(crate) fn target_projection(&self) -> Value {
        self.grant.target.projection()
    }
    pub(crate) fn scope_hash(&self) -> &str {
        &self.grant.target.scope_hash
    }
}

pub(crate) struct OutputLease {
    grant: Arc<Grant>,
    attempted: bool,
}

pub(crate) struct OutputGrants {
    grants: Mutex<HashMap<String, Arc<Grant>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, OutputError> {
    mutex.lock().map_err(|_| OutputError::InvalidGrant)
}

fn overlap(a: &win::BoundPath, b: &win::BoundPath) -> bool {
    a.ids.contains(b.id()) || b.ids.contains(a.id())
}

fn effect_target(project: &str, branch: &str, id: &DirectoryId, leaf: &str) -> EffectTarget {
    // 固定 ASCII 键序及 UTF-8 JSON 字符串编码只用于 scope，不包含能力引用和显示路径。
    let purpose = "game_export";
    let string = |s: &str| serde_json::to_string(s).expect("serializing a string");
    let preimage = format!(
        "{{\"branchId\":{},\"directoryFileId\":{},\"leaf\":{},\"projectId\":{},\"purpose\":{},\"volumeSerial\":{}}}",
        string(branch),
        string(&id.directory_file_id),
        string(leaf),
        string(project),
        string(purpose),
        string(&id.volume_serial)
    );
    EffectTarget {
        project_id: project.into(),
        branch_id: branch.into(),
        leaf: leaf.into(),
        purpose: purpose.into(),
        scope_hash: manifest::digest(preimage.as_bytes()),
        volume_serial: id.volume_serial.clone(),
        directory_file_id: id.directory_file_id.clone(),
    }
}

fn validate_leaf(leaf: &str) -> Result<(), OutputError> {
    let len = leaf.encode_utf16().count();
    if len == 0
        || len > 255
        || leaf.ends_with([' ', '.'])
        || leaf
            .chars()
            .any(|c| c <= '\u{1f}' || "<>:\"/\\|?*".contains(c))
        || !win::is_nfc(leaf)
    {
        return Err(OutputError::InvalidLeaf);
    }
    let base = leaf
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered_port = ["COM", "LPT"].iter().any(|prefix| {
        matches!(
            base.strip_prefix(prefix),
            Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    });
    if numbered_port
        || matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
    {
        return Err(OutputError::InvalidLeaf);
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to String");
    }
    out
}

fn token(bytes: &[u8; 32]) -> String {
    const BASE64URL: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut result = String::with_capacity(43);
    for slice in bytes.chunks(3) {
        let a = slice[0];
        result.push(BASE64URL[(a >> 2) as usize] as char);
        let b = slice.get(1).copied().unwrap_or(0);
        result.push(BASE64URL[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        if slice.len() > 1 {
            let c = slice.get(2).copied().unwrap_or(0);
            result.push(BASE64URL[(((b & 15) << 2) | (c >> 6)) as usize] as char);
            if slice.len() > 2 {
                result.push(BASE64URL[(c & 63) as usize] as char);
            }
        }
    }
    result
}

impl OutputGrants {
    pub(crate) fn new() -> Self {
        Self {
            grants: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn select(
        &self,
        owner_hwnd: isize,
        scope: GrantScope<'_>,
        leaf: &str,
        protected_roots: &[&Path],
    ) -> Result<Option<GrantSelection>, OutputError> {
        validate_leaf(leaf)?;
        if !win::window_owner(owner_hwnd, true)
            || scope.generation.is_empty()
            || scope.project_id.is_empty()
            || scope.branch_id.is_empty()
            || protected_roots.len() < 3
        {
            return Err(OutputError::InvalidGrant);
        }
        let Some(parent) = picker::select(owner_hwnd, leaf)? else {
            return Ok(None);
        };
        self.bind_selected(owner_hwnd, scope, &parent, leaf, protected_roots)
            .map(Some)
    }

    // 路径入口仅供本模块接收原生选择器结果。生产调用方无法直接构造授权。
    fn bind_selected(
        &self,
        owner_hwnd: isize,
        scope: GrantScope<'_>,
        parent_path: &Path,
        leaf: &str,
        protected_roots: &[&Path],
    ) -> Result<GrantSelection, OutputError> {
        let at = Instant::now();
        if !win::window_owner(owner_hwnd, true) {
            return Err(OutputError::InvalidGrant);
        }
        let parent = win::bind_path(parent_path, true)?;
        let protected = protected_roots
            .iter()
            .map(|path| win::bind_path(path, false))
            .collect::<Result<Vec<_>, _>>()?;
        if protected.iter().any(|root| overlap(&parent, root)) {
            return Err(OutputError::UnsafePath);
        }
        let target = effect_target(scope.project_id, scope.branch_id, parent.id(), leaf);
        let grant = Arc::new(Grant {
            owner: owner_hwnd,
            generation: scope.generation.into(),
            at,
            parent,
            protected,
            target: target.clone(),
            life: Mutex::new(Life {
                revoked: false,
                claim: None,
            }),
        });
        let output_grant = token(&win::random::<32>()?);
        let mut grants = lock(&self.grants)?;
        // 已经 claim 的条目里，worker 单独持有租约。保留未失效的幂等 lookup。
        grants.retain(|_, entry| {
            entry.life.lock().is_ok_and(|life| {
                !life.revoked
                    && life.claim.as_ref().map_or_else(
                        || entry.at.elapsed() < AUTHORIZATION_AGE,
                        |claim| claim.started || claim.at.elapsed() < AUTHORIZATION_AGE,
                    )
            })
        });
        if grants.contains_key(&output_grant) {
            return Err(OutputError::InvalidGrant);
        }
        grants.insert(output_grant.clone(), grant);
        Ok(GrantSelection {
            output_grant,
            scope_hash: target.scope_hash.clone(),
            display_path: parent_path.join(leaf),
            target,
        })
    }

    fn lookup(&self, token: &str) -> Result<Arc<Grant>, OutputError> {
        lock(&self.grants)?
            .get(token)
            .cloned()
            .ok_or(OutputError::InvalidGrant)
    }

    pub(crate) fn claim(
        &self,
        token: &str,
        scope: GrantScope<'_>,
        owner_hwnd: isize,
        plan_id: &str,
    ) -> Result<ClaimedGrant, OutputError> {
        let grant = self.lookup(token)?;
        if plan_id.is_empty() || !grant.matches(scope, owner_hwnd) {
            return Err(OutputError::InvalidGrant);
        }
        grant.recheck()?;
        {
            let mut life = lock(&grant.life)?;
            match life.claim.as_ref() {
                _ if life.revoked => return Err(OutputError::InvalidGrant),
                Some(claim) if claim.plan_id == plan_id => {}
                Some(_) => return Err(OutputError::InvalidGrant),
                None if grant.at.elapsed() < AUTHORIZATION_AGE => {
                    life.claim = Some(Binding {
                        plan_id: plan_id.into(),
                        at: Instant::now(),
                        started: false,
                    });
                }
                None => return Err(OutputError::InvalidGrant),
            }
        }
        Ok(ClaimedGrant {
            grant,
            token: token.into(),
            plan_id: plan_id.into(),
        })
    }

    pub(crate) fn start(&self, claim: &ClaimedGrant) -> Result<OutputLease, OutputError> {
        let grant = self.lookup(&claim.token)?;
        if !Arc::ptr_eq(&grant, &claim.grant) {
            return Err(OutputError::InvalidGrant);
        }
        grant.recheck()?;
        {
            let mut life = lock(&grant.life)?;
            if life.revoked {
                return Err(OutputError::InvalidGrant);
            }
            let binding = life.claim.as_mut().ok_or(OutputError::InvalidGrant)?;
            if binding.started
                || binding.plan_id != claim.plan_id
                || binding.at.elapsed() >= AUTHORIZATION_AGE
            {
                return Err(OutputError::InvalidGrant);
            }
            binding.started = true;
        }
        Ok(OutputLease {
            grant,
            attempted: false,
        })
    }

    pub(crate) fn revoke_claim(&self, claim: &ClaimedGrant) {
        // 仅撤销本计划的授权。已经创建的其他目录授权仍可用于独立作业。
        let removed = self.grants.lock().ok().and_then(|mut grants| {
            if grants
                .get(&claim.token)
                .is_some_and(|grant| Arc::ptr_eq(grant, &claim.grant))
            {
                grants.remove(&claim.token)
            } else {
                None
            }
        });
        if let Some(grant) = removed
            && let Ok(mut life) = grant.life.lock()
        {
            life.revoked = true;
        }
    }

    pub(crate) fn revoke_owner(&self, owner_hwnd: isize, generation: &str) {
        let removed = {
            let Ok(mut grants) = self.grants.lock() else {
                return;
            };
            let mut removed = Vec::new();
            grants.retain(|_, grant| {
                let keep = grant.owner != owner_hwnd || grant.generation != generation;
                if !keep {
                    removed.push(grant.clone());
                }
                keep
            });
            removed
        };
        for grant in removed {
            if let Ok(mut life) = grant.life.lock() {
                life.revoked = true;
            }
        }
    }

    pub(crate) fn recover(
        &self,
        token: &str,
        scope: GrantScope<'_>,
        owner_hwnd: isize,
        expected_target: &EffectTarget,
        staged_id: &DirectoryId,
        manifest_hash: &str,
    ) -> Result<OutputReceipt, OutputError> {
        let grant = self.lookup(token)?;
        if !grant.matches(scope, owner_hwnd) || &grant.target != expected_target {
            return Err(OutputError::InvalidGrant);
        }
        grant.recheck()?;
        let _device = lock(&DEVICE_COMMIT)?;
        let life = lock(&grant.life)?;
        if life.revoked || life.claim.is_some() || grant.at.elapsed() >= AUTHORIZATION_AGE {
            return Err(OutputError::InvalidGrant);
        }
        reread(&grant, staged_id, manifest_hash).map_err(|_| OutputError::EffectUnknown)
    }
}

fn reread(
    grant: &Grant,
    expected_id: &DirectoryId,
    expected_hash: &str,
) -> Result<OutputReceipt, OutputError> {
    let final_dir = win::read_published(grant.parent.last(), &grant.target.leaf)?;
    let directory_id = win::identity(&final_dir, true)?;
    if &directory_id != expected_id {
        return Err(OutputError::InvalidPackage);
    }
    package::read_back(&final_dir, expected_hash, &|| Ok(()))?;
    Ok(OutputReceipt {
        target: grant.target.clone(),
        directory_id,
        manifest_hash: expected_hash.into(),
    })
}

impl OutputLease {
    pub(crate) fn publish(
        &mut self,
        site: &Path,
        expected_manifest_hash: &str,
        cancelled: impl Fn() -> bool,
        mut effect_event: impl FnMut(CommitEvent<'_>) -> Result<(), OutputError>,
    ) -> Result<OutputReceipt, OutputError> {
        if std::mem::replace(&mut self.attempted, true) {
            return Err(OutputError::InvalidGrant);
        }
        let grant = &self.grant;
        let check = || {
            if cancelled() {
                return Err(OutputError::Cancelled);
            }
            grant.require_owner()?;
            if lock(&grant.life)?.revoked {
                Err(OutputError::InvalidGrant)
            } else {
                Ok(())
            }
        };
        check()?;
        grant.recheck()?;
        effect_event(CommitEvent::Planned {
            target: &grant.target,
            manifest_hash: expected_manifest_hash,
        })?;
        let mut stage =
            package::Stage::new(grant.parent.last(), site, expected_manifest_hash, &check)?;
        let _device = lock(&DEVICE_COMMIT)?;
        grant.recheck()?;
        let life = lock(&grant.life)?;
        if life.revoked {
            return Err(OutputError::InvalidGrant);
        }
        if cancelled() {
            return Err(OutputError::Cancelled);
        }

        // 持设备提交锁和授权门，协调者落稳 submitting 后才调用无覆盖改名。
        // 此后不再按取消清理最终目录，读取或回执失败交还同一 effect 对账。
        effect_event(CommitEvent::Submitting {
            target: &grant.target,
            staged_id: &stage.id,
            manifest_hash: expected_manifest_hash,
        })?;
        stage.publish(grant.parent.last(), &grant.target.leaf)?;
        drop(life);
        win::flush_directory(grant.parent.last()).map_err(|_| OutputError::EffectUnknown)?;
        let receipt = reread(grant, &stage.id, expected_manifest_hash)
            .map_err(|_| OutputError::EffectUnknown)?;
        effect_event(CommitEvent::Known(&receipt)).map_err(|_| OutputError::EffectUnknown)?;
        Ok(receipt)
    }
}
