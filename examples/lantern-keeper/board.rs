use std::collections::HashSet;

pub type Cell = (i32, i32);

pub struct Level {
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub walls: HashSet<Cell>,
    pub beacons: HashSet<Cell>,
    keeper: Cell,
    lanterns: HashSet<Cell>,
}

impl Level {
    pub fn parse(name: String, rows: &[String]) -> Result<Self, String> {
        let width = rows.first().map_or(0, String::len);
        if !(3..=64).contains(&width) || !(3..=64).contains(&rows.len()) {
            return Err(format!("关卡「{name}」的宽高须在 3 到 64 格之间"));
        }
        let mut keeper = None;
        let mut walls = HashSet::new();
        let mut beacons = HashSet::new();
        let mut lanterns = HashSet::new();
        for (y, row) in rows.iter().enumerate() {
            if row.len() != width {
                return Err(format!("关卡「{name}」的地图行宽不一致"));
            }
            for (x, tile) in row.bytes().enumerate() {
                let cell = (x as i32, y as i32);
                match tile {
                    b'#' => {
                        walls.insert(cell);
                    }
                    b'.' | b'*' | b'+' => {
                        beacons.insert(cell);
                    }
                    b' ' | b'@' | b'$' => {}
                    _ => return Err(format!("关卡「{name}」含未知地块")),
                }
                if matches!(tile, b'@' | b'+') && keeper.replace(cell).is_some() {
                    return Err(format!("关卡「{name}」只能放置一个守灯人"));
                }
                if matches!(tile, b'$' | b'*') {
                    lanterns.insert(cell);
                }
            }
        }
        if lanterns.is_empty() || lanterns.len() != beacons.len() {
            return Err(format!("关卡「{name}」需要等量的灯箱与灯座"));
        }
        Ok(Self {
            keeper: keeper.ok_or_else(|| format!("关卡「{name}」缺少守灯人"))?,
            name,
            width: width as i32,
            height: rows.len() as i32,
            walls,
            beacons,
            lanterns,
        })
    }

    fn open(&self, (x, y): Cell) -> bool {
        (0..self.width).contains(&x)
            && (0..self.height).contains(&y)
            && !self.walls.contains(&(x, y))
    }
}

struct Move {
    from: Cell,
    pushed_to: Option<Cell>,
}

pub struct Round {
    pub keeper: Cell,
    pub lanterns: HashSet<Cell>,
    moves: Vec<Move>,
}

impl Round {
    pub fn new(level: &Level) -> Self {
        Self {
            keeper: level.keeper,
            lanterns: level.lanterns.clone(),
            moves: Vec::new(),
        }
    }
    pub fn steps(&self) -> usize {
        self.moves.len()
    }
    pub fn lit(&self, level: &Level) -> usize {
        self.lanterns.intersection(&level.beacons).count()
    }
    pub fn won(&self, level: &Level) -> bool {
        self.lanterns == level.beacons
    }

    pub fn step(&mut self, level: &Level, (dx, dy): Cell) {
        if self.won(level) || !matches!((dx, dy), (-1, 0) | (1, 0) | (0, -1) | (0, 1)) {
            return;
        }
        let next = (self.keeper.0 + dx, self.keeper.1 + dy);
        if !level.open(next) {
            return;
        }
        let mut pushed_to = None;
        if self.lanterns.contains(&next) {
            let beyond = (next.0 + dx, next.1 + dy);
            // 每步最多推一箱，堵住时不改变步数或撤回记录。
            if !level.open(beyond) || self.lanterns.contains(&beyond) {
                return;
            }
            self.lanterns.remove(&next);
            self.lanterns.insert(beyond);
            pushed_to = Some(beyond);
        }
        self.moves.push(Move {
            from: self.keeper,
            pushed_to,
        });
        self.keeper = next;
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.moves.pop() {
            if let Some(cell) = previous.pushed_to {
                self.lanterns.remove(&cell);
                self.lanterns.insert(self.keeper);
            }
            self.keeper = previous.from;
        }
    }
}
