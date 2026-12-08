//! Windows 真组件验收：缺失本地安装材料时明确输出 skipped。
#![cfg(target_os = "windows")]
use super::{assembler::AssembleFn, jobs::{ApkJobs, SourceBinding, STAGES}, worker::{self, AssemblerModule, ExportDocument, Installation, RuntimePairOwned, TouchMaterialsOwned, Worker}};
use crate::core_host::{CoreHost, apk_bridge::CookedImage};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, sync::Arc};
use uuid::Uuid;

const RULE: &str = "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046";
const PROFILE: &str = "gg-wasm32-apk-main-touch-dev-1";
const PNG: &[u8] = &[0x89,0x50,0x4e,0x47,0x0d,0x0a,0x1a,0x0a,0,0,0,0x0d,0x49,0x48,0x44,0x52,0,0,0,2,0,0,0,2,8,6,0,0,0,0x72,0xb6,0x0d,0x24,0,0,0,0x14,0x49,0x44,0x41,0x54,0x78,0x9c,0x63,0xf8,0xcf,0xc0,0xc0,0xc0,0xf0,0x9f,0xa1,1,0x44,0x82,1,0,0x36,0xe0,8,0x79,0xb1,0xc4,0xf9,0xdd,0,0,0,0,0x49,0x45,0x4e,0x44,0xae,0x42,0x60,0x82];
fn id() -> String { Uuid::new_v4().to_string() }
fn read(p: &Path) -> Vec<u8> { std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())) }
fn canonical(v: &Value) -> Vec<u8> { serde_json::to_vec(v).unwrap() }
fn data(host: &mut CoreHost, op: &str, params: Value, project: Option<&str>, rev: Option<&str>) -> Value {
    let mut req=json!({"protocolVersion":"1.1","requestId":id(),"op":op,"params":params});
    if let Some(p)=project { req["projectId"]=json!(p); }
    if let Some(r)=rev { req["expectedRevision"]=json!(r); }
    let reply=host.request(&req).unwrap();
    assert_eq!(reply["ok"],true,"{op}: {reply}"); reply["data"].clone()
}
fn component(id:&str, ty:&str, v:Value) -> Value {json!({"id":id,"type":ty,"schemaVersion":1,"enabled":true,"data":v})}
fn docref(id:&str, ty:&str)->Value {json!({"kind":"document","id":id,"type":ty,"scopeDocumentId":null})}
fn entity(plane:&str, comps:Value)->Value {json!({"name":"Actor","parentId":null,"extensions":{},"components":comps,"transform":{"x":0,"y":0,"rotation":0,"scaleX":1,"scaleY":1},"spatial":{"planeId":plane,"heightOffset":0,"vertical":{"min":0,"max":0},"visualOffset":{"x":0,"y":0}}})}
fn node(ty:&str,p:Value)->Value {json!({"type":ty,"typeVersion":1,"parameters":p,"position":{"x":0,"y":0}})}
fn edge(kind:&str,a:&str,ap:&str,b:&str,bp:&str)->Value {json!({"kind":kind,"from":{"node":a,"port":ap},"to":{"node":b,"port":bp}})}

struct Built { snapshot:Value, consumer:String, export:ExportDocument, project:String }
fn project(host:&mut CoreHost, keyboard:bool, sprite_enabled:bool)->Built {
    let (p,settings,default,scene,plane,actor,viewer,camera,controller,behavior,map,action,graph,config,asset,sprite)=(id(),id(),id(),id(),id(),id(),id(),id(),id(),id(),id(),id(),id(),id(),id(),id());
    data(host,"project.create",json!({"projectId":p,"name":"Worker fixture","directory":"worker.ggproject","settingsId":settings,"defaultSceneId":default}),None,None);
    let mut revision=data(host,"project.read",json!({}),Some(&p),None)["headRevision"].as_str().unwrap().to_owned();
    let began=data(host,"asset.upload_begin",json!({"assetId":asset,"byteLength":PNG.len().to_string(),"mediaType":"image/png","source":{"kind":"local_file","displayName":"sprite.png"},"license":{"identifier":"self-owned","status":"allowed"},"expectedHash":worker::digest(PNG)}),Some(&p),None);
    let upload=began["uploadId"].as_str().unwrap(); host.upload_write(upload,0,PNG).unwrap();
    data(host,"asset.upload_finish",json!({"uploadId":upload}),Some(&p),None);
    // 格式 2 的资源必须通过带元数据的提案采纳，不能使用旧版 asset.attach 快捷操作。
    let metadata=json!({"name":"sprite.png","logicalPath":format!("/Imported/{asset}"),"tags":[],"favorite":false,"assetType":"image","importSettings":{"settingsKind":"image.import","settingsVersion":1,"values":{"alphaMode":"straight","colorSpace":"srgb","compression":"lossless","filter":"nearest","maxDimension":null,"mipmaps":false,"pixelsPerMeter":100,"wrap":"clamp"}},"provenance":{"sourceKind":"local_file","sourceName":"sprite.png","sourceHash":worker::digest(PNG),"licenseId":"self-owned","attribution":"","commercialUse":"unknown","localOnly":true}});
    let asset_prop=data(host,"document.propose",json!({"operations":[{"kind":"attach_asset","uploadId":upload,"metadata":metadata}]}),Some(&p),Some(&revision));
    let asset_valid=data(host,"document.validate",json!({"proposalId":asset_prop["proposalId"],"proposalHash":asset_prop["proposalHash"]}),Some(&p),Some(&revision));
    data(host,"document.commit",json!({"proposalId":asset_prop["proposalId"],"validatedHash":asset_valid["validatedHash"]}),Some(&p),Some(&revision));
    revision=data(host,"project.read",json!({}),Some(&p),None)["headRevision"].as_str().unwrap().to_owned();
    let mut body=data(host,"document.read",json!({"documentId":default}),Some(&p),None)["body"].clone();
    body["planes"]=json!({(plane.clone()):{"name":"Ground","baseHeight":0}});
    let mut viewer_components=json!({}); viewer_components[&camera]=component(&camera,"camera2d",json!({"followEntity":null,"main":true,"projection":"orthographic","viewport":{"width":640,"height":360},"zoom":1}));
    let mut actor_components=json!({});
    actor_components[&controller]=component(&controller,"input.controller",json!({"map":docref(&map,"input.map"),"player":0,"enabledWhenPaused":false}));
    actor_components[&behavior]=component(&behavior,"graph.behavior",json!({"graph":docref(&graph,"graph"),"entry":"onTick","initialVariables":{}}));
    if sprite_enabled { actor_components[&sprite]=component(&sprite,"sprite2d",json!({"asset":{"kind":"asset","id":asset,"type":"image","scopeDocumentId":null},"tint":"#ffffffff","anchor":{"x":0.5,"y":0.5},"layer":0,"order":0,"flipX":false,"flipY":false})); }
    body["entities"]=json!({(viewer.clone()):entity(&plane,viewer_components),(actor.clone()):entity(&plane,actor_components)});
    let bindings=if keyboard {json!([{"device":"keyboard","control":"key/ArrowRight/x","scale":1},{"device":"keyboard","control":"key/ArrowLeft/x","scale":-1}])} else {json!([{"device":"touch","control":"primary/position/x","scale":1},{"device":"touch","control":"primary/position/y","scale":1}])};
    let mapbody=json!({"name":"Controls","extensions":{},"actions":{(action.clone()):{"name":"Move","valueType":"vec2","bindings":bindings}}});
    let (tick, this, inp, trans)=(id(),id(),id(),id());
    let graphbody=json!({"name":"Walk","graphType":"behavior","variables":{},"extensions":{},"entries":{"onStart":null,"onTick":tick,"onInput":null,"onSignal":null},"nodes":{(tick.clone()):node("event.tick",json!({})),(this.clone()):node("entity.self",json!({})),(inp.clone()):node("input.read",json!({"action":{"type":"string","value":action}})),(trans.clone()):node("entity.translate",json!({}))},"edges":{(id()):edge("exec",&tick,"next",&trans,"in"),(id()):edge("data",&this,"value",&trans,"entity"),(id()):edge("data",&inp,"value",&trans,"delta")}});
    let exportbody=json!({"appDisplayName":"Worker fixture","display":{"fit":"contain","height":360,"orientation":"auto","width":640},"entryScene":docref(&scene,"scene"),"environment":null,"identity":{"appId":"com.aimeta.gamegen.fixture","packageId":"com.aimeta.gamegen.fixture","versionCode":1,"versionName":"1.0"},"moduleOverrides":{},"profileId":"apk-webview-v1","publicOptions":{},"target":"apk"});
    let create=|kind:&str,version:u32,doc:&str,value:Value|json!({"kind":"create_document","documentKind":kind,"schemaVersion":version,"documentId":doc,"body":value});
    let ops=vec![create("input.map",1,&map,mapbody),create("graph",1,&graph,graphbody),create("scene",2,&scene,body),create("project.export",2,&config,exportbody)];
    let prop=data(host,"document.propose",json!({"operations":ops}),Some(&p),Some(&revision));
    let valid=data(host,"document.validate",json!({"proposalId":prop["proposalId"],"proposalHash":prop["proposalHash"]}),Some(&p),Some(&revision));
    let commit=data(host,"document.commit",json!({"proposalId":prop["proposalId"],"validatedHash":valid["validatedHash"]}),Some(&p),Some(&revision));
    let retained=data(host,"snapshot.retain",json!({"snapshotId":commit["snapshotId"],"purpose":"game_export"}),Some(&p),None);
    let doc=data(host,"document.read",json!({"documentId":config,"snapshotId":commit["snapshotId"]}),Some(&p),None);
    let value=doc["body"].clone(); let bytes=canonical(&value);
    let snap=json!({"projectId":retained["projectId"],"branchId":retained["branchId"],"snapshotId":retained["snapshotId"],"headRevision":retained["headRevision"],"manifestHash":retained["manifestHash"],"schemaCatalogHash":retained["schemaCatalogHash"]});
    let export=ExportDocument{id:config,version_id:doc["versionId"].as_str().unwrap().to_owned(),bytes,body:value};
    let consumer=retained["consumerId"].as_str().unwrap().to_owned();
    data(host,"project.close",json!({}),Some(&p),None);
    Built{snapshot:snap,consumer,export,project:p}
}

#[link(name="kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path:*const u16, file:*mut c_void, flags:u32)->*mut c_void;
    fn GetProcAddress(module:*mut c_void, name:*const u8)->*mut c_void;
    fn FreeLibrary(module:*mut c_void)->i32;
}
struct Dll { handle:*mut c_void, func:AssembleFn, hash:[u8;32] }
impl Drop for Dll { fn drop(&mut self) { unsafe { FreeLibrary(self.handle); } } }
impl AssemblerModule for Dll {
    fn entry(&self)->AssembleFn { self.func }
    fn sha256(&self)->[u8;32] { self.hash }
    // 临时构建身份只绑定当前 DLL 原字节，待正式安装身份接入后替换。
    fn build_id(&self)->String { format!("gg-apk-asm-1-{}",self.hash.iter().map(|b|format!("{b:02x}")).collect::<String>()) }
}

fn run_worker(keyboard:bool, sprite_enabled:bool) {
    // Core 和 SQLite 装载同一进程级原生组件，两个真实工程验收必须串行。
    static CORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // 仅缺环境或安装材料时跳过；存在时每条执行失败都必须表现为测试失败。
    let vars=["GG_TEST_NATIVE_BUNDLE","GG_APK_WASM_PAIR_DIR","GG_APK_TEST_SHELL_DIR","GG_APK_ASSEMBLER_DLL"];
    let mut paths=Vec::new();
    // libtest 不支持运行时动态标记 ignored：缺材料时以明确的 SKIPPED 失败，避免被记作通过。
    for name in vars { match std::env::var_os(name) { Some(v)=>paths.push(PathBuf::from(v)), None=>panic!("SKIPPED: {name} 未设置，真实 worker 未运行") } }
    let repo=Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let compiler_path=repo.join("native/out/apk-touch-profile-check/generated/compiler-build.hpp");
    let native_manifest=repo.join("native/out/apk-touch-profile-check/native-runtime-bundle.json");
    let required=[paths[0].join("core-artifact.json"),paths[0].join("ggcore.dll"),paths[0].join("ggartifact.dll"),paths[0].join("gg_sqlite3.dll"),paths[0].join("libc++.dll"),paths[0].join("libunwind.dll"),paths[1].join("game-runtime.js"),paths[1].join("game-runtime.wasm"),paths[1].join("game-runtime.pair.json"),paths[2].join("assembly-input.json"),paths[3].clone(),compiler_path.clone(),native_manifest.clone(),
        repo.join("native/artifact/apk_touch_host.template/index.template.html"),repo.join("native/artifact/apk_touch_host.template/apk-main-touch-game-config.template.json"),repo.join("native/artifact/h5/touch-host.template/touch-host.core.js"),repo.join("native/artifact/apk_touch_host.template/apk-touch-host.js"),repo.join("native/artifact/apk_touch_host.template/apk-player-bootstrap.js"),repo.join("architecture/full-local-v1/packages/android-apk-main-touch-host.1/apk-main-touch-ruleset.preimage.json")];
    if let Some(missing)=required.iter().find(|p|!p.is_file()) { panic!("SKIPPED: 缺少 {}，真实 worker 未运行",missing.display()); }
    // 严格使用固定壳材料清单；仅文件不存在可跳过，格式或身份错误仍须失败。
    let shell_model:Value=serde_json::from_slice(&read(&paths[2].join("assembly-input.json"))).expect("壳 assembly-input.json 格式错误");
    let mut shell_files=vec!["classes.dex".to_owned()];
    shell_files.extend(["res/drawable/player_icon_mark.xml","res/mipmap-anydpi-v26/player_icon.xml","res/mipmap-mdpi-v4/player_icon.png","res/mipmap-hdpi-v4/player_icon.png","res/mipmap-xhdpi-v4/player_icon.png","res/mipmap-xxhdpi-v4/player_icon.png","res/mipmap-xxxhdpi-v4/player_icon.png"].iter().map(|p|p.to_string()));
    let licenses:Vec<String>=shell_model["assets"].as_array().expect("壳 assets 格式错误").iter().filter_map(|r|r["path"].as_str()).filter(|p|p.starts_with("assets/licenses/")).map(str::to_owned).collect();
    if licenses.is_empty() { panic!("SKIPPED: 壳清单缺少 assets/licenses 材料，真实 worker 未运行"); }
    shell_files.extend(licenses);
    for path in shell_files {
        let relative=Path::new(&path);
        assert!(relative.components().all(|c|matches!(c,std::path::Component::Normal(_))),"壳文件路径非法: {path}");
        let file=paths[2].join(relative);
        if !file.is_file() { panic!("SKIPPED: 缺少 {}，真实 worker 未运行",file.display()); }
    }
    // 只使用已产出的同代协议声明；先交叉验证两个清单及三份 DLL 原字节，绝不改写原安装。
    let original:Value=serde_json::from_slice(&read(&paths[0].join("core-artifact.json"))).unwrap();
    let actual:Value=serde_json::from_slice(&read(&native_manifest)).unwrap();
    assert_eq!(actual["buildId"],original["buildId"],"构建身份不匹配");
    assert_eq!(actual["coreProtocolManifest"]["coreProtocols"],json!(["1.0","1.1"]));
    for name in ["ggcore.dll","ggartifact.dll","gg_sqlite3.dll"] {
        let legacy=original["files"].as_array().unwrap().iter().find(|v|v["name"]==name).expect("旧清单缺 DLL");
        let current=actual["libraries"].as_array().unwrap().iter().find(|v|v["relativeFile"]==name).expect("新清单缺 DLL");
        let digest=worker::digest(&read(&paths[0].join(name)));
        assert_eq!(current["sha256"],digest,"同代清单与 DLL 不一致: {name}");
        assert_eq!(format!("sha256:{}",legacy["sha256"].as_str().unwrap()),digest,"安装清单与 DLL 不一致: {name}");
    }
    let compiler_text=std::fs::read_to_string(compiler_path).unwrap();
    let compiler=compiler_text.split("gg_compiler_build[]=\"").nth(1).and_then(|v|v.split('"').next()).expect("compiler-build.hpp 格式").to_string();
    {
        let root=repo.join("editor-native/out").join(format!("apk-worker-fixture-{}",id()));
        let projects=root.join("projects"); let slots=root.join("slots"); std::fs::create_dir_all(&projects).unwrap(); std::fs::create_dir_all(&slots).unwrap();
        // SQLite 的装载身份是进程级的：组件目录已有同代清单时直接用原路径，与作业库测试共用同一装载来源；
        // 否则才复制到本进程独占的副本并补入清单。同一进程里从两个不同路径装载同名 DLL 会被判定为冲突。
        static BUNDLE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let bundle=BUNDLE.get_or_init(|| {
            if paths[0].join("native-runtime-bundle.json").is_file() { return paths[0].clone(); }
            let path=repo.join("editor-native/out").join(format!("apk-worker-bundle-{}",id()));
            std::fs::create_dir_all(&path).unwrap();
            for entry in std::fs::read_dir(&paths[0]).unwrap() { let entry=entry.unwrap(); if entry.file_type().unwrap().is_file() { std::fs::copy(entry.path(),path.join(entry.file_name())).unwrap(); } }
            std::fs::copy(&native_manifest,path.join("native-runtime-bundle.json")).unwrap();
            path
        }).clone();
        let mut host=CoreHost::open(&bundle,&projects).expect("CoreHost");
        let built=project(&mut host,keyboard,sprite_enabled);
        let installation=Arc::new(Install{bundle,projects:projects.clone(),pair:paths[1].clone(),shell:paths[2].clone(),dll:paths[3].clone(),repo:repo.clone(),compiler:compiler.clone()});
        let options=installation.options(&built.export.id).unwrap();
        let mut jobs=ApkJobs::open(&host,&projects).unwrap();
        let source=SourceBinding{project_id:built.project.clone(),branch_id:built.snapshot["branchId"].as_str().unwrap().into(),directory:"worker.ggproject".into(),host_instance_id:id(),session_id:id(),core_instance_id:id()};
        let command=json!({"method":"artifact.prepare","snapshot":built.snapshot,"profileId":"apk-webview-v1","options":options,"inputGrants":[],"outputScopeHash":worker::digest(b"worker-output")});
        let (job,retain)=jobs.claim(Uuid::new_v4(),&source,&built.snapshot,&options,&command).unwrap();
        jobs.retained(&job,&retain,&built.consumer).unwrap();
        // 临时夹具预建 Artifact 私有根，仅为验证后续链路；worker 自建目录能力未由此测试验证。
        let artifact_root=slots.join(&job).join("artifacts");
        std::fs::create_dir_all(&artifact_root).unwrap();
        eprintln!("FIXTURE_PRECREATED_ARTIFACT_ROOT={}；仅后续链路验证，缺目录场景未覆盖",artifact_root.display());
        let outcome=Worker::new(&host,&mut jobs,installation,slots.clone(),projects.join("worker.ggproject")).unwrap().advance(&job,&built.export);
        eprintln!("worker keyboard={keyboard} sprite_enabled={sprite_enabled} outcome={outcome:?} job={} state={:?}",job,jobs.job(&job).unwrap());
        for (name,_) in STAGES { let stage=jobs.stage(&job,name).unwrap(); eprintln!("stage {name} state={} diagnostics={} receipt={:?}",stage.state,stage.diagnostics,stage.receipt); }
        // 用同一提供者只读打开作业库，定位本作业实际保存的 bridge.prepare 原始回执。
        let api=crate::job_store::sqlite::SqliteApi::from_provider(host.sqlite_provider().unwrap()).unwrap();
        let db=crate::job_store::sqlite::Sqlite::open(api,&root.join("local-jobs/jobs-v1.sqlite"),false,true).unwrap();
        let replies=db.query("SELECT response_json FROM requests WHERE job_id=? AND method='bridge.prepare'",&[json!(job)]).unwrap();
        let prepare_replies:Vec<Value>=replies.iter().map(|r|serde_json::from_str(r[0].as_str().expect("prepare 回执为空")).expect("prepare 回执 JSON")).collect();
        eprintln!("bridge.prepare replies={prepare_replies:?}");
        if keyboard {
            let stage=jobs.stage(&job,"prepare").unwrap(); let row=jobs.job(&job).unwrap();
            assert_eq!(stage.state,"FAILED","negative prepare: {outcome:?}");
            assert_eq!(row.phase,"terminal");
            assert!(prepare_replies.iter().any(|r|r["ok"]==true && r["data"]["diagnostics"].as_array().is_some_and(|a|a.iter().any(|d|d["severity"]=="error" && d["code"]=="APK_TOUCH_PRIMARY_REQUIRED"))),"缺少真实 bridge.prepare APK_TOUCH_PRIMARY_REQUIRED: {prepare_replies:?}");
            assert!(!prepare_replies.iter().any(|r|r["data"]["diagnostics"].as_array().is_some_and(|a|a.iter().any(|d|d["code"]=="APK_REFERENCE_UNSUPPORTED"))),"键盘负例混入不支持资源引用的诊断: {prepare_replies:?}");
            for (stage,_) in STAGES.iter().skip(1) { assert_eq!(jobs.stage(&job,stage).unwrap().state,"PREPARED"); }
            println!("keyboard: prepare FAILED, terminal; remaining PREPARED; outcome={outcome:?}");
        } else {
            let result=outcome.expect("真实 APK worker 主链");
            for (stage,_) in STAGES.iter().take(4) { assert_eq!(jobs.stage(&job,stage).unwrap().state,"SUCCEEDED","{stage}"); }
            for (stage,_) in STAGES.iter().skip(4) { assert_eq!(jobs.stage(&job,stage).unwrap().state,"PREPARED","{stage}"); }
            let apk=read(&slots.join(&job).join("attempt-1/unsigned.apk")); let receipt=result.assembly.unwrap();
            assert_eq!(receipt["unsignedApkBytes"],apk.len() as u64); assert_eq!(receipt["unsignedApkSha256"],worker::digest(&apk));
            let preimage=read(&slots.join(&job).join("project/projection.preimage.json"));
            assert_eq!(Some(worker::digest(&preimage)),jobs.stage(&job,"project").unwrap().output_hash);
            assert_eq!(result.projection_hash,jobs.stage(&job,"project").unwrap().output_hash);
            let scope=if sprite_enabled {"真实 PNG 精灵主链"} else {"诊断场景：无 sprite，不代表 PNG 主链通过"};
            println!("{scope} worker stages=SUCCEEDED,SUCCEEDED,SUCCEEDED,SUCCEEDED,PREPARED,PREPARED,PREPARED apk_bytes={} apk_hash={} projection_hash={:?} slot={}",apk.len(),worker::digest(&apk),result.projection_hash,slots.join(&job).display());
        }
    }
}
#[test]
fn real_worker_apk() { run_worker(false,true); }
#[test]
fn real_worker_keyboard_block() { run_worker(true,false); }
#[test]
fn diagnostic_worker_without_sprite() { run_worker(false,false); }
struct Install { bundle:PathBuf, projects:PathBuf, pair:PathBuf, shell:PathBuf, dll:PathBuf, repo:PathBuf, compiler:String }
impl Install {
    fn pair_bytes(&self)->Vec<u8> { read(&self.pair.join("game-runtime.pair.json")) }
    fn pair_json(&self)->Value { serde_json::from_slice(&self.pair_bytes()).unwrap() }
    fn materials(&self)->TouchMaterialsOwned {
        let index=read(&self.repo.join("native/artifact/apk_touch_host.template/index.template.html"));
        let template=read(&self.repo.join("native/artifact/apk_touch_host.template/apk-main-touch-game-config.template.json"));
        let core=read(&self.repo.join("native/artifact/h5/touch-host.template/touch-host.core.js"));
        let host=read(&self.repo.join("native/artifact/apk_touch_host.template/apk-touch-host.js"));
        let bootstrap=read(&self.repo.join("native/artifact/apk_touch_host.template/apk-player-bootstrap.js"));
        let pair=self.pair_bytes(); let p=self.pair_json();
        let row=|path:&str,b:&[u8],mime:&str|json!({"path":path,"bytes":b.len(),"sha256":worker::digest(b),"mime":mime});
        let binding=json!({"schema":"gg-apk-main-touch-host-binding/1","componentId":"apk-webview-offline/1","hostPlatform":"windows-x64","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,"runtimeProfileHash":p["profileHash"],"runtimeBuild":p["runtimeBuild"],"runtimePairHash":worker::digest(&pair),"bridgeId":"gg-game-touch/1","bridgeVersion":1,"generation":"worker-test","runtimePair":{"path":"provenance/apk-game-runtime.pair.json","bytes":pair.len(),"sha256":worker::digest(&pair)},"touchCore":row("assets/game/host/apk-touch-core.js",&core,"text/javascript"),"touchHost":row("assets/game/host/apk-touch-host.js",&host,"text/javascript"),"bootstrapEntry":row("assets/game/index.html",&index,"text/html"),"bootstrapScript":row("assets/game/host/apk-player-bootstrap.js",&bootstrap,"text/javascript"),"scriptOrder":["runtime/game-runtime.js","host/apk-touch-core.js","host/apk-touch-host.js","host/apk-player-bootstrap.js"]});
        let binding_bytes=canonical(&binding);
        let mut installed=Vec::new();
        let model:Value=serde_json::from_slice(&read(&self.shell.join("assembly-input.json"))).unwrap();
        let mut rows=vec![model["dex"].clone()]; rows.extend(model["resources"].as_array().unwrap().iter().cloned());
        rows.extend(model["assets"].as_array().unwrap().iter().filter(|v|v["path"].as_str().unwrap_or("").starts_with("assets/licenses/")).cloned());
        assert!(rows.iter().any(|r|r["path"].as_str().unwrap().starts_with("assets/licenses/")));
        for v in rows { let path=v["path"].as_str().unwrap(); let b=read(&self.shell.join(path)); let role=if path=="classes.dex" {"playerDex"} else if path.starts_with("res/") {"resourceModel"} else {"licenses"}; assert_eq!(worker::digest(&b),v["sha256"]); installed.push((path.into(),b.clone(),worker::digest(&b),role.into())); }
        let js=read(&self.pair.join("game-runtime.js")); let wasm=read(&self.pair.join("game-runtime.wasm"));
        let rule=read(&self.repo.join("architecture/full-local-v1/packages/android-apk-main-touch-host.1/apk-main-touch-ruleset.preimage.json"));
        for (path,bytes,role) in [("assets/game/index.html",&index,"bootstrap"),("assets/game/host/apk-touch-core.js",&core,"touchHost"),("assets/game/host/apk-touch-host.js",&host,"touchHost"),("assets/game/host/apk-player-bootstrap.js",&bootstrap,"bootstrap"),("assets/game/runtime/game-runtime.js",&js,"runtimeJS"),("assets/game/runtime/game-runtime.wasm",&wasm,"runtimeWasm"),("provenance/apk-game-runtime.pair.json",&pair,"runtimePair"),("provenance/apk-touch-host.binding.json",&binding_bytes,"touchHost"),("templates/apk-main-touch-game-config.template.json",&template,"bootstrap"),("provenance/ruleset.json",&rule,"targetRuleset")] { installed.push((path.into(),bytes.clone(),worker::digest(bytes),role.into())); }
        TouchMaterialsOwned{index,config_template:template,core,host,bootstrap,binding_bytes,installed_files:installed}
    }
}
impl Installation for Install {
    fn certificate(&self)->Result<String,String> { Ok(format!("sha256:{}","0".repeat(64))) }
    fn artifact_module(&self)->Result<(PathBuf,String),String> { let p=self.bundle.join("ggartifact.dll"); Ok((p.clone(),format!("{:x}",Sha256::digest(read(&p))))) }
    fn options(&self,config:&str)->Result<Value,String> { Ok(json!({"targetProfileId":"apk-webview-v1","targetRulesetHash":RULE,"exportConfigDocumentId":config,"buildType":"debug","includeSourceMaps":false,"signingCredentialRef":"local-signing:fixture"})) }
    fn bridge_binding(&self)->Result<Value,String> { let p=self.pair_json(); Ok(json!({"routeId":"gg-apk-webview-main-touch.dev.1","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,"runtimeProfileHash":p["profileHash"],"runtimeBuild":p["runtimeBuild"],"runtimePairHash":worker::digest(&self.pair_bytes()),"compilerBuild":self.compiler,"cookerBuild":worker::digest(b"test-cooker")})) }
    fn config_binding(&self)->Result<Value,String> { let p=self.pair_json(); Ok(json!({"schema":"gg-apk-main-touch-config-binding/1","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,"runtimeProfileHash":p["profileHash"],"runtimeBuild":p["runtimeBuild"],"runtimePairHash":worker::digest(&self.pair_bytes()),"bridgeId":"gg-game-touch/1","bridgeVersion":1,"generation":"worker-test","touchHostBindingSha256":worker::digest(&self.materials().binding_bytes)})) }
    fn cook(&self,r:&[u8],png:&[u8],m:&[u8],s:&[u8])->Result<CookedImage,String> { let v=super::png_cook::cook(r,png,m,s)?; Ok(CookedImage{descriptor:v.descriptor,rgba:v.rgba,preimage:v.preimage}) }
    fn runtime_pair(&self)->Result<RuntimePairOwned,String> { let p=self.pair_json(); Ok(RuntimePairOwned{javascript:read(&self.pair.join("game-runtime.js")),wasm:read(&self.pair.join("game-runtime.wasm")),pair_bytes:self.pair_bytes(),profile_hash:p["profileHash"].as_str().unwrap().into(),build:p["runtimeBuild"].as_str().unwrap().into()}) }
    fn touch_materials(&self)->Result<TouchMaterialsOwned,String> { Ok(self.materials()) }
    fn assembler(&self)->Result<Box<dyn AssemblerModule>,String> {
        let wide:Vec<u16>=self.dll.as_os_str().encode_wide().chain(Some(0)).collect();
        let h=unsafe{LoadLibraryExW(wide.as_ptr(),std::ptr::null_mut(),0x100|0x800)}; if h.is_null(){return Err("ASSEMBLER_LOAD_FAILED".into())}
        let f=unsafe{GetProcAddress(h,b"gg_android_player_private_assemble_v1\0".as_ptr())}; if f.is_null(){unsafe{FreeLibrary(h)};return Err("ASSEMBLER_SYMBOL_MISSING".into())}
        let hash:[u8;32]=Sha256::digest(read(&self.dll)).into(); Ok(Box::new(Dll{handle:h,func:unsafe{std::mem::transmute(f)},hash}))
    }
}
