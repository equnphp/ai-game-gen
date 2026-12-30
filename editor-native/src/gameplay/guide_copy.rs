//! 向导 NPC 交谈界面的短词与摘要，面向手机窄屏。语言顺序与 encounter_copy 一致，索引越界退回英文。
//! 只原样拼接调用方给的计数与关号，不截断、不换算。单位词只为西文分单复数，CJK 同形。

#[derive(Clone, Copy)]
struct Words {
    talk: &'static str,
    leave: &'static str,
    // 话题问过后打的标记。
    read: &'static str,
    guide_one: &'static str,
    guide_many: &'static str,
    topic_one: &'static str,
    topic_many: &'static str,
    scene_guide: &'static str,
    chapter_pre: &'static str,
    chapter_post: &'static str,
    // 标题里场景向导词与关号词之间的间隔：中文不留空格，其余语言留。
    gap: &'static str,
    // 西文词序：数字在单位词前，标题以场景向导词开头；CJK 相反。
    west: bool,
}

// 依次为英、简中、繁中、日、韩、西、法。每格都是完整短词，不再二次拼接语法。
const WORDS: [Words; 7] = [
    Words { talk: "Talk", leave: "Leave", read: "Asked", guide_one: "Guide", guide_many: "Guides", topic_one: "topic", topic_many: "topics", scene_guide: "Scene Guide", chapter_pre: "Lv.", chapter_post: "", gap: " ", west: true },
    Words { talk: "交谈", leave: "告辞", read: "已问", guide_one: "向导", guide_many: "向导", topic_one: "话题", topic_many: "话题", scene_guide: "场景向导", chapter_pre: "第", chapter_post: "关", gap: "", west: false },
    Words { talk: "交談", leave: "告辭", read: "已問", guide_one: "嚮導", guide_many: "嚮導", topic_one: "話題", topic_many: "話題", scene_guide: "場景嚮導", chapter_pre: "第", chapter_post: "關", gap: "", west: false },
    Words { talk: "話す", leave: "立ち去る", read: "質問済み", guide_one: "案内人", guide_many: "案内人", topic_one: "話題", topic_many: "話題", scene_guide: "シーン案内", chapter_pre: "第", chapter_post: "章", gap: " ", west: false },
    Words { talk: "대화", leave: "떠나기", read: "질문 완료", guide_one: "가이드", guide_many: "가이드", topic_one: "질문", topic_many: "질문", scene_guide: "장면 가이드", chapter_pre: "", chapter_post: "장", gap: " ", west: false },
    Words { talk: "Hablar", leave: "Despedirse", read: "Preguntado", guide_one: "Guía", guide_many: "Guías", topic_one: "tema", topic_many: "temas", scene_guide: "Guía de escena", chapter_pre: "Nivel ", chapter_post: "", gap: " ", west: true },
    Words { talk: "Parler", leave: "Partir", read: "Déjà demandé", guide_one: "Guide", guide_many: "Guides", topic_one: "sujet", topic_many: "sujets", scene_guide: "Guide de scène", chapter_pre: "Niv.", chapter_post: "", gap: " ", west: true },
];

fn words(lang: usize) -> Words {
    WORDS.get(lang).copied().unwrap_or(WORDS[0])
}

/// 交谈选项。
pub(crate) fn talk(lang: usize) -> &'static str {
    words(lang).talk
}

/// 告辞选项。
pub(crate) fn leave(lang: usize) -> &'static str {
    words(lang).leave
}

/// 已问标记：话题问过后显示。
pub(crate) fn read(lang: usize) -> &'static str {
    words(lang).read
}

/// 紧凑摘要：向导 N · 话题 M。西文按单复数选单位词，数字原样保留。
pub(crate) fn summary(lang: usize, count: usize, topics: usize) -> String {
    let w = words(lang);
    // 西文“2 topics”，CJK“话题 2”；零在英文里仍用复数。
    let unit = |n: usize, one: &'static str, many: &'static str| {
        let u = if n == 1 { one } else { many };
        if w.west { format!("{} {}", n, u) } else { format!("{} {}", u, n) }
    };
    format!("{} · {}", unit(count, w.guide_one, w.guide_many), unit(topics, w.topic_one, w.topic_many))
}

/// 场景向导标题：第1关场景向导。关号原样保留，不特殊处理 0。
pub(crate) fn heading(lang: usize, chapter: u16) -> String {
    let w = words(lang);
    let dest = format!("{}{}{}", w.chapter_pre, chapter, w.chapter_post);
    // 西文“Scene Guide Lv.1”，CJK“第1关场景向导”。
    if w.west {
        format!("{}{}{}", w.scene_guide, w.gap, dest)
    } else {
        format!("{}{}{}", dest, w.gap, w.scene_guide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_langs_and_out_of_range_falls_back_to_english() {
        // 每行依次为：交谈、告辞、已问、摘要、标题。
        let rows = [
            ["Talk", "Leave", "Asked", "1 Guide · 2 topics", "Scene Guide Lv.1"],
            ["交谈", "告辞", "已问", "向导 1 · 话题 2", "第1关场景向导"],
            ["交談", "告辭", "已問", "嚮導 1 · 話題 2", "第1關場景嚮導"],
            ["話す", "立ち去る", "質問済み", "案内人 1 · 話題 2", "第1章 シーン案内"],
            ["대화", "떠나기", "질문 완료", "가이드 1 · 질문 2", "1장 장면 가이드"],
            ["Hablar", "Despedirse", "Preguntado", "1 Guía · 2 temas", "Guía de escena Nivel 1"],
            ["Parler", "Partir", "Déjà demandé", "1 Guide · 2 sujets", "Guide de scène Niv.1"],
        ];
        for lang in 0..7 {
            let [talk_w, leave_w, read_w, line, head] = rows[lang];
            assert_eq!(talk(lang), talk_w);
            assert_eq!(leave(lang), leave_w);
            assert_eq!(read(lang), read_w);
            assert_eq!(summary(lang, 1, 2), line);
            assert_eq!(heading(lang, 1), head);
        }
        // 越界一律英语。
        for lang in [7, usize::MAX] {
            assert_eq!(talk(lang), rows[0][0]);
            assert_eq!(leave(lang), rows[0][1]);
            assert_eq!(read(lang), rows[0][2]);
            assert_eq!(summary(lang, 1, 2), rows[0][3]);
            assert_eq!(heading(lang, 1), rows[0][4]);
        }
    }

    #[test]
    fn numbers_are_exact_and_western_uses_singular_for_one() {
        // 西文单复数：1 用单数，0 与其他用复数；CJK 同形。
        assert_eq!(summary(0, 1, 1), "1 Guide · 1 topic");
        assert_eq!(summary(0, 2, 0), "2 Guides · 0 topics");
        assert_eq!(summary(5, 1, 1), "1 Guía · 1 tema");
        assert_eq!(summary(6, 2, 1), "2 Guides · 1 sujet");
        assert_eq!(summary(1, 2, 1), "向导 2 · 话题 1");
        // 极值与多位数原样保留，不截断、不换算。
        assert_eq!(summary(0, usize::MAX, usize::MAX), format!("{} Guides · {} topics", usize::MAX, usize::MAX));
        assert_eq!(heading(1, u16::MAX), format!("第{}关场景向导", u16::MAX));
        assert_eq!(heading(0, 12), "Scene Guide Lv.12");
        assert_eq!(heading(4, 12), "12장 장면 가이드");
    }
}
