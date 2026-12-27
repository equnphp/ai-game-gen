use super::*;

fn load(sample: &Value) -> Result<StaticMap, String> {
    let docs = sample["documents"].as_array().unwrap();
    let entry = docs
        .iter()
        .find(|row| row["kind"] == "motion.space")
        .unwrap();
    read_locked(
        &sample["capture"],
        &sample["capture"],
        entry["documentId"].as_str().unwrap(),
        |id| {
            docs.iter()
                .find(|row| row["documentId"] == id)
                .cloned()
                .ok_or_else(|| INVALID.to_owned())
        },
    )
}

// 夹具来自同一台设备的 Core --emit-snapshots 回读。普通 cargo test 不依赖本机工程。
#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn core_doorway_versions() {
    let report = std::fs::read_to_string(std::env::var_os("GG_MOTION_SAMPLES").unwrap()).unwrap();
    let line = report
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|l| l.strip_prefix("GG_MOTION_SAMPLES="))
        .unwrap();
    let samples: Vec<Value> = serde_json::from_str(line).unwrap();
    assert_eq!(samples.len(), 2);
    let a = load(&samples[0]).unwrap();
    let b = load(&samples[1]).unwrap();
    assert_ne!(a.source_hash(), b.source_hash());
    assert_eq!(a.source_hash(), load(&samples[0]).unwrap().source_hash());
    assert_eq!(a.actor_ids().count(), 2);
    assert_eq!(
        a.actor_ids().collect::<Vec<_>>(),
        b.actor_ids().collect::<Vec<_>>()
    );
    for (i, version) in [&a, &b].into_iter().enumerate() {
        let body = &samples[i]["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "motion.space")
            .unwrap()["body"];
        let goal = body["shapes"]
            .as_object()
            .unwrap()
            .values()
            .find(|row| row["role"] == "sensor")
            .unwrap();
        let end = [goal["xMm"].as_f64().unwrap(), goal["zMm"].as_f64().unwrap()];
        let mut radii = Vec::new();
        for id in version.actor_ids() {
            let actor = version.at_spawn(id).unwrap();
            let r = actor.radius_mm();
            radii.push(r);
            let straight = i == 1 || r == 300;
            let space = actor.collision_space();
            let direct = space.sweep(actor.spawn(), end, r).unwrap();
            assert_eq!(direct.first.is_none(), straight);
            if let Some(hit) = direct.first {
                let shape = actor.shape_id(hit.blocker).unwrap();
                assert_eq!(body["shapes"][shape]["role"], "solid");
            }
            let route = actor.plan_from_spawn(end, 100_000).unwrap();
            assert_eq!(route.cost == 70, straight);
            assert_eq!(route.points.first(), Some(&actor.spawn()));
            assert_eq!(route.points.last(), Some(&end));
            let mut pos = actor.spawn();
            for &next in route.points.iter().skip(1) {
                let step = space.sweep(pos, next, r).unwrap();
                assert!(!step.exhausted);
                assert_eq!(step.end, next);
                pos = step.end;
            }
            assert_eq!(pos, end);
            // 以作者的实际每秒参数逐步走完整条路。验证每帧的足点与速度，禁止直接跳到路点。
            let mut mover = actor.controller().unwrap();
            mover.follow_from_rest(end, 100_000).unwrap();
            let mut max_z = mover.position()[1];
            for _ in 0..1200 {
                use crate::motion::{Drive, Progress};
                let from = mover.position();
                let vel = mover.velocity();
                let step = mover.step(Drive::Continue).unwrap();
                assert!(!step.exhausted && space.fit(step.end, r));
                let delta = [step.end[0] - from[0], step.end[1] - from[1]];
                assert!(delta[0].hypot(delta[1]) <= 50.000001);
                let v = mover.velocity();
                assert!((v[0] - vel[0]).hypot(v[1] - vel[1]) <= 200.000001);
                max_z = max_z.max(step.end[1]);
                if mover.progress() == Progress::Arrived {
                    break;
                }
            }
            assert_eq!(mover.progress(), crate::motion::Progress::Arrived);
            assert_eq!(mover.velocity(), [0., 0.]);
            assert!((mover.position()[0] - end[0]).hypot(mover.position()[1] - end[1]) < 1e-7);
            assert_eq!(max_z >= 8500., !straight);
            println!("fixed_60hz ticks={} max_z={max_z}", mover.ticks());
            println!(
                "version={i} radius={r} straight={straight} cost={} visited={} points={}",
                route.cost,
                route.visited,
                route.points.len()
            );
        }
        radii.sort_unstable();
        assert_eq!(radii, [300, 500]);
    }
    // 不能拿新 revision、删块、改写内容或丢失的固定版本补旧快照。
    let mut bad = samples[0].clone();
    bad["documents"][0]["body"]["name"] = json!("changed");
    assert!(matches!(load(&bad), Err(code) if code==INVALID));
    let mut mixed = samples[0].clone();
    mixed["documents"][0] = samples[1]["documents"][0].clone();
    assert!(matches!(load(&mixed),Err(code) if code==INVALID));
    let mut missing = samples[0].clone();
    missing["documents"].as_array_mut().unwrap().pop();
    assert!(load(&missing).is_err());
    let mismatch = read_locked(
        &samples[1]["capture"],
        &samples[0]["capture"],
        "unused",
        |_| panic!("跨版时不应读取文档"),
    );
    assert!(matches!(mismatch,Err(code) if code==INVALID));
}
