//! 跨关支线任务的一行状态短句，面向手机窄屏。语言顺序与 control_copy 一致，索引越界时退回英文。
//! 只拼接调用方给的计数，不判断任务是否达成或可领取；目标为零的项不显示，实际计数截到目标。

#[derive(Clone, Copy)]
struct Words {
    kill: &'static str,
    letter: &'static str,
    reward: &'static str,
    claimed: &'static str,
}

// 依次为英、简中、繁中、日、韩、西、法。每格都是完整短词，各语言不再二次拼接语法。
const WORDS: [Words; 7] = [
    Words {
        kill: "KO",
        letter: "Letters",
        reward: "Reward",
        claimed: "Claimed",
    },
    Words {
        kill: "击倒",
        letter: "信件",
        reward: "奖励",
        claimed: "已领取",
    },
    Words {
        kill: "擊倒",
        letter: "信件",
        reward: "獎勵",
        claimed: "已領取",
    },
    Words {
        kill: "撃破",
        letter: "手紙",
        reward: "報酬",
        claimed: "受取済み",
    },
    Words {
        kill: "처치",
        letter: "편지",
        reward: "보상",
        claimed: "수령함",
    },
    Words {
        kill: "KO",
        letter: "Cartas",
        reward: "Premio",
        claimed: "Reclamado",
    },
    Words {
        kill: "KO",
        letter: "Lettres",
        reward: "Récompense",
        claimed: "Reçu",
    },
];

pub(crate) fn progress(
    locale: usize,
    kills: u16,
    kill_goal: u16,
    letters: u16,
    letter_goal: u16,
    xp: u16,
    paid: bool,
) -> String {
    let w = WORDS.get(locale).copied().unwrap_or(WORDS[0]);
    // 已领取后只显示领取行，不再显示进度，避免玩家误以为还能继续累计。
    if paid {
        return format!("{} +{} XP", w.claimed, xp);
    }
    let mut parts = Vec::with_capacity(3);
    // 目标为零表示任务不含该项，整项隐藏；实际计数超过目标时截到目标，不露出超出数字。
    if kill_goal > 0 {
        parts.push(format!("{} {}/{}", w.kill, kills.min(kill_goal), kill_goal));
    }
    if letter_goal > 0 {
        parts.push(format!(
            "{} {}/{}",
            w.letter,
            letters.min(letter_goal),
            letter_goal
        ));
    }
    parts.push(format!("{} {} XP", w.reward, xp));
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_without_goal_are_hidden() {
        // 击倒缺目标：只剩信件和待奖。
        assert_eq!(
            progress(1, 9, 0, 1, 3, 100, false),
            "信件 1/3 · 奖励 100 XP"
        );
        // 信件缺目标：只剩击倒和待奖。
        assert_eq!(
            progress(1, 1, 2, 9, 0, 100, false),
            "击倒 1/2 · 奖励 100 XP"
        );
        // 两项都缺目标：只剩待奖，不留下空分隔符。
        assert_eq!(progress(1, 9, 0, 9, 0, 100, false), "奖励 100 XP");
    }

    #[test]
    fn actual_values_are_clamped_to_goal() {
        let full = progress(1, 7, 2, 50, 3, 100, false);
        assert_eq!(full, "击倒 2/2 · 信件 3/3 · 奖励 100 XP");
        let extreme = progress(0, u16::MAX, 1, u16::MAX, 1, 100, false);
        assert_eq!(extreme, "KO 1/1 · Letters 1/1 · Reward 100 XP");
    }

    #[test]
    fn seven_locales_and_out_of_range_falls_back_to_english() {
        let pending = [
            "KO 1/2 · Letters 1/3 · Reward 100 XP",
            "击倒 1/2 · 信件 1/3 · 奖励 100 XP",
            "擊倒 1/2 · 信件 1/3 · 獎勵 100 XP",
            "撃破 1/2 · 手紙 1/3 · 報酬 100 XP",
            "처치 1/2 · 편지 1/3 · 보상 100 XP",
            "KO 1/2 · Cartas 1/3 · Premio 100 XP",
            "KO 1/2 · Lettres 1/3 · Récompense 100 XP",
        ];
        let claimed = [
            "Claimed +100 XP",
            "已领取 +100 XP",
            "已領取 +100 XP",
            "受取済み +100 XP",
            "수령함 +100 XP",
            "Reclamado +100 XP",
            "Reçu +100 XP",
        ];
        for locale in 0..7 {
            assert_eq!(progress(locale, 1, 2, 1, 3, 100, false), pending[locale]);
            assert_eq!(progress(locale, 1, 2, 1, 3, 100, true), claimed[locale]);
        }
        // 七种语言两两不同，防止某列误抄成另一列。
        for list in [&pending, &claimed] {
            for (i, a) in list.iter().enumerate() {
                for b in &list[i + 1..] {
                    assert_ne!(a, b);
                }
            }
        }
        // 越界一律英语。
        for locale in [7, usize::MAX] {
            assert_eq!(progress(locale, 1, 2, 1, 3, 100, false), pending[0]);
            assert_eq!(progress(locale, 1, 2, 1, 3, 100, true), claimed[0]);
        }
    }

    #[test]
    fn paid_shows_only_claimed_line() {
        // 已领取：无论是否还有目标、计数多少，都只显示领取行。
        assert_eq!(progress(1, 2, 2, 3, 3, 100, true), "已领取 +100 XP");
        assert_eq!(progress(1, 0, 0, 0, 0, 100, true), "已领取 +100 XP");
        // 未领取时即使全部达标，仍显示进度和待奖，由调用方决定何时领取。
        assert_eq!(
            progress(1, 2, 2, 3, 3, 100, false),
            "击倒 2/2 · 信件 3/3 · 奖励 100 XP"
        );
    }
}
