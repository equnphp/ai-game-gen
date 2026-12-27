//! 物品堆叠与占格换算：把每种物品的汇总数量按单格上限折算为占用格数，
//! 并计算背包还能再容纳同种物品的最大件数。纯整数运算，无 UI、无 I/O。

/// 汇总各物品 `(数量, 单格上限)` 所需的占用格数：各自向上取整后累加。
/// 任一数量或上限为 0 视为非法，返回 `None`；累加超出 `u32` 也返回 `None`。
pub(super) fn slots_used(stacks: impl IntoIterator<Item = (u32, u32)>) -> Option<u32> {
    let mut total: u32 = 0;
    for (quantity, stack_limit) in stacks {
        if quantity == 0 || stack_limit == 0 {
            return None;
        }
        // div_ceil 直接取整，不构造“数量 + 上限 - 1”的更大分子，
        // 因此 u32::MAX / 1 这类极值不会因分子加法溢出。
        total = total.checked_add(quantity.div_ceil(stack_limit))?;
    }
    Some(total)
}

/// 计算背包可再添加该物品的最大件数：只消耗该物品原未满格的余量与空格，
/// 并受汇总字段剩余空间 `u32::MAX - current` 限制。
/// `used` 为全局已占用格数（含此物品）。`used > slots`、`stack_limit == 0`、
/// 此物品当前所需格数大于 `used` 三种不一致输入一律返回 `None`；
/// `current` 允许为 0（未持有该物品），0 格空包返回 `Some(0)`。
pub(super) fn free_capacity(slots: u32, used: u32, current: u32, stack_limit: u32) -> Option<u32> {
    if used > slots || stack_limit == 0 {
        return None;
    }
    // 此物品当前占用的格数；数量非整除时才存在未满格，余量为最后一格的剩余空间。
    let needed = if current == 0 {
        0
    } else {
        current.div_ceil(stack_limit)
    };
    if needed > used {
        return None;
    }
    let free_in_partial = match current % stack_limit {
        0 => 0,
        remainder => stack_limit - remainder,
    };
    // 空格数 × 单格上限可能超出 u32，先以 u128 承接再与汇总字段上限取小；
    // 取小后必不大于 u32::MAX，转换不会失败。
    let by_slots = free_in_partial as u128 + (slots - used) as u128 * stack_limit as u128;
    let by_summary = (u32::MAX - current) as u128;
    u32::try_from(by_slots.min(by_summary)).ok()
}

#[cfg(test)]
mod tests {
    use super::{free_capacity, slots_used};

    // 空清单不占格，返回 Some(0) 而不是 None。
    #[test]
    fn empty_stack_list_yields_zero() {
        let empty: [(u32, u32); 0] = [];
        assert_eq!(slots_used(empty), Some(0));
    }

    // 常规换算：整除占一格，有余数向上取整；多物品各自取整后累加。
    #[test]
    fn per_stack_rounds_up_then_accumulates() {
        assert_eq!(slots_used([(1, 1)]), Some(1));
        assert_eq!(slots_used([(10, 10)]), Some(1));
        assert_eq!(slots_used([(9, 10)]), Some(1));
        assert_eq!(slots_used([(11, 10)]), Some(2));
        assert_eq!(slots_used([(25, 10)]), Some(3));
        assert_eq!(slots_used([(5, 10), (11, 10), (24, 24)]), Some(4));
    }

    // 数量或上限任一为 0 均非法，包括两者同时为 0。
    #[test]
    fn zero_quantity_or_limit_is_invalid() {
        assert_eq!(slots_used([(0, 10)]), None);
        assert_eq!(slots_used([(5, 0)]), None);
        assert_eq!(slots_used([(0, 0)]), None);
    }

    // 极值分子：u32::MAX 与上限 1/2 换算不溢出，证明未走“数量 + 上限 - 1”的加法路径。
    #[test]
    fn max_quantity_divides_without_numerator_overflow() {
        assert_eq!(slots_used([(u32::MAX, 1)]), Some(u32::MAX));
        assert_eq!(slots_used([(u32::MAX, 2)]), Some(1 << 31));
        assert_eq!(slots_used([(u32::MAX - 1, 1), (1, 1)]), Some(u32::MAX));
    }

    // 极值累加：单格数之和超出 u32 即 None；恰好等于 u32::MAX 仍是 Some。
    #[test]
    fn accumulated_slots_overflow_returns_none() {
        assert_eq!(slots_used([(u32::MAX, 1), (u32::MAX, 1)]), None);
        assert_eq!(slots_used([(u32::MAX, 1), (1, 1)]), None);
        assert_eq!(slots_used([(1 << 31, 2); 4]), None);
        assert_eq!(slots_used([(1 << 31, 2); 3]), Some(3 * (1 << 30)));
    }

    // 非法输入：占用超过总格数、上限为 0、此物品所需格数大于 used（即使空格充足）。
    #[test]
    fn inconsistent_or_zero_limit_inputs_return_none() {
        assert_eq!(free_capacity(10, 11, 0, 10), None);
        assert_eq!(free_capacity(10, 3, 25, 0), None);
        assert_eq!(free_capacity(100, 2, 25, 10), None);
    }

    // 0 格空包与未持有物品：不占格也不可再放，返回 Some(0)。
    #[test]
    fn zero_slot_backpack_and_absent_item() {
        assert_eq!(free_capacity(0, 0, 0, 1), Some(0));
        assert_eq!(free_capacity(0, 0, 0, u32::MAX), Some(0));
        assert_eq!(free_capacity(3, 3, 0, 10), Some(0));
    }

    // 未持有物品时按空格全容量计算：10 格 × 上限 10。
    #[test]
    fn absent_item_uses_all_empty_slots() {
        assert_eq!(free_capacity(10, 0, 0, 10), Some(100));
    }

    // 未满格与空格分别计容量：25 件 / 上限 10 占 3 格，末格剩 5；
    // 无空格只放 5 件，多 1 个空格再放 10 件。
    #[test]
    fn partial_slot_remainder_and_empty_slots_add_up() {
        assert_eq!(free_capacity(3, 3, 25, 10), Some(5));
        assert_eq!(free_capacity(4, 3, 25, 10), Some(15));
        assert_eq!(free_capacity(3, 3, 30, 10), Some(0));
    }

    // 汇总字段上限：空格容量乘积超 u32 时以 u128 承接，结果钳到 u32::MAX。
    #[test]
    fn summary_field_caps_huge_empty_capacity() {
        assert_eq!(free_capacity(u32::MAX, 0, 0, u32::MAX), Some(u32::MAX));
        assert_eq!(free_capacity(u32::MAX, 0, 0, 2), Some(u32::MAX));
    }

    // 汇总接近上限：current = u32::MAX - 5 只允许再加 5 件，空格再多也无效。
    #[test]
    fn summary_cap_limits_by_remaining_field() {
        assert_eq!(free_capacity(u32::MAX, 1, u32::MAX - 5, u32::MAX), Some(5));
        assert_eq!(free_capacity(u32::MAX, u32::MAX, u32::MAX, 1), Some(0));
    }
}
