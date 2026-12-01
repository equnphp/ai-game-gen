use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use unicode_width::UnicodeWidthChar;

pub const MAX_SIDE: usize = 128;
pub const MAX_SOURCE_CHARS: usize = 64 * 1024;
pub const EXAMPLE: &str = "##############\n#........#..E#\n#........#...#\n#.....C..D...#\n#........#...#\n#...K....#...#\n#S.......#...#\n##############";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tile {
    Floor,
    Wall,
    Spawn,
    Exit,
    Chest,
    Door,
    Key,
}

impl Tile {
    pub fn key(self) -> &'static str {
        match self {
            Self::Floor => "floor",
            Self::Wall => "wall",
            Self::Spawn => "spawn",
            Self::Exit => "exit",
            Self::Chest => "chest",
            Self::Door => "door",
            Self::Key => "map_key",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub symbol: String,
    pub tile: Tile,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub base_revision: String,
    pub source: String,
    pub legend: Vec<Binding>,
    #[serde(default)]
    pub selected: Option<(usize, usize)>,
    #[serde(default)]
    pub isometric: bool,
}

impl Draft {
    pub fn new(base_revision: String) -> Self {
        use Tile::*;
        let legend = [
            ("#", Wall),
            (".", Floor),
            (" ", Floor),
            ("S", Spawn),
            ("E", Exit),
            ("C", Chest),
            ("D", Door),
            ("K", Key),
        ]
        .into_iter()
        .map(|(symbol, tile)| Binding {
            symbol: symbol.to_owned(),
            tile,
        })
        .collect();
        Self {
            base_revision,
            source: String::new(),
            legend,
            selected: None,
            isometric: false,
        }
    }
}

pub struct Issue {
    pub key: &'static str,
    pub cell: Option<(usize, usize)>,
    pub binding: Option<usize>,
}

pub struct Preview {
    pub rows: Vec<Vec<Tile>>,
    pub route: Option<&'static str>,
    pub path: Vec<(usize, usize)>,
    pub issue: Option<Issue>,
}

impl Preview {
    pub fn read(draft: &Draft) -> Self {
        match parse(draft) {
            Ok((rows, route, path)) => Self {
                rows,
                route: Some(route),
                path,
                issue: None,
            },
            Err(issue) => Self {
                rows: Vec::new(),
                route: None,
                path: Vec::new(),
                issue: Some(issue),
            },
        }
    }
}

type Cell = (usize, usize);

fn parse(draft: &Draft) -> Result<(Vec<Vec<Tile>>, &'static str, Vec<Cell>), Issue> {
    let error = |key, cell| Issue {
        key,
        cell,
        binding: None,
    };
    let mut legend = HashMap::new();
    for (index, binding) in draft.legend.iter().enumerate() {
        let mut chars = binding.symbol.chars();
        let c = chars
            .next()
            .filter(|c| !c.is_control() && c.width() == Some(1));
        let Some(c) = c.filter(|_| chars.next().is_none()) else {
            return Err(Issue {
                key: "bad_symbol",
                cell: None,
                binding: Some(index),
            });
        };
        if legend.insert(c, binding.tile).is_some() {
            return Err(Issue {
                key: "duplicate",
                cell: None,
                binding: Some(index),
            });
        }
    }
    if draft.source.is_empty() {
        return Err(error("empty", None));
    }
    if draft.source.chars().take(MAX_SOURCE_CHARS + 1).count() > MAX_SOURCE_CHARS {
        return Err(error("too_large", None));
    }
    let mut rows = Vec::new();
    let mut width = None;
    let mut spawn = None;
    let mut exits = Vec::new();
    // lines 只剥离 LF/CRLF 终止符，每个显式空格仍是一个格位。
    for (y, line) in draft.source.lines().enumerate() {
        if y >= MAX_SIDE {
            return Err(error("too_large", Some((0, y))));
        }
        let mut row = Vec::new();
        for (x, c) in line.chars().enumerate() {
            let at = Some((x, y));
            if x >= MAX_SIDE {
                return Err(error("too_large", at));
            }
            if c == '\t' {
                return Err(error("tab", at));
            }
            let tile = *legend.get(&c).ok_or_else(|| error("undefined", at))?;
            if tile == Tile::Spawn && spawn.replace((x, y)).is_some() {
                return Err(error("spawn_count", at));
            }
            if tile == Tile::Exit {
                exits.push((x, y));
            }
            row.push(tile);
        }
        let expected = *width.get_or_insert(row.len());
        if row.len() != expected || row.is_empty() {
            return Err(error("ragged", Some((row.len().min(expected), y))));
        }
        rows.push(row);
    }
    let start = spawn.ok_or_else(|| error("spawn_count", None))?;
    if exits.is_empty() {
        return Err(error("exit_count", None));
    }
    let closed = trace(&rows, start, false);
    let (route, mut path) = if exits
        .iter()
        .all(|&cell| closed[cell.1 * rows[0].len() + cell.0].is_some())
    {
        (
            "route_static",
            restore_path(&closed, rows[0].len(), exits[0]),
        )
    } else {
        let open = trace(&rows, start, true);
        if exits
            .iter()
            .all(|&cell| open[cell.1 * rows[0].len() + cell.0].is_some())
        {
            (
                "route_conditional",
                restore_path(&open, rows[0].len(), exits[0]),
            )
        } else {
            ("route_closed", Vec::new())
        }
    };
    // 可达钥匙作为条件路线的经过点，路线仍仅表示同层通行假设。
    if route == "route_conditional" {
        let width = rows[0].len();
        if let Some(key) = rows.iter().enumerate().find_map(|(y, row)| {
            row.iter().enumerate().find_map(|(x, tile)| {
                (*tile == Tile::Key && closed[y * width + x].is_some()).then_some((x, y))
            })
        }) {
            let mut first = restore_path(&closed, width, key);
            let second = restore_path(&trace(&rows, key, true), width, exits[0]);
            if !second.is_empty() {
                first.extend(second.into_iter().skip(1));
                path = first;
            }
        }
    }
    Ok((rows, route, path))
}

fn trace(rows: &[Vec<Tile>], start: Cell, doors_open: bool) -> Vec<Option<Cell>> {
    // 仅计算当前草图的同层四邻接，条件门第二次才放行。该结果不构成试玩或导出证据。
    let width = rows[0].len();
    let mut visited = vec![None; width * rows.len()];
    let mut queue = VecDeque::from([start]);
    visited[start.1 * width + start.0] = Some(start);
    while let Some((x, y)) = queue.pop_front() {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (Some(nx), Some(ny)) = (x.checked_add_signed(dx), y.checked_add_signed(dy)) else {
                continue;
            };
            let Some(&tile) = rows.get(ny).and_then(|r| r.get(nx)) else {
                continue;
            };
            if tile == Tile::Wall
                || (matches!(tile, Tile::Door | Tile::Chest) && !doors_open)
                || visited[ny * width + nx].is_some()
            {
                continue;
            }
            visited[ny * width + nx] = Some((x, y));
            queue.push_back((nx, ny));
        }
    }
    visited
}

fn restore_path(visited: &[Option<Cell>], width: usize, mut cell: Cell) -> Vec<Cell> {
    let mut path = Vec::new();
    while let Some(previous) = visited[cell.1 * width + cell.0] {
        path.push(cell);
        if previous == cell {
            break;
        }
        cell = previous;
    }
    path.reverse();
    path
}
