//! 只调本机执行器公开的参数。每种字段须有明确的消费方，不能“成功”接收一个无效调整。
use super::{Rules, arena, tactics};
use serde::{Deserialize, Serialize};
const BAD: &str = "PLAY_SPEC_INVALID";
type Result<T> = std::result::Result<T, &'static str>;

// 新字段允许省略，但显式 null 无法表达有效目标。沿用老字段原有的缺省处理。
fn supplied<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<u16>, D::Error> {
    u16::deserialize(d).map(Some)
}
// 旧作品没有任务链，缺省时保留原序列化字节；显式 null 不等于移除。
fn steps<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Vec<super::chain::Step>>, D::Error> {
    Vec::deserialize(d).map(Some)
}
// 省略沿用原格式，不允许 null 表达隐式删除对话。
fn encounters<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Vec<super::encounter::Encounter>>, D::Error> {
    Vec::deserialize(d).map(Some)
}
// 缺省沿用旧版字节；向导与关末对话独立，不能以 null 隐式清空。
fn guides<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Vec<super::guide::Guide>>, D::Error> {
    Vec::deserialize(d).map(Some)
}
macro_rules! fields {
 ($($field:ident),+)=> {
 #[derive(Clone,Debug,Default,Serialize,Deserialize,PartialEq,Eq)]
 #[serde(default,deny_unknown_fields,rename_all="camelCase")]
 pub struct Parameters{
    #[serde(default,deserialize_with="steps",skip_serializing_if="Option::is_none")]
    pub quest_chain:Option<Vec<super::chain::Step>>,
    #[serde(default,deserialize_with="encounters",skip_serializing_if="Option::is_none")]
    pub encounters:Option<Vec<super::encounter::Encounter>>,
    #[serde(default,deserialize_with="guides",skip_serializing_if="Option::is_none")]
    pub guides:Option<Vec<super::guide::Guide>>,
    #[serde(default,deserialize_with="supplied",skip_serializing_if="Option::is_none")]
    pub quest_kills:Option<u16>,
    #[serde(default,deserialize_with="supplied",skip_serializing_if="Option::is_none")]
    pub quest_letters:Option<u16>,
    #[serde(default,deserialize_with="supplied",skip_serializing_if="Option::is_none")]
    pub quest_xp:Option<u16>,
    $(#[serde(skip_serializing_if="Option::is_none")] pub $field:Option<u16>),+}
 impl Parameters{
 // 对话只覆盖作者关自身明确给出的数值，未指定的局部值和作品级关系一律保留。
 pub(crate) fn overlay_numbers(&mut self, patch: &Self) {
    $(if patch.$field.is_some(){self.$field = patch.$field;})+
 }
 pub fn empty(&self)->bool{!self.has_quest() && self.quest_chain.is_none() && self.encounters.is_none() && self.guides.is_none() $(&&self.$field.is_none())+}
 }
 }
}
fields!(
    batch_minutes,
    stamina,
    top_speed,
    pickups,
    pendulums,
    guard_count,
    combo,
    guard_tactic,
    guard_xp,
    windup,
    active_ticks,
    knockback,
    protection,
    reach,
    jump_speed,
    checkpoint,
    jump_buffer,
    platform_gap,
    depth_shift,
    health,
    damage,
    cooldown,
    squad,
    arena_xp,
    enemy_health,
    enemy_damage,
    win_score,
    hold_ticks,
    team_health,
    team_damage,
    seconds
);
impl Parameters {
    pub(super) fn has_quest(&self) -> bool {
        self.quest_kills.is_some() || self.quest_letters.is_some() || self.quest_xp.is_some()
    }
    pub(crate) fn quest(&self) -> Option<super::quest::Plan> {
        Some(super::quest::Plan {
            kills: self.quest_kills.unwrap_or_default(),
            letters: self.quest_letters.unwrap_or_default(),
            xp: self.quest_xp?,
        })
    }
    pub fn check(&self, g: u8) -> Result<()> {
        if self.has_quest()
            && (self.quest_chain.is_some()
                || self.quest_kills == Some(0)
                || self.quest_letters == Some(0)
                || !self.quest().is_some_and(|plan| plan.valid(192, 224)))
        {
            return Err(BAD);
        }
        let shoot = matches!(g, 6 | 7 | 9 | 10 | 11);
        let fight = g == 4 && self.guard_count.is_some();
        let turn = matches!(g, 8 | 12 | 16 | 17);
        let platform = matches!(g, 4 | 5 | 15);
        for (key, valid, min, max) in [
            (self.batch_minutes, g == 1, 5, 80),
            (self.stamina, g == 2, 40, 300),
            (self.top_speed, g == 3 || g == 19, 200, 600),
            (self.guard_count, g == 4, 1, 6),
            (self.combo, fight, 2, 3),
            (self.guard_tactic, fight, 1, 2),
            (self.guard_xp, fight, 1, 100),
            (self.windup, fight, 1, 24),
            (self.active_ticks, fight, 1, 12),
            (self.knockback, fight, 20, 160),
            (self.protection, fight, 12, 120),
            (self.reach, fight, 500, 1500),
            (self.pickups, g == 5, 0, 7),
            (self.pendulums, g == 5, 0, 7),
            (self.jump_speed, g == 5 || fight, 170, 210),
            (self.checkpoint, g == 5 || fight, 0, 6),
            (self.jump_buffer, platform, 1, 12),
            (self.platform_gap, g == 5 || fight, 350, 1000),
            (self.depth_shift, g == 5 || fight, 0, 900),
            (self.health, fight || shoot || g == 18, 10, 500),
            (self.damage, fight || shoot, 1, 200),
            (self.squad, shoot, 1, if g == 11 { 3 } else { 2 }),
            (self.arena_xp, shoot, 1, 100),
            (self.cooldown, shoot, 3, 120),
            (self.enemy_health, fight || shoot, 1, 500),
            (self.enemy_damage, fight || shoot, 1, 80),
            (self.win_score, g == 6, 1, 30),
            (self.hold_ticks, shoot && g != 6, 1, 180),
            (self.team_health, turn, 10, 300),
            (self.team_damage, turn, 1, 100),
            (self.seconds, matches!(g, 13 | 14 | 18), 10, 300),
        ] {
            if key.is_some_and(|v| !valid || !(min..=max).contains(&v)) {
                return Err(BAD);
            }
        }
        Ok(())
    }
    fn tune_board(&self, r: &mut tactics::Rules) {
        for u in &mut r.units {
            if u.team == 0 {
                u.hp = self.team_health.unwrap_or(u.hp);
                u.power = self.team_damage.unwrap_or(u.power)
            }
        }
    }
    pub(super) fn apply(&self, rules: &mut Rules) {
        if self.empty() {
            return;
        }
        match rules {
            Rules::Campaign(r) => {
                if let Some(minutes) = self.batch_minutes {
                    for s in &mut r.stations {
                        s.duration = minutes
                    }
                }
                for b in &mut r.battles {
                    self.tune_board(&mut b.board)
                }
            }
            Rules::Tactics(r) => self.tune_board(r),
            Rules::Assembly(r) => r.stamina = self.stamina.unwrap_or(r.stamina),
            Rules::Road(r) => r.max_speed = self.top_speed.unwrap_or(r.max_speed),
            Rules::Sports(r) => {
                if let Some(sec) = self.seconds {
                    r.ticks = u32::from(sec) * 60
                }
            }
            Rules::Duel(r) => {
                r.hp = self.health.unwrap_or(r.hp);
                if let Some(sec) = self.seconds {
                    r.round_ticks = u32::from(sec) * 60
                }
            }
            Rules::Arena(r) => {
                for a in &mut r.actors {
                    if matches!(a.role, arena::Role::Guard) {
                        a.hp = self.enemy_health.unwrap_or(a.hp);
                        a.power = self.enemy_damage.unwrap_or(a.power)
                    } else if matches!(a.role, arena::Role::Player { .. }) {
                        a.hp = self.health.unwrap_or(a.hp);
                        a.power = self.damage.unwrap_or(a.power);
                        a.cooldown = self.cooldown.unwrap_or(a.cooldown)
                    }
                }
                for c in &mut r.checkpoints {
                    c.hold = self.hold_ticks.unwrap_or(c.hold)
                }
                if let Some(n) = self.win_score {
                    r.score_limit = Some(n)
                }
            }
            Rules::Story(r) => {
                for scene in &mut r.scenes {
                    self.apply(&mut scene.rules)
                }
            }
            Rules::Platform(r) => {
                if let Some(n) = self.jump_buffer {
                    r.buffer = n as u8
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::{Rules, blueprint::parse};
    use uuid::Uuid;
    fn line(genre: u8, params: &str) -> String {
        format!(
            r#"{{"title":"浮岛","genre":{genre},"view":"Isometric","seed":27,"difficulty":1,"length":3,"parameters":{params}}}"#
        )
    }
    #[test]
    fn authoring_changes_only_requested_values() {
        let spec = parse(&line(1, r#"{"batchMinutes":17}"#)).unwrap();
        let a = spec.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
        let Rules::Campaign(r) = a.rules else {
            panic!()
        };
        assert_eq!(r.stations[0].duration, 17);
        assert_eq!(r.capacity, 6);
        for bad in [
            r#"{"batchMinutes":81}"#,
            r#"{"batchMinutes":0}"#,
            r#"{"health":101}"#,
            r#"{"batchMinutes":20,"batchMinutes":30}"#,
            r#"{"script":1}"#,
        ] {
            assert!(parse(&line(1, bad)).is_err())
        }
    }
    #[test]
    fn multiple_fields_bind_replay() {
        let p = Uuid::new_v4();
        let h = Uuid::new_v4();
        let run = Uuid::new_v4();
        let mut spec=parse(&line(6,r#"{"health":180,"damage":45,"cooldown":9,"enemyDamage":8,"enemyHealth":88,"winScore":9}"#)).unwrap();
        let game = spec.game(p, h).unwrap();
        let Rules::Arena(r) = &game.rules else {
            panic!()
        };
        assert_eq!(
            (r.actors[0].hp, r.actors[0].power, r.actors[0].cooldown),
            (180, 45, 9)
        );
        assert_eq!(
            (r.actors[1].hp, r.actors[1].power, r.score_limit),
            (88, 8, Some(9))
        );
        let saved = game.start(run).unwrap().save().unwrap();
        spec.parameters.damage = Some(44);
        assert!(spec.game(p, h).unwrap().resume(run, &saved).is_err());
    }
    #[test]
    fn legacy_identity_and_each_consumer() {
        for (genre, params) in [
            (1, r#"{"batchMinutes":80}"#),
            (2, r#"{"stamina":90}"#),
            (3, r#"{"topSpeed":370}"#),
            (4, r#"{"jumpBuffer":9}"#),
            (10, r#"{"holdTicks":120}"#),
            (12, r#"{"teamHealth":55,"teamDamage":10}"#),
            (16, r#"{"teamHealth":90}"#),
            (18, r#"{"seconds":20,"health":110}"#),
            (14, r#"{"seconds":10}"#),
        ] {
            let spec = parse(&line(genre, params)).unwrap();
            let mut unmodified = spec.clone();
            unmodified.parameters = Default::default();
            let p = Uuid::new_v4();
            let h = Uuid::new_v4();
            let a = spec.game(p, h).unwrap();
            let b = unmodified.game(p, h).unwrap();
            assert_ne!(
                serde_json::to_vec(&a).unwrap(),
                serde_json::to_vec(&b).unwrap(),
                "{genre}"
            );
            assert!(
                !serde_json::to_string(&unmodified)
                    .unwrap()
                    .contains("parameters")
            );
            a.start(Uuid::new_v4()).unwrap();
        }
    }
}
