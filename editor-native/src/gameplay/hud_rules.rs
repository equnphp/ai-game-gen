//! 展示工作流只读取当前提交帧。按作者顺序计算命名条件，前置条件可复用，不能回跳或写入存档。
use super::{Field, UiProgram};
use crate::gameplay::{Frame, Rules, Session, blueprint::Spec};
use serde::{Deserialize, Serialize};
const INVALID: &str = "PLAY_UI_CONDITION";
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Eq,
    Ge,
    Le,
}
impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ge => "≥",
            Self::Le => "≤",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Eq => Self::Ge,
            Self::Ge => Self::Le,
            Self::Le => Self::Eq,
        }
    }
    fn test(self, a: u32, b: u32) -> bool {
        match self {
            Self::Eq => a == b,
            Self::Ge => a >= b,
            Self::Le => a <= b,
        }
    }
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub field: Field,
    pub op: Op,
    pub value: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub requires: String,
    pub text: String,
}
impl<'de> Deserialize<'de> for Rule {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Row {
            id: String,
            field: Field,
            op: Op,
            value: u32,
            #[serde(default)]
            requires: String,
            text: String,
        }
        let Row {
            id,
            field,
            op,
            value,
            requires,
            text,
        } = crate::gameplay::encounter::object(d)?;
        Ok(Self {
            id,
            field,
            op,
            value,
            requires,
            text,
        })
    }
}
impl Field {
    pub fn numeric(self) -> bool {
        !matches!(self, Self::Title | Self::Genre | Self::Status)
    }
    pub fn value(self, s: &Session, stage: usize) -> Option<u32> {
        let (r, f) = s.active();
        Some(match (self, r, f) {
            (Self::Chapter, ..) => u32::try_from(stage).ok()?.checked_add(1)?,
            (Self::Steps, ..) => s.cursor().sequence,
            // 合作关用最低玩家生命触发救援提示，按实际队伍读取，不读取敌方隐藏属性。
            (Self::Health, Rules::Arena(a), Frame::Arena(s)) => a
                .actors
                .iter()
                .filter(|a| matches!(a.role, crate::gameplay::arena::Role::Player { .. }))
                .filter_map(|a| s.bodies.get(&a.id))
                .map(|b| u32::from(b.hp))
                .min()?,
            (Self::Failures, _, Frame::Platform(s)) => u32::from(s.failures),
            (Self::Pickups, _, Frame::Platform(s)) => s.collected.len().try_into().ok()?,
            (Self::Speed, _, Frame::Road(s)) => {
                (u64::from(s.speed) * 216 / 1000).try_into().ok()?
            }
            (Self::Laps, Rules::Road(r), Frame::Road(s)) if !r.checkpoints.is_empty() => {
                u32::from(s.laps)
            }
            (Self::Rank, _, Frame::Road(road)) => road.standings()?.0.try_into().ok()?,
            (Self::Gates, Rules::Road(track), Frame::Road(road)) if !track.checkpoints.is_empty() => {
                road.next_gate.try_into().ok()?
            }
            (Self::Allies | Self::Hostiles | Self::ReadyIn, Rules::Arena(a), Frame::Arena(state)) => {
                // 双人作品以首个控制槽为主角，按队伍判定友敌，不把主角计入队友。
                use crate::gameplay::arena::Role;
                let (_, lead) = a.actors.iter().filter_map(|actor| match actor.role {
                    Role::Player { slot } => Some((slot, actor)),
                    _ => None,
                }).min_by_key(|(slot, _)| *slot)?;
                if self == Self::ReadyIn {
                    state.bodies.get(&lead.id)?.ready.saturating_sub(state.tick)
                } else {
                    let mut alive = 0;
                    for actor in &a.actors {
                        if actor.id != lead.id && (actor.team == lead.team) == (self == Self::Allies)
                            && state.bodies.get(&actor.id)?.hp > 0 {
                            alive += 1;
                        }
                    }
                    alive
                }
            }
            (Self::Stamina, _, Frame::Assembly(s)) => s.stamina.try_into().ok()?,
            _ => return None,
        })
    }
}
impl UiProgram {
    pub fn check_rules(&self, s: Option<&Spec>) -> Result<(), &'static str> {
        if self.rules.len() > 8 {
            return Err(INVALID);
        }
        for (i, node) in self.rules.iter().enumerate() {
            let prior = &self.rules[..i];
            if node.id.is_empty()
                || node.id.len() > 16
                || !node
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || node.text.is_empty()
                || !node.field.numeric()
                || node.value > 1_000_000
                || prior.iter().any(|n| n.id == node.id)
                || !node.requires.is_empty() && !prior.iter().any(|n| n.id == node.requires)
            {
                return Err(INVALID);
            }
            if let Some(spec) = s
                && (!node.field.accepts(spec)
                    || (node.field == Field::Chapter
                        && !(1..=spec.chapters.len() + 1).contains(&(node.value as usize))))
            {
                return Err("PLAY_UI_BINDING");
            }
        }
        Ok(())
    }
    /// 最多八个条件，每个计算一次。后面命中的具体提示覆盖前面的通用提示。
    pub fn trace(&self, s: &Session, stage: usize) -> [bool; 8] {
        let mut met = [false; 8];
        for (i, n) in self.rules.iter().take(met.len()).enumerate() {
            let enabled = n.requires.is_empty()
                || self.rules[..i]
                    .iter()
                    .position(|a| a.id == n.requires)
                    .is_some_and(|k| met[k]);
            met[i] = enabled
                && n.field
                    .value(s, stage)
                    .is_some_and(|a| n.op.test(a, n.value));
        }
        met
    }
    pub fn message(&self, s: &Session, stage: usize) -> Option<&str> {
        let met = self.trace(s, stage);
        self.rules
            .iter()
            .zip(met)
            .rev()
            .find(|(_, v)| *v)
            .map(|(r, _)| r.text.as_str())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::{Pad, View, tap_jump::Flight};
    use uuid::Uuid;
    fn rule(id: &str, field: Field, requires: &str) -> Rule {
        Rule {
            id: id.into(),
            field,
            op: Op::Ge,
            value: 1,
            requires: requires.into(),
            text: id.into(),
        }
    }
    #[test]
    fn forward_only_and_typed() {
        let mut u = UiProgram {
            rules: vec![
                rule("a", Field::Chapter, "b"),
                rule("b", Field::Pickups, "a"),
            ],
            ..Default::default()
        };
        assert!(u.validate().is_err());
        u.rules[0].requires.clear();
        u.validate().unwrap();
        u.rules[1].id = "a".into();
        assert!(u.validate().is_err());
        u.rules[1] = rule("c", Field::Title, "");
        assert!(u.validate().is_err());
        assert!(serde_json::from_str::<Rule>(r#"["x","chapter","ge",1,"","title"]"#).is_err());
    }
    #[test]
    fn status_recomputes_on_actual_input_reload_and_retry() {
        let mut spec = Spec {
            genre: 5,
            title: "桥".into(),
            view: View::Side,
            seed: 7,
            length: 2,
            difficulty: 1,
            parameters: Default::default(),
            chapters: vec![],
        };
        spec.parameters.pickups = Some(1);
        let ui = UiProgram {
            rules: vec![
                rule("go", Field::Chapter, ""),
                rule("mail", Field::Pickups, "go"),
            ],
            ..Default::default()
        };
        ui.check(&spec).unwrap();
        let game = spec.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
        let mut s = game.clone().start(Uuid::new_v4()).unwrap();
        assert_eq!(ui.message(&s, 0), Some("go"));
        for k in 1..=3 {
            let mut f = Flight::begin(&s, k);
            for _ in 0..240 {
                let Some(p) = Flight::next(&mut f, &s, false) else {
                    break;
                };
                s.control(p).unwrap();
            }
            if ui.message(&s, 0) == Some("mail") {
                break;
            }
            s.control(Pad::default()).unwrap();
        }
        assert_eq!(ui.message(&s, 0), Some("mail"));
        let copy = game
            .clone()
            .resume(s.cursor().run, &s.save().unwrap())
            .unwrap();
        assert_eq!(ui.trace(&s, 0), ui.trace(&copy, 0));
        let start = game.start(Uuid::new_v4()).unwrap();
        assert_eq!(ui.message(&start, 0), Some("go"));
    }
}
