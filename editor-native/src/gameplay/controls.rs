//! 从摇杆、按下沿和按住状态生成受规则验证的输入，跨章节时禁止重放上一关的按键。
use super::{
    Action, Frame, Request, Rules, Session, activities, arena, drive, platform, sports, story,
    turns,
};
#[derive(Default, Clone, Copy)]
pub struct Pad {
    pub axis: [i16; 2],
    pub other: [i16; 2],
    pub held: [bool; 4],
    pub press: Option<usize>,
}
impl Session {
    pub fn turn_based(&self) -> bool {
        matches!(self.active().1, Frame::Tactics(_) | Frame::Campaign(_))
    }
    pub fn coop(&self) -> bool {
        matches!(self.active().0,Rules::Arena(r) if r.actors.iter().filter(|a|matches!(a.role,arena::Role::Player{..})).count()>1)
    }
    pub fn verdict(&self) -> Option<&'static str> {
        if let Frame::Story(s) = self.frame() {
            return s.complete.then_some("完成");
        }
        self.leaf_result()
    }
    fn leaf_result(&self) -> Option<&'static str> {
        match self.active() {
            (_, Frame::Arena(s)) if s.complete => {
                Some(if s.objectives_met || s.score_winner == Some(1) {
                    "胜利"
                } else if s.score_winner.is_none() {
                    "平局"
                } else {
                    "失败"
                })
            }
            (Rules::Arena(r), Frame::Arena(s))
                if r.respawn.is_none() && s.bodies.get(&1).is_some_and(|a| a.hp == 0) =>
            {
                Some("失败")
            }
            (_, Frame::Campaign(s)) if s.stage == activities::COMPLETE => Some("完成"),
            (_, Frame::Tactics(s)) => s.winner.map(|w| if w == 0 { "胜利" } else { "失败" }),
            (_, Frame::Sports(s)) if matches!(s.ball, sports::Ball::End) => {
                Some(match s.score[0].cmp(&s.score[1]) {
                    std::cmp::Ordering::Equal => "平局",
                    std::cmp::Ordering::Greater => "胜利",
                    _ => "失败",
                })
            }
            (Rules::Road(r), Frame::Road(s))
                if !r.checkpoints.is_empty() && s.laps > 0
                    || r.checkpoints.is_empty() && s.node == 3 && s.offset == 0 =>
            {
                Some("到达终点")
            }
            (Rules::Assembly(r), Frame::Assembly(s))
                if s.support == r.parts.iter().map(|p| p.id).max() =>
            {
                Some("到达终点")
            }
            _ => None,
        }
    }
    // 失败、平局，或计分已结束但还缺不同守卫的击倒记录时允许重试。复生的同一人不能冒充新目标。
    pub(crate) fn retry_scene(&self) -> bool {
        matches!(self.frame(),Frame::Story(st) if !st.complete && st.available.is_empty())
            && match self.active().1 {
                Frame::Arena(a)
                    if a.complete
                        && matches!(self.frame(),Frame::Story(st) if st.chain.is_some()) =>
                {
                    true
                }
                Frame::Duel(d) => matches!(
                    d.outcome,
                    Some(super::duel::Outcome::Win(1) | super::duel::Outcome::Draw)
                ),
                _ => matches!(self.leaf_result(), Some("失败" | "平局")),
            }
    }
    pub(crate) fn scene_index(&self) -> usize {
        if let Frame::Story(st) = self.frame() {
            usize::from(st.scene)
        } else {
            0
        }
    }
    pub(super) fn scene_action(&self, input: Action) -> Action {
        match self.frame() {
            Frame::Story(s) if s.community.is_none()
                && matches!(&self.game.rules, Rules::Story(r) if super::community::enabled(r)) =>
                Action::Story(story::Action::WorldPlay{scene:s.scene,input:Box::new(input)}),
            Frame::Story(s) => Action::Story(story::Action::Play {
                scene: s.scene,
                input: Box::new(input),
            }),
            _ => input,
        }
    }
    // 关卡内的按钮只有达成真实出口后才会切换成回答，拒绝客户端提前打开或自报选择。
    pub(crate) fn encounter(&self) -> Option<&super::encounter::Encounter> {
        match (&self.game.rules, self.frame()) {
            (Rules::Story(r), Frame::Story(s)) if !s.available.is_empty() && !s.complete => {
                r.encounter(s.scene)
            }
            _ => None,
        }
    }
    pub fn commands(&self) -> Vec<&str> {
        if self.verdict().is_some() {
            return vec![];
        }
        if self.talking() && let Some((guide, _, _)) = self.local_guide() {
            let mut actions:Vec<_>=guide.topics.iter().map(|t| t.label.as_str()).chain(["告辞"]).collect();
            if self.resident_task().is_some_and(|t|t.status==super::social::Status::Offered) {
                actions.extend(["接取","谢绝"]);
            }
            return actions;
        }
        if let Frame::Story(s) = self.frame() {
            if !s.available.is_empty() {
                if let Some(row) = self.encounter() {
                    return s
                        .available
                        .iter()
                        .map(|&i| row.choices[usize::from(i)].label.as_str())
                        .collect();
                }
                return vec!["前进"; s.available.len()];
            }
            if self.retry_scene() {
                return if matches!(self.active().1, Frame::Duel(_)) {
                    vec!["下一局", "重试"]
                } else {
                    vec!["重试"]
                };
            }
        }
        let (r, f) = self.active();
        match f {
            Frame::Platform(s) => {
                let mut keys = vec!["跳跃", "下落"];
                if s.battle.is_some() {
                    keys.push("攻击");
                }
                if self.talk_slot().is_some() {
                    keys.push("交谈");
                }
                keys
            }
            Frame::Arena(_) => vec!["射击"],
            Frame::Campaign(_) | Frame::Tactics(_) => {
                turns::options(r, f).into_iter().map(|v| v.0).collect()
            }
            _ => drive::labels(r, f),
        }
    }
    pub fn readout(&self) -> String {
        self.readout_in(1)
    }
    pub fn readout_in(&self, i: usize) -> String {
        let (r, f) = self.active();
        match (r, f) {
            (Rules::Platform(r), Frame::Platform(s)) if s.battle.is_some() => {
                let b = s.battle.as_ref().unwrap();
                format!(
                    "{}/{}  HP {}  {} {}/{}  ×{}",
                    s.support.unwrap_or(s.last_support) + 1,
                    r.blocks.len(),
                    b.hp,
                    super::control_copy::label("击倒", i),
                    b.defeated(),
                    b.enemies.len(),
                    s.failures
                )
            }
            (Rules::Platform(r), Frame::Platform(s)) => format!(
                "{} / {}    × {}   {}{}",
                s.support.unwrap_or(s.last_support) + 1,
                r.blocks.len(),
                s.failures,
                if s.double { "↑↑" } else { "↑" },
                if r.pickups > 0 {
                    format!("    + {}/{}", s.collected.len(), r.pickups)
                } else {
                    String::new()
                }
            ),
            (Rules::Arena(r), Frame::Arena(s)) => {
                let hp = r
                    .actors
                    .iter()
                    .filter(|a| matches!(a.role, arena::Role::Player { .. }))
                    .map(|a| s.bodies[&a.id].hp.to_string())
                    .collect::<Vec<_>>()
                    .join(" + ");
                let goal = if let Some(limit) = r.score_limit {
                    format!(
                        "{} : {} / {limit}",
                        s.scores.get(&1).unwrap_or(&0),
                        s.scores.get(&2).unwrap_or(&0)
                    )
                } else {
                    format!("{} / {}    +{}", s.stage, r.checkpoints.len(), s.held)
                };
                format!("HP {hp}      {goal}")
            }
            (_, Frame::Campaign(_) | Frame::Tactics(_)) => turns::status(r, f),
            _ => drive::status_in(r, f, i),
        }
    }
    pub fn control(&mut self, p: Pad) -> super::Result<bool> {
        if self.verdict().is_some() {
            return Ok(false);
        }
        let (r, f) = self.active();
        let story = if let Frame::Story(s) = self.frame() {
            Some(s)
        } else {
            None
        };
        let next = if let Some(talk) = p.press.and_then(|k| self.guide_input(k)) {
            Some(Action::Story(talk))
        } else if self.talking() {
            None
        } else if let Some(s) = story.filter(|s| !s.available.is_empty()) {
            p.press.and_then(|i| s.available.get(i)).map(|&index| {
                Action::Story(story::Action::Exit {
                    scene: s.scene,
                    index,
                })
            })
        } else if let Some(s) = story.filter(|_| self.retry_scene()) {
            // 格斗的“下一局”保留比分，重试只清本幕，不重置已经过关的部分。
            match (f, p.press) {
                (Frame::Duel(_), Some(0)) => {
                    drive::step(r, f, [0; 2], [false; 4], Some(0)).map(|a| self.scene_action(a))
                }
                (Frame::Duel(_), Some(1)) | (_, Some(0)) => {
                    Some(Action::Story(story::Action::Retry { scene: s.scene }))
                }
                _ => None,
            }
        } else {
            let held = |i: usize| p.press == Some(i) || p.held[i];
            let a = match (r, f) {
                (Rules::Platform(r), Frame::Platform(_)) => {
                    Some(Action::Platform(platform::Action {
                        stick: [p.axis[0], if r.depth { p.axis[1] } else { 0 }],
                        jump: held(0),
                        // 多指同帧跳跃优先于下穿，攻击可以和跳跃同时进行。
                        drop: held(1) && !held(0),
                        strike: r.combat.is_some() && held(2),
                    }))
                }
                (Rules::Arena(r), Frame::Arena(s)) => Some(Action::Arena(arena::Action {
                    inputs: r
                        .actors
                        .iter()
                        .filter_map(|a| {
                            let arena::Role::Player { slot } = a.role else {
                                return None;
                            };
                            let stick = if slot == 0 { p.axis } else { p.other };
                            let shoot = if held(0) || self.coop() {
                                s.target(r, a)
                            } else {
                                None
                            };
                            Some(arena::Input {
                                slot,
                                actor: a.id,
                                stick,
                                shoot,
                            })
                        })
                        .collect(),
                })),
                (_, Frame::Tactics(_) | Frame::Campaign(_)) => turns::auto(r, f)
                    .or_else(|| turns::options(r, f).into_iter().nth(p.press?).map(|v| v.1)),
                _ => drive::step(r, f, p.axis, p.held, p.press),
            };
            a.map(|a| self.scene_action(a))
        };
        let Some(action) = next else { return Ok(false) };
        self.advance(&Request {
            expected: self.cursor(),
            action,
        })?;
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::{View, blueprint::Spec};
    use uuid::Uuid;
    #[test]
    fn every_pad_enters_and_resumes() {
        for genre in 1..=19 {
            let game = Spec {
                title: "远行".into(),
                parameters: Default::default(),
                chapters: vec![],
                genre,
                seed: 27,
                difficulty: 1,
                length: 2,
                view: View::Isometric,
            }
            .game(Uuid::new_v4(), Uuid::new_v4())
            .unwrap();
            let mut s = game.clone().start(Uuid::new_v4()).unwrap();
            for n in 0..80 {
                let keys = s.commands();
                let _ = s.readout();
                assert!(keys.len() <= 6);
                let p = Pad {
                    press: (!keys.is_empty() && (s.turn_based() || n % 20 == 0)).then_some(0),
                    axis: [700, 0],
                    held: [true, false, false, false],
                    ..Default::default()
                };
                s.control(p)
                    .unwrap_or_else(|e| panic!("{genre} step {n} {e}"));
                if s.verdict().is_some() {
                    break;
                }
            }
            assert!(s.cursor().sequence > 0, "{genre}");
            let b = game.resume(s.cursor().run, &s.save().unwrap()).unwrap();
            assert_eq!(s.readout(), b.readout());
            assert_eq!(s.poses(), b.poses());
        }
    }
}
