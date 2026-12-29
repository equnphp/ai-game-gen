//! 同场平台近战。所有碰撞与命中在同一次 60 Hz 步内结算，渲染只读取提交帧。
use super::{blueprint::Spec, deck_guard::Guard, platform};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Combat {
    pub count: u16,
    pub seed: u16,
    pub difficulty: u8,
    pub health: u16,
    pub damage: u16,
    pub enemy_health: u16,
    pub enemy_damage: u16,
    pub windup: u16,
    pub active_ticks: u16,
    pub reach: u16,
    pub knockback: u16,
    pub protection: u16,
}

impl Combat {
    pub(super) fn from_spec(s: &Spec) -> Option<Self> {
        let p = &s.parameters;
        let count = p.guard_count?;
        Some(Self {
            count,
            seed: s.seed,
            difficulty: s.difficulty,
            health: p.health.unwrap_or(100),
            damage: p.damage.unwrap_or(28),
            enemy_health: p.enemy_health.unwrap_or(24 + 10 * u16::from(s.difficulty)),
            enemy_damage: p.enemy_damage.unwrap_or(9 + 3 * u16::from(s.difficulty)),
            windup: p.windup.unwrap_or(6),
            active_ticks: p.active_ticks.unwrap_or(5),
            reach: p.reach.unwrap_or(1120),
            knockback: p.knockback.unwrap_or(76),
            protection: p.protection.unwrap_or(48),
        })
    }

    // 直属运行时的规则入口也须独立检查尺寸及人数，避免悬空守卫或无效命中位。
    pub(super) fn valid(&self, r: &platform::Rules) -> bool {
        (1..=6).contains(&self.count)
            && (1..=5).contains(&self.difficulty)
            && (1..=24).contains(&self.windup)
            && (1..=12).contains(&self.active_ticks)
            && (12..=120).contains(&self.protection)
            && (20..=160).contains(&self.knockback)
            && (500..=1500).contains(&self.reach)
            && (10..=500).contains(&self.health)
            && (1..=200).contains(&self.damage)
            && (1..=500).contains(&self.enemy_health)
            && (1..=80).contains(&self.enemy_damage)
            && r.blocks.len() >= usize::from(self.count) + 2
            && r.blocks.len() <= 8
            && r.pickups == 0
            && r.pendulums == 0
            && r.blocks.iter().all(|b| {
                matches!(
                    b.kind,
                    platform::Kind::Checkpoint | platform::Kind::Solid | platform::Kind::OneWay
                ) && b.max[0] - b.min[0] >= 600
                    && (!r.depth || b.max[2] - b.min[2] >= 600)
            })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Enemy {
    pub platform: usize,
    pub guard: Guard,
}
impl Enemy {
    pub fn foot(&self, r: &platform::Rules, tick: u32) -> [i32; 3] {
        let b = &r.blocks[self.platform];
        let p = b.origin(tick);
        [
            p[0] + (b.max[0] - b.min[0]) / 2 + self.guard.offset[0],
            p[1] + b.max[1] - b.min[1],
            p[2] + (b.max[2] - b.min[2]) / 2 + self.guard.offset[1],
        ]
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Battle {
    pub enemies: Vec<Enemy>,
    pub hp: u16,
    pub shield: u16,
    pub stun: u16,
    push: i32,
    // 0 表示无招式，1..=windup 前摇，随后为有效期、收招期。朝向只在出招时锁定。
    pub swing: u16,
    pub direction: i8,
    touched: u16,
}

impl Battle {
    pub(super) fn start(c: &Combat, r: &platform::Rules) -> Self {
        // 依次均匀排到最后一个中间台。单个守卫也能守在升降台上，不占出生台或出口。
        let enemies = (1..=c.count)
            .map(|i| Enemy {
                platform: usize::from(i) * (r.blocks.len() - 2) / usize::from(c.count),
                guard: Guard::new(c.enemy_health, c.seed.wrapping_add(i)),
            })
            .collect();
        Self {
            enemies,
            hp: c.health,
            shield: 0,
            stun: 0,
            push: 0,
            swing: 0,
            direction: 1,
            touched: 0,
        }
    }
    pub fn defeated(&self) -> usize {
        self.enemies.iter().filter(|e| e.guard.hp == 0).count()
    }
    pub fn active(&self, c: &Combat) -> bool {
        self.swing > c.windup && self.swing <= c.windup + c.active_ticks
    }
    pub(super) fn reset(&mut self, c: &Combat) {
        self.hp = c.health;
        self.shield = c.protection;
        self.stun = 0;
        self.push = 0;
        self.swing = 0;
        self.touched = 0;
        self.direction = 1;
        for e in &mut self.enemies {
            e.guard.reset();
        }
    }

    // 击退走平台本身的分轴碰撞和重力，不能把玩家直接传送过墙。受击硬直期间屏蔽手动位移。
    pub(super) fn displacement(&self) -> i32 {
        self.push * i32::from(self.stun) / 14
    }

    // 传入移动、重力及平台碰撞后的真实脚点。先结算玩家主动攻击，再由存活守卫反击。
    pub(super) fn step(
        &mut self,
        r: &platform::Rules,
        c: &Combat,
        s: &platform::State,
        strike: bool,
    ) -> bool {
        let locked = self.stun != 0;
        self.stun = self.stun.saturating_sub(1);
        // 当前步仍受保护，扣完计数后下一步才允许受击。
        let protected = self.shield != 0;
        self.shield = self.shield.saturating_sub(1);
        if self.swing > 0 {
            self.swing += 1;
            if self.swing > c.windup + c.active_ticks + 13 {
                self.swing = 0;
            }
        }
        if self.swing == 0 && strike && !locked {
            self.swing = 1;
            self.touched = 0;
            self.direction = s.facing;
            // 没有横向输入才辅助转向，目标须与当前脚点处在相同的攻击层。
            if s.stick[0] == 0
                && let Some(dx) = self
                    .enemies
                    .iter()
                    .filter(|e| e.guard.hp > 0)
                    .filter_map(|e| {
                        let p = e.foot(r, s.tick);
                        let dx = p[0] - s.foot[0];
                        (dx.abs() <= i32::from(c.reach) + 160
                            && (p[1] - s.foot[1]).abs() <= 540
                            && (!r.depth || (p[2] - s.foot[2]).abs() <= 480))
                            .then_some(dx)
                    })
                    .min_by_key(|dx| dx.abs())
                && dx != 0
            {
                self.direction = dx.signum() as i8
            }
        }
        let active = self.active(c);
        let mut hurt = false;
        for (n, e) in self.enemies.iter_mut().enumerate() {
            if e.guard.hp == 0 {
                continue;
            }
            let b = &r.blocks[e.platform];
            let half = [
                (b.max[0] - b.min[0]) / 2,
                if r.depth {
                    (b.max[2] - b.min[2]) / 2
                } else {
                    0
                },
            ];
            let p = e.foot(r, s.tick);
            let dx = (p[0] - s.foot[0]) * i32::from(self.direction);
            let same_height = (p[1] - s.foot[1]).abs() <= 540;
            if active
                && self.touched & (1 << n) == 0
                && same_height
                && (-150..=i32::from(c.reach) + 160).contains(&dx)
                && (!r.depth || (p[2] - s.foot[2]).abs() <= 480)
            {
                self.touched |= 1 << n;
                e.guard.hit(
                    c.damage,
                    i32::from(self.direction) * i32::from(c.knockback),
                    half,
                );
                continue;
            }
            let target = (s.support == Some(e.platform) && same_height).then_some([
                s.foot[0] - p[0] + e.guard.offset[0],
                if r.depth {
                    s.foot[2] - p[2] + e.guard.offset[1]
                } else {
                    0
                },
            ]);
            if e.guard.step(half, target, c.difficulty) && !protected && !hurt {
                self.hp = self.hp.saturating_sub(c.enemy_damage);
                self.push = i32::from(e.guard.facing) * i32::from(c.knockback);
                self.shield = c.protection;
                self.stun = 14;
                hurt = true;
            }
        }
        if hurt {
            self.swing = 0;
            self.touched = 0
        }
        hurt
    }
}
