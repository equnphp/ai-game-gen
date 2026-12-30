//! 动作射击(6)、剧情射击(7)、生存探索(9)、双人合作(10)、即时冒险(11) 三关联通回归。
//! 同一 Session 只靠真实手柄输入按作者顺序打通三关并保存读回；不改帧、不跳关、不预制结果，
//! 只用各类型合法作者参数（玩家生命、敌血、敌伤、射速）降低难度。
//! 导航只读公开规则与当前帧：沿格心走广度优先路线，被其他身体挡住时侧移一格再回到路线。
use super::{
    Cursor, Frame, Game, Pad, Rules, Session, View,
    arena::{self, Role},
    arena_pad_tests::{arena, reopen},
    blueprint::{self, Spec},
    parameters::Parameters,
};
use uuid::Uuid;

type Cell = (usize, usize);
type Point = [f64; 2];

/// 玩家每步最多 80 毫米。
const STEP: f64 = 80.;
/// 格心误差一毫米内视为已到达，避免整数摇杆在终点附近抖动。
const REACHED: f64 = 1.;
/// 连续多步想动却没动即判定被挡。
const STUCK: u32 = 8;
const DETOUR_TICKS: u32 = 24;
const MAX_DETOURS: u32 = 60;
const LEVEL_TICKS: u32 = 3000;
/// 每关走到这一步保存读回一次。
const RELOAD_TICK: u32 = 1;
/// 种子只决定掩体落在中央两排的哪一排；三关种子、规模、视角各不相同。
const LEVELS: [(u16, u8, View); 3] = [
    (1, 2, View::Side),
    (2, 3, View::Isometric),
    (3, 4, View::Spatial),
];
const TITLES: [&str; 3] = ["河谷哨站", "长堤中继", "东门会合"];

fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// 执行器按 speed / max(|摇杆|, 1000) 缩放：不足一步时按比例削弱摇杆，恰好停在格心。
fn stick(from: Point, to: Point) -> [i16; 2] {
    let d = [to[0] - from[0], to[1] - from[1]];
    let far = d[0].hypot(d[1]);
    if far <= REACHED {
        return [0, 0];
    }
    let scale = (far * 1000. / STEP).min(1000.);
    [
        (d[0] / far * scale).round() as i16,
        (d[1] / far * scale).round() as i16,
    ]
}

/// 场地每格 1000 毫米、高 8 格；rows 是允许通行的行带。
struct Grid<'a> {
    width: usize,
    walkable: &'a [bool],
    rows: (usize, usize),
}
impl Grid<'_> {
    fn index(&self, c: Cell) -> usize {
        c.0 + self.width * c.1
    }
    fn open(&self, c: Cell) -> bool {
        c.0 < self.width
            && c.1 < self.walkable.len() / self.width
            && (self.rows.0..=self.rows.1).contains(&c.1)
            && self.walkable[self.index(c)]
    }
    fn cell(p: Point) -> Cell {
        ((p[0] / 1000.) as usize, (p[1] / 1000.) as usize)
    }
    fn center(c: Cell) -> Point {
        [c.0 as f64 * 1000. + 500., c.1 as f64 * 1000. + 500.]
    }
    /// 四邻接广度优先，返回不含起点的格序列；blocked 的格子只有作为终点时才允许进入。
    fn route(&self, from: Cell, to: Cell, blocked: impl Fn(Cell) -> bool) -> Option<Vec<Cell>> {
        let mut prev = vec![usize::MAX; self.walkable.len()];
        prev[self.index(from)] = self.index(from);
        let mut queue = vec![from];
        let mut head = 0;
        while head < queue.len() {
            let cur = queue[head];
            head += 1;
            if cur == to {
                break;
            }
            for (dc, dr) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                let next = (cur.0 as isize + dc, cur.1 as isize + dr);
                if next.0 < 0 || next.1 < 0 {
                    continue;
                }
                let cell = (next.0 as usize, next.1 as usize);
                if cell.0 >= self.width || cell.1 >= self.walkable.len() / self.width {
                    continue;
                }
                let i = self.index(cell);
                if prev[i] != usize::MAX
                    || (cell != to && !self.open(cell))
                    || (cell != to && blocked(cell))
                {
                    continue;
                }
                prev[i] = self.index(cur);
                queue.push(cell);
            }
        }
        if prev[self.index(to)] == usize::MAX {
            return None;
        }
        let mut path = vec![to];
        let mut cur = to;
        while cur != from {
            let p = prev[self.index(cur)];
            cur = (p % self.width, p / self.width);
            if cur != from {
                path.push(cur);
            }
        }
        path.reverse();
        Some(path)
    }
}

struct Navigator {
    rows: (usize, usize),
    stuck: u32,
    detour: Option<(Cell, u32)>,
    detours: u32,
}
impl Navigator {
    fn new(rows: (usize, usize)) -> Self {
        Self {
            rows,
            stuck: 0,
            detour: None,
            detours: 0,
        }
    }
    fn waypoint(
        &self,
        grid: &Grid,
        occupied: &dyn Fn(Cell) -> bool,
        pos: Point,
        here: Cell,
        goal: Cell,
    ) -> Option<Cell> {
        // 先绕开其他身体；若因此无路可走，再只按地形规划。
        let path = grid
            .route(here, goal, occupied)
            .or_else(|| grid.route(here, goal, |_| false))?;
        path.into_iter()
            .find(|&c| dist(pos, Grid::center(c)) > REACHED)
    }
    /// 先路线两侧，再退后、前进；只选地形开放且无人占据的格子。
    fn sidestep(
        &self,
        grid: &Grid,
        occupied: &dyn Fn(Cell) -> bool,
        here: Cell,
        next: Option<Cell>,
    ) -> Option<Cell> {
        let (dx, dz) = next.map_or((1, 0), |c| {
            (
                c.0 as isize - here.0 as isize,
                c.1 as isize - here.1 as isize,
            )
        });
        let sides: [[isize; 2]; 2] = if dx.abs() >= dz.abs() {
            [[0, -1], [0, 1]]
        } else {
            [[-1, 0], [1, 0]]
        };
        [sides[0], sides[1], [-dx, -dz], [dx, dz]]
            .into_iter()
            .map(|[dc, dr]| (here.0 as isize + dc, here.1 as isize + dr))
            .filter(|&(x, z)| x >= 0 && z >= 0)
            .map(|(x, z)| (x as usize, z as usize))
            .find(|&cell| grid.open(cell) && !occupied(cell))
    }
    /// 到达踏板则停住；侧移优先；否则沿路线走向下一个未到达的格心。
    fn steer(
        &mut self,
        width: usize,
        walkable: &[bool],
        occupied: &dyn Fn(Cell) -> bool,
        pos: Point,
        goal: Cell,
        spot: Point,
        arrived: bool,
    ) -> [i16; 2] {
        let grid = Grid {
            width,
            walkable,
            rows: self.rows,
        };
        if arrived {
            self.detour = None;
            return [0, 0];
        }
        if let Some((cell, left)) = self.detour {
            let input = stick(pos, Grid::center(cell));
            if input == [0, 0] || left <= 1 {
                self.detour = None;
                self.stuck = 0;
            } else {
                self.detour = Some((cell, left - 1));
            }
            return input;
        }
        let here = Grid::cell(pos);
        let next = self.waypoint(&grid, occupied, pos, here, goal);
        if self.stuck >= STUCK {
            // 被挡住时先侧移一格让开，再从新位置重新规划；无处可去则原地等待挡路者离开。
            let Some(cell) = self.sidestep(&grid, occupied, here, next) else {
                return [0, 0];
            };
            self.detours += 1;
            self.detour = Some((cell, DETOUR_TICKS));
            self.stuck = 0;
            return stick(pos, Grid::center(cell));
        }
        match next {
            Some(cell) => stick(pos, Grid::center(cell)),
            // 已站在终点格心（例如守卫仍在同格内）：直接朝精确目标靠近。
            None => stick(pos, spot),
        }
    }
    /// 想动却几乎没动说明被墙或身体挡住；原地停留不计。
    fn observe(&mut self, intended: [i16; 2], before: Point, after: Point) {
        if intended == [0, 0] {
            return;
        }
        if dist(before, after) < 0.5 {
            self.stuck += 1;
        } else {
            self.stuck = 0;
        }
    }
}

fn make_level(genre: u8, index: usize) -> Spec {
    let (seed, length, view) = LEVELS[index];
    Spec {
        title: TITLES[index].into(),
        genre,
        view,
        seed,
        difficulty: 1,
        length,
        // 五类射击玩法共有的合法参数：玩家生命上限、守卫一发倒地、每发一点伤害、最快射速。
        parameters: Parameters {
            health: Some(500),
            enemy_health: Some(1),
            enemy_damage: Some(1),
            cooldown: Some(3),
            ..Default::default()
        },
        chapters: Vec::new(),
    }
}

fn series(genre: u8) -> Spec {
    let mut book = make_level(genre, 0);
    book.chapters = (1..3).map(|i| make_level(genre, i)).collect();
    // 走正式解析入口，按作者回执规则复核参数范围、标题与规模。
    let parsed = blueprint::parse(&serde_json::to_string(&book).unwrap()).unwrap();
    assert_eq!(parsed, book);
    parsed
}

/// 保存后从同一工程读回，并继续在读回的会话上操作。
fn reload(game: &Game, s: &mut Session) {
    let next = reopen(game, s);
    assert_eq!(next.commands(), s.commands());
    *s = next;
}

/// 计分关与要求清场的出口先找最近的存活守卫，靠真实击倒推进；其余时候走向当前检查点里本玩家的踏板。
fn objective(
    rules: &arena::Rules,
    state: &arena::State,
    guards: &[(u16, Point)],
    pos: Point,
    slot: u8,
) -> (Cell, Point, bool) {
    if rules
        .checkpoints
        .get(state.stage)
        .is_none_or(|c| c.require_clear)
    {
        if let Some(&(_, q)) = guards.iter().min_by(|x, y| {
            dist(pos, x.1)
                .total_cmp(&dist(pos, y.1))
                .then(x.0.cmp(&y.0))
        }) {
            return (Grid::cell(q), q, false);
        }
        if rules.checkpoints.is_empty() {
            // 计分关守卫会复生：暂时没有活目标就原地等待并保持射击。
            return (Grid::cell(pos), pos, true);
        }
    }
    let checkpoint = &rules.checkpoints[state.stage];
    let pad = checkpoint.pads[usize::from(slot)].map(f64::from);
    // 预留一百毫米余量：被同伴或守卫挡在踏板边缘时也确实站在判定圈内。
    (
        Grid::cell(pad),
        pad,
        dist(pos, pad) <= f64::from(checkpoint.radius) - 100.,
    )
}

/// 每位玩家本步的起点与摇杆，供下一步判断是否被挡。
struct Drive {
    pad: Pad,
    moves: Vec<(u8, Point, [i16; 2])>,
}

fn drive(s: &Session, nav: &mut [Navigator; 2], shoot: bool) -> Drive {
    let (Rules::Arena(rules), Frame::Arena(state)) = s.active() else {
        panic!("应处于对战幕")
    };
    let guards: Vec<(u16, Point)> = rules
        .actors
        .iter()
        .filter(|a| matches!(a.role, Role::Guard))
        .filter_map(|a| {
            state
                .bodies
                .get(&a.id)
                .filter(|b| b.hp > 0)
                .map(|b| (a.id, b.position))
        })
        .collect();
    let mut out = Drive {
        pad: Pad::default(),
        moves: Vec::new(),
    };
    for a in rules
        .actors
        .iter()
        .filter(|a| matches!(a.role, Role::Player { .. }))
    {
        let Role::Player { slot } = a.role else {
            continue;
        };
        let pos = state.bodies[&a.id].position;
        // 其他存活身体占据的格子尽量绕开；只有终点格例外，守卫或同伴可能正站在那里。
        let occupied = |cell: Cell| {
            state
                .bodies
                .iter()
                .any(|(&id, b)| id != a.id && b.hp > 0 && Grid::cell(b.position) == cell)
        };
        let (goal, spot, arrived) = objective(rules, state, &guards, pos, slot);
        let input = nav[usize::from(slot)].steer(
            rules.width.into(),
            &rules.open,
            &occupied,
            pos,
            goal,
            spot,
            arrived,
        );
        out.moves.push((slot, pos, input));
        if slot == 0 {
            out.pad.axis = input;
        } else {
            out.pad.other = input;
        }
    }
    // 只有需要击倒的类型才按住射击；生存关全程不开枪，双人关由执行器自动瞄准。
    out.pad.held[0] = shoot;
    out
}

fn play_level(game: &Game, s: &mut Session, book: &Spec, index: usize) {
    let level = book.level(index);
    let run = s.cursor().run;
    let start = s.cursor().sequence;
    assert_eq!(s.view(), level.effective_view());
    assert_eq!(s.commands(), ["射击"], "第 {} 关开局应是对战幕", index + 1);
    let (Rules::Arena(rules), _) = s.active() else {
        panic!("第 {} 关应在对战幕内", index + 1)
    };
    // 运行中的规则必须正是该作者关展开出的那一份，不能是别的关卡或被改写过的场地。
    // 两侧都取外层 Rules，避免拿内层场地与 Rules::Arena 包装互相比对。
    assert_eq!(
        super::bytes(s.active().0).unwrap(),
        super::bytes(&level.single_rules().unwrap()).unwrap(),
        "第 {} 关运行的规则与作者配置不符",
        index + 1
    );
    let guards: Vec<u16> = rules
        .actors
        .iter()
        .filter(|a| matches!(a.role, Role::Guard))
        .map(|a| a.id)
        .collect();
    assert_eq!(guards.len(), usize::from(level.length));
    // 只登记实际存在的玩家槽位，按槽号升序；单人关没有 1 号槽。
    let mut players: Vec<(u8, u16)> = Vec::new();
    for a in &rules.actors {
        if let Role::Player { slot } = a.role {
            players.push((slot, a.id));
        }
    }
    players.sort_unstable();
    let limit = rules.score_limit;
    let coop = s.coop();
    assert_eq!(coop, level.genre == 10);
    assert_eq!(
        players
            .iter()
            .map(|&(slot, _)| usize::from(slot))
            .collect::<Vec<_>>(),
        (0..if coop { 2 } else { 1 }).collect::<Vec<_>>(),
        "玩家槽位数必须与单人/双人一致"
    );
    // 双人关两名玩家分走上下两条全程连通的行带，互不挡路；单人关全图可行。
    let mut nav = [
        Navigator::new(if coop { (0, 4) } else { (0, 7) }),
        Navigator::new((5, 7)),
    ];
    let shoot = matches!(level.genre, 6 | 7 | 11);
    let (mut ticks, mut reopened) = (0u32, false);
    while s.commands() == ["射击"] {
        assert!(
            ticks < LEVEL_TICKS,
            "类型 {} 第 {} 关 {LEVEL_TICKS} 步内未结束：{}",
            level.genre,
            index + 1,
            s.readout()
        );
        assert!(
            nav.iter().all(|n| n.detours <= MAX_DETOURS),
            "类型 {} 第 {} 关反复被挡",
            level.genre,
            index + 1
        );
        if ticks == RELOAD_TICK {
            // 每关进行途中保存读回一次，之后继续在读回的同一局上操作。
            reload(game, s);
            reopened = true;
        }
        let input = drive(s, &mut nav, shoot);
        assert!(
            s.control(input.pad).unwrap(),
            "类型 {} 第 {} 关第 {ticks} 步输入未被受理",
            level.genre,
            index + 1
        );
        ticks += 1;
        // 每个手柄输入恰好推进一个固定步，运行代不变，关卡未完成前不切幕。
        assert_eq!(
            s.cursor(),
            Cursor {
                run,
                sequence: start + ticks
            }
        );
        assert_eq!(s.scene_index(), index);
        for (slot, before, intended) in input.moves {
            nav[usize::from(slot)].observe(
                intended,
                before,
                arena(s).bodies[&players[usize::from(slot)].1].position,
            );
        }
    }
    assert!(reopened, "第 {} 关必须在中途保存读回", index + 1);
    assert_eq!(
        s.commands(),
        ["前进"],
        "类型 {} 第 {} 关没有开放真实出口",
        level.genre,
        index + 1
    );
    let (Rules::Arena(rules), Frame::Arena(state)) = s.active() else {
        panic!("第 {} 关应在对战幕内", index + 1)
    };
    assert!(state.complete);
    assert!(state.objectives_met || state.score_winner == Some(1));
    assert_eq!(s.verdict(), None, "作品尚有后续，不能提前判定总完成");
    assert!(
        players.iter().all(|&(_, id)| state.bodies[&id].hp > 0),
        "玩家必须存活通关"
    );
    match level.genre {
        // 计分关：比分恰好由真实击倒累积到上限，且只有我方达到。
        6 => {
            assert_eq!(state.scores.get(&1), limit.as_ref());
            assert_eq!(state.score_winner, Some(1));
        }
        // 生存关全程不开枪：没有击倒，守卫都活着。
        9 => {
            assert_eq!(state.stage, rules.checkpoints.len());
            assert!(state.objectives_met && state.scores.is_empty());
            assert!(guards.iter().all(|id| state.bodies[id].hp > 0));
        }
        // 要求清场的出口：全部守卫被真实击倒后才计入占领。
        7 | 11 => {
            assert_eq!(state.stage, rules.checkpoints.len());
            assert!(state.objectives_met);
            assert!(guards.iter().all(|id| state.bodies[id].hp == 0));
        }
        // 双人关只有终点一处检查点，两人各自站上踏板。
        10 => {
            assert_eq!(rules.checkpoints.len(), 1);
            assert_eq!(state.stage, 1);
            assert!(state.objectives_met);
        }
        _ => unreachable!(),
    }
}

fn complete_series(genre: u8) {
    super::series_play_tests::run_views(series(genre), play_book);
}
fn play_book(book: &Spec) {
    let genre = book.genre;
    let seeds: Vec<u16> = book.levels().map(|l| l.seed).collect();
    assert_eq!(seeds.len(), 3);
    assert!(
        seeds
            .iter()
            .enumerate()
            .all(|(i, seed)| !seeds[..i].contains(seed)),
        "三关种子必须互不相同"
    );
    assert!(
        book.levels().all(|l| l.genre == genre),
        "三关必须同属一个类型"
    );
    assert_eq!(book.chapter_starts().unwrap(), [0, 1, 2]);
    let tag = u128::from(genre);
    let game = book
        .game(Uuid::from_u128(2300 + tag), Uuid::from_u128(2400 + tag))
        .unwrap();
    let run = Uuid::from_u128(2500 + tag);
    let mut s = game.clone().start(run).unwrap();
    assert_eq!(s.cursor().sequence, 0);
    let mut order = Vec::new();
    for index in 0..3 {
        assert_eq!(
            s.scene_index(),
            index,
            "必须按作者顺序进入第 {} 关",
            index + 1
        );
        order.push((s.scene_index(), s.view(), seeds[index]));
        play_level(&game, &mut s, book, index);
        // 关末出口开放时先保存读回，再按真实的“前进”切幕；切幕同样进入这一局的回放。
        reload(&game, &mut s);
        assert_eq!(s.commands(), ["前进"]);
        assert!(
            s.control(Pad {
                press: Some(0),
                ..Pad::default()
            })
            .unwrap()
        );
        let Frame::Story(world) = s.frame() else {
            panic!("三关作品应始终是章节帧")
        };
        assert_eq!(world.transitions, index as u32 + 1);
        assert_eq!(
            usize::from(world.scene),
            if index < 2 { index + 1 } else { 2 }
        );
        assert_eq!(world.complete, index == 2, "只有最后一关的出口才是结局");
    }
    // 三关确实按 1、2、3 的顺序各经历一次，视角随作者配置切换。
    let views: Vec<_> = (0..3).map(|i| book.level(i).effective_view()).collect();
    assert_eq!(
        order,
        (0..3).map(|i| (i, views[i], seeds[i])).collect::<Vec<_>>()
    );
    assert_eq!(s.verdict(), Some("完成"));
    assert!(s.commands().is_empty());
    // 通关后读回仍是同一局；结局之后任何输入都不再被受理。
    reload(&game, &mut s);
    assert_eq!(s.verdict(), Some("完成"));
    let closed = s.cursor();
    assert!(!s.control(Pad::default()).unwrap());
    assert_eq!(s.cursor(), closed);
    assert_eq!(
        (closed.run, closed.sequence > 0),
        (run, true),
        "从头到尾是同一个运行代"
    );
}

#[test]
fn shooter_battle_series_completes_in_one_session() {
    complete_series(6);
}

#[test]
fn story_shooter_series_completes_in_one_session() {
    complete_series(7);
}

#[test]
fn survival_series_completes_in_one_session() {
    complete_series(9);
}

#[test]
fn coop_series_completes_in_one_session() {
    complete_series(10);
}

#[test]
fn adventure_series_completes_in_one_session() {
    complete_series(11);
}
