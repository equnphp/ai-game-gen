//! 仅供 Android shell 测试使用的公开 Core ABI 夹具，不进入应用、不替换 CoreHost。
//! 正式宿主要求系统安装目录和 APK 清单。此处只验证独立 Core 的事务和固定快照，
//! 不把 ABI 回读当作安装宿主、对话或 UI 已通过。依赖 TMPDIR 下同次构建的
//! libggcore.so、libgg_sqlite3.so 及 GG_ACTOR_{CORE,SQLITE}_SHA256（64 位十六进制）。
#![cfg(all(test, gg_android_fps, target_os = "android"))]

use serde_json::{Value, json};
use std::{
    ffi::{CString, c_void},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

const BLOCK: usize = 1 << 20;
const DIRECTORY: &str = "ActorAbi.ggproject";

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        // 只释放本次创建的随机目录，不删父测试槽或外部输入。失败留给调用者核查。
        if fs::canonicalize(&self.0).ok().as_ref() == Some(&self.0)
            && let Err(e) = fs::remove_dir_all(&self.0)
        {
            eprintln!("临时工程清理失败 {:?} {e}", self.0);
        }
    }
}

// 仅与 gg_core_v1.h 对应的固定 ABI 类型。无动态路径参数、无对项目内文件的执行。
#[repr(C)]
struct Bytes {
    data: *const u8,
    len: u64,
}
fn bytes(s: &[u8]) -> Bytes {
    Bytes {
        data: s.as_ptr(),
        len: s.len() as u64,
    }
}
#[repr(C)]
#[derive(Default)]
struct Buffer {
    data: *const u8,
    len: u64,
    token: u64,
}
#[repr(C)]
struct Config {
    size: u32,
    abi: u32,
    root: Bytes,
    flags: u32,
    reserved: u32,
}
type Status = i32;
struct Core {
    id: u64,
    project: String,
    api: *mut c_void,
}
macro_rules! symbol {
    ($api:expr, $name:literal, $ty:ty) => {{
        let addr = unsafe { libc::dlsym($api, concat!($name, "\0").as_ptr().cast()) };
        assert!(!addr.is_null(), "{}", $name);
        unsafe { std::mem::transmute::<*mut c_void, $ty>(addr) }
    }};
}
fn component(dir: &Path, name: &str, expected: &str) -> *mut c_void {
    let f = dir.join(name);
    assert_eq!(f.canonicalize().unwrap(), f);
    let hash = std::env::var(expected).expect("缺少独立测试组件的构建摘要");
    assert_eq!(
        crate::job_store::digest(&fs::read(&f).unwrap()),
        format!("sha256:{}", hash.to_ascii_lowercase())
    );
    let path = CString::new(f.to_str().unwrap()).unwrap();
    // 测试进程持有同一代库至退出，避免工作线程回收期间卸载。
    let h = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW) };
    assert!(!h.is_null(), "{name}");
    h
}
impl Core {
    fn take(&self, mut b: Buffer) -> Vec<u8> {
        let release = symbol!(
            self.api,
            "gg_buffer_release",
            unsafe extern "C" fn(*mut Buffer) -> Status
        );
        let valid =
            b.len <= 3 * BLOCK as u64 && (b.len == 0 || (!b.data.is_null() && b.token != 0));
        let data = if valid && b.len != 0 {
            unsafe { std::slice::from_raw_parts(b.data, b.len as usize) }.to_vec()
        } else {
            vec![]
        };
        assert_eq!(unsafe { release(&mut b) }, 0);
        assert!(valid);
        data
    }
    fn check(&self, status: Status, error: Buffer) {
        let info = self.take(error);
        assert_eq!(status, 0, "{}", String::from_utf8_lossy(&info));
    }
    fn new(api: *mut c_void, dir: &Path, project: String) -> Self {
        let abi = symbol!(api, "gg_abi_version", unsafe extern "C" fn() -> u32);
        assert_eq!(unsafe { abi() }, 0x10000);
        let create = symbol!(
            api,
            "gg_core_create",
            unsafe extern "C" fn(*const Config, *mut u64, *mut Buffer) -> Status
        );
        let cfg = Config {
            size: size_of::<Config>() as u32,
            abi: 0x10000,
            root: bytes(dir.to_str().unwrap().as_bytes()),
            flags: 0,
            reserved: 0,
        };
        let mut err = Buffer::default();
        let mut id = 0;
        let status = unsafe { create(&cfg, &mut id, &mut err) };
        let c = Self { id, project, api };
        c.check(status, err);
        assert_ne!(id, 0);
        c
    }
    fn close(self) {
        self.ok("project.close", None, json!({}));
        let destroy = symbol!(
            self.api,
            "gg_core_destroy",
            unsafe extern "C" fn(u64, *mut Buffer) -> Status
        );
        let mut err = Buffer::default();
        self.check(unsafe { destroy(self.id, &mut err) }, err);
    }
    fn task(&self, send: impl FnOnce(*mut u64, *mut Buffer) -> Status) -> (Value, Vec<u8>) {
        let poll = symbol!(
            self.api,
            "gg_task_poll",
            unsafe extern "C" fn(u64, u64, *mut Buffer, *mut Buffer) -> Status
        );
        let result = symbol!(
            self.api,
            "gg_task_take_result",
            unsafe extern "C" fn(u64, u64, *mut Buffer, *mut Buffer, *mut Buffer) -> Status
        );
        let release = symbol!(
            self.api,
            "gg_task_release",
            unsafe extern "C" fn(u64, u64, *mut Buffer) -> Status
        );
        let mut task = 0;
        let mut err = Buffer::default();
        self.check(send(&mut task, &mut err), err);
        let before = Instant::now();
        loop {
            let (mut out, mut err) = (Buffer::default(), Buffer::default());
            self.check(unsafe { poll(self.id, task, &mut out, &mut err) }, err);
            let state: Value = serde_json::from_slice(&self.take(out)).unwrap();
            match state["state"].as_str() {
                Some("SUCCEEDED" | "FAILED" | "CANCELLED") => break,
                Some("QUEUED" | "RUNNING" | "COMMITTING") => (),
                _ => panic!("Core task {state}"),
            }
            assert!(before.elapsed() < Duration::from_secs(30), "Core timeout");
            std::thread::sleep(Duration::from_millis(2));
        }
        let (mut out, mut data, mut err) =
            (Buffer::default(), Buffer::default(), Buffer::default());
        self.check(
            unsafe { result(self.id, task, &mut out, &mut data, &mut err) },
            err,
        );
        let (out, data) = (self.take(out), self.take(data));
        let mut err = Buffer::default();
        self.check(unsafe { release(self.id, task, &mut err) }, err);
        (serde_json::from_slice(&out).unwrap(), data)
    }
    fn request(&self, op: &str, rev: Option<&str>, params: Value) -> Value {
        let id = Uuid::new_v4().to_string();
        let mut r = json!({"protocolVersion":"1.1","requestId":id,"op":op,"params":params});
        if !matches!(op, "project.open" | "project.create") {
            r["projectId"] = json!(self.project);
        }
        if let Some(rev) = rev {
            r["expectedRevision"] = json!(rev);
        }
        let submit = symbol!(
            self.api,
            "gg_submit",
            unsafe extern "C" fn(u64, Bytes, *mut u64, *mut Buffer) -> Status
        );
        let msg = serde_json::to_vec(&r).unwrap();
        let (result, data) = self.task(|task, e| unsafe { submit(self.id, bytes(&msg), task, e) });
        assert!(data.is_empty());
        assert_eq!(result["requestId"], id, "{op} {result}");
        assert_eq!(result["op"], op);
        result
    }
    fn ok(&self, op: &str, rev: Option<&str>, params: Value) -> Value {
        let r = self.request(op, rev, params);
        assert_eq!(r["ok"], true, "{op} {r}");
        r["data"].clone()
    }
    fn propose(&self, head: &str, ops: Value) -> Value {
        let p = self.ok("document.propose", Some(head), json!({"operations":ops}));
        assert_eq!(p["baseRevision"], head);
        json!({"proposalId":p["proposalId"],"proposalHash":p["proposalHash"]})
    }
    fn commit(&self, head: &str, ops: Value, assets: Value) -> Value {
        let p = self.propose(head, ops);
        let v = self.ok("document.validate", Some(head), p.clone());
        assert_eq!(v["requiredAssets"], assets);
        assert_eq!(v["diagnostics"], json!([]));
        let r = self.ok(
            "document.commit",
            Some(head),
            json!({"proposalId":p["proposalId"],"validatedHash":v["validatedHash"]}),
        );
        let rev = crate::author_transaction::receipt(&r).unwrap();
        assert_eq!(rev, (head.parse::<u64>().unwrap() + 1).to_string());
        r
    }
    fn upload(&self, raw: &[u8]) -> Value {
        let asset = Uuid::new_v4().to_string();
        let h = crate::job_store::digest(raw);
        let begin=self.ok("asset.upload_begin",None,json!({
            "assetId":asset,"byteLength":raw.len().to_string(),"mediaType":"application/octet-stream",
            "source":{"kind":"local_file","displayName":"test.obj"},"license":{"identifier":"unknown","status":"unknown"}
        }));
        let uid = begin["uploadId"].as_str().unwrap();
        assert_eq!(begin["chunkBytes"], BLOCK);
        let write = symbol!(
            self.api,
            "gg_upload_write",
            unsafe extern "C" fn(u64, Bytes, u64, Bytes, *mut u64, *mut Buffer) -> Status
        );
        for (index, chunk) in raw.chunks(BLOCK).enumerate() {
            let offset = index * BLOCK;
            let (r, b) = self.task(|t, e| unsafe {
                write(
                    self.id,
                    bytes(uid.as_bytes()),
                    offset as u64,
                    bytes(chunk),
                    t,
                    e,
                )
            });
            assert!(b.is_empty() && r["ok"] == true, "{r}");
            assert_eq!(r["data"]["nextOffset"], (offset + chunk.len()).to_string());
        }
        let ready = self.ok("asset.upload_finish", None, json!({"uploadId":uid}));
        assert_eq!(ready["contentHash"], h);
        assert_eq!(ready["state"], "READY");
        // 和 asset_library::stage 同协议，刻意保留 localOnly 与未核商用授权的标志。
        let op = json!({"kind":"attach_asset","uploadId":uid,"metadata":{
            "name":"test.obj","logicalPath":format!("/Imported/{asset}"),"tags":[],"favorite":false,
            "assetType":"binary","importSettings":{"settingsKind":"binary.default","settingsVersion":1,"values":{}},
            "provenance":{"sourceKind":"local_file","sourceName":"test.obj","sourceHash":h,"licenseId":"unknown","attribution":"","commercialUse":"unknown","localOnly":true}
        }});
        self.commit("1", json!([op]), json!([asset]));
        let row = self.ok("asset.read", None, json!({"assetId":asset}));
        assert_eq!(row["contentHash"], h);
        assert_eq!(row["headRevision"], "2");
        json!({"assetId":asset,"versionId":row["versionId"],"hash":h})
    }
    fn read_model(&self, model: &Value, snapshot: &Value, expected: &str) {
        let asset = self.ok(
            "asset.read",
            None,
            json!({"assetId":model["assetId"],"snapshotId":snapshot}),
        );
        assert_eq!(asset["versionId"], model["versionId"]);
        assert_eq!(asset["contentHash"], model["hash"]);
        assert_eq!(asset["source"]["displayName"], "test.obj");
        let read = symbol!(
            self.api,
            "gg_blob_read",
            unsafe extern "C" fn(u64, Bytes, u64, u32, *mut u64, *mut Buffer) -> Status
        );
        let hash = asset["contentHash"].as_str().unwrap();
        let mut data = vec![];
        while data.len() < expected.len() {
            let n = BLOCK.min(expected.len() - data.len());
            let (r, b) = self.task(|t, e| unsafe {
                read(
                    self.id,
                    bytes(hash.as_bytes()),
                    data.len() as u64,
                    n as u32,
                    t,
                    e,
                )
            });
            assert_eq!(r["ok"], true, "{r}");
            assert_eq!(r["data"]["contentHash"], hash);
            assert_eq!(r["data"]["offset"], data.len().to_string());
            assert_eq!(b.len(), n);
            data.extend_from_slice(&b);
        }
        assert_eq!(crate::job_store::digest(&data), hash);
        assert!(expected.as_bytes() == data);
        let perf = crate::asset3d::skin::Performance::import(
            Some(std::str::from_utf8(&data).unwrap()),
            None,
        )
        .unwrap();
        assert_eq!(perf.rig.vertices.len(), 29088);
        assert_ne!(perf.palette(0.).unwrap(), perf.palette(1.).unwrap());
    }
}

#[test]
#[ignore = "需明确提供同代 Core 和 SQLite ABI 测试组件摘要，仅允许独立 shell 目录"]
fn actor_v5_core_reopen() {
    let temp = std::env::temp_dir();
    assert_eq!(temp.canonicalize().unwrap(), temp);
    assert_eq!(temp.parent(), Some(Path::new("/data/local/tmp")));
    assert!(
        temp.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("gg-")
    );
    component(&temp, "libgg_sqlite3.so", "GG_ACTOR_SQLITE_SHA256");
    let api = component(&temp, "libggcore.so", "GG_ACTOR_CORE_SHA256");
    let folder = temp.join(format!("actor-{}", Uuid::new_v4()));
    fs::create_dir(&folder).unwrap();
    let root = Scratch(folder);
    let random = || Uuid::new_v4().to_string();
    let project = random();
    let c = Core::new(api, &root.0, project.clone());
    let scene = random();
    let created = c.ok(
        "project.create",
        None,
        json!({"projectId":project,"name":"角色回读","directory":DIRECTORY,
        "settingsId":random(),"defaultSceneId":scene,"authoringMode":"3d"}),
    );
    assert_eq!(created["defaultSceneId"], scene);
    let seed = json!({"format":"gg-scene3d-target-range-proposal/2","name":"原关卡",
        "arena":{"widthM":20,"depthM":24,"cover":[]},
        "spawn":{"xM":0.25,"zM":4.25,"yawCdeg":0},
        "targets":[{"xM":0.25,"zM":-1.75,"centerYM":1.6,"halfExtentM":0.45},
                   {"xM":4.25,"zM":-3.75,"centerYM":1.6,"halfExtentM":0.45}],
        "combat":{"mode":"combat","weapon":"mp5","recoil":"strong","ballistics":"projectile",
        "hitReaction":"regional","enemy":{"outfit":"desert","goggles":"smoke","armor":"black"}}});
    let (body, mut rules) = crate::range_objects::convert(&seed, &scene, Uuid::new_v4()).unwrap();
    let doc = c.ok("document.read", Some("0"), json!({"documentId":scene}));
    let mut ops = vec![];
    for k in ["name", "gravity", "moveSpeed", "objects"] {
        if doc["body"][k] != body[k] {
            ops.push(json!({"kind":"set_field","documentId":scene,"path":format!("/{k}"),"value":body[k]}));
        }
    }
    let old = random();
    let make = |id: &str, version: u32, rules: &Value| {
        json!({"kind":"create_document","documentId":id,
        "documentKind":"scene3d.fps_rules","schemaVersion":version,"body":rules})
    };
    ops.push(make(&old, 2, &rules));
    let original = c.commit("0", json!(ops), json!([]));
    let original_scene = c.ok("document.read", Some("1"), json!({"documentId":scene}));
    let raw = crate::asset3d::skin::rig_fixture();
    let model = c.upload(raw.as_bytes());
    // 使用真实资源分页投影，确保聊天中点名的素材与 Core 接收的版本一致。
    let list=c.ok("asset.list",None,json!({"snapshotId":null,"assetType":null,"pathPrefix":"","query":"","afterId":null,"limit":100}));
    let library =
        crate::actor_sources::Catalog::from_rows(list["items"].as_array().unwrap().clone(), "2")
            .unwrap();
    assert_eq!(library.bind("test.obj", "obj").unwrap(), model);
    assert!(library.bind("missing.obj", "obj").is_err());
    let active = random();
    let cfg = &mut rules["combat"];
    cfg["enemy"]["outfit"] = json!("human_urban");
    cfg["enemyWeapons"] = json!(["mp5", "ak47"]);
    for key in [
        "squad",
        "shotAudio",
        "playerGrenades",
        "enemyGrenades",
        "ak47",
    ] {
        cfg[key] = json!(true);
    }
    cfg["actor"] = json!({"build":"lean","motion":"patrol","model":model,"walk":null});
    let replace =
        |r: &Value| json!([{"kind":"delete_document","documentId":old},make(&active,5,r)]);
    // 合法 UUID/摘要但不匹配实物时应拒绝，失败不能留下半套规则。
    for (key, bad) in [
        ("hash", crate::job_store::digest(b"wrong")),
        ("versionId", random()),
    ] {
        let mut stale = rules.clone();
        stale["combat"]["actor"]["model"][key] = json!(bad);
        let prep = c.request(
            "document.propose",
            Some("2"),
            json!({"operations":replace(&stale)}),
        );
        let rejected = if prep["ok"] == true {
            c.request(
                "document.validate",
                Some("2"),
                json!({"proposalId":prep["data"]["proposalId"],
                "proposalHash":prep["data"]["proposalHash"]}),
            )
        } else {
            prep
        };
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["error"]["code"], "INVALID_REFERENCE", "{rejected}");
        assert_eq!(c.ok("project.read", None, json!({}))["headRevision"], "2");
    }
    let saved = c.commit("2", replace(&rules), json!([model["assetId"]]));
    c.close();
    let c = Core::new(api, &root.0, project.clone());
    let open = c.ok(
        "project.open",
        None,
        json!({"directory":DIRECTORY,"mode":"read_write"}),
    );
    assert_eq!(open["projectId"], project);
    assert_eq!(open["headRevision"], "3");
    assert_eq!(open["readOnlyReasons"], json!([]));
    let previous = c.ok(
        "document.read",
        None,
        json!({"documentId":old,"snapshotId":original["snapshotId"]}),
    );
    assert_eq!(previous["schemaVersion"], 2);
    assert!(previous["body"]["combat"].get("actor").is_none());
    let lock = c.ok(
        "snapshot.capture",
        Some("3"),
        json!({"purpose":"preview","label":"gg-native-scene3d-fps-dev-1"}),
    );
    assert_eq!(lock["headRevision"], "3");
    let snap = &lock["snapshotId"];
    let reread = c.ok(
        "document.read",
        None,
        json!({"documentId":active,"snapshotId":snap}),
    );
    assert_eq!(reread["schemaVersion"], 5);
    assert_eq!(reread["body"], rules);
    let scene_again = c.ok(
        "document.read",
        None,
        json!({"documentId":scene,"snapshotId":snap}),
    );
    assert_eq!(scene_again["contentHash"], original_scene["contentHash"]);
    c.read_model(&reread["body"]["combat"]["actor"]["model"], snap, &raw);
    c.ok(
        "snapshot.release",
        None,
        json!({"consumerId":lock["consumerId"]}),
    );
    c.close();
    eprintln!(
        "actor ABI revision={} model_bytes={} preserved_scene={} restored_body=true",
        saved["revision"],
        raw.len(),
        scene_again["contentHash"]
    );
}
