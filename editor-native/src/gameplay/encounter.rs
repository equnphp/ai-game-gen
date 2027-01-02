//! 作者关末的对话与出口约束；实际显示仍由故事出口的已达成事实控制。
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};
use std::{fmt, marker::PhantomData};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Encounter {
    pub chapter: u16,
    pub speaker: String,
    pub line: String,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub label: String,
    pub to: u16,
    // 旧的单出口继续沿用原始字节。双结局的文本只在玩家选定后展示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epilogue: Option<String>,
}

// serde 的派生结构体默认也接受位置数组；此入口要求真正的对象。
pub(super) fn object<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct MapOnly<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for MapOnly<T> {
        type Value = T;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("对象")
        }
        fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(MapAccessDeserializer::new(map))
        }
    }
    deserializer.deserialize_map(MapOnly(PhantomData))
}

impl<'de> Deserialize<'de> for Encounter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            chapter: u16,
            speaker: String,
            line: String,
            choices: Vec<Choice>,
        }
        let row: Fields = object(deserializer)?;
        Ok(Self {
            chapter: row.chapter,
            speaker: row.speaker,
            line: row.line,
            choices: row.choices,
        })
    }
}

fn ending_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

impl<'de> Deserialize<'de> for Choice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            label: String,
            to: u16,
            #[serde(default, deserialize_with = "ending_text")]
            epilogue: Option<String>,
        }
        let row: Fields = object(deserializer)?;
        Ok(Self {
            label: row.label,
            to: row.to,
            epilogue: row.epilogue,
        })
    }
}

// 禁用方向控制、零宽格式、不可见标签与变体选择符，避免名字和选项被视觉伪装。
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
        0x00ad | 0x034f | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f |
        0x0890..=0x0891 | 0x08e2 | 0x115f..=0x1160 | 0x17b4..=0x17b5 |
        0x180b..=0x180f | 0x200b..=0x200f | 0x2028..=0x202e |
        0x2060..=0x206f | 0x2800 | 0x3164 | 0xfe00..=0xfe0f | 0xfeff |
        0xffa0 | 0xfff9..=0xfffb | 0x110bd | 0x110cd | 0x13430..=0x1343f |
        0x1bca0..=0x1bca3 | 0x1d173..=0x1d17a | 0xe0001 |
        0xe0020..=0xe007f | 0xe0100..=0xe01ef)
}

pub(super) fn text(s: &str, max: usize) -> bool {
    s.trim() == s
        && (1..=max).contains(&s.chars().count())
        && !s.chars().any(|c| hidden(c) || matches!(c, '"' | '\\' | '@'))
        // 保留分隔符不得进入作者可见文本，避免改变请求及回执的边界。
        && !["://", "。当前设置为", "。试玩基线 v"].iter().any(|v| s.contains(v))
}

/// 关号按作者关从 1 开始；steps 也必须仍是作者关号，不能提前换成运行幕号。
pub(super) fn validate(rows: &[Encounter], chapters: usize, steps: &[super::chain::Step]) -> bool {
    let Ok(last) = u16::try_from(chapters) else {
        return false;
    };
    if last == 0 || !(1..=8).contains(&rows.len()) {
        return false;
    }
    let mut previous = 0;
    for row in rows {
        if row.chapter <= previous
            || row.chapter > last
            || !text(&row.speaker, 8)
            || !text(&row.line, 40)
            || !(1..=2).contains(&row.choices.len())
            || row.choices.iter().any(|c| !text(&c.label, 8))
        {
            return false;
        }
        previous = row.chapter;
        let next = if row.chapter == last {
            0
        } else {
            row.chapter + 1
        };
        if row.choices[0].to != next {
            return false;
        }
        if row.choices.iter().any(|c| c.epilogue.is_some()) {
            let [first, second] = row.choices.as_slice() else { return false };
            // 双结局不能提前跳过必修关，两个答案都必须带有不同且可见的尾声。
            if row.chapter != last || second.to != 0 || first.label == second.label
                || first.epilogue == second.epilogue
                || !row.choices.iter().all(|c| c.epilogue.as_deref().is_some_and(|s| text(s, 64)))
            {
                return false;
            }
            continue;
        }
        if let Some(choice) = row.choices.get(1) {
            if choice.label == row.choices[0].label
                || choice.to == 0
                || choice.to > last
                || u32::from(choice.to) <= u32::from(row.chapter) + 1
                || steps
                    .iter()
                    .any(|step| step.chapter > row.chapter && step.chapter < choice.to)
            {
                return false;
            }
        }
    }
    true
}

impl super::Session {
    pub(crate) fn ending(&self) -> Option<(&str, &str)> {
        let (super::Rules::Story(r), super::Frame::Story(s)) = (&self.game.rules, self.frame()) else {
            return None;
        };
        if !s.complete { return None; }
        let answer = *s.answers.get(&s.scene)?;
        let selected = r.encounter(s.scene)?.choices.get(usize::from(answer))?;
        Some((&selected.label, selected.epilogue.as_deref()?))
    }
}

#[cfg(test)]
mod tests {
    use super::super::chain::{Goal, Step};
    use super::*;

    fn row(chapter: u16, to: u16) -> Encounter {
        Encounter {
            chapter,
            speaker: "林舟".into(),
            line: "要绕道取信吗？".into(),
            choices: vec![Choice {
                label: "继续".into(),
                to,
                epilogue: None,
            }],
        }
    }

    #[test]
    fn forward_choices_respect_author_chapters_and_required_steps() {
        let mut first = row(1, 2);
        first.choices.push(Choice {
            label: "直达".into(),
            to: 3,
            epilogue: None,
        });
        assert!(validate(&[first.clone(), row(3, 0)], 3, &[]));
        let step = |chapter| Step {
            chapter,
            goal: Goal::Kill,
            count: 1,
            xp: 1,
        };
        assert!(!validate(&[first.clone()], 3, &[step(2)]));
        assert!(validate(&[first.clone()], 3, &[step(1), step(3)]));
        first.choices[1].to = 0;
        assert!(!validate(&[first.clone()], 3, &[]));
        first.choices[1].to = 2;
        assert!(!validate(&[first.clone()], 3, &[]));
        first.choices[1].to = 4;
        assert!(!validate(&[first], 3, &[]));
    }

    #[test]
    fn rows_and_choices_are_ordered_bounded_and_unambiguous() {
        assert!(!validate(&[], 2, &[]));
        assert!(!validate(&[row(1, 2), row(1, 2)], 2, &[]));
        assert!(!validate(&[row(2, 0), row(1, 2)], 2, &[]));
        assert!(!validate(&[row(0, 1)], 2, &[]));
        assert!(!validate(&[row(1, 0)], 2, &[]));
        assert!(!validate(&[row(2, 3)], 2, &[]));
        let mut duplicate = row(1, 2);
        duplicate.choices.push(Choice {
            label: "继续".into(),
            to: 3,
            epilogue: None,
        });
        assert!(!validate(&[duplicate], 3, &[]));
        let mut no_choices = row(1, 2);
        no_choices.choices.clear();
        assert!(!validate(&[no_choices], 2, &[]));
        let mut last = row(2, 0);
        last.choices.push(Choice {
            label: "继续".into(),
            to: 2,
            epilogue: None,
        });
        assert!(!validate(&[last], 2, &[]));
        assert!(!validate(
            &(1..=9).map(|i| row(i, i + 1)).collect::<Vec<_>>(),
            10,
            &[]
        ));
    }

    #[test]
    fn rejects_hidden_text_and_invalid_lengths() {
        let mut value = row(1, 2);
        for invalid in [
            "",
            " 林",
            "林 ",
            "林\n舟",
            "林\u{202e}舟",
            "林\u{200b}舟",
            "林\u{fe0f}舟",
            "一二三四五六七八九",
        ] {
            value.speaker = invalid.into();
            assert!(!validate(&[value.clone()], 2, &[]));
        }
        value = row(1, 2);
        value.line = "字".repeat(41);
        assert!(!validate(&[value.clone()], 2, &[]));
        for invalid in [
            "引号\"",
            "反斜线\\",
            "名字@",
            "https://x",
            "。当前设置为",
            "。试玩基线 v",
        ] {
            value = row(1, 2);
            value.line = invalid.into();
            assert!(!validate(&[value], 2, &[]));
        }
        value = row(1, 2);
        value.choices[0].label = "字".repeat(9);
        assert!(!validate(&[value], 2, &[]));
    }

    #[test]
    fn serde_requires_closed_objects_not_position_arrays() {
        let good =
            r#"{"chapter":1,"speaker":"林舟","line":"走吗？","choices":[{"label":"继续","to":2}]}"#;
        let row: Encounter = serde_json::from_str(good).unwrap();
        assert!(validate(&[row.clone()], 2, &[]));
        assert_eq!(
            serde_json::from_str::<Encounter>(&serde_json::to_string(&row).unwrap()).unwrap(),
            row
        );
        for bad in [
            r#"[1,"林舟","走吗？",[{"label":"继续","to":2}]]"#,
            r#"{"chapter":1,"speaker":"林舟","line":"走吗？","choices":[["继续",2]]}"#,
            r#"{"chapter":1,"chapter":1,"speaker":"林舟","line":"走吗？","choices":[{"label":"继续","to":2}]}"#,
            r#"{"chapter":1,"speaker":"林舟","line":"走吗？","choices":[{"label":"继续","to":2,"extra":1}]}"#,
            r#"{"chapter":1,"speaker":"林舟","line":"走吗？","choices":[{"label":"继续","to":2}],"extra":1}"#,
        ] {
            assert!(serde_json::from_str::<Encounter>(bad).is_err());
        }
    }
}
