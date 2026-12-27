//! 测试档只用于 Android 隔离目录。信任输入由测试宿主独立持有，不从游戏目录自举。
use super::*;
use crate::motion::Drive;
use crate::motion_snapshot::{
    gate_tests::{body, named_id, sample},
    resume_tests::TempRoot,
    with_retain,
};
use std::{
    fs,
    io::{Read, Write},
    process::{Command, Stdio},
    sync::OnceLock,
};

// 进程间只传宿主回执和玩家选择。玩家工作目录只有规范运行文件和独立存档，
// 不继承样本路径，不打开作者工程，不借用父进程构造好的 StaticMap。
#[cfg(target_os = "android")]
#[test]
#[ignore = "需要当次 Android 原生测试程序和导出回执"]
fn player_cold_restart_crosses_once_and_resumes_the_same_run() {
    const MODE: &str = "GG_MOTION_TEST_BOOT";
    if let Ok(mode) = std::env::var(MODE) {
        assert!(std::env::var_os("GG_MOTION_SAMPLES").is_none());
        let root = std::env::current_dir().unwrap();
        let mut message = Vec::new();
        std::io::stdin()
            .take(65536)
            .read_to_end(&mut message)
            .unwrap();
        let player = load_directory(kit(), &message, &root.join("motion")).unwrap();
        let actor = std::env::var("GG_MOTION_ACTOR").unwrap();
        let id = std::env::var("GG_MOTION_SLOT").unwrap();
        let mut slot = player.slot(&actor, &root.join("saves"), &id).unwrap();
        let mut game;
        if mode == "start" {
            assert!(slot.resume().unwrap().is_none());
            game = slot.start_new().unwrap();
            let origin = game.frame().zone_id.clone();
            for _ in 0..240 {
                let frame = game.step(game.token(), Drive::Manual([1., 0.])).unwrap();
                if frame.zone_id != origin {
                    break;
                }
            }
            assert_ne!(origin, game.frame().zone_id);
            assert_eq!(
                game.frame()
                    .effects
                    .iter()
                    .filter(|e| matches!(e.action, crate::motion_snapshot::Action::Transfer(_)))
                    .count(),
                1
            );
            assert_eq!(slot.save(&game), Ok(1));
        } else {
            assert_eq!(mode, "resume");
            game = slot.resume().unwrap().unwrap();
            assert!(game.is_paused());
            assert!(game.frame().events.is_empty() && game.frame().effects.is_empty());
            assert!(!game.frame().completed);
        }
        let f = game.frame();
        println!(
            "GG_BOOT_STATE={}",
            json!({"run":f.run_id.to_string(),"tick":f.tick,"zone":f.zone_id,
            "generation":f.generation,"position":f.position.map(f64::to_bits),"projection":player.index.projection_hash})
        );
        if mode == "resume" {
            game.set_paused(false);
            for _ in 0..5 {
                let f = game.step(game.token(), Drive::Continue).unwrap();
                assert!(f.events.is_empty() && f.effects.is_empty() && !f.completed);
            }
            // 先实际离开落点感应区，再进入。静默落点不能奖励，真实再入只结算一次。
            let mut left = false;
            for _ in 0..400 {
                let direction = if left { -1. } else { 1. };
                let f = game
                    .step(game.token(), Drive::Manual([direction, 0.]))
                    .unwrap();
                assert!(
                    !f.effects
                        .iter()
                        .any(|e| matches!(e.action, crate::motion_snapshot::Action::Transfer(_)))
                );
                left |= f.events.iter().any(|e| e.kind == "exit");
                if f.completed {
                    assert!(
                        left && f
                            .events
                            .iter()
                            .any(|e| e.kind == "enter" && e.contact_epoch == 2)
                    );
                    break;
                }
            }
            assert!(game.frame().completed);
            assert_eq!(slot.save(&game), Ok(2));
        }
        return;
    }
    let root = TempRoot::new();
    let source = sample("GG_MOTION_TRANSFER=");
    let actor = named_id(body(&source), "actors", "小角色");
    let slot = uuid::Uuid::new_v4().to_string();
    let image = package(&source, 0).unwrap();
    let assets = root.0.join("motion");
    fs::create_dir(root.0.join("saves")).unwrap();
    for (name, bytes) in &image.files {
        let file = assets.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    let boot = |mode: &str| {
        let mut child=Command::new(std::env::current_exe().unwrap())
            .args(["--ignored","--exact","motion_snapshot::player::tests::player_cold_restart_crosses_once_and_resumes_the_same_run","--nocapture"])
            .current_dir(&root.0).env_remove("GG_MOTION_SAMPLES").env(MODE,mode)
            .env("GG_MOTION_SLOT",&slot).env("GG_MOTION_ACTOR",&actor)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&image.host_receipt)
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let output = String::from_utf8(result.stdout).unwrap();
        let line = output
            .lines()
            .find_map(|l| l.split_once("GG_BOOT_STATE=").map(|p| p.1))
            .unwrap();
        serde_json::from_str::<Value>(line).unwrap()
    };
    let saved = boot("start");
    let resumed = boot("resume");
    assert_eq!(saved, resumed);
    println!("GG_MOTION_COLD_RESTART={saved}");
    // 即使同一份索引有正常绑定，混入未登记成员、软链接或硬链接也绝不启动。
    let extra = assets.join("private.json");
    fs::write(&extra, b"{}").unwrap();
    assert!(load_directory(kit(), &image.host_receipt, &assets).is_err());
    fs::remove_file(extra).unwrap();
    let index = assets.join(INDEX);
    let original = root.0.join("outside");
    fs::rename(&index, &original).unwrap();
    std::os::unix::fs::symlink(&original, &index).unwrap();
    assert!(load_directory(kit(), &image.host_receipt, &assets).is_err());
    fs::remove_file(&index).unwrap();
    match fs::hard_link(&original, &index) {
        Ok(()) => {
            assert!(load_directory(kit(), &image.host_receipt, &assets).is_err());
            println!("GG_MOTION_HARDLINK=reader_rejected");
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // Android 可在文件系统层阻止建链。不能把建链失败记成加载器读过链接。
            assert!(!index.exists());
            println!("GG_MOTION_HARDLINK=os_denied");
        }
        Err(e) => panic!("无法建立测试文件: {e}"),
    }
}

#[test]
fn budget_and_member_names_are_closed() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        assert!(private_member(true, 1, 65536, 65536));
        assert!(!private_member(true, 2, 65536, 65536));
        assert!(!private_member(true, 0, 65536, 65536));
        assert!(!private_member(false, 1, 65536, 65536));
        assert!(!private_member(true, 1, 65537, 65536));
    }
    assert_eq!(item_limit(INDEX), Ok(65536));
    assert_eq!(item_limit("notices/core-1.txt"), Ok(256 * K));
    for bad in [
        "../index.json",
        "blocks/SPACE.json",
        "blocks\\space.json",
        "file:///blocks/space.json",
        "notices/.txt",
        "notices/NOTICE.txt",
        "notices/../file.txt",
        "blocks/zones/../zone.json",
        "/index.json",
    ] {
        assert!(item_limit(bad).is_err());
    }
    let data = vec![3u8; 256 * K];
    let rows: Vec<_> = (0..9)
        .map(|i| FileRow::new(&format!("notices/license-{i}.txt"), &data))
        .collect();
    let files = rows
        .iter()
        .map(|r| (r.logical_name.as_str(), &data[..]))
        .collect();
    assert!(check_rows(&rows[..8], true, &files).is_ok());
    assert_eq!(check_rows(&rows, true, &files), Err(LIMIT));
    let same = FileRow::new("source.rs", b"input");
    assert!(
        TestBuild::from_inputs(
            sha(b"compiler"),
            sha(b"player"),
            vec![same.clone(), same],
            vec![]
        )
        .is_err()
    );
}

// 模拟上游把错误数据同时写进索引和受信记录。即使摘要全部自洽也应拒绝结构或语义错误。
fn reseal(image: &mut Candidate, change: impl FnOnce(&mut Index)) {
    let mut index: Index = decode(&image.files[INDEX]).unwrap();
    for row in &mut index.blocks {
        *row = FileRow::new(&row.logical_name, &image.files[&row.logical_name]);
    }
    change(&mut index);
    index.projection_hash = digest(
        &json!({"entryDocumentId":index.entry_document_id,"rulesHash":index.rules_hash,
        "capabilities":index.capabilities,"blocks":index.blocks}),
    )
    .unwrap();
    let mut receipt: Receipt = decode(&image.host_receipt).unwrap();
    receipt.projection_hash = index.projection_hash.clone();
    let bytes = encode(&index).unwrap();
    receipt.index_hash = sha(&bytes);
    image.host_receipt = encode(&receipt).unwrap();
    image.files.insert(INDEX.into(), bytes);
}

#[test]
#[ignore = "需要 Android 设备本次固定导出读回"]
fn invalid_zone_blocks_are_rejected_even_when_hashes_agree() {
    let source = sample("GG_MOTION_GATE=");
    let good = package(&source, 0).unwrap();
    let name = good
        .files
        .keys()
        .find(|k| k.starts_with("blocks/zones/"))
        .unwrap();
    let make = || Candidate {
        files: good.files.clone(),
        host_receipt: good.host_receipt.clone(),
    };
    for change in [
        (|z: &mut Value| z["zoneId"] = json!(uuid::Uuid::new_v4().to_string())) as fn(&mut Value),
        |z| z["layerId"] = json!(uuid::Uuid::new_v4().to_string()),
        |z| z["planeId"] = json!(uuid::Uuid::new_v4().to_string()),
        |z| z["width"] = json!(129),
        |z| z["walkable"][0] = json!(2),
        |z| z["walkable"][0] = json!(true),
        |z| z["walkable"][0] = json!(1.0),
        |z| {
            z["walkable"].as_array_mut().unwrap().pop();
        },
        |z| z["authorSession"] = json!("forbidden"),
        |z| z["walkable"] = json!(vec![0; z["walkable"].as_array().unwrap().len()]),
    ] {
        let mut c = make();
        let mut zone: Value = decode(&c.files[name]).unwrap();
        change(&mut zone);
        c.files.insert(name.clone(), encode(&zone).unwrap());
        reseal(&mut c, |_| {});
        assert!(read(&c).is_err());
    }
    for change in [
        (|i: &mut Index| i.capabilities.clear()) as fn(&mut Index),
        |i| i.capabilities.retain(|v| v != "motion.save.v2"),
        |i| i.capabilities.push("motion.transfer.v1".into()),
        |i| i.profile_id = "gg-android-motion-flat-dev-1".into(),
        |i| i.blocks.reverse(),
        |i| i.blocks[1] = i.blocks[0].clone(),
        |i| i.locale = 7,
    ] {
        let mut c = make();
        reseal(&mut c, change);
        assert!(read(&c).is_err());
    }
    let mut c = make();
    c.files.get_mut(SPACE).unwrap().push(b'\n');
    reseal(&mut c, |_| {});
    assert!(read(&c).is_err());
    let mut c = make();
    c.files
        .insert("notices/private.txt".into(), b"unlisted".to_vec());
    assert!(read(&c).is_err());
}

#[test]
#[ignore = "需要 Android 设备本次固定导出读回"]
fn gate_package_restores_deferred_closure_with_unchanged_identity() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&source), "actors", "小角色");
    let gate = named_id(body(&source), "shapes", "闭合门");
    let c = package(&source, 3).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let mut slot = read(&c).unwrap().slot(&actor, &root.0, &id).unwrap();
    assert!(slot.resume().unwrap().is_none());
    let mut game = slot.start_new().unwrap();
    for _ in 0..200 {
        let f = game.step(game.token(), Drive::Manual([1., 0.])).unwrap();
        if f.deferred.contains(&gate) {
            break;
        }
    }
    assert!(game.frame().opened.contains(&gate) && game.frame().deferred.contains(&gate));
    slot.save(&game).unwrap();
    let run = game.frame().run_id;
    drop(game);
    drop(slot);
    let player = read(&c).unwrap();
    let mut slot = player.slot(&actor, &root.0, &id).unwrap();
    let mut game = slot.resume().unwrap().unwrap();
    assert_eq!(game.frame().run_id, run);
    assert!(game.frame().opened.contains(&gate) && game.frame().deferred.contains(&gate));
    game.set_paused(false);
    for _ in 0..160 {
        let f = game.step(game.token(), Drive::Manual([1., 0.])).unwrap();
        if f.completed {
            break;
        }
    }
    assert!(
        game.frame().completed
            && game.frame().deferred.is_empty()
            && !game.frame().opened.contains(&gate)
    );
}

#[test]
#[ignore = "需要当次 Core 导出快照"]
fn release_failure_blocks_export_even_after_successful_fixed_read() {
    let source = sample("GG_MOTION_TRANSFER=");
    let selected = &source["capture"];
    let lock = &source["exportRead"]["retained"];
    let docs = source["documents"].as_array().unwrap();
    let mut calls = 0;
    let entry = docs
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .unwrap();
    let result = with_retain(
        selected,
        entry["documentId"].as_str().unwrap(),
        "game_export",
        |op, params| match op {
            "snapshot.retain" => Ok(lock.clone()),
            "document.read" => {
                calls += 1;
                Ok(docs
                    .iter()
                    .find(|row| row["documentId"] == params["documentId"])
                    .unwrap()
                    .clone())
            }
            "snapshot.release" => {
                assert_eq!(params["consumerId"], lock["consumerId"]);
                Ok(json!({"released":false}))
            }
            _ => unreachable!(),
        },
    );
    assert_eq!(calls, docs.len());
    assert_eq!(result.err().as_deref(), Some("MOVE_EXPORT_RELEASE_FAILED"));
}

fn kit() -> &'static TestBuild {
    static KIT: OnceLock<TestBuild> = OnceLock::new();
    KIT.get_or_init(|| {
        assert!(cfg!(all(target_os = "android", target_arch = "aarch64")));
        let mut file = fs::File::open(std::env::current_exe().unwrap()).unwrap();
        let mut sha = Sha256::new();
        let mut chunk = vec![0u8; 65536];
        loop {
            let count = file.read(&mut chunk).unwrap();
            if count == 0 {
                break;
            }
            sha.update(&chunk[..count]);
        }
        let build = format!("sha256:{:x}", sha.finalize());
        // 同一测试二进制包含编译端和玩家端。输入身份仅限本次测试，不能用来签发正式档。
        macro_rules! sources {
            ($($path:literal),*)=>{vec![$(FileRow::new($path,include_bytes!($path))),*]}
        }
        let mut inputs = sources!(
            "approach.rs",
            "orders.rs",
            "travel_cost.rs",
            "blocks.rs",
            "controller.rs",
            "effects.rs",
            "events.rs",
            "geometry.rs",
            "mod.rs",
            "plan.rs",
            "playback.rs",
            "player.rs",
            "player_space.rs",
            "projection.rs",
            "save.rs",
            "sensing.rs",
            "slot_store.rs",
            "terrain.rs"
        );
        inputs.push(FileRow::new(
            "motion_snapshot.rs",
            include_bytes!("../motion_snapshot.rs"),
        ));
        inputs.push(FileRow::new(
            "motion-space.schema.json",
            include_bytes!("../../../native/core/schema/motion/motion-space.schema.json"),
        ));
        inputs.push(FileRow::new(
            "Cargo.lock",
            include_bytes!("../../Cargo.lock"),
        ));
        inputs.push(FileRow::new(
            "Cargo.toml",
            include_bytes!("../../Cargo.toml"),
        ));
        let config = encode(
            &json!({"arch":std::env::consts::ARCH,"system":std::env::consts::OS,
            "numeric":"f64","debugAssertions":cfg!(debug_assertions),"test":cfg!(test)}),
        )
        .unwrap();
        inputs.push(FileRow::new("test-config.json", &config));
        TestBuild::from_inputs(
            build.clone(),
            build,
            inputs,
            SUPPORTED.iter().map(|s| s.to_string()).collect(),
        )
        .unwrap()
    })
}

// 仅接受本轮 Core 实际导出读者的回执，不把历史 archive 的 consumer 或预览转交给玩家。
fn package(source: &Value, locale: u8) -> std::result::Result<Candidate, String> {
    let selected = &source["capture"];
    let proof = &source["exportRead"];
    let retained = &proof["retained"];
    if proof["purpose"] != "game_export"
        || proof["released"] != true
        || identity(&retained["consumerId"])? == identity(&selected["consumerId"])?
    {
        return Err(KIT.into());
    }
    let docs = source["documents"].as_array().ok_or(BAD)?;
    let entry = docs
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .ok_or(BAD)?;
    // 同一份设备回执重走宿主请求顺序，不在测试进程重建 Core 租约。
    let mut held = false;
    let result = with_retain(
        selected,
        identity(&entry["documentId"])?,
        "game_export",
        |op, params| match op {
            "snapshot.retain" => {
                assert!(!held);
                assert_eq!(
                    params,
                    json!({"purpose":"game_export","snapshotId":selected["snapshotId"]})
                );
                held = true;
                Ok(retained.clone())
            }
            "document.read" => {
                assert!(held);
                assert_eq!(params["snapshotId"], selected["snapshotId"]);
                docs.iter()
                    .find(|row| row["documentId"] == params["documentId"])
                    .cloned()
                    .ok_or_else(|| BAD.to_owned())
            }
            "snapshot.release" => {
                assert!(held);
                assert_eq!(params, json!({"consumerId":retained["consumerId"]}));
                held = false;
                Ok(json!({"released":proof["released"]}))
            }
            _ => panic!("未约定操作 {op}"),
        },
    );
    assert!(!held);
    let map = result?;
    compile(&map, selected, locale, kit()).map_err(str::to_owned)
}

fn entries(files: &Files) -> impl Iterator<Item = (&str, &[u8])> {
    files.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
}

fn read(c: &Candidate) -> Result<LoadedPlayer> {
    load(kit(), &c.host_receipt, entries(&c.files))
}

#[test]
#[ignore = "需要 Android 设备本次固定导出读回"]
fn selected_versions_replay_both_actors_and_keep_different_routes() {
    let ab = sample("GG_MOTION_SAMPLES=");
    let mut hashes = BTreeSet::new();
    for (n, source) in ab.as_array().unwrap().iter().enumerate() {
        let package = package(source, n as u8).unwrap();
        let loaded = read(&package).unwrap();
        assert_eq!(loaded.locale(), n as u8);
        assert!(hashes.insert(loaded.index.projection_hash.clone()));
        assert_eq!(loaded.actors().count(), 2);
        let doc = body(source);
        let end = named_id(doc, "shapes", "终点");
        let goal = projection::center(&doc["shapes"][end])
            .unwrap()
            .map(f64::from);
        let root = TempRoot::new();
        for name in ["小角色", "大角色"] {
            let actor = named_id(doc, "actors", name);
            let mut slot = loaded
                .slot(&actor, &root.0, "37e18aeb-79e3-4f82-b407-a31d4c2e11c8")
                .unwrap();
            assert!(slot.resume().unwrap().is_none());
            let mut game = slot.start_new().unwrap();
            game.follow_from_rest(game.token(), goal, 100_000).unwrap();
            let mut max_z = game.frame().position[1];
            for _ in 0..1200 {
                let frame = game.step(game.token(), Drive::Continue).unwrap();
                max_z = max_z.max(frame.position[1]);
                if frame.completed {
                    break;
                }
            }
            assert!(game.frame().completed);
            assert_eq!(max_z >= 8500., n == 0 && name == "大角色");
            assert_eq!(slot.save(&game), Ok(1));
            assert!(slot.resume().unwrap().unwrap().frame().completed);
        }
    }
    assert_eq!(hashes.len(), 2);
}

#[test]
#[ignore = "需要 Android 设备本次固定导出读回"]
fn receipt_is_independent_from_index_and_author_snapshot() {
    let samples = sample("GG_MOTION_SAMPLES=");
    let a = package(&samples[0], 6).unwrap();
    let b = package(&samples[1], 0).unwrap();
    assert!(load(kit(), &a.host_receipt, entries(&b.files)).is_err());
    assert!(load(kit(), &b.host_receipt, entries(&a.files)).is_err());
    assert!(package(&samples[0], 7).is_err());
    let mut wrong = samples[0].clone();
    wrong["exportRead"]["purpose"] = json!("preview");
    assert!(package(&wrong, 0).is_err());
    let mut wrong = samples[0].clone();
    wrong["exportRead"]["retained"] = samples[1]["exportRead"]["retained"].clone();
    assert!(package(&wrong, 0).is_err());
    let mut wrong = samples[0].clone();
    wrong["exportRead"]["retained"]["consumerId"] = wrong["capture"]["consumerId"].clone();
    assert!(package(&wrong, 0).is_err());
    let mut missing = samples[0].clone();
    missing["documents"].as_array_mut().unwrap().pop();
    assert!(package(&missing, 0).is_err(), "读不齐不能签出候选");
    let mut invalid: Receipt = decode(&a.host_receipt).unwrap();
    invalid.supported_capabilities.clear();
    assert!(load(kit(), &encode(&invalid).unwrap(), entries(&a.files)).is_err());
    assert!(
        load(
            kit(),
            &a.host_receipt,
            entries(&a.files).chain([(INDEX, &a.files[INDEX][..])])
        )
        .is_err()
    );
    let mut altered = a;
    altered.files.get_mut(SPACE).unwrap().push(b' ');
    assert!(read(&altered).is_err());
}
