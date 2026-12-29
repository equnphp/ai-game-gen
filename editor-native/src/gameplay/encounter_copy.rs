//! NPC 对话分路的摘要、去向短词与差异摘要标题，面向手机窄屏。语言顺序与 chain_copy 一致，索引越界退回英文。
//! 只原样拼接调用方给的计数与关号，不截断、不换算；关号 0 约定为结局。分路单位词只为西文分单复数，CJK 同形。

#[derive(Clone, Copy)]
struct Words {
    dialogue: &'static str,
    fork_one: &'static str,
    fork_many: &'static str,
    chapter_pre: &'static str,
    chapter_post: &'static str,
    ending: &'static str,
    // 标题里对话词与关号词之间的间隔：中文不留空格，其余语言留。
    gap: &'static str,
    // 西文词序：数字在分路单位词前，标题以对话词开头；CJK 相反。
    west: bool,
}

// 依次为英、简中、繁中、日、韩、西、法。每格都是完整短词，不再二次拼接语法。
const WORDS: [Words; 7] = [
    Words { dialogue: "Dialogue", fork_one: "fork", fork_many: "forks", chapter_pre: "Lv.", chapter_post: "", ending: "Ending", gap: " ", west: true },
    Words { dialogue: "剧情对话", fork_one: "分路", fork_many: "分路", chapter_pre: "第", chapter_post: "关", ending: "结局", gap: "", west: false },
    Words { dialogue: "劇情對話", fork_one: "分路", fork_many: "分路", chapter_pre: "第", chapter_post: "關", ending: "結局", gap: "", west: false },
    Words { dialogue: "ストーリー会話", fork_one: "分岐", fork_many: "分岐", chapter_pre: "第", chapter_post: "章", ending: "エンディング", gap: " ", west: false },
    Words { dialogue: "스토리 대화", fork_one: "분기", fork_many: "분기", chapter_pre: "", chapter_post: "장", ending: "엔딩", gap: " ", west: false },
    Words { dialogue: "Diálogo", fork_one: "rama", fork_many: "ramas", chapter_pre: "Nivel ", chapter_post: "", ending: "Final", gap: " ", west: true },
    Words { dialogue: "Dialogue", fork_one: "branche", fork_many: "branches", chapter_pre: "Niv.", chapter_post: "", ending: "Fin", gap: " ", west: true },
];

fn words(lang: usize) -> Words {
    WORDS.get(lang).copied().unwrap_or(WORDS[0])
}

/// 紧凑摘要：剧情对话 N · 分路 M。西文按单复数选单位词，数字原样保留。
pub(crate) fn summary(lang: usize, count: usize, forks: usize) -> String {
    let w = words(lang);
    let unit = if forks == 1 { w.fork_one } else { w.fork_many };
    // 西文“2 forks”，CJK“分路 2”；零在英文里仍用复数。
    let fork = if w.west {
        format!("{} {}", forks, unit)
    } else {
        format!("{} {}", unit, forks)
    };
    format!("{} {} · {}", w.dialogue, count, fork)
}

/// 去向短词：第3关；关号为 0 时是结局，不显示“第0关”。
pub(crate) fn destination(lang: usize, chapter: u16) -> String {
    let w = words(lang);
    if chapter == 0 {
        return w.ending.to_string();
    }
    format!("{}{}{}", w.chapter_pre, chapter, w.chapter_post)
}

/// 差异摘要标题：第3关剧情对话；关号为 0 时以结局代替关号。
pub(crate) fn heading(lang: usize, chapter: u16) -> String {
    let w = words(lang);
    let dest = destination(lang, chapter);
    // 西文“Dialogue Lv.3”，CJK“第3关剧情对话”。
    if w.west {
        format!("{}{}{}", w.dialogue, w.gap, dest)
    } else {
        format!("{}{}{}", dest, w.gap, w.dialogue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_langs_and_out_of_range_falls_back_to_english() {
        // 每行依次为：摘要、去向、结局去向、标题、结局标题。
        let rows = [
            ["Dialogue 3 · 2 forks", "Lv.3", "Ending", "Dialogue Lv.3", "Dialogue Ending"],
            ["剧情对话 3 · 分路 2", "第3关", "结局", "第3关剧情对话", "结局剧情对话"],
            ["劇情對話 3 · 分路 2", "第3關", "結局", "第3關劇情對話", "結局劇情對話"],
            ["ストーリー会話 3 · 分岐 2", "第3章", "エンディング", "第3章 ストーリー会話", "エンディング ストーリー会話"],
            ["스토리 대화 3 · 분기 2", "3장", "엔딩", "3장 스토리 대화", "엔딩 스토리 대화"],
            ["Diálogo 3 · 2 ramas", "Nivel 3", "Final", "Diálogo Nivel 3", "Diálogo Final"],
            ["Dialogue 3 · 2 branches", "Niv.3", "Fin", "Dialogue Niv.3", "Dialogue Fin"],
        ];
        for lang in 0..7 {
            let [line, dest, end, head, end_head] = rows[lang];
            assert_eq!(summary(lang, 3, 2), line);
            assert_eq!(destination(lang, 3), dest);
            assert_eq!(destination(lang, 0), end);
            assert_eq!(heading(lang, 3), head);
            assert_eq!(heading(lang, 0), end_head);
        }
        // 每列七种语言两两不同，防止某列误抄成另一列。
        for col in 0..5 {
            for a in 0..7 {
                for b in a + 1..7 {
                    assert_ne!(rows[a][col], rows[b][col]);
                }
            }
        }
        // 越界一律英语。
        for lang in [7, usize::MAX] {
            assert_eq!(summary(lang, 3, 2), rows[0][0]);
            assert_eq!(destination(lang, 0), rows[0][2]);
            assert_eq!(heading(lang, 3), rows[0][3]);
        }
    }

    #[test]
    fn numbers_are_exact_and_western_uses_singular_for_one() {
        // 西文单复数：1 用单数，0 与其他用复数；CJK 同形。
        assert_eq!(summary(0, 1, 1), "Dialogue 1 · 1 fork");
        assert_eq!(summary(0, 1, 0), "Dialogue 1 · 0 forks");
        assert_eq!(summary(5, 0, 1), "Diálogo 0 · 1 rama");
        assert_eq!(summary(6, 0, 1), "Dialogue 0 · 1 branche");
        assert_eq!(summary(1, 0, 1), "剧情对话 0 · 分路 1");
        // 极值与多位数原样保留，不截断、不换算。
        assert_eq!(summary(0, usize::MAX, usize::MAX), format!("Dialogue {} · {} forks", usize::MAX, usize::MAX));
        assert_eq!(destination(1, u16::MAX), format!("第{}关", u16::MAX));
        assert_eq!(heading(1, 12), "第12关剧情对话");
        assert_eq!(heading(0, 12), "Dialogue Lv.12");
    }
}
