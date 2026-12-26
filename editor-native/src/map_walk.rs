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
    source: Option<crate::map_adoption::Observation>,
    manifest: Option<String>,
    elapsed: f64,
    pub actor: Walker,
}
impl Play {
    pub fn start(
        p: &Preview,
        isometric: bool,
        draft: &str,
        saved: Option<crate::map_adoption::playback::Terrain>,
    ) -> Option<Self> {
        let w = p.rows.first()?.len();
        if p.issue.is_some() || w == 0 || p.rows.iter().any(|r| r.len() != w) {
            return None;
        }
        let spawn = p
            .rows
            .iter()
            .flatten()
            .position(|tile| *tile == Tile::Spawn)?;
        let (mut costs, source, manifest) = match saved {
            Some(terrain) => (terrain.cells, Some(terrain.source), Some(terrain.manifest)),
            None => (
                p.rows
                    .iter()
                    .flatten()
                    .map(|t| u8::from(!matches!(t, Tile::Wall | Tile::Door | Tile::Chest)))
                    .collect(),
                None,
                None,
            ),
        };
        if costs.len() != w * p.rows.len() {
            return None;
        }
        // 钥匙只解锁同版叠加规则中的门。地图原始通行面保持不变，箱体始终阻挡。
        for (cost, tile) in costs.iter_mut().zip(p.rows.iter().flatten()) {
            if *tile == Tile::Door {
                *cost = 1;
            }
        }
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
        let actor = Walker::new((w, p.rows.len()), costs, (spawn % w, spawn / w), isometric)?
            .with_access(access)?;
        Some(Self {
            actor,
            source,
            manifest,
            elapsed: 0.,
            rows: p.rows.clone(),
            isometric,
            draft: draft.into(),
        })
    }
    pub fn matches(
        &self,
        p: &Preview,
        isometric: bool,
        draft: &str,
        current: Option<&crate::map_adoption::Observation>,
    ) -> bool {
        self.rows == p.rows
            && self.isometric == isometric
            && self.draft == draft
            && self.source.as_ref() == current
    }
    pub fn from_project(&self) -> bool {
        self.manifest.is_some()
    }
    pub fn click(&mut self, c: Cell) {
        let interaction = self.rows[c.1][c.0] == Tile::Chest;
        self.actor.walk_to(c, interaction);
    }
    pub fn step(&mut self, dt: f32) {
        // 同输入以 60 Hz 定步前进，丢弃失焦或卡顿积压时间。只为移动中的角色积累时间。
        if self.actor.remaining().is_empty() || !dt.is_finite() || !(0.0..0.3).contains(&dt) {
            self.elapsed = 0.;
            return;
        }
        self.elapsed += f64::from(dt.min(0.1)) * 60.;
        let steps = self.elapsed.floor() as usize;
        self.elapsed -= steps as f64;
        for _ in 0..steps {
            self.actor.advance(3.5 / 60.);
            if self.actor.remaining().is_empty() {
                self.elapsed = 0.;
                break;
            }
        }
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

#[cfg(test)]
#[path = "map_walk_tests.rs"]
mod tests;
