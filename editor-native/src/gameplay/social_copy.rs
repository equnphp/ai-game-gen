//! 社交 NPC 的简短标签：日常状态、关系、委托与自由对话，面向手机窄屏。
//! 语言顺序为英、简中、繁中、日、韩、西、法，与同目录其他 *_copy 一致；索引越界退回英文。
//! 按键名取词，不拼接计数；未登记键返回空串而不是英文，漏译时留白可见，不会露出别的语言。

/// 语言数：英、简中、繁中、日、韩、西、法。
const LANGS: usize = 7;
// 短摘要仅用于授权卡；展开后仍可逐项核对本轮实际发送的完整正文。
pub(crate) const SCOPE: [&str; 7] = [
    "Question, role, quest, memory, news and up to 3 turns",
    "问题、角色、委托、长期记忆、近况和至多三轮问答",
    "問題、角色、委託、長期記憶、近況和至多三輪問答",
    "質問、人物、依頼、記憶、近況と直近最大3往復",
    "질문, 역할, 임무, 기억, 소식과 최근 대화 최대 3회",
    "Pregunta, rol, misión, memoria, noticias y hasta 3 turnos",
    "Question, rôle, quête, mémoire, nouvelles et 3 échanges max.",
];

#[derive(Clone, Copy)]
struct Entry {
    key: &'static str,
    // 依次为英、简中、繁中、日、韩、西、法。每格都是完整短词，不再二次拼接语法。
    words: [&'static str; LANGS],
}

// 键名即调用方传入的字符串，区分大小写、不修剪空白。新增键时同时补齐七种语言，完整性测试逐项核对。
const ENTRIES: [Entry; 28] = [
    Entry { key: "expired", words: ["Expired", "已失效", "已失效", "期限切れ", "만료됨", "Caducada", "Expirée"] },
    Entry { key: "patrol", words: ["Patrol", "巡逻", "巡邏", "巡回", "순찰", "Patrulla", "Patrouille"] },
    Entry { key: "work", words: ["Work", "工作", "工作", "仕事", "작업", "Trabajo", "Travail"] },
    Entry { key: "rest", words: ["Rest", "休息", "休息", "休憩", "휴식", "Descanso", "Repos"] },
    Entry { key: "travel", words: ["Away", "外出", "外出", "外出", "외출", "Ausente", "Absent"] },
    Entry { key: "affinity", words: ["Affinity", "好感", "好感", "好感度", "호감도", "Afinidad", "Affinité"] },
    Entry { key: "reputation", words: ["Reputation", "声望", "聲望", "名声", "평판", "Reputación", "Réputation"] },
    Entry { key: "rival", words: ["Rival", "对手", "對手", "ライバル", "라이벌", "Rival", "Rival"] },
    Entry { key: "friendly", words: ["Friendly", "友好", "友好", "友好", "우호", "Amistoso", "Amical"] },
    Entry { key: "hostile", words: ["Hostile", "敌对", "敵對", "敵対", "적대", "Hostil", "Hostile"] },
    Entry { key: "neutral", words: ["Neutral", "中立", "中立", "中立", "중립", "Neutral", "Neutre"] },
    Entry { key: "accept", words: ["Accept", "接取", "接取", "受注", "수락", "Aceptar", "Accepter"] },
    Entry { key: "decline", words: ["Decline", "谢绝", "婉拒", "断る", "거절", "Rechazar", "Refuser"] },
    Entry { key: "task", words: ["Task", "委托", "委託", "依頼", "의뢰", "Encargo", "Tâche"] },
    Entry { key: "defeat", words: ["Defeat", "击退", "擊退", "撃退", "격퇴", "Derrotar", "Repousser"] },
    Entry { key: "collect", words: ["Collect", "收集", "收集", "収集", "수집", "Recoger", "Collecter"] },
    Entry { key: "arrive", words: ["Arrive", "到达终点", "抵達終點", "ゴール到達", "도착", "Llegar", "Arriver"] },
    Entry { key: "done", words: ["Done", "已完成", "已完成", "完了", "완료", "Hecho", "Terminé"] },
    Entry { key: "chat", words: ["Chat", "自由对话", "自由對話", "自由会話", "자유 대화", "Charla libre", "Discussion libre"] },
    Entry { key: "ask", words: ["Send", "发送", "傳送", "送信", "보내기", "Enviar", "Envoyer"] },
    Entry { key: "back", words: ["Back", "返回", "返回", "戻る", "뒤로", "Volver", "Retour"] },
    Entry { key: "waiting", words: ["Waiting for reply", "等待回复", "等待回覆", "返信待ち", "응답 대기", "Esperando respuesta", "En attente de réponse"] },
    Entry { key: "failed", words: ["Reply failed", "回复失败", "回覆失敗", "返信失敗", "응답 실패", "Sin respuesta", "Pas de réponse"] },
    Entry { key: "retry", words: ["Retry", "重试", "重試", "再試行", "재시도", "Reintentar", "Réessayer"] },
    Entry { key: "inactive", words: ["Declined", "已谢绝", "已婉拒", "断り済み", "거절됨", "Rechazado", "Refusé"] },
    Entry { key: "reward", words: ["Reward", "奖励", "獎勵", "報酬", "보상", "Recompensa", "Récompense"] },
    Entry { key: "busy", words: ["In progress", "进行中", "進行中", "進行中", "진행 중", "En curso", "En cours"] },
    Entry { key: "hint", words: ["What do you want to ask?", "想问些什么？", "想問些什麼？", "何を聞きますか？", "무엇을 물어볼까요?", "¿Qué quieres preguntar?", "Que veux-tu demander ?"] },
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
    const EXPECTED: [(&str, &str, &str); 28] = [
        ("expired", "Expired", "已失效"),
        ("patrol", "Patrol", "巡逻"),
        ("work", "Work", "工作"),
        ("rest", "Rest", "休息"),
        ("travel", "Away", "外出"),
        ("affinity", "Affinity", "好感"),
        ("reputation", "Reputation", "声望"),
        ("rival", "Rival", "对手"),
        ("friendly", "Friendly", "友好"),
        ("hostile", "Hostile", "敌对"),
        ("neutral", "Neutral", "中立"),
        ("accept", "Accept", "接取"),
        ("decline", "Decline", "谢绝"),
        ("task", "Task", "委托"),
        ("defeat", "Defeat", "击退"),
        ("collect", "Collect", "收集"),
        ("arrive", "Arrive", "到达终点"),
        ("done", "Done", "已完成"),
        ("chat", "Chat", "自由对话"),
        ("ask", "Send", "发送"),
        ("back", "Back", "返回"),
        ("waiting", "Waiting for reply", "等待回复"),
        ("failed", "Reply failed", "回复失败"),
        ("retry", "Retry", "重试"),
        ("inactive", "Declined", "已谢绝"),
        ("reward", "Reward", "奖励"),
        ("busy", "In progress", "进行中"),
        ("hint", "What do you want to ask?", "想问些什么？"),
    ];

    // 手机窄屏一行放得下的上限；当前最长的是英文提示语。
    const MAX_CHARS: usize = 24;

    #[test]
    fn every_key_has_seven_non_empty_words() {
        assert_eq!(ENTRIES.len(), EXPECTED.len());
        for (entry, (key, en, zh)) in ENTRIES.iter().zip(EXPECTED) {
            assert_eq!(entry.key, key);
            // 英文与简中逐项对齐需求原文。
            assert_eq!(entry.words[0], en);
            assert_eq!(entry.words[1], zh);
            for lang in 0..LANGS {
                let word = entry.words[lang];
                assert!(!word.is_empty(), "{key} lang {lang} 为空");
                assert_eq!(word.trim(), word, "{key} lang {lang} 首尾有多余空白");
                assert!(word.chars().count() <= MAX_CHARS, "{key} lang {lang} 过长: {word}");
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
            for key in ["", "no_such_key", "Patrol", "patrol ", " patrol", " Patrol "] {
                assert_eq!(tr(lang, key), "");
            }
        }
        // 越界语言配未知键仍是空串。
        assert_eq!(tr(usize::MAX, ""), "");
    }
}
