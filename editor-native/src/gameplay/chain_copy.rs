//! 任务链的一行进度短句与候选摘要，面向手机窄屏。语言顺序与 quest_copy 一致，索引越界时退回英文。
//! 只拼接调用方给的计数，不判断链是否可领奖或步骤是否切换；满完成时只留完成行，当前计数截到目标。

#[derive(Clone, Copy)]
struct Words {
    // 关号前后缀，拼成“第2关”“Lv.2”一类短词。
    chapter_pre: &'static str,
    chapter_post: &'static str,
    kill: &'static str,
    collect: &'static str,
    deliver: &'static str,
    clear: &'static str,
    any: &'static str,
    done: &'static str,
    chain: &'static str,
    // 步数单位词，只为西文单复数；CJK 两者相同。
    step_one: &'static str,
    step_many: &'static str,
}

// 依次为英、简中、繁中、日、韩、西、法。每格都是完整短词，各语言不再二次拼接语法。
const WORDS: [Words; 7] = [
    Words {
        chapter_pre: "Lv.",
        chapter_post: "",
        kill: "KO",
        collect: "Collect",
        deliver: "Deliver",
        clear: "Clear",
        any: "Goal",
        done: "Done",
        chain: "Chain",
        step_one: "step",
        step_many: "steps",
    },
    Words {
        chapter_pre: "第",
        chapter_post: "关",
        kill: "击倒",
        collect: "收信",
        deliver: "交信",
        clear: "通关",
        any: "目标",
        done: "任务完成",
        chain: "任务链",
        step_one: "步",
        step_many: "步",
    },
    Words {
        chapter_pre: "第",
        chapter_post: "關",
        kill: "擊倒",
        collect: "收信",
        deliver: "交信",
        clear: "通關",
        any: "目標",
        done: "任務完成",
        chain: "任務鏈",
        step_one: "步",
        step_many: "步",
    },
    Words {
        chapter_pre: "第",
        chapter_post: "章",
        kill: "撃破",
        collect: "回収",
        deliver: "配達",
        clear: "クリア",
        any: "目標",
        done: "完了",
        chain: "チェーン",
        step_one: "段",
        step_many: "段",
    },
    Words {
        chapter_pre: "",
        chapter_post: "장",
        kill: "처치",
        collect: "수집",
        deliver: "전달",
        clear: "클리어",
        any: "목표",
        done: "완료",
        chain: "체인",
        step_one: "단계",
        step_many: "단계",
    },
    Words {
        chapter_pre: "Nivel ",
        chapter_post: "",
        kill: "KO",
        collect: "Recoger",
        deliver: "Entregar",
        clear: "Superar",
        any: "Meta",
        done: "Completo",
        chain: "Cadena",
        step_one: "paso",
        step_many: "pasos",
    },
    Words {
        chapter_pre: "Niv.",
        chapter_post: "",
        kill: "KO",
        collect: "Collecte",
        deliver: "Livrer",
        clear: "Terminer",
        any: "But",
        done: "Terminé",
        chain: "Chaîne",
        step_one: "étape",
        step_many: "étapes",
    },
];

/// 任务链进度短句：当前步号/总数 · 目标关号 目标 当前/目标 · 累计经验。
/// `done` 为已完成步数，`xp` 为累计已获经验；`goal` 取 "kill"/"collect"/"deliver"/"clear"，
/// 其他值用通用目标短词。满完成（含总数为零）时只显示“任务完成 总数/总数 · XP”。
pub(crate) fn progress(
    locale: usize,
    done: usize,
    total: usize,
    chapter: u16,
    goal: &str,
    current: u16,
    target: u16,
    xp: u16,
) -> String {
    let w = WORDS.get(locale).copied().unwrap_or(WORDS[0]);
    // 已完成步数达到或超过总数（含总数为零）即视为满完成，只显示完成行，不再露出目标与计数；
    // 超出总数时按总数显示，不露出 4/3。
    if done >= total {
        return format!("{} {}/{} · {} XP", w.done, total, total, xp);
    }
    // 当前步号 = 已完成步数 + 1；此处 done < total，加一后不会越过总数，仍用饱和加法与截断兜底。
    let step = done.saturating_add(1).min(total);
    let goal_word = match goal {
        "kill" => w.kill,
        "collect" => w.collect,
        "deliver" => w.deliver,
        "clear" => w.clear,
        // 未登记目标用通用短词，不因调用方传入新字符串而露出空白。
        _ => w.any,
    };
    let mut parts = Vec::with_capacity(3);
    parts.push(format!("{}/{}", step, total));
    // 目标计数为零时不显示 0/0，只留关号与目标短词；当前计数超过目标时截到目标。
    if target > 0 {
        parts.push(format!(
            "{}{}{} {} {}/{}",
            w.chapter_pre,
            chapter,
            w.chapter_post,
            goal_word,
            current.min(target),
            target
        ));
    } else {
        parts.push(format!(
            "{}{}{} {}",
            w.chapter_pre, chapter, w.chapter_post, goal_word
        ));
    }
    parts.push(format!("{} XP", xp));
    parts.join(" · ")
}

/// 任务链候选及变更说明用的摘要：任务链 N 步 · 累计经验。
pub(crate) fn summary(locale: usize, steps: usize, xp: u16) -> String {
    let w = WORDS.get(locale).copied().unwrap_or(WORDS[0]);
    // 只有西文区分单复数，CJK 两个词相同，直接按步数选词。
    let unit = if steps == 1 { w.step_one } else { w.step_many };
    format!("{} {} {} · {} XP", w.chain, steps, unit, xp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_locales_and_out_of_range_falls_back_to_english() {
        let pending = [
            "2/3 · Lv.2 Collect 0/1 · 50 XP",
            "2/3 · 第2关 收信 0/1 · 50 XP",
            "2/3 · 第2關 收信 0/1 · 50 XP",
            "2/3 · 第2章 回収 0/1 · 50 XP",
            "2/3 · 2장 수집 0/1 · 50 XP",
            "2/3 · Nivel 2 Recoger 0/1 · 50 XP",
            "2/3 · Niv.2 Collecte 0/1 · 50 XP",
        ];
        let complete = [
            "Done 3/3 · 200 XP",
            "任务完成 3/3 · 200 XP",
            "任務完成 3/3 · 200 XP",
            "完了 3/3 · 200 XP",
            "완료 3/3 · 200 XP",
            "Completo 3/3 · 200 XP",
            "Terminé 3/3 · 200 XP",
        ];
        let chains = [
            "Chain 3 steps · 200 XP",
            "任务链 3 步 · 200 XP",
            "任務鏈 3 步 · 200 XP",
            "チェーン 3 段 · 200 XP",
            "체인 3 단계 · 200 XP",
            "Cadena 3 pasos · 200 XP",
            "Chaîne 3 étapes · 200 XP",
        ];
        for locale in 0..7 {
            assert_eq!(
                progress(locale, 1, 3, 2, "collect", 0, 1, 50),
                pending[locale]
            );
            assert_eq!(
                progress(locale, 3, 3, 2, "collect", 1, 1, 200),
                complete[locale]
            );
            assert_eq!(summary(locale, 3, 200), chains[locale]);
        }
        // 七种语言两两不同，防止某列误抄成另一列。
        for list in [&pending, &complete, &chains] {
            for (i, a) in list.iter().enumerate() {
                for b in &list[i + 1..] {
                    assert_ne!(a, b);
                }
            }
        }
        // 越界一律英语。
        for locale in [7, usize::MAX] {
            assert_eq!(progress(locale, 1, 3, 2, "collect", 0, 1, 50), pending[0]);
            assert_eq!(progress(locale, 3, 3, 2, "collect", 1, 1, 200), complete[0]);
            assert_eq!(summary(locale, 3, 200), chains[0]);
        }
    }

    #[test]
    fn goal_words_and_unknown_goal_use_generic_word() {
        let line = |goal: &str| progress(1, 0, 3, 2, goal, 0, 1, 50);
        assert_eq!(line("kill"), "1/3 · 第2关 击倒 0/1 · 50 XP");
        assert_eq!(line("collect"), "1/3 · 第2关 收信 0/1 · 50 XP");
        assert_eq!(line("deliver"), "1/3 · 第2关 交信 0/1 · 50 XP");
        assert_eq!(line("clear"), "1/3 · 第2关 通关 0/1 · 50 XP");
        // 未登记目标与空串：通用短词，英文同理。
        assert_eq!(line("escort"), "1/3 · 第2关 目标 0/1 · 50 XP");
        assert_eq!(line(""), "1/3 · 第2关 目标 0/1 · 50 XP");
        assert_eq!(
            progress(0, 0, 3, 2, "escort", 0, 1, 50),
            "1/3 · Lv.2 Goal 0/1 · 50 XP"
        );
    }

    #[test]
    fn boundary_values_are_clamped_and_zero_target_hides_count() {
        // 当前计数超过目标时截到目标，不露出超出数字。
        assert_eq!(
            progress(1, 0, 3, 2, "kill", 9, 1, 50),
            "1/3 · 第2关 击倒 1/1 · 50 XP"
        );
        // 目标为零：只留关号与目标短词，不显示 0/0。
        assert_eq!(
            progress(1, 0, 3, 2, "kill", 7, 0, 50),
            "1/3 · 第2关 击倒 · 50 XP"
        );
        // 步号随已完成步数递增，最后一步显示 总数/总数 但未完成时仍带目标。
        assert_eq!(
            progress(1, 2, 3, 9, "deliver", 0, 1, 120),
            "3/3 · 第9关 交信 0/1 · 120 XP"
        );
        // 极值：u16 与 usize 顶格不溢出、不崩溃。
        let extreme = progress(
            1,
            usize::MAX - 1,
            usize::MAX,
            u16::MAX,
            "clear",
            u16::MAX,
            u16::MAX,
            u16::MAX,
        );
        assert_eq!(
            extreme,
            format!(
                "{}/{} · 第{}关 通关 {}/{} · {} XP",
                usize::MAX,
                usize::MAX,
                u16::MAX,
                u16::MAX,
                u16::MAX,
                u16::MAX
            )
        );
    }

    #[test]
    fn complete_state_shows_only_done_line() {
        // 满完成：无论目标与计数如何，只显示完成行。
        assert_eq!(
            progress(1, 3, 3, 2, "collect", 0, 1, 200),
            "任务完成 3/3 · 200 XP"
        );
        // 已完成步数超过总数：按总数显示。
        assert_eq!(
            progress(1, 9, 3, 2, "kill", 9, 1, 200),
            "任务完成 3/3 · 200 XP"
        );
        // 总数为零：无剩余步骤，直接完成。
        assert_eq!(
            progress(1, 0, 0, 1, "clear", 0, 0, 0),
            "任务完成 0/0 · 0 XP"
        );
        // 一步链：未完成显示 1/1，完成后切到完成行。
        assert_eq!(
            progress(1, 0, 1, 1, "clear", 0, 1, 5),
            "1/1 · 第1关 通关 0/1 · 5 XP"
        );
        assert_eq!(progress(1, 1, 1, 1, "clear", 1, 1, 5), "任务完成 1/1 · 5 XP");
    }

    #[test]
    fn summary_uses_singular_unit_for_one_step() {
        assert_eq!(summary(0, 1, 0), "Chain 1 step · 0 XP");
        assert_eq!(summary(5, 1, 0), "Cadena 1 paso · 0 XP");
        assert_eq!(summary(6, 1, 0), "Chaîne 1 étape · 0 XP");
        // CJK 单复数同形。
        assert_eq!(summary(1, 1, 0), "任务链 1 步 · 0 XP");
        // 零步与极值。
        assert_eq!(summary(1, 0, u16::MAX), format!("任务链 0 步 · {} XP", u16::MAX));
        assert_eq!(
            summary(0, usize::MAX, 1),
            format!("Chain {} steps · 1 XP", usize::MAX)
        );
    }
}
