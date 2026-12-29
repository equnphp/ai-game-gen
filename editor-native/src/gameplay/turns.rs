//! 只把当前规则和已提交帧翻译成按钮。首项为推荐动作，预演不会替玩家提交。
//! 敌方也只返回一步，宿主仍须沿用同一个 Session 游标提交、保存和回放。
use super::{Action, Frame, Rules, activities::COMPLETE, campaign, tactics};
use campaign::Action as Job;
use std::{cmp::Reverse, collections::BinaryHeap};
use tactics::Action as Turn;

type Choices = Vec<(&'static str, Action)>;

struct Board<'a> {
    rules: &'a tactics::Rules,
    state: &'a tactics::State,
    player: u8,
    encounter: bool,
}

fn board<'a>(r: &'a Rules, f: &'a Frame) -> Option<Board<'a>> {
    match (r, f) {
        (Rules::Tactics(rules), Frame::Tactics(state)) => Some(Board {
            rules,
            state,
            player: 0,
            encounter: false,
        }),
        (Rules::Campaign(r), Frame::Campaign(s)) => {
            let e = s.encounter.as_ref()?;
            let battle = r.battles.get(usize::from(e.index))?;
            Some(Board {
                rules: &battle.board,
                state: &e.board,
                player: battle.player_team,
                encounter: true,
            })
        }
        _ => None,
    }
}

impl Board<'_> {
    fn actor(&self) -> Option<&tactics::Unit> {
        self.state
            .roster
            .iter()
            .find(|u| u.id == self.state.active && u.hp > 0)
    }

    fn wrap(&self, action: Turn) -> Action {
        if self.encounter {
            Action::Campaign(Job::Turn(action))
        } else {
            Action::Tactics(action)
        }
    }

    fn strike(&self, s: &tactics::State, actor: &tactics::Unit) -> Option<Turn> {
        if s.active != actor.id || s.remaining < actor.strike_cost {
            return None;
        }
        let w = u16::from(self.rules.width);
        s.roster
            .iter()
            .filter(|u| u.team != actor.team && u.hp != 0)
            .filter_map(|u| {
                let d =
                    (u.cell / w).abs_diff(actor.cell / w) + (u.cell % w).abs_diff(actor.cell % w);
                let hit = Turn::Strike {
                    unit: actor.id,
                    target: u.id,
                };
                // 格距只作粗筛。斜角、遮挡、目标存活与扣点均由同一战棋执行器决定。
                (d <= u16::from(actor.reach) && s.clone().apply(self.rules, &hit).is_ok())
                    .then_some(((d, u.hp, u.id), hit))
            })
            .min_by_key(|(key, _)| *key)
            .map(|(_, hit)| hit)
    }

    // 从对方反向寻路。玩家按钮保留原来的格数排序，电脑追击按实际进格费与上坡费排序。
    // 最后一条边代表从相邻格攻击，目标所在的格子不必也不能走进去。
    fn distances(&self, actor: &tactics::Unit) -> Vec<u32> {
        let weighted = actor.team != self.player;
        let w = usize::from(self.rules.width);
        let n = self.rules.costs.len();
        let mut dist = vec![u32::MAX; n];
        let mut blocked = vec![false; n];
        let mut queue = BinaryHeap::new();
        for u in self
            .state
            .roster
            .iter()
            .filter(|u| u.hp > 0 && u.id != actor.id)
        {
            let i = usize::from(u.cell);
            if u.team == actor.team {
                blocked[i] = true;
            } else {
                dist[i] = 0;
                queue.push(Reverse((0u32, i)));
            }
        }
        while let Some(Reverse((cost, i))) = queue.pop() {
            if cost != dist[i] {
                continue;
            }
            for (prev, exit) in [
                ((i % w > 0).then(|| i - 1), 1),
                (i.checked_sub(w), 2),
                ((i % w + 1 < w).then_some(i + 1), 4),
                ((i + w < n).then_some(i + w), 8),
            ] {
                let Some(p) = prev else { continue };
                if blocked[p] || self.rules.costs[p] == 0 || self.rules.exits[p] & exit == 0 {
                    continue;
                }
                // 反向松弛 p → i，要看 p 的出口、i 的地形。单步超过满行动点的坡永远走不上去。
                let step = if weighted && cost != 0 {
                    let rise =
                        i32::from(self.rules.elevation[i]) - i32::from(self.rules.elevation[p]);
                    u32::from(self.rules.costs[i]) + rise.max(0) as u32
                } else {
                    1
                };
                if step <= u32::from(actor.ap) && cost + step < dist[p] {
                    dist[p] = cost + step;
                    queue.push(Reverse((dist[p], p)));
                }
            }
        }
        dist
    }

    fn movement(&self, actor: &tactics::Unit) -> Option<Turn> {
        let s = self.state;
        let range = s.range(self.rules, actor.id).ok()?;
        if range.is_empty() {
            return None;
        }
        let dist = self.distances(actor);
        // 可在本回合开火时优先保留攻击点，否则选离敌方更近的落点，同分取低费、低格号。
        // 候选和费用只来自本回合正式可达范围，不自行补充点数或越过占位。
        let mut advance = None;
        let mut firing = None;
        for (to, cost) in range {
            let d = dist[usize::from(to)];
            if d < dist[usize::from(actor.cell)] {
                let rank = (d, cost, to);
                if advance.is_none_or(|best| rank < best) {
                    advance = Some(rank);
                }
            }
            if d > u32::from(actor.reach) || s.remaining - cost < actor.strike_cost {
                continue;
            }
            let mut moved = s.clone();
            let step = Turn::Move {
                unit: actor.id,
                to,
                expected_cost: cost,
            };
            if moved.apply(self.rules, &step).is_ok()
                && let Some(unit) = moved.roster.iter().find(|u| u.id == actor.id)
                && self.strike(&moved, unit).is_some()
            {
                let rank = (cost, to);
                if firing.is_none_or(|best| rank < best) {
                    firing = Some(rank);
                }
            }
        }
        let (expected_cost, to) = firing.or_else(|| advance.map(|(_, cost, to)| (cost, to)))?;
        Some(Turn::Move {
            unit: actor.id,
            to,
            expected_cost,
        })
    }

    // 只枚举执行器给出的可达落点和原地，先比较本回合能否击倒，再看余下打击数、
    // 对方整轮火力和射程。同分时保留行动点，最后按单位号和格号裁决。
    fn enemy_attack(&self, actor: &tactics::Unit, range: &[(u16, u16)]) -> Option<Turn> {
        let s = self.state;
        let w = u16::from(self.rules.width);
        let mut best = None;
        let mut action = None;
        for (to, cost) in std::iter::once((actor.cell, 0)).chain(range.iter().copied()) {
            let shots = (s.remaining - cost) / actor.strike_cost;
            if shots == 0 {
                continue;
            }
            for target in s.roster.iter().filter(|u| u.hp > 0 && u.team != actor.team) {
                let d = (to / w).abs_diff(target.cell / w) + (to % w).abs_diff(target.cell % w);
                if d > u16::from(actor.reach) {
                    continue;
                }
                let hits = target.hp.div_ceil(actor.power);
                let threat = u32::from(target.power) * u32::from(target.ap / target.strike_cost);
                let rank = (
                    hits.saturating_sub(shots),
                    hits,
                    Reverse(threat),
                    Reverse(target.reach),
                    target.hp,
                    cost,
                    d <= u16::from(target.reach),
                    target.id,
                    to,
                );
                if best.is_some_and(|prev| prev <= rank) {
                    continue;
                }
                // 仅为排名更好的候选做预演。先按正式路径扣费，再用移动后的占位检查射线。
                let mut probe = s.clone();
                let step = Turn::Move {
                    unit: actor.id,
                    to,
                    expected_cost: cost,
                };
                if cost != 0 && probe.apply(self.rules, &step).is_err() {
                    continue;
                }
                let hit = Turn::Strike {
                    unit: actor.id,
                    target: target.id,
                };
                if probe.apply(self.rules, &hit).is_err() {
                    continue;
                }
                best = Some(rank);
                action = Some(if cost == 0 { hit } else { step });
            }
        }
        action
    }

    fn enemy_turn(&self, actor: &tactics::Unit) -> Option<Turn> {
        let mut range = self.state.range(self.rules, actor.id).ok()?;
        range.sort_unstable_by_key(|&(cell, cost)| (cost, cell));
        if let Some(action) = self.enemy_attack(actor, &range) {
            return Some(action);
        }
        if range.is_empty() {
            return None;
        }
        // 仅沿总费用最低的路线推进。余点不足以跨过下一格时等待下回合，避免绕路后又折返。
        let dist = self.distances(actor);
        let here = dist[usize::from(actor.cell)];
        let (_, expected_cost, to) = range
            .into_iter()
            .filter_map(|(to, cost)| {
                let left = dist[usize::from(to)];
                (here != u32::MAX && left.checked_add(u32::from(cost)) == Some(here))
                    .then_some((left, cost, to))
            })
            .min()?;
        Some(Turn::Move {
            unit: actor.id,
            to,
            expected_cost,
        })
    }

    fn choices(&self) -> Choices {
        let mut out = vec![];
        let Some(actor) = self.actor() else {
            return out;
        };
        if self.state.winner.is_some() || actor.team != self.player {
            return out;
        }
        if let Some(hit) = self.strike(self.state, actor) {
            out.push(("最近攻击", self.wrap(hit)));
        }
        if let Some(step) = self.movement(actor) {
            out.push(("战术移动", self.wrap(step)));
        }
        out.push(("结束回合", self.wrap(Turn::End { unit: actor.id })));
        out
    }
}

fn schedule(r: &campaign::Rules, s: &campaign::State) -> Choices {
    let mut out = vec![];
    if s.stage == COMPLETE || s.encounter.is_some() {
        return out;
    }
    let add = |out: &mut Choices, label: &'static str, job: Job| {
        if s.clone().apply(r, &job).is_ok() {
            out.push((label, Action::Campaign(job)));
        }
    };
    if let Some(station) = r.stations.first() {
        let Some(facility) = s.stations.get(&station.id) else {
            return out;
        };
        let stock = s.inventory.get(&station.input.item).copied().unwrap_or(0);
        let batches = usize::from(stock / station.input.count);
        // 排队尚未扣料，不能再给同一份余料排第二个工人。优先补齐队列，再推进至首个完成点。
        if batches > facility.line.len()
            && let Some(&worker) = r.workers.iter().find(|&&w| {
                !facility.line.contains(&w) && facility.job.as_ref().is_none_or(|j| j.worker != w)
            })
        {
            let label = if facility.job.is_some() {
                "加入排队"
            } else {
                "安排制作"
            };
            add(
                &mut out,
                label,
                Job::Reserve {
                    worker,
                    station: station.id,
                },
            );
        }
        if let Some(job) = &facility.job {
            if let Ok(minutes) = u16::try_from(job.due.saturating_sub(s.minute)) {
                add(&mut out, "推进时间", Job::Advance { minutes });
            }
            if let Some(&worker) = facility.line.back() {
                add(&mut out, "取消排队", Job::Cancel { worker });
            }
            add(&mut out, "取消制作", Job::Cancel { worker: job.worker });
        } else if batches == 0 {
            add(&mut out, "交付订单", Job::Visit { index: 0 });
        } else if out.is_empty() {
            let minutes = (station.open + 1440 - (s.minute % 1440) as u16) % 1440;
            add(&mut out, "等待开放", Job::Advance { minutes });
        }
        return out;
    }

    // 同一阶段仅展示到达时仍在开放的路线；错过时段只等至下一次可以出发的时刻。
    let calendar = r.visits.iter().any(|v| v.start == 480);
    let mut wait = u16::MAX;
    for (index, v) in r
        .visits
        .iter()
        .enumerate()
        .filter(|(_, v)| v.from == s.stage)
    {
        let arrival = ((s.minute + u32::from(v.travel)) % 1440) as u16;
        wait = wait.min((v.start + 1440 - arrival) % 1440);
        let label = match (calendar, v.location, v.affinity, v.grant.is_some()) {
            (true, 1, _, _) => "上课",
            (true, _, _, true) => "就近活动",
            (true, _, _, false) => "结伴活动",
            (false, _, 0, false) => "继续探索",
            (false, _, _, true) => "走捷径",
            _ => "协作",
        };
        add(
            &mut out,
            label,
            Job::Visit {
                index: index as u16,
            },
        );
    }
    for (index, battle) in r
        .battles
        .iter()
        .enumerate()
        .filter(|(_, b)| b.from == s.stage)
    {
        let party: Vec<_> = battle
            .board
            .units
            .iter()
            .filter(|u| u.team == battle.player_team && u.affinity <= s.affinity)
            .map(|u| u.id)
            .collect();
        let mut deploy = |label: &'static str, party: Vec<u16>| {
            add(
                &mut out,
                label,
                Job::Deploy {
                    index: index as u16,
                    party,
                },
            )
        };
        if party.len() == 3 {
            deploy("全员出战", party);
            deploy("先锋远程", vec![1, 2]);
            deploy("先锋机动", vec![1, 3]);
            deploy("远程机动", vec![2, 3]);
        } else {
            deploy("先锋远程", party);
        }
    }
    if out.is_empty() && wait != u16::MAX && wait > 0 {
        add(&mut out, "等待开放", Job::Advance { minutes: wait });
    }
    out
}

pub(super) fn options(r: &Rules, f: &Frame) -> Vec<(&'static str, Action)> {
    if let Some(b) = board(r, f) {
        return b.choices();
    }
    match (r, f) {
        (Rules::Campaign(r), Frame::Campaign(s)) => schedule(r, s),
        _ => vec![],
    }
}

pub(super) fn auto(r: &Rules, f: &Frame) -> Option<Action> {
    let b = board(r, f)?;
    let actor = b.actor()?;
    if b.state.winner.is_some() || actor.team == b.player {
        return None;
    }
    // 每次只提交一步，移动后的下一击要从新帧重新选择。旧存档按已记录动作回放。
    Some(b.wrap(b.enemy_turn(actor).unwrap_or(Turn::End { unit: actor.id })))
}

pub(super) fn status(r: &Rules, f: &Frame) -> String {
    if let Some(b) = board(r, f) {
        let Some(u) = b.actor() else {
            return String::new();
        };
        let alive = |own| {
            b.state
                .roster
                .iter()
                .filter(|a| a.hp > 0 && (a.team == b.player) == own)
                .count()
        };
        return format!(
            "T{} #{} HP{} AP{}/{}  {}:{}",
            b.state.turn,
            u.id,
            u.hp,
            b.state.remaining,
            u.ap,
            alive(true),
            alive(false)
        );
    }
    let (Rules::Campaign(r), Frame::Campaign(s)) = (r, f) else {
        return String::new();
    };
    let time = format!(
        "D{} {:02}:{:02}",
        s.minute / 1440 + 1,
        s.minute / 60 % 24,
        s.minute % 60
    );
    if let Some(station) = r.stations.first() {
        let Some(facility) = s.stations.get(&station.id) else {
            return time;
        };
        let total = r.capacity / station.input.count;
        let made = s.inventory.get(&station.output.item).copied().unwrap_or(0);
        let due = facility
            .job
            .as_ref()
            .map_or(0, |j| j.due.saturating_sub(s.minute));
        return format!("{time}  {made}/{total}  Q{} +{due}m", facility.line.len());
    }
    let need = r
        .battles
        .iter()
        .find(|b| b.from >= s.stage)
        .and_then(|b| b.board.units.iter().map(|u| u.affinity).max())
        .unwrap_or(0);
    let relation = if need == 0 {
        String::new()
    } else {
        format!("  ♥{}/{need}", s.affinity)
    };
    format!("{time}{relation}  {}/{}", s.battles.len(), r.battles.len())
}

#[cfg(test)]
mod tests {
    use super::super::{Game, Request, View, blueprint::Spec};
    use super::*;
    use uuid::Uuid;

    fn game(genre: u8) -> Game {
        Spec {
            title: "回合检验".into(),
            parameters: Default::default(),
            chapters: vec![],
            genre,
            view: View::Isometric,
            seed: 27,
            difficulty: 1,
            length: 2,
        }
        .game(Uuid::from_u128(1), Uuid::from_u128(2))
        .unwrap()
    }

    fn complete(frame: &Frame) -> bool {
        match frame {
            Frame::Campaign(s) => s.stage == COMPLETE,
            Frame::Tactics(s) => s.winner == Some(0),
            _ => false,
        }
    }

    #[test]
    fn primary_buttons_and_enemy_steps_complete_all_five_modes_and_replay() {
        for genre in [1, 8, 12, 16, 17] {
            let g = game(genre);
            let id = Uuid::from_u128(3);
            let mut run = g.clone().start(id).unwrap();
            let mut enemy_steps = 0;
            for _ in 0..512 {
                let f = run.frame();
                assert!(!status(&g.rules, f).is_empty());
                let choices = options(&g.rules, f);
                let enemy = auto(&g.rules, f);
                if complete(f) {
                    assert!(choices.is_empty() && enemy.is_none());
                    break;
                }
                let expected = run.cursor();
                assert!(choices.len() <= 6);
                for (_, action) in &choices {
                    run.preview(&Request {
                        expected,
                        action: action.clone(),
                    })
                    .unwrap();
                }
                let action = if let Some(step) = enemy {
                    assert!(choices.is_empty());
                    enemy_steps += 1;
                    step
                } else {
                    choices.into_iter().next().expect("玩家应有可选操作").1
                };
                run.advance(&Request { expected, action }).unwrap();
            }
            assert!(complete(run.frame()), "类型 {genre} 未达到通关条件");
            assert_eq!(enemy_steps > 0, genre != 1);
            let restored = g.resume(id, &run.save().unwrap()).unwrap();
            assert_eq!(restored.cursor(), run.cursor());
            assert_eq!(
                super::super::bytes(restored.frame()).unwrap(),
                super::super::bytes(run.frame()).unwrap()
            );
        }
    }

    fn click(r: &Rules, f: &mut Frame, name: &str) {
        let (_, action) = options(r, f)
            .into_iter()
            .find(|(label, _)| *label == name)
            .unwrap();
        r.perform(f, &action).unwrap();
    }

    #[test]
    fn cancellation_and_wait_target_real_event_boundaries() {
        let r = game(1).rules;
        let mut f = r.start().unwrap();
        for label in [
            "安排制作",
            "加入排队",
            "取消排队",
            "加入排队",
            "取消制作",
            "加入排队",
        ] {
            click(&r, &mut f, label);
        }
        let Frame::Campaign(s) = &f else { panic!() };
        let due = s.stations[&1].job.as_ref().unwrap().due;
        click(&r, &mut f, "推进时间");
        let Frame::Campaign(s) = &f else { panic!() };
        assert_eq!(s.minute, due);
        assert_eq!(s.inventory[&2], 1);
        assert!(s.stations[&1].job.is_some());

        let r = game(16).rules;
        let mut f = r.start().unwrap();
        r.perform(&mut f, &Action::Campaign(Job::Advance { minutes: 360 }))
            .unwrap();
        click(&r, &mut f, "等待开放");
        click(&r, &mut f, "上课");
        click(&r, &mut f, "就近活动");
        assert!(
            options(&r, &f)
                .iter()
                .all(|(label, _)| *label != "结伴活动")
        );
    }

    fn piece(id: u16, cell: u16, hp: u16) -> tactics::Unit {
        tactics::Unit {
            id,
            team: u8::from(id >= 100),
            cell,
            initiative: if id == 101 { 10 } else { 1 },
            hp,
            ap: 4,
            strike_cost: 3,
            reach: 1,
            power: 4,
            affinity: 0,
        }
    }

    fn field(width: u8, units: Vec<tactics::Unit>) -> tactics::Rules {
        let n = 3 * usize::from(width);
        tactics::Rules {
            width,
            costs: vec![1; n],
            exits: vec![15; n],
            elevation: vec![0; n],
            units,
        }
    }

    fn first_move(map: tactics::Rules) -> Turn {
        let r = Rules::Tactics(map);
        let mut f = r.start().unwrap();
        assert!(options(&r, &f).is_empty());
        let a = auto(&r, &f).unwrap();
        r.perform(&mut f, &a).unwrap();
        let Action::Tactics(turn) = a else { panic!() };
        turn
    }

    #[test]
    fn enemy_prefers_finish_but_replays_a_recorded_nearest_strike() {
        let mut g = game(12);
        let archer = tactics::Unit {
            reach: 2,
            ..piece(101, 0, 20)
        };
        g.rules = Rules::Tactics(field(3, vec![archer, piece(1, 1, 20), piece(2, 6, 4)]));
        let id = Uuid::from_u128(3);
        let mut run = g.clone().start(id).unwrap();
        assert!(matches!(
            auto(&g.rules, run.frame()),
            Some(Action::Tactics(Turn::Strike {
                unit: 101,
                target: 2
            }))
        ));
        // 旧策略会攻击邻格 1。写入这条合法历史动作，读档时不能换成新策略的选择。
        run.advance(&Request {
            expected: run.cursor(),
            action: Action::Tactics(Turn::Strike {
                unit: 101,
                target: 1,
            }),
        })
        .unwrap();
        let resumed = g.resume(id, &run.save().unwrap()).unwrap();
        let (_, b) = resumed.board().unwrap();
        assert_eq!(b.roster.iter().find(|u| u.id == 1).unwrap().hp, 16);
        assert_eq!(b.roster.iter().find(|u| u.id == 2).unwrap().hp, 4);
        assert_eq!(b.remaining, 1);
    }

    #[test]
    fn enemy_respects_blocked_corners_and_breaks_threat_ties_by_id() {
        let archer = tactics::Unit {
            reach: 2,
            ap: 3,
            ..piece(101, 0, 20)
        };
        let mut map = field(3, vec![archer, piece(1, 4, 1), piece(2, 6, 12)]);
        map.costs[1] = 0;
        assert!(matches!(first_move(map), Turn::Strike { target: 2, .. }));

        // 2 号先行动，且原来能连打两次。同等火力后改选低编号，不能依赖遍历先后。
        let mut faster = tactics::Unit {
            initiative: 2,
            ap: 6,
            ..piece(2, 5, 8)
        };
        for (ap, expected) in [(6, 2), (4, 1)] {
            faster.ap = ap;
            let map = field(3, vec![piece(101, 4, 20), faster.clone(), piece(1, 3, 8)]);
            assert!(matches!(first_move(map), Turn::Strike { target, .. } if target == expected));
        }
    }

    #[test]
    fn enemy_detours_around_expensive_ground_hills_and_one_way_exits() {
        // 中路两块泥地都能单独通过，但总费高于上下两路。两条绕路同费取小格号。
        let unit = tactics::Unit {
            ap: 3,
            ..piece(101, 7, 20)
        };
        let mut map = field(7, vec![unit, piece(1, 13, 12)]);
        map.costs[9..=10].fill(3);
        assert!(matches!(
            first_move(map.clone()),
            Turn::Move {
                to: 2,
                expected_cost: 3,
                ..
            }
        ));
        // 恢复普通地块，单次上坡超过满行动点。上路只许反向穿过，故改走下路。
        map.costs.fill(1);
        map.elevation[9] = 3;
        map.exits[2] &= !1;
        assert!(matches!(
            first_move(map.clone()),
            Turn::Move {
                to: 16,
                expected_cost: 3,
                ..
            }
        ));
        map.exits[2] = 15;
        map.units.push(piece(102, 2, 12));
        assert!(matches!(
            first_move(map),
            Turn::Move {
                to: 16,
                expected_cost: 3,
                ..
            }
        ));
    }

    #[test]
    fn expedition_moves_then_strikes_only_if_the_move_leaves_enough_points() {
        for cost in [1, 2] {
            let mut g = game(8);
            let Rules::Campaign(r) = &mut g.rules else {
                panic!()
            };
            let mut map = field(5, vec![piece(101, 4, 20), piece(1, 3, 20), piece(2, 8, 4)]);
            map.costs[9] = cost;
            r.battles[0].board = map;
            let id = Uuid::from_u128(7);
            let mut run = g.clone().start(id).unwrap();
            for job in [
                Job::Visit { index: 0 },
                Job::Deploy {
                    index: 0,
                    party: vec![1, 2],
                },
            ] {
                run.advance(&Request {
                    expected: run.cursor(),
                    action: Action::Campaign(job),
                })
                .unwrap();
            }
            let action = auto(&g.rules, run.frame()).unwrap();
            if cost == 2 {
                assert!(matches!(
                    action,
                    Action::Campaign(Job::Turn(Turn::Strike { target: 1, .. }))
                ));
                continue;
            }
            assert!(matches!(
                action,
                Action::Campaign(Job::Turn(Turn::Move {
                    to: 9,
                    expected_cost: 1,
                    ..
                }))
            ));
            run.advance(&Request {
                expected: run.cursor(),
                action,
            })
            .unwrap();
            let mut restored = g.clone().resume(id, &run.save().unwrap()).unwrap();
            assert_eq!(restored.board().unwrap().1.remaining, 3);
            let action = auto(&g.rules, restored.frame()).unwrap();
            assert!(matches!(
                action,
                Action::Campaign(Job::Turn(Turn::Strike { target: 2, .. }))
            ));
            restored
                .advance(&Request {
                    expected: restored.cursor(),
                    action,
                })
                .unwrap();
            let (_, b) = restored.board().unwrap();
            assert_eq!(b.active, 1);
            assert_eq!(b.roster.iter().find(|u| u.id == 2).unwrap().hp, 0);
        }
    }

    #[test]
    fn recommended_step_respects_detour_cost_budget_and_handoff() {
        let mut g = game(12);
        let Rules::Tactics(map) = &mut g.rules else {
            panic!()
        };
        map.units.retain(|u| matches!(u.id, 1 | 101));
        let start = map.units[0].cell;
        let width = u16::from(map.width);
        map.costs.fill(1);
        map.elevation.fill(0);
        map.costs[usize::from(start + 1)] = 0;
        for y in [start - width, start + width] {
            map.costs[usize::from(y)] = 2;
            map.elevation[usize::from(y)] = 1;
        }
        let mut run = g.clone().start(Uuid::from_u128(3)).unwrap();
        let (_, action) = options(&g.rules, run.frame()).into_iter().next().unwrap();
        let Action::Tactics(Turn::Move {
            unit,
            to,
            expected_cost,
        }) = &action
        else {
            panic!()
        };
        let route = run.route(*unit, *to).unwrap();
        assert_eq!(*expected_cost, route.cost);
        assert!((3..=6).contains(&route.cost) && !route.path.contains(&(start + 1)));
        run.advance(&Request {
            expected: run.cursor(),
            action,
        })
        .unwrap();
        if auto(&g.rules, run.frame()).is_none() {
            let action = Action::Tactics(Turn::End { unit: 1 });
            run.advance(&Request {
                expected: run.cursor(),
                action,
            })
            .unwrap();
        }
        assert!(options(&g.rules, run.frame()).is_empty());
        let step = auto(&g.rules, run.frame()).unwrap();
        run.advance(&Request {
            expected: run.cursor(),
            action: step,
        })
        .unwrap();
    }
}
