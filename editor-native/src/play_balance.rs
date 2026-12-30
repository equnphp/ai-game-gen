//! 只在作者主动查看时编译数值对比。统计以规则为准，不把预测等同真实难度或通关成绩。
use super::*;
use gameplay::balance::{Metric, Row, analyze};
#[derive(Default)]
pub(super) struct Report {
    visible: bool,
    cache: Option<(Program, Result<(Vec<Row>, Vec<Row>)>)>,
}
fn name(k: &Metric, i: usize) -> &'static str {
    use Metric::*;
    (match k {
        PlayerHp => [
            "Peak player HP",
            "单人最高生命",
            "玩家生命",
            "プレイヤーHP",
            "플레이어 HP",
            "Vida del jugador",
            "PV du joueur",
        ],
        EnemyHp => [
            "Peak enemy HP",
            "敌方最高生命",
            "敵方生命",
            "敵HP",
            "적 HP",
            "Vida enemiga",
            "PV ennemis",
        ],
        Guards => [
            "Guards", "守卫", "守衛", "衛兵", "경비", "Guardias", "Gardes",
        ],
        Pickups => [
            "Pickups",
            "收集物",
            "收集物",
            "収集品",
            "수집물",
            "Objetos",
            "Objets",
        ],
        Blocks => [
            "Platforms",
            "平台",
            "平台",
            "足場",
            "발판",
            "Plataformas",
            "Plateformes",
        ],
        Checkpoints => [
            "Checkpoints",
            "检查点",
            "檢查點",
            "チェックポイント",
            "체크포인트",
            "Controles",
            "Points de contrôle",
        ],
        Exp => [
            "XP",
            "主线可获经验",
            "經驗",
            "経験値",
            "경험치",
            "EXP",
            "XP",
        ],
        Enemies => ["Enemies", "敌人", "敵人", "敵", "적", "Enemigos", "Ennemis"],
        Allies => [
            "Allies", "友方", "友方", "味方", "아군", "Aliados", "Alliés",
        ],
        Attacks => [
            "Attacks", "攻击", "攻擊", "攻撃", "공격", "Ataques", "Attaques",
        ],
        Players => [
            "Players",
            "玩家席位",
            "隊員",
            "選手",
            "선수",
            "Jugadores",
            "Joueurs",
        ],
        Gates => [
            "Gates",
            "赛道门",
            "賽道門",
            "ゲート",
            "게이트",
            "Puertas",
            "Portes",
        ],
        Parts => [
            "Parts",
            "部件",
            "部件",
            "パーツ",
            "부품",
            "Piezas",
            "Pièces",
        ],
        Rounds => [
            "Encounters",
            "遭遇场次",
            "回合",
            "ラウンド",
            "라운드",
            "Rondas",
            "Manches",
        ],
        Minutes => [
            "Minutes",
            "加工分钟",
            "分鐘",
            "分",
            "분",
            "Minutos",
            "Minutes",
        ],
    })[i]
}
impl Report {
    pub(super) fn draw(&mut self, u: &mut Ui, i: usize, old: &Program, next: &Program, n: usize) {
        let title = [
            "Level stats",
            "关卡数值",
            "關卡數值",
            "ステージ数値",
            "스테이지 수치",
            "Datos del nivel",
            "Stats du niveau",
        ][i];
        if timeline::button_row(
            u,
            "level-balance",
            &format!("{}   {title}", if self.visible { "−" } else { "+" }),
            false,
            true,
        ) {
            self.visible ^= true;
        }
        if !self.visible {
            return;
        }
        if self.cache.as_ref().is_none_or(|(p, _)| p != next) {
            let pair = analyze(&old.spec()).and_then(|a| analyze(&next.spec()).map(|b| (a, b)));
            self.cache = Some((next.clone(), pair))
        }
        let Ok((a, b)) = &self.cache.as_ref().unwrap().1 else {
            timeline::paragraph(u, label("暂不可用", i), 14., AMBER);
            return;
        };
        let (Some(left), Some(right)) = (a.get(n - 1), b.get(n - 1)) else {
            return;
        };
        let difference = |name: &str, prior: u64, current: u64| {
            let changed = prior != current;
            let values = if changed {
                format!("{prior}  →  {current}")
            } else {
                current.to_string()
            };
            timeline::paragraph(
                u,
                &format!("{name}     {values}"),
                14.,
                if changed { LINK } else { MUTED },
            );
        };
        let mut line = difference;
        line(
            tr(i, "difficulty"),
            u64::from(left.difficulty),
            u64::from(right.difficulty),
        );
        line(
            [
                "Scenes",
                "运行场景",
                "運行場景",
                "シーン",
                "장면",
                "Escenas",
                "Scènes",
            ][i],
            left.units as u64,
            right.units as u64,
        );
        let keys = left
            .metrics
            .iter()
            .chain(right.metrics.iter())
            .map(|(k, _)| *k)
            .collect::<std::collections::BTreeSet<_>>();
        for m in keys {
            let read = |r: &Row| {
                r.metrics
                    .iter()
                    .find(|(k, _)| *k == m)
                    .map_or(0, |(_, v)| *v)
            };
            line(name(&m, i), read(left), read(right));
        }
    }
}
