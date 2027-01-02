//! 按需推算分区人口；居民身份与日程由输入和时钟确定，不保存逐帧实例。

#[derive(Clone, Debug)]
pub(crate) struct Population {
    regions: Vec<u16>,
    per_region: u16,
    seed: u64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Visitor {
    pub home: u16,
    pub slot: u16,
    pub region: u16,
    // 0 在家、1 出访、2 返回后在家。
    pub phase: u8,
}

impl Population {
    pub(crate) fn new(regions: &[u16], per_region: u16, seed: u64) -> Option<Self> {
        if regions.is_empty()
            || !(1..=1024).contains(&per_region)
            || regions.windows(2).any(|pair| pair[0] >= pair[1])
            || regions.len().checked_mul(usize::from(per_region))? > 32768
        {
            return None;
        }
        Some(Self {
            regions: regions.to_vec(),
            per_region,
            seed,
        })
    }

    // 同一槽位使用同一个可逆轮换，不依赖家乡，因此查询目的地区无需枚举全体人口。
    fn schedule(&self, slot: u16, tick: u64) -> (usize, u8) {
        const PERIOD: u64 = 2400;
        let mix = if slot == 0 {
            0
        } else {
            let mut x = self.seed ^ u64::from(slot).wrapping_mul(0x9e3779b97f4a7c15);
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            x ^ (x >> 31)
        };
        let stagger = if slot == 0 { 0 } else { mix % PERIOD };
        // 先取模再相加，避免极大 tick 在错峰运算中溢出。
        let time = tick % PERIOD + stagger;
        let cycle = tick / PERIOD + time / PERIOD;
        let phase = match time % PERIOD {
            0..=1199 => 0,
            1200..=1799 => 1,
            _ => 2,
        };
        if phase != 1 || self.regions.len() == 1 {
            return (0, phase);
        }
        let options = (self.regions.len() - 1) as u64;
        let salt = if slot == 0 {
            0
        } else {
            (mix / PERIOD) % options
        };
        let shift = 1 + (cycle % options + salt) % options;
        (shift as usize, phase)
    }

    /// 根据家乡与槽位定位单人；不存在的身份返回 None。
    pub(crate) fn locate(&self, home: u16, slot: u16, tick: u64) -> Option<Visitor> {
        if slot >= self.per_region {
            return None;
        }
        let home_index = self.regions.binary_search(&home).ok()?;
        let (shift, phase) = self.schedule(slot, tick);
        let region = self.regions[(home_index + shift) % self.regions.len()];
        Some(Visitor {
            home,
            slot,
            region,
            phase,
        })
    }

    // 逐步交谈检查和预约预报共用零号槽。单人查询不能在每帧分配临时人口表。
    pub(super) fn host(&self, region: u16, tick: u32) -> Option<u16> {
        let destination = self.regions.binary_search(&region).ok()?;
        let (shift, _) = self.schedule(0, tick.into());
        Some(self.regions[(destination + self.regions.len() - shift) % self.regions.len()])
    }

    /// 每区按槽位升序分页，命名居民始终排在槽位零；输出最多一整区人数。
    pub(crate) fn present(
        &self,
        region: u16,
        tick: u64,
        offset: usize,
        limit: usize,
    ) -> Vec<Visitor> {
        let Ok(destination) = self.regions.binary_search(&region) else {
            return Vec::new();
        };
        let count = usize::from(self.per_region);
        if offset >= count || limit == 0 {
            return Vec::new();
        }
        let end = offset.saturating_add(limit).min(count);
        let mut found = Vec::with_capacity(end - offset);
        for index in offset..end {
            let slot = index as u16;
            let (shift, phase) = self.schedule(slot, tick);
            let home_index = (destination + self.regions.len() - shift) % self.regions.len();
            found.push(Visitor {
                home: self.regions[home_index],
                slot,
                region,
                phase,
            });
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn construction_rejects_invalid_ranges_and_sizes() {
        assert!(Population::new(&[], 1, 0).is_none());
        assert!(Population::new(&[1, 1], 1, 0).is_none());
        assert!(Population::new(&[2, 1], 1, 0).is_none());
        assert!(Population::new(&[1], 0, 0).is_none());
        assert!(Population::new(&[1], 1025, 0).is_none());
        assert!(Population::new(&(0..33).collect::<Vec<_>>(), 1024, 0).is_none());
        assert!(Population::new(&(0..32).collect::<Vec<_>>(), 1024, 0).is_some());
    }

    #[test]
    fn named_residents_rotate_as_a_permutation_and_return() {
        let population = Population::new(&[4, 9, 20], 3, 17).unwrap();
        for (tick, at_home, phase) in [
            (0, true, 0),
            (1199, true, 0),
            (1200, false, 1),
            (1799, false, 1),
            (1800, true, 2),
            (2399, true, 2),
            (2400, true, 0),
        ] {
            let mut destinations = BTreeSet::new();
            for home in [4, 9, 20] {
                let v = population.locate(home, 0, tick).unwrap();
                assert_eq!(v.phase, phase);
                assert_eq!(v.home == v.region, at_home);
                assert!(destinations.insert(v.region));
                assert_eq!(population.host(v.region, tick as u32), Some(home));
                assert_eq!(population.present(v.region, tick, 0, 1), vec![v]);
            }
            assert_eq!(destinations.len(), 3);
        }
        assert_ne!(
            population.locate(4, 0, 1200).unwrap().region,
            population.locate(4, 0, 3600).unwrap().region
        );
        let single = Population::new(&[9], 1, 0).unwrap();
        assert_eq!(single.locate(9, 0, 1200).unwrap().region, 9);
    }

    #[test]
    fn page_boundaries_and_large_clock_are_safe() {
        let p = Population::new(&[3, 5, 7], 4, 88).unwrap();
        for tick in [0, 1199, 1200, 2399, 2400, u64::MAX] {
            let all = p.present(5, tick, 0, usize::MAX);
            assert_eq!(all.len(), 4);
            assert_eq!(all[0].slot, 0);
            assert_eq!(p.present(5, tick, 1, 2), all[1..3]);
            assert!(p.present(5, tick, usize::MAX, usize::MAX).is_empty());
            assert!(p.present(5, tick, 0, 0).is_empty());
            assert!(p.present(6, tick, 0, 4).is_empty());
            for v in all {
                assert_eq!(p.locate(v.home, v.slot, tick), Some(v));
            }
        }
        assert!(p.locate(4, 0, 0).is_none());
        assert!(p.locate(3, 4, 0).is_none());
    }

    // 稀疏地区轮换过午夜与大时钟时，零号班组和普通路人仍须在同一份权威日程上。
    #[test]
    fn host_and_paged_visitors_agree_after_many_sparse_region_rotations() {
        let regions = [2, 7, 15, 27, 31];
        let p = Population::new(&regions, 17, u64::MAX).unwrap();
        for tick in [1199, 1200, 1799, 1800, 2400, 2400 * 100_001 + 1200, u32::MAX] {
            let mut identities = BTreeSet::new();
            for &region in &regions {
                let all = (0..17).step_by(5)
                    .flat_map(|start| p.present(region, tick.into(), start, 5)).collect::<Vec<_>>();
                assert_eq!(all.len(), 17);
                assert_eq!(p.host(region, tick), Some(all[0].home));
                for (index, v) in all.into_iter().enumerate() {
                    assert_eq!(usize::from(v.slot), index);
                    assert_eq!(p.locate(v.home, v.slot, tick.into()), Some(v));
                    assert!(identities.insert((v.home, v.slot)));
                }
            }
            assert_eq!(identities.len(), 85);
        }
    }

    #[test]
    fn full_population_has_no_loss_or_overlap() {
        let regions: Vec<u16> = (0..32).collect();
        let p = Population::new(&regions, 1024, 0x1234).unwrap();
        for tick in [0, 1200, 1800, 3600, u64::MAX] {
            let mut seen = BTreeSet::new();
            for &region in &regions {
                let first = p.present(region, tick, 0, 300);
                let second = p.present(region, tick, 300, usize::MAX);
                assert_eq!(first.len() + second.len(), 1024);
                assert_eq!(first[0].slot, 0);
                for visitor in first.into_iter().chain(second) {
                    assert_eq!(visitor.region, region);
                    assert_eq!(p.locate(visitor.home, visitor.slot, tick), Some(visitor));
                    assert!(seen.insert((visitor.home, visitor.slot)));
                }
            }
            assert_eq!(seen.len(), 32768);
        }
    }
}
