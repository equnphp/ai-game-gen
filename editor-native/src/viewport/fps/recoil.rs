//! 只模拟游戏手感。瞄准基准由手指维护，后坐偏角叠加在相机和下一发弹道上。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Gun {
    Pulse,
    Mp5,
    Rail,
    Ak47,
}
impl Gun {
    pub fn next(self) -> Self {
        match self {
            Self::Pulse => Self::Mp5,
            Self::Mp5 => Self::Rail,
            Self::Rail => Self::Pulse,
            Self::Ak47 => Self::Rail,
        }
    }
    pub fn interval(self) -> u64 {
        match self {
            Self::Pulse => 8,
            Self::Mp5 => 5,
            Self::Ak47 => 7,
            Self::Rail => 46,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Pulse => "pulse",
            Self::Mp5 => "mp5",
            Self::Ak47 => "ak47",
            Self::Rail => "rail",
        }
    }
}

pub(super) struct Recoil {
    // 角度和每固定步角速度，单位为度。独立于渲染帧时间和镜头投影尺寸。
    offset: [f32; 2],
    velocity: [f32; 2],
    series: usize,
    quiet: u8,
    // 对话规则给出的后坐力档位，只缩放每次踢枪的冲量，不改变恢复速度。
    scale: f32,
}
impl Default for Recoil {
    fn default() -> Self {
        Self { offset: [0.; 2], velocity: [0.; 2], series: 0, quiet: 0, scale: 1. }
    }
}

impl Recoil {
    // 非有限或非正的档位回到标准后坐力，避免坏配置让枪口静止或发散。
    pub fn scaled(scale: f32) -> Self {
        Self { scale: if scale.is_finite() && scale > 0. { scale } else { 1. }, ..Self::default() }
    }
    pub fn angles(&self) -> [f32; 2] {
        self.offset
    }
    pub fn advance(&mut self) {
        self.quiet = self.quiet.saturating_add(1);
        if self.quiet >= 18 {
            self.series = 0;
        }
        for i in 0..2 {
            self.velocity[i] = self.velocity[i] * 0.76 - self.offset[i] * 0.019;
            self.offset[i] += self.velocity[i];
            if self.velocity[i].abs() + self.offset[i].abs() < 0.001 {
                self.offset[i] = 0.;
                self.velocity[i] = 0.;
            }
        }
        self.bound();
    }
    pub fn kick(&mut self, gun: Gun) {
        const SIDE: [f32; 10] = [
            0.24, -0.35, 0.54, 0.42, -0.16, -0.57, -0.45, 0.34, 0.49, -0.26,
        ];
        let up = match gun {
            Gun::Mp5 => 0.46,
            Gun::Ak47 => 0.92,
            Gun::Pulse => 0.68,
            Gun::Rail => 1.36,
        };
        let sway = SIDE[self.series % SIDE.len()];
        let rise = up * (1. + 0.07 * self.series.min(6) as f32) * self.scale;
        self.offset[0] += up * sway * 0.5 * self.scale;
        self.offset[1] += rise * 0.53;
        self.velocity[0] += up * sway * 0.47 * self.scale;
        self.velocity[1] += rise * 0.61;
        self.quiet = 0;
        self.series += 1;
        self.bound();
    }
    fn bound(&mut self) {
        for (i, limit) in [2.8, 7.5].into_iter().enumerate() {
            if self.offset[i].abs() > limit {
                self.offset[i] = self.offset[i].clamp(-limit, limit);
                self.velocity[i] = 0.;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spray_accumulates_and_recovers_independently_of_touch() {
        let mut r = Recoil::default();
        let mut rise = vec![];
        for tick in 0..80 {
            r.advance();
            if tick % 5 == 0 {
                rise.push(r.angles()[1]);
                r.kick(Gun::Mp5);
            }
            let [x, y] = r.angles();
            assert!(x.abs() <= 2.8 && y.abs() <= 7.5);
        }
        assert!(rise[0] == 0. && rise[1] > 0. && rise[6] > rise[1]);
        assert_ne!(r.angles()[0], 0.);
        for _ in 0..128 {
            r.advance();
        }
        assert_eq!(r.angles(), [0.; 2]);
        assert_eq!(r.series, 0);
    }
}
