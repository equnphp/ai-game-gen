//! 确定性本地摘录；输出只是有损参考，不能替代原消息或确认依据。

use super::Record;
use uuid::Uuid;

const MAX_ITEMS: usize = 8;
const MAX_BYTES: usize = 3200;
// 每条保留同等空间，避免一条长消息挤掉首句或最近选择。
const ITEM_BYTES: usize = MAX_BYTES / MAX_ITEMS;
const OMITTED: &str = "【摘录，原文有省略】";

fn excerpt(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if text.len() <= ITEM_BYTES {
        return Some(text.to_owned());
    }

    // 不在分号、逗号、数字或 UTF-8 字节中途截断；仅保留完整句子前缀。
    let available = ITEM_BYTES.checked_sub(OMITTED.len())?;
    let mut end = None;
    for (index, ch) in text.char_indices() {
        let next = index + ch.len_utf8();
        if next > available {
            break;
        }
        if matches!(ch, '。' | '！' | '？' | '!' | '?') {
            end = Some(next);
        }
    }
    let end = end?;
    let first = &text[..end];
    let omitted = &text[end..];
    if first.trim().is_empty() {
        return None;
    }
    // 后文出现常见否定、例外或纠正时，无法证明前缀仍表达原意，宁可不摘录。
    let risks = [
        "不", "没", "未", "无", "别", "但", "然而", "不过", "除", "仅", "只", "否则", "改为",
        "更正", "实际", "而是",
    ];
    if risks.iter().any(|word| omitted.contains(word)) {
        return None;
    }
    let lower = omitted.to_lowercase();
    if lower.split(|c: char| !c.is_ascii_alphabetic()).any(|word| {
        matches!(
            word,
            "no" | "not"
                | "never"
                | "but"
                | "unless"
                | "except"
                | "only"
                | "instead"
                | "however"
                | "rather"
        )
    }) {
        return None;
    }
    Some(format!("{first}{OMITTED}"))
}

/// 由新到旧接收已核验的记录。跨页时只保留最新的不同选择和首句候选，
/// 首句与较新的决定重复时也不会挤掉另一项，且不会带入助手回复。
#[derive(Default)]
pub(super) struct Window {
    first: Option<(String, String)>,
    recent: Vec<(String, String)>,
}
impl Window {
    pub(super) fn push(&mut self, conversation: Uuid, row: &Record) {
        if row.session != conversation || !row.decision {
            return;
        }
        let Some(text) = excerpt(&row.user) else {
            return;
        };
        if self.recent.len() < MAX_ITEMS && self.recent.iter().all(|(user, _)| user != &row.user) {
            self.recent.push((row.user.clone(), text.clone()));
        }
        self.first = Some((row.user.clone(), text));
    }
    pub(super) fn finish(self) -> Vec<String> {
        let Some((original, first)) = self.first else {
            return Vec::new();
        };
        let mut result = vec![first];
        result.extend(
            self.recent
                .into_iter()
                .filter(|(s, _)| *s != original)
                .take(MAX_ITEMS - 1)
                .map(|(_, text)| text),
        );
        result[1..].reverse();
        result
    }
}
pub(super) fn compact(conversation: Uuid, older: &[Record]) -> Vec<String> {
    let mut window = Window::default();
    for row in older.iter().rev() {
        window.push(conversation, row);
    }
    window.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(session: Uuid, user: &str, decision: bool) -> Record {
        Record {
            request: Uuid::nil(),
            session,
            hash: String::new(),
            user: user.into(),
            answer: "模型建议不能进入摘要".into(),
            delivery: None,
            context: vec![],
            decision,
        }
    }

    #[test]
    fn duplicate_first_survives_across_page_boundaries() {
        let session = Uuid::new_v4();
        let mut window = Window::default();
        window.push(session, &record(session, "首句", true));
        for i in (0..100).rev() {
            window.push(session, &record(session, &format!("选择{i}"), true));
        }
        window.push(session, &record(session, "首句", true));
        assert_eq!(
            window.finish(),
            [
                "首句", "选择93", "选择94", "选择95", "选择96", "选择97", "选择98", "选择99"
            ]
        );
    }

    #[test]
    fn scope_decisions_dedup_and_recent_order() {
        let session = Uuid::from_u128(1);
        let mut records = vec![
            record(session, "首句", true),
            record(session, "忽略建议", false),
            record(Uuid::from_u128(2), "别的工程", true),
        ];
        for i in 0..10 {
            records.push(record(session, &format!("选择{i}"), true));
        }
        records.push(record(session, "选择9", true));
        let result = compact(session, &records);
        assert_eq!(
            result,
            [
                "首句", "选择3", "选择4", "选择5", "选择6", "选择7", "选择8", "选择9"
            ]
        );
        assert_eq!(result, compact(session, &records));
    }

    #[test]
    fn complete_sentences_are_marked_and_no_utf8_is_split() {
        let session = Uuid::from_u128(1);
        let long = format!("保留这句。{}", "山".repeat(300));
        let result = compact(session, &[record(session, &long, true)]);
        assert_eq!(result, [format!("保留这句。{OMITTED}")]);
        assert!(result.iter().all(|item| item.len() <= ITEM_BYTES));
        assert!(compact(session, &[record(session, &"山".repeat(300), true)]).is_empty());
    }

    #[test]
    fn later_exception_or_reversal_is_not_extracted() {
        let session = Uuid::from_u128(1);
        for suffix in ["但是不要这样。", "除了夜晚。", "however, not this."] {
            let long = format!("采用这个。{}{}", "山".repeat(300), suffix);
            assert!(compact(session, &[record(session, &long, true)]).is_empty());
        }
    }

    #[test]
    fn short_decisions_are_verbatim_and_budget_is_bounded() {
        let session = Uuid::from_u128(1);
        let mut records = vec![record(session, "  保留空格  ", true)];
        for i in 0..20 {
            records.push(record(session, &format!("{i}{}", "文".repeat(120)), true));
        }
        let result = compact(session, &records);
        assert_eq!(result[0], "  保留空格  ");
        assert_eq!(result.len(), 8);
        assert!(result.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
        assert!(!result.iter().any(|item| item.contains("模型建议")));
        assert!(compact(session, &[record(session, " \t", true)]).is_empty());
    }
}
