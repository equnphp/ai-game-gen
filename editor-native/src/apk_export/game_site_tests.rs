// 真实页面材料与合成编译闭包只用于纯函数基础验证。
use super::game_site::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PROFILE: &str = "gg-wasm32-apk-main-touch-dev-1";
const RULE: &str = "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046";
fn hash(b: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(b)) }
fn canonical(v: &Value) -> Vec<u8> { serde_json::to_vec(v).unwrap() }

struct Fixture {
    manifest: Vec<u8>, blocks: Vec<(String, Vec<u8>)>, source: Vec<u8>,
    pair: Vec<u8>, execute: Value, ready: Value, snapshot: Value, binding: Value,
    export: Value, template: Vec<u8>, installed: Vec<(String, Vec<u8>, String, String)>,
    profile_hash: String, closure_hash: String, runtime_js: Vec<u8>, runtime_wasm: Vec<u8>, host: Vec<u8>,
    export_raw: Vec<u8>, export_version: String, binding_raw: Vec<u8>,
}
impl Fixture {
    fn new() -> Self {
        let profile_hash = hash(b"profile"); let closure_hash = hash(b"closure");
        let runtime_js=b"runtime js".to_vec(); let runtime_wasm=b"wasm bytes".to_vec();
        let host=include_bytes!("../../../native/artifact/apk_touch_host.template/apk-touch-host.js").to_vec();
        let index=include_bytes!("../../../native/artifact/apk_touch_host.template/index.template.html");
        let core=include_bytes!("../../../native/artifact/h5/touch-host.template/touch-host.core.js");
        let bootstrap=include_bytes!("../../../native/artifact/apk_touch_host.template/apk-player-bootstrap.js");
        let template=include_bytes!("../../../native/artifact/apk_touch_host.template/apk-main-touch-game-config.template.json").to_vec();
        let export=json!({"target":"apk","profileId":"apk-webview-v1","appDisplayName":"测试游戏","identity":{"appId":"","packageId":"org.gamegen.example","versionCode":1,"versionName":"1"},"display":{"orientation":"portrait","fit":"contain","width":960,"height":540},"entryScene":{"kind":"document","type":"scene","scopeDocumentId":null,"id":"81100000-0000-4000-8000-0000000000d1"},"environment":null,"moduleOverrides":{},"publicOptions":{}});
        let export_raw=canonical(&export); let export_version="version-1".to_owned();
        let pair=canonical(&json!({"profileId":PROFILE,"profileHash":profile_hash,"runtimeBuild":"build-1","files":[{"name":"game-runtime.js","bytes":runtime_js.len(),"sha256":hash(&runtime_js).trim_start_matches("sha256:")},{"name":"game-runtime.wasm","bytes":runtime_wasm.len(),"sha256":hash(&runtime_wasm).trim_start_matches("sha256:")}]}));
        let snapshot=json!({"snapshotId":"s1","projectId":"p1","branchId":"b1","headRevision":"r1","manifestHash":hash(b"snapshot"),"schemaCatalogHash":hash(b"registry")});
        let source=canonical(&json!({"format":"gg-apk-fixed-source/1","snapshot":snapshot,"exportConfigDocumentId":"export-1","sourceClosureHash":closure_hash,"routeId":"gg-apk-webview-main-touch.dev.1","targetRulesetHash":RULE,"runtimeBuild":"build-1","runtimePairHash":hash(&pair),"compilerBuild":"compiler-1","documents":[{"documentId":"export-1","kind":"project.export","schemaVersion":2,"versionId":export_version,"contentHash":hash(&export_raw),"roles":["export_config"]}],"assets":[]}));
        let block=b"sample graph".to_vec(); let blocks=vec![(hash(&block),block)];
        let manifest=canonical(&json!({"bundleFormat":"gg-runtime-bundle-1.2","runtimeProfileId":PROFILE,"runtimeProfileHash":profile_hash,"compilerBuild":"compiler-1","assets":[],"scene":{"entities":{}},"blocks":[{"hash":blocks[0].0,"bytes":blocks[0].1.len().to_string(),"purpose":"graph_ir","mediaType":"application/json"}]}));
        let mh=hash(&manifest); let sh=hash(&source);
        let execute=json!({"ok":true,"data":{"sourceResultHash":sh,"artifact":{"artifactId":"artifact-1","kind":"runtime_bundle","manifestHash":mh,"contentHash":mh,"bytes":(manifest.len()+blocks[0].1.len()).to_string()}}});
        let ready=json!({"format":"gg-artifact-ready-1","manifestHash":mh,"sourceResultHash":sh});
        let row=|p:&str,b:&[u8],mime:&str|json!({"path":p,"bytes":b.len(),"sha256":hash(b),"mime":mime});
        let install=json!({"schema":"gg-apk-main-touch-host-binding/1","componentId":"apk-webview-offline/1","hostPlatform":"windows-x64","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,"runtimeProfileHash":profile_hash,"runtimeBuild":"build-1","runtimePairHash":hash(&pair),"bridgeId":"gg-game-touch/1","bridgeVersion":1,"generation":"generation-1","runtimePair":{"path":"provenance/apk-game-runtime.pair.json","bytes":pair.len(),"sha256":hash(&pair)},"touchCore":row("assets/game/host/apk-touch-core.js",core,"text/javascript"),"touchHost":row("assets/game/host/apk-touch-host.js",&host,"text/javascript"),"bootstrapEntry":row("assets/game/index.html",index,"text/html"),"bootstrapScript":row("assets/game/host/apk-player-bootstrap.js",bootstrap,"text/javascript"),"scriptOrder":["runtime/game-runtime.js","host/apk-touch-core.js","host/apk-touch-host.js","host/apk-player-bootstrap.js"]});
        let binding_raw=canonical(&install);
        let binding=json!({"schema":"gg-apk-main-touch-config-binding/1","targetRulesetHash":RULE,"runtimeProfileId":PROFILE,"runtimeProfileHash":profile_hash,"runtimeBuild":"build-1","runtimePairHash":hash(&pair),"bridgeId":"gg-game-touch/1","bridgeVersion":1,"generation":"generation-1","touchHostBindingSha256":hash(&binding_raw)});
        let names=["classes.dex","res/drawable/player_icon_mark.xml","res/mipmap-anydpi-v26/player_icon.xml","res/mipmap-mdpi-v4/player_icon.png","res/mipmap-hdpi-v4/player_icon.png","res/mipmap-xhdpi-v4/player_icon.png","res/mipmap-xxhdpi-v4/player_icon.png","res/mipmap-xxxhdpi-v4/player_icon.png","assets/licenses/license.txt"];
        let mut installed:Vec<_>=names.into_iter().map(|p| { let b=format!("fixture:{p}").into_bytes(); let role=if p=="classes.dex" {"playerDex"} else if p.starts_with("res/") {"resourceModel"} else {"licenses"}; (p.to_owned(),b.clone(),hash(&b),role.to_owned()) }).collect();
        for (p,b,role) in [("assets/game/index.html",index.as_slice(),"bootstrap"),("assets/game/host/apk-touch-core.js",core.as_slice(),"touchHost"),("assets/game/host/apk-touch-host.js",host.as_slice(),"touchHost"),("assets/game/host/apk-player-bootstrap.js",bootstrap.as_slice(),"bootstrap"),("assets/game/runtime/game-runtime.js",runtime_js.as_slice(),"runtimeJS"),("assets/game/runtime/game-runtime.wasm",runtime_wasm.as_slice(),"runtimeWasm"),("provenance/apk-game-runtime.pair.json",pair.as_slice(),"runtimePair"),("provenance/apk-touch-host.binding.json",binding_raw.as_slice(),"touchHost"),("templates/apk-main-touch-game-config.template.json",template.as_slice(),"bootstrap"),("provenance/ruleset.json",include_bytes!("../../../architecture/full-local-v1/packages/android-apk-main-touch-host.1/apk-main-touch-ruleset.preimage.json").as_slice(),"targetRuleset")] { installed.push((p.into(),b.to_vec(),hash(b),role.into())); }
        Self {manifest,blocks,source,pair,execute,ready,snapshot,binding,export,template,installed,profile_hash,closure_hash,runtime_js,runtime_wasm,host,export_raw,export_version,binding_raw}
    }
    fn run(&self) -> Result<GameSite,String> {
        let material:Vec<_>=self.installed.iter().map(|(p,b,h,r)| Material{path:p,bytes:b,sha256:h,role:r}).collect();
        let runtime=RuntimePair{javascript:&self.runtime_js,wasm:&self.runtime_wasm,pair_bytes:&self.pair,profile_hash:&self.profile_hash,build:"build-1"};
        let materials=TouchMaterials{index:include_bytes!("../../../native/artifact/apk_touch_host.template/index.template.html"),config_template:&self.template,
            core:include_bytes!("../../../native/artifact/h5/touch-host.template/touch-host.core.js"),host:&self.host,
            bootstrap:include_bytes!("../../../native/artifact/apk_touch_host.template/apk-player-bootstrap.js"),binding_bytes:&self.binding_raw,installed_files:&material};
        build(&GameSiteInput{manifest:&self.manifest,blocks:&self.blocks,artifact_id:"artifact-1",
            artifact_bytes:self.manifest.len() as u64+self.blocks.iter().map(|x|x.1.len() as u64).sum::<u64>(),execute:&self.execute,ready:&self.ready,source_result:&self.source,
            snapshot:&self.snapshot,export_document_id:"export-1",export_version_id:&self.export_version,export_document_bytes:&self.export_raw,source_closure_hash:&self.closure_hash,runtime:&runtime,materials:&materials,export_config:&self.export,binding:&self.binding,build_type:"debug"})
    }
}

#[test]
fn projection_is_complete_and_deterministic() {
    let f=Fixture::new(); let a=f.run().unwrap(); let b=f.run().unwrap();
    assert_eq!(a.files,b.files); assert_eq!(a.model,b.model); assert_eq!(a.projection_hash,b.projection_hash);
    assert_eq!(a.file_manifest_hash,hash(&a.files["assets/game/file-manifest.json"]));
    assert_eq!(a.assembly_model_hash,hash(&a.model));
    assert_eq!(a.config["touchHost"],f.binding); assert!(a.config["wasm"]["bytes"].is_u64());
    assert_eq!(a.config["artifact"]["bytes"],f.manifest.len()+f.blocks[0].1.len());
    let inventory:Value=serde_json::from_slice(&a.files["assets/game/file-manifest.json"]).unwrap();
    let rows=inventory["files"].as_array().unwrap(); assert_eq!(rows.len()+1,a.files.len());
    for row in rows { let path=format!("assets/game/{}",row["path"].as_str().unwrap()); let bytes=&a.files[&path];
        assert_eq!(row["sha256"],hash(bytes)); assert_eq!(row["bytes"],bytes.len());
        if path.ends_with(".js") { assert_eq!(row["mime"],"text/javascript"); }
    }
    let model:Value=serde_json::from_slice(&a.model).unwrap();
    assert_eq!(model["manifest"]["applicationId"],"org.gamegen.example"); assert_eq!(model["manifest"]["debuggable"],true);
}

#[test]
fn rejects_unfilled_template_missing_material_and_bad_block() {
    let mut f=Fixture::new(); f.template.extend_from_slice(b"{{missing}}"); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.installed.pop(); f.installed.pop(); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.blocks[0].1.push(3); assert!(f.run().is_err());
}

#[test]
fn rejects_export_and_source_mismatch() {
    let mut f=Fixture::new(); f.export["identity"]["packageId"]=json!("bad"); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.ready["sourceResultHash"]=json!(hash(b"wrong")); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.execute["data"]["sourceResultHash"]=json!(hash(b"wrong")); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.snapshot["headRevision"]=json!("r2"); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.binding["runtimeBuild"]=json!("other-generation"); assert!(f.run().is_err());
}

#[test]
fn rejects_swapped_runtime_materials() {
    // 即使配置与 pair 身份未变，实际成员也必须匹配该 pair 的摘要。
    let mut f=Fixture::new(); f.runtime_js.push(b'X'); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.runtime_wasm.push(b'X'); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.host.push(b'X'); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.binding_raw.push(b' '); assert!(f.run().is_err());
}

#[test]
fn rejects_same_document_with_different_version_or_body() {
    let mut f=Fixture::new(); f.export_version="version-2".into(); assert!(f.run().is_err());
    let mut f=Fixture::new(); f.export["appDisplayName"]=json!("另一版本"); f.export_raw=canonical(&f.export); assert!(f.run().is_err());
}

// 替换合成来源后同步其回执，使负例只针对资产校验而非旧摘要。
fn set_sprite_closure(f: &mut Fixture, ids: &[&str]) {
    let mut source:Value=serde_json::from_slice(&f.source).unwrap();
    let mut manifest:Value=serde_json::from_slice(&f.manifest).unwrap();
    let mut rows=Vec::new(); let mut assets=Vec::new(); let mut components=serde_json::Map::new();
    for (i,id) in ids.iter().enumerate() {
        let h=hash(id.as_bytes()); let meta=hash(format!("meta{id}").as_bytes());
        rows.push(json!({"source":{"assetId":id,"assetVersionId":format!("v{id}"),"sourceHash":h,
            "sourceBytes":"3","metadataHash":meta,"metadataBytes":"7","mediaType":"image/png"},
            "textureKey":hash(b"texture"),"cookKey":hash(b"cook"),"textureBlock":{}}));
        assets.push(json!({"assetId":id,"assetVersionId":format!("v{id}"),"sourceBlobHash":h,
            "sourceMetadataHash":meta,"blockHash":h,"bytes":"3","mediaType":"image/png"}));
        components.insert(format!("component{i}"),json!({"type":"sprite2d","enabled":true,"data":{"asset":{"id":id}}}));
    }
    source["assets"]=json!(rows); manifest["assets"]=json!(assets);
    manifest["scene"]["entities"]=json!({"entity":{"components":components}});
    f.source=canonical(&source); f.manifest=canonical(&manifest);
    let source_hash=hash(&f.source); let manifest_hash=hash(&f.manifest);
    f.execute["data"]["sourceResultHash"]=json!(source_hash); f.ready["sourceResultHash"]=json!(source_hash);
    f.execute["data"]["artifact"]["manifestHash"]=json!(manifest_hash); f.execute["data"]["artifact"]["contentHash"]=json!(manifest_hash);
    f.ready["manifestHash"]=json!(manifest_hash);
    f.execute["data"]["artifact"]["bytes"]=json!((f.manifest.len()+f.blocks.iter().map(|(_,b)|b.len()).sum::<usize>()).to_string());
}

#[test]
fn sprite_assets_match_sorted_source_and_scene() {
    let mut f=Fixture::new(); set_sprite_closure(&mut f,&["a01","b02"]); assert!(f.run().is_ok());
    let source:Value=serde_json::from_slice(&f.source).unwrap();
    let manifest:Value=serde_json::from_slice(&f.manifest).unwrap();
    let check = |s:&Value,m:&Value| { assert_eq!(validate_sprite_assets(s,m).err().as_deref(),Some("APK_GAME_SITE_INVALID")); };
    let mut bad=source.clone(); bad["assets"].as_array_mut().unwrap().reverse(); check(&bad,&manifest);
    let mut bad=source.clone(); let duplicate=bad["assets"][0].clone(); bad["assets"].as_array_mut().unwrap().push(duplicate); check(&bad,&manifest);
    let mut bad=source.clone(); bad["assets"].as_array_mut().unwrap().pop(); check(&bad,&manifest);
    for bytes in ["03","0","67108865","3.0"] { let mut bad=source.clone(); bad["assets"][0]["source"]["sourceBytes"]=json!(bytes); check(&bad,&manifest); }
    let mut bad=source.clone(); bad["assets"][0]["source"]["sourceHash"]=json!(hash(b"other")); check(&bad,&manifest);
    let mut bad=manifest.clone(); bad["scene"]["entities"]["entity"]["components"]["component0"]["data"]["asset"]["id"]=json!("not-in-closure"); check(&source,&bad);
}

#[test]
fn projection_hash_depends_on_bytes_and_model() {
    use std::collections::BTreeMap;
    // 所有文件取固定字节，预像与摘要向量不依赖工作区页面材料。
    const HASH: &str = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const PATHS: [&str; 7] = ["res/drawable/player_icon_mark.xml", "res/mipmap-anydpi-v26/player_icon.xml",
        "res/mipmap-mdpi-v4/player_icon.png", "res/mipmap-hdpi-v4/player_icon.png",
        "res/mipmap-xhdpi-v4/player_icon.png", "res/mipmap-xxhdpi-v4/player_icon.png",
        "res/mipmap-xxxhdpi-v4/player_icon.png"];
    let desc = |path: &str| json!({"path":path,"bytes":3,"sha256":HASH});
    let mut model = json!({"schema":"gg-android-player-assembly-input/1","manifest":{},
        "dex":desc("classes.dex"), "resources":PATHS.iter().map(|p|desc(p)).collect::<Vec<_>>(),
        "assets":[desc("assets/game/index.html"),desc("assets/game/file-manifest.json")]});
    let model_bytes = canonical(&model);
    let mut files = BTreeMap::new();
    files.insert("assets/game/index.html".to_owned(), b"abc".to_vec());
    files.insert("assets/game/file-manifest.json".to_owned(), b"abc".to_vec());
    let mut installed = vec![Material{path:"classes.dex", bytes:b"abc", sha256:HASH, role:"playerDex"}];
    installed.extend(PATHS.iter().map(|p|Material{path:p,bytes:b"abc",sha256:HASH,role:"resourceModel"}));
    let (digest, preimage)=projection_hash(&files,&model_bytes,b"source",&installed).unwrap();
    let mut paths: Vec<&str> = vec!["assets/game/file-manifest.json", "assets/game/index.html", "classes.dex"];
    paths.extend(PATHS);
    paths.sort_unstable_by(|a,b|a.as_bytes().cmp(b.as_bytes()));
    let rows=paths.iter().map(|p|format!("{{\"bytes\":3,\"path\":\"{p}\",\"sha256\":\"{HASH}\"}}"))
        .collect::<Vec<_>>().join(",");
    let expected=format!("{{\"assemblyModelHash\":\"sha256:7af221d15954fc9e22cdfebeb23474710538fa4e744f2b7ed4f97d82db873351\",\"fileManifestHash\":\"{HASH}\",\"files\":[{rows}],\"schema\":\"gg-apk-game-projection/1\",\"sourceResultHash\":\"sha256:41cf6794ba4200b839c53531555f0f3998df4cbb01a4d5cb0b94e3ca5e23947d\"}}");
    assert_eq!(preimage,expected.as_bytes());
    assert_eq!(digest,"sha256:40b625c7c318093e1345fa44482ad1e004faf5e9968447ffdc1315f34c35cf55");
    // 输入材料枚举顺序不改变排序结果；来源原字节改变则改变身份。
    installed.reverse();
    assert_eq!(projection_hash(&files,&model_bytes,b"source",&installed).unwrap(),(digest.clone(),preimage.clone()));
    assert_ne!(projection_hash(&files,&model_bytes,b"source!",&installed).unwrap().0,digest);
    // 规范预像数组不可重排；实际交付的模型原字节变化也必须改变摘要。
    let mut altered:Value=serde_json::from_slice(&preimage).unwrap();
    altered["files"].as_array_mut().unwrap().swap(0,1);
    assert_ne!(hash(&canonical(&altered)),digest);
    model["resources"].as_array_mut().unwrap().reverse();
    assert_ne!(projection_hash(&files,&canonical(&model),b"source",&installed).unwrap().0,digest);
    files.get_mut("assets/game/index.html").unwrap().push(1);
    assert!(projection_hash(&files,&model_bytes,b"source",&installed).is_err());
}

#[test]
fn rejects_oversized_game_inventory() {
    let mut f=Fixture::new();
    f.blocks=(0..9000u32).map(|i| { let data=i.to_le_bytes().to_vec(); (hash(&data),data) }).collect();
    let declarations:Vec<_>=f.blocks.iter().map(|(h,b)|json!({"hash":h,"bytes":b.len().to_string(),"purpose":"graph_ir","mediaType":"application/json"})).collect();
    let mut manifest:Value=serde_json::from_slice(&f.manifest).unwrap(); manifest["blocks"]=json!(declarations);
    f.manifest=canonical(&manifest); let digest=hash(&f.manifest);
    f.execute["data"]["artifact"]["manifestHash"]=json!(digest); f.execute["data"]["artifact"]["contentHash"]=json!(digest);
    f.execute["data"]["artifact"]["bytes"]=json!((f.manifest.len()+f.blocks.iter().map(|(_,b)|b.len()).sum::<usize>()).to_string());
    f.ready["manifestHash"]=json!(digest);
    assert_eq!(f.run().err().as_deref(),Some("APK_GAME_INVENTORY_SIZE"));
}
