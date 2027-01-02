//! 全局日程只依赖已提交的步数。休眠区域不持有逐人实例，区域查询通过可逆映射按需计算。
use super::{population::Population, story};
use serde::Serialize;
use std::sync::Arc;
#[path = "crowd.rs"]
mod crowd;
pub(crate) use crowd::Bystander;
#[derive(Clone, Serialize)]
pub(crate) struct Community {
    pub tick: u32,
    #[serde(skip)]
    schedule: Arc<Population>,
    // 值由固定版本的关卡名单恢复，帧中只保存时钟，旧存档的序列化形式不变。
    #[serde(skip)]
    shifts: [u8; 32],
}
pub(super) fn enabled(r: &story::Rules) -> bool {
    r.guides
        .iter()
        .flatten()
        .flat_map(|g| g.members())
        .filter(|g| g.life.is_some())
        .nth(1)
        .is_some()
}
pub(super) const DAY: u32 = 2400;
pub(super) const SHIFT: u32 = 300;
impl Community {
    // 投影未来班次和本帧交互必须取同一个位置与身份。交接只承认半开区间内真正出勤的居民。
    pub(super) fn duty(&self, scene: u16, tick: u32) -> Option<u16> {
        let home = self.schedule.host(scene, tick)?;
        let n = u32::from(*self.shifts.get(usize::from(home))?);
        let slot = ((tick % DAY) / SHIFT + tick / DAY) % n;
        Some(home + slot as u16 * super::guide::REGION_COUNT)
    }
    pub(super) fn next(&self, scene: u16) -> impl Iterator<Item = (u32, u16)> + '_ {
        // 八个游戏日覆盖一区八班在同一工作时段的全部轮换；只估计，不预先推进世界。
        let first = self.tick / SHIFT;
        (1..=8 * DAY / SHIFT).filter_map(move |offset| {
            let start = first.checked_add(offset)?.checked_mul(SHIFT)?;
            Some((start, self.duty(scene, start)?))
        })
    }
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
        let mut shifts = [1u8; 32];
        for g in rows {
            *shifts.get_mut(usize::from(g.chapter.checked_sub(1)?))? = (1 + g.shifts.len()) as u8;
        }
        let seed = rows
            .iter()
            .flat_map(|g| g.speaker.bytes())
            .fold(0u64, |x, b| x.wrapping_mul(257) + u64::from(b));
        Some(Self {
            tick: 0,
            shifts,
            schedule: Arc::new(Population::new(&regions, size, seed)?),
        })
    }
}
impl story::State {
    // 编辑器与运行时共用的交谈身份：低五位是常驻幕号，高位是班次。
    // 分班以每 300 步轮换，跨区时整个班组随零号槽移动。首日及后续日期
    // 向前错开一班，保证固定出访时段不会只有同一组居民能被看见。
    pub(crate) fn actor_home(&self) -> u16 {
        let Some(w) = &self.community else {
            return self.scene;
        };
        w.duty(self.scene, w.tick).unwrap_or(self.scene)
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
                // 向导和同班居民已计入总人口，只有剩余槽位是普通路人。
                sizes[usize::from(g.chapter - 1)] = l.residents - g.shifts.len() as u16;
            }
        }
        let visitors = w.schedule.present(home, w.tick.into(), 0, 1024);
        let mut count = 0;
        let mut guests = 0;
        for v in visitors
            .iter()
            .filter(|v| v.slot < sizes[usize::from(v.home)])
        {
            let weight = if v.slot == 0 {
                usize::from(w.shifts[usize::from(v.home)])
            } else {
                1
            };
            count += weight;
            if v.home != home {
                guests += weight;
            }
        }
        Some((
            count,
            guests,
            w.schedule.locate(home, 0, w.tick.into())?.region,
        ))
    }
}
