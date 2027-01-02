//! 有向赛道的三个确定性对手。只消费正式固定步与封路状态，不修改玩家物理。
use super::{race_contact, Edge, Graph, Reverse, Rules, State};
use std::{
    collections::{BinaryHeap, VecDeque},
    sync::Arc,
};

type Score = (u32, usize, u32);
const SCALE: u64 = 1_000_000;
const MAX_CROSSINGS: usize = 64;

#[derive(Clone, Debug)]
struct Rival {
    node: u16,
    edge: Option<u16>,
    previous_edge: Option<u16>,
    lane: i32,
    offset: u32,
    speed: u32,
    laps: u32,
    gate: usize,
    retry: u8,
    started: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Race {
    // 候选帧共享只读表；最多保留四个当前目标，避免按全部门分配平方内存。
    incoming: Arc<Vec<Vec<u16>>>,
    distance: VecDeque<(usize, Arc<Vec<u64>>)>,
    dynamic: VecDeque<(usize, Arc<Vec<u64>>)>,
    rivals: [Rival; 3],
    scores: [Score; 3],
    player: Score,
    player_impact: Option<u32>,
    player_side: i8,
    damage_event: [u32; 4],
    finish_order: Vec<usize>,
}

fn allowed(edge: &Edge, r: &Rules, graph: &Graph) -> bool {
    edge.fits(r, true)
        && !graph.reverse.contains(&(edge.from, edge.to))
        && graph.gate_at[edge.to as usize].is_none()
}

// 用真实几何长度反向求距离，排名不因绕远路而获得额外进度。
fn incoming(r: &Rules, graph: &Graph) -> Vec<Vec<u16>> {
    let mut incoming = vec![Vec::new(); r.nodes.len()];
    for (id, edge) in r.edges.iter().enumerate() {
        if allowed(edge, r, graph) {
            incoming[edge.to as usize].push(id as u16);
        }
    }
    incoming
}

// 每表只对应一个目标门；动态表只在拓扑稳定期间使用。
fn distances(
    r: &Rules,
    graph: &Graph,
    incoming: &[Vec<u16>],
    gate: usize,
    state: Option<&State>,
) -> Vec<u64> {
    let id = r.checkpoints[gate];
    let e = &r.edges[id as usize];
    let mut dist = vec![u64::MAX; r.nodes.len()];
    if state.is_some_and(|s| s.closed.contains(&id) || !s.free(e.to)) {
        return dist;
    }
    // gate 是检查点次序，长度必须按该次序映射后的实际路段编号读取。
    dist[e.from as usize] = u64::from(graph.length[id as usize]);
    let mut heap = BinaryHeap::from([Reverse((dist[e.from as usize], e.from))]);
    while let Some(Reverse((cost, node))) = heap.pop() {
        if cost != dist[node as usize] {
            continue;
        }
        for &id in &incoming[node as usize] {
            if state.is_some_and(|s| s.closed.contains(&id) || !s.free(node)) {
                continue;
            }
            let from = r.edges[id as usize].from;
            let next = cost + u64::from(graph.length[id as usize]);
            if next < dist[from as usize] {
                dist[from as usize] = next;
                heap.push(Reverse((next, from)));
            }
        }
    }
    dist
}

fn cached(
    cache: &mut VecDeque<(usize, Arc<Vec<u64>>)>,
    r: &Rules,
    graph: &Graph,
    incoming: &[Vec<u16>],
    gate: usize,
    state: Option<&State>,
) -> Arc<Vec<u64>> {
    if let Some(index) = cache.iter().position(|(key, _)| *key == gate) {
        let entry = cache.remove(index).expect("距离缓存位置有效");
        let result = Arc::clone(&entry.1);
        cache.push_back(entry);
        return result;
    }
    let result = Arc::new(distances(r, graph, incoming, gate, state));
    if cache.len() == 4 {
        cache.pop_front();
    }
    cache.push_back((gate, Arc::clone(&result)));
    result
}

fn score(
    r: &Rules,
    graph: &Graph,
    distance: &[u64],
    laps: u32,
    gate: usize,
    node: u16,
    edge: Option<u16>,
    offset: u32,
) -> Score {
    let Some(&id) = r.checkpoints.get(gate) else {
        return (laps, 0, 0);
    };
    let start = if gate == 0 {
        r.vehicle
    } else {
        r.edges[r.checkpoints[gate - 1] as usize].to
    };
    let base = distance[start as usize];
    let remaining = if let Some(id_now) = edge {
        let e = &r.edges[id_now as usize];
        if e.from != node || (id_now != id && !allowed(e, r, graph)) {
            u64::MAX
        } else {
            let left = u64::from(graph.length[id_now as usize].saturating_sub(offset));
            if id_now == id {
                left
            } else {
                left.saturating_add(distance[e.to as usize])
            }
        }
    } else {
        distance[node as usize]
    };
    let part = if base == 0 || base == u64::MAX || remaining >= base {
        0
    } else {
        ((base - remaining) * SCALE / base) as u32
    };
    (laps, gate, part)
}

// 按当前封路和节点驻留重算到下一个门的合法路线；无路时停住，不借错误入口过门。
fn next_edge(r: &Rules, state: &State, node: u16, gate: usize, distance: &[u64]) -> Option<u16> {
    let wanted = *r.checkpoints.get(gate)?;
    let target = &r.edges[wanted as usize];
    if state.closed.contains(&wanted) || !state.free(target.to) {
        return None;
    }
    if node == target.from {
        return Some(wanted);
    }
    state.graph.outgoing[node as usize]
        .iter()
        .copied()
        .filter_map(|id| {
            let e = &r.edges[id as usize];
            if !allowed(e, r, &state.graph) || state.closed.contains(&id) || !state.free(e.to) {
                return None;
            }
            let rest = distance[e.to as usize];
            if rest == u64::MAX {
                None
            } else {
                Some((u64::from(state.graph.length[id as usize]) + rest, id))
            }
        })
        .min()
        .map(|(_, id)| id)
}

// 以车宽计算完整可容纳的车道。净宽不足时收为单列，而非用很小的偏移伪造并排。
fn lanes(r: &Rules, e: &Edge) -> ([i32; 4], usize) {
    let half = i32::from(e.width.saturating_sub(r.car_width)) / 2;
    let separation = i32::from(r.car_width) + 100;
    if half >= 2 * separation {
        // 四槽避开中线，给位于中线的玩家留出完整车身空间。
        ([-half, -half / 2, half / 2, half], 4)
    } else if half >= separation {
        ([-half, 0, half, 0], 3)
    } else if 2 * half >= separation {
        ([-half, half, 0, 0], 2)
    } else {
        ([0; 4], 1)
    }
}

#[derive(Clone, Copy)]
struct Traffic {
    offset: u32,
    lane: i32,
    order: usize,
}

fn traffic(r: &Rules, state: &State, rivals: &[Rival; 3], edge: u16) -> [Option<Traffic>; 4] {
    // 固定四个车位，不在每个固定步或每个路段分配临时容器。
    let mut cars = [None; 4];
    let e = &r.edges[edge as usize];
    if state.driving
        && state.node == e.from
        && (state.route.front().copied() == Some(edge) || state.route.is_empty())
    {
        cars[0] = Some(Traffic {
            offset: state.offset,
            lane: state.lateral,
            order: 0,
        });
    }
    for (index, other) in rivals.iter().enumerate() {
        if other.node == e.from && (other.edge == Some(edge) || other.edge.is_none()) {
            cars[index + 1] = Some(Traffic {
                offset: other.offset,
                lane: other.lane,
                order: index + 1,
            });
        }
    }
    cars
}

fn lane_and_step(
    r: &Rules,
    state: &State,
    others: &[Rival; 3],
    index: usize,
    rival: &mut Rival,
    id: u16,
    requested: u32,
) -> u32 {
    let edge = &r.edges[id as usize];
    let half = i32::from(edge.width.saturating_sub(r.car_width)) / 2;
    rival.lane = rival.lane.clamp(-half, half);
    let mut cars = traffic(r, state, others, id);
    // 出生点尚未分离的静止玩家不应把同位车永久锁死；对手仍按稳定序号排队。
    if !rival.started
        && rival.node == r.vehicle
        && rival.offset == 0
        && state.node == r.vehicle
        && state.offset == 0
        && state.speed == 0
    {
        cars[0] = None;
    }
    let clearance = u32::from(r.car_width).saturating_mul(2).saturating_add(200);
    let overlap =
        |a: i32, b: i32| (i64::from(a) - i64::from(b)).abs() < i64::from(r.car_width) + 100;
    let offset = rival.offset;
    let ahead = |car: &Traffic| {
        car.order != index + 1
            && (car.offset > offset || car.offset == offset && car.order < index + 1)
    };
    let following = cars.iter().flatten().any(|car| {
        ahead(car)
            && overlap(car.lane, rival.lane)
            && car.offset.saturating_sub(rival.offset) < clearance.saturating_mul(2)
    });
    if following {
        let (options, count) = lanes(r, edge);
        let mut best: Option<(i32, i32)> = None;
        // 仅选择当前间隔内确实可容纳整辆车的空位；换道过程逐步进行。
        for k in 0..count {
            let candidate = options[(index + k) % count];
            if candidate == rival.lane {
                continue;
            }
            let free = cars
                .iter()
                .flatten()
                .filter(|car| car.order != index + 1)
                .all(|car| {
                    if car.offset.abs_diff(rival.offset) >= clearance.saturating_mul(2) {
                        return true;
                    }
                    let between = car.lane > rival.lane.min(candidate)
                        && car.lane < rival.lane.max(candidate);
                    !overlap(car.lane, candidate) && !between
                });
            if free {
                let distance = (candidate - rival.lane).abs();
                if best.is_none_or(|(previous, _)| distance < previous) {
                    best = Some((distance, candidate));
                }
            }
        }
        if let Some((_, candidate)) = best {
            let change = (i32::from(r.car_width) / 20).max(1);
            rival.lane += (candidate - rival.lane).clamp(-change, change);
        }
    }
    let mut limit = requested;
    for car in cars
        .iter()
        .flatten()
        .filter(|car| ahead(car) && overlap(car.lane, rival.lane))
    {
        // 前车本步位置只取已提交帧，尾车不得从它的车身穿过去。
        limit = limit.min(
            car.offset
                .saturating_sub(rival.offset)
                .saturating_sub(clearance),
        );
    }
    limit
}

impl Race {
    pub(super) fn new(r: &Rules, graph: &Graph) -> Option<Self> {
        if r.checkpoints.is_empty() {
            return None;
        }
        let incoming = Arc::new(incoming(r, graph));
        let mut distance = VecDeque::new();
        let initial = cached(&mut distance, r, graph, &incoming, 0, None);
        let gate = r.checkpoints[0];
        let first = if r.edges[gate as usize].from == r.vehicle {
            Some(gate)
        } else {
            graph.outgoing[r.vehicle as usize]
                .iter()
                .copied()
                .filter(|&id| allowed(&r.edges[id as usize], r, graph))
                .filter_map(|id| {
                    let rest = initial[r.edges[id as usize].to as usize];
                    if rest == u64::MAX {
                        None
                    } else {
                        Some((u64::from(graph.length[id as usize]) + rest, id))
                    }
                })
                .min()
                .map(|(_, id)| id)
        };
        let (options, count) = first
            .map(|id| lanes(r, &r.edges[id as usize]))
            .unwrap_or(([0; 4], 1));
        let rivals = std::array::from_fn(|index| Rival {
            node: r.vehicle,
            edge: first,
            previous_edge: None,
            lane: options[index % count],
            offset: 0,
            speed: 0,
            laps: 0,
            gate: 0,
            retry: 0,
            started: false,
        });
        Some(Self {
            incoming,
            distance,
            dynamic: VecDeque::new(),
            rivals,
            scores: [(0, 0, 0); 3],
            player: (0, 0, 0),
            player_impact: None,
            player_side: 0,
            damage_event: [0; 4],
            finish_order: Vec::new(),
        })
    }

    // 玩家只与已出发的同边车辆或明确选择的同向后继边车辆接触。
    pub(super) fn player_contact(
        &self, r: &Rules, graph: &Graph, edge: u16, offset: u32, lateral: i32,
        next_lateral: i32, speed: u32, distance: u32, driver: u8, next: Option<u16>,
    ) -> Option<race_contact::Impact> {
        let moving = race_contact::Body {
            edge, offset, lateral, speed, travel: 0, mass: race_contact::profile(driver).4, active: true,
        };
        let mut others = [None; 4];
        for (i, rival) in self.rivals.iter().enumerate() {
            if let Some(id) = rival.edge {
                others[i] = Some(race_contact::Body {
                    edge: id, offset: rival.offset, lateral: rival.lane, speed: rival.speed,
                    // 在目标完成本步前不预支它可能被前车阻断的位移。
                    travel: 0,
                    mass: race_contact::profile(i as u8).4, active: rival.started,
                });
            }
        }
        let mut result = race_contact::sweep(moving, distance, next_lateral, &others, r.car_width);
        if let Some(next) = next.filter(|&id| race_contact::connected(r, edge, id)) {
            for (i, other) in others.iter().enumerate() {
                if let Some(other) = other.filter(|body| body.edge == next) {
                    result = race_contact::nearest(result, race_contact::linked(
                        moving, distance, next_lateral, other, graph.length[edge as usize], r.car_width, i,
                    ));
                }
            }
        }
        result
    }

    pub(super) fn hit_rival(&mut self, r: &Rules, hit: race_contact::Impact) {
        let Some(rival) = self.rivals.get_mut(hit.other) else { return };
        rival.speed = rival.speed.max(hit.other_speed).min(u32::from(r.max_speed) * 120 / 100);
        if hit.side != 0 && let Some(edge) = rival.edge {
            let half = i32::from(r.edges[edge as usize].width.saturating_sub(r.car_width)) / 2;
            rival.lane = (rival.lane + i32::from(hit.side) * (i32::from(r.car_width) / 5).max(1))
                .clamp(-half, half);
        }
    }

    pub(super) fn take_player_impact(&mut self) -> Option<(u32, i8)> {
        let side = std::mem::take(&mut self.player_side);
        self.player_impact.take().map(|speed| (speed, side))
    }

    pub(super) fn take_damage(&mut self) -> [u32; 4] {
        std::mem::take(&mut self.damage_event)
    }

    pub(super) fn update(&mut self, r: &Rules, state: &State, tick: bool, topology: bool) {
        let player_distance = cached(
            &mut self.distance,
            r,
            &state.graph,
            &self.incoming,
            state.next_gate,
            None,
        );
        self.player = score(
            r,
            &state.graph,
            &player_distance,
            state.laps,
            state.next_gate,
            state.node,
            state.route.front().copied(),
            state.offset,
        );
        if topology {
            // 封路、驻留变化立即允许重新规划，平时无路只低频重试。
            self.dynamic.clear();
            for rival in &mut self.rivals {
                rival.retry = 0;
            }
        }
        let restricted =
            !state.closed.is_empty() || !state.occupied.is_empty() || !state.unloaded.is_empty();
        if tick {
            // 同一步到达按固定顺序决胜；玩家的正式过线先于本步对手更新。
            if state.cup.is_some() && state.laps > 0 && !self.finish_order.contains(&0) {
                self.finish_order.push(0);
            }
            // 所有跟车判断读取同一步提交前的对手位置，避免数组遍历次序造成追尾偏差。
            let previous = self.rivals.clone();
            let mut pending_speed = [0u32; 3];
            let mut pending_side = [0i8; 3];
            let mut committed: [Option<Rival>; 3] = std::array::from_fn(|_| None);
            for (index, rival) in self.rivals.iter_mut().enumerate() {
                if state.cup.is_some() && self.finish_order.contains(&(index + 1)) {
                    committed[index] = Some(rival.clone());
                    continue;
                }
                if rival.retry > 0 {
                    rival.retry -= 1;
                    committed[index] = Some(rival.clone());
                    continue;
                }
                let static_distance = cached(
                    &mut self.distance,
                    r,
                    &state.graph,
                    &self.incoming,
                    rival.gate,
                    None,
                );
                let current = score(
                    r,
                    &state.graph,
                    &static_distance,
                    rival.laps,
                    rival.gate,
                    rival.node,
                    rival.edge,
                    rival.offset,
                );
                // 落后时小幅追赶；最高速度仍接近玩家上限，玩家能真实反超。
                let pace = [75u32, 84, 93][index] + if current < self.player { 5 } else { 0 };
                let pace = if state.race_physics.is_some() {
                    pace * race_contact::profile(index as u8).3 / 100
                } else { pace };
                let mut target = (u32::from(r.max_speed) * pace / 100).max(1);
                let mut acceleration =
                    (u32::from(r.acceleration) * [70u32, 85, 100][index] / 100).max(1);
                let mut braking = (u32::from(r.brake) * [110u32, 90, 75][index] / 100).max(1);
                if state.race_physics.is_some() {
                    let profile = race_contact::profile(index as u8);
                    acceleration = (acceleration * profile.0 / 100).max(1);
                    braking = (braking * profile.1 / 100).max(1);
                }
                if let Some(cup) = &state.cup {
                    acceleration = (acceleration * cup.grip_percent() / 100).max(1);
                    braking = (braking * cup.grip_percent() / 100).max(1);
                }
                if state.dynamics_active && let Some(dynamics) = &state.race_dynamics {
                    let wear = u32::from(dynamics.telemetry().damage[index + 1]);
                    let bend = rival.edge.map_or(0, |id| u32::from(r.edges[id as usize].bend.unsigned_abs()));
                    let grip = rival.edge.map_or(1000, |id| u32::from(r.edges[id as usize].grip));
                    let grip = state.cup.as_ref().map_or(grip, |cup| grip * cup.grip_percent() / 100);
                    let corner = (bend * (1500 - grip) / 2500).min(650);
                    target = (target * (1000 - wear / 4) / 1000 * (1000 - corner) / 1000).max(1);
                    acceleration = (acceleration * (1000 - wear / 3) / 1000).max(1);
                }
                rival.speed = if rival.speed < target {
                    rival.speed.saturating_add(acceleration).min(target)
                } else {
                    rival.speed.saturating_sub(braking).max(target)
                };
                let mut left = rival.speed;
                for _ in 0..MAX_CROSSINGS {
                    if left == 0 {
                        break;
                    }
                    if rival.edge.is_none() {
                        let route_distance = if restricted {
                            cached(
                                &mut self.dynamic,
                                r,
                                &state.graph,
                                &self.incoming,
                                rival.gate,
                                Some(state),
                            )
                        } else {
                            cached(
                                &mut self.distance,
                                r,
                                &state.graph,
                                &self.incoming,
                                rival.gate,
                                None,
                            )
                        };
                        rival.edge = next_edge(r, state, rival.node, rival.gate, &route_distance);
                    }
                    let Some(id) = rival.edge else {
                        rival.speed = 0;
                        rival.retry = 30;
                        break;
                    };
                    let e = &r.edges[id as usize];
                    if e.from != rival.node
                        || state.closed.contains(&id)
                        || !state.free(e.to)
                        || !e.fits(r, true)
                    {
                        rival.speed = 0;
                        break;
                    }
                    let length = state.graph.length[id as usize];
                    let wanted = left.min(length - rival.offset);
                    let before_lane = rival.lane;
                    let followed = lane_and_step(r, state, &previous, index, rival, id, wanted);
                    let mut step = followed;
                    let mut collision = false;
                    if state.race_physics.is_some() {
                        // 保留换道决策，实质接触由同边扫掠裁决，受击统一在本步末应用。
                        step = wanted;
                        let moving = race_contact::Body {
                            edge: id, offset: rival.offset, lateral: before_lane, speed: rival.speed, travel: 0,
                            mass: race_contact::profile(index as u8).4, active: rival.started,
                        };
                        let mut others = [None; 4];
                        for (other_index, old) in previous.iter().enumerate() {
                            let other = committed[other_index].as_ref().unwrap_or(old);
                            if other_index != index && let Some(edge) = other.edge {
                                others[other_index] = Some(race_contact::Body {
                                    edge, offset: other.offset, lateral: other.lane, speed: other.speed,
                                    travel: 0,
                                    mass: race_contact::profile(other_index as u8).4, active: other.started,
                                });
                            }
                        }
                        if state.driving && state.race_player_started
                            && let Some(&edge) = state.route.front()
                        {
                            others[3] = Some(race_contact::Body {
                                edge, offset: state.offset, lateral: state.lateral, speed: state.speed, travel: 0,
                                mass: race_contact::profile(state.race_physics.unwrap_or(0)).4, active: true,
                            });
                        }
                        let mut hit = race_contact::sweep(moving, wanted, rival.lane, &others, r.car_width);
                        // 先处理的车辆占住已走到的后继边，后来车辆按稳定 ID 让行。
                        let mut linked = [None; 4];
                        for (other_index, old) in previous.iter().enumerate() {
                            if other_index == index { continue; }
                            let other = committed[other_index].as_ref().unwrap_or(old);
                            if let Some(edge) = other.edge {
                                linked[other_index] = Some(race_contact::Body {
                                    edge, offset: other.offset, lateral: other.lane, speed: other.speed,
                                    travel: 0, mass: race_contact::profile(other_index as u8).4,
                                    active: other.started,
                                });
                            }
                        }
                        linked[3] = others[3];
                        let waiting_player = state.driving && state.race_player_started
                            && state.route.is_empty() && state.node == e.to;
                        let waiting_rival = previous.iter().enumerate().any(|(i, old)| {
                            if i == index { return false; }
                            let other = committed[i].as_ref().unwrap_or(old);
                            other.started && other.edge.is_none() && other.node == e.to
                        });
                        if waiting_player || waiting_rival || linked.iter().flatten()
                            .any(|other| other.active && race_contact::connected(r, id, other.edge))
                        {
                            let gate = if id == r.checkpoints[rival.gate] {
                                (rival.gate + 1) % r.checkpoints.len()
                            } else { rival.gate };
                            let table = if restricted {
                                cached(&mut self.dynamic, r, &state.graph, &self.incoming, gate, Some(state))
                            } else {
                                cached(&mut self.distance, r, &state.graph, &self.incoming, gate, None)
                            };
                            if let Some(next) = next_edge(r, state, e.to, gate, &table) {
                                for (other_index, old) in previous.iter().enumerate() {
                                    if other_index == index || linked[other_index].is_some() { continue; }
                                    let other = committed[other_index].as_ref().unwrap_or(old);
                                    if !other.started || other.edge.is_some() || other.node != e.to { continue; }
                                    let table = if restricted {
                                        cached(&mut self.dynamic, r, &state.graph, &self.incoming, other.gate, Some(state))
                                    } else {
                                        cached(&mut self.distance, r, &state.graph, &self.incoming, other.gate, None)
                                    };
                                    if next_edge(r, state, other.node, other.gate, &table) == Some(next) {
                                        linked[other_index] = Some(race_contact::Body {
                                            edge: next, offset: 0, lateral: other.lane, speed: other.speed,
                                            travel: 0, mass: race_contact::profile(other_index as u8).4, active: true,
                                        });
                                    }
                                }
                                if waiting_player {
                                    linked[3] = Some(race_contact::Body {
                                        edge: next, offset: 0, lateral: state.lateral, speed: state.speed,
                                        travel: 0, mass: race_contact::profile(state.race_physics.unwrap_or(0)).4,
                                        active: true,
                                    });
                                }
                                for (other_index, body) in linked.iter().enumerate() {
                                    if let Some(body) = body.filter(|body| body.edge == next)
                                        && race_contact::connected(r, id, next)
                                    {
                                        hit = race_contact::nearest(hit, race_contact::linked(
                                            moving, wanted, rival.lane, body, length, r.car_width, other_index,
                                        ));
                                    }
                                }
                            }
                        }
                        if let Some(hit) = hit {
                            if state.dynamics_active {
                                let magnitude = hit.impulse;
                                self.damage_event[index + 1] = self.damage_event[index + 1].saturating_add(magnitude);
                                let target = if hit.other == 3 { 0 } else { hit.other + 1 };
                                self.damage_event[target] = self.damage_event[target].saturating_add(magnitude / 2);
                            }
                            step = hit.distance;
                            rival.lane = hit.lateral;
                            rival.speed = hit.speed;
                            collision = true;
                            if hit.other == 3 {
                                self.player_impact = Some(self.player_impact.unwrap_or(state.speed)
                                    .max(hit.other_speed).min(u32::from(r.max_speed) * 120 / 100 + u32::from(state.bonus)));
                                if hit.side != 0 { self.player_side = hit.side; }
                            } else {
                                pending_speed[hit.other] = pending_speed[hit.other].max(hit.other_speed);
                                if hit.side != 0 { pending_side[hit.other] = hit.side; }
                            }
                        }
                    }
                    if step > 0 {
                        rival.started = true;
                    }
                    if step < wanted && !collision {
                        rival.speed = step;
                    }
                    rival.offset += step;
                    left = if step < wanted || collision { 0 } else { left - step };
                    if rival.offset < length {
                        break;
                    }
                    rival.node = e.to;
                    rival.offset = 0;
                    rival.edge = None;
                    rival.previous_edge = Some(id);
                    if id == r.checkpoints[rival.gate] {
                        rival.gate += 1;
                        if rival.gate == r.checkpoints.len() {
                            rival.gate = 0;
                            rival.laps = rival.laps.saturating_add(1);
                            if state.cup.is_some() && !self.finish_order.contains(&(index + 1)) {
                                self.finish_order.push(index + 1);
                            }
                            if state.cup.is_some() { break; }
                        }
                    }
                }
                committed[index] = Some(rival.clone());
            }
            for (i, rival) in self.rivals.iter_mut().enumerate() {
                rival.speed = rival.speed.max(pending_speed[i]).min(u32::from(r.max_speed) * 120 / 100);
                if pending_side[i] != 0 && let Some(id) = rival.edge {
                    let half = i32::from(r.edges[id as usize].width.saturating_sub(r.car_width)) / 2;
                    rival.lane = (rival.lane + i32::from(pending_side[i]) * (i32::from(r.car_width) / 5).max(1))
                        .clamp(-half, half);
                }
            }
        }
        for (i, rival) in self.rivals.iter().enumerate() {
            let distance = cached(
                &mut self.distance,
                r,
                &state.graph,
                &self.incoming,
                rival.gate,
                None,
            );
            self.scores[i] = score(
                r,
                &state.graph,
                &distance,
                rival.laps,
                rival.gate,
                rival.node,
                rival.edge,
                rival.offset,
            );
        }
    }

    pub(super) fn standings(&self) -> (usize, usize) {
        // 同进度由玩家先行，顺序稳定，不因绘制顺序变化。
        (
            1 + self
                .scores
                .iter()
                .filter(|score| **score > self.player)
                .count(),
            4,
        )
    }

    pub(super) fn cup_order(&self) -> [usize; 4] {
        let mut rest = [0usize, 1, 2, 3];
        let score = |id: usize| if id == 0 { self.player } else { self.scores[id - 1] };
        rest.sort_by(|&a, &b| score(b).cmp(&score(a)).then(a.cmp(&b)));
        let mut order = [0; 4];
        let mut count = 0;
        for id in self.finish_order.iter().copied().chain(rest) {
            if order[..count].contains(&id) { continue; }
            order[count] = id;
            count += 1;
            if count == 4 { break; }
        }
        order
    }

    pub(super) fn positions(&self, r: &Rules, graph: &Graph) -> Vec<[f64; 3]> {
        self.rivals
            .iter()
            .enumerate()
            .filter_map(|(index, rival)| {
                // 同位待发车辆只画队首；实际状态和名次仍按各自车辆计算。
                if !rival.started
                    && self.rivals[..index].iter().any(|other| {
                        !other.started
                            && other.node == rival.node
                            && other.edge == rival.edge
                            && other.offset == rival.offset
                            && other.lane == rival.lane
                    })
                {
                    return None;
                }
                let mut p = r.nodes.get(rival.node as usize)?.position.map(f64::from);
                if let Some(id) = rival.edge {
                    let edge = r.edges.get(id as usize)?;
                    let end = r.nodes.get(edge.to as usize)?.position.map(f64::from);
                    let length = *graph.length.get(id as usize)?;
                    if length == 0 {
                        return None;
                    }
                    let t = f64::from(rival.offset.min(length)) / f64::from(length);
                    let dx = end[0] - p[0];
                    let dz = end[2] - p[2];
                    for axis in 0..3 {
                        p[axis] += (end[axis] - p[axis]) * t;
                    }
                    let flat = dx.hypot(dz);
                    if flat > 0. {
                        let side = f64::from(rival.lane.clamp(
                            -i32::from(edge.width.saturating_sub(r.car_width)) / 2,
                            i32::from(edge.width.saturating_sub(r.car_width)) / 2,
                        ));
                        let mut normal = [-dz / flat, dx / flat];
                        if let Some(old) =
                            rival.previous_edge.and_then(|id| r.edges.get(id as usize))
                            && let (Some(a), Some(b)) =
                                (r.nodes.get(old.from as usize), r.nodes.get(old.to as usize))
                        {
                            let ox = f64::from(b.position[0]) - f64::from(a.position[0]);
                            let oz = f64::from(b.position[2]) - f64::from(a.position[2]);
                            let length = ox.hypot(oz);
                            if length > 0. {
                                // 转弯后从旧切线渐变到新切线，减少节点处的侧向跳变。
                                let blend = (f64::from(rival.offset) / 1600.).min(1.);
                                normal = [
                                    (-oz / length) * (1. - blend) + normal[0] * blend,
                                    (ox / length) * (1. - blend) + normal[1] * blend,
                                ];
                            }
                        }
                        p[0] += side * normal[0];
                        p[2] += side * normal[1];
                    }
                } else if let Some(old) =
                    rival.previous_edge.and_then(|id| r.edges.get(id as usize))
                    && let (Some(a), Some(b)) =
                        (r.nodes.get(old.from as usize), r.nodes.get(old.to as usize))
                {
                    // 恰好停在节点的帧仍保持上一段切线的车道，避免瞬间回中再弹出。
                    let dx = f64::from(b.position[0]) - f64::from(a.position[0]);
                    let dz = f64::from(b.position[2]) - f64::from(a.position[2]);
                    let length = dx.hypot(dz);
                    if length > 0. {
                        let half = i32::from(old.width.saturating_sub(r.car_width)) / 2;
                        let side = f64::from(rival.lane.clamp(-half, half));
                        p[0] -= side * dz / length;
                        p[2] += side * dx / length;
                    }
                }
                Some(p)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::road::{Action, State};

    fn track() -> Rules {
        let (mut r, _) = super::super::sample();
        r.nodes.truncate(4);
        r.edges.truncate(4);
        // 四槽路面可同时容纳中线玩家与三个独立对手。
        for edge in &mut r.edges {
            edge.width = 10000;
        }
        for (node, at) in
            r.nodes
                .iter_mut()
                .zip([[0, 0, 0], [20000, 0, 0], [20000, 0, 20000], [0, 0, 20000]])
        {
            node.position = at;
        }
        r.checkpoints = vec![0, 1, 2, 3];
        r.driving = true;
        r.max_speed = 100;
        r.acceleration = 10;
        r.brake = 10;
        r
    }

    fn connected_track() -> Rules {
        let mut r = track();
        let mut extra = r.nodes[0].clone();
        extra.position = [-10000, 0, 0];
        r.nodes.push(extra);
        for (node, at) in r.nodes.iter_mut().zip([
            [0, 0, 0], [10000, 0, 0], [20000, 0, 0],
            [20000, 0, 10000], [-10000, 0, 0],
        ]) { node.position = at; }
        let template = r.edges[0].clone();
        r.edges = (0..5).map(|i| {
            let mut edge = template.clone();
            edge.from = i;
            edge.to = (i + 1) % 5;
            edge
        }).collect();
        r.checkpoints = vec![0, 4];
        r.max_speed = 1000;
        r
    }

    fn step(s: &mut State, r: &Rules, throttle: i16) {
        if s.route.is_empty() {
            s.apply(
                r,
                &Action::Take {
                    edge: s.next_gate as u16,
                },
            )
            .unwrap();
        }
        s.apply(
            r,
            &Action::Tick {
                throttle,
                steer: 0,
                drift: false,
            },
        )
        .unwrap();
    }

    #[test]
    fn opponents_advance_on_real_ticks_and_player_can_catch_up() {
        let r = track();
        let mut s = State::start(&r).unwrap();
        assert_eq!(s.standings(), Some((1, 4)));
        for _ in 0..20 {
            step(&mut s, &r, 0);
        }
        assert_eq!(s.standings(), Some((4, 4)));
        let positions = s.rival_positions(&r);
        assert_eq!(positions.len(), 3);
        assert!(positions[0][0] < positions[1][0] && positions[1][0] < positions[2][0]);
        let mut overtook = false;
        for _ in 0..1000 {
            step(&mut s, &r, 1000);
            if s.standings().unwrap().0 < 4 {
                overtook = true;
                break;
            }
        }
        assert!(overtook);
    }

    #[test]
    fn closed_gate_stops_rivals_and_unblocking_replans_without_teleport() {
        let r = track();
        let mut s = State::start(&r).unwrap();
        s.apply(
            &r,
            &Action::Closure {
                edge: 0,
                closed: true,
            },
        )
        .unwrap();
        // 测试独立固定步：闭合目标门时无合法路径，三个对手不应越线或加圈。
        let mut race = s.race.take().unwrap();
        for _ in 0..70 {
            race.update(&r, &s, true, false);
        }
        assert!(
            race.rivals
                .iter()
                .all(|a| a.node == 0 && a.offset == 0 && a.laps == 0)
        );
        s.closed.remove(&0);
        race.update(&r, &s, false, true);
        race.update(&r, &s, true, false);
        assert!(
            race.rivals
                .iter()
                .all(|a| a.edge == Some(0) && a.offset > 0)
        );
        let before = race.positions(&r, &s.graph);
        s.closed.insert(0);
        race.update(&r, &s, true, true);
        assert_eq!(before, race.positions(&r, &s.graph));
        assert!(race.rivals.iter().all(|a| a.laps == 0 && a.gate == 0));
    }

    #[test]
    fn old_serialization_and_action_replay_remain_stable() {
        let r = track();
        let mut a = State::start(&r).unwrap();
        let mut b = State::start(&r).unwrap();
        for tick in 0..120 {
            step(&mut a, &r, if tick < 10 { 0 } else { 1000 });
            step(&mut b, &r, if tick < 10 { 0 } else { 1000 });
            assert_eq!(a.rival_positions(&r), b.rival_positions(&r));
            assert_eq!(a.standings(), b.standings());
        }
        let json = serde_json::to_value(&a).unwrap();
        assert!(json.get("race").is_none());
        assert!(json.get("graph").is_none());
        assert_eq!(
            serde_json::to_value(a).unwrap(),
            serde_json::to_value(b).unwrap()
        );
        let mut city = r;
        city.checkpoints.clear();
        let state = State::start(&city).unwrap();
        assert_eq!(state.standings(), None);
        assert!(state.rival_positions(&city).is_empty());
    }

    #[test]
    fn lane_centers_fit_road_and_narrow_road_follows_leader() {
        let mut r = track();
        let e = &r.edges[0];
        let (wide, n) = lanes(&r, e);
        assert_eq!(n, 4);
        for lane in &wide[..n] {
            assert!(lane.abs() + i32::from(r.car_width) / 2 <= i32::from(e.width) / 2);
        }
        for pair in wide[..n].windows(2) {
            assert!(pair[1] - pair[0] >= i32::from(r.car_width));
        }
        r.edges[0].width = r.car_width;
        assert_eq!(lanes(&r, &r.edges[0]).1, 1);
        let state = State::start(&r).unwrap();
        let mut cars = state.race.as_ref().unwrap().rivals.clone();
        cars[0].offset = 1000;
        cars[1].offset = 3500;
        cars[2].offset = 15000;
        let mut follower = cars[0].clone();
        assert_eq!(
            lane_and_step(&r, &state, &cars, 0, &mut follower, 0, 100),
            0
        );
        assert_eq!(follower.lane, 0);
        cars[1].offset = 10000;
        assert_eq!(
            lane_and_step(&r, &state, &cars, 0, &mut follower, 0, 100),
            100
        );
    }

    #[test]
    fn open_lane_allows_bounded_lane_change_and_overtake() {
        let r = track();
        let state = State::start(&r).unwrap();
        let mut cars = state.race.as_ref().unwrap().rivals.clone();
        cars[0].offset = 4000;
        cars[1].offset = 5000;
        cars[1].lane = cars[0].lane;
        cars[2].offset = 15000;
        let mut follower = cars[0].clone();
        let start = follower.lane;
        let mut able_to_pass = false;
        for _ in 0..30 {
            let old = follower.lane;
            let step = lane_and_step(&r, &state, &cars, 0, &mut follower, 0, 100);
            assert!((follower.lane - old).abs() <= i32::from(r.car_width) / 20);
            assert!(follower.lane.abs() <= i32::from(r.edges[0].width - r.car_width) / 2);
            able_to_pass |= step > 0;
        }
        assert_ne!(follower.lane, start);
        assert!(able_to_pass);
    }

    #[test]
    fn turn_keeps_lane_at_shared_node_and_replay_keeps_order() {
        let r = track();
        let mut s = State::start(&r).unwrap();
        let mut race = s.race.take().unwrap();
        // 同一实际节点两侧取极限位置，不能在转弯时瞬间回到道路中心。
        race.rivals[0].node = 0;
        race.rivals[0].edge = Some(0);
        race.rivals[0].previous_edge = None;
        race.rivals[0].offset = s.graph.length[0];
        let before = race.positions(&r, &s.graph)[0];
        race.rivals[0].node = 1;
        race.rivals[0].edge = Some(1);
        race.rivals[0].previous_edge = Some(0);
        race.rivals[0].offset = 0;
        let after = race.positions(&r, &s.graph)[0];
        assert!(before.iter().zip(after).all(|(a, b)| (*a - b).abs() < 1e-6));

        let mut a = State::start(&r).unwrap();
        let mut b = State::start(&r).unwrap();
        for tick in 0..100 {
            step(&mut a, &r, if tick < 10 { 0 } else { 1000 });
            step(&mut b, &r, if tick < 10 { 0 } else { 1000 });
            assert_eq!(a.rival_positions(&r), b.rival_positions(&r));
            assert_eq!(a.standings(), b.standings());
        }
    }

    #[test]
    fn maximum_gate_count_keeps_only_four_shared_tables() {
        let mut r = track();
        let node = r.nodes[0].clone();
        let edge = r.edges[0].clone();
        r.nodes = (0..1024)
            .map(|i| {
                let mut n = node.clone();
                n.position = [i * 100, 0, 0];
                n
            })
            .collect();
        r.edges = (0..1024)
            .map(|i| {
                let mut e = edge.clone();
                e.from = i as u16;
                e.to = ((i + 1) % 1024) as u16;
                e
            })
            .collect();
        r.checkpoints = (0..1024).map(|i| i as u16).collect();
        let graph = Graph::build(&r).unwrap();
        let mut race = Race::new(&r, &graph).unwrap();
        let first = cached(&mut race.distance, &r, &graph, &race.incoming, 0, None);
        let shared = cached(&mut race.distance, &r, &graph, &race.incoming, 0, None);
        assert!(Arc::ptr_eq(&first, &shared));
        for gate in 1..8 {
            cached(&mut race.distance, &r, &graph, &race.incoming, gate, None);
            assert!(race.distance.len() <= 4);
        }
        assert!(race.distance.iter().all(|(_, table)| table.len() == 1024));
    }

    #[test]
    fn narrow_start_releases_one_car_and_does_not_draw_duplicates() {
        let mut r = track();
        r.edges[0].width = r.car_width;
        let mut state = State::start(&r).unwrap();
        let mut race = state.race.take().unwrap();
        assert_eq!(race.positions(&r, &state.graph).len(), 1);
        race.update(&r, &state, true, false);
        assert!(race.rivals[0].started && race.rivals[0].offset > 0);
        assert!(!race.rivals[1].started && !race.rivals[2].started);
        assert_eq!(race.positions(&r, &state.graph).len(), 2);
        for _ in 0..500 {
            race.update(&r, &state, true, false);
        }
        assert!(race.rivals.iter().all(|car| car.started));
    }

    #[test]
    fn topology_change_discards_cached_detour_and_honours_closure() {
        let mut r = track();
        r.checkpoints = vec![0, 3];
        let mut bypass = r.edges[1].clone();
        bypass.from = 1;
        bypass.to = 3;
        let bypass_id = r.edges.len() as u16;
        r.edges.push(bypass);
        let mut state = State::start(&r).unwrap();
        let mut race = state.race.take().unwrap();
        state.closed.insert(1);
        let blocked = cached(
            &mut race.dynamic,
            &r,
            &state.graph,
            &race.incoming,
            1,
            Some(&state),
        );
        assert_eq!(next_edge(&r, &state, 1, 1, &blocked), Some(bypass_id));
        state.closed.insert(bypass_id);
        race.update(&r, &state, false, true);
        let all_blocked = cached(
            &mut race.dynamic,
            &r,
            &state.graph,
            &race.incoming,
            1,
            Some(&state),
        );
        assert_eq!(next_edge(&r, &state, 1, 1, &all_blocked), None);
        state.closed.remove(&1);
        race.update(&r, &state, false, true);
        let reopened = cached(
            &mut race.dynamic,
            &r,
            &state.graph,
            &race.incoming,
            1,
            Some(&state),
        );
        assert_eq!(next_edge(&r, &state, 1, 1, &reopened), Some(1));
    }

    #[test]
    fn enabled_player_hits_started_rival_and_transfers_momentum() {
        let mut r = track();
        r.max_speed = 1000;
        let mut state = State::start(&r).unwrap();
        state.apply(&r, &Action::RacePhysics { driver: 0 }).unwrap();
        state.node = 0;
        state.route.push_back(0);
        state.offset = 1000;
        state.speed = 500;
        state.race_player_started = true;
        let race = state.race.as_mut().unwrap();
        race.rivals[0].edge = Some(0);
        race.rivals[0].offset = 5000;
        race.rivals[0].lane = 0;
        race.rivals[0].speed = 0;
        race.rivals[0].started = true;
        state.advance(&r, 500, 0, false).unwrap();
        assert_eq!(state.offset, 1400);
        assert!(state.speed < 500);
        assert!(state.race.as_ref().unwrap().rivals[0].speed > 0);
        assert_eq!(state.laps, 0);
    }

    #[test]
    fn versioned_start_race_records_actual_contact_damage_for_both_cars() {
        let mut r = track();
        r.max_speed = 1000;
        let mut state = State::start(&r).unwrap();
        state.apply(&r, &Action::StartRaceV2 { edge: 0, driver: 0 }).unwrap();
        state.offset = 1000;
        state.speed = 500;
        state.race_player_started = true;
        let rival = &mut state.race.as_mut().unwrap().rivals[0];
        rival.edge = Some(0);
        rival.offset = 5000;
        rival.lane = 0;
        rival.speed = 0;
        rival.started = true;
        state.advance(&r, 500, 0, false).unwrap();
        let data = state.race_telemetry().unwrap();
        assert!(data.damage[0] > 0 && data.damage[1] > 0);
        assert_eq!((data.damage[2], data.damage[3]), (0, 0));
    }

    #[test]
    fn player_stops_before_linked_car_and_gate_only_counts_after_crossing() {
        let r = connected_track();
        for (current, next, gate, after_lap) in [(0u16, 1u16, 0usize, 0u32), (4, 0, 1, 1)] {
            let mut state = State::start(&r).unwrap();
            state.apply(&r, &Action::RacePhysics { driver: 0 }).unwrap();
            state.node = r.edges[current as usize].from;
            state.next_gate = gate;
            state.route.push_back(current);
            state.route.push_back(next);
            state.offset = 9400;
            state.speed = 500;
            state.race_player_started = true;
            let race = state.race.as_mut().unwrap();
            race.rivals[0].node = r.edges[next as usize].from;
            race.rivals[0].edge = Some(next);
            race.rivals[0].offset = 3200;
            race.rivals[0].lane = 0;
            race.rivals[0].speed = 0;
            race.rivals[0].started = true;
            state.advance(&r, 500, 0, false).unwrap();
            assert_eq!((state.node, state.offset, state.next_gate, state.laps),
                (r.edges[current as usize].from, 9600, gate, 0));
            let rival = &mut state.race.as_mut().unwrap().rivals[0];
            rival.offset = 5000;
            rival.speed = 0;
            state.speed = 1000;
            state.advance(&r, 1000, 0, false).unwrap();
            assert_eq!((state.node, state.offset, state.laps),
                (r.edges[current as usize].to, 600, after_lap));
        }
    }

    #[test]
    fn unique_next_edge_is_checked_but_closed_successor_is_not_used() {
        let r = connected_track();
        let mut state = State::start(&r).unwrap();
        state.apply(&r, &Action::RacePhysics { driver: 0 }).unwrap();
        state.route.push_back(0);
        state.offset = 9400;
        state.speed = 500;
        state.race_player_started = true;
        let rival = &mut state.race.as_mut().unwrap().rivals[0];
        rival.node = 1;
        rival.edge = Some(1);
        rival.offset = 3200;
        rival.lane = 0;
        rival.speed = 0;
        rival.started = true;
        let mut closed = state.clone();
        state.advance(&r, 500, 0, false).unwrap();
        assert_eq!(state.offset, 9600);
        closed.closed.insert(1);
        closed.advance(&r, 500, 0, false).unwrap();
        assert_eq!(closed.offset, 9900);
        assert_eq!(closed.race.as_ref().unwrap().rivals[0].speed, 0);
    }

    #[test]
    fn simultaneous_cars_keep_spacing_across_linked_edges() {
        let mut r = connected_track();
        r.max_speed = 10000;
        r.acceleration = 10000;
        let mut state = State::start(&r).unwrap();
        state.apply(&r, &Action::RacePhysics { driver: 0 }).unwrap();
        let mut race = state.race.take().unwrap();
        // 为容纳三辆同道车辆扩展首段；不同车辆同一步均尝试驶向下一段。
        // 台账是合成帧，启动重叠和玩家本体不参与本测试。
        race.rivals[0].node = 0;
        race.rivals[0].edge = Some(0);
        race.rivals[0].offset = 9500;
        race.rivals[0].lane = 0;
        race.rivals[0].speed = 9000;
        race.rivals[0].started = true;
        race.rivals[1].node = 0;
        race.rivals[1].edge = Some(0);
        race.rivals[1].offset = 5900;
        race.rivals[1].lane = 0;
        race.rivals[1].speed = 9000;
        race.rivals[1].started = true;
        race.rivals[2].node = 0;
        race.rivals[2].edge = Some(0);
        race.rivals[2].offset = 2300;
        race.rivals[2].lane = 0;
        race.rivals[2].speed = 9000;
        race.rivals[2].started = true;
        race.update(&r, &state, true, false);
        let distance = |car: &Rival| match car.edge {
            Some(0) => u64::from(car.offset),
            Some(1) => 10000 + u64::from(car.offset),
            _ if car.node == 1 && car.edge.is_none() => 10000,
            _ => panic!("车辆不应穿过第二个节点"),
        };
        let places = race.rivals.each_ref().map(distance);
        assert!(places[0] >= places[1] + 3600);
        assert!(places[1] >= places[2] + 3600);
        assert!(race.rivals.iter().all(|car| car.laps == 0));
    }

    #[test]
    fn legacy_race_does_not_enable_new_contacts() {
        let mut r = track();
        r.max_speed = 1000;
        let mut state = State::start(&r).unwrap();
        state.route.push_back(0);
        state.offset = 1000;
        state.speed = 500;
        state.race_player_started = true;
        let race = state.race.as_mut().unwrap();
        race.rivals[0].edge = Some(0);
        race.rivals[0].offset = 5000;
        race.rivals[0].lane = 0;
        race.rivals[0].speed = 0;
        race.rivals[0].started = true;
        state.advance(&r, 500, 0, false).unwrap();
        assert_eq!((state.offset, state.speed), (1500, 500));
        assert_eq!(state.race.as_ref().unwrap().rivals[0].speed, 0);
    }

    #[test]
    fn enabled_rival_can_hit_player_and_other_rivals() {
        let mut r = track();
        r.max_speed = 1000;
        let mut state = State::start(&r).unwrap();
        state.apply(&r, &Action::RacePhysics { driver: 0 }).unwrap();
        state.route.push_back(0);
        state.offset = 3800;
        state.lateral = 0;
        state.speed = 0;
        state.race_player_started = true;
        let mut race = state.race.take().unwrap();
        race.rivals[0].edge = Some(0);
        race.rivals[0].offset = 0;
        race.rivals[0].lane = 0;
        race.rivals[0].speed = 700;
        race.rivals[0].started = true;
        race.update(&r, &state, true, false);
        assert!(race.take_player_impact().unwrap().0 > 0);
        assert!(race.rivals[0].speed < 700);

        state.race_player_started = false;
        race.rivals[0].edge = Some(0);
        race.rivals[0].offset = 0;
        race.rivals[0].lane = 0;
        race.rivals[0].speed = 700;
        race.rivals[1].edge = Some(0);
        race.rivals[1].offset = 3800;
        race.rivals[1].lane = 0;
        race.rivals[1].speed = 0;
        race.rivals[1].started = true;
        race.update(&r, &state, true, false);
        assert!(race.rivals[0].speed < 700);
        assert!(race.rivals[1].speed > 10);
    }

    #[test]
    fn noncontiguous_gates_preserve_progress_and_rank_across_target_edge() {
        let mut r = track();
        // 四段分别为 6000、8000、10000、16000 毫米；门序号 1 实际对应边 3。
        for (node, position) in
            r.nodes
                .iter_mut()
                .zip([[0, 0, 0], [6000, 0, 0], [6000, 0, 8000], [0, 0, 16000]])
        {
            node.position = position;
        }
        r.checkpoints = vec![0, 3];
        let graph = Graph::build(&r).unwrap();
        assert_eq!(graph.length, vec![6000, 8000, 10000, 16000]);
        let table = distances(&r, &graph, &incoming(&r, &graph), 1, None);
        assert_eq!((table[1], table[2], table[3]), (34000, 26000, 16000));

        let before = score(&r, &graph, &table, 0, 1, 2, Some(2), 9999);
        let end = score(&r, &graph, &table, 0, 1, 2, Some(2), 10000);
        let start = score(&r, &graph, &table, 0, 1, 3, Some(3), 0);
        let after = score(&r, &graph, &table, 0, 1, 3, Some(3), 1);
        assert!(before < end);
        assert_eq!(end, start);
        assert!(start < after);

        // 同一边界两种表示应给出同一名次；真正前进后才发生超越。
        let mut race = Race::new(&r, &graph).unwrap();
        race.player = end;
        race.scores = [before, (0, 0, 0), (0, 0, 0)];
        assert_eq!(race.standings(), (1, 4));
        race.scores[0] = start;
        assert_eq!(race.standings(), (1, 4));
        race.scores[0] = after;
        assert_eq!(race.standings(), (2, 4));

        // 真实更新路径中，同一对手停在分段边界，玩家跨边界时名次只变化一次。
        let mut state = State::start(&r).unwrap();
        let mut race = state.race.take().unwrap();
        state.next_gate = 1;
        state.node = 2;
        state.route.clear();
        state.route.push_back(2);
        state.offset = 9999;
        race.rivals[0].node = 3;
        race.rivals[0].edge = Some(3);
        race.rivals[0].gate = 1;
        race.rivals[0].offset = 0;
        race.update(&r, &state, false, false);
        assert_eq!(race.player, before);
        assert_eq!(race.standings(), (2, 4));
        state.offset = 10000;
        race.update(&r, &state, false, false);
        assert_eq!(race.player, end);
        assert_eq!(race.standings(), (1, 4));
        state.node = 3;
        state.route.clear();
        state.route.push_back(3);
        state.offset = 0;
        race.update(&r, &state, false, false);
        assert_eq!(race.player, start);
        assert_eq!(race.standings(), (1, 4));
    }
}
