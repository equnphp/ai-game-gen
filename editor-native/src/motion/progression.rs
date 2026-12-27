//! 单区养成规则和发布帧。静态目录只绑定一次，候选步首次改写时才复制背包与地面记录。
use super::*;
use crate::motion_snapshot::{
    GearSlot, GrowthTable, ItemDef, ItemKind, StatBonus,
    item_catalog::catalog,
    stack_slots::{free_capacity, slots_used},
};
use std::collections::VecDeque;

#[path = "inventory.rs"]
mod inventory;
#[path = "loot.rs"]
mod loot;
pub(super) use loot::Credit;

const BAD_SETUP: &str = "RPG_SETUP_INVALID";
const BROKEN: &str = "RPG_STATE_INVALID";
const MAX_SLOTS: u16 = 128;
const MAX_DROPS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemGrant {
    pub item: Uuid,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GearRule {
    pub min_level: u16,
    /// 武器在原技能上的额外距离和体力减免。
    pub reach_mm: u32,
    pub stamina_discount: u32,
}

#[derive(Clone, Debug)]
pub struct CharacterKit {
    pub actor: Uuid,
    pub capacity: u16,
    pub growth: GrowthTable,
    pub xp: u64,
    pub inventory: Vec<ItemGrant>,
    pub equipment: Vec<Uuid>,
}
#[derive(Clone, Debug)]
pub struct DefeatReward {
    pub victim: Uuid,
    pub xp: u64,
    pub loot: Vec<ItemGrant>,
}
#[derive(Clone, Debug)]
pub struct ProgressionSetup {
    pub items: Vec<ItemDef>,
    pub characters: Vec<CharacterKit>,
    pub rewards: Vec<DefeatReward>,
    pub pickup_mm: u32,
    pub gear_rules: BTreeMap<Uuid, GearRule>,
    pub remedy_cooldown: u32,
}

/// 第零步为初始装配。死亡事件序号 0 结算经验，1 起逐行掉落；主动操作保留最大序号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReceiptId {
    pub run: Uuid,
    pub tick: u64,
    pub source: Uuid,
    pub ordinal: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StackId {
    pub receipt: ReceiptId,
    pub part: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemStack {
    pub id: StackId,
    pub item: Uuid,
    pub count: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundDrop {
    pub position: Point,
    pub grant: ItemGrant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventoryOrder {
    Equip(StackId),
    Unequip(GearSlot),
    Use(StackId),
    Pickup(ReceiptId),
    Discard { stack: StackId, count: u32 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemError {
    Full,
    NoEffect,
    Cooldown,
    LevelRequired,
    KeyProtected,
    Missing,
    WrongKind,
    Insufficient,
    OutOfReach,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InventoryReceipt {
    pub id: ReceiptId,
    pub order: InventoryOrder,
    pub amount: ItemGrant,
    pub replaced: Option<StackId>,
    pub healed: u32,
    pub recovered: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefeatReceipt {
    pub id: ReceiptId,
    pub position: Point,
    pub killer: Uuid,
    pub serial: u64,
    pub damage: u32,
    pub xp_granted: u64,
    pub drops: u16,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterState {
    pub slots: Vec<Option<ItemStack>>,
    pub equipped: BTreeMap<GearSlot, ItemStack>,
    pub level: u16,
    pub xp: u64,
    /// 攻防为额外加值，生命和体力为含基础值的上限。
    pub derived: StatBonus,
    pub remedy_ready_at: u64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgressFrame {
    pub characters: BTreeMap<Uuid, CharacterState>,
    pub ground: BTreeMap<ReceiptId, GroundDrop>,
    pub settlements: BTreeMap<Uuid, DefeatReceipt>,
    /// 便利回看最近的成功操作，完整逐步回执由帧事件给出。
    pub ledger: VecDeque<InventoryReceipt>,
}

pub(super) struct Rules {
    items: BTreeMap<Uuid, ItemDef>,
    growth: BTreeMap<Uuid, GrowthTable>,
    rewards: BTreeMap<Uuid, DefeatReward>,
    gear: BTreeMap<Uuid, GearRule>,
    pickup_mm: u32,
    remedy_cooldown: u32,
}

impl CombatSession {
    pub fn start_with_progression(
        map: &StaticMap,
        zone: &str,
        members: Vec<Combatant>,
        table: Vec<MeleeSkill>,
        passage: Option<NarrowPassage>,
        setup: ProgressionSetup,
    ) -> Result<Self> {
        let mut game = Self::bind(map, zone, members, table, passage)?;
        if setup.characters.is_empty()
            || setup.characters.len() > game.roster.len()
            || setup.rewards.len() > game.roster.len()
            || !(1..=128_000).contains(&setup.pickup_mm)
            || setup.remedy_cooldown > 3600
            || setup.gear_rules.len() > setup.items.len()
        {
            return Err(BAD_SETUP);
        }
        let mut rules = Rules {
            items: catalog(setup.items)?,
            growth: BTreeMap::new(),
            rewards: BTreeMap::new(),
            gear: setup.gear_rules,
            pickup_mm: setup.pickup_mm,
            remedy_cooldown: setup.remedy_cooldown,
        };
        for (key, r) in &rules.gear {
            let Some(ItemKind::Gear { slot, .. }) = rules.items.get(key).map(|i| i.kind) else {
                return Err(BAD_SETUP);
            };
            if !(1..=100).contains(&r.min_level)
                || r.reach_mm > 128_000
                || r.stamina_discount > 1_000_000
                || (slot != GearSlot::Weapon && (r.reach_mm != 0 || r.stamina_discount != 0))
            {
                return Err(BAD_SETUP);
            }
        }
        let mut state = ProgressFrame::default();
        for kit in setup.characters {
            let id = kit.actor;
            let base = game.roster.get(&id).ok_or(BAD_SETUP)?.stats;
            let c = rules.create_character(game.crowd.run, base, kit)?;
            game.frame.fighters.insert(
                id,
                FighterFrame::new(CombatStats {
                    max_hp: c.derived.max_hp,
                    max_stamina: c.derived.max_stamina,
                    ..base
                }),
            );
            state.characters.insert(id, c);
        }
        let mut drops = 0;
        for reward in setup.rewards {
            if !game.roster.contains_key(&reward.victim) || reward.loot.len() > 32 {
                return Err(BAD_SETUP);
            }
            drops += reward.loot.len();
            // 每行独立整收，必须至少有一个主动角色在空包时能接下它。
            let largest = state
                .characters
                .iter()
                .filter(|(id, _)| game.roster[*id].automatic.is_none() && **id != reward.victim)
                .map(|(_, c)| c.slots.len() as u32)
                .max()
                .unwrap_or(0);
            for g in &reward.loot {
                let limit = rules.items.get(&g.item).ok_or(BAD_SETUP)?.stack_limit;
                if slots_used([(g.count, limit)]).ok_or(BAD_SETUP)? > largest {
                    return Err(BAD_SETUP);
                }
            }
            if drops > MAX_DROPS || rules.rewards.insert(reward.victim, reward).is_some() {
                return Err(BAD_SETUP);
            }
        }
        game.frame.progression = Some(Arc::new(state));
        game.rules = Some(rules);
        game.validate_initial_guards()?;
        Ok(game)
    }
}

impl Rules {
    fn create_character(
        &mut self,
        run: Uuid,
        base: CombatStats,
        kit: CharacterKit,
    ) -> Result<CharacterState> {
        let id = kit.actor;
        if !(1..=MAX_SLOTS).contains(&kit.capacity)
            || kit.inventory.len() > 256
            || kit.equipment.len() > 3
            || kit.xp > kit.growth.max_xp()
            || self.growth.contains_key(&id)
        {
            return Err(BAD_SETUP);
        }
        let mut c = CharacterState {
            slots: vec![None; usize::from(kit.capacity)],
            equipped: BTreeMap::new(),
            xp: kit.xp,
            level: kit.growth.level_at(kit.xp).0,
            derived: StatBonus::default(),
            remedy_ready_at: 0,
        };
        self.growth.insert(id, kit.growth);
        let origin = |n: usize| ReceiptId {
            run,
            tick: 0,
            source: id,
            ordinal: n as u16,
        };
        for (index, item) in kit.equipment.into_iter().enumerate() {
            let Some(ItemKind::Gear { slot, .. }) = self.items.get(&item).map(|i| i.kind) else {
                return Err(BAD_SETUP);
            };
            let stack = ItemStack {
                id: StackId {
                    receipt: origin(index),
                    part: 0,
                },
                item,
                count: 1,
            };
            if self.locked(item, c.level) || c.equipped.insert(slot, stack).is_some() {
                return Err(BAD_SETUP);
            }
        }
        for (index, g) in kit.inventory.into_iter().enumerate() {
            let limit = self.items.get(&g.item).ok_or(BAD_SETUP)?.stack_limit;
            if g.count == 0 || !c.receive(origin(3 + index), g, limit)? {
                return Err(BAD_SETUP);
            }
        }
        self.refresh(id, base, &mut c)?;
        Ok(c)
    }

    fn locked(&self, item: Uuid, level: u16) -> bool {
        self.gear
            .get(&item)
            .is_some_and(|rule| level < rule.min_level)
    }

    fn refresh(&self, id: Uuid, base: CombatStats, c: &mut CharacterState) -> Result<()> {
        let (level, bonus) = self.growth[&id].level_at(c.xp);
        let mut stats = StatBonus {
            max_hp: base.max_hp,
            max_stamina: base.max_stamina,
            ..Default::default()
        }
        .checked_add(bonus)
        .ok_or(BROKEN)?;
        for gear in c.equipped.values() {
            let ItemKind::Gear { bonus, .. } = self.items[&gear.item].kind else {
                return Err(BROKEN);
            };
            stats = stats.checked_add(bonus).ok_or(BROKEN)?;
        }
        c.level = level;
        c.derived = StatBonus {
            attack: stats.attack.min(1_000_000),
            defense: stats.defense.min(1_000_000),
            max_hp: stats.max_hp.min(1_000_000),
            max_stamina: stats.max_stamina.min(1_000_000),
        };
        Ok(())
    }
}

impl Turn {
    pub(super) fn stats(&self, game: &CombatSession, id: Uuid) -> StatBonus {
        let base = game.roster[&id].stats;
        self.progression
            .as_ref()
            .and_then(|p| p.characters.get(&id))
            .map_or(
                StatBonus {
                    max_hp: base.max_hp,
                    max_stamina: base.max_stamina,
                    ..Default::default()
                },
                |c| c.derived,
            )
    }
}
impl CombatSession {
    pub(super) fn effective_skill(
        &self,
        state: Option<&ProgressFrame>,
        id: Uuid,
        mut s: MeleeSkill,
    ) -> Result<MeleeSkill> {
        if let Some(c) = state.and_then(|p| p.characters.get(&id)) {
            s.damage = s.damage.checked_add(c.derived.attack).ok_or(BROKEN)?;
            if let Some(r) = c
                .equipped
                .get(&GearSlot::Weapon)
                .and_then(|w| self.rules.as_ref()?.gear.get(&w.item))
            {
                s.reach_mm = s
                    .reach_mm
                    .checked_add(r.reach_mm)
                    .ok_or(BROKEN)?
                    .min(128_000);
                s.stamina = s.stamina.saturating_sub(r.stamina_discount);
            }
        }
        Ok(s)
    }
}
