//! 俯视动作从每一个已发布的固定步取样。动作尾帧只用于绘图，不能延长伤害窗口或改变存档。
use super::{AdventureWorld, Uuid, actor::Pose, id};
use crate::motion_snapshot::{CombatContact, CombatEvent, CombatFrame, StrikePhase};
use egui::{Vec2, vec2};
use std::collections::BTreeMap;

fn facing(a: f64) -> Vec2 {
    vec2(a.sin() as f32, a.cos() as f32)
}
#[derive(Default)]
struct Track {
    position: [f64; 2],
    pose: Pose,
    swung: Option<(u64, f64)>,
    fallen: Option<u64>,
}

#[derive(Default)]
pub(super) struct Cast {
    members: BTreeMap<Uuid, Track>,
    last: Option<(usize, u64)>,
}

impl Cast {
    pub(super) fn new(game: &AdventureWorld) -> Self {
        let mut cast = Self::default();
        cast.observe(game);
        cast
    }
    pub(super) fn observe(&mut self, game: &AdventureWorld) {
        let f = game.frame();
        let key = (game.active(), f.movement.tick);
        if self.last == Some(key) {
            return;
        }
        // 跨区可能不增加 tick。无连续足点就从新帧建立角色，不能将传送画成步行。
        if self
            .last
            .is_none_or(|(zone, t)| zone != key.0 || t.checked_add(1) != Some(key.1))
        {
            self.members.clear();
        }
        self.last = Some(key);
        self.step(f, game);
    }
    fn step(&mut self, f: &CombatFrame, game: &AdventureWorld) {
        let now = f.movement.tick;
        for (&key, body) in &f.movement.members {
            let t = self.members.entry(key).or_insert_with(|| Track {
                position: body.position,
                ..Default::default()
            });
            let p = &mut t.pose;
            let delta = vec2(
                (body.position[0] - t.position[0]) as f32,
                (body.position[1] - t.position[1]) as f32,
            );
            t.position = body.position;
            let pushed = f
                .events
                .iter()
                .any(|e| matches!(e,CombatEvent::Knockback{actor,..} if *actor==key));
            if !pushed && delta.length() > 0.01 {
                p.gait = (p.gait + delta.length() * std::f32::consts::TAU / 1050.)
                    .rem_euclid(std::f32::consts::TAU);
                p.travel = delta.normalized();
                p.speed = (p.speed + 0.24).min(1.);
            } else {
                p.speed = (p.speed - 0.22).max(0.);
            }
            let fighter = &f.fighters[&key];
            p.facing = facing(body.heading);
            p.hit = (p.hit - 0.1).max(0.);
            p.guarded = fighter.blocking;
            p.windup = 0.;
            p.strike = 0.;
            p.recovery = 0.;
            for e in &f.events {
                match e {
                    CombatEvent::Contact {
                        target,
                        result: CombatContact::Hit,
                        damage,
                        ..
                    } if *target == key && *damage > 0 => p.hit = 1.,
                    CombatEvent::Pulse {
                        actor,
                        healing: false,
                        amount,
                        ..
                    } if *actor == key && *amount > 0 => p.hit = p.hit.max(0.55),
                    CombatEvent::Interrupted { actor, .. }
                    | CombatEvent::TargetLost { actor, .. }
                        if *actor == key =>
                    {
                        t.swung = None
                    }
                    _ => {}
                }
            }
            if let Some(a) = fighter.action.filter(|a| !a.target_lost) {
                p.facing = facing(a.heading);
                let elapsed = now.saturating_sub(a.started);
                let (w, d, r) = game.strike_timing(a.skill);
                let fraction = |start: u64, n: u64| {
                    ((elapsed.saturating_sub(start) + 1) as f32 / n.max(1) as f32).min(1.)
                };
                match a.phase {
                    StrikePhase::Windup => {
                        p.windup = fraction(0, w);
                        t.swung = None;
                    }
                    StrikePhase::Active => {
                        if d == 1 && r == 0 {
                            t.swung = Some((now, a.heading));
                        } else {
                            t.swung = None;
                            p.strike = fraction(w, d);
                        }
                    }
                    StrikePhase::Recovery => {
                        p.recovery = fraction(w + d, r);
                        t.swung = None;
                    }
                }
            }
            // 一步完成的即时技能只补表现余势，连续推进和重绘都不重发 Contact。
            if let Some((start, heading)) = t.swung {
                let age = now.saturating_sub(start);
                if age >= 13 || fighter.blocking || now < fighter.stunned_until {
                    t.swung = None;
                } else {
                    p.facing = facing(heading);
                    if age <= 4 {
                        p.strike = 0.48 + age as f32 * 0.13
                    } else {
                        p.recovery = (age - 4) as f32 / 9.
                    }
                }
            }
        }
        // Death 与删除运动实体同一步发布。只保留最后的绘制足点，不让残影参与选取或战斗。
        let terminal = f.fighters[&id(1)].hp == 0;
        self.members.retain(|key, t| {
            if f.movement.members.contains_key(key) {
                return true;
            }
            if f.events
                .iter()
                .any(|e| matches!(e,CombatEvent::Death{actor} if actor==key))
            {
                t.fallen = Some(now);
                t.pose = Pose {
                    facing: t.pose.facing,
                    ..Default::default()
                };
            }
            let Some(start) = t.fallen else { return false };
            let age = now.saturating_sub(start);
            t.pose.down = if terminal {
                1.
            } else {
                ((age + 1) as f32 / 17.).min(1.)
            };
            age < 46
        });
    }
    pub(super) fn pose(&self, k: &Uuid) -> Pose {
        self.members[k].pose
    }
    pub(super) fn hero_foot(&self) -> Option<[f64; 2]> {
        self.members.get(&id(1)).map(|t| t.position)
    }
    pub(super) fn fallen(&self) -> impl Iterator<Item = (bool, [f64; 2], Pose)> + '_ {
        self.members
            .iter()
            .filter(|(_, t)| t.fallen.is_some())
            .map(|(k, t)| (*k == id(1), t.position, t.pose))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_snapshot::{
        CombatCommand, CombatOrder as Order, CrowdBehavior, recipe::Recipe,
    };
    fn run() -> AdventureWorld {
        AdventureWorld::open(None, "pose-test", &Recipe::default()).unwrap()
    }
    fn advance(g: &mut AdventureWorld, c: &mut Cast, order: Option<Order>) {
        let cmd = order.map(|order| CombatCommand { id: id(1), order });
        g.step(cmd.as_slice()).unwrap();
        c.observe(g)
    }
    #[test]
    fn movement_uses_committed_distance_only() {
        let mut g = run();
        let mut c = Cast::new(&g);
        let k = id(1);
        assert_eq!(c.pose(&k).speed, 0.);
        advance(
            &mut g,
            &mut c,
            Some(Order::Move(CrowdBehavior::MoveTo([4200., 4500.]))),
        );
        for _ in 0..14 {
            advance(&mut g, &mut c, None)
        }
        let pose = c.pose(&k);
        assert!(pose.gait > 0. && pose.speed > 0. && pose.travel.x > 0.);
        g.pause(true);
        c.observe(&g);
        assert_eq!(c.pose(&k).gait, pose.gait);
        g.pause(false);
        // 目的区和原区允许拥有完全相同的帧号，表现仍必须重建。
        c.last = Some((1, g.frame().movement.tick));
        c.observe(&g);
        assert_eq!(c.pose(&k).gait, 0.);
        assert_eq!(c.hero_foot(), Some(g.frame().movement.members[&k].position));
    }
    #[test]
    fn instant_strike_has_a_visible_tail_and_no_duplicate_damage() {
        let mut g = run();
        let mut c = Cast::new(&g);
        let enemy = id(2);
        advance(&mut g, &mut c, Some(Order::Learn(id(91))));
        advance(
            &mut g,
            &mut c,
            Some(Order::Strike {
                skill: id(91),
                target: enemy,
                heading: std::f64::consts::FRAC_PI_2,
            }),
        );
        assert!(c.pose(&id(1)).strike > 0.);
        for _ in 0..7 {
            advance(&mut g, &mut c, None)
        }
        assert!(c.pose(&id(1)).recovery > 0.);
        let mut damage = false;
        for _ in 0..410 {
            let foot = g.frame().movement.members[&enemy].position;
            advance(&mut g, &mut c, None);
            let before = g.frame().clone();
            c.observe(&g);
            assert_eq!(g.frame(), &before);
            if g.frame().fighters[&enemy].hp == 0 {
                let fallen = c.fallen().next().unwrap();
                assert_eq!(fallen.1, foot);
                assert!(fallen.2.down > 0.);
                assert!(damage);
                for _ in 0..46 {
                    advance(&mut g, &mut c, None)
                }
                assert_eq!(c.fallen().count(), 0);
                return;
            }
            damage |= c.pose(&enemy).hit > 0.;
        }
        panic!("没有收到已提交的击倒事件");
    }
}
