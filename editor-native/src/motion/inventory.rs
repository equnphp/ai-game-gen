//! 先核清背包的净容量和目标实例，再提交本次物品操作。普通拒绝不改变背包或地面记录。
use super::*;

impl CharacterState {
    fn locate(&self, id: StackId) -> Option<(usize, ItemStack)> {
        self.slots
            .iter()
            .enumerate()
            .find_map(|(i, s)| s.filter(|s| s.id == id).map(|stack| (i, stack)))
    }

    fn take(&mut self, index: usize, count: u32) -> Result<()> {
        let stack = self.slots[index].ok_or(BROKEN)?;
        let remaining = stack.count.checked_sub(count).ok_or(BROKEN)?;
        self.slots[index] = (remaining != 0).then_some(ItemStack {
            count: remaining,
            ..stack
        });
        Ok(())
    }

    pub(super) fn receive(&mut self, origin: ReceiptId, g: ItemGrant, limit: u32) -> Result<bool> {
        // 可指定任意一堆消耗，因此可能同时有多个半满格。逐格算余量，不重排旧实例。
        let used = self.slots.iter().flatten().count() as u32;
        let space = free_capacity(self.slots.len() as u32, used, 0, limit).ok_or(BROKEN)?;
        let available = self
            .slots
            .iter()
            .flatten()
            .filter(|s| s.item == g.item)
            .try_fold(space, |n, s| n.checked_add(limit.checked_sub(s.count)?))
            .ok_or(BROKEN)?;
        if g.count > available {
            return Ok(false);
        }
        let mut left = g.count;
        for stack in self.slots.iter_mut().flatten().filter(|s| s.item == g.item) {
            let added = left.min(limit - stack.count);
            stack.count += added;
            left -= added;
            if left == 0 {
                return Ok(true);
            }
        }
        for (part, slot) in self.slots.iter_mut().filter(|s| s.is_none()).enumerate() {
            let count = left.min(limit);
            *slot = Some(ItemStack {
                id: StackId {
                    receipt: origin,
                    part: part as u16,
                },
                item: g.item,
                count,
            });
            left -= count;
            if left == 0 {
                return Ok(true);
            }
        }
        Err(BROKEN)
    }
}

impl InventoryOrder {
    pub(in super::super) fn check(self, game: &CombatSession, actor: Uuid) -> Result<()> {
        if !game
            .frame
            .progression
            .as_ref()
            .is_some_and(|p| p.characters.contains_key(&actor))
        {
            return Err(BAD_ORDER);
        }
        let run = game.crowd.run;
        let valid = match self {
            Self::Pickup(r) => r.run == run,
            Self::Discard { stack, count } => stack.receipt.run == run && count != 0,
            Self::Equip(s) | Self::Use(s) => s.receipt.run == run,
            Self::Unequip(_) => true,
        };
        if !valid {
            return Err(BAD_ORDER);
        }
        Ok(())
    }
}

impl Turn {
    pub(in super::super) fn item_order(
        &mut self,
        game: &CombatSession,
        id: Uuid,
        order: InventoryOrder,
    ) -> Result<Option<ItemError>> {
        let rules = game.rules.as_ref().ok_or(BROKEN)?;
        let state = self.progression.as_ref().ok_or(BROKEN)?;
        let mut c = state.characters.get(&id).ok_or(BROKEN)?.clone();
        let mut f = self.fighters[&id].clone();
        let mut replaced = None;
        let mut healed = 0;
        let mut recovered = 0;
        let amount = match order {
            InventoryOrder::Pickup(key) => {
                let Some(drop) = state.ground.get(&key) else {
                    return Ok(Some(ItemError::Missing));
                };
                let actor = &self.world.actors[&id];
                if key.tick >= self.tick
                    || !game.crowd.sight.can_approach(
                        actor.body.position(),
                        drop.position,
                        rules.pickup_mm,
                    )
                    || !actor.body.attack_clear(drop.position)
                {
                    return Ok(Some(ItemError::OutOfReach));
                }
                if !c.receive(key, drop.grant, rules.items[&drop.grant.item].stack_limit)? {
                    return Ok(Some(ItemError::Full));
                }
                drop.grant
            }
            InventoryOrder::Equip(key) => {
                let Some((index, gear)) = c.locate(key) else {
                    return Ok(Some(ItemError::Missing));
                };
                let ItemKind::Gear { slot, .. } = rules.items[&gear.item].kind else {
                    return Ok(Some(ItemError::WrongKind));
                };
                if rules.locked(gear.item, c.level) {
                    return Ok(Some(ItemError::LevelRequired));
                }
                // 装备独占一格。取出后旧装按最小空格归还，满包也能原子交换。
                c.slots[index] = None;
                if let Some(old) = c.equipped.insert(slot, gear) {
                    let free = c.slots.iter_mut().find(|s| s.is_none()).ok_or(BROKEN)?;
                    replaced = Some(old.id);
                    *free = Some(old);
                }
                ItemGrant {
                    item: gear.item,
                    count: 1,
                }
            }
            InventoryOrder::Unequip(slot) => {
                let Some(gear) = c.equipped.remove(&slot) else {
                    return Ok(Some(ItemError::Missing));
                };
                let Some(free) = c.slots.iter_mut().find(|s| s.is_none()) else {
                    return Ok(Some(ItemError::Full));
                };
                *free = Some(gear);
                ItemGrant {
                    item: gear.item,
                    count: 1,
                }
            }
            InventoryOrder::Use(key) => {
                let Some((index, stack)) = c.locate(key) else {
                    return Ok(Some(ItemError::Missing));
                };
                let ItemKind::Remedy { hp, stamina } = rules.items[&stack.item].kind else {
                    return Ok(Some(ItemError::WrongKind));
                };
                if self.tick < c.remedy_ready_at {
                    return Ok(Some(ItemError::Cooldown));
                }
                healed = hp.min(c.derived.max_hp.checked_sub(f.hp).ok_or(BROKEN)?);
                recovered =
                    stamina.min(c.derived.max_stamina.checked_sub(f.stamina).ok_or(BROKEN)?);
                if healed == 0 && recovered == 0 {
                    return Ok(Some(ItemError::NoEffect));
                }
                f.hp += healed;
                f.stamina += recovered;
                c.remedy_ready_at = self
                    .tick
                    .checked_add(u64::from(rules.remedy_cooldown))
                    .ok_or(LIMIT_REACHED)?;
                c.take(index, 1)?;
                ItemGrant {
                    item: stack.item,
                    count: 1,
                }
            }
            InventoryOrder::Discard { stack: key, count } => {
                let Some((index, stack)) = c.locate(key) else {
                    return Ok(Some(ItemError::Missing));
                };
                if rules.items[&stack.item].kind == ItemKind::Key {
                    return Ok(Some(ItemError::KeyProtected));
                }
                if count > stack.count {
                    return Ok(Some(ItemError::Insufficient));
                }
                c.take(index, count)?;
                ItemGrant {
                    item: stack.item,
                    count,
                }
            }
        };
        rules.refresh(id, game.roster[&id].stats, &mut c)?;
        // 上限下降时截断并清理恢复余数，上限增加不会补血或重置技能冷却。
        recover(&mut f.hp, &mut f.hp_rem, c.derived.max_hp, 0);
        recover(&mut f.stamina, &mut f.stamina_rem, c.derived.max_stamina, 0);
        let receipt = InventoryReceipt {
            id: ReceiptId {
                run: game.crowd.run,
                tick: self.tick,
                source: id,
                ordinal: u16::MAX,
            },
            order,
            amount,
            replaced,
            healed,
            recovered,
        };
        let state = Arc::make_mut(self.progression.as_mut().ok_or(BROKEN)?);
        if let InventoryOrder::Pickup(key) = order {
            state.ground.remove(&key).ok_or(BROKEN)?;
        }
        state.characters.insert(id, c);
        if state.ledger.len() == 64 {
            state.ledger.pop_front();
        }
        state.ledger.push_back(receipt);
        self.fighters.insert(id, f);
        self.events.push(CombatEvent::Inventory(receipt));
        self.hold(id, [0.; 2]);
        Ok(None)
    }
}
