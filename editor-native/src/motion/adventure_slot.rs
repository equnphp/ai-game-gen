//! 单区成长检查点。规则和地图由新建会话重新提供，存档不能替换运行规则或注入待执行命令。
use super::*;
use crate::motion_snapshot::slot_store::SlotStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::VecDeque, path::Path};

const INVALID_SAVE: &str = "ADVENTURE_SAVE_INVALID";
const MISMATCH: &str = "ADVENTURE_SAVE_MISMATCH";
const FORMAT: &str = "gg-adventure-checkpoint/1";

#[derive(Default)]
pub(super) struct Cursor {
    generation: u64,
    pending: Option<(u64, [u8; 32])>,
}

pub struct AdventureSlot {
    store: SlotStore,
    player: Uuid,
    slot: Uuid,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    format: String,
    domain: String,
    player: Uuid,
    slot: Uuid,
    generation: u64,
    run: Uuid,
    tick: u64,
    // 物理足点和朝向用位型编码。恢复时停止输入，自动守卫从安全点重新感知。
    poses: BTreeMap<Uuid, [u64; 3]>,
    fighters: BTreeMap<Uuid, FighterFrame>,
    characters: BTreeMap<Uuid, CharacterState>,
    ground: Vec<(ReceiptId, GroundDrop)>,
    settlements: BTreeMap<Uuid, DefeatReceipt>,
    ledger: VecDeque<InventoryReceipt>,
    learned: BTreeMap<Uuid, BTreeSet<Uuid>>,
    points: BTreeMap<Uuid, u32>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    body: String,
    sha256: String,
}

fn hash(raw: &str) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}

impl Saved {
    fn encode(&self) -> Result<Vec<u8>> {
        let body = serde_json::to_string(self).map_err(|_| INVALID_SAVE)?;
        serde_json::to_vec(&Envelope {
            sha256: hash(&body),
            body,
        })
        .map_err(|_| INVALID_SAVE)
    }
    fn read(bytes: &[u8], parity: usize) -> Option<Self> {
        let envelope: Envelope = serde_json::from_slice(bytes).ok()?;
        if hash(&envelope.body) != envelope.sha256 {
            return None;
        }
        let row: Saved = serde_json::from_str(&envelope.body).ok()?;
        (row.generation > 0 && row.generation as usize % 2 == parity && valid_id(row.run))
            .then_some(row)
    }
}
impl AdventureSlot {
    pub fn open(root: &Path, player: Uuid, slot: Uuid) -> Result<Self> {
        if !valid_id(player) || !valid_id(slot) {
            return Err(INVALID_SAVE);
        }
        let key = hash(&format!("{FORMAT}/{player}/{slot}"));
        Ok(Self {
            store: SlotStore::open(root, &key)?,
            player,
            slot,
        })
    }
    fn records(&self, game: &CombatSession) -> Result<Vec<Saved>> {
        let domain = game.domain.as_ref().ok_or(MISMATCH)?;
        let mut present = false;
        let mut list = Vec::new();
        for parity in 0..2 {
            let Some(bytes) = self.store.read(parity)? else {
                continue;
            };
            present = true;
            if let Some(row) = Saved::read(&bytes, parity) {
                if &row.domain != domain
                    || row.format != FORMAT
                    || row.player != self.player
                    || row.slot != self.slot
                {
                    return Err(MISMATCH);
                }
                list.push(row);
            }
        }
        if present && list.is_empty() {
            return Err(INVALID_SAVE);
        }
        list.sort_by_key(|r| std::cmp::Reverse(r.generation));
        if let [a, b] = list.as_slice()
            && (a.run != b.run || a.generation - b.generation != 1 || a.tick < b.tick)
        {
            return Err(INVALID_SAVE);
        }
        Ok(list)
    }

    fn latest(&self, game: &CombatSession) -> Result<Option<(Saved, World, CombatFrame)>> {
        let records = self.records(game)?;
        if records.is_empty() {
            return Ok(None);
        }
        // 结构、哈希和身份正确还不够。必须能从固定配置重建完整的物理与成长状态。
        for row in records {
            if let Ok((world, frame)) = row.rebuild(game) {
                return Ok(Some((row, world, frame)));
            }
        }
        Err(INVALID_SAVE)
    }

    fn reconcile(&self, game: &mut CombatSession) -> Result<Option<u64>> {
        let Some(cursor) = game.saves.get_mut(&(self.player, self.slot)) else {
            return Ok(None);
        };
        let Some((number, digest)) = cursor.pending else {
            return Ok(None);
        };
        let parity = (number % 2) as usize;
        if let Some(bytes) = self.store.read(parity)?
            && <[u8; 32]>::from(Sha256::digest(&bytes)) == digest
        {
            // 只有此前保留的完整字节摘要、原代数、原运行代同时相符才能补确认。
            let saved = Saved::read(&bytes, parity).ok_or(INVALID_SAVE)?;
            if saved.generation != number || saved.run != game.crowd.run {
                return Err(INVALID_SAVE);
            }
            self.store.sync_directory()?;
            cursor.generation = number;
            cursor.pending = None;
            if game.frame.movement.tick == saved.tick {
                return Ok(Some(number));
            }
        }
        Ok(None)
    }

    /// 只接收真实已提交帧。出招、弹体、在途效果、争用窄道和当前交战均禁止保存。
    pub fn save(&mut self, game: &mut CombatSession) -> Result<u64> {
        if let Some(generation) = self.reconcile(game)? {
            return Ok(generation);
        }
        let tick = game.frame.movement.tick;
        let key = (self.player, self.slot);
        let latest = self.latest(game)?.map(|(row, _, _)| row);
        let current = game.saves.get(&key).map_or(0, |c| c.generation);
        if latest.as_ref().map_or(0, |r| r.generation) != current
            || latest.is_some_and(|r| r.run != game.crowd.run || r.tick > tick)
        {
            return Err("ADVENTURE_SAVE_STALE");
        }
        let generation = current.checked_add(1).ok_or(LIMIT_REACHED)?;
        let checkpoint = Saved::capture(game, self.player, self.slot, generation)?;
        // 先用实际编码再反读校验，防止产生可写不可读的一代。
        let bytes = checkpoint.encode()?;
        let parity = (generation % 2) as usize;
        Saved::read(&bytes, parity)
            .ok_or(INVALID_SAVE)?
            .rebuild(game)?;
        let cursor = game.saves.entry(key).or_default();
        cursor.pending = Some((generation, Sha256::digest(&bytes).into()));
        self.store.replace(parity, &bytes)?;
        if self.store.read(parity)?.as_ref() != Some(&bytes) {
            return Err(INVALID_SAVE);
        }
        cursor.generation = generation;
        cursor.pending = None;
        Ok(generation)
    }

    /// 恢复只替换未开始的同配置会话。校验、物理复位和重建任一步失败时原会话不变。
    pub fn restore(&mut self, game: &mut CombatSession) -> Result<u64> {
        if game.frame.movement.tick != 0 || !game.saves.is_empty() {
            return Err("ADVENTURE_ALREADY_STARTED");
        }
        let (row, world, frame) = self.latest(game)?.ok_or("ADVENTURE_SAVE_EMPTY")?;
        game.crowd.run = row.run;
        game.crowd.handle = Uuid::new_v4();
        game.crowd.world = world;
        game.crowd.frame = frame.movement.clone();
        game.frame = frame;
        game.saves
            .entry((self.player, self.slot))
            .or_default()
            .generation = row.generation;
        game.set_paused(true);
        Ok(row.generation)
    }
}

#[path = "adventure_world.rs"]
mod adventure_world;
pub use adventure_world::AdventureWorld;

impl Saved {
    fn capture(game: &CombatSession, player: Uuid, slot: Uuid, generation: u64) -> Result<Self> {
        let f = &game.frame;
        let tick = f.movement.tick;
        let p = f.progression.as_ref().ok_or(MISMATCH)?;
        if !p.characters.contains_key(&player) || game.roster[&player].automatic.is_some() {
            return Err(MISMATCH);
        }
        if f.fighters[&player].hp == 0 {
            return Err("ADVENTURE_PLAYER_DEAD");
        }
        if !f.adventure.projectiles.is_empty() {
            return Err("ADVENTURE_PROJECTILE_PENDING");
        }
        if !f.adventure.effects.is_empty() {
            return Err("ADVENTURE_EFFECT_PENDING");
        }
        if f.fighters.values().any(|s| {
            s.action.is_some()
                || s.impulse.is_some()
                || s.blocking
                || s.stunned_until > tick.saturating_add(1)
        }) || !f.adventure.threat.is_empty()
            || !f.adventure.targets.is_empty()
            || f.movement
                .members
                .values()
                .any(|a| matches!(a.phase, Some(PatrolPhase::Chase | PatrolPhase::Investigate)))
        {
            return Err("ADVENTURE_IN_COMBAT");
        }
        if f.movement.permit.is_some() || f.movement.occupant.is_some() {
            return Err("ADVENTURE_PASSAGE_BUSY");
        }
        Ok(Saved {
            format: FORMAT.into(),
            domain: game.domain.clone().ok_or(MISMATCH)?,
            player: player,
            slot: slot,
            generation,
            run: game.crowd.run,
            tick,
            poses: f
                .movement
                .members
                .iter()
                .map(|(&id, a)| {
                    (
                        id,
                        [
                            a.position[0].to_bits(),
                            a.position[1].to_bits(),
                            a.heading.to_bits(),
                        ],
                    )
                })
                .collect(),
            fighters: f.fighters.clone(),
            characters: p.characters.clone(),
            ground: p.ground.iter().map(|(&id, &drop)| (id, drop)).collect(),
            settlements: p.settlements.clone(),
            ledger: p.ledger.clone(),
            learned: f.adventure.learned.clone(),
            points: f.adventure.points.clone(),
        })
    }
    fn rebuild(&self, game: &CombatSession) -> Result<(World, CombatFrame)> {
        self.rebuild_local(game, false)
    }
    // 分区加载前已把所有区域的结算、物品和属性在同一账本上校验，不能再次按单区起点计算总经验。
    fn rebuild_local(
        &self,
        game: &CombatSession,
        world_verified: bool,
    ) -> Result<(World, CombatFrame)> {
        if self.tick == u64::MAX
            || self.fighters.keys().ne(game.roster.keys())
            || self.learned.keys().ne(game.abilities.trees.keys())
            || self.points.keys().ne(self.learned.keys())
            || !self.fighters.get(&self.player).is_some_and(|f| f.hp > 0)
            || !self.characters.contains_key(&self.player)
            || game.roster[&self.player].automatic.is_some()
        {
            return Err(INVALID_SAVE);
        }
        let mut state = ProgressFrame {
            characters: self.characters.clone(),
            ground: self.ground.iter().copied().collect(),
            settlements: self.settlements.clone(),
            ledger: self.ledger.clone(),
        };
        if state.ground.len() != self.ground.len() {
            return Err(INVALID_SAVE);
        }
        if !world_verified {
            game.rules.as_ref().ok_or(MISMATCH)?.verify_checkpoint(
                game,
                &mut state,
                self.run,
                self.tick,
                &self.fighters,
            )?;
        }
        for (&id, tree) in &game.abilities.trees {
            if tree.points(state.characters[&id].level, &self.learned[&id])? != self.points[&id] {
                return Err(INVALID_SAVE);
            }
        }
        let mut world = game.spawn.clone();
        world.actors.retain(|id, _| self.fighters[id].hp > 0);
        if world.actors.keys().ne(self.poses.keys()) {
            return Err(INVALID_SAVE);
        }
        let mut placed = Vec::new();
        for (&id, a) in &mut world.actors {
            let [x, z, h] = self.poses[&id].map(f64::from_bits);
            let p = [x, z];
            if !h.is_finite()
                || placed
                    .iter()
                    .any(|&(q, r)| conflicts(p, p, a.radius, q, q, r))
            {
                return Err(INVALID_SAVE);
            }
            a.body
                .restore_foot(p, self.tick)
                .map_err(|_| INVALID_SAVE)?;
            a.heading = h;
            placed.push((p, a.radius));
            if let CrowdBehavior::Guard { patrol, target } = &mut a.behavior {
                patrol.end_chase();
                if target.is_some_and(|other| self.fighters[&other].hp == 0) {
                    *target = None
                }
            } else {
                a.behavior = CrowdBehavior::Idle
            }
        }
        let movement = world.snapshot(self.tick, game.crowd.passage.as_ref())?;
        if movement.occupant.is_some() {
            return Err(INVALID_SAVE);
        }
        let adventure = AdventureFrame {
            learned: self.learned.clone(),
            points: self.points.clone(),
            ..Default::default()
        };
        Ok((
            world,
            CombatFrame {
                movement,
                adventure,
                fighters: self.fighters.clone(),
                events: vec![],
                progression: Some(Arc::new(state)),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_snapshot::{
        ability_save_tests::{campaign, open, victory},
        combat_fixture::{id, step},
        resume_tests::TempRoot,
    };

    #[test]
    #[ignore = "需同次 Core 快照"]
    fn lost_ack_recovers_only_the_exact_staged_generation() {
        let root = TempRoot::new();
        let mut slot = open(&root);
        let mut game = victory(&mut slot);
        let key = (slot.player, slot.slot);
        let bytes = slot.store.read(1).unwrap().unwrap();
        // 在真实写入后模拟仅丢失确认。错误摘要不能认领另一写者的结果。
        game.saves.insert(
            key,
            Cursor {
                generation: 0,
                pending: Some((1, [0; 32])),
            },
        );
        assert_eq!(slot.save(&mut game), Err("ADVENTURE_SAVE_STALE"));
        game.saves.insert(
            key,
            Cursor {
                generation: 0,
                pending: Some((1, Sha256::digest(&bytes).into())),
            },
        );
        assert_eq!(slot.save(&mut game), Ok(1));
        assert!(slot.store.read(0).unwrap().is_none());
        step(&mut game, &[]);
        assert_eq!(slot.save(&mut game), Ok(2));
    }

    #[test]
    #[ignore = "需同次 Core 快照"]
    fn sealed_but_invalid_progress_falls_back_and_can_be_replaced() {
        let root = TempRoot::new();
        let mut slot = open(&root);
        let mut game = victory(&mut slot);
        step(&mut game, &[]);
        assert_eq!(slot.save(&mut game), Ok(2));
        let raw = slot.store.read(0).unwrap().unwrap();
        for n in 0..4 {
            let mut altered = Saved::read(&raw, 0).unwrap();
            match n {
                0 => {
                    altered.points.insert(id(1), 500);
                }
                1 => {
                    altered.characters.get_mut(&id(1)).unwrap().xp = 0;
                }
                2 => {
                    altered.poses.get_mut(&id(1)).unwrap()[0] = f64::NAN.to_bits();
                }
                _ => altered.ground.push(altered.ground[0]),
            }
            slot.store.replace(0, &altered.encode().unwrap()).unwrap();
            let mut fresh = campaign(250);
            assert_eq!(slot.restore(&mut fresh), Ok(1));
            assert_eq!(fresh.frame().adventure.points[&id(1)], 1);
            if n == 3 {
                assert_eq!(slot.save(&mut fresh), Ok(2))
            }
        }
    }
}
