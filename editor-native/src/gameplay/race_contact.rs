//! 实际有向路段及明确相连直线路段的有界接触；不把投影相交当作相撞。
use super::Rules;

#[derive(Clone, Copy, Debug)]
pub(super) struct Body {
    pub edge: u16,
    pub offset: u32,
    pub lateral: i32,
    pub speed: u32,
    // 目标在本次比较中尚未走完的预计距离；玩家已先更新时为零。
    pub travel: u32,
    pub mass: u32,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Impact {
    pub other: usize,
    pub distance: u32,
    pub lateral: i32,
    pub speed: u32,
    pub other_speed: u32,
    pub side: i8,
    // 与停车限位分离，已有重叠不会被当作新的碰撞损伤。
    pub impulse: u32,
}

// 三种驾驶设定固定为整数比例，避免存档回放依赖浮点或设备帧率。
pub(super) fn profile(id: u8) -> (u32, u32, u32, u32, u32) {
    match id {
        1 => (115, 95, 96, 110, 90),
        2 => (90, 110, 108, 90, 115),
        _ => (100, 100, 100, 100, 100),
    }
}

// 只承认共享同一节点、同层且同向共线的真实后继边；桥下重合与拐弯不投影近似。
pub(super) fn connected(r: &Rules, before: u16, after: u16) -> bool {
    let (Some(a), Some(b)) = (r.edges.get(before as usize), r.edges.get(after as usize)) else {
        return false;
    };
    if a.to != b.from || before == after {
        return false;
    }
    let (Some(start), Some(joint), Some(end)) = (
        r.nodes.get(a.from as usize),
        r.nodes.get(a.to as usize),
        r.nodes.get(b.to as usize),
    ) else {
        return false;
    };
    if start.layer != joint.layer || joint.layer != end.layer || a.ramp || b.ramp {
        return false;
    }
    let dx1 = i128::from(joint.position[0]) - i128::from(start.position[0]);
    let dy1 = i128::from(joint.position[1]) - i128::from(start.position[1]);
    let dz1 = i128::from(joint.position[2]) - i128::from(start.position[2]);
    let dx2 = i128::from(end.position[0]) - i128::from(joint.position[0]);
    let dy2 = i128::from(end.position[1]) - i128::from(joint.position[1]);
    let dz2 = i128::from(end.position[2]) - i128::from(joint.position[2]);
    dx1 * dz2 == dz1 * dx2
        && dx1 * dy2 == dy1 * dx2
        && dz1 * dy2 == dy1 * dz2
        && dx1 * dx2 + dz1 * dz2 > 0
}

// 已明确选择后继边时，将前车里程展开到当前边的末端之后，不做世界坐标投影。
pub(super) fn linked(
    moving: Body,
    distance: u32,
    lateral: i32,
    other: Body,
    edge_length: u32,
    width: u16,
    index: usize,
) -> Option<Impact> {
    if !moving.active || !other.active || moving.offset > edge_length {
        return None;
    }
    let breadth = i64::from(width);
    let before = i64::from(moving.lateral) - i64::from(other.lateral);
    let after = i64::from(lateral) - i64::from(other.lateral);
    if before.abs() >= breadth && after.abs() >= breadth && before.signum() == after.signum() {
        return None;
    }
    let gap = u64::from(edge_length - moving.offset) + u64::from(other.offset);
    let length = u64::from(width) * 2;
    // 已重叠时只阻止继续挤入，不为现有重叠伪造冲量。
    if gap < length {
        return Some(Impact {
            other: index,
            distance: 0,
            lateral: moving.lateral,
            speed: 0,
            other_speed: other.speed,
            side: 0,
            impulse: 0,
        });
    }
    let available = gap - length;
    if u64::from(distance) <= available {
        return None;
    }
    let relative = moving.speed.saturating_sub(other.speed);
    let total = u64::from(moving.mass) + u64::from(other.mass);
    let transfer = (u64::from(relative) * u64::from(moving.mass) / total.max(1)) as u32;
    Some(Impact {
        other: index,
        distance: available.min(u64::from(u32::MAX)) as u32,
        lateral,
        speed: moving.speed.saturating_sub(transfer),
        other_speed: other.speed.saturating_add(transfer / 2),
        side: 0,
        impulse: transfer,
    })
}

pub(super) fn nearest(current: Option<Impact>, candidate: Option<Impact>) -> Option<Impact> {
    match (current, candidate) {
        (Some(a), Some(b)) => Some(if (b.distance, b.other) < (a.distance, a.other) {
            b
        } else {
            a
        }),
        (a, b) => a.or(b),
    }
}

// 各车先读已提交位置，同位出生或已重叠的车不凭空制造碰撞冲量。
// 只处理同一有向边上的追尾和侧擦，跨边路口留给后续明确的拓扑规则。
pub(super) fn sweep(
    moving: Body,
    distance: u32,
    lateral: i32,
    others: &[Option<Body>; 4],
    width: u16,
) -> Option<Impact> {
    if !moving.active {
        return None;
    }
    let breadth = i64::from(width);
    let length = u64::from(width) * 2;
    let mut best: Option<Impact> = None;
    for (index, other) in others.iter().enumerate() {
        let Some(other) = *other else { continue };
        if !other.active || other.edge != moving.edge {
            continue;
        }
        let gap = i64::from(other.offset) - i64::from(moving.offset);
        let lateral_before = i64::from(moving.lateral) - i64::from(other.lateral);
        let lateral_after = i64::from(lateral) - i64::from(other.lateral);
        let overlaps = lateral_before.abs() < breadth
            || lateral_after.abs() < breadth
            || (lateral_before < 0 && lateral_after > 0)
            || (lateral_before > 0 && lateral_after < 0);
        let (permitted, next_lateral, side) = if gap >= length as i64 && overlaps {
            // 目标以其已提交速度前进，避免等速跟车被误判为撞击。
            let available = (gap as u64 - length).saturating_add(u64::from(other.travel));
            if u64::from(distance) <= available {
                continue;
            }
            (
                distance.min(available.min(u64::from(u32::MAX)) as u32),
                lateral,
                0,
            )
        } else if gap.unsigned_abs() < length
            && lateral_before.abs() >= breadth
            // 同一帧横穿整辆车也会碰到靠近起点的车侧。
            && overlaps
        {
            let sign = if lateral_before < 0 { -1 } else { 1 };
            let boundary = (i64::from(other.lateral) + sign * breadth)
                .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            (distance, boundary, -sign as i8)
        } else {
            continue;
        };
        let total = u64::from(moving.mass) + u64::from(other.mass);
        let relative = moving.speed.saturating_sub(other.speed);
        let transfer = (u64::from(relative) * u64::from(moving.mass) / total.max(1)) as u32;
        let hit = Impact {
            other: index,
            distance: permitted,
            lateral: next_lateral,
            speed: moving
                .speed
                .saturating_sub(transfer.max(if side != 0 { 1 } else { 0 })),
            other_speed: other.speed.saturating_add(transfer / 2),
            side,
            impulse: transfer,
        };
        if best.is_none_or(|old| (hit.distance, hit.other) < (old.distance, old.other)) {
            best = Some(hit);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(edge: u16, offset: u32, lateral: i32, speed: u32) -> Body {
        Body {
            edge,
            offset,
            lateral,
            speed,
            travel: speed,
            mass: 100,
            active: true,
        }
    }

    #[test]
    fn rear_contact_transfers_speed_and_equal_speed_does_not_collide() {
        let car = body(2, 0, 0, 500);
        let target = body(2, 2200, 0, 50);
        let hit = sweep(car, 500, 0, &[Some(target), None, None, None], 1000).unwrap();
        assert_eq!(hit.distance, 250);
        assert!(hit.speed < car.speed && hit.other_speed > target.speed);
        assert!(
            sweep(
                car,
                500,
                0,
                &[Some(body(2, 2200, 0, 500)), None, None, None],
                1000
            )
            .is_none()
        );
    }

    #[test]
    fn side_contact_respects_actual_edge_and_start_overlap() {
        let car = body(2, 3000, -1500, 100);
        let target = body(2, 3100, 0, 100);
        let hit = sweep(car, 100, -500, &[Some(target), None, None, None], 1000).unwrap();
        assert_eq!(hit.lateral, -1000);
        assert_eq!(hit.side, 1);
        let cross = sweep(car, 100, 1500, &[Some(target), None, None, None], 1000).unwrap();
        assert_eq!((cross.side, cross.lateral), (1, -1000));
        assert!(
            sweep(
                car,
                100,
                -500,
                &[Some(body(3, 3100, 0, 100)), None, None, None],
                1000
            )
            .is_none()
        );
        assert!(
            sweep(
                body(2, 0, 0, 100),
                100,
                0,
                &[Some(body(2, 0, 0, 0)), None, None, None],
                1000
            )
            .is_none()
        );
        let mut queued = target;
        queued.active = false;
        assert!(sweep(car, 100, -500, &[Some(queued), None, None, None], 1000).is_none());
    }

    #[test]
    fn linked_edges_require_real_same_layer_continuation() {
        let (mut r, _) = super::super::sample();
        r.nodes[0].position = [0, 0, 0];
        r.nodes[1].position = [10000, 0, 0];
        r.nodes[2].position = [20000, 0, 0];
        assert!(connected(&r, 0, 1));
        // 桥下投影与路面相同，但节点、层级不相同。
        r.nodes[4].position = [10000, -500, 0];
        r.nodes[5].position = [20000, -500, 0];
        assert!(!connected(&r, 0, 5));
        assert!(!connected(&r, 0, 7));
        r.nodes[2].layer = -1;
        r.edges[1].ramp = true;
        assert!(!connected(&r, 0, 1));
        r.nodes[2].layer = 0;
        r.edges[1].ramp = false;
        r.nodes[2].position[1] = 500;
        assert!(!connected(&r, 0, 1));
    }

    #[test]
    fn linked_gap_is_bounded_without_wrapping_and_existing_overlap_has_no_impulse() {
        let car = body(2, u32::MAX - 4000, 0, 1000);
        let target = body(3, 200, 0, 0);
        let hit = linked(car, 1000, 0, target, u32::MAX, 1800, 1).unwrap();
        assert_eq!((hit.distance, hit.other), (600, 1));
        assert!(hit.speed < car.speed && hit.other_speed > target.speed);
        let overlap = linked(
            body(2, 9900, 0, 500),
            500,
            0,
            body(3, 100, 0, 0),
            10000,
            1800,
            0,
        )
        .unwrap();
        assert_eq!(
            (overlap.distance, overlap.speed, overlap.other_speed),
            (0, 0, 0)
        );
        let mut unstarted = target;
        unstarted.active = false;
        assert!(linked(car, 1000, 0, unstarted, u32::MAX, 1800, 1).is_none());
    }
}
