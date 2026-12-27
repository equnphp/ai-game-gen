//! 普通角色物品定义与运行期目录校验，不持有背包或玩家状态。
use super::growth::StatBonus;
use std::collections::BTreeMap;
use uuid::{Uuid, Variant};

const INVALID: &str = "RPG_ITEM_INVALID";

#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, serde::Serialize, serde::Deserialize,
)]
pub enum GearSlot {
    Weapon,
    Armor,
    Accessory,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub enum ItemKind {
    Gear { slot: GearSlot, bonus: StatBonus },
    Remedy { hp: u32, stamina: u32 },
    Material,
    Key,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct ItemDef {
    pub id: Uuid,
    pub stack_limit: u32,
    pub kind: ItemKind,
}

impl ItemDef {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.get_version_num() != 4
            || self.id.get_variant() != Variant::RFC4122
            || !(1..=9999).contains(&self.stack_limit)
        {
            return Err(INVALID);
        }
        match self.kind {
            ItemKind::Gear { bonus, .. } if self.stack_limit != 1 || !bonus.valid() => Err(INVALID),
            ItemKind::Key if self.stack_limit != 1 => Err(INVALID),
            ItemKind::Remedy { hp, stamina }
                if (hp == 0 && stamina == 0) || hp > 1_000_000 || stamina > 1_000_000 =>
            {
                Err(INVALID)
            }
            _ => Ok(()),
        }
    }
}

/// 目录在公开前整体校验，重复标识不能覆盖先前物品。
pub fn catalog(items: Vec<ItemDef>) -> Result<BTreeMap<Uuid, ItemDef>, &'static str> {
    if items.len() > 256 {
        return Err(INVALID);
    }
    let mut result = BTreeMap::new();
    for item in items {
        item.validate()?;
        if result.insert(item.id, item).is_some() {
            return Err(INVALID);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: usize) -> Uuid {
        Uuid::parse_str(&format!("10000000-0000-4000-8000-{n:012x}")).unwrap()
    }

    fn item(n: usize, stack_limit: u32, kind: ItemKind) -> ItemDef {
        ItemDef {
            id: id(n),
            stack_limit,
            kind,
        }
    }

    #[test]
    fn validates_uuid_and_stack_boundaries() {
        assert_eq!(item(1, 1, ItemKind::Material).validate(), Ok(()));
        assert_eq!(item(1, 9999, ItemKind::Material).validate(), Ok(()));
        assert_eq!(item(1, 0, ItemKind::Material).validate(), Err(INVALID));
        assert_eq!(item(1, 10000, ItemKind::Material).validate(), Err(INVALID));
        let mut bad = item(1, 1, ItemKind::Material);
        bad.id = Uuid::nil();
        assert_eq!(bad.validate(), Err(INVALID));
        let mut bytes = *id(1).as_bytes();
        bytes[6] = 0x10;
        bad.id = Uuid::from_bytes(bytes);
        assert_eq!(bad.validate(), Err(INVALID));
        bytes[6] = 0x40;
        bytes[8] = 0;
        bad.id = Uuid::from_bytes(bytes);
        assert_eq!(bad.validate(), Err(INVALID));
    }

    #[test]
    fn gear_and_key_are_single_items_and_bonus_is_delegated() {
        for slot in [GearSlot::Weapon, GearSlot::Armor, GearSlot::Accessory] {
            let bonus = StatBonus::default();
            let expected = if bonus.valid() { Ok(()) } else { Err(INVALID) };
            assert_eq!(
                item(1, 1, ItemKind::Gear { slot, bonus }).validate(),
                expected
            );
            assert_eq!(
                item(1, 2, ItemKind::Gear { slot, bonus }).validate(),
                Err(INVALID)
            );
            // 增益边界以共享的 StatBonus 校验为准，避免两处出现不同限制。
            for bonus in [
                StatBonus::default(),
                StatBonus {
                    attack: u32::MAX,
                    ..StatBonus::default()
                },
                StatBonus {
                    defense: u32::MAX,
                    ..StatBonus::default()
                },
                StatBonus {
                    max_hp: u32::MAX,
                    ..StatBonus::default()
                },
                StatBonus {
                    max_stamina: u32::MAX,
                    ..StatBonus::default()
                },
            ] {
                let expected = if bonus.valid() { Ok(()) } else { Err(INVALID) };
                assert_eq!(
                    item(1, 1, ItemKind::Gear { slot, bonus }).validate(),
                    expected
                );
            }
        }
        assert_eq!(item(2, 1, ItemKind::Key).validate(), Ok(()));
        assert_eq!(item(2, 2, ItemKind::Key).validate(), Err(INVALID));
        assert!(GearSlot::Weapon < GearSlot::Armor && GearSlot::Armor < GearSlot::Accessory);
    }

    #[test]
    fn remedy_requires_a_nonzero_bounded_effect() {
        for (hp, stamina) in [
            (1, 0),
            (0, 1),
            (1_000_000, 0),
            (0, 1_000_000),
            (1_000_000, 1_000_000),
        ] {
            assert_eq!(
                item(1, 9999, ItemKind::Remedy { hp, stamina }).validate(),
                Ok(())
            );
        }
        for (hp, stamina) in [(0, 0), (1_000_001, 0), (0, 1_000_001), (u32::MAX, 1)] {
            assert_eq!(
                item(1, 1, ItemKind::Remedy { hp, stamina }).validate(),
                Err(INVALID)
            );
        }
    }

    #[test]
    fn catalog_is_bounded_sorted_and_rejects_duplicates_or_invalid_items() {
        assert!(catalog(vec![]).unwrap().is_empty());
        let items: Vec<_> = (0..256)
            .rev()
            .map(|n| item(n, 1, ItemKind::Material))
            .collect();
        let result = catalog(items).unwrap();
        assert_eq!(result.len(), 256);
        assert_eq!(
            result.keys().copied().collect::<Vec<_>>(),
            (0..256).map(id).collect::<Vec<_>>()
        );
        let oversized = (0..257).map(|n| item(n, 1, ItemKind::Material)).collect();
        assert_eq!(catalog(oversized), Err(INVALID));
        assert_eq!(
            catalog(vec![
                item(1, 1, ItemKind::Material),
                item(1, 1, ItemKind::Key)
            ]),
            Err(INVALID)
        );
        assert_eq!(
            catalog(vec![
                item(1, 1, ItemKind::Material),
                item(2, 0, ItemKind::Material)
            ]),
            Err(INVALID)
        );
    }
}
