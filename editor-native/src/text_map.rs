use serde::{Deserialize, Serialize};
use std::collections::HashMap;
#[path = "map_traversal.rs"]
mod map_traversal;
use map_traversal::Tree;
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

type Cell = (usize, usize);

pub struct ExitRoute {
    pub cell: Cell,
    pub route: &'static str,
}

// 开放条件障碍后，可达钥匙与出生点属于同一连通分量；共用一棵树即可显示经钥匙的假设路线。
struct Routes {
    base: Tree,
    conditional: Option<Tree>,
    to_key: Vec<Cell>,
}

impl Routes {
    fn new(rows: &[Vec<Tile>], spawn: Cell, exits: &[Cell]) -> Self {
        let base = Tree::walk(rows, spawn, false);
        let mut to_key = Vec::new();
        let conditional = exits.iter().any(|&exit| !base.reaches(exit)).then(|| {
            let key = rows.iter().enumerate().find_map(|(y, row)| {
                row.iter().enumerate().find_map(|(x, tile)| {
                    (*tile == Tile::Key && base.reaches((x, y))).then_some((x, y))
                })
            });
            if let Some(key) = key {
                to_key = base.path_to(key);
            }
            Tree::walk(rows, key.unwrap_or(spawn), true)
        });
        Self {
            base,
            conditional,
            to_key,
        }
    }

    fn classify(&self, cell: Cell) -> &'static str {
        if self.base.reaches(cell) {
            "route_static"
        } else if self.conditional.as_ref().is_some_and(|t| t.reaches(cell)) {
            "route_conditional"
        } else {
            "route_closed"
        }
    }

    fn path(&self, cell: Cell) -> Vec<Cell> {
        if self.base.reaches(cell) {
            return self.base.path_to(cell);
        }
        let Some(tree) = &self.conditional else {
            return Vec::new();
        };
        let tail = tree.path_to(cell);
        if tail.is_empty() || self.to_key.is_empty() {
            return tail;
        }
        let mut path = self.to_key.clone();
        path.extend(tail.into_iter().skip(1));
        path
    }
}

pub struct Preview {
    pub rows: Vec<Vec<Tile>>,
    pub route: Option<&'static str>,
    pub path: Vec<Cell>,
    pub issue: Option<Issue>,
    pub exits: Vec<ExitRoute>,
    pub active_exit: Option<Cell>,
    routes: Option<Routes>,
}

impl Preview {
    pub fn read(draft: &Draft) -> Self {
        match parse(draft) {
            Ok((rows, spawn, cells)) => {
                let routes = Routes::new(&rows, spawn, &cells);
                let exits: Vec<_> = cells
                    .into_iter()
                    .map(|cell| ExitRoute {
                        cell,
                        route: routes.classify(cell),
                    })
                    .collect();
                // 解析保证至少一个出口。同级按原文顺序，默认高亮使全图结论成立的首个出口。
                let worst = exits
                    .iter()
                    .find(|exit| exit.route == "route_closed")
                    .or_else(|| exits.iter().find(|exit| exit.route == "route_conditional"))
                    .unwrap_or(&exits[0]);
                let route = Some(worst.route);
                let active = draft
                    .selected
                    .filter(|&(x, y)| rows.get(y).and_then(|row| row.get(x)) == Some(&Tile::Exit))
                    .unwrap_or(worst.cell);
                let path = routes.path(active);
                Self {
                    rows,
                    route,
                    path,
                    issue: None,
                    exits,
                    active_exit: Some(active),
                    routes: Some(routes),
                }
            }
            Err(issue) => Self {
                rows: Vec::new(),
                route: None,
                path: Vec::new(),
                issue: Some(issue),
                exits: Vec::new(),
                active_exit: None,
                routes: None,
            },
        }
    }

    // 选择普通格保留当前出口；只为真正切换的出口重建一条路线。
    pub fn select_exit(&mut self, cell: Cell) {
        if self.active_exit != Some(cell)
            && self.rows.get(cell.1).and_then(|row| row.get(cell.0)) == Some(&Tile::Exit)
            && let Some(routes) = &self.routes
        {
            self.path = routes.path(cell);
            self.active_exit = Some(cell);
        }
    }
}

fn parse(draft: &Draft) -> Result<(Vec<Vec<Tile>>, Cell, Vec<Cell>), Issue> {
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
    Ok((rows, start, exits))
}
