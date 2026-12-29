//! 移动台的局部坐标哨兵；宿主负责判断玩家是否位于同一台面和高度。

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Phase {
    Patrol,
    Chase,
    Windup,
    Active,
    Recover,
    Hurt,
    Dead,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Guard {
    pub offset: [i32; 2],
    pub facing: i8,
    pub hp: u16,
    pub phase: Phase,
    /// 当前阶段已经过的固定步数。
    pub ticks: u16,
    opening: u8,
    patrol_direction: i8,
    struck: bool,
}

impl Guard {
    pub fn new(hp: u16, seed: u16) -> Self {
        let direction = if seed & 1 == 0 { 1 } else { -1 };
        Self {
            offset: [0, 0],
            facing: direction,
            hp,
            phase: if hp == 0 { Phase::Dead } else { Phase::Patrol },
            ticks: 0,
            opening: 36,
            patrol_direction: direction,
            struck: false,
        }
    }

    // 小于安全边距的台面只允许位于中心，不制造越界坐标。
    fn bounds(half: [i32; 2]) -> [i32; 2] {
        half.map(|n| n.saturating_sub(160).max(0))
    }

    fn clamp(&mut self, half: [i32; 2]) {
        for (value, limit) in self.offset.iter_mut().zip(Self::bounds(half)) {
            *value = (*value).clamp(-limit, limit);
        }
    }

    fn change(&mut self, phase: Phase) {
        self.phase = phase;
        self.ticks = 0;
    }

    fn in_range(&self, target: [i32; 2]) -> bool {
        let dx = i64::from(target[0]) - i64::from(self.offset[0]);
        let dz = i64::from(target[1]) - i64::from(self.offset[1]);
        let forward = dx * i64::from(self.facing);
        (0..=800).contains(&forward) && dz.abs() <= 450
    }

    /// 成功判定仅在一次有效阶段返回一次；目标离开或绕背不会命中。
    pub fn step(&mut self, half: [i32; 2], target: Option<[i32; 2]>, difficulty: u8) -> bool {
        self.clamp(half);
        if self.hp == 0 || self.phase == Phase::Dead {
            self.phase = Phase::Dead;
            return false;
        }
        let difficulty = u16::from(difficulty.clamp(1, 5));
        self.opening = self.opening.saturating_sub(1);
        self.ticks = self.ticks.saturating_add(1);
        match self.phase {
            Phase::Hurt => {
                if self.ticks >= 14 {
                    self.change(Phase::Patrol);
                }
                return false;
            }
            Phase::Windup => {
                // 进入有效期的同一帧即可命中。有效期最后一帧也保留攻击姿态，下一步才收招。
                if self.ticks >= 18 - difficulty {
                    self.change(Phase::Active);
                    self.struck = target.is_some_and(|p| self.in_range(p));
                    return self.struck;
                }
                return false;
            }
            Phase::Active => {
                if self.ticks >= 6 {
                    self.change(Phase::Recover);
                    return false;
                }
                if !self.struck && target.is_some_and(|p| self.in_range(p)) {
                    self.struck = true;
                    return true;
                }
                return false;
            }
            Phase::Recover => {
                if self.ticks >= 25 - difficulty * 2 {
                    self.change(Phase::Patrol);
                }
                return false;
            }
            Phase::Dead => return false,
            Phase::Patrol | Phase::Chase => {}
        }

        let visible = target.filter(|p| {
            (i64::from(p[0]) - i64::from(self.offset[0])).abs() <= 3600
                && (i64::from(p[1]) - i64::from(self.offset[1])).abs() <= 1600
        });
        if let Some(player) = visible {
            if self.phase != Phase::Chase {
                self.change(Phase::Chase);
            }
            let dx = i64::from(player[0]) - i64::from(self.offset[0]);
            let dz = i64::from(player[1]) - i64::from(self.offset[1]);
            if dx != 0 {
                self.facing = dx.signum() as i8;
            }
            if self.opening == 0 && self.in_range(player) {
                self.change(Phase::Windup);
                return false;
            }
            let speed = i64::from(35 + difficulty * 6);
            // 分轴限速不会越过玩家；临界接触也会在下步经真实位置再次检查。
            self.offset[0] = (i64::from(self.offset[0]) + dx.clamp(-speed, speed)) as i32;
            self.offset[1] = (i64::from(self.offset[1]) + dz.clamp(-speed, speed)) as i32;
            self.clamp(half);
        } else {
            if self.phase != Phase::Patrol {
                self.change(Phase::Patrol);
            }
            let limit = Self::bounds(half)[0];
            if limit == 0 {
                return false;
            }
            if self.offset[0] >= limit {
                self.patrol_direction = -1;
            }
            if self.offset[0] <= -limit {
                self.patrol_direction = 1;
            }
            self.facing = self.patrol_direction;
            self.offset[0] = (i64::from(self.offset[0]) + i64::from(self.patrol_direction) * 25)
                .clamp(-i64::from(limit), i64::from(limit)) as i32;
        }
        false
    }

    /// push 是台面 X 轴的有符号击退量；零伤害不产生硬直。
    pub fn hit(&mut self, damage: u16, push: i32, half: [i32; 2]) {
        self.clamp(half);
        if self.hp == 0 || self.phase == Phase::Dead || damage == 0 {
            return;
        }
        self.hp = self.hp.saturating_sub(damage);
        let limit = i64::from(Self::bounds(half)[0]);
        self.offset[0] = (i64::from(self.offset[0]) + i64::from(push)).clamp(-limit, limit) as i32;
        self.struck = false;
        self.change(if self.hp == 0 {
            Phase::Dead
        } else {
            Phase::Hurt
        });
    }

    /// 复位索敌与招式，不恢复血量或使已死亡哨兵复活。
    pub fn reset(&mut self) {
        self.offset = [0, 0];
        self.opening = 36;
        self.struck = false;
        self.facing = self.patrol_direction;
        self.change(if self.hp == 0 {
            Phase::Dead
        } else {
            Phase::Patrol
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_windup_and_once_only_active_hit() {
        let mut guard = Guard::new(20, 0);
        for _ in 0..35 {
            assert!(!guard.step([1400, 800], Some([300, 0]), 5));
        }
        assert_ne!(guard.phase, Phase::Active);
        let mut count = 0;
        for _ in 0..30 {
            count += usize::from(guard.step([1400, 800], Some([300, 0]), 5));
        }
        assert_eq!(count, 1);
    }

    #[test]
    fn locked_facing_and_live_target_prevent_back_and_out_of_range_hits() {
        for target in [[-300, 0], [1400, 0], [300, 900]] {
            let mut guard = Guard::new(20, 0);
            while guard.phase != Phase::Windup {
                assert!(!guard.step([2000, 1200], Some([300, 0]), 3));
            }
            let facing = guard.facing;
            for _ in 0..24 {
                assert!(!guard.step([2000, 1200], Some(target), 3));
                assert_eq!(guard.facing, facing);
            }
        }
    }

    #[test]
    fn hit_interrupts_and_reset_does_not_restore_health_or_revive() {
        let mut guard = Guard::new(20, 1);
        guard.phase = Phase::Windup;
        guard.hit(7, i32::MAX, [400, 0]);
        assert_eq!(
            (guard.hp, guard.phase, guard.offset),
            (13, Phase::Hurt, [240, 0])
        );
        guard.reset();
        assert_eq!((guard.hp, guard.phase), (13, Phase::Patrol));
        guard.hit(13, i32::MIN, [400, 0]);
        guard.reset();
        assert_eq!((guard.hp, guard.phase), (0, Phase::Dead));
        assert!(!guard.step([400, 0], Some([0, 0]), 5));
    }

    #[test]
    fn patrol_and_chase_are_bounded_and_replay_deterministically() {
        let mut a = Guard::new(10, 12);
        let mut b = a.clone();
        for tick in 0..500 {
            let half = if tick < 250 { [900, 0] } else { [500, 300] };
            let target = (tick % 120 >= 60).then_some([i32::MAX, i32::MIN]);
            assert_eq!(a.step(half, target, 4), b.step(half, target, 4));
            assert_eq!(
                (a.offset, a.facing, a.hp, a.phase, a.ticks),
                (b.offset, b.facing, b.hp, b.phase, b.ticks)
            );
            let limit = Guard::bounds(half);
            assert!(a.offset[0].abs() <= limit[0] && a.offset[1].abs() <= limit[1]);
        }
    }
}
