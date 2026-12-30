//! 只生成一条普通 Move/Strike/End。执行、回放、取消和扣点仍走战棋原有通道。
use super::*;

impl State {
    /// 评估反击时，己方原位已空出；击倒前排可能给其身后的射手打开射线。
    fn counter_damage(
        &self,
        r: &Rules,
        a: &Unit,
        to: u16,
        defeated: Option<u16>,
        occupied: &mut BTreeSet<u16>,
    ) -> u32 {
        if let Some(cell) = defeated {
            occupied.remove(&cell);
        }
        let sum = self
            .roster
            .iter()
            .filter(|u| u.hp > 0 && u.team != a.team && Some(u.cell) != defeated)
            .filter(|u| r.line(u.cell, to, u.reach, occupied))
            .map(|u| u32::from(u.power) * u32::from(u.ap / u.strike_cost))
            .fold(0u32, u32::saturating_add);
        if let Some(cell) = defeated {
            occupied.insert(cell);
        }
        sum
    }

    pub(in crate::gameplay) fn counterplay(
        &self,
        r: &Rules,
        id: u16,
        range: &[(u16, u16)],
    ) -> Option<Action> {
        let a = &self.roster[self.current(id).ok()?];
        let mut occupied = self.occupied();
        occupied.remove(&a.cell);
        // 已能瞄准却没点数再攻击时，直接结束，避免为站稳原地重跑完整反向寻路。
        if self.remaining < a.strike_cost
            && a.reach > 1
            && self.roster.iter().any(|enemy| {
                enemy.hp > 0 && enemy.team != a.team
                    && r.line(a.cell, enemy.cell, a.reach, &occupied)
            })
        {
            return Some(Action::End { unit: id });
        }
        let w = u16::from(r.width);
        let mut best = None;
        let mut result = None;
        // 宿主已按真实费用排序。每个落点只对可竞争的目标求反击，移除不同前排需分别计算。
        for (to, cost) in std::iter::once((a.cell, 0)).chain(range.iter().copied()) {
            let shots = self.remaining.saturating_sub(cost) / a.strike_cost;
            if shots == 0 || usize::from(to) >= r.costs.len() || occupied.contains(&to) {
                continue;
            }
            // 每次只保留一个落点的缓存，最大战场也不分配站位数乘敌人数的表。
            let mut threats = std::collections::BTreeMap::new();
            for u in self.roster.iter().filter(|u| u.hp > 0 && u.team != a.team) {
                let d = (to / w).abs_diff(u.cell / w) + (to % w).abs_diff(u.cell % w);
                if d > u16::from(a.reach) {
                    continue;
                }
                let hits = u.hp.div_ceil(a.power);
                let force = u32::from(u.power) * u32::from(u.ap / u.strike_cost);
                let urgency = (
                    hits.saturating_sub(shots),
                    hits,
                    Reverse(force),
                    Reverse(u.reach),
                    u.hp,
                    // 同优先级目标可在原地一击收掉时，先兑现击倒，不为规避后续反击延迟出手。
                    hits == 1 && cost != 0,
                );
                // 假定零反击仍然不如前项，则无需再追踪此处所有敌方射线。
                let optimistic = (urgency, false, 0_u32, cost, u.id, to);
                if best.is_some_and(|prior| prior <= optimistic)
                    || !r.line(to, u.cell, a.reach, &occupied)
                {
                    continue;
                }
                let removed = (hits <= shots).then_some(u.cell);
                let incoming = *threats
                    .entry(removed)
                    .or_insert_with(|| self.counter_damage(r, a, to, removed, &mut occupied));
                let rank = (
                    urgency,
                    incoming >= u32::from(a.hp),
                    incoming,
                    cost,
                    u.id,
                    to,
                );
                if best.is_none_or(|prior| rank < prior) {
                    best = Some(rank);
                    result = Some(if cost == 0 {
                        Action::Strike {
                            unit: id,
                            target: u.id,
                        }
                    } else {
                        Action::Move {
                            unit: id,
                            to,
                            expected_cost: cost,
                        }
                    });
                }
            }
        }
        if result.is_some() || a.reach <= 1 || range.is_empty() {
            return result;
        }
        self.approach_firing_cell(r, a, range, &occupied)
    }

    // 登不上去的高地仍可从山下攻击。反向图的终点是合法射击格，不强制远程角色贴脸。
    fn approach_firing_cell(
        &self,
        r: &Rules,
        a: &Unit,
        range: &[(u16, u16)],
        occupied: &BTreeSet<u16>,
    ) -> Option<Action> {
        let n = r.costs.len();
        let w = i32::from(r.width);
        let h = n as i32 / w;
        let mut left = vec![u32::MAX; n];
        let mut queue = BinaryHeap::new();
        let reach = i32::from(a.reach);
        for u in self.roster.iter().filter(|u| u.hp > 0 && u.team != a.team) {
            let (x, z) = (i32::from(u.cell) % w, i32::from(u.cell) / w);
            for j in (z - reach).max(0)..=(z + reach).min(h - 1) {
                let dx = reach - (j - z).abs();
                for i in (x - dx).max(0)..=(x + dx).min(w - 1) {
                    let k = (j * w + i) as usize;
                    if left[k] == 0 || r.costs[k] == 0 || occupied.contains(&(k as u16)) {
                        continue;
                    }
                    if r.line(k as u16, u.cell, a.reach, occupied) {
                        left[k] = 0;
                        queue.push(Reverse((0u32, k)));
                    }
                }
            }
        }
        while let Some(Reverse((cost, cell))) = queue.pop() {
            if cost != left[cell] {
                continue;
            }
            if cell == a.cell as usize {
                break;
            }
            for dir in 0..4 {
                let Some(prev) = r.neighbor(cell, dir) else {
                    continue;
                };
                if r.costs[prev] == 0
                    || occupied.contains(&(prev as u16))
                    || r.edge(prev, (dir + 2) % 4) != Some(cell)
                {
                    continue;
                }
                let fee = r.fee(prev, cell);
                if fee <= u32::from(a.ap) && cost + fee < left[prev] {
                    left[prev] = cost + fee;
                    queue.push(Reverse((left[prev], prev)));
                }
            }
        }
        let total = left[usize::from(a.cell)];
        if total == u32::MAX {
            return None;
        }
        let (_, expected_cost, to) = range
            .iter()
            .filter_map(|&(to, cost)| {
                let rest = *left.get(usize::from(to))?;
                (rest.checked_add(u32::from(cost)) == Some(total)).then_some((rest, cost, to))
            })
            .min()?;
        Some(Action::Move {
            unit: a.id,
            to,
            expected_cost,
        })
    }
}
