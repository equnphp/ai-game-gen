//! 独立世界 /1、/2 存档隔离及有效摘要下的物理状态检查。
use super::super::sim;
use super::*;

// 基线 edf8b8b 的 /1 规则前缀和三个源文件 Git 原字节的 SHA-256；并非设备构建回执。
const OLD_RULES: &str = "sha256:479c2742a9366afd2cbbdfe86562d2b98299ff2533033945096ef215ed1efb7d";
const LOCAL: &str = "compatibility";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("gg-world-compat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn old_slots(root: &Path, spec: &Spec) -> Vec<(PathBuf, Vec<u8>)> {
    let world = spec.hash();
    let schema = data::digest(b"gg-world-save/1:tick-pos-heading-collected-completed");
    let key =
        data::digest(format!("{LOCAL}:{world}:{OLD_RULES}:{schema}").as_bytes())[7..].to_owned();
    (1..=2)
        .map(|generation| {
            let mut state = State::default();
            state.tick = generation;
            state.pos = [generation as f32 * 0.1, 0.0];
            let mut save = Save {
                generation,
                world: world.clone(),
                rules: OLD_RULES.into(),
                schema: schema.clone(),
                state,
                hash: String::new(),
            };
            save.hash = save.seal().unwrap();
            let bytes = serde_json::to_vec(&save).unwrap();
            let path = root.join(format!("{}-{}.json", key, generation % 2));
            std::fs::write(&path, &bytes).unwrap();
            (path, bytes)
        })
        .collect()
}

fn assert_unchanged(files: &[(PathBuf, Vec<u8>)]) {
    for (path, original) in files {
        assert_eq!(&std::fs::read(path).unwrap(), original);
    }
}

fn tamper(slot: &Slot, generation: u64, change: impl FnOnce(&mut Save)) -> Vec<u8> {
    let path = slot.path(generation);
    let mut save: Save = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut save);
    // 重新密封以证明拒绝来自规则或状态校验，而不是单纯摘要错误。
    save.hash = save.seal().unwrap();
    let bytes = serde_json::to_vec(&save).unwrap();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

#[test]
fn old_rules_slots_are_isolated_and_preserved_after_new_saves() {
    let root = Temp::new();
    let spec = data::fixture();
    let old = old_slots(&root.0, &spec);
    let (mut slot, mut game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
    assert_ne!(slot.rules, OLD_RULES);
    assert_eq!(slot.generation, 0);
    assert_eq!(game.state, State::default());
    assert_unchanged(&old);
    game.step([1.0, 0.0]);
    slot.save(&game).unwrap();
    game.step([1.0, 0.0]);
    slot.save(&game).unwrap();
    assert_eq!(
        Slot::open(&root.0, LOCAL, spec).unwrap().1.state,
        game.state
    );
    assert_unchanged(&old);
    assert!(
        old.iter()
            .all(|(path, _)| *path != slot.path(1) && *path != slot.path(2))
    );
}

#[test]
fn wrong_rule_under_current_key_is_rejected_even_with_valid_seal() {
    let root = Temp::new();
    let spec = data::fixture();
    let old = old_slots(&root.0, &spec);
    let (mut slot, mut game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
    game.step([1.0, 0.0]);
    slot.save(&game).unwrap();
    let altered = tamper(&slot, 1, |save| save.rules = OLD_RULES.into());
    assert!(matches!(
        Slot::open(&root.0, LOCAL, spec),
        Err("WORLD_SAVE_INVALID")
    ));
    assert_eq!(std::fs::read(slot.path(1)).unwrap(), altered);
    assert_unchanged(&old);
}

#[test]
fn authenticated_state_inside_obstacle_or_beyond_edge_is_rejected() {
    let spec = data::fixture();
    // 障碍取真实生成结果，不假定某个固定随机格存在障碍。
    let (x, z) = (-30..=30)
        .flat_map(|x| (-30..=30).map(move |z| (x, z)))
        .find(|&(x, z)| sim::obstacle(&spec, x, z))
        .expect("夹具应包含障碍");
    for position in [[x as f32, z as f32], [spec.radius as f32 - 0.1, 1.0]] {
        let root = Temp::new();
        let (mut slot, game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
        assert!(
            Sim::new(
                spec.clone(),
                State {
                    pos: position,
                    ..State::default()
                }
            )
            .is_err()
        );
        slot.save(&game).unwrap();
        let altered = tamper(&slot, 1, |save| save.state.pos = position);
        let loaded: Save = serde_json::from_slice(&altered).unwrap();
        assert_eq!(loaded.hash, loaded.seal().unwrap());
        assert!(matches!(
            Slot::open(&root.0, LOCAL, spec.clone()),
            Err("WORLD_SAVE_INVALID")
        ));
        assert_eq!(std::fs::read(slot.path(1)).unwrap(), altered);
    }
}

#[test]
fn invalid_newest_v2_falls_back_to_older_v2_without_reading_v1() {
    let root = Temp::new();
    let spec = data::fixture();
    let old = old_slots(&root.0, &spec);
    let (mut slot, mut game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
    game.step([1.0, 0.0]);
    let prior = game.state.clone();
    slot.save(&game).unwrap();
    game.step([1.0, 0.0]);
    slot.save(&game).unwrap();
    tamper(&slot, 2, |save| {
        save.state.pos = [spec.radius as f32 - 0.1, 1.0]
    });
    let (restored_slot, restored) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
    assert_eq!(restored_slot.generation, 1);
    assert_eq!(restored.state, prior);
    assert_unchanged(&old);
    // 两个 /2 槽均损坏时，即使 /1 完好也不能静默回退到旧规则。
    std::fs::write(slot.path(1), b"damaged").unwrap();
    assert!(matches!(
        Slot::open(&root.0, LOCAL, spec),
        Err("WORLD_SAVE_INVALID")
    ));
    assert_unchanged(&old);
}

#[test]
fn resealed_wrong_generation_parity_does_not_reset_or_load() {
    let root = Temp::new();
    let spec = data::fixture();
    let (mut slot, mut game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
    game.step([1.0, 0.0]);
    slot.save(&game).unwrap();
    // 偶数代写进奇数槽，内容与摘要本身仍完整。
    let altered = tamper(&slot, 1, |save| save.generation = 2);
    let parsed: Save = serde_json::from_slice(&altered).unwrap();
    assert_eq!(parsed.generation, 2);
    assert_eq!(parsed.hash, parsed.seal().unwrap());
    assert!(matches!(
        Slot::open(&root.0, LOCAL, spec),
        Err("WORLD_SAVE_INVALID")
    ));
    assert_eq!(std::fs::read(slot.path(1)).unwrap(), altered);
}

#[test]
fn resealed_inconsistent_completion_and_out_of_range_goal_are_rejected() {
    let spec = data::fixture();
    for case in 0..3 {
        let root = Temp::new();
        let (mut slot, game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
        let goal_count = game.goals.len();
        assert!(goal_count > 0);
        slot.save(&game).unwrap();
        let altered = tamper(&slot, 1, |save| match case {
            // 未收齐却宣称完成；全部收齐却未完成；序号越过目标末尾。
            0 => save.state.completed = true,
            1 => {
                save.state.collected = (0..goal_count).collect();
                save.state.completed = false;
            }
            _ => {
                save.state.collected.insert(goal_count);
            }
        });
        let parsed: Save = serde_json::from_slice(&altered).unwrap();
        assert_eq!(parsed.hash, parsed.seal().unwrap());
        assert!(
            matches!(
                Slot::open(&root.0, LOCAL, spec.clone()),
                Err("WORLD_SAVE_INVALID")
            ),
            "case={case}"
        );
        assert_eq!(std::fs::read(slot.path(1)).unwrap(), altered);
    }
}

#[test]
fn duplicate_collected_indices_in_raw_json_must_be_rejected() {
    let root = Temp::new();
    let spec = data::fixture();
    let (mut slot, game) = Slot::open(&root.0, LOCAL, spec.clone()).unwrap();
    slot.save(&game).unwrap();
    // 先对合法的单个序号封印，再仅修改 JSON 数组，证明原始数据含重复项。
    let canonical = tamper(&slot, 1, |save| {
        save.state.collected.insert(0);
    });
    let text = String::from_utf8(canonical).unwrap();
    let needle = "\"collected\":[0]";
    assert_eq!(text.matches(needle).count(), 1);
    let duplicated = text.replacen(needle, "\"collected\":[0,0]", 1);
    assert!(duplicated.contains("\"collected\":[0,0]"));
    // 单独证明集合反序列化会去重；不要求生产 Save 必须接受重复项。
    let value: serde_json::Value = serde_json::from_str(&duplicated).unwrap();
    assert_eq!(value["state"]["collected"], serde_json::json!([0, 0]));
    let set: std::collections::BTreeSet<usize> =
        serde_json::from_value(value["state"]["collected"].clone()).unwrap();
    let original: Save = serde_json::from_str(&text).unwrap();
    assert_eq!(set, original.state.collected);
    assert_eq!(original.hash, original.seal().unwrap());
    std::fs::write(slot.path(1), duplicated.as_bytes()).unwrap();
    assert!(matches!(
        Slot::open(&root.0, LOCAL, spec),
        Err("WORLD_SAVE_INVALID")
    ));
    assert_eq!(std::fs::read(slot.path(1)).unwrap(), duplicated.as_bytes());
}
