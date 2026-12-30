//! 全局日程只依赖已提交的步数。休眠区域不持有逐人实例，区域查询通过可逆映射按需计算。
use super::{population::Population, story};
use serde::Serialize;
use std::sync::Arc;
#[derive(Clone, Serialize)]
pub(crate) struct Community {
    pub tick: u32,
    #[serde(skip)]
    schedule: Arc<Population>,
}
pub(super) fn enabled(r: &story::Rules) -> bool {
    r.guides
        .iter()
        .flatten()
        .filter(|g| g.life.is_some())
        .nth(1)
        .is_some()
}
impl Community {
    pub(super) fn new(r: &story::Rules) -> Option<Self> {
        if !enabled(r) {
            return None;
        }
        let rows = r.guides.as_ref()?;
        let regions: Vec<_> = rows
            .iter()
            .filter(|g| g.life.is_some())
            .map(|g| g.chapter - 1)
            .collect();
        let size = rows
            .iter()
            .filter_map(|g| g.life.as_ref().map(|l| l.residents))
            .max()?;
        let seed = rows
            .iter()
            .flat_map(|g| g.speaker.bytes())
            .fold(0u64, |x, b| x.wrapping_mul(257) + u64::from(b));
        Some(Self {
            tick: 0,
            schedule: Arc::new(Population::new(&regions, size, seed)?),
        })
    }
}
impl story::State {
    // 本作品中每一常驻区最多一位具名居民。常驻幕号在同一快照内稳定，当前幕只作物理位置。
    pub(crate) fn actor_home(&self) -> u16 {
        self.community
            .as_ref()
            .and_then(|w| {
                w.schedule
                    .present(self.scene, w.tick.into(), 0, 1)
                    .first()
                    .map(|v| v.home)
            })
            .unwrap_or(self.scene)
    }
    pub(crate) fn resident_tick(&self, local: u32) -> u32 {
        self.community.as_ref().map_or(local, |v| v.tick)
    }
}
impl super::Session {
    pub(crate) fn resident_tick(&self, local: u32) -> u32 {
        if let super::Frame::Story(s) = self.frame() {
            s.resident_tick(local)
        } else {
            local
        }
    }
    // 取指定区域当前人口、访客数量和具名居民所在的区域。只在查看属性时计算，不占每帧物理预算。
    pub(crate) fn census(&self, home: u16) -> Option<(usize, usize, u16)> {
        let (super::Rules::Story(r), super::Frame::Story(s)) = (&self.game.rules, self.frame())
        else {
            return None;
        };
        let default;
        let w = if let Some(w) = &s.community {
            w
        } else {
            default = Community::new(r)?;
            &default
        };
        let rows = r.guides.as_ref()?;
        let mut sizes = [0u16; 32];
        for g in rows {
            if let Some(l) = &g.life {
                sizes[usize::from(g.chapter - 1)] = l.residents;
            }
        }
        let visitors = w.schedule.present(home, w.tick.into(), 0, 1024);
        let mut count = 0;
        let mut guests = 0;
        for v in visitors
            .iter()
            .filter(|v| v.slot < sizes[usize::from(v.home)])
        {
            count += 1;
            if v.home != home {
                guests += 1
            }
        }
        Some((
            count,
            guests,
            w.schedule.locate(home, 0, w.tick.into())?.region,
        ))
    }
}
