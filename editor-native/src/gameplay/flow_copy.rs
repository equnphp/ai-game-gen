//! 游戏编辑器玩法工作流与居民面板的超短按钮、标签：节点、试玩、分支、去向等，面向手机窄屏。
//! 语言顺序为英、简中、繁中、日、韩、西、法，与同目录其他 *_copy 一致；索引越界退回英文。
//! 按键名取词，不拼接计数；未登记键返回空串而不是英文，漏译时留白可见，不会露出别的语言。

/// 语言数：英、简中、繁中、日、韩、西、法。
const LANGS: usize = 7;

#[derive(Clone, Copy)]
struct Entry {
    key: &'static str,
    // 依次为英、简中、繁中、日、韩、西、法。每格都是完整短词，不再二次拼接语法。
    words: [&'static str; LANGS],
}

// 键名即调用方传入的字符串，区分大小写、不修剪空白。新增键时同时补齐七种语言，完整性测试逐项核对。
const ENTRIES: [Entry; 38] = [
    Entry { key: "flow", words: ["Flow", "玩法工作流", "玩法工作流", "フロー", "플로우", "Flujo", "Flux"] },
    Entry { key: "node", words: ["Node", "节点", "節點", "ノード", "노드", "Nodo", "Nœud"] },
    Entry { key: "run", words: ["Play again", "重新试玩", "重新試玩", "再プレイ", "다시 플레이", "Repetir", "Rejouer"] },
    Entry { key: "difficulty", words: ["Difficulty", "难度", "難度", "難易度", "난이도", "Dificultad", "Difficulté"] },
    Entry { key: "length", words: ["Length", "规模", "規模", "規模", "규모", "Duración", "Durée"] },
    Entry { key: "pace", words: ["Pace", "步速", "步速", "テンポ", "속도", "Ritmo", "Rythme"] },
    Entry { key: "goal", words: ["Goal", "达成目标", "達成目標", "目標", "목표", "Objetivo", "Objectif"] },
    Entry { key: "branch", words: ["Choice", "选择", "選擇", "選択肢", "선택", "Opción", "Choix"] },
    Entry { key: "end", words: ["Ending", "结局", "結局", "エンディング", "엔딩", "Final", "Fin"] },
    Entry { key: "next", words: ["Next", "下一步", "下一步", "次へ", "다음", "Siguiente", "Suivant"] },
    Entry { key: "start", words: ["Start", "开始", "開始", "開始", "시작", "Iniciar", "Démarrer"] },
    Entry { key: "reset", words: ["Reset", "还原", "還原", "リセット", "초기화", "Restablecer", "Réinitialiser"] },
    // 唯一的完整提示句，说明 preview 只改试玩草稿、重新试玩会从头开始。
    Entry { key: "preview", words: ["Edits the draft only; playing again starts over", "仅修改试玩草稿，重新试玩将从头开始", "僅修改試玩草稿，重新試玩將從頭開始", "下書きのみ変更。再プレイは最初から始まります", "초안만 수정되며 다시 플레이하면 처음부터 시작", "Solo edita el borrador; al repetir empieza de cero", "Modifie seulement le brouillon ; rejouer repart du début"] },
    Entry { key: "back", words: ["Back", "返回", "返回", "戻る", "뒤로", "Volver", "Retour"] },
    Entry { key: "resident", words: ["Resident", "居民", "居民", "住人", "주민", "Residente", "Résident"] },
    Entry { key: "visiting", words: ["Visiting", "来访", "來訪", "訪問中", "방문 중", "De visita", "En visite"] },
    Entry { key: "links", words: ["Relationships", "人际关系", "人際關係", "人間関係", "인간관계", "Relaciones", "Relations"] },
    Entry { key: "memory", words: ["Memory", "长期记忆", "長期記憶", "長期記憶", "장기 기억", "Memoria", "Mémoire"] },
    Entry { key: "trust", words: ["Trust", "信任", "信任", "信頼", "신뢰", "Confianza", "Confiance"] },
    // route 与 origin 成对：居民要去的地点、从哪里来。
    Entry { key: "route", words: ["Destination", "去向", "去向", "行き先", "행선지", "Destino", "Destination"] },
    Entry { key: "origin", words: ["Origin", "来自", "來自", "出発地", "출발지", "Origen", "Origine"] },
    Entry { key: "network", words: ["Network", "居民网络", "居民網絡", "ネットワーク", "네트워크", "Red", "Réseau"] },
    Entry { key: "role", words: ["Job", "职业", "職業", "職業", "직업", "Oficio", "Métier"] },
    Entry { key: "world", words: ["Region", "区域", "區域", "地域", "지역", "Región", "Région"] },
    Entry { key: "daily", words: ["Schedule", "日程", "日程", "日程", "일정", "Horario", "Agenda"] },
    Entry { key: "edit", words: ["Edit", "编辑", "編輯", "編集", "편집", "Editar", "Modifier"] },
    Entry { key: "saved", words: ["Saved", "已保存", "已儲存", "保存済み", "저장됨", "Guardado", "Sauvegardé"] },
    // requires 与 grant 成对：节点的前置条件与发放内容。
    Entry { key: "requires", words: ["Requires", "需要", "需要", "必要", "필요", "Requiere", "Requiert"] },
    Entry { key: "grant", words: ["Grants", "获得", "獲得", "獲得", "획득", "Otorga", "Accorde"] },
    Entry { key: "blocked", words: ["Can't apply this change", "当前调整无法应用", "目前調整無法套用", "現在の変更を適用できません", "현재 변경을 적용할 수 없음", "No se puede aplicar", "Impossible d'appliquer"] },
    Entry { key: "restore", words: ["Undo", "撤销", "撤銷", "元に戻す", "실행 취소", "Deshacer", "Annuler"] },
    Entry { key: "pass", words: ["Done", "完成", "完成", "完了", "완료", "Hecho", "Terminé"] },
    Entry { key: "active", words: ["Current", "当前", "目前", "現在", "현재", "Actual", "Actuel"] },
    Entry { key: "reward", words: ["Reward", "奖励", "獎勵", "報酬", "보상", "Recompensa", "Récompense"] },
    Entry { key: "residents", words: ["Present", "在场人数", "在場人數", "参加人数", "현재 인원", "Presentes", "Présents"] },
    Entry { key: "focus", words: ["View", "查看", "查看", "表示", "보기", "Ver", "Voir"] },
    Entry { key: "swap", words: ["Swap branches", "交换分支", "交換分支", "分岐を入れ替え", "분기 교체", "Intercambiar ramas", "Échanger les branches"] },
    Entry { key: "pending", words: ["Draft changed", "草稿有修改", "草稿有修改", "下書きに変更あり", "초안에 변경 있음", "Borrador modificado", "Brouillon modifié"] },
];

/// 按语言与键取短词。未知语言退回英文，未知键返回空串。
pub(crate) fn tr(lang: usize, k: &str) -> &'static str {
    // 未登记键一律空串，不退回英文，避免漏译被当成已翻译显示出来。
    let Some(entry) = ENTRIES.iter().find(|entry| entry.key == k) else {
        return "";
    };
    entry.words.get(lang).copied().unwrap_or(entry.words[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    // 需求给定的键序与简中原文；英文列同时是越界语言的回退内容。
    const EXPECTED: [(&str, &str, &str); 38] = [
        ("flow", "Flow", "玩法工作流"),
        ("node", "Node", "节点"),
        ("run", "Play again", "重新试玩"),
        ("difficulty", "Difficulty", "难度"),
        ("length", "Length", "规模"),
        ("pace", "Pace", "步速"),
        ("goal", "Goal", "达成目标"),
        ("branch", "Choice", "选择"),
        ("end", "Ending", "结局"),
        ("next", "Next", "下一步"),
        ("start", "Start", "开始"),
        ("reset", "Reset", "还原"),
        ("preview", "Edits the draft only; playing again starts over", "仅修改试玩草稿，重新试玩将从头开始"),
        ("back", "Back", "返回"),
        ("resident", "Resident", "居民"),
        ("visiting", "Visiting", "来访"),
        ("links", "Relationships", "人际关系"),
        ("memory", "Memory", "长期记忆"),
        ("trust", "Trust", "信任"),
        ("route", "Destination", "去向"),
        ("origin", "Origin", "来自"),
        ("network", "Network", "居民网络"),
        ("role", "Job", "职业"),
        ("world", "Region", "区域"),
        ("daily", "Schedule", "日程"),
        ("edit", "Edit", "编辑"),
        ("saved", "Saved", "已保存"),
        ("requires", "Requires", "需要"),
        ("grant", "Grants", "获得"),
        ("blocked", "Can't apply this change", "当前调整无法应用"),
        ("restore", "Undo", "撤销"),
        ("pass", "Done", "完成"),
        ("active", "Current", "当前"),
        ("reward", "Reward", "奖励"),
        ("residents", "Present", "在场人数"),
        ("focus", "View", "查看"),
        ("swap", "Swap branches", "交换分支"),
        ("pending", "Draft changed", "草稿有修改"),
    ];

    // 手机窄屏一行放得下的上限；除 preview 外都是按钮或标签。
    const MAX_CHARS: usize = 24;
    // preview 是唯一的完整提示句，允许占两行；当前最长的是法文。
    const SENTENCE_MAX_CHARS: usize = 56;

    #[test]
    fn every_key_has_seven_non_empty_words() {
        assert_eq!(ENTRIES.len(), EXPECTED.len());
        for (entry, (key, en, zh)) in ENTRIES.iter().zip(EXPECTED) {
            assert_eq!(entry.key, key);
            // 英文与简中逐项对齐需求原文。
            assert_eq!(entry.words[0], en);
            assert_eq!(entry.words[1], zh);
            // 只有 preview 是提示句，按句子上限检查；其余按标签上限。
            let limit = if entry.key == "preview" { SENTENCE_MAX_CHARS } else { MAX_CHARS };
            for lang in 0..LANGS {
                let word = entry.words[lang];
                assert!(!word.is_empty(), "{key} lang {lang} 为空");
                assert_eq!(word.trim(), word, "{key} lang {lang} 首尾有多余空白");
                assert!(word.chars().count() <= limit, "{key} lang {lang} 过长: {word}");
            }
        }
    }

    #[test]
    fn keys_are_unique_and_languages_are_not_copied() {
        // 键不重复，否则先登记的会遮住后登记的。
        for (i, a) in ENTRIES.iter().enumerate() {
            for b in &ENTRIES[i + 1..] {
                assert_ne!(a.key, b.key);
            }
        }
        // 任意两种语言至少有一个键不同，防止整列误抄成另一列。
        for a in 0..LANGS {
            for b in a + 1..LANGS {
                assert!(ENTRIES.iter().any(|e| e.words[a] != e.words[b]), "语言 {a} 与 {b} 整列相同");
            }
        }
        // 每个键至少一种语言与英文不同，防止整行误抄成英文。
        for e in &ENTRIES {
            assert!(e.words[1..].iter().any(|w| *w != e.words[0]), "{} 整行都是英文", e.key);
        }
    }

    #[test]
    fn every_key_resolves_in_every_language() {
        for (index, (key, _, _)) in EXPECTED.iter().enumerate() {
            for lang in 0..LANGS {
                assert_eq!(tr(lang, key), ENTRIES[index].words[lang], "{key} lang {lang}");
            }
        }
    }

    #[test]
    fn unknown_language_falls_back_to_english() {
        for (key, en, _) in EXPECTED {
            assert_eq!(tr(0, key), en);
            // 越界、远超范围与极值一律英文。
            for lang in [LANGS, LANGS + 1, usize::MAX] {
                assert_eq!(tr(lang, key), en, "{key} lang {lang}");
            }
        }
    }

    #[test]
    fn unknown_key_is_empty_in_every_language() {
        // 未登记键、空串、大小写或空白变体一律空串：匹配是精确的，不回退英文也不 panic。
        for lang in 0..LANGS {
            for key in ["", "no_such_key", "Node", "node ", " node", " Node "] {
                assert_eq!(tr(lang, key), "");
            }
        }
        // 越界语言配未知键仍是空串。
        assert_eq!(tr(usize::MAX, ""), "");
    }
}
