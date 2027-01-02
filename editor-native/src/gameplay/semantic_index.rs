//! 玩家自述的通用事件检索：字符 ngram、少量同义概念与整数逆文档频率的纯文本排序；文本只是数据，不用模型或网络。
const MAX_CHARS: usize = 120;
const MAX_DOCS: usize = 96;
// 常见疑问与虚词：中文按最长匹配丢弃，英文整词丢弃，避免“还记得/我/之前/什么”把所有自述拉成相关。
const NOISE: &[&str] = &[
    "记得", "东西", "地方", "事情", "一样", "请问", "告诉", "现在", "多少", "物品", "物件", "何处",
    "曾经", "当时", "之前", "上次", "名字", "姓名",
];
const NOISE_CHARS: &str = "的了着过得地是不没在有和与跟就都也还更最又再才被把给让使会能可要我你您他她它咱这那哪谁什怎为何么呢吗啊呀吧啦哦哈嘛之乎者或及并且其等对从到向往个些位条只件种次回块双一二三四五六七八九十几上下中后前左右内外边里时候来说讲看做拿用走跑站坐放开关变成以于而所已";
const NOISE_EN: &[&str] = &[
    "the",
    "you",
    "your",
    "yours",
    "she",
    "her",
    "hers",
    "his",
    "him",
    "its",
    "our",
    "mine",
    "their",
    "this",
    "that",
    "these",
    "those",
    "there",
    "here",
    "what",
    "who",
    "whom",
    "whose",
    "which",
    "when",
    "where",
    "why",
    "how",
    "are",
    "was",
    "were",
    "been",
    "being",
    "does",
    "did",
    "has",
    "have",
    "had",
    "will",
    "would",
    "can",
    "could",
    "should",
    "shall",
    "may",
    "might",
    "must",
    "not",
    "yes",
    "and",
    "but",
    "for",
    "from",
    "into",
    "with",
    "about",
    "out",
    "off",
    "over",
    "under",
    "down",
    "all",
    "any",
    "one",
    "two",
    "six",
    "ten",
    "again",
    "just",
    "now",
    "then",
    "than",
    "them",
    "they",
    "need",
    "want",
    "say",
    "said",
    "tell",
    "told",
    "went",
    "know",
    "knew",
    "think",
    "thing",
    "something",
    "anything",
    "stuff",
    "place",
    "somewhere",
    "time",
    "please",
    "remember",
    "item",
    "name",
    "object",
    "previously",
];
// 同义概念组：中文最长匹配，英文去后缀后查表；只收事件动词与伴随关系，不含人名或整句。
const CONCEPTS: &[&[&str]] = &[
    &[
        "丢",
        "弄丢",
        "丢失",
        "遗失",
        "遗落",
        "失去",
        "不见",
        "找不到",
        "los",
        "lost",
        "misplac",
        "miss",
    ],
    &[
        "找", "找到", "找回", "寻回", "寻获", "捡回", "捡到", "发现", "find", "found", "search",
        "recover", "retriev",
    ],
    &[
        "修", "修好", "修复", "修理", "修补", "修缮", "维修", "fix", "repair", "mend", "restor",
    ],
    &[
        "一起", "一同", "陪着", "陪伴", "陪同", "和谁", "跟谁", "同谁", "与谁", "together",
    ],
    &[
        "遇到",
        "遇见",
        "相遇",
        "碰到",
        "碰见",
        "见过",
        "见面",
        "meet",
        "met",
        "encount",
        "encounter",
    ],
    &[
        "送", "送给", "赠送", "送出", "赠予", "给了", "交给", "giv", "gav", "given", "gift",
    ],
    &["收到", "拿到", "获赠", "收下", "get", "got", "receiv"],
    &["买", "购买", "buy", "bought", "purchas"],
    &["吃", "品尝", "eat", "ate"],
    &["喝", "drink", "drank"],
    &["玩", "游戏", "play"],
    &[
        "喜欢", "喜爱", "爱吃", "爱喝", "偏爱", "lik", "lov", "enjoy",
    ],
    &["讨厌", "不喜欢", "不爱", "hat", "dislik"],
    &[
        "建造", "建好", "盖好", "造好", "造了", "搭好", "搭了", "build", "built", "mak",
    ],
    &["坏了", "弄坏", "摔坏", "打碎", "碎了", "break", "brok"],
    &[
        "看见", "看到", "见到", "看过", "see", "seen", "saw", "watch",
    ],
    &[
        "帮", "帮忙", "帮助", "帮过", "援助", "协助", "救助", "help", "assist", "aid",
    ],
    &[
        "害怕",
        "害怕过",
        "怕",
        "恐惧",
        "畏惧",
        "惧怕",
        "恐怕",
        "afraid",
        "fear",
        "scar",
        "frighten",
    ],
    &["答应", "承诺", "约定", "保证", "promis", "agre"],
    &[
        "完成",
        "做完",
        "做好",
        "做好了",
        "finish",
        "done",
        "complet",
    ],
];

// 同一物品可能先遗失再找回，也可能一送一收。对方向明确的事件保留动作键，
// 避免物品多个重叠 ngram 的总分盖过反义动作。“和谁”等伴随词单独不作动作约束。
fn concept(id: usize) -> String {
    let directed = matches!(
        CONCEPTS[id][0],
        "丢" | "找" | "修" | "遇到" | "送" | "收到" | "买" | "建造" | "坏了" | "答应" | "完成"
    );
    if directed {
        format!("#event{id}")
    } else {
        format!("#{id}")
    }
}

// 只处理紧邻动作的明确否定；一般疑问“有没有”保留两种结果，不推断回答。
fn negated(text: &str, action: usize) -> bool {
    let lower = text.to_lowercase();
    CONCEPTS[action].iter().any(|word| {
        ["没有", "没", "未曾", "从未", "不曾", "未", "did not ", "never ", "not "]
            .iter().any(|prefix| lower.contains(&format!("{prefix}{word}")))
    })
}

// 只有明确的全称否认才用于遮住更早的相同事件；复句中的转折不猜测含义。
fn categorical_denial(text: &str, action: usize) -> bool {
    let lower: String = text.chars().take(MAX_CHARS).flat_map(char::to_lowercase).collect();
    if ["，", ",", "；", ";", "但是", "不过", "然而", "后来", "而是", "除非", " but "]
        .iter().any(|separator| lower.contains(separator))
    {
        return false;
    }
    CONCEPTS[action].iter().any(|word| {
        ["从来没有", "从来没", "从未曾", "从未", "从没", "从不曾", "不曾", "never "]
            .iter().any(|prefix| lower.contains(&format!("{prefix}{word}")))
    })
}

// 近期对话也可能复述旧事件，明确否认时应与长期索引一起截断旧上下文。
pub(super) fn categorical_boundary(text: &str) -> bool {
    (0..CONCEPTS.len()).any(|id| concept(id).starts_with("#event") && categorical_denial(text, id))
}

fn same_polarity(key: &str, query: &str, document: &str) -> bool {
    let Some(id) = key.strip_prefix("#event").and_then(|v| v.parse::<usize>().ok()) else {
        return false;
    };
    if id >= CONCEPTS.len() { return false; }
    query.contains("有没有") || negated(query, id) == negated(document, id)
}

/// 返回相关文档下标：相关度降序，同分新近在前。只接受覆盖查询有效权重一半以上的文档，
/// 纯疑问或仅单字泛词重合不算命中；每条文本最多处理 120 字、最多取最新 96 条，时间内存有界且逐位确定。
pub(crate) fn ranked(query: &str, documents: &[&str], limit: usize) -> Vec<usize> {
    scored(query, documents, limit)
        .into_iter()
        .map(|(_, id)| id)
        .collect()
}

/// 排序分只在本次已获准语料内可比较，既不是置信概率，也不授予新的访问范围。
pub(crate) fn scored(query: &str, documents: &[&str], limit: usize) -> Vec<(usize, usize)> {
    focused_scores(query, documents, limit).1
}

// 事实和经历共用这一次分词。即使经历列表为空，也须保留问事件的意图，防止回退到住处。
pub(super) fn focused_scores(
    query: &str,
    documents: &[&str],
    limit: usize,
) -> (bool, Vec<(usize, usize)>) {
    let skip = documents.len().saturating_sub(MAX_DOCS);
    let q = terms(query);
    let action = |j: usize| q[j].0.starts_with("#event");
    let directed = (0..q.len()).any(action);
    if limit == 0 || q.is_empty() || documents.is_empty() {
        return (directed, Vec::new());
    }
    let specificity = q
        .iter()
        .filter(|(w, _)| !w.starts_with('#'))
        .map(|(_, n)| *n)
        .max()
        .unwrap_or(0);
    // 优先完整的三字短词，不能仅凭“钥匙”把铜钥匙和银钥匙混在一起。
    let topic = |j: usize| q[j].1 >= 2 && q[j].1 == specificity && !q[j].0.starts_with('#');
    let concrete = directed && (0..q.len()).any(topic);
    let topics: Vec<usize> = (0..q.len()).filter(|&j| topic(j)).collect();
    let mut df = vec![0usize; q.len()];
    // 第一遍只留下每条文档命中的查询词下标并统计文档频率；文档词条用后即弃。
    let hits: Vec<Vec<usize>> = documents[skip..]
        .iter()
        .map(|d| {
            let t = terms(d);
            q.iter()
                .enumerate()
                .filter(|(_, k)| t.binary_search_by(|(s, _)| s.cmp(&k.0)).is_ok())
                .map(|(j, _)| {
                    df[j] += 1;
                    j
                })
                .collect()
        })
        .collect();
    // 逆文档频率取整数：出现在越少文档里的词越重，不依赖浮点库以保持跨平台一致。
    let weight = |df: usize| 8 * (hits.len() + 1) / (df + 1);
    let total: usize = (0..q.len())
        .filter(|&j| df[j] > 0)
        .map(|j| q[j].1 as usize * weight(df[j]))
        .sum();
    let mut ranked: Vec<(usize, usize)> = hits
        .iter()
        .enumerate()
        .filter_map(|(i, h)| {
            // 限定动作与具体对象时，两者必须在同一条自述出现。若唯一的对应证据
            // 已被撤回，不用同地的另一件事或同一物品的相反动作补位。
            if directed && !h.iter().copied().any(|j| action(j)
                && same_polarity(&q[j].0, query, documents[i + skip]))
                || concrete && !h.iter().copied().any(topic)
            {
                return None;
            }
            // 只在动作和全部高特异对象词均一致时，令后来的明确否认遮住旧肯定；
            // 语料仍限于当前居民，无法确定对象或时序时不推导其他事实。
            if concrete && specificity >= 3 && h.iter().copied().filter(|&j| action(j)).any(|j| {
                let Some(id) = q[j].0.strip_prefix("#event").and_then(|v| v.parse::<usize>().ok()) else {
                    return false;
                };
                !negated(documents[i + skip], id) && hits.iter().enumerate().skip(i + 1).any(|(later, other)| {
                    other.contains(&j)
                        && topics.iter().all(|t| h.contains(t) && other.contains(t))
                        && categorical_denial(documents[later + skip], id)
                })
            }) {
                return None;
            }
            let got: usize = h.iter().map(|&j| q[j].1 as usize * weight(df[j])).sum();
            // 匹配权重在查询中使用实际出现过的词。不能凭一个共同的汉字泄露无关旧话题。
            let strong = h.iter().any(|&j| q[j].1 >= 2);
            (strong && got * 2 >= total).then_some((got, i + skip))
        })
        .collect();
    ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    (directed, ranked.into_iter().take(limit).collect())
}

/// 切出排序去重后的 (词, 基础权重)：汉字单字 1、双字 2、三字 3，概念与英文词干 3。
fn terms(text: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let (mut buf, mut han) = (String::new(), false);
    for c in text
        .chars()
        .take(MAX_CHARS)
        .flat_map(char::to_lowercase)
        .chain([' '])
    {
        let h = c.is_alphanumeric() && is_han(c);
        if c.is_alphanumeric() && (buf.is_empty() || h == han) {
            buf.push(c);
            han = h;
            continue;
        }
        if han {
            han_terms(&mut out, &buf)
        } else {
            word(&mut out, &buf)
        }
        buf.clear();
        if c.is_alphanumeric() {
            buf.push(c);
            han = h
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn word(out: &mut Vec<(String, u32)>, w: &str) {
    let s = stem(w);
    if NOISE_EN.contains(&w) || NOISE_EN.contains(&s) {
        return;
    }
    if let Some(id) = CONCEPTS.iter().position(|g| g.contains(&s)) {
        out.push((concept(id), 3))
    } else if s.chars().count() >= 3 {
        out.push((s.to_owned(), 3))
    }
}

fn han_terms(out: &mut Vec<(String, u32)>, run: &str) {
    let (mut raw, mut rest) = (String::new(), run);
    while !rest.is_empty() {
        let Some(c) = rest.chars().next() else { break };
        match lookup(rest) {
            // 命中噪声只作分隔；命中概念则把之前的剩余片段切成 ngram，再记一个概念词。
            Some((n, id)) => {
                ngrams(out, &std::mem::take(&mut raw));
                if let Some(id) = id {
                    out.push((concept(usize::from(id)), 3));
                }
                rest = &rest[n..];
            }
            None => {
                raw.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    ngrams(out, &raw);
}

fn ngrams(out: &mut Vec<(String, u32)>, seg: &str) {
    let cs: Vec<char> = seg.chars().collect();
    for n in 1..=3 {
        for w in cs.windows(n) {
            out.push((w.iter().collect(), n as u32));
        }
    }
}

/// 轻量英文词干：去 ing/ed/es/s 与词尾 e；切片只落在 ASCII 后缀边界，不会 panic。
fn stem(w: &str) -> &str {
    let w = ["ing", "ed", "es"]
        .into_iter()
        .find(|s| w.len() > s.len() + 2 && w.ends_with(s))
        .map_or(w, |s| &w[..w.len() - s.len()]);
    let w = if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
        &w[..w.len() - 1]
    } else {
        w
    };
    if w.len() > 3 && w.ends_with('e') {
        &w[..w.len() - 1]
    } else {
        w
    }
}

/// 当前位置最长的噪声或概念表面，返回 (字节长度, 概念组)；仅按前缀比较，无哈希无随机。
fn lookup(text: &str) -> Option<(usize, Option<u16>)> {
    let mut best = None;
    for s in NOISE {
        if text.starts_with(s) {
            keep(&mut best, s.len(), None);
        }
    }
    if let Some(c) = text.chars().next()
        && NOISE_CHARS.contains(c)
    {
        keep(&mut best, c.len_utf8(), None);
    }
    for (id, g) in CONCEPTS.iter().enumerate() {
        for &s in *g {
            if text.starts_with(s) {
                keep(&mut best, s.len(), Some(id as u16));
            }
        }
    }
    best
}

fn keep(best: &mut Option<(usize, Option<u16>)>, n: usize, id: Option<u16>) {
    if best.is_none_or(|(m, _)| n > m) {
        *best = Some((n, id));
    }
}

fn is_han(c: char) -> bool {
    matches!(u32::from(c), 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF)
}

#[cfg(test)]
mod event_tests {
    use super::*;

    #[test]
    fn later_explicit_denial_hides_only_matching_earlier_event() {
        let docs = [
            "我在河湾丢失了铜钥匙",
            "我在山脚丢失了银钥匙",
            "我从来没有丢失过铜钥匙",
            "我在船上找回了铜钥匙",
        ];
        assert!(ranked("我在哪里遗失铜钥匙", &docs, 4).is_empty());
        assert_eq!(ranked("我在哪里遗失银钥匙", &docs, 4), vec![1]);
        assert_eq!(ranked("我没有丢失铜钥匙", &docs, 4), vec![2]);
        assert_eq!(ranked("我在哪里找回铜钥匙", &docs, 4), vec![3]);
        let newer_positive = [docs[2], docs[0]];
        assert_eq!(ranked("我在哪里遗失铜钥匙", &newer_positive, 2), vec![1]);
        // 不把含转折的复句误判成简单的全称否认。
        assert!(!categorical_boundary("我从未丢失铜钥匙，但是后来丢了"));
    }

    #[test]
    fn explicit_negation_never_turns_into_the_opposite_event() {
        let docs = ["我在河湾丢失了铜钥匙", "我没有丢失铜钥匙", "我在船上找回了铜钥匙"];
        let positive = ranked("我在哪里遗失了铜钥匙", &docs, 3);
        assert_eq!(positive, vec![0]);
        let negative = ranked("我没有丢失铜钥匙", &docs, 3);
        assert_eq!(negative, vec![1]);
        assert!(ranked("我没有遗失铜钥匙", &docs[..1], 3).is_empty());
        assert!(ranked("我在哪里遗失铜钥匙", &docs[1..2], 3).is_empty());
        let unknown = ranked("我有没有丢失铜钥匙", &docs, 3);
        assert!(unknown.contains(&0) && unknown.contains(&1));
    }

    #[test]
    fn a_common_noun_or_the_same_action_alone_cannot_replace_a_lost_event() {
        let docs = [
            "我在河湾弄丢了铜钥匙",
            "我在船上遗落了银钥匙",
            "我在山脚寻回了铜钥匙",
            "我给阿叶送出铜钥匙",
        ];
        assert_eq!(ranked("我在哪里遗失了铜钥匙？", &docs, 3), vec![0]);
        assert_eq!(ranked("我在哪里找回铜钥匙？", &docs, 3), vec![2]);
        assert!(ranked("我在哪里遗失铜钥匙？", &docs[1..], 3).is_empty());
        assert!(ranked("我在哪里维修过铜钥匙？", &docs, 3).is_empty());
        assert_eq!(ranked("我上次遗失了什么？", &docs, 1), vec![1]);
    }

    #[test]
    fn multilingual_event_direction_and_ties_use_only_the_authorized_rows() {
        let docs = [
            "I gave a compass to Lily",
            "I received a compass",
            "I gifted a compass to Lee",
        ];
        assert_eq!(ranked("我把 compass 赠送给谁了？", &docs, 3), vec![2, 0]);
        assert_eq!(ranked("When did I receive my compass?", &docs, 3), vec![1]);
        assert!(ranked("When did I lose my compass?", &docs, 3).is_empty());
        let docs = [
            "I lost my scarf on Tuesday",
            "I recovered my scarf on Friday",
        ];
        assert_eq!(ranked("Where did I misplace the scarf?", &docs, 2), vec![0]);
        assert_eq!(ranked("Where did I find my scarf?", &docs, 2), vec![1]);
    }
}
