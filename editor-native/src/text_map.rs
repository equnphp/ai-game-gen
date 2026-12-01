use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use unicode_width::UnicodeWidthChar;

pub const MAX_SIDE: usize = 128;
pub const MAX_SOURCE_CHARS: usize = 64 * 1024;
pub const EXAMPLE: &str = "#########\n#S..#..E#\n#...D...#\n#C..#...#\n#########";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tile {
    Floor,
    Wall,
    Spawn,
    Exit,
    Chest,
    Door,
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
    pub issue: Option<Issue>,
}

impl Preview {
    pub fn read(draft: &Draft) -> Self {
        match parse(draft) {
            Ok((rows, route)) => Self {
                rows,
                route: Some(route),
                issue: None,
            },
            Err(issue) => Self {
                rows: Vec::new(),
                route: None,
                issue: Some(issue),
            },
        }
    }
}

fn parse(draft: &Draft) -> Result<(Vec<Vec<Tile>>, &'static str), Issue> {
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
    let route = if can_reach(&rows, start, &exits, false) {
        "route_static"
    } else if can_reach(&rows, start, &exits, true) {
        "route_conditional"
    } else {
        "route_closed"
    };
    Ok((rows, route))
}

fn can_reach(
    rows: &[Vec<Tile>],
    start: (usize, usize),
    exits: &[(usize, usize)],
    doors_open: bool,
) -> bool {
    // 仅计算当前草图的同层四邻接，条件门第二次才放行。该结果不构成试玩或导出证据。
    let width = rows[0].len();
    let mut visited = vec![false; width * rows.len()];
    let mut queue = VecDeque::from([start]);
    visited[start.1 * width + start.0] = true;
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
                || visited[ny * width + nx]
            {
                continue;
            }
            visited[ny * width + nx] = true;
            queue.push_back((nx, ny));
        }
    }
    exits.iter().all(|&(x, y)| visited[y * width + x])
}
