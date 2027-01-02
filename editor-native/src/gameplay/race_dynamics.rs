//! 显式版本化赛车动力学：固定步整数运算，不改变历史驾驶记录。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RaceTelemetry {
    /// 玩家及三名对手累计车损，单位千分比，1000 为上限。
    pub damage: [u16; 4],
    pub suspension_mm: i16,
    pub curve: i16,
    pub grip: u16,
}

#[derive(Clone, Debug)]
pub(super) struct Dynamics {
    data: RaceTelemetry,
    velocity: i32,
}

impl Default for Dynamics {
    fn default() -> Self {
        Self {
            data: RaceTelemetry {
                damage: [0; 4],
                suspension_mm: 0,
                curve: 0,
                grip: 1000,
            },
            velocity: 0,
        }
    }
}

impl Dynamics {
    pub(super) fn telemetry(&self) -> RaceTelemetry {
        self.data
    }

    // 有界一阶滤波维持相邻路段间连续转向；弹簧积分采用固定 60 Hz 步。
    pub(super) fn tick(
        &mut self,
        bend: i16,
        grip: u16,
        speed: u32,
        max_speed: u32,
        braking: bool,
    ) -> u32 {
        let old = i32::from(self.data.curve);
        let diff = i32::from(bend) - old;
        let change = if diff == 0 {
            0
        } else if diff.abs() < 4 {
            diff.signum()
        } else {
            (diff / 4).clamp(-120, 120)
        };
        let curve = (old + change).clamp(-1000, 1000);
        self.data.curve = curve as i16;
        let wear = u32::from(self.data.damage[0]);
        self.data.grip = (u32::from(grip) * (1000 - wear / 3) / 1000).clamp(1, 1000) as u16;
        let load = (i64::from(curve) * i64::from(speed.min(max_speed))
            / i64::from(max_speed.max(1))) as i32;
        let target = (load / 20 + if braking { -15 } else { 0 }).clamp(-60, 60);
        let spring = (target - i32::from(self.data.suspension_mm)) / 5;
        self.velocity = ((self.velocity * 3 / 4) + spring).clamp(-30, 30);
        self.data.suspension_mm =
            (i32::from(self.data.suspension_mm) + self.velocity).clamp(-80, 80) as i16;
        // 曲率和实际抓地共同约束弯速，低抓地时制动需要更长距离。
        let penalty = curve.unsigned_abs() * (1500 - u32::from(self.data.grip)) / 2500;
        max_speed.saturating_mul(1000u32.saturating_sub(penalty.min(650))) / 1000
    }

    pub(super) fn impact(&mut self, a: usize, b: Option<usize>, magnitude: u32) {
        if magnitude < 10 || a >= 4 {
            return;
        }
        let damage = (1 + magnitude / 20).min(200) as u16;
        self.data.damage[a] = self.data.damage[a].saturating_add(damage).min(1000);
        if let Some(b) = b.filter(|&i| i < 4 && i != a) {
            self.data.damage[b] = self.data.damage[b].saturating_add(damage / 2).min(1000);
        }
        self.velocity = (self.velocity - i32::from(damage.min(30))).max(-30);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn curve_suspension_damage_are_bounded_and_reproducible() {
        let mut a = Dynamics::default();
        let mut b = a.clone();
        for _ in 0..100 {
            assert_eq!(
                a.tick(900, 700, 500, 1000, true),
                b.tick(900, 700, 500, 1000, true)
            );
            a.impact(0, Some(1), 50);
            b.impact(0, Some(1), 50);
            assert_eq!(a.telemetry(), b.telemetry());
        }
        assert!(a.telemetry().damage[0] > 0 && a.telemetry().damage[1] > 0);
        assert!(a.telemetry().damage.iter().all(|&n| n <= 1000));
        assert!(a.telemetry().suspension_mm.abs() <= 80);
        let before = a.telemetry();
        a.impact(0, Some(1), 0);
        assert_eq!(a.telemetry(), before);
    }

    #[test]
    fn low_grip_limits_curve_speed_and_suspension_settles() {
        let mut dry = Dynamics::default();
        let mut slick = Dynamics::default();
        let mut dry_cap = 0;
        let mut slick_cap = 0;
        for _ in 0..80 {
            dry_cap = dry.tick(900, 1000, 900, 1000, true);
            slick_cap = slick.tick(900, 200, 900, 1000, true);
        }
        assert!(dry_cap > slick_cap);
        assert!(dry.telemetry().suspension_mm.abs() <= 80);
        for _ in 0..120 {
            dry.tick(0, 1000, 0, 1000, false);
        }
        assert_eq!(dry.telemetry().curve, 0);
        assert!(dry.telemetry().suspension_mm.abs() <= 5);
    }
}
