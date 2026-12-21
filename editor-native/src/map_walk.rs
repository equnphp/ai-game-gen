//! 文本地图独立行走实例。只消费当前的可站立面，不把开门、奖励等假设写回作者工程。
use crate::{
    navigation::{
        Travel, Walker,
        grid::{Access, Cell},
    },
    text_map::{Preview, Tile},
};
pub(crate) struct Play {
    rows: Vec<Vec<Tile>>,
    isometric: bool,
    draft: String,
    pub actor: Walker,
}
impl Play {
    pub fn start(p: &Preview, isometric: bool, draft: &str) -> Option<Self> {
        let w = p.rows.first()?.len();
        let spawn = p
            .rows
            .iter()
            .flatten()
            .position(|tile| *tile == Tile::Spawn)?;
        let costs = p
            .rows
            .iter()
            .flatten()
            .map(|t| u8::from(!matches!(t, Tile::Wall | Tile::Chest)))
            .collect();
        // 投影不改变作者地图的四邻接语义。试玩中钥匙可重复开门，宝箱保留为交互目标。
        let access = p
            .rows
            .iter()
            .flatten()
            .map(|t| match t {
                Tile::Door => Access::Locked,
                Tile::Key => Access::Key,
                _ => Access::Open,
            })
            .collect();
        let actor = Walker::new((w, p.rows.len()), costs, (spawn % w, spawn / w), false)?
            .with_access(access)?;
        Some(Self {
            actor,
            rows: p.rows.clone(),
            isometric,
            draft: draft.into(),
        })
    }
    pub fn matches(&self, p: &Preview, isometric: bool, draft: &str) -> bool {
        self.rows == p.rows && self.isometric == isometric && self.draft == draft
    }
    pub fn click(&mut self, c: Cell) {
        let interaction = self.rows[c.1][c.0] == Tile::Chest;
        self.actor.walk_to(c, interaction);
    }
    pub fn step(&mut self, dt: f32) {
        self.actor.advance(3.5 * dt);
    }
    pub fn label(&self, i: usize) -> &'static str {
        if self.actor.has_key() && self.actor.state == Travel::Moving {
            return [
                "Key collected · Moving",
                "已取钥匙 · 自动寻路",
                "已取鑰匙 · 自動尋路",
                "鍵を取得 · 移動中",
                "열쇠 획득 · 이동 중",
                "Con llave · En camino",
                "Clé prise · En route",
            ][i];
        }
        match self.actor.state {
            Travel::Idle => [
                "Tap to move",
                "点地移动",
                "點地移動",
                "タップで移動",
                "탭하여 이동",
                "Toca para ir",
                "Touchez le sol",
            ],
            Travel::Moving => [
                "Moving",
                "自动寻路中",
                "自動尋路中",
                "移動中",
                "이동 중",
                "En camino",
                "En route",
            ],
            Travel::Blocked => [
                "No walkable path",
                "前方阻挡，无可行路线",
                "前方阻擋，無可行路線",
                "通行できません",
                "경로 없음",
                "Sin ruta transitable",
                "Aucun chemin praticable",
            ],
            Travel::Adjacent => [
                "In reach",
                "已到交互位置",
                "已到互動位置",
                "操作可能な距離",
                "상호작용 가능",
                "Al alcance",
                "À portée",
            ],
            Travel::Arrived => [
                "Arrived",
                "已到达",
                "已抵達",
                "到着",
                "도착",
                "En destino",
                "Arrivée",
            ],
        }
        .get(i)
        .copied()
        .unwrap_or("")
    }
}
