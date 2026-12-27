//! M4 原生运行数据。开发档在独立的宿主回执下核对，不产生导出许可或正式存档。
pub use super::playback::PlayerSlot;
use super::{
    CoreHost, INVALID, MISSING, MOTION_CATALOG, REF_KEYS, StaticMap, digest, identity,
    player_space, projection, read_retained,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;

const PROFILE: &str = "gg-android-motion-flat-test-1";
const FORMAT: &str = "gg-motion-player/1";
const RECEIPT: &str = "gg-motion-host-test-receipt/1";
const BAD: &str = "MOVE_PLAYER_INVALID";
const KIT: &str = "MOVE_PLAYER_BINDING_MISMATCH";
const LIMIT: &str = "MOVE_PLAYER_LIMIT";
const SPACE: &str = "blocks/space.json";
const INDEX: &str = "index.json";
const K: usize = 1024;
type Result<T> = std::result::Result<T, &'static str>;
type Files = BTreeMap<String, Vec<u8>>;

fn sha(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
fn hash_ok(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|v| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut v = serde_json::to_value(value).map_err(|_| BAD)?;
    v.sort_all_objects();
    serde_json::to_vec(&v).map_err(|_| BAD)
}

// 重建闭合类型并核原始字节，拒绝重复键、别名、前后缀和非规范数字。
fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    let value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if encode(&value)? != bytes {
        return Err(BAD);
    }
    Ok(value)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileRow {
    logical_name: String,
    bytes: u64,
    sha256: String,
}
impl FileRow {
    pub fn new(name: &str, data: &[u8]) -> Self {
        Self {
            logical_name: name.into(),
            bytes: data.len() as u64,
            sha256: sha(data),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    format: String,
    profile_id: String,
    profile_hash: String,
    source_manifest_hash: String,
    entry_document_id: String,
    locale: u8,
    rules_hash: String,
    capabilities: Vec<String>,
    blocks: Vec<FileRow>,
    projection_hash: String,
    notices: Vec<FileRow>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ZoneBlock {
    zone_id: String,
    layer_id: String,
    plane_id: String,
    width: usize,
    height: usize,
    walkable: Vec<u8>,
}

// 回执来自受信宿主的独立持有项，不能在扫描游戏目录时发现或由索引“补齐”。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    format: String,
    snapshot_ref: Value,
    entry_document_id: String,
    source_hash: String,
    profile_id: String,
    profile_hash: String,
    rules_hash: String,
    projection_hash: String,
    index_hash: String,
    supported_capabilities: Vec<String>,
}

// 仅由受控测试构建给出，不能反向采用安装包自报的能力。
pub struct TestBuild {
    compiler_build: String,
    player_build: String,
    rules_hash: String,
    supported: Vec<String>,
}
impl TestBuild {
    /// 调用侧负责控制同代构建材料的来源。此处仅派生开发档身份，不签发正式构建或安装凭证。
    pub fn from_inputs(
        compiler_build: String,
        player_build: String,
        mut inputs: Vec<FileRow>,
        supported: Vec<String>,
    ) -> Result<Self> {
        inputs.sort_by(|a, b| a.logical_name.cmp(&b.logical_name));
        if inputs.is_empty()
            || inputs
                .windows(2)
                .any(|p| p[0].logical_name == p[1].logical_name)
            || inputs.iter().any(|r| {
                r.bytes == 0
                    || !hash_ok(&r.sha256)
                    || r.logical_name
                        .split('/')
                        .any(|part| matches!(part, "" | "." | ".."))
                    || r.logical_name.contains(['\\', ':'])
            })
        {
            return Err(KIT);
        }
        let rules_hash =
            digest(&json!({"semantics":"gg-motion-flat-runtime/1","tickHz":60,"inputs":inputs}))?;
        let build = Self {
            compiler_build,
            player_build,
            rules_hash,
            supported,
        };
        build.profile()?;
        Ok(build)
    }

    fn profile(&self) -> Result<String> {
        if ![&self.compiler_build, &self.player_build, &self.rules_hash]
            .into_iter()
            .all(|v| hash_ok(v))
            || self.supported.is_empty()
            || self.supported.windows(2).any(|p| p[0] >= p[1])
            || self
                .supported
                .iter()
                .any(|v| !SUPPORTED.contains(&v.as_str()))
        {
            return Err(KIT);
        }
        digest(
            &json!({"profileId":PROFILE,"hostAbi":"arm64-v8a","compilerBuild":self.compiler_build,
            "playerBuild":self.player_build,"rulesHash":self.rules_hash,"capabilities":self.supported}),
        )
    }
}

const SUPPORTED: [&str; 11] = [
    "motion.actor.circle.v1",
    "motion.checkpoint.v1",
    "motion.collision.sweep.v1",
    "motion.contact.v1",
    "motion.flat.v1",
    "motion.flow.v1",
    "motion.gate.v1",
    "motion.navigation.grid.v1",
    "motion.save.v2",
    "motion.sensor.v1",
    "motion.transfer.v1",
];

// 编译时从已核正文推导，玩家启动时再从包内原件独立推导。动态门和禁用形状仍要能识别。
fn required(body: &Value) -> Result<Vec<String>> {
    let mut caps = BTreeSet::from([
        "motion.actor.circle.v1",
        "motion.collision.sweep.v1",
        "motion.flat.v1",
        "motion.navigation.grid.v1",
        "motion.save.v2",
    ]);
    for shape in body["shapes"].as_object().ok_or(BAD)?.values() {
        match shape["role"].as_str() {
            Some("sensor") => {
                caps.insert("motion.sensor.v1");
            }
            Some("solid" | "gate") => {
                caps.insert("motion.contact.v1");
                if shape["role"] == "gate" {
                    caps.insert("motion.gate.v1");
                }
            }
            Some("decor") => (),
            _ => return Err(BAD),
        }
    }
    for flow in body["flows"].as_object().ok_or(BAD)?.values() {
        caps.insert("motion.flow.v1");
        match flow["action"]["type"].as_str() {
            Some("checkpoint") => {
                caps.insert("motion.checkpoint.v1");
            }
            Some("transfer") => {
                caps.insert("motion.transfer.v1");
            }
            Some("setOpen" | "signal" | "complete") => (),
            _ => return Err(BAD),
        }
    }
    Ok(caps.into_iter().map(str::to_owned).collect())
}

fn checked_ref(snapshot: &Value) -> Result<()> {
    if snapshot
        .as_object()
        .is_none_or(|v| v.len() != REF_KEYS.len())
        || snapshot["schemaCatalogHash"] != MOTION_CATALOG
        || !snapshot["manifestHash"].as_str().is_some_and(hash_ok)
    {
        return Err(INVALID);
    }
    let rev = snapshot["headRevision"].as_str().ok_or(INVALID)?;
    if !rev.parse::<u64>().is_ok_and(|n| n.to_string() == rev) {
        return Err(INVALID);
    }
    for field in ["projectId", "branchId", "snapshotId"] {
        identity(&snapshot[field])?;
    }
    Ok(())
}

pub struct Candidate {
    pub files: Files,
    // 不能随 files 打进 assets。由独立宿主持有，交给同一作业的回读端。
    pub host_receipt: Vec<u8>,
}

/// 只能按已选择快照创建独立导出读者，函数不接收预览实例或任意地图正文。
pub fn compile_selected(
    host: &mut CoreHost,
    selected: &Value,
    entry: &str,
    locale: u8,
    build: &TestBuild,
) -> std::result::Result<Candidate, String> {
    let map = read_retained(host, selected, entry, "game_export")?;
    compile(&map, selected, locale, build).map_err(str::to_owned)
}

fn compile(map: &StaticMap, selected: &Value, locale: u8, build: &TestBuild) -> Result<Candidate> {
    if locale > 6 {
        return Err(BAD);
    }
    let mut snapshot = json!({});
    for k in REF_KEYS {
        snapshot[k] = selected[k].clone();
    }
    checked_ref(&snapshot)?;
    let profile = build.profile()?;
    player_space::validate(&map.entry, &map.body)?;
    let caps = required(&map.body)?;
    if caps.iter().any(|c| !build.supported.contains(c)) {
        return Err(MISSING);
    }
    let projection = map.player_hash(&build.rules_hash, &caps)?;
    let mut files = map.player_blocks()?;
    let index = Index {
        format: FORMAT.into(),
        profile_id: PROFILE.into(),
        profile_hash: profile.clone(),
        source_manifest_hash: snapshot["manifestHash"].as_str().ok_or(INVALID)?.into(),
        entry_document_id: map.entry.clone(),
        locale,
        rules_hash: build.rules_hash.clone(),
        capabilities: caps,
        blocks: files
            .iter()
            .map(|(name, bytes)| FileRow::new(name, bytes))
            .collect(),
        projection_hash: projection.clone(),
        notices: Vec::new(),
    };
    let data = encode(&index)?;
    let receipt = Receipt {
        format: RECEIPT.into(),
        snapshot_ref: snapshot,
        entry_document_id: map.entry.clone(),
        source_hash: map.source_hash().into(),
        profile_id: PROFILE.into(),
        profile_hash: profile,
        rules_hash: build.rules_hash.clone(),
        projection_hash: projection,
        index_hash: sha(&data),
        supported_capabilities: build.supported.clone(),
    };
    files.insert(INDEX.into(), data);
    let candidate = Candidate {
        files,
        host_receipt: encode(&receipt)?,
    };
    // 在离开编译边界前按玩家的规则重读，不能产出已知不可启动的候选。
    load(
        build,
        &candidate.host_receipt,
        candidate
            .files
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice())),
    )?;
    Ok(candidate)
}

fn notice_name(path: &str) -> bool {
    path.strip_prefix("notices/")
        .and_then(|s| s.strip_suffix(".txt"))
        .is_some_and(|id| {
            (1..=64).contains(&id.len())
                && id.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        })
}

fn item_limit(name: &str) -> Result<usize> {
    if name.len() > 80 {
        return Err(BAD);
    }
    match name {
        INDEX => Ok(64 * K),
        SPACE => Ok(1024 * K),
        _ if notice_name(name) => Ok(256 * K),
        _ => {
            let id = name
                .strip_prefix("blocks/zones/")
                .and_then(|s| s.strip_suffix(".json"))
                .ok_or(BAD)?;
            identity(&json!(id))?;
            Ok(64 * K)
        }
    }
}

fn check_rows(rows: &[FileRow], notices: bool, files: &BTreeMap<&str, &[u8]>) -> Result<()> {
    if (notices && rows.len() > 32) || (!notices && !(2..=5).contains(&rows.len())) {
        return Err(LIMIT);
    }
    let mut total = 0;
    let mut last = "";
    for row in rows {
        let name = row.logical_name.as_str();
        if name <= last || name == INDEX || notice_name(name) != notices {
            return Err(BAD);
        }
        let bytes = files.get(name).ok_or(BAD)?;
        if bytes.is_empty() || bytes.len() > item_limit(name)? {
            return Err(LIMIT);
        }
        total += bytes.len();
        if total > if notices { 2048 * K } else { 1280 * K } {
            return Err(LIMIT);
        }
        if row != &FileRow::new(name, bytes) {
            return Err(BAD);
        }
        last = name;
    }
    Ok(())
}

pub struct LoadedPlayer {
    map: StaticMap,
    index: Index,
}

impl LoadedPlayer {
    pub fn actors(&self) -> impl Iterator<Item = &str> {
        self.map.actor_ids()
    }
    pub fn locale(&self) -> u8 {
        self.index.locale
    }
    pub fn slot(&self, actor: &str, root: &Path, id: &str) -> Result<PlayerSlot> {
        PlayerSlot::for_test_projection(
            &self.map,
            actor,
            root,
            id,
            &self.index.projection_hash,
            &self.index.rules_hash,
            &self.index.capabilities,
        )
    }
}

// 一份玩家资产必须只有一个目录项，避免其它路径静默改变同一文件的内容。
#[cfg(any(target_os = "android", target_os = "linux"))]
fn private_member(regular: bool, links: u64, bytes: u64, limit: usize) -> bool {
    regular && links == 1 && bytes > 0 && bytes <= limit as u64
}

/// 供宿主在独占、不可并发修改的私有解包目录中复读。文件名来自逐项枚举，
/// 拒绝跟随链接，枚举结果和累计预算都需在分配文件内容前检查。
#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn load_directory(build: &TestBuild, receipt: &[u8], root: &Path) -> Result<LoadedPlayer> {
    use std::{
        fs,
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    if !root.is_absolute() || !fs::symlink_metadata(root).map_err(|_| BAD)?.is_dir() {
        return Err(BAD);
    }
    let mut pending = vec![String::new()];
    let mut files = Files::new();
    let mut remaining = [1280 * K, 2048 * K, 64 * K];
    while let Some(dir) = pending.pop() {
        let folder = root.join(&dir);
        for item in fs::read_dir(folder).map_err(|_| BAD)? {
            let item = item.map_err(|_| BAD)?;
            let local = item.file_name().into_string().map_err(|_| BAD)?;
            let name = if dir.is_empty() {
                local
            } else {
                format!("{dir}/{local}")
            };
            let kind = item.file_type().map_err(|_| BAD)?;
            if kind.is_dir() && matches!(name.as_str(), "blocks" | "blocks/zones" | "notices") {
                pending.push(name);
                continue;
            }
            if !kind.is_file() || files.len() >= 38 {
                return Err(BAD);
            }
            let group = if name == INDEX {
                2
            } else {
                usize::from(notice_name(&name))
            };
            let limit = item_limit(&name)?.min(remaining[group]);
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(item.path())
                .map_err(|_| BAD)?;
            let meta = file.metadata().map_err(|_| BAD)?;
            if !private_member(meta.is_file(), meta.nlink(), meta.len(), limit) {
                return Err(BAD);
            }
            let mut data = Vec::with_capacity(meta.len() as usize);
            file.take(meta.len() + 1)
                .read_to_end(&mut data)
                .map_err(|_| BAD)?;
            if data.len() as u64 != meta.len() {
                return Err(BAD);
            }
            remaining[group] -= data.len();
            if files.insert(name, data).is_some() {
                return Err(BAD);
            }
        }
    }
    load(
        build,
        receipt,
        files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
    )
}

/// 宿主交付原始条目，保留重名以便检查。只接受已剥离协议目录的常规文件，绝不按条目名打开工程。
pub fn load<'a>(
    build: &TestBuild,
    host_receipt: &[u8],
    entries: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<LoadedPlayer> {
    if host_receipt.len() > 64 * K {
        return Err(LIMIT);
    }
    let receipt: Receipt = decode(host_receipt)?;
    checked_ref(&receipt.snapshot_ref)?;
    if receipt.format != RECEIPT
        || receipt.profile_id != PROFILE
        || receipt.profile_hash != build.profile()?
        || receipt.rules_hash != build.rules_hash
        || receipt.supported_capabilities != build.supported
        || !hash_ok(&receipt.source_hash)
    {
        return Err(KIT);
    }
    let mut files = BTreeMap::new();
    for (name, bytes) in entries {
        if files.len() >= 38 || bytes.is_empty() || bytes.len() > item_limit(name)? {
            return Err(LIMIT);
        }
        if files.insert(name, bytes).is_some() {
            return Err(BAD);
        }
    }
    let bytes = files.remove(INDEX).ok_or(BAD)?;
    if sha(bytes) != receipt.index_hash {
        return Err(KIT);
    }
    let index: Index = decode(bytes)?;
    if index.format != FORMAT
        || index.locale > 6
        || index.profile_id != PROFILE
        || index.profile_hash != receipt.profile_hash
        || index.entry_document_id != receipt.entry_document_id
        || index.rules_hash != receipt.rules_hash
        || index.projection_hash != receipt.projection_hash
        || receipt.snapshot_ref["manifestHash"] != index.source_manifest_hash
    {
        return Err(KIT);
    }
    if index.blocks.len() + index.notices.len() != files.len() {
        return Err(BAD);
    }
    check_rows(&index.blocks, false, &files)?;
    check_rows(&index.notices, true, &files)?;
    let body: Value = decode(files.get(SPACE).ok_or(BAD)?)?;
    player_space::validate(&index.entry_document_id, &body)?;
    if required(&body)? != index.capabilities
        || index
            .capabilities
            .iter()
            .any(|c| !build.supported.contains(c))
    {
        return Err(MISSING);
    }

    let zones = body["zones"].as_object().ok_or(BAD)?;
    if zones.len() + 1 != index.blocks.len() {
        return Err(BAD);
    }
    let mut terrain = BTreeMap::new();
    for (id, row) in zones {
        let name = format!("blocks/zones/{id}.json");
        let z: ZoneBlock = decode(files.get(name.as_str()).ok_or(BAD)?)?;
        if &z.zone_id != id
            || row["layerId"] != z.layer_id
            || row["planeId"] != z.plane_id
            || !(1..=128).contains(&z.width)
            || !(1..=128).contains(&z.height)
            || z.walkable.len() != z.width * z.height
            || z.walkable.iter().any(|&v| v > 1)
        {
            return Err(BAD);
        }
        terrain.insert(
            id.clone(),
            (
                z.width,
                z.height,
                z.walkable.into_iter().map(|v| v == 1).collect(),
            ),
        );
    }
    let map = projection::from_player(
        &receipt.source_hash,
        &index.entry_document_id,
        body,
        terrain,
    )?;
    // 由解码后的真实地形重新生成投影，不能只比较两个声明相同的摘要字符串。
    if map.player_hash(&index.rules_hash, &index.capabilities)? != index.projection_hash {
        return Err(KIT);
    }
    Ok(LoadedPlayer { map, index })
}
