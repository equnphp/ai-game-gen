//! 同一竖直平面的双人对战。宿主每 1/60 秒提交一对输入，暂停时不提交。
//! 坐标为毫米，Y 向上。两种视角共享整数判定，渲染插值不进入攻防时钟。
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const BAD: &str = "DUEL_RULES";
const INPUT: &str = "DUEL_INPUT";
const LIMIT: &str = "DUEL_LIMIT";

/// 动作从第 0 帧开始，取消窗口为 [first, end)，只能使用已经命中的确认。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cancel {
    pub first: u16,
    pub end: u16,
    pub into: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Strike {
    pub startup: u16,
    pub active: u16,
    pub recovery: u16,
    /// 朝出招方向每个前摇帧的位移，仍受推框和墙限制。
    pub lunge: i32,
    /// 相对攻击者足点，沿出招方向的近、远边和上下高度区间。
    pub forward: [i32; 2],
    pub height: [i32; 2],
    pub damage: u16,
    pub knockback: i32,
    pub hit_stun: u16,
    pub block_stun: u16,
    pub block_push: i32,
    pub cancel: Option<Cancel>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub width: i32,
    pub spawn: [i32; 2],
    pub push_radius: i32,
    pub hurt_radius: i32,
    pub body_height: i32,
    pub speed: i32,
    pub jump_speed: i32,
    pub gravity: i32,
    pub hp: u16,
    pub round_ticks: u32,
    /// 攻击按下后保留的额外步数。0 表示仅本步有效。
    pub buffer_ticks: u8,
    pub protection_ticks: u16,
    /// 招式编号为当前快照内的数组下标。
    pub strikes: Vec<Strike>,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub axis: i8,
    pub guard: bool,
    pub jump: bool,
    /// 按下边沿，每次压入一个指令，长按不由执行器自动连发。
    pub attack: Option<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Tick { round: u32, inputs: [Input; 2] },
    NextRound { round: u32 },
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum Phase {
    Startup,
    Active,
    Recovery,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum Contact {
    Hit,
    Block,
    Miss,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Attack {
    pub strike: u8,
    pub started: u32,
    pub phase: Phase,
    pub facing: i32,
    pub contact: Option<Contact>,
}

#[derive(Clone, Debug, Serialize)]
struct Queued {
    strike: u8,
    expires: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fighter {
    pub x: i32,
    pub y: i32,
    pub vy: i32,
    pub facing: i32,
    pub hp: u16,
    pub attack: Option<Attack>,
    pub guarding: bool,
    /// 以下截止帧均不含端点，硬直从命中后的下一步开始占用输入。
    pub hit_until: u32,
    pub block_until: u32,
    pub protected_until: u32,
    pub combo: u32,
    queue: VecDeque<Queued>,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum Outcome {
    Win(usize),
    Draw,
}

#[derive(Clone, Debug, Serialize)]
pub enum Event {
    Started {
        player: usize,
        strike: u8,
        cancelled: Option<u8>,
    },
    Switched,
    Miss {
        player: usize,
        strike: u8,
    },
    Impact {
        player: usize,
        strike: u8,
        blocked: bool,
        damage: u16,
        interrupted: Option<u8>,
        combo: u32,
    },
    Finished(Outcome),
}

#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub tick: u32,
    pub round: u32,
    pub score: [u32; 2],
    pub fighters: [Fighter; 2],
    pub outcome: Option<Outcome>,
    pub events: Vec<Event>,
}

impl Strike {
    fn active_end(&self) -> u32 {
        u32::from(self.startup) + u32::from(self.active)
    }

    fn phase(&self, age: u32) -> Option<Phase> {
        if age < u32::from(self.startup) {
            Some(Phase::Startup)
        } else if age < self.active_end() {
            Some(Phase::Active)
        } else if age < self.active_end() + u32::from(self.recovery) {
            Some(Phase::Recovery)
        } else {
            None
        }
    }

    fn valid(&self, r: &Rules) -> bool {
        let extent = |[low, high]: [i32; 2]| low >= 0 && low < high && high <= 1_000_000;
        let duration = self.active_end() + u32::from(self.recovery);
        self.active != 0
            && self.damage != 0
            && self.hit_stun != 0
            && self.block_stun != 0
            && duration <= u32::from(u16::MAX)
            && extent(self.forward)
            && extent(self.height)
            && [self.lunge, self.knockback, self.block_push]
                .iter()
                .all(|d| (0..=r.width).contains(d))
            && self.cancel.as_ref().is_none_or(|c| {
                c.first < c.end
                    && u32::from(c.end) <= duration
                    && u32::from(c.end) > u32::from(self.startup) + 1
                    && !c.into.is_empty()
                    && c.into.len() <= r.strikes.len()
                    && c.into.iter().enumerate().all(|(i, &id)| {
                        usize::from(id) < r.strikes.len() && !c.into[..i].contains(&id)
                    })
            })
    }
}

impl Fighter {
    fn spawn(r: &Rules, slot: usize) -> Self {
        Self {
            x: r.spawn[slot],
            y: 0,
            vy: 0,
            facing: (r.spawn[1 - slot] - r.spawn[slot]).signum(),
            hp: r.hp,
            attack: None,
            guarding: false,
            hit_until: 0,
            block_until: 0,
            protected_until: 0,
            combo: 0,
            queue: VecDeque::new(),
        }
    }

    fn advance(&mut self, r: &Rules, t: u32, input: Input, slot: usize, events: &mut Vec<Event>) {
        self.attack = self.attack.and_then(|mut a| {
            a.phase = r.strikes[usize::from(a.strike)].phase(t - a.started)?;
            Some(a)
        });
        self.queue.retain(|q| q.expires >= t);
        if let Some(strike) = input.attack {
            self.queue.push_back(Queued {
                strike,
                expires: t + u32::from(r.buffer_ticks),
            });
        }

        let stunned = t < self.hit_until || t < self.block_until;
        self.guarding = t < self.block_until || (!stunned && self.attack.is_none() && input.guard);
        if !stunned && !self.guarding {
            // 中途只消耗合法的派生招式，并一并丢弃其前面已经过时的按键。
            let eligible = self.queue.iter().position(|q| {
                self.attack.is_none_or(|a| {
                    a.contact == Some(Contact::Hit)
                        && r.strikes[usize::from(a.strike)]
                            .cancel
                            .as_ref()
                            .is_some_and(|c| {
                                (u32::from(c.first)..u32::from(c.end)).contains(&(t - a.started))
                                    && c.into.contains(&q.strike)
                            })
                })
            });
            if let Some(index) = eligible {
                let strike = self.queue[index].strike;
                self.queue.drain(..=index);
                events.push(Event::Started {
                    player: slot,
                    strike,
                    cancelled: self.attack.map(|a| a.strike),
                });
                self.attack = Some(Attack {
                    strike,
                    started: t,
                    phase: if r.strikes[usize::from(strike)].startup == 0 {
                        Phase::Active
                    } else {
                        Phase::Startup
                    },
                    facing: self.facing,
                    contact: None,
                });
            }
            if let Some(a) = self.attack {
                if a.phase == Phase::Startup {
                    self.x += a.facing * r.strikes[usize::from(a.strike)].lunge;
                }
            } else {
                self.x += i32::from(input.axis) * r.speed;
                if input.jump && self.y == 0 {
                    self.vy = r.jump_speed;
                }
            }
        }
        // 硬直和收招不冻结垂直运动，落地仍在本步攻击判定之前完成。
        self.y = (self.y + self.vy).max(0);
        self.vy = if self.y == 0 { 0 } else { self.vy - r.gravity };
    }
}

impl State {
    pub(super) fn start(r: &Rules) -> Result<Self, &'static str> {
        // 限制坐标和起跳速度后，即使重力每步仅 1，累计高度也在 i32 内。
        if !(4..=1_000_000).contains(&r.width)
            || !(1..=r.width / 4).contains(&r.push_radius)
            || !(1..=r.width / 2).contains(&r.hurt_radius)
            || !(1..=1_000_000).contains(&r.body_height)
            || !(1..=r.width).contains(&r.speed)
            || !(0..=10_000).contains(&r.jump_speed)
            || !(1..=10_000).contains(&r.gravity)
            || r.hp == 0
            || !(1..=216_000).contains(&r.round_ticks)
            || r.buffer_ticks > 60
            || !(1..=64).contains(&r.strikes.len())
            || r.strikes.iter().any(|s| !s.valid(r))
            || r.spawn
                .iter()
                .any(|x| !(r.push_radius..=r.width - r.push_radius).contains(x))
            || (r.spawn[0] - r.spawn[1]).abs() < 2 * r.push_radius
        {
            return Err(BAD);
        }
        Ok(Self {
            tick: 0,
            round: 1,
            score: [0; 2],
            fighters: [Fighter::spawn(r, 0), Fighter::spawn(r, 1)],
            outcome: None,
            events: Vec::new(),
        })
    }

    /// 投影只保留已经生效的动作。缓存中的攻击边沿属于玩家私有输入，不能提前影响对手。
    pub(super) fn visible_projection(&self) -> Self {
        let mut visible = self.clone();
        for fighter in &mut visible.fighters {
            fighter.queue.clear();
        }
        visible.events.clear();
        visible
    }

    /// 地面保持原左右次序。换边时同一人须在步首、步尾都高于对方头顶，防止上下对穿。
    /// 同步分配重叠量，多出的 1 毫米由左侧承担，撞墙时由另一侧补足余量。
    fn separate(&mut self, r: &Rules, previous_dy: i32) {
        let [a, b] = &mut self.fighters;
        let radius = r.push_radius;
        a.x = a.x.clamp(radius, r.width - radius);
        b.x = b.x.clamp(radius, r.width - radius);
        let dy = a.y - b.y;
        let old = a.facing;
        if (previous_dy >= r.body_height && dy >= r.body_height)
            || (previous_dy <= -r.body_height && dy <= -r.body_height)
        {
            if a.x != b.x {
                a.facing = (b.x - a.x).signum();
            }
        } else if (b.x - a.x) * old < 2 * radius {
            let left = ((a.x + b.x) / 2 - radius).clamp(radius, r.width - 3 * radius);
            [a.x, b.x] = if old > 0 {
                [left, left + 2 * radius]
            } else {
                [left + 2 * radius, left]
            };
        }
        b.facing = -a.facing;
        if a.facing != old {
            self.events.push(Event::Switched);
        }
    }

    fn impact(&self, r: &Rules, index: usize) -> Option<(u8, bool)> {
        let actor = &self.fighters[index];
        let target = &self.fighters[1 - index];
        let a = actor.attack?;
        if a.phase != Phase::Active || a.contact.is_some() || self.tick < target.protected_until {
            return None;
        }
        let s = &r.strikes[usize::from(a.strike)];
        let dx = (target.x - actor.x) * a.facing;
        let dy = target.y - actor.y;
        // 只擦到框边不算命中。起手后朝向锁定，不能从背后自动追踪换边的目标。
        (dx >= 0
            && dx + r.hurt_radius > s.forward[0]
            && dx - r.hurt_radius < s.forward[1]
            && dy + r.body_height > s.height[0]
            && dy < s.height[1])
            .then_some((a.strike, target.guarding))
    }

    fn resolve(&mut self, r: &Rules) {
        // 先冻结两个碰撞结果和受击前的状态，再结算。双方同时出手时打断不能撤回已判定的命中。
        let impacts = [self.impact(r, 0), self.impact(r, 1)];
        let t = self.tick;
        for (i, f) in self.fighters.iter_mut().enumerate() {
            if let Some(a) = &mut f.attack {
                if let Some((_, blocked)) = impacts[i] {
                    a.contact = Some(if blocked {
                        Contact::Block
                    } else {
                        Contact::Hit
                    });
                } else if a.contact.is_none()
                    && t - a.started + 1 == r.strikes[usize::from(a.strike)].active_end()
                {
                    a.contact = Some(Contact::Miss);
                    self.events.push(Event::Miss {
                        player: i,
                        strike: a.strike,
                    });
                }
            }
        }
        for (i, impact) in impacts.into_iter().enumerate() {
            let Some((strike, blocked)) = impact else {
                continue;
            };
            let s = &r.strikes[usize::from(strike)];
            let f = &mut self.fighters[1 - i];
            let damage = if blocked { 0 } else { f.hp.min(s.damage) };
            let interrupted = f.attack.take().map(|a| a.strike);
            if blocked {
                f.block_until = t + 1 + u32::from(s.block_stun);
                f.x -= f.facing * s.block_push;
            } else {
                f.hp -= damage;
                f.hit_until = t + 1 + u32::from(s.hit_stun);
                f.protected_until = t + 1 + u32::from(r.protection_ticks);
                f.x -= f.facing * s.knockback;
                f.queue.clear();
                self.fighters[i].combo += 1;
            }
            self.events.push(Event::Impact {
                player: i,
                strike,
                blocked,
                damage,
                interrupted,
                combo: self.fighters[i].combo,
            });
        }
        self.separate(r, self.fighters[0].y - self.fighters[1].y);
    }

    pub(super) fn apply(&mut self, r: &Rules, action: &Action) -> Result<(), &'static str> {
        let (round, inputs) = match action {
            Action::NextRound { round } => {
                if *round != self.round || self.outcome.is_none() {
                    return Err("DUEL_ROUND");
                }
                // 只带走已结算比分，连招、硬直、保护、空中速度和所有旧输入均随上一局销毁。
                let mut next = Self::start(r)?;
                next.round = self.round.checked_add(1).ok_or(LIMIT)?;
                next.score = self.score;
                *self = next;
                return Ok(());
            }
            Action::Tick { round, inputs } => (round, inputs),
        };
        if *round != self.round || self.outcome.is_some() {
            return Err("DUEL_ROUND");
        }
        if inputs.iter().any(|p| {
            !(-1..=1).contains(&p.axis)
                || p.attack
                    .is_some_and(|id| usize::from(id) >= r.strikes.len())
                || (p.guard && (p.jump || p.attack.is_some()))
                || (p.jump && p.attack.is_some())
        }) {
            return Err(INPUT);
        }

        self.events.clear();
        self.tick += 1;
        let previous_dy = self.fighters[0].y - self.fighters[1].y;
        for (i, &input) in inputs.iter().enumerate() {
            if self.tick >= self.fighters[1 - i].hit_until {
                self.fighters[i].combo = 0;
            }
            self.fighters[i].advance(r, self.tick, input, i, &mut self.events);
        }
        self.separate(r, previous_dy);
        self.resolve(r);

        let [a, b] = &self.fighters;
        if a.hp == 0 || b.hp == 0 || self.tick == r.round_ticks {
            let outcome = match a.hp.cmp(&b.hp) {
                std::cmp::Ordering::Greater => Outcome::Win(0),
                std::cmp::Ordering::Less => Outcome::Win(1),
                std::cmp::Ordering::Equal => Outcome::Draw,
            };
            if let Outcome::Win(i) = outcome {
                self.score[i] = self.score[i].checked_add(1).ok_or(LIMIT)?;
            }
            for f in &mut self.fighters {
                f.queue.clear();
            }
            self.outcome = Some(outcome);
            self.events.push(Event::Finished(outcome));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn sample() -> (Rules, Action) {
    let jab = Strike {
        startup: 1,
        active: 3,
        recovery: 2,
        lunge: 20,
        forward: [0, 380],
        height: [100, 300],
        damage: 10,
        knockback: 30,
        hit_stun: 3,
        block_stun: 2,
        block_push: 10,
        cancel: Some(Cancel {
            first: 2,
            end: 4,
            into: vec![1],
        }),
    };
    let quick = Strike {
        startup: 0,
        active: 1,
        recovery: 3,
        lunge: 0,
        damage: 15,
        cancel: None,
        ..jab.clone()
    };
    (
        Rules {
            width: 2000,
            spawn: [800, 1200],
            push_radius: 100,
            hurt_radius: 80,
            body_height: 400,
            speed: 100,
            jump_speed: 300,
            gravity: 100,
            hp: 100,
            round_ticks: 600,
            buffer_ticks: 2,
            protection_ticks: 0,
            strikes: vec![jab, quick],
        },
        Action::Tick {
            round: 1,
            inputs: [
                Input {
                    attack: Some(0),
                    ..Input::default()
                },
                Input::default(),
            ],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Input = Input {
        axis: 0,
        guard: false,
        jump: false,
        attack: None,
    };

    fn attack(strike: u8) -> Input {
        Input {
            attack: Some(strike),
            ..IDLE
        }
    }

    fn step(s: &mut State, r: &Rules, first: Input, second: Input) {
        s.apply(
            r,
            &Action::Tick {
                round: s.round,
                inputs: [first, second],
            },
        )
        .unwrap();
    }

    #[test]
    fn windows_and_single_contact() {
        let (r, first) = sample();
        let mut s = State::start(&r).unwrap();
        s.apply(&r, &first).unwrap();
        assert_eq!(s.fighters[0].attack.unwrap().phase, Phase::Startup);
        assert_eq!(s.fighters[0].x, 820);
        assert_eq!(s.fighters[1].hp, 100);
        for _ in 0..3 {
            step(&mut s, &r, IDLE, IDLE);
            assert_eq!(s.fighters[0].attack.unwrap().phase, Phase::Active);
            assert_eq!(s.fighters[1].hp, 90);
        }
        for _ in 0..2 {
            step(&mut s, &r, IDLE, IDLE);
            assert_eq!(s.fighters[0].attack.unwrap().phase, Phase::Recovery);
        }
        step(&mut s, &r, IDLE, IDLE);
        assert!(s.fighters[0].attack.is_none());
    }

    #[test]
    fn interruption_removes_startup_but_not_a_trade() {
        let (r, _) = sample();
        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, attack(0), attack(1));
        assert!(s.fighters[0].attack.is_none());
        assert!(matches!(
            s.events.last(),
            Some(Event::Impact {
                interrupted: Some(0),
                ..
            })
        ));
        step(&mut s, &r, IDLE, IDLE);
        assert_eq!(s.fighters[1].hp, 100);

        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, attack(1), attack(1));
        assert_eq!(s.fighters.each_ref().map(|f| f.hp), [85, 85]);
        assert_eq!(s.fighters.each_ref().map(|f| f.x), [770, 1230]);
        assert_eq!(
            s.events
                .iter()
                .filter(|e| matches!(e, Event::Impact { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn queued_cancel_requires_actual_hit() {
        let (mut r, _) = sample();
        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, attack(0), IDLE);
        step(&mut s, &r, attack(1), IDLE);
        assert_eq!(s.fighters[1].hp, 90);
        step(&mut s, &r, IDLE, IDLE);
        assert!(matches!(
            s.events.first(),
            Some(Event::Started {
                cancelled: Some(0),
                ..
            })
        ));
        assert_eq!(s.fighters[1].hp, 75);
        assert_eq!(s.fighters[0].combo, 2);

        r.spawn = [100, 1900];
        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, attack(0), IDLE);
        step(&mut s, &r, attack(1), IDLE);
        for _ in 0..2 {
            step(&mut s, &r, IDLE, IDLE);
        }
        assert_eq!(s.fighters[0].attack.unwrap().contact, Some(Contact::Miss));
        assert!(matches!(
            s.events.last(),
            Some(Event::Miss { strike: 0, .. })
        ));
        for _ in 0..3 {
            step(&mut s, &r, IDLE, IDLE);
        }
        assert!(s.fighters[0].attack.is_none());
    }

    #[test]
    fn block_stun_locks_inputs_and_block_cannot_cancel() {
        let (r, _) = sample();
        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, attack(0), IDLE);
        step(
            &mut s,
            &r,
            attack(1),
            Input {
                guard: true,
                ..IDLE
            },
        );
        assert_eq!(s.fighters[0].attack.unwrap().contact, Some(Contact::Block));
        assert_eq!(s.fighters[1].hp, 100);
        assert_eq!(s.fighters[1].x, 1210);
        step(&mut s, &r, IDLE, attack(1));
        step(&mut s, &r, IDLE, IDLE);
        assert_eq!(s.fighters[0].attack.unwrap().strike, 0);
        assert!(s.fighters[1].guarding && s.fighters[1].attack.is_none());
        step(&mut s, &r, IDLE, IDLE);
        assert_eq!(s.fighters[0].hp, 85);
        assert!(!s.fighters[1].guarding);
    }

    #[test]
    fn protection_expires_during_a_followup() {
        let (mut r, _) = sample();
        r.protection_ticks = 1;
        r.strikes[1].active = 2;
        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, attack(0), IDLE);
        step(&mut s, &r, IDLE, IDLE);
        step(&mut s, &r, attack(1), IDLE);
        assert_eq!(s.fighters[1].hp, 90);
        step(&mut s, &r, IDLE, IDLE);
        assert_eq!(s.fighters[1].hp, 75);
    }

    #[test]
    fn corner_and_cross_over_are_ordered_by_height() {
        let (mut r, _) = sample();
        r.speed = 800;
        r.spawn = [1700, 1900];
        let mut s = State::start(&r).unwrap();
        let right = Input { axis: 1, ..IDLE };
        step(&mut s, &r, right, IDLE);
        assert_eq!(s.fighters.each_ref().map(|f| f.x), [1700, 1900]);
        step(&mut s, &r, attack(1), IDLE);
        assert_eq!(s.fighters[1].x, 1900);
        assert_eq!(s.fighters[1].hp, 85);

        r.spawn = [800, 1200];
        let mut s = State::start(&r).unwrap();
        step(&mut s, &r, Input { jump: true, ..IDLE }, IDLE);
        step(&mut s, &r, IDLE, IDLE);
        step(&mut s, &r, right, IDLE);
        assert_eq!(s.fighters[0].facing, -1);
        assert!(matches!(s.events.first(), Some(Event::Switched)));
        for _ in 0..4 {
            step(&mut s, &r, IDLE, IDLE);
        }
        assert_eq!(s.fighters[0].y, 0);
        assert!(s.fighters[0].x >= s.fighters[1].x + 2 * r.push_radius);
        step(&mut s, &r, attack(1), IDLE);
        assert_eq!(s.fighters[1].hp, 85);
    }

    #[test]
    fn falling_and_rising_at_once_cannot_cross_through_each_other() {
        let (mut r, _) = sample();
        r.speed = 800;
        r.jump_speed = 500;
        r.gravity = 500;
        let mut s = State::start(&r).unwrap();
        let jump = Input { jump: true, ..IDLE };
        step(&mut s, &r, jump, IDLE);
        step(&mut s, &r, IDLE, IDLE);
        step(
            &mut s,
            &r,
            Input { axis: 1, ..IDLE },
            Input { axis: -1, ..jump },
        );
        assert_eq!(s.fighters.each_ref().map(|f| f.y), [0, 500]);
        assert_eq!(s.fighters.each_ref().map(|f| f.x), [900, 1100]);
        assert!(!s.events.iter().any(|e| matches!(e, Event::Switched)));
    }

    #[test]
    fn round_end_is_unique_and_restart_drops_old_input() {
        let (mut r, first) = sample();
        r.hp = 10;
        let mut s = State::start(&r).unwrap();
        assert_eq!(
            s.apply(&r, &Action::NextRound { round: 1 }),
            Err("DUEL_ROUND")
        );
        s.apply(&r, &first).unwrap();
        step(&mut s, &r, attack(1), IDLE);
        assert_eq!(s.outcome, Some(Outcome::Win(0)));
        assert_eq!(s.apply(&r, &first), Err("DUEL_ROUND"));
        s.apply(&r, &Action::NextRound { round: 1 }).unwrap();
        assert_eq!(s.score, [1, 0]);
        assert_eq!(s.apply(&r, &first), Err("DUEL_ROUND"));
        step(&mut s, &r, IDLE, IDLE);
        assert!(s.fighters.iter().all(|f| f.attack.is_none() && f.hp == 10));
        step(&mut s, &r, attack(1), attack(1));
        assert_eq!(s.outcome, Some(Outcome::Draw));
        assert_eq!(s.score, [1, 0]);
    }

    #[test]
    fn invalid_windows_positions_and_second_input_fail_before_step() {
        let (mut r, _) = sample();
        let mut s = State::start(&r).unwrap();
        let bad = Action::Tick {
            round: 1,
            inputs: [attack(0), attack(2)],
        };
        assert_eq!(s.apply(&r, &bad), Err(INPUT));
        assert_eq!(s.tick, 0);
        assert!(s.fighters[0].attack.is_none());
        r.strikes[0].cancel.as_mut().unwrap().end = 7;
        assert!(State::start(&r).is_err());
        r.strikes[0].cancel = None;
        r.spawn[0] = i32::MIN;
        assert!(State::start(&r).is_err());
    }
}
