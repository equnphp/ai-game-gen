use crate::Level;
use gamegen_editor_native::{core_host::CoreHost, locations, request};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const DIRECTORY: &str = "LanternKeeper.ggproject";
const EXTENSION: &str = "gamegen.examples.lanternKeeper.v1";
const MAX_LEVELS: usize = 128;
const MAX_CELLS: usize = 10_000;

pub fn open_levels() -> Result<(PathBuf, Vec<Level>), String> {
    let (bundle, root) = locations()?;
    let path = root.join(DIRECTORY);
    if !directory_exists(&path)? {
        let staging = Staging::create(&root)?;
        seed_project(&bundle, &staging.0)?;
        match publish(&staging.0.join(DIRECTORY), &path) {
            Ok(()) => {
                #[cfg(target_os = "linux")]
                fs::File::open(&root)
                    .and_then(|directory| directory.sync_all())
                    .map_err(|error| format!("无法确认工程目录持久化（{error}）"))?;
            }
            // 并发实例可能已经发布了完整工程；只读打开胜出的目录。
            Err(_) if directory_exists(&path)? => {}
            Err(error) => return Err(format!("无法发布《守灯人》工程（{error}）")),
        }
    }
    let mut host = CoreHost::open(&bundle, &root)?;
    let opened = request(
        &mut host,
        "project.open",
        None,
        None,
        json!({"directory": DIRECTORY, "mode": "read_only"}),
    )?;
    let project = string(&opened["projectId"])?;
    let levels = read_levels(&mut host, project)?;
    request(&mut host, "project.close", Some(project), None, json!({}))?;
    host.shutdown()?;
    Ok((path, levels))
}

fn seed_project(bundle: &Path, staging: &Path) -> Result<(), String> {
    let fixtures: Vec<Value> = serde_json::from_str(include_str!("levels.json"))
        .map_err(|error| format!("内置关卡无法读取（{error}）"))?;
    if fixtures.is_empty() || fixtures.len() > MAX_LEVELS {
        return Err("内置关卡数量无效".into());
    }
    let ids: Vec<String> = fixtures.iter().map(|_| id()).collect();
    let mut host = CoreHost::open(bundle, staging)?;
    let created = request(
        &mut host,
        "project.create",
        None,
        None,
        json!({"directory": DIRECTORY, "name": "守灯人", "projectId": id(),
            "settingsId": id(), "defaultSceneId": ids[0]}),
    )?;
    let project = string(&created["projectId"])?;
    let revision = string(&created["headRevision"])?;
    let initial = read_scene(&mut host, project, &ids[0])?;
    let initial_plane = initial["body"]["planes"]
        .as_object()
        .filter(|planes| planes.len() == 1)
        .and_then(|planes| planes.keys().next())
        .ok_or("Core 初始场景缺少默认平面")?;

    let mut operations = Vec::new();
    for (order, fixture) in fixtures.iter().enumerate() {
        let name = string(&fixture["name"])?;
        let rows: Vec<String> =
            serde_json::from_value(fixture["rows"].clone()).map_err(|_| "内置关卡行格式无效")?;
        let Level { width, height, .. } = Level::parse(name.to_owned(), &rows)?;
        let plane = if order == 0 {
            initial_plane.clone()
        } else {
            id()
        };
        let mut metadata = json!({"kind": "level", "name": name, "order": order,
            "width": width, "height": height});
        if order == 0 {
            // 关卡索引绑定到项目默认场景；普通的编辑器场景即使同名也不会被游戏读取。
            metadata["sceneIds"] = json!(ids);
        }
        let mut entities = Map::new();
        entities.insert(id(), entity("关卡配置", &plane, -1, -1, metadata));
        for (y, row) in rows.iter().enumerate() {
            for (x, cell) in row.bytes().enumerate() {
                let roles: &[(&str, &str)] = match cell {
                    b'#' => &[("wall", "墙")],
                    b'@' => &[("player", "守灯人")],
                    b'$' => &[("box", "灯箱")],
                    b'.' => &[("target", "灯座")],
                    b'*' => &[("box", "灯箱"), ("target", "灯座")],
                    b'+' => &[("player", "守灯人"), ("target", "灯座")],
                    b' ' => &[],
                    _ => return Err("内置关卡包含未知图块".into()),
                };
                for &(kind, label) in roles {
                    entities.insert(
                        id(),
                        entity(label, &plane, x as i32, y as i32, json!({"kind": kind})),
                    );
                }
            }
        }
        if order == 0 {
            // 保留 Core 创建的默认场景 ID 和平面。扩展数据随实体集合整体写入。
            operations.push(
                json!({"kind":"set_field", "documentId":ids[0], "path":"/name", "value":name}),
            );
            operations.push(json!({"kind":"set_field", "documentId":ids[0], "path":"/entities", "value":entities}));
        } else {
            operations.push(json!({"kind":"create_document", "documentId":ids[order],
                "documentKind":"scene", "schemaVersion":2, "body":{"name":name,
                    "planes":{(plane):{"name":"关卡地面", "baseHeight":0}},
                    "entities":entities, "extensions":{}}}));
        }
    }
    let proposal = request(
        &mut host,
        "document.propose",
        Some(project),
        Some(revision),
        json!({"operations": operations}),
    )?;
    let validated = request(
        &mut host,
        "document.validate",
        Some(project),
        None,
        json!({"proposalId": proposal["proposalId"], "proposalHash": proposal["proposalHash"]}),
    )?;
    let committed = request(
        &mut host,
        "document.commit",
        Some(project),
        Some(revision),
        json!({"proposalId": proposal["proposalId"], "validatedHash": validated["validatedHash"]}),
    )?;
    if committed["durable"] != true {
        return Err("关卡事务未返回持久化回执".into());
    }
    request(&mut host, "project.close", Some(project), None, json!({}))?;
    host.shutdown()
}

fn entity(name: &str, plane: &str, x: i32, y: i32, extras: Value) -> Value {
    json!({"name":name, "parentId":null,
        "transform":{"x":x, "y":y, "rotation":0, "scaleX":1, "scaleY":1},
        "spatial":{"planeId":plane, "heightOffset":0, "vertical":{"min":0, "max":0},
            "visualOffset":{"x":0, "y":0}},
        "components":{}, "extensions":{(EXTENSION):extras}})
}

fn read_levels(host: &mut CoreHost, project: &str) -> Result<Vec<Level>, String> {
    let info = request(host, "project.read", Some(project), None, json!({}))?;
    let default_id = string(&info["rootDocuments"]["defaultSceneId"])?;
    let revision = string(&info["headRevision"])?;
    let first = read_scene(host, project, default_id)?;
    ensure_revision(&first, revision)?;
    let marker = level_marker(entities(&first)?)?;
    let scene_ids = marker["extensions"][EXTENSION]["sceneIds"]
        .as_array()
        .filter(|ids| !ids.is_empty() && ids.len() <= MAX_LEVELS && ids[0] == default_id)
        .ok_or("工程缺少有效的《守灯人》关卡索引")?;
    let mut seen = HashSet::new();
    let mut levels = Vec::with_capacity(scene_ids.len());
    for (order, value) in scene_ids.iter().enumerate() {
        let scene_id = string(value)?;
        if !seen.insert(scene_id)
            || !Uuid::parse_str(scene_id)
                .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == scene_id)
        {
            return Err("关卡索引包含重复或无效场景 ID".into());
        }
        if order == 0 {
            levels.push(decode_level(&first, order)?);
        } else {
            let scene = read_scene(host, project, scene_id)?;
            ensure_revision(&scene, revision)?;
            levels.push(decode_level(&scene, order)?);
        }
    }
    // 普通读取可能与编辑器同时发生。拒绝把不同提交中的关卡拼成一组。
    let final_info = request(host, "project.read", Some(project), None, json!({}))?;
    if final_info["headRevision"] != revision {
        return Err("工程在读取关卡期间被修改，请重新打开游戏".into());
    }
    Ok(levels)
}

fn ensure_revision(scene: &Value, revision: &str) -> Result<(), String> {
    if scene["revision"] != revision {
        return Err("工程在读取关卡期间被修改，请重新打开游戏".into());
    }
    Ok(())
}

fn read_scene(host: &mut CoreHost, project: &str, scene: &str) -> Result<Value, String> {
    let reply = request(
        host,
        "document.read",
        Some(project),
        None,
        json!({"documentId": scene}),
    )?;
    if reply["kind"] != "scene" || reply["schemaVersion"] != 2 || reply["documentId"] != scene {
        return Err("关卡引用必须指向 Scene v2 文档".into());
    }
    Ok(reply)
}

fn entities(scene: &Value) -> Result<&Map<String, Value>, String> {
    scene["body"]["entities"]
        .as_object()
        .ok_or_else(|| "关卡缺少实体集合".into())
}

fn level_marker(entities: &Map<String, Value>) -> Result<&Value, String> {
    let mut markers = entities
        .values()
        .filter(|e| e["extensions"][EXTENSION]["kind"] == "level");
    let marker = markers.next().ok_or("场景缺少《守灯人》关卡配置")?;
    if markers.next().is_some() {
        return Err("场景包含多个关卡配置".into());
    }
    Ok(marker)
}

fn decode_level(scene: &Value, order: usize) -> Result<Level, String> {
    let entities = entities(scene)?;
    let marker = level_marker(entities)?;
    let metadata = &marker["extensions"][EXTENSION];
    let width = integer(&metadata["width"])?;
    let height = integer(&metadata["height"])?;
    dimensions(width, height)?;
    if metadata["order"].as_u64() != Some(order as u64) {
        return Err("关卡次序与场景索引不一致".into());
    }
    let plane = string(&marker["spatial"]["planeId"])?;
    let mut cells = vec![0; width * height];
    for tile in entities.values() {
        let Some(kind) = tile["extensions"].get(EXTENSION) else {
            continue;
        };
        let bit = match kind["kind"].as_str() {
            Some("level") => continue,
            Some("wall") => 1,
            Some("player") => 2,
            Some("box") => 4,
            Some("target") => 8,
            _ => return Err("场景包含未知的关卡实体类型".into()),
        };
        if !tile["parentId"].is_null() || tile["spatial"]["planeId"] != plane {
            return Err("关卡图块必须是同平面上的根实体".into());
        }
        let x = coordinate(&tile["transform"]["x"], width)?;
        let y = coordinate(&tile["transform"]["y"], height)?;
        let cell = &mut cells[y * width + x];
        if *cell & bit != 0 {
            return Err("同一格包含重复的关卡实体".into());
        }
        *cell |= bit;
    }
    let rows = cells
        .chunks_exact(width)
        .map(|row| {
            row.iter()
                .map(|&cell| match cell {
                    0 => Ok(' '),
                    1 => Ok('#'),
                    2 => Ok('@'),
                    4 => Ok('$'),
                    8 => Ok('.'),
                    10 => Ok('+'),
                    12 => Ok('*'),
                    _ => Err("同一格的关卡实体互相冲突".to_owned()),
                })
                .collect::<Result<String, String>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    Level::parse(string(&scene["body"]["name"])?.to_owned(), &rows)
}

fn dimensions(width: usize, height: usize) -> Result<(), String> {
    if width == 0
        || height == 0
        || width
            .checked_mul(height)
            .is_none_or(|area| area > MAX_CELLS)
    {
        return Err("关卡尺寸无效".into());
    }
    Ok(())
}

fn integer(value: &Value) -> Result<usize, String> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| "关卡尺寸无效".into())
}

fn coordinate(value: &Value, bound: usize) -> Result<usize, String> {
    value
        .as_f64()
        .filter(|n| *n >= 0.0 && *n < bound as f64 && n.fract() == 0.0)
        .map(|n| n as usize)
        .ok_or_else(|| "关卡实体坐标必须落在网格内".into())
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn string(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "关卡数据缺少字符串字段".into())
}

fn directory_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !is_reparse_point(&meta) => Ok(true),
        Ok(_) => Err("《守灯人》工程路径已被其他文件或链接占用".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

struct Staging(PathBuf);

impl Staging {
    fn create(root: &Path) -> Result<Self, String> {
        // 暂存目录与正式工程同卷，且只有本次创建的唯一目录会被清理。
        let path = root.join(format!(".lantern-keeper-{}", id()));
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    // 原子重命名禁止覆盖任何已有目标。
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    let status = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let from: Vec<_> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<_> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // 同卷发布只使用 MOVEFILE_WRITE_THROUGH，保持目标拒绝覆盖。
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 8) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn publish(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
