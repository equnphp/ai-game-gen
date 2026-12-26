//! 试玩期间的有界命中记录，只提供粒子与弹孔所需的短期数据。

pub(super) const CAPACITY: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Surface {
    Concrete,
    Steel,
    Armor,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Impact {
    pub slot: usize,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub surface: Surface,
    pub heavy: bool,
    pub tick: u64,
}

#[derive(Default)]
pub(super) struct Impacts {
    slots: [Option<Impact>; CAPACITY],
    next: usize,
    last_tick: Option<u64>,
}

impl Impacts {
    pub(super) fn push(&mut self, mut value: Impact) {
        if self.last_tick.is_some_and(|last| value.tick <= last)
            || !value.point.iter().all(|n| n.is_finite())
            || !value.normal.iter().all(|n| n.is_finite())
        {
            return;
        }
        // 接受长度与 1 相差不超过 0.001 的法线，再统一归一化。
        let length = value
            .normal
            .iter()
            .map(|&n| f64::from(n).powi(2))
            .sum::<f64>()
            .sqrt();
        if (length - 1.0).abs() > 0.001 {
            return;
        }
        for component in &mut value.normal {
            *component = (f64::from(*component) / length) as f32;
        }
        self.slots[self.next] = Some(value);
        self.next = (self.next + 1) % CAPACITY;
        self.last_tick = Some(value.tick);
    }

    pub(super) fn active(&self, now: u64) -> impl Iterator<Item = (&Impact, u32)> {
        // 从下次写入处遍历一圈，未填满时跳过空槽，保持时间顺序。
        self.slots
            .iter()
            .cycle()
            .skip(self.next)
            .take(CAPACITY)
            .flatten()
            .filter_map(move |impact| {
                let age = now.checked_sub(impact.tick)?;
                let lifetime = match impact.surface {
                    Surface::Concrete | Surface::Steel => 240,
                    Surface::Armor => 16,
                };
                (age < lifetime).then_some((impact, age as u32))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn impact(tick: u64, surface: Surface) -> Impact {
        Impact {
            slot: 42,
            point: [1., 2., 3.],
            normal: [0., 1., 0.],
            surface,
            heavy: false,
            tick,
        }
    }

    #[test]
    fn empty_and_strictly_increasing_ticks() {
        let mut pool = Impacts::default();
        assert_eq!(pool.active(0).count(), 0);
        pool.push(impact(0, Surface::Concrete));
        pool.push(impact(0, Surface::Steel));
        pool.push(impact(2, Surface::Armor));
        pool.push(impact(1, Surface::Concrete));
        let values: Vec<_> = pool
            .active(2)
            .map(|(item, age)| (item.tick, item.surface, age))
            .collect();
        assert_eq!(values, [(0, Surface::Concrete, 2), (2, Surface::Armor, 0)]);
        assert_eq!(
            pool.active(1)
                .map(|(item, _)| item.tick)
                .collect::<Vec<_>>(),
            [0]
        );
    }

    #[test]
    fn invalid_vectors_do_not_consume_tick_and_normal_is_normalized() {
        let mut pool = Impacts::default();
        for normal in [
            [0., 0., 0.],
            [0., 2., 0.],
            [f32::NAN, 0., 1.],
            [f32::INFINITY, 0., 1.],
        ] {
            pool.push(Impact {
                normal,
                ..impact(4, Surface::Steel)
            });
        }
        pool.push(Impact {
            point: [0., f32::NEG_INFINITY, 0.],
            ..impact(4, Surface::Steel)
        });
        assert_eq!(pool.active(4).count(), 0);
        pool.push(Impact {
            normal: [0., 1.0005, 0.],
            heavy: true,
            ..impact(4, Surface::Steel)
        });
        let (saved, age) = pool.active(4).next().unwrap();
        assert_eq!(saved.normal, [0., 1., 0.]);
        assert_eq!(saved.slot, 42);
        assert!(saved.heavy);
        assert_eq!(age, 0);
    }

    #[test]
    fn ring_overwrites_oldest_and_retains_chronological_order() {
        let mut pool = Impacts::default();
        for tick in 1..=40 {
            pool.push(impact(tick, Surface::Concrete));
        }
        let ticks: Vec<_> = pool.active(40).map(|(item, _)| item.tick).collect();
        assert_eq!(ticks, (25..=40).collect::<Vec<_>>());
        assert_eq!(ticks.len(), CAPACITY);
    }

    #[test]
    fn lifetime_is_counted_from_creation_without_wrapping() {
        let mut pool = Impacts::default();
        pool.push(impact(100, Surface::Concrete));
        pool.push(impact(101, Surface::Steel));
        pool.push(impact(102, Surface::Armor));
        assert_eq!(
            pool.active(101)
                .map(|(v, age)| (v.tick, age))
                .collect::<Vec<_>>(),
            [(100, 1), (101, 0)]
        );
        assert!(
            pool.active(117)
                .any(|(v, age)| v.surface == Surface::Armor && age == 15)
        );
        assert!(!pool.active(118).any(|(v, _)| v.surface == Surface::Armor));
        assert!(
            pool.active(339)
                .any(|(v, age)| v.surface == Surface::Concrete && age == 239)
        );
        assert!(
            !pool
                .active(340)
                .any(|(v, _)| v.surface == Surface::Concrete)
        );
        assert!(
            pool.active(340)
                .any(|(v, age)| v.surface == Surface::Steel && age == 239)
        );
        assert_eq!(pool.active(u64::MAX).count(), 0);
    }

    #[test]
    fn maximum_tick_is_valid_and_cannot_wrap_to_an_earlier_tick() {
        let mut pool = Impacts::default();
        pool.push(impact(u64::MAX, Surface::Armor));
        pool.push(impact(0, Surface::Steel));
        assert_eq!(
            pool.active(u64::MAX)
                .map(|(v, age)| (v.tick, age))
                .collect::<Vec<_>>(),
            [(u64::MAX, 0)]
        );
        assert_eq!(pool.active(0).count(), 0);
    }
}
