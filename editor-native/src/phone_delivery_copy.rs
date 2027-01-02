//! 交付列表文案，列序为英、简中、繁中、日、韩、西、法。

const LABELS: [[&str; 7]; 14] = [
    ["All", "全部", "全部", "すべて", "전체", "Todo", "Tout"],
    [
        "Needs my action",
        "待我处理",
        "待我處理",
        "要対応",
        "내 처리 필요",
        "Pendiente",
        "À traiter",
    ],
    [
        "Adopted",
        "已采用",
        "已採用",
        "採用済み",
        "채택됨",
        "Adoptado",
        "Adopté",
    ],
    [
        "History",
        "历史",
        "歷史",
        "履歴",
        "기록",
        "Historial",
        "Historique",
    ],
    [
        "Back to the original turn",
        "回到原轮",
        "回到原輪",
        "元のやり取りに戻る",
        "원래 대화로 돌아가기",
        "Volver al turno original",
        "Revenir au tour d’origine",
    ],
    [
        "Continue review",
        "继续审阅",
        "繼續審閱",
        "確認を続ける",
        "검토 계속",
        "Seguir revisando",
        "Continuer l’examen",
    ],
    [
        "View plan",
        "查看方案",
        "查看方案",
        "プランを見る",
        "계획 보기",
        "Ver plan",
        "Voir le plan",
    ],
    [
        "Back to conversation",
        "回到对话",
        "回到對話",
        "会話に戻る",
        "대화로 돌아가기",
        "Volver a la conversación",
        "Retour à la conversation",
    ],
    [
        "Awaiting adoption",
        "待采用",
        "待採用",
        "採用待ち",
        "채택 대기",
        "Pendiente de adoptar",
        "En attente d’adoption",
    ],
    [
        "Past plans",
        "历史方案",
        "歷史方案",
        "過去のプラン",
        "이전 계획",
        "Planes anteriores",
        "Plans précédents",
    ],
    [
        "No deliveries in this category",
        "此分类暂无交付物",
        "此分類暫無交付物",
        "この分類に成果物はありません",
        "이 분류에 전달물이 없습니다",
        "No hay entregas en esta categoría",
        "Aucun livrable dans cette catégorie",
    ],
    [
        "Original request",
        "原始需求",
        "原始需求",
        "元の要望",
        "원래 요청",
        "Solicitud original",
        "Demande initiale",
    ],
    [
        "Local template",
        "本机模板",
        "本機範本",
        "端末内テンプレート",
        "기기 내 템플릿",
        "Plantilla local",
        "Modèle local",
    ],
    [
        "Last 30 turns",
        "最近30轮",
        "最近30輪",
        "直近30回",
        "최근 30회",
        "Últimos 30 turnos",
        "30 derniers échanges",
    ],
];

/// 未知语言回退英语；未知键返回空串，避免显示内部编号。
pub(super) fn label(lang: usize, key: usize) -> &'static str {
    LABELS
        .get(key)
        .map_or("", |row| row.get(lang).copied().unwrap_or(row[0]))
}

/// 按各语言习惯显示轮次，编号直接来自调用方。
pub(super) fn round(lang: usize, n: usize) -> String {
    match lang {
        1 => format!("第 {n} 轮"),
        2 => format!("第 {n} 輪"),
        3 => format!("第{n}回"),
        4 => format!("{n}번째 대화"),
        5 => format!("Turno {n}"),
        6 => format!("Tour {n}"),
        _ => format!("Turn {n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_cover_seven_languages_and_unknown_keys_are_empty() {
        for key in 0..14 {
            for lang in 0..7 {
                assert!(!label(lang, key).trim().is_empty(), "{key} {lang}");
            }
            assert_eq!(label(usize::MAX, key), label(0, key));
        }
        assert_eq!(label(0, 14), "");
        assert_eq!(label(usize::MAX, usize::MAX), "");
    }

    #[test]
    fn rounds_format_each_language_and_fallback() {
        let expected = [
            "Turn 4",
            "第 4 轮",
            "第 4 輪",
            "第4回",
            "4번째 대화",
            "Turno 4",
            "Tour 4",
        ];
        for (lang, value) in expected.iter().enumerate() {
            assert_eq!(round(lang, 4), *value);
            assert!(round(lang, 0).contains('0'));
        }
        assert_eq!(round(usize::MAX, 4), "Turn 4");
    }
}
