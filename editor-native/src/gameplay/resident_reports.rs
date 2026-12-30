//! 由玩家主动查阅的本局账本。只读当前存档已提交事实，不发起模型请求，不授予经验或信任。
use super::*;
use crate::gameplay::{
    Rules,
    community::{Community, DAY, SHIFT},
    social_copy::tr,
};

const COMMANDS: [&[&str]; 5] = [
    &["/schedule", "查看日程", "查看班表"],
    &["/tasks", "查看委托", "查看委託"],
    &["/ties", "查看关系", "查看關係"],
    &["/recall", "查看记忆", "查看記憶"],
    &["/help", "查看指令"],
];

pub(super) fn reserved(question: &str) -> bool {
    let text = question.trim_start().to_ascii_lowercase();
    COMMANDS
        .iter()
        .any(|group| group.iter().any(|p| text.starts_with(*p)))
}

fn command(text: &str) -> Option<(usize, &str)> {
    let lower = text.to_ascii_lowercase();
    for (id, prefixes) in COMMANDS.iter().enumerate() {
        for &p in *prefixes {
            if let Some(tail) = lower.strip_prefix(p) {
                if tail.is_empty() {
                    return Some((id, ""));
                }
                if id == 3 && tail.starts_with([' ', ':', '：']) {
                    return Some((id, text[p.len()..].trim_start_matches([' ', ':', '：'])));
                }
            }
        }
    }
    None
}

impl Session {
    pub(super) fn resident_report(&self, question: &str, i: usize) -> Option<String> {
        let (Rules::Story(r), Frame::Story(s)) = (&self.game.rules, self.frame()) else {
            return None;
        };
        let Frame::Platform(body) = s.current.as_ref() else {
            return None;
        };
        let (g, _, true) = self.local_guide()? else {
            return None;
        };
        let life = g.life.as_ref()?;
        let who = g.chapter - 1;
        let social = s.social.as_ref();
        let now = s.resident_tick(body.tick);
        let word = |words: [&'static str; 7]| words.get(i).copied().unwrap_or(words[0]);
        let (id, query) = command(question)?;
        Some(match id {
            0 => {
                let phase = tr(i, social::phase(life, now));
                let mut result = format!(
                    "{} · {} · D{} #{}/8",
                    g.speaker,
                    phase,
                    now / DAY + 1,
                    now % DAY / SHIFT + 1
                );
                let forecast;
                let world = if let Some(w) = s.community.as_ref() {
                    Some(w)
                } else if now == 0 {
                    forecast = Community::new(r);
                    forecast.as_ref()
                } else {
                    None
                };
                if let Some(w) = world {
                    let mut last = who;
                    for (from, next) in w
                        .next(s.scene)
                        .filter(|&(_, next)| {
                            let changed = next != last;
                            last = next;
                            changed
                        })
                        .take(2)
                    {
                        result.push_str(&format!(
                            " → +{}s {}",
                            (from - now).div_ceil(60),
                            self.resident_name(next)?
                        ));
                    }
                }
                result
            }
            1 => {
                let done = social.map_or(0, |v| v.past_jobs(who));
                let mut summary = format!("{} · {} {}", g.speaker, tr(i, "done"), done);
                if let Some(t) = social
                    .and_then(|v| v.next_reservation(s.scene, now))
                    .or_else(|| self.resident_task())
                {
                    summary.push_str(&format!(" · {}", t.description(i)));
                }
                summary
            }
            2 => {
                let affection = social.map_or(0, |v| v.affinity(who));
                let rep = social.map_or(0, |v| v.reputation(&life.faction));
                let mut summary = format!(
                    "{} · {} {:+} · {} {} {:+}",
                    g.speaker,
                    tr(i, "affinity"),
                    affection,
                    life.faction,
                    tr(i, "reputation"),
                    rep
                );
                if let Some((from, region, tick)) =
                    social.and_then(|v| v.links.introduced_by(who).last())
                {
                    let trust = word([
                        "Trusts",
                        "认可",
                        "認可",
                        "信頼",
                        "신뢰",
                        "Confía en",
                        "Fait confiance à",
                    ]);
                    summary.push_str(&format!(
                        " · {trust} {} · R{} T{}",
                        self.resident_name(from)?,
                        region + 1,
                        tick
                    ));
                }
                summary
            }
            3 if !query.is_empty() => {
                let rows = social.and_then(|v| v.recall(who, query));
                let Some(item) = rows.as_ref().and_then(|v| v.as_array()?.first()) else {
                    return Some(
                        word([
                            "No matching statement.",
                            "没有相关自述。",
                            "沒有相關自述。",
                            "該当する発言なし。",
                            "관련 발언 없음.",
                            "Sin coincidencias.",
                            "Aucune déclaration.",
                        ])
                        .into(),
                    );
                };
                // 来源必须对应当前交谈对象，严禁按同名居民或同幕索引兜底。
                let src = &item["source"];
                let at = &src["at"];
                if at["resident"].as_u64()? != u64::from(who) {
                    return None;
                }
                let statement = word([
                    "Your statement",
                    "玩家自述",
                    "玩家自述",
                    "あなたの発言",
                    "직접 한 말",
                    "Tu declaración",
                    "Votre déclaration",
                ]);
                let sign = if item["positive"] == false {
                    "− "
                } else {
                    ""
                };
                let value = item["value"].as_str()?;
                format!(
                    "{statement} · {} #{}/{} · R{} T{} · {sign}{value}",
                    g.speaker,
                    src["turn"].as_u64()?,
                    src["part"].as_u64()?,
                    at["scene"].as_u64()? + 1,
                    at["tick"].as_u64()?
                )
            }
            _ => word([
                "/schedule · /tasks · /ties · /recall topic",
                "查看日程 · 查看委托 · 查看关系 · 查看记忆：话题",
                "查看日程 · 查看委託 · 查看關係 · 查看記憶：話題",
                "/schedule · /tasks · /ties · /recall 話題",
                "/schedule · /tasks · /ties · /recall 주제",
                "/schedule · /tasks · /ties · /recall tema",
                "/schedule · /tasks · /ties · /recall sujet",
            ])
            .to_string(),
        })
    }
}
