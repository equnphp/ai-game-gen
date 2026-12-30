//! 作者关起点向导的数据约束；关卡类型由调用方校验。
use super::encounter::{object, text};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Command {
    Open,
    Ask(u8),
    Leave,
    Accept,
    Decline,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Guide {
    pub chapter: u16,
    pub speaker: String,
    pub greeting: String,
    pub topics: Vec<Topic>,
    // 不开启居民生活时保留向导原有的序列化形式与回放身份。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub life: Option<super::resident::Life>,
    // 旧主向导仍占第零班，附加居民与主向导一起保存在同一关卡节点。
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "write_shifts")]
    pub shifts: Vec<Guide>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Topic {
    pub label: String,
    pub reply: String,
}

pub(crate) const REGION_COUNT: u16 = 32;
pub(crate) const MAX_SHIFTS: usize = 8;
pub(crate) const MAX_CAST: usize = 64;

impl Guide {
    /// 主向导沿用原幕号，换班居民用高位分隔身份，不把居民编号作为场景下标。
    pub(crate) fn home(&self) -> u16 {
        (self.chapter - 1) % REGION_COUNT
    }
    pub(crate) fn members(&self) -> impl Iterator<Item = &Guide> {
        std::iter::once(self).chain(self.shifts.iter())
    }
    pub(crate) fn rebind(&mut self, chapter: u16) {
        self.chapter = chapter;
        for (slot, person) in self.shifts.iter_mut().enumerate() {
            person.chapter = chapter + (slot as u16 + 1) * REGION_COUNT;
        }
    }
}

// 名单中禁止嵌套和自行指定身份。对话与存档共用这份闭合的单人契约。
pub(crate) struct Shift {
    pub speaker: String,
    pub greeting: String,
    pub topics: Vec<Topic>,
    pub life: super::resident::Life,
}
impl<'de> Deserialize<'de> for Shift {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            speaker: String,
            greeting: String,
            topics: Vec<Topic>,
            life: super::resident::Life,
        }
        let row: Fields = object(d)?;
        if row.life.residents != 1 {
            return Err(serde::de::Error::custom("换班居民不能自行增减本区人口"));
        }
        Ok(Self {
            speaker: row.speaker,
            greeting: row.greeting,
            topics: row.topics,
            life: row.life,
        })
    }
}

impl Shift {
    pub(crate) fn into_guide(self) -> Guide {
        Guide {
            chapter: 0,
            speaker: self.speaker,
            greeting: self.greeting,
            topics: self.topics,
            life: Some(self.life),
            shifts: Vec::new(),
        }
    }
}

fn write_shifts<S: serde::Serializer>(rows: &[Guide], s: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Entry<'a> {
        speaker: &'a str,
        greeting: &'a str,
        topics: &'a [Topic],
        life: &'a Option<super::resident::Life>,
    }
    s.collect_seq(rows.iter().map(|row| Entry {
        speaker: &row.speaker,
        greeting: &row.greeting,
        topics: &row.topics,
        life: &row.life,
    }))
}

// 必须是闭合对象，不能通过位置数组、重复键或未知字段改变含义。
fn life<'de, D: Deserializer<'de>>(d: D) -> Result<Option<super::resident::Life>, D::Error> {
    super::resident::Life::deserialize(d).map(Some)
}
// 旧命令只能省略名单，显式空表也不能夹带进主向导回执充当删除指令。
fn supplied_shifts<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Shift>, D::Error> {
    let shifts = Vec::<Shift>::deserialize(d)?;
    if shifts.is_empty() || shifts.len() >= MAX_SHIFTS {
        return Err(serde::de::Error::custom("换班居民需为 1 至 7 人"));
    }
    Ok(shifts)
}
impl<'de> Deserialize<'de> for Guide {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            chapter: u16,
            speaker: String,
            greeting: String,
            topics: Vec<Topic>,
            #[serde(default, deserialize_with = "life")]
            life: Option<super::resident::Life>,
            #[serde(default, deserialize_with = "supplied_shifts")]
            shifts: Vec<Shift>,
        }
        let row: Fields = object(deserializer)?;
        if !(1..=REGION_COUNT).contains(&row.chapter) {
            return Err(serde::de::Error::custom("居民关号无效"));
        }
        let mut result = Self {
            chapter: row.chapter,
            speaker: row.speaker,
            greeting: row.greeting,
            topics: row.topics,
            life: row.life,
            shifts: row.shifts.into_iter().map(Shift::into_guide).collect(),
        };
        result.rebind(row.chapter);
        Ok(result)
    }
}

impl<'de> Deserialize<'de> for Topic {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            label: String,
            reply: String,
        }
        let row: Fields = object(deserializer)?;
        Ok(Self {
            label: row.label,
            reply: row.reply,
        })
    }
}

/// 章号从一开始，语义只涉及向导本身；平台类型在外层核对。
pub(super) fn validate(rows: &[Guide], chapters: usize) -> bool {
    let Ok(last) = u16::try_from(chapters) else {
        return false;
    };
    if last == 0 || last > REGION_COUNT || rows.is_empty() || rows.len() > usize::from(last) {
        return false;
    }
    let mut previous = 0;
    let mut cast = 0;
    for primary in rows {
        if primary.chapter <= previous
            || primary.chapter > last
            || primary.shifts.len() >= MAX_SHIFTS
            || (!primary.shifts.is_empty()
                && primary
                    .life
                    .as_ref()
                    .is_none_or(|life| usize::from(life.residents) <= primary.shifts.len()))
        {
            return false;
        }
        let mut names = std::collections::BTreeSet::new();
        for (slot, row) in primary.members().enumerate() {
            cast += 1;
            if cast > MAX_CAST
                || !names.insert(&row.speaker)
                || row.chapter != primary.chapter + slot as u16 * REGION_COUNT
                || (slot != 0
                    && (!row.shifts.is_empty()
                        || row.life.as_ref().is_none_or(|life| life.residents != 1)))
                || !text(&row.speaker, 8)
                || !text(&row.greeting, 40)
                || !(1..=2).contains(&row.topics.len())
                || row
                    .topics
                    .iter()
                    .any(|topic| !text(&topic.label, 8) || !text(&topic.reply, 40))
                || (row.topics.len() == 2 && row.topics[0].label == row.topics[1].label)
            {
                return false;
            }
        }
        previous = primary.chapter;
    }
    super::resident::validate(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(chapter: u16) -> Guide {
        Guide {
            shifts: Vec::new(),
            chapter,
            life: None,
            speaker: "林舟".into(),
            greeting: "准备好了吗？".into(),
            topics: vec![Topic {
                label: "路线".into(),
                reply: "沿路前进。".into(),
            }],
        }
    }

    #[test]
    fn guide_count_and_chapters_are_strictly_ordered() {
        assert!(!validate(&[], 3));
        assert!(!validate(&[guide(1)], 0));
        assert!(!validate(&[guide(0)], 3));
        assert!(!validate(&[guide(4)], 3));
        assert!(!validate(&[guide(1), guide(1)], 3));
        assert!(!validate(&[guide(2), guide(1)], 3));
        assert!(validate(&[guide(1), guide(3)], 3));
        assert!(validate(&(1..=8).map(guide).collect::<Vec<_>>(), 8));
        assert!(validate(&(1..=32).map(guide).collect::<Vec<_>>(), 32));
        assert!(!validate(&(1..=33).map(guide).collect::<Vec<_>>(), 33));
        assert!(!validate(&[guide(1)], usize::from(u16::MAX) + 1));
    }

    #[test]
    fn topics_are_nonempty_distinct_and_bounded() {
        let mut g = guide(1);
        g.topics.clear();
        assert!(!validate(&[g.clone()], 1));
        g = guide(1);
        g.topics.push(Topic {
            label: "敌人".into(),
            reply: "注意躲避。".into(),
        });
        assert!(validate(&[g.clone()], 1));
        g.topics[1].label = "路线".into();
        assert!(!validate(&[g.clone()], 1));
        g.topics.push(Topic {
            label: "其他".into(),
            reply: "继续。".into(),
        });
        assert!(!validate(&[g], 1));
    }

    #[test]
    fn text_uses_shared_unicode_and_length_rules() {
        let mut g = guide(1);
        g.speaker = "一二三四五六七八".into();
        g.greeting = "字".repeat(40);
        g.topics[0].label = "一二三四五六七八".into();
        g.topics[0].reply = "字".repeat(40);
        assert!(validate(&[g.clone()], 1));
        for s in [
            "",
            " 林",
            "林 ",
            "林\n舟",
            "林\u{202e}舟",
            "林\u{200b}舟",
            "一二三四五六七八九",
        ] {
            let mut invalid = g.clone();
            invalid.speaker = s.into();
            assert!(!validate(&[invalid], 1));
        }
        let mut invalid = g.clone();
        invalid.greeting.push('字');
        assert!(!validate(&[invalid], 1));
        let mut invalid = g.clone();
        invalid.topics[0].label.push('字');
        assert!(!validate(&[invalid], 1));
        g.topics[0].reply.push('字');
        assert!(!validate(&[g], 1));
    }

    #[test]
    fn serde_requires_closed_objects_and_unique_keys() {
        let good = r#"{"chapter":1,"speaker":"林舟","greeting":"走吗？","topics":[{"label":"路线","reply":"向前走。"}]}"#;
        let value: Guide = serde_json::from_str(good).unwrap();
        assert!(validate(&[value.clone()], 1));
        assert_eq!(
            serde_json::from_str::<Guide>(&serde_json::to_string(&value).unwrap()).unwrap(),
            value
        );
        for bad in [
            r#"[1,"林舟","走吗？",[{"label":"路线","reply":"向前走。"}]]"#,
            r#"{"chapter":1,"speaker":"林舟","greeting":"走吗？","topics":[["路线","向前走。"]]}"#,
            r#"{"chapter":1,"chapter":1,"speaker":"林舟","greeting":"走吗？","topics":[{"label":"路线","reply":"走。"}]}"#,
            r#"{"chapter":1,"speaker":"林舟","greeting":"走吗？","topics":[{"label":"路线","label":"路线","reply":"走。"}]}"#,
            r#"{"chapter":1,"speaker":"林舟","greeting":"走吗？","topics":[{"label":"路线","reply":"走。","extra":1}]}"#,
            r#"{"chapter":1,"speaker":"林舟","greeting":"走吗？","topics":[],"extra":1}"#,
            r#"{"chapter":true,"speaker":"林舟","greeting":"走吗？","topics":[]}"#,
            r#"{"chapter":1,"speaker":"林舟","topics":[]}"#,
        ] {
            assert!(serde_json::from_str::<Guide>(bad).is_err(), "{bad}");
        }
    }
}
