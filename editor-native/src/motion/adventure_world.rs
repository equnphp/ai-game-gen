//! 分区独立运行、全局一次结算。未加载区仅保留敌人、掉落及结算，不运行 AI，不复制玩家。
use super::*;
use crate::motion_snapshot::{
    adventure_id as id, encounter, projection, recipe::Recipe, region_graph::RegionGraph,
};

const FORMAT_WORLD: &str = "gg-adventure-world/1";
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    active: usize,
    visited: BTreeSet<usize>,
    state: Saved,
}
struct Source {
    recipe: Recipe,
    map: StaticMap,
    graph: RegionGraph,
    domain: String,
}
fn enemy(index: usize) -> Uuid {
    id(2 + index as u8)
}
impl Source {
    fn build(&self, index: usize) -> Result<CombatSession> {
        encounter::build(
            &self.map,
            &id(20 + index as u8).to_string(),
            &self.recipe,
            index,
        )
    }
    fn count(&self) -> usize {
        self.recipe.regions.len()
    }
    // 所有奖励按同一条时间线校验。校验用的成员集合永不参与运动，避免不同区空间相互碰撞。
    fn activate(&self, record: &Checkpoint) -> Result<CombatSession> {
        let s = &record.state;
        let active = record.active;
        if active >= self.count()
            || !record.visited.contains(&active)
            || !record.visited.contains(&0)
            || record.visited.iter().copied().ne(0..record.visited.len())
            || record.visited.len() > self.count()
            || s.tick == u64::MAX
            || !valid_id(s.run)
            || s.format != FORMAT_WORLD
            || s.domain != self.domain
            || s.player != id(1)
            || s.slot != id(80)
            || s.poses.keys().any(|k| !s.fighters.contains_key(k))
        {
            return Err(INVALID_SAVE);
        }
        let mut audit = self.build(0)?;
        for index in 0..self.count() {
            let e = enemy(index);
            if index != 0 {
                let mut other = self.build(index)?;
                audit
                    .roster
                    .insert(e, other.roster.remove(&e).ok_or(INVALID_SAVE)?);
                audit
                    .spawn
                    .actors
                    .insert(e, other.spawn.actors.remove(&e).ok_or(INVALID_SAVE)?);
                audit
                    .rules
                    .as_mut()
                    .ok_or(MISMATCH)?
                    .rewards
                    .append(&mut other.rules.as_mut().ok_or(MISMATCH)?.rewards);
            }
            let f = s.fighters.get(&e).ok_or(INVALID_SAVE)?;
            if !record.visited.contains(&index)
                && (f.hp != self.recipe.enemy_hp || f.serial != 0 || s.settlements.contains_key(&e))
            {
                return Err(INVALID_SAVE);
            }
            match (f.hp, s.poses.get(&e)) {
                (0, None) => (),
                (0, Some(_)) | (_, None) => return Err(INVALID_SAVE),
                (_, Some(pos)) => {
                    let [x, y, h] = pos.map(f64::from_bits);
                    if !x.is_finite()
                        || !y.is_finite()
                        || !h.is_finite()
                        || !audit.spawn.actors[&e].body.fits([x, y])
                    {
                        return Err(INVALID_SAVE);
                    }
                }
            }
        }
        let mut p = ProgressFrame {
            characters: s.characters.clone(),
            ledger: s.ledger.clone(),
            settlements: s.settlements.clone(),
            ground: s.ground.iter().copied().collect(),
        };
        if s.fighters.keys().ne(audit.roster.keys())
            || p.ground.len() != s.ground.len()
            || p.settlements.values().any(|r| r.killer != s.player)
        {
            return Err(INVALID_SAVE);
        }
        audit.rules.as_ref().ok_or(MISMATCH)?.verify_checkpoint(
            &audit,
            &mut p,
            s.run,
            s.tick,
            &s.fighters,
        )?;
        let mut game = self.build(active)?;
        let mut local = s.clone();
        local.poses.retain(|k, _| game.roster.contains_key(k));
        local.fighters.retain(|k, _| game.roster.contains_key(k));
        local.settlements.retain(|k, _| *k == enemy(active));
        local.ground.retain(|(r, _)| r.source == enemy(active));
        let (world, frame) = local.rebuild_local(&game, true)?;
        game.crowd.run = s.run;
        game.crowd.world = world;
        game.crowd.frame = frame.movement.clone();
        game.frame = frame;
        Ok(game)
    }
    fn start(&self) -> Result<Checkpoint> {
        let game = self.build(0)?;
        let mut state = Saved::capture(&game, id(1), id(80), 0)?;
        state.format = FORMAT_WORLD.into();
        state.domain = self.domain.clone();
        // 延迟运行其他区。这里只登记不可变的初始状态，以后回访以实际离区帧为准。
        for i in 1..self.count() {
            let init = Saved::capture(&self.build(i)?, id(1), id(80), 0)?;
            let e = enemy(i);
            state.poses.insert(e, init.poses[&e]);
            state.fighters.insert(e, init.fighters[&e].clone());
        }
        Ok(Checkpoint {
            active: 0,
            visited: [0].into(),
            state,
        })
    }
}

pub struct AdventureWorld {
    source: Source,
    committed: Checkpoint,
    game: CombatSession,
    store: Option<SlotStore>,
    pending: Option<(Checkpoint, CombatSession, Vec<u8>)>,
}
impl AdventureWorld {
    // identity 由编辑器从工程、分支、版本、规则与完整配方生成，不能由模型提供。
    pub fn open(root: Option<&Path>, identity: &str, recipe: &Recipe) -> Result<Self> {
        Self::open_on(root, identity, recipe, None)
    }
    pub fn open_on(
        root: Option<&Path>,
        identity: &str,
        recipe: &Recipe,
        terrain: Option<&projection::adventure_map::Atlas>,
    ) -> Result<Self> {
        recipe.validate()?;
        if identity.is_empty() || identity.len() > 512 {
            return Err(MISMATCH);
        }
        let domain =
            hash(&serde_json::to_string(&(FORMAT_WORLD, identity, recipe)).map_err(|_| MISMATCH)?);
        let count = recipe.regions.len();
        let domain = if let Some(a) = terrain {
            hash(&serde_json::to_string(&(&domain, a)).map_err(|_| MISMATCH)?)
        } else {
            domain
        };
        let map = projection::adventure_map::build_on(format!("sha256:{domain}"), count, terrain)?;
        let graph = RegionGraph::new(count, &(1..count).map(|i| [i - 1, i]).collect::<Vec<_>>())?;
        let source = Source {
            map,
            graph,
            recipe: recipe.clone(),
            domain,
        };
        let store = root
            .map(|r| SlotStore::open(r, &source.domain))
            .transpose()?;
        let mut records = vec![];
        let mut present = false;
        if let Some(store) = &store {
            for parity in 0..2 {
                if let Some(bytes) = store.read(parity)? {
                    present = true;
                    let Some(env) = serde_json::from_slice::<Envelope>(&bytes).ok() else {
                        continue;
                    };
                    if hash(&env.body) != env.sha256 {
                        continue;
                    }
                    let Ok(row) = serde_json::from_str::<Checkpoint>(&env.body) else {
                        continue;
                    };
                    if row.state.domain != source.domain || row.state.format != FORMAT_WORLD {
                        return Err(MISMATCH);
                    }
                    if row.state.generation > 0 && row.state.generation % 2 == parity as u64 {
                        records.push(row)
                    }
                }
            }
        }
        records.sort_by_key(|r| std::cmp::Reverse(r.state.generation));
        if let [a, b] = records.as_slice()
            && (a.state.run != b.state.run
                || a.state.generation - b.state.generation != 1
                || a.state.tick < b.state.tick)
        {
            return Err(INVALID_SAVE);
        }
        if !present {
            records.push(source.start()?)
        }
        for committed in records {
            if let Ok(mut game) = source.activate(&committed) {
                game.set_paused(present);
                return Ok(Self {
                    source,
                    committed,
                    game,
                    store,
                    pending: None,
                });
            }
        }
        Err(INVALID_SAVE)
    }
    pub fn dimensions(&self) -> [usize; 2] {
        self.source.map.world_dimensions()
    }
    pub fn blocked(&self, x: usize, y: usize) -> bool {
        self.source.map.world_wall(self.active(), x, y)
    }
    pub fn right_exit(&self) -> f64 {
        self.dimensions()[0] as f64 * 1000. - 1500.
    }
    pub fn active(&self) -> usize {
        self.committed.active
    }
    pub fn generation(&self) -> u64 {
        self.committed.state.generation
    }
    pub fn cleared(&self) -> usize {
        self.committed
            .state
            .settlements
            .keys()
            .filter(|k| **k != enemy(self.active()))
            .count()
            + self
                .frame()
                .progression
                .as_ref()
                .map_or(0, |p| p.settlements.len())
    }
    pub fn frame(&self) -> &CombatFrame {
        self.game.frame()
    }
    // 只读当前装配的技能时间表，不拷贝或改写战斗状态。
    pub(crate) fn strike_timing(&self, skill: Uuid) -> (u64, u64, u64) {
        let rule = &self.game.skills[&skill];
        (rule.windup.into(), rule.active.into(), rule.recovery.into())
    }
    pub fn pause(&mut self, pause: bool) {
        self.game.set_paused(pause)
    }
    pub fn step(&mut self, commands: &[CombatCommand]) -> Result<&CombatFrame> {
        if self.pending.is_some() {
            return Err("ADVENTURE_SAVE_PENDING");
        }
        self.game.step(self.game.token(), commands)
    }
    pub fn neighbors(&self) -> &[usize] {
        self.source.graph.neighbors(self.active())
    }
    // 目录同步或回读未确认时不允许继续推进时间，也不能重发跨区指令。
    fn reconcile(&mut self) -> Result<()> {
        let Some((record, _, bytes)) = &self.pending else {
            return Ok(());
        };
        let store = self.store.as_ref().ok_or(INVALID_SAVE)?;
        let parity = (record.state.generation % 2) as usize;
        if store.read(parity)?.as_ref() != Some(bytes) {
            self.pending = None;
            return Err("ADVENTURE_SAVE_STORAGE");
        }
        store.sync_directory()?;
        let (row, game, _) = self.pending.take().ok_or(INVALID_SAVE)?;
        // 原地存档不重建正在运行的控制器，避免按下保存打断寻路。读档则停止旧输入。
        if self.active() != row.active {
            self.game = game;
        }
        self.committed = row;
        Ok(())
    }
    pub fn checkpoint(&mut self, to: Option<usize>) -> Result<()> {
        if self.pending.is_some() {
            return self.reconcile();
        }
        let from = self.active();
        let old = &self.committed.state;
        let mut state = Saved::capture(
            &self.game,
            id(1),
            id(80),
            old.generation.checked_add(1).ok_or(LIMIT_REACHED)?,
        )?;
        state.format = FORMAT_WORLD.into();
        state.domain = old.domain.clone();
        for (&k, f) in &old.fighters {
            if k == id(1) || k == enemy(from) {
                continue;
            }
            state.fighters.insert(k, f.clone());
            if let Some(p) = old.poses.get(&k) {
                state.poses.insert(k, *p);
            }
            if let Some(r) = old.settlements.get(&k) {
                state.settlements.insert(k, r.clone());
            }
        }
        state.ground.extend(
            old.ground
                .iter()
                .filter(|(key, _)| key.source != enemy(from))
                .copied(),
        );
        let mut visited = self.committed.visited.clone();
        if let Some(dest) = to {
            if self
                .source
                .graph
                .path(from, dest)
                .is_none_or(|route| route.len() != 2)
            {
                return Err("ADVENTURE_NOT_ADJACENT");
            }
            let right = dest > from;
            let [x, y, _] = state.poses[&id(1)].map(f64::from_bits);
            if (x - if right { self.right_exit() } else { 1500. }).hypot(y - 4500.) > 700. {
                return Err("ADVENTURE_AT_EXIT_REQUIRED");
            }
            let at = if right {
                [2500., 4500., std::f64::consts::FRAC_PI_2]
            } else {
                [
                    self.right_exit() - 1000.,
                    4500.,
                    -std::f64::consts::FRAC_PI_2,
                ]
            };
            state.poses.insert(id(1), at.map(f64::to_bits));
            visited.insert(dest);
        }
        let record = Checkpoint {
            active: to.unwrap_or(from),
            visited,
            state,
        };
        let body = serde_json::to_string(&record).map_err(|_| INVALID_SAVE)?;
        let decoded: Checkpoint = serde_json::from_str(&body).map_err(|_| INVALID_SAVE)?;
        let next = self.source.activate(&decoded)?;
        if let Some(store) = &self.store {
            let bytes = serde_json::to_vec(&Envelope {
                sha256: hash(&body),
                body,
            })
            .map_err(|_| INVALID_SAVE)?;
            let parity = (decoded.state.generation % 2) as usize;
            self.pending = Some((decoded, next, bytes));
            let bytes = &self.pending.as_ref().ok_or(INVALID_SAVE)?.2;
            if store.replace(parity, bytes).is_err() && store.read(parity)?.as_ref() != Some(bytes)
            {
                self.pending = None;
                return Err("ADVENTURE_SAVE_STORAGE");
            }
            self.reconcile()
        } else {
            if self.active() != decoded.active {
                self.game = next;
            }
            self.committed = decoded;
            Ok(())
        }
    }
}
