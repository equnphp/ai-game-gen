//! 试玩的画质只有表现层能读取。使用相邻 Game::frame 的实际时间间隔，不推算 GPU 时间。
use super::sim::{Cell, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tier {
    #[default]
    Full,
    Balanced,
    Lean,
}
impl Tier {
    // 25 份基础地块不降级，只改变额外树冠、草叶和接触暗部的覆盖范围。
    pub fn decorated(self, (x, z): Cell) -> bool {
        match self {
            Self::Full => x.abs().max(z.abs()) <= 1,
            Self::Balanced => x.abs() + z.abs() <= 1,
            Self::Lean => x == 0 && z == 0,
        }
    }
    pub fn flat_radius(self) -> i32 {
        match self {
            Self::Full => 12,
            Self::Balanced => 8,
            Self::Lean => 4,
        }
    }
    pub fn builds(self) -> u8 {
        match self {
            Self::Full => 2,
            Self::Balanced | Self::Lean => 1,
        }
    }
    pub fn target(self, physical: [u32; 2], limit: u32) -> [u32; 2] {
        use super::super::{DESKTOP_PIXEL_BUDGET, PHONE_PIXEL_BUDGET, draw};
        let budget = if cfg!(target_os = "android") {
            PHONE_PIXEL_BUDGET
        } else {
            DESKTOP_PIXEL_BUDGET
        };
        // 先考虑设备像素上限，再缩放。只缩放 3D 离屏纹理，不能改变触点、HUD 或投影范围。
        let native = draw::budget_size(physical, limit, budget);
        let factor: u64 = match self {
            Self::Full => 100,
            Self::Balanced => 85,
            Self::Lean => 70,
        };
        native.map(|n| ((u64::from(n) * factor + 50) / 100).max(1) as u32)
    }
}

#[derive(Default)]
pub(super) struct Budget {
    pub tier: Tier,
    pose: Option<(Point, f32)>,
    idle: f64,
    bad: u16,
    good: u16,
    settle: f64,
}

impl Budget {
    fn clear(&mut self) {
        self.bad = 0;
        self.good = 0;
    }
    pub fn pause(&mut self) {
        self.clear();
        self.pose = None;
        self.idle = 0.;
    }
    pub fn update(&mut self, dt: f64, active: bool, at: Point, yaw: f32, backlog: bool) {
        // 打开/恢复首帧没有可比样本。超长间隔可能来自后台、载入或系统弹窗。
        if !active || !(0.003..=0.200).contains(&dt) {
            self.pause();
            return;
        }
        let Some(prior) = self.pose.replace((at, yaw)) else {
            return;
        };
        if prior == (at, yaw) {
            // 高刷新或联机等待回执时，坐标可隔几帧才变。期间不累积快/慢帧，长静止清空趋势。
            self.idle += dt;
            if self.idle >= 0.16 {
                self.clear();
            }
            return;
        }
        self.idle = 0.;
        if self.settle > 0. {
            self.settle -= dt;
            return;
        }
        // 慢于约 34 帧或预取持续堆积才降档，稳定快于约 45 帧才恢复。
        // 两个门槛中间保持当前档；升档前需更长的稳定期，避免跨界重传纹理时来回振荡。
        if dt >= 0.029 || backlog {
            self.bad += 1;
            self.good = 0;
        } else if dt <= 0.022 {
            self.good += 1;
            self.bad = 0;
        } else {
            self.clear();
        }
        let old = self.tier;
        if self.bad >= 12 {
            self.tier = match old {
                Tier::Full => Tier::Balanced,
                _ => Tier::Lean,
            };
        } else if self.good >= 90 {
            self.tier = match old {
                Tier::Lean => Tier::Balanced,
                _ => Tier::Full,
            };
        } else {
            return;
        }
        self.clear();
        if self.tier != old {
            self.settle = 0.4;
        }
    }
}
