//! 损坏与中断夹具只写本次创建的测试域。投影基于设备 Core 输出的实际文档。
use super::*;
use crate::{
    motion::Drive,
    motion_snapshot::{
        gate_tests::{body, load, named_id, sample},
        resume_tests::TempRoot,
    },
};

const SLOT: &str = "30ca2a26-4f77-4a82-bdef-023419fc2fcd";

fn scene(prefix: &str, actor: &str) -> (StaticMap, String) {
    let source = sample(prefix);
    (
        load(&source).unwrap(),
        named_id(body(&source), "actors", actor),
    )
}

// 只在内存副本增加工作流。测试门再次打开时真实重生查询恢复有效，不写作者工程。
fn with_checkpoint(
    source: &serde_json::Value,
    actor: &str,
    sensor: &str,
    position: [i32; 2],
) -> (serde_json::Value, String) {
    let anchor = Uuid::new_v4().to_string();
    let modified = crate::motion_snapshot::event_rollback_tests::synthetic(source, |doc| {
        doc["anchors"][&anchor] = json!({"name":"已激活的检查点","role":"checkpoint","xMm":position[0],
            "zMm":position[1],"yawMilliDeg":-90000,"zoneId":doc["shapes"][sensor]["zoneId"]});
        doc["flows"][Uuid::new_v4().to_string()] = json!({"name":"保存检查点","actorId":actor,"sourceId":sensor,
            "event":"enter","repeat":"once","action":{"type":"checkpoint","anchorId":anchor}});
    });
    (modified, anchor)
}

#[test]
#[ignore = "需要当次 Core 样本"]
fn closed_door_can_hide_a_historical_checkpoint_but_may_not_cover_the_player() {
    let root = TempRoot::new();
    let source = sample("GG_MOTION_GATE=");
    let actor = named_id(body(&source), "actors", "小角色");
    let gate = named_id(body(&source), "shapes", "闭合门");
    let open = named_id(body(&source), "shapes", "开门感应");
    let (modified, checkpoint) = with_checkpoint(&source, &actor, &open, [6000, 3500]);
    let test = crate::motion_snapshot::event_rollback_tests::synthetic(&modified, |doc| {
        let trigger = Uuid::new_v4().to_string();
        let mut sensor = doc["shapes"][&open].clone();
        sensor["xMm"] = json!(7700);
        sensor["name"] = json!("再次开门");
        doc["shapes"][&trigger] = sensor;
        doc["flows"][Uuid::new_v4().to_string()] = json!({"name":"重新打开门","actorId":actor,
            "sourceId":trigger,"event":"enter","repeat":"once",
            "action":{"type":"setOpen","gateId":gate,"open":true}});
    });
    let map = load(&test).unwrap();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut p = begin(&mut slot);
    assert_eq!(p.check_respawn(), Ok(None));
    let mut activated = false;
    for _ in 0..160 {
        forward(&mut p);
        if p.frame().opened.contains(&gate) {
            assert_eq!(
                p.check_respawn().unwrap().unwrap().checkpoint_id,
                checkpoint
            );
            activated = true;
        } else if activated {
            break;
        }
    }
    assert!(activated && !p.frame().opened.contains(&gate));
    assert_eq!(slot.save(&p), Ok(1));
    let mut resumed = slot.resume().unwrap().unwrap();
    let token = resumed.token();
    let unchanged = canonical(&Saved::capture(&resumed)).unwrap();
    assert_eq!(resumed.check_respawn(), Err("MOVE_SPAWN_BLOCKED"));
    assert_eq!(resumed.token(), token);
    assert_eq!(canonical(&Saved::capture(&resumed)).unwrap(), unchanged);

    let mut bad: Record = serde_json::from_slice(&slot.store.read(1).unwrap().unwrap()).unwrap();
    bad.state.position_bits = [6000_f64.to_bits(), 3500_f64.to_bits()];
    bad.seal().unwrap();
    assert!(
        slot.decode(1, &canonical(&bad).unwrap()).is_err(),
        "当前脚点不能借历史检查点的全开门视图穿墙"
    );
    resumed.set_paused(false);
    for _ in 0..70 {
        forward(&mut resumed);
        if resumed.frame().opened.contains(&gate) {
            break;
        }
    }
    assert!(resumed.frame().opened.contains(&gate));
    let target = resumed.check_respawn().unwrap().unwrap();
    assert_eq!(target.position, [6000., 3500.]);
    assert_eq!(target.heading, -std::f64::consts::FRAC_PI_2);
    assert_ne!(resumed.frame().position, target.position);
}

#[test]
#[ignore = "需要当次 Core 样本"]
fn source_checkpoint_survives_same_tick_transfer_without_returning_player() {
    let source = sample("GG_MOTION_TRANSFER=");
    let actor = named_id(body(&source), "actors", "小角色");
    let sensor = named_id(body(&source), "shapes", "传送入口");
    let (modified, checkpoint) = with_checkpoint(&source, &actor, &sensor, [2500, 3500]);
    let map = load(&modified).unwrap();
    let root = TempRoot::new();
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut p = begin(&mut slot);
    let origin = p.frame().zone_id.clone();
    for _ in 0..200 {
        forward(&mut p);
        if p.frame().zone_id != origin {
            break;
        }
    }
    assert_ne!(origin, p.frame().zone_id);
    slot.save(&p).unwrap();
    let resumed = slot.resume().unwrap().unwrap();
    let target = resumed.check_respawn().unwrap().unwrap();
    assert_eq!(target.checkpoint_id, checkpoint);
    assert_eq!(target.zone_id, origin);
    assert_eq!(resumed.frame().zone_id, p.frame().zone_id);
    assert_eq!(resumed.frame().heading, p.frame().heading);
}

#[test]
#[ignore = "需要当次 Core 样本"]
fn incompatible_slot_is_never_relabelled_on_fallback() {
    let root = TempRoot::new();
    let (map, actor) = scene("GG_MOTION_GATE=", "小角色");
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut p = begin(&mut slot);
    forward(&mut p);
    assert_eq!(slot.save(&p), Ok(1));
    let first = slot.store.read(1).unwrap().unwrap();
    let mut wrong: Record = serde_json::from_slice(&first).unwrap();
    wrong.domain.local_slot_id = Uuid::new_v4().to_string();
    wrong.generation = 2;
    wrong.seal().unwrap();
    let foreign = canonical(&wrong).unwrap();
    slot.store.replace(0, &foreign).unwrap();
    let old = slot.resume().unwrap().unwrap();
    assert_eq!(old.frame().tick, p.frame().tick);
    assert_eq!(slot.save(&old), Err(INVALID));
    assert_eq!(slot.store.read(0).unwrap().unwrap(), foreign);
    assert_eq!(slot.store.read(1).unwrap().unwrap(), first);
}

fn begin(slot: &mut PlayerSlot) -> Playback {
    assert!(slot.resume().unwrap().is_none());
    slot.start_new().unwrap()
}

fn forward(p: &mut Playback) {
    p.step(p.token(), Drive::Manual([1., 0.])).unwrap();
}

#[test]
#[ignore = "需要当次 Core 样本"]
fn torn_latest_recovers_only_a_valid_committed_generation() {
    let root = TempRoot::new();
    let (map, actor) = scene("GG_MOTION_GATE=", "小角色");
    let open = || PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut slot = open();
    assert!(slot.start_new().is_err());
    let mut play = begin(&mut slot);
    assert_eq!(slot.save(&play), Err(INVALID), "出生感应前不可保存");
    let mut preview = map.start(&actor).unwrap();
    forward(&mut preview);
    assert_eq!(slot.save(&preview), Err(INVALID));
    forward(&mut play);
    let first = play.frame().clone();
    assert_eq!(slot.save(&play), Ok(1));
    let one = slot.store.read(1).unwrap().unwrap();
    forward(&mut play);
    assert_eq!(slot.save(&play), Ok(2));
    let two = slot.store.read(0).unwrap().unwrap();
    assert_eq!(
        slot.resume().unwrap().unwrap().frame().tick,
        play.frame().tick
    );
    assert_eq!(slot.save(&play), Err(INVALID), "同局原实例已失效");
    slot.store.replace(0, &two[..two.len() / 2]).unwrap();
    drop(slot);
    let mut slot = open();
    let mut recovered = slot.resume().unwrap().unwrap();
    assert!(recovered.is_paused());
    recovered.set_paused(false);
    assert_eq!(recovered.frame().tick, first.tick);
    assert_eq!(
        recovered.frame().position.map(f64::to_bits),
        first.position.map(f64::to_bits)
    );
    assert_eq!(
        recovered.frame().velocity.map(f64::to_bits),
        first.velocity.map(f64::to_bits)
    );
    assert_eq!(recovered.frame().heading.to_bits(), first.heading.to_bits());
    forward(&mut recovered);
    assert_eq!(slot.save(&recovered), Ok(2));
    assert_eq!(slot.store.read(1).unwrap().unwrap(), one);
    // 颠倒两槽，即便封印正确也不能当有效进度，且不得自动开新局覆盖文件。
    slot.store.replace(0, &one).unwrap();
    slot.store.replace(1, &two).unwrap();
    assert!(matches!(slot.resume(), Err(INVALID)));
    assert!(slot.start_new().is_err());
    assert!(slot.save(&recovered).is_err());
    assert_eq!(slot.store.read(0).unwrap().unwrap(), one);
    assert_eq!(slot.store.read(1).unwrap().unwrap(), two);
}

#[test]
#[ignore = "需要当次 Core 样本"]
fn checks_domain_exact_bytes_semantics_and_generation_exhaustion() {
    let root = TempRoot::new();
    let (map, actor) = scene("GG_MOTION_GATE=", "小角色");
    assert!(PlayerSlot::for_test(&map, &actor, &root.0, "../槽").is_err());
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut play = begin(&mut slot);
    for _ in 0..100 {
        forward(&mut play);
        if !play.frame().opened.is_empty() {
            break;
        }
    }
    assert_eq!(slot.save(&play), Ok(1));
    let bytes = slot.store.read(1).unwrap().unwrap();
    let mut noncanonical = bytes.clone();
    noncanonical.push(b'\n');
    assert!(slot.decode(1, &noncanonical).is_err());
    let read = || serde_json::from_slice::<Record>(&bytes).unwrap();
    let mut broken = read();
    broken.state.tick += 1;
    assert!(slot.decode(1, &canonical(&broken).unwrap()).is_err());
    broken = read();
    broken.generation = 3;
    assert!(slot.decode(1, &canonical(&broken).unwrap()).is_err());
    // 再核一次已重算摘要的坏数据。封印正确也不能放过错误域、非有限数或不合法水位。
    let reject = |mut record: Record| {
        record.seal().unwrap();
        assert!(slot.decode(1, &canonical(&record).unwrap()).is_err());
    };
    for modify in [
        (|r: &mut Record| r.domain.rules_hash = r.domain.projection_hash.clone())
            as fn(&mut Record),
        |r| r.domain.save_format = "gg-motion-save/1".into(),
        |r| r.state.position_bits[0] = f64::NAN.to_bits(),
        |r| r.state.position_bits[1] = (-1_f64).to_bits(),
        |r| r.state.velocity_bits[0] = f64::INFINITY.to_bits(),
        |r| r.state.velocity_bits[1] = 9000_f64.to_bits(),
        |r| r.state.heading_bits = f64::NEG_INFINITY.to_bits(),
        |r| r.state.active_contacts.clear(),
        |r| r.state.contact_epochs.clear(),
        |r| *r.state.consumed_entries.values_mut().next().unwrap() += 1,
        |r| {
            r.state.consumed_once.insert(Uuid::new_v4().to_string());
        },
        |r| {
            r.state.deferred.insert(Uuid::new_v4().to_string());
        },
        |r| r.state.plane_id = Uuid::new_v4().to_string(),
        |r| r.state.checkpoint = Some(Uuid::new_v4().to_string()),
    ] {
        let mut bad = read();
        modify(&mut bad);
        reject(bad);
    }
    let mut last = read();
    last.generation = u64::MAX;
    last.seal().unwrap();
    let raw = canonical(&last).unwrap();
    slot.store.replace(1, &raw).unwrap();
    let loaded = slot.resume().unwrap().unwrap();
    assert_eq!(slot.save(&loaded), Err(INVALID));
    assert_eq!(slot.store.read(1).unwrap().unwrap(), raw);
    assert_eq!(slot.store.read(0).unwrap(), None);
}

#[test]
#[ignore = "需要当次 Core 样本"]
fn impact_shell_is_not_a_new_contact_after_reload() {
    let root = TempRoot::new();
    let (map, actor) = scene("GG_MOTION_GATE=", "大角色");
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut p = begin(&mut slot);
    for _ in 0..200 {
        forward(&mut p);
        if p.frame().events.iter().any(|e| e.kind == "contactBegin") {
            break;
        }
    }
    let first = p
        .frame()
        .events
        .iter()
        .find(|e| e.kind == "contactBegin")
        .unwrap()
        .clone();
    slot.save(&p).unwrap();
    let mut next = slot.resume().unwrap().unwrap();
    assert!(next.is_paused());
    next.set_paused(false);
    assert_eq!(
        next.frame().position.map(f64::to_bits),
        p.frame().position.map(f64::to_bits)
    );
    for _ in 0..20 {
        forward(&mut next);
        assert!(
            !next
                .frame()
                .events
                .iter()
                .any(|e| e.source_id == first.source_id)
        );
    }
    for _ in 0..20 {
        let f = next.step(next.token(), Drive::Manual([-1., 0.])).unwrap();
        if let Some(e) = f.events.iter().find(|e| e.source_id == first.source_id) {
            assert_eq!(
                (e.kind, e.contact_epoch),
                ("contactEnd", first.contact_epoch)
            );
            return;
        }
    }
    panic!("未收到原接触的分离事件");
}

#[test]
#[ignore = "需要当次 Core 样本及设备测试可执行文件"]
fn transfer_survives_writer_exit_with_partial_staging_file() {
    let (map, actor) = scene("GG_MOTION_TRANSFER=", "小角色");
    let child_key = "GG_MOTION_REOPEN_CHILD";
    if let Some(id) = std::env::var_os(child_key) {
        // 子进程只访问本次样本同级的随机临时域，故意在临时文件未完成时退出。
        let id = Uuid::parse_str(id.to_str().unwrap()).unwrap();
        let report = std::fs::canonicalize(std::env::var_os("GG_MOTION_SAMPLES").unwrap()).unwrap();
        let root = report.parent().unwrap().join(format!("motion-resume-{id}"));
        let mut slot = PlayerSlot::for_test(&map, &actor, &root, SLOT).unwrap();
        let mut p = begin(&mut slot);
        let origin = p.frame().zone_id.clone();
        forward(&mut p);
        slot.save(&p).unwrap();
        for _ in 0..200 {
            forward(&mut p);
            if p.frame().zone_id != origin {
                break;
            }
        }
        assert_ne!(p.frame().zone_id, origin);
        assert_eq!(slot.save(&p), Ok(2));
        use std::io::Write;
        let temp = root
            .join(&hash(&slot.domain).unwrap()[7..])
            .join(".pending.tmp");
        let mut file = std::fs::File::create_new(temp).unwrap();
        file.write_all(b"{").unwrap();
        file.sync_all().unwrap();
        std::process::exit(0);
    }
    let root = TempRoot::new();
    let key = root
        .0
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("motion-resume-")
        .unwrap();
    let output=std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored","--exact","motion_snapshot::playback::save::save_tests::transfer_survives_writer_exit_with_partial_staging_file"])
        .env(child_key,key).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut slot = PlayerSlot::for_test(&map, &actor, &root.0, SLOT).unwrap();
    let mut restored = slot.resume().unwrap().unwrap();
    assert!(restored.is_paused());
    restored.set_paused(false);
    let destination = restored.frame().zone_id.clone();
    assert_ne!(destination, map.body["entryZoneId"]);
    assert!(restored.frame().events.is_empty() && restored.frame().effects.is_empty());
    assert_eq!(restored.frame().heading, std::f64::consts::FRAC_PI_2);
    let saved = slot.store.read(0).unwrap().unwrap();
    let mut record: Record = serde_json::from_slice(&saved).unwrap();
    let t = record.state.last_transition.as_mut().unwrap();
    assert_eq!(t.to_zone_id, destination);
    assert_eq!(t.tick, restored.frame().tick);
    t.transition_id = Uuid::new_v4().to_string();
    record.seal().unwrap();
    assert!(slot.decode(0, &canonical(&record).unwrap()).is_err());
    for _ in 0..10 {
        let frame = restored.step(restored.token(), Drive::Continue).unwrap();
        assert!(frame.events.is_empty() && frame.effects.is_empty() && !frame.completed);
    }
    assert_eq!(slot.save(&restored), Ok(3));
    assert_eq!(slot.store.read(0).unwrap().unwrap(), saved);
}
