//! 只随玩法版本保存创作者选择。运行时不保存粒子和随机数，按已提交的模拟时间复原。
use crate::weather::{Settings, Weather};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    pub global: Settings,
    pub zones: [Option<Settings>; 4],
}

impl Profile {
    // 无天气字段的历史版仍用晴天，不因升级突然下雨。新工程默认自动天气。
    pub fn legacy() -> Self {
        Self {
            global: Settings {
                mode: 1,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub fn valid(&self, count: usize) -> bool {
        self.global.valid()
            && count <= self.zones.len()
            && self
                .zones
                .iter()
                .enumerate()
                .all(|(i, s)| s.is_none_or(|v| i < count && v.valid()))
    }
    pub fn trim(&mut self, count: usize) {
        for slot in self.zones.iter_mut().skip(count) {
            *slot = None;
        }
    }
    // 整组采用新配方时按名称重新定位，禁止把删掉的区域天气转移到同下标的新地图。
    pub fn rebind(&self, old: &[String], new: &[String]) -> Self {
        let mut next = Self {
            global: self.global,
            ..Default::default()
        };
        for (slot, name) in next.zones.iter_mut().zip(new) {
            *slot = old
                .iter()
                .position(|n| n == name)
                .and_then(|i| self.zones.get(i).copied().flatten());
        }
        next
    }
    pub fn settings(&self, region: usize) -> Settings {
        self
            .zones
            .get(region)
            .copied()
            .flatten()
            .unwrap_or(self.global)
    }

    pub fn sample(&self, region: usize, tick: u64, seed: u32) -> Weather {
        self.settings(region).sample(tick, seed)
    }
}

// 全局继承区共享同一个时序。标题以固定算法产生种子，不依赖运行进程或预览/正式槽号。
pub fn seed(title: &str) -> u32 {
    title
        .bytes()
        .fold(2166136261, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619))
}

#[test]
fn weather_override_tracks_region_and_tick() {
    let mut p = Profile::default();
    p.zones[1] = Some(Settings {
        mode: 5,
        ..Default::default()
    });
    let tick = 9215;
    assert_eq!(p.sample(0, tick, 13), p.sample(2, tick, 13));
    assert!(p.sample(1, tick, 13).snow > 0.);
    let mut q = p.rebind(&["A".into(), "B".into()], &["B".into(), "C".into()]);
    assert_eq!(q.zones[0], p.zones[1]);
    assert!(q.zones[1].is_none());
    assert!(!p.valid(1));
    q.trim(0);
    assert_eq!(q, Profile::default());
    assert_eq!(Profile::legacy().sample(0, tick, 13).rain, 0.);
}
