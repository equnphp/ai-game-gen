//! 已过期的目击信息不用于瞄准。每步只在同阵营内分配可以实际开火的射线。
use super::*;
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::BTreeMap;

thread_local! {
    // 回放由同步固定步执行。只在该次调用栈临时切到旧规则，避免历史存档重算出不同敌情。
    static POLICY: Cell<Option<u8>> = const { Cell::new(Some(3)) };
}
struct Restore(Option<u8>);
impl Drop for Restore {
    fn drop(&mut self) {
        POLICY.set(self.0);
    }
}
impl State {
    pub(in crate::gameplay) fn with_squad_policy<T>(
        policy: Option<u8>,
        run: impl FnOnce() -> T,
    ) -> T {
        let _restore = Restore(POLICY.replace(policy));
        run()
    }
    #[cfg(test)]
    pub(in crate::gameplay) fn with_legacy_squad<T>(old: bool, run: impl FnOnce() -> T) -> T {
        Self::with_squad_policy((!old).then_some(2), run)
    }
}

#[derive(Default)]
pub(super) struct TeamFire {
    assigned: RefCell<BTreeMap<(u8, u16), u32>>,
}
pub(super) fn modern() -> bool {
    POLICY.get().is_some()
}
pub(super) fn adaptive() -> bool {
    matches!(POLICY.get(), Some(3..=5))
}

impl TeamFire {
    pub(super) fn assign(
        &self,
        v: &Vision<'_>,
        a: &Actor,
        p: Point,
        previous: Option<u16>,
    ) -> Option<u16> {
        let state = v.state;
        let mut assigned = self.assigned.borrow_mut();
        let power = u32::from(a.power)
            + if a.team == 1 {
                u32::from(state.bonus) + state.career.as_ref().map_or(0, |v| v.power(a.id))
            } else {
                0
            };
        // 上一步伤害造成的威胁只在本步亲眼可见、且没有友军挡枪时构成优先级。
        let candidate = v
            .rules
            .actors
            .iter()
            .filter(|e| e.team != a.team)
            .filter_map(|e| {
                let b = &state.bodies[&e.id];
                let q = b.position;
                if b.hp == 0
                    || !state.visible(p, q, a.sight)
                    || state.bodies.iter().any(|(&id, x)| {
                        x.hp > 0
                            && id != a.id
                            && id != e.id
                            && intersects(p, q, x.position, f64::from(R))
                    })
                {
                    return None;
                }
                let planned = assigned.get(&(a.team, e.id)).copied().unwrap_or(0);
                let left = u32::from(b.hp).saturating_sub(planned);
                let danger = state
                    .hits
                    .iter()
                    .filter(|&&(source, victim, _)| {
                        source == e.id
                            && v.rules
                                .actors
                                .iter()
                                .any(|u| u.id == victim && u.team == a.team)
                    })
                    .map(|&(_, _, value)| value)
                    .max()
                    .unwrap_or(0);
                // 已有足够伤害覆盖时改找其他可见目标；若只有一条射线仍可补射。
                // 只在看得见且射线畅通的目标中救援。对领导者上一步实际受击做出反应，
                // 禁止读取敌方下一步命令。已有伙伴覆盖致命伤害时仍应转火。
                let escort = v.escort() && matches!(a.role, Role::Partner { leader }
                    if state.bodies[&leader].hp > 0
                        && state.hits.iter().any(|&(source, victim, _)| source == e.id && victim == leader));
                let priority = (
                    left == 0,
                    !escort,
                    left > power,
                    Reverse(danger),
                    Some(e.id) != previous,
                    (distance(p, q) * 1000.).round() as u64,
                    e.id,
                );
                Some((priority, e.id))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, id)| id)?;
        *assigned.entry((a.team, candidate)).or_default() += power;
        Some(candidate)
    }
}

impl State {
    /// 地图路径不会考虑移动中的队员。连续受阻后只试探本地空位，不绕过正式扫掠。
    pub(super) fn sidestep(&self, a: &Actor, p: Point, via: Point) -> Option<Point> {
        let forward = toward(p, via);
        let side = [-forward[1], forward[0]];
        let preferred = if a.id % 2 == 0 { 1. } else { -1. };
        for sign in [preferred, -preferred] {
            for offset in [520., 760.] {
                let end = shift(p, side, sign * offset);
                if !self.space.fit(end, R) || !self.space.clear(p, end, R) {
                    continue;
                }
                let ahead = shift(end, forward, 400.);
                if !self.space.clear(end, ahead, R) {
                    continue;
                }
                if self.bodies.iter().all(|(&id, b)| {
                    id == a.id
                        || b.hp == 0
                        || (!overlaps(p, end, b.position) && !overlaps(end, ahead, b.position))
                }) {
                    return Some(end);
                }
            }
        }
        None
    }
}
