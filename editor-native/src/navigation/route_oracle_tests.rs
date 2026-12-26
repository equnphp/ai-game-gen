use super::*;

// 小图参考解使用线性选择的 Dijkstra，不调用被测搜索或启发式。
fn shortest_cost(
    size: Cell,
    costs: &[u8],
    start: Cell,
    goal: Cell,
    diagonal: bool,
    access: &[Access],
    initial_key: bool,
) -> Option<usize> {
    let (width, height) = size;
    let count = width * height;
    if start.0 >= width || start.1 >= height || goal.0 >= width || goal.1 >= height {
        return None;
    }
    let index = |cell: Cell| cell.1 * width + cell.0;
    let kind = |cell: Cell| access.get(index(cell)).copied().unwrap_or(Access::Open);
    if costs[index(start)] == 0 || costs[index(goal)] == 0 {
        return None;
    }
    let keyed = !access.is_empty() && (initial_key || kind(start) == Access::Key);
    if !keyed && kind(start) == Access::Locked {
        return None;
    }
    let mut distances = vec![usize::MAX; count * 2];
    let mut visited = vec![false; count * 2];
    distances[index(start) + count * usize::from(keyed)] = 0;
    loop {
        let current = (0..distances.len())
            .filter(|&i| !visited[i] && distances[i] != usize::MAX)
            .min_by_key(|&i| distances[i]);
        let Some(current) = current else { return None };
        visited[current] = true;
        let from = (current % count % width, current % count / width);
        let key = current >= count;
        if from == goal {
            return Some(distances[current]);
        }
        // 枚举整张小图上的候选终点，独立判断邻接和角落。
        for y in 0..height {
            for x in 0..width {
                let next = (x, y);
                let dx = from.0.abs_diff(x);
                let dy = from.1.abs_diff(y);
                if dx > 1 || dy > 1 || dx + dy == 0 || (!diagonal && dx + dy != 1) {
                    continue;
                }
                let blocked = |p: Cell| costs[index(p)] == 0 || (!key && kind(p) == Access::Locked);
                if blocked(next)
                    || (dx == 1 && dy == 1 && (blocked((x, from.1)) || blocked((from.0, y))))
                {
                    continue;
                }
                let next_key = key || (!access.is_empty() && kind(next) == Access::Key);
                let target = index(next) + count * usize::from(next_key);
                let step = if dx == 1 && dy == 1 { 14 } else { 10 };
                distances[target] = distances[target]
                    .min(distances[current] + step * usize::from(costs[index(next)]));
            }
        }
    }
}

// 校验被测路径每一步的合法性和实际代价，避免只比较是否可达。
fn path_cost(
    path: &[Cell],
    size: Cell,
    costs: &[u8],
    start: Cell,
    goal: Cell,
    diagonal: bool,
    access: &[Access],
    initial_key: bool,
) -> usize {
    assert_eq!(path.first(), Some(&start));
    assert_eq!(path.last(), Some(&goal));
    let index = |p: Cell| p.1 * size.0 + p.0;
    let kind = |p: Cell| access.get(index(p)).copied().unwrap_or(Access::Open);
    let mut key = !access.is_empty() && (initial_key || kind(start) == Access::Key);
    let mut total = 0;
    for edge in path.windows(2) {
        let (from, to) = (edge[0], edge[1]);
        assert!(to.0 < size.0 && to.1 < size.1);
        let dx = from.0.abs_diff(to.0);
        let dy = from.1.abs_diff(to.1);
        assert!(dx <= 1 && dy <= 1 && dx + dy > 0 && (diagonal || dx + dy == 1));
        let blocked = |p: Cell| costs[index(p)] == 0 || (!key && kind(p) == Access::Locked);
        assert!(!blocked(to));
        if dx == 1 && dy == 1 {
            assert!(!blocked((to.0, from.1)) && !blocked((from.0, to.1)));
        }
        total += (if dx == 1 && dy == 1 { 14 } else { 10 }) * usize::from(costs[index(to)]);
        key |= !access.is_empty() && kind(to) == Access::Key;
    }
    total
}

fn compare(
    size: Cell,
    costs: &[u8],
    start: Cell,
    goal: Cell,
    diagonal: bool,
    access: &[Access],
    initial_key: bool,
) {
    let expected = shortest_cost(size, costs, start, goal, diagonal, access, initial_key);
    let actual = search(size, costs, start, goal, diagonal, access, initial_key);
    let actual_cost = actual.as_ref().map(|path| {
        path_cost(
            path,
            size,
            costs,
            start,
            goal,
            diagonal,
            access,
            initial_key,
        )
    });
    assert_eq!(
        actual_cost, expected,
        "size={size:?} start={start:?} goal={goal:?} diagonal={diagonal} initial_key={initial_key} costs={costs:?} access={access:?} path={actual:?}"
    );
}

#[test]
fn known_weighted_key_door_and_corner_cases() {
    use Access::{Key, Locked, Open};
    compare(
        (3, 2),
        &[1, 9, 1, 1, 1, 1],
        (0, 0),
        (2, 0),
        false,
        &[],
        false,
    );
    compare(
        (5, 1),
        &[1; 5],
        (1, 0),
        (4, 0),
        false,
        &[Key, Open, Open, Locked, Open],
        false,
    );
    compare(
        (2, 2),
        &[1; 4],
        (0, 0),
        (1, 1),
        true,
        &[Open, Locked, Locked, Key],
        false,
    );
    compare((2, 2), &[1, 0, 0, 1], (0, 0), (1, 1), true, &[], false);
    compare((2, 2), &[1, 1, 1, 0], (0, 0), (1, 1), false, &[], false);
    compare((2, 2), &[0, 1, 1, 1], (0, 0), (1, 1), false, &[], false);
}

#[test]
fn deterministic_small_maps_match_independent_shortest_paths() {
    let mut seed = 0x38e2_115bu32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 16
    };
    for _ in 0..256 {
        let size = (4, 4);
        let costs: Vec<u8> = (0..16)
            .map(|_| match next() % 6 {
                0 => 0,
                n => n as u8,
            })
            .collect();
        let access: Vec<Access> = (0..16)
            .map(|_| match next() % 8 {
                0 => Access::Key,
                1 => Access::Locked,
                _ => Access::Open,
            })
            .collect();
        let start = ((next() % 4) as usize, (next() % 4) as usize);
        let goal = ((next() % 4) as usize, (next() % 4) as usize);
        for diagonal in [false, true] {
            compare(size, &costs, start, goal, diagonal, &[], false);
            for initial_key in [false, true] {
                compare(size, &costs, start, goal, diagonal, &access, initial_key);
            }
        }
    }
}

fn position(segment: (Cell, Cell, f32)) -> (f32, f32) {
    let (from, to, fraction) = segment;
    (
        from.0 as f32 + (to.0 as f32 - from.0 as f32) * fraction,
        from.1 as f32 + (to.1 as f32 - from.1 as f32) * fraction,
    )
}

#[test]
fn unreachable_retarget_returns_continuously_to_previous_cell() {
    let mut walker = Walker::new((3, 2), vec![1, 1, 1, 1, 1, 0], (0, 0), false).unwrap();
    assert_eq!(walker.walk_to((2, 0), false), Travel::Moving);
    assert_eq!(walker.advance(0.5), Travel::Moving);
    let before = position(walker.segment());
    assert_eq!(before, (0.5, 0.0));
    // 目标不可达也须沿原线段退回，不能因清空路线瞬移到格心。
    walker.walk_to((2, 1), false);
    assert_eq!(position(walker.segment()), before);
    walker.advance(0.25);
    assert_eq!(position(walker.segment()), (0.25, 0.0));
    walker.advance(0.25);
    assert_eq!(position(walker.segment()), (0.0, 0.0));
    assert_eq!(walker.cell(), (0, 0));
    assert_eq!(walker.state, Travel::Blocked);
}
