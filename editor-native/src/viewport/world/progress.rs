//! 玩家私有双槽。读取时只选择匹配该世界和规则的完整代次。重新开始同样生成新代次。
use super::{
    data::{self, BAD, Result, Spec},
    sim::{Sim, State},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    generation: u64,
    world: String,
    rules: String,
    schema: String,
    state: State,
    hash: String,
}
impl Save {
    fn seal(&self) -> Result<String> {
        serde_json::to_vec(&(
            self.generation,
            &self.world,
            &self.rules,
            &self.schema,
            &self.state,
        ))
        .map(|v| data::digest(&v))
        .map_err(|_| BAD)
    }
}
// 组包工具在实际库中复核这份规则标识，玩家开槽时也从同一段字节取摘要。
#[cfg(not(test))]
fn compiled_rules() -> String {
    const ID: &str = concat!("gg-world-explore-rules/2=", env!("GG_WORLD_RULES_DIGEST"));
    #[used]
    static BINDING: [u8; ID.len()] = *ID.as_bytes().first_chunk().unwrap();
    let bytes = &BINDING["gg-world-explore-rules/2=".len()..];
    std::str::from_utf8(bytes)
        .expect("编入的规则摘要必须为 ASCII")
        .to_owned()
}

pub struct Slot {
    root: PathBuf,
    key: String,
    generation: u64,
    rules: String,
    schema: String,
}
impl Slot {
    fn path(&self, n: u64) -> PathBuf {
        self.root.join(format!("{}-{}.json", self.key, n % 2))
    }
    pub fn open(root: &Path, id: &str, spec: Spec) -> Result<(Self, Sim)> {
        #[cfg(not(test))]
        let rules = compiled_rules();
        #[cfg(test)]
        let rules = data::digest(
            concat!(
                "gg-world-explore-rules/2",
                include_str!("sim.rs"),
                include_str!("terrain.rs"),
                include_str!("footprint.rs"),
                include_str!("contact.rs"),
                include_str!("../../navigation/grid.rs")
            )
            .as_bytes(),
        );
        let schema = data::digest(b"gg-world-save/1:tick-pos-heading-collected-completed");
        let world = spec.hash();
        let key = data::digest(format!("{id}:{world}:{rules}:{schema}").as_bytes())[7..].to_owned();
        let mut slot = Self {
            root: root.into(),
            key,
            generation: 0,
            rules,
            schema,
        };
        let mut selected = None;
        let mut present = false;
        for n in 0..2 {
            // 一个槽位损坏或超限时仍检查另一槽。两个槽都不可信时不能悄悄重置进度。
            let bytes = match data::read(&slot.path(n)) {
                Ok(Some(b)) => b,
                Ok(None) => continue,
                Err(_) => {
                    present = true;
                    continue;
                }
            };
            present = true;
            let Ok(save) = serde_json::from_slice::<Save>(&bytes) else {
                continue;
            };
            if save.world != world
                || save.generation % 2 != n
                || save.rules != slot.rules
                || save.schema != slot.schema
                || save.hash != save.seal()?
                || save.generation <= slot.generation
            {
                continue;
            }
            if let Ok(game) = Sim::new(spec.clone(), save.state) {
                selected = Some(game);
                slot.generation = save.generation;
            }
        }
        match selected {
            Some(game) => Ok((slot, game)),
            None if present => Err("WORLD_SAVE_INVALID"),
            None => Ok((slot, Sim::new(spec, State::default())?)),
        }
    }
    pub fn save(&mut self, sim: &Sim) -> Result<()> {
        let mut next = Save {
            generation: self.generation.checked_add(1).ok_or(BAD)?,
            world: sim.spec.hash(),
            rules: self.rules.clone(),
            schema: self.schema.clone(),
            state: sim.state.clone(),
            hash: String::new(),
        };
        next.hash = next.seal()?;
        data::write(
            &self.path(next.generation),
            &serde_json::to_vec(&next).map_err(|_| BAD)?,
        )?;
        self.generation = next.generation;
        Ok(())
    }
}
#[cfg(test)]
#[path = "compatibility_tests.rs"]
mod compatibility_tests;

#[test]
fn committed_progress_survives_reopen_and_damaged_newest_slot() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&root).unwrap();
    let w = data::fixture();
    let (mut s, mut g) = Slot::open(&root, "local", w.clone()).unwrap();
    assert!(g.plan(g.nearest().unwrap()));
    for _ in 0..280 {
        g.step([0.; 2]);
    }
    s.save(&g).unwrap();
    let previous = g.state.clone();
    assert_eq!(previous.collected.len(), 1);
    g.step([1., 0.]);
    s.save(&g).unwrap();
    assert_eq!(
        Slot::open(&root, "local", w.clone()).unwrap().1.state,
        g.state
    );
    assert_eq!(
        Slot::open(&root, "other", w.clone()).unwrap().1.state,
        State::default()
    );
    std::fs::write(s.path(2), b"bad").unwrap();
    assert_eq!(
        Slot::open(&root, "local", w.clone()).unwrap().1.state,
        previous
    );
    std::fs::write(s.path(1), b"bad").unwrap();
    assert!(Slot::open(&root, "local", w).is_err());
    for index in [1, 2] {
        std::fs::remove_file(s.path(index)).unwrap()
    }
    std::fs::remove_dir(root).unwrap();
}
