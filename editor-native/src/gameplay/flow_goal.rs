//! 为实际出口条件提供简短文案，编号沿用规则中的值。
use super::story::Goal;

/// 顺序为英、简中、繁中、日、韩、西、法；语言越界时回退英语。
pub(crate) fn describe(goal: &Goal, i: usize) -> String {
    let (words, first, second): ([&str; 7], Option<u64>, Option<u64>) = match goal {
        Goal::CampaignStage(n) => (
            [
                "Reach stage {0} with no encounter in progress",
                "到达阶段 {0}，且当前没有遭遇",
                "到達階段 {0}，且目前沒有遭遇",
                "段階 {0} に到達し、遭遇を終える",
                "단계 {0}에 도달하고 조우 종료",
                "Llega a la etapa {0} sin encuentros activos",
                "Atteindre l’étape {0} sans rencontre en cours",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::TacticsWin(n) => (
            [
                "Team {0} wins the tactical battle",
                "队伍 {0} 赢得战棋战斗",
                "隊伍 {0} 贏得戰棋戰鬥",
                "チーム {0} が戦棋に勝利",
                "팀 {0}이 전술 전투에서 승리",
                "El equipo {0} gana la batalla táctica",
                "L’équipe {0} gagne la bataille tactique",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::ArenaClear => (
            [
                "Complete the arena objectives",
                "完成竞技场目标",
                "完成競技場目標",
                "アリーナの目標を達成",
                "경기장 목표 달성",
                "Completa los objetivos de la arena",
                "Terminer les objectifs de l’arène",
            ],
            None,
            None,
        ),
        Goal::ArenaWin(n) => (
            [
                "Team {0} wins the arena match",
                "队伍 {0} 赢得竞技场比赛",
                "隊伍 {0} 贏得競技場比賽",
                "チーム {0} がアリーナで勝利",
                "팀 {0}이 경기장에서 승리",
                "El equipo {0} gana en la arena",
                "L’équipe {0} gagne dans l’arène",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::OnPlatform(n) => (
            [
                "Land on platform {0}",
                "落在平台 {0} 上",
                "落在平台 {0} 上",
                "足場 {0} に着地",
                "발판 {0}에 착지",
                "Aterriza en la plataforma {0}",
                "Atterrir sur la plateforme {0}",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::ClearPlatform(n) => (
            [
                "Defeat all enemies and land on platform {0}",
                "击倒所有敌人并落在平台 {0} 上",
                "擊倒所有敵人並落在平台 {0} 上",
                "敵を全員倒して足場 {0} に着地",
                "적을 모두 쓰러뜨리고 발판 {0}에 착지",
                "Derrota a todos los enemigos y aterriza en la plataforma {0}",
                "Vaincre tous les ennemis et atterrir sur la plateforme {0}",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::WithPickups { platform, count } => (
            [
                "Collect {1} items and land on platform {0}",
                "收集 {1} 个物品并落在平台 {0} 上",
                "收集 {1} 個物品並落在平台 {0} 上",
                "アイテムを {1} 個集めて足場 {0} に着地",
                "아이템 {1}개를 모으고 발판 {0}에 착지",
                "Recoge {1} objetos y aterriza en la plataforma {0}",
                "Collecter {1} objets et atterrir sur la plateforme {0}",
            ],
            Some(u64::from(*platform)),
            Some(u64::from(*count)),
        ),
        Goal::HasDoubleJump => (
            [
                "Acquire double jump",
                "获得二段跳",
                "獲得二段跳",
                "二段ジャンプを獲得",
                "2단 점프 획득",
                "Consigue el doble salto",
                "Obtenir le double saut",
            ],
            None,
            None,
        ),
        Goal::MatchWin(n) => (
            [
                "Finish the match with team {0} ahead",
                "比赛结束时队伍 {0} 领先",
                "比賽結束時隊伍 {0} 領先",
                "試合終了時にチーム {0} がリード",
                "경기 종료 시 팀 {0}이 앞서기",
                "Termina el partido con el equipo {0} por delante",
                "Finir le match avec l’équipe {0} en tête",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::ParkedAt(n) => (
            [
                "Park and exit the vehicle at point {0}",
                "在地点 {0} 停车并下车",
                "在地點 {0} 停車並下車",
                "地点 {0} に停車して降りる",
                "지점 {0}에 주차하고 내리기",
                "Aparca y baja del vehículo en el punto {0}",
                "Stationner et sortir du véhicule au point {0}",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::FootArrived(n) => (
            [
                "Arrive on foot and stop at point {0}",
                "步行到地点 {0} 并停下",
                "步行到地點 {0} 並停下",
                "地点 {0} に歩いて到着し止まる",
                "지점 {0}에 걸어서 도착해 멈추기",
                "Llega a pie y detente en el punto {0}",
                "Arriver à pied et s’arrêter au point {0}",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::Laps(n) => (
            [
                "Complete at least {0} laps",
                "完成至少 {0} 圈",
                "完成至少 {0} 圈",
                "{0} 周以上完走",
                "{0}바퀴 이상 완주",
                "Completa al menos {0} vueltas",
                "Effectuer au moins {0} tours",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::StandingOn(n) => (
            [
                "Stand on part {0}",
                "站在部件 {0} 上",
                "站在部件 {0} 上",
                "部品 {0} の上に立つ",
                "부품 {0} 위에 서기",
                "Ponte sobre la pieza {0}",
                "Se tenir sur la pièce {0}",
            ],
            Some(u64::from(*n)),
            None,
        ),
        Goal::DuelWin(n) => (
            [
                "Fighter {0} wins the duel",
                "选手 {0} 赢得对决",
                "選手 {0} 贏得對決",
                "選手 {0} が対決に勝利",
                "선수 {0}이 대결에서 승리",
                "El luchador {0} gana el duelo",
                "Le combattant {0} gagne le duel",
            ],
            Some(u64::from(*n)),
            None,
        ),
    };
    let mut result = words.get(i).unwrap_or(&words[0]).to_string();
    if let Some(n) = first {
        result = result.replace("{0}", &n.to_string());
    }
    if let Some(n) = second {
        result = result.replace("{1}", &n.to_string());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_goal_has_seven_complete_translations_and_english_fallback() {
        let cases = [
            Goal::CampaignStage(27),
            Goal::TacticsWin(2),
            Goal::ArenaClear,
            Goal::ArenaWin(2),
            Goal::OnPlatform(7),
            Goal::ClearPlatform(8),
            Goal::WithPickups {
                platform: 9,
                count: 4,
            },
            Goal::HasDoubleJump,
            Goal::MatchWin(1),
            Goal::ParkedAt(3),
            Goal::FootArrived(4),
            Goal::Laps(12),
            Goal::StandingOn(5),
            Goal::DuelWin(0),
        ];
        for goal in &cases {
            for lang in 0..7 {
                let value = describe(goal, lang);
                assert!(!value.is_empty(), "{goal:?} {lang}");
                assert!(!value.contains("{0}") && !value.contains("{1}"), "{value}");
            }
            assert_eq!(describe(goal, usize::MAX), describe(goal, 0));
        }
    }

    #[test]
    fn important_numbers_and_distinct_conditions_are_retained() {
        assert_eq!(
            describe(
                &Goal::WithPickups {
                    platform: 9,
                    count: 4
                },
                1
            ),
            "收集 4 个物品并落在平台 9 上"
        );
        assert_eq!(
            describe(&Goal::ClearPlatform(8), 1),
            "击倒所有敌人并落在平台 8 上"
        );
        assert_eq!(describe(&Goal::MatchWin(1), 1), "比赛结束时队伍 1 领先");
        assert_eq!(describe(&Goal::ParkedAt(3), 1), "在地点 3 停车并下车");
        assert_eq!(describe(&Goal::FootArrived(4), 1), "步行到地点 4 并停下");
        assert_eq!(describe(&Goal::Laps(12), 0), "Complete at least 12 laps");
    }
}
